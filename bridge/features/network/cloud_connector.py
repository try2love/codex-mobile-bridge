"""Bounded Noise channels forwarding only into a private, policy-preserving local HTTP listener."""
import asyncio
import base64
import hmac
import json
import logging
import secrets
import threading
import time
import uuid
from pathlib import Path
from urllib.parse import urlsplit

from relay.protocol import MAX_BODY, content_type, download_headers
from relay.http_framing import validate_http_request, request_headers
from bridge.features.auth.tls import client_context
from bridge.features.auth.auth import session_file_lock
from bridge.features.network.cloud_account import Controller, CloudError, scope
from bridge.features.network.cloud_crypto import (ControlCipher, control_prologue,
                                                 decode_key, encode_frame, encode_message, public_key,
                                                 pairing_safety_code)
from bridge.features.network.updates import notification_revision
from bridge.features.notifications.channels import read_json, write_json
from bridge.features.notifications.cloud import CloudNotifications

MAX_CHANNELS = 16
WINDOW = 4
NOTIFICATION_LOCAL_SCAN = 5
LOG = logging.getLogger(__name__)


def validate_request(value):
    if not isinstance(value, dict) or set(value) != {'kind', 'id', 'method', 'path', 'content_type', 'headers', 'length'} or value['kind'] != 'request':
        raise ValueError('invalid request record')
    uuid.UUID(value['id'])
    if (not isinstance(value['path'], str) or not isinstance(value['method'], str)
            or type(value['length']) is not int or not 0 <= value['length'] <= MAX_BODY):
        raise ValueError('invalid request fields')
    validate_http_request(value['method'], value['path'], value['length'])
    content_type(value['content_type'])
    request_headers(value['method'], value['headers'])


class Channel:
    def __init__(self, owner, binding, channel, mobile, socket=None, current=None):
        self.owner, self.binding, self.channel, self.mobile = owner, binding, channel, mobile
        self.socket, self.current = socket, current
        self.send_lock = asyncio.Lock()
        self.queue = asyncio.Queue(128)
        self.cipher = None
        self.task = None
        self.vnt = True
        self.pairing_only = False

    async def record(self, data):
        async with self.send_lock:
            if not self.socket or self.socket.closed or not self.current():
                raise ConnectionError('transport authority changed')
            await asyncio.wait_for(self.socket.send_bytes(encode_frame(2, self.binding, self.channel, data)), 5)

    async def send(self, value):
        await self.record(self.cipher.encrypt(b'\0' + encode_message(value)))

    async def receive(self, timeout=60):
        raw = await asyncio.wait_for(self.queue.get(), timeout)
        data = self.cipher.decrypt(raw)
        if not data:
            raise ValueError('empty control record')
        if data[0] == 0:
            value = json.loads(data[1:])
            if not isinstance(value, dict):
                raise ValueError('invalid control record')
            return value
        if data[0] == 1:
            return data[1:]
        raise ValueError('unknown control record')

    async def run(self):
        o = self.owner
        private = base64.b64decode(o.secret['control_private'], validate=True)
        prologue = control_prologue(o.config['origin'], o.config['gateway_id'], self.binding,
                                    self.channel, public_key(private), self.mobile)
        self.cipher = ControlCipher(private, self.mobile, prologue)
        first = await asyncio.wait_for(self.queue.get(), 15)
        self.cipher.handshake_read(first)
        await self.record(self.cipher.handshake_write())
        await self.send({'kind': 'ready'})
        if await self.receive(15) != {'kind': 'key_confirm'}:
            raise ValueError('key confirmation required')
        await self.send({'kind': 'key_confirmed'})
        authorize = await self.receive(15)
        if not isinstance(authorize, dict):
            raise ValueError('invalid authorization record')
        if authorize.get('kind') == 'pair':
            await o.pair(self, authorize)
            return
        elif set(authorize) != {'kind', 'preview_public_key'} or authorize.get('kind') != 'authorize':
            raise PermissionError('local desktop approval required')
        if self.pairing_only:
            raise PermissionError('pairing only')
        pin = o.pin(self.binding)
        if not pin or not hmac.compare_digest(decode_key(pin['mobile_public_key']), self.mobile):
            raise PermissionError('unapproved mobile identity')
        if authorize.get('preview_public_key') != pin['preview_public_key']:
            raise PermissionError('preview key replacement requires re-pairing')
        await self.send({'kind': 'authorized', 'desktop_preview_public_key': o.preview_public_key()})
        from bridge.features.network.cloud_session import Session
        await Session(self).run()


class Connector:
    def __init__(self, directory, gateway, profile_id=None):
        self.directory, self.gateway = Path(directory), gateway
        self.accounts = Controller(directory, profile_id, profiles=profile_id is not None)
        self.closed = threading.Event()
        self.lock = threading.RLock()
        self.access_lock = threading.Lock()
        self.channels = {}
        self.large_streams = 0
        self.blocked_bindings = set()
        self.blocked_web_scopes = set()
        self.access_generations = {}
        self.pairing_confirmations = {}
        self.pairing_requests = {}
        self.thread = self.http_thread = None
        self.loop = self.ws = None
        self.config = self.secret = None
        self.sessions = {}
        self.notifications = CloudNotifications(directory)
        self._notification_wake = None
        self.notification_feed = False
        self.notification_revision_sent = None
        self.wake = None
        from bridge.features.network.cloud_transport import Transport
        self.transport = Transport(self)
        self.policy_generation = 0
        self.last_status = None

    @property
    def notification_wake(self):
        # Python 3.9 binds primitives at creation; the worker owns this loop.
        if self._notification_wake is None:
            self._notification_wake = asyncio.Event()
        return self._notification_wake

    def preview_public_key(self):
        return base64.b64encode(public_key(base64.b64decode(self.secret['preview_private'], validate=True))).decode('ascii')

    def pin(self, binding):
        config = self.accounts.config()
        if not config or not self.relay_current(config):
            return None
        if (self.account_identity(config), binding) in self.blocked_bindings:
            return None
        key = scope(config['origin'], config['account_id'])
        pin = read_json(self.directory / 'cloud-bindings.json', {}).get(key, {}).get(binding)
        if not isinstance(pin, dict) or pin.get('gateway_id') != config['gateway_id']:
            return None
        return pin if self.accounts.access.state(key, config['gateway_id'], binding)['allowed'] else None

    def status(self, state, code=''):
        current = self.accounts.config()
        if (self.config and self.config != current
                or self.accounts.profile_id is not None and not current):
            return
        config = self.config or current
        path = self.accounts.metadata_path('cloud-status.json', config)
        value = {
            'state': state, 'code': code, 'pid': __import__('os').getpid(),
            'scope': scope(config['origin'], config['account_id']) if config else '',
            'gateway_id': config.get('gateway_id'), **self.transport.statistics(),
            **({'connection_generation': config['connection_generation']} if 'connection_generation' in config else {})}
        if value != self.last_status or not path.is_file():
            write_json(path, value)
            self.last_status = value
            if self.accounts.profile_id is not None:
                write_json(self.directory / 'cloud-status-event.json', {'revision': secrets.token_hex(12)})

    def transport_changed(self):
        # Publish the measured path independently of control socket health.
        if self.last_status and self.relay_current():
            self.status(self.last_status['state'], self.last_status['code'])

    def desktop_directory_changed(self):
        try:
            write_json(self.directory / 'cloud-directory-event.json', {'revision': secrets.token_hex(12)})
        except OSError:
            LOG.warning('Local cloud directory notification unavailable')

    def relay_current(self, config=None):
        current = self.accounts.config()
        config = current if config is None else config
        # Entitlement is enforced by the server. Cached display data is not authority.
        return bool(not self.closed.is_set() and config and self.config == config and config == current
                    and ('connection_generation' not in config or config.get('enabled') is True))

    def credentials_current(self):
        return bool(self.relay_current() and self.secret and
                    self.secret.get('device_token') == self.accounts.secret(self.config).get('device_token'))

    def authority_context(self):
        config = dict(self.config)
        return config, self.accounts.secret(config)['device_token'], self.policy_generation

    def authority_matches(self, context):
        config, token, generation = context
        return (self.relay_current(config) and config == self.accounts.config()
                and generation == self.policy_generation
                and token == self.accounts.secret(config)['device_token'])

    async def recheck_access(self, *, authority_only=False):
        context = self.authority_context()
        try:
            return await asyncio.to_thread(self.drain_notifications, authority_only=authority_only)
        except CloudError as error:
            if error.status not in (401, 402, 403):
                raise
            if self.authority_matches(context):
                await self.stop_authority()

    async def block_if_current(self, binding, context, generation):
        identity = (self.account_identity(context[0]), binding)
        if self.authority_matches(context) and generation == self.access_generations.get(identity, 0):
            await self.block_binding(binding)

    @staticmethod
    def account_identity(config):
        return tuple(config.get(key) for key in ('origin', 'account_id', 'gateway_id'))

    async def wait_for_change(self, seconds):
        if self.closed.is_set():
            return
        try:
            await asyncio.wait_for(self.wake.wait(), seconds)
        except asyncio.TimeoutError:
            pass
        finally:
            self.wake.clear()

    async def watch_policy(self):
        while not self.closed.is_set():
            if self.config:
                try:
                    if not self.relay_current():
                        await self.stop_authority()
                        await self.disconnect()
                except CloudError as exc:
                    self.status('unavailable', exc.code)
                    await self.disconnect()
                except Exception:
                    self.status('unavailable', 'connection_failed')
                    await self.disconnect()
            await asyncio.sleep(1)

    def control(self, value, *, pairing_context=None):
        if not isinstance(value, dict):
            raise ValueError('invalid cloud operation')
        action = value.get('action', 'status')
        if action == 'web-access':
            with self.lock:
                closing = None
                identity = self.account_identity(value)
                def block():
                    nonlocal closing
                    self.blocked_web_scopes.add(identity)
                    if hasattr(self, 'web'):
                        if self.loop and not self.loop.is_closed():
                            closing = asyncio.run_coroutine_threadsafe(self.web.disconnect(), self.loop)
                try:
                    result = self.accounts.set_web_access(value, block=block)
                finally:
                    if closing is not None:
                        closing.result(timeout=5)
                self.blocked_web_scopes.discard(identity)
                if hasattr(self, 'web'):
                    if self.loop and not self.loop.is_closed():
                        self.loop.call_soon_threadsafe(self.web.wake.set)
                        asyncio.run_coroutine_threadsafe(self.disconnect(), self.loop)
                return result
        if action == 'status':
            result = self.accounts.status()
            if self.account_identity(result) in self.blocked_web_scopes:
                result['web_access']['allowed'] = False
                result['web_access']['error'] = 'web_access_storage_error'
            # Only the connector that accepted the encrypted proof may announce
            # it. Never expose scan tokens, keys or names in a status snapshot.
            if (self.config and result.get('enabled') and self.account_identity(result) == self.account_identity(self.config)
                    and result.get('connection_generation', 0) == self.config.get('connection_generation', 0)):
                now = int(time.time() * 1000)
                pending = [request for request in self.pairing_requests.values() if request['expires_at_ms'] > now]
                if pending:
                    result['pairing_requests'] = pending
            return result
        if action == 'devices':
            result = self.accounts.device_directory()
            identity = self.account_identity(result)
            for device in result['devices']:
                device['pairing_in_progress'] = (identity, device['binding_id']) in self.pairing_confirmations
                if (identity, device['binding_id']) in self.blocked_bindings:
                    device['allowed'] = False
                    if device['sync_state'] == 'confirmed':
                        device['sync_state'] = 'unconfirmed'
            return result
        if action in ('access', 'delete-device'):
            if pairing_context is not None and not self.authority_matches(pairing_context):
                raise CloudError('credential_scope_mismatch')
            if action == 'delete-device':
                config, binding = self.accounts.binding_target(value)
            else:
                binding = str(uuid.UUID(value['binding_id']))
                config = self.accounts.config()
            identity = (self.account_identity(config), binding)
            with self.access_lock:
                generation = self.access_generations.get(identity, 0) + 1
                self.access_generations[identity] = generation
                self.blocked_bindings.add(identity)
            def block(binding):
                if self.loop and not self.loop.is_closed():
                    asyncio.run_coroutine_threadsafe(self.block_binding(binding), self.loop).result(timeout=5)
            # The in-memory fence also holds if writing the durable fence fails.
            block(binding)
            try:
                result = (self.accounts.set_binding_access(value, expected_authority=pairing_context[:2])
                          if pairing_context is not None else self.accounts.control(value))
            except OSError:
                raise CloudError('device_access_storage_error') from None
            if action == 'delete-device':
                return result
            retired = result.get('replaced_binding_id')
            if retired and config == self.accounts.config():
                with self.access_lock:
                    old_identity = (self.account_identity(config), retired)
                    self.blocked_bindings.add(old_identity)
                    self.access_generations[old_identity] = self.access_generations.get(old_identity, 0) + 1
                block(retired)
            if result['allowed'] and result['remote_access_confirmed']:
                with self.access_lock:
                    if self.access_generations.get(identity) == generation and config == self.accounts.config():
                        self.blocked_bindings.discard(identity)
            return result
        before = self.accounts.config()
        try:
            return self.accounts.control(value)
        finally:
            # A display-only expiry check must not invalidate ongoing device authorizations.
            if action in ('login', 'logout', 'redeem', 'migrate-credentials') and self.loop:
                self.policy_generation += 1
                changed = before != self.accounts.config()
                def reconcile():
                    self.next_entitlement_check = 0
                    if self.wake:
                        self.wake.set()
                    if changed or action in ('login', 'logout'):
                        asyncio.create_task(self.disconnect())
                self.loop.call_soon_threadsafe(reconcile)

    async def pair(self, channel, value):
        if set(value) - {'scan_token'} != {'kind', 'device_name', 'preview_public_key'}:
            raise ValueError('invalid pairing record')
        result = await asyncio.to_thread(self.record_proof, channel.binding, channel.mobile, value)
        try:
            await channel.send({'kind': 'pair_pending', 'desktop_preview_public_key': self.preview_public_key(),
                                'safety_code': result['safety_code'], 'scan_verified': result['scan_verified']})
        finally:
            confirmation = result.get('_confirmation')
            if confirmation:
                context, access = confirmation
                identity = (self.account_identity(context[0]), channel.binding)
                # The grant outlives the short proof channel, including a lost scan receipt.
                task = asyncio.create_task(self.confirm_scanned_pairing(context, access))
                self.pairing_confirmations[identity] = task
                def finished(_):
                    self.pairing_confirmations.pop(identity, None)
                    self.desktop_directory_changed()
                task.add_done_callback(finished)

    async def confirm_scanned_pairing(self, context, access):
        try:
            return await asyncio.to_thread(self.control, access, pairing_context=context)
        except (CloudError, OSError, KeyError, TypeError, ValueError):
            LOG.warning('Scanned phone connection could not be confirmed; no automatic retry')

    def saved_proofs(self):
        key = scope(self.config['origin'], self.config['account_id']) + ':' + self.config['gateway_id']
        return read_json(self.directory / 'cloud-device-proofs.json', {}).get(key, {})

    def save_proofs(self, value):
        path = self.directory / 'cloud-device-proofs.json'
        saved = read_json(path, {})
        key = scope(self.config['origin'], self.config['account_id']) + ':' + self.config['gateway_id']
        saved[key] = value
        write_json(path, saved)

    def record_proof(self, binding, mobile, value):
        preview = decode_key(value['preview_public_key'])
        name = value['device_name']
        if not isinstance(name, str) or not 1 <= len(name.encode('utf-8')) <= 100 or any(ord(c) < 32 for c in name):
            raise ValueError('invalid device name')
        with self.lock, session_file_lock(self.accounts.lock_path):
            if not self.credentials_current():
                raise CloudError('gateway_not_connected')
            context = self.authority_context()
            record = self.accounts.device_request('/v1/gateway/bindings/' + binding)
            if (record.get('gateway_id') != self.config['gateway_id'] or record.get('id') != binding
                    or record.get('mobile_public_key') != base64.b64encode(mobile).decode('ascii')
                    or record.get('status') != 'pending' or record.get('device_revoked')):
                raise PermissionError('invalid pairing proof')
            private = decode_key(self.secret['control_private'])
            desktop = public_key(private)
            code = pairing_safety_code(self.config['origin'], self.config['gateway_id'], binding,
                                       private, mobile, desktop, mobile, decode_key(self.preview_public_key()), preview)
            trusted = self.accounts.trusted_pin(self.config, binding)
            if trusted and (trusted.get('mobile_public_key') != record['mobile_public_key'] or trusted.get('preview_public_key') != value['preview_public_key']):
                raise PermissionError('device proof identity changed')
            now = time.time()
            saved = {key: proof for key, proof in self.saved_proofs().items() if proof.get('expires_at', 0) > now}
            replacement = record.get('replaces_binding_id') or ''
            if replacement and (str(uuid.UUID(replacement)) != replacement or replacement == binding):
                raise PermissionError('invalid replacement binding')
            candidate = {'binding_id': binding, 'installation_id': record['installation_id'], 'device_name': name,
                         'mobile_public_key': record['mobile_public_key'], 'preview_public_key': value['preview_public_key'],
                         'safety_code': code, 'replaces_binding_id': replacement}
            old = saved.get(binding)
            if old and any(old.get(k) != candidate[k] for k in ('installation_id', 'mobile_public_key', 'preview_public_key', 'safety_code')):
                raise PermissionError('device proof identity changed')
            if old and old.get('replaces_binding_id', '') != replacement:
                raise PermissionError('pairing replacement changed')
            if len(saved) >= 200 and binding not in saved:
                raise CloudError('device_proof_capacity_reached')
            if old:
                candidate = old
            else:
                candidate.update(scan_token=secrets.token_hex(16), scan_verified=False, expires_at=now + 600)
            confirmation = None
            if 'scan_token' in value:
                token = value['scan_token']
                if not old or not isinstance(token, str) or not token.isascii() or not hmac.compare_digest(candidate['scan_token'], token):
                    raise PermissionError('invalid pairing scan')
                candidate['scan_verified'] = True
                if not candidate.get('auto_confirm_started'):
                    if not self.authority_matches(context):
                        raise CloudError('credential_scope_mismatch')
                    confirmation = {'action': 'access', 'binding_id': binding, 'allowed': True,
                                    'expected_revision': record['access_revision'], 'confirm_pairing': True}
                    if replacement:
                        confirmation['replace_binding_id'] = replacement
                    # Consume before cloud I/O: repeat scans/restarts never replay an uncertain write.
                    candidate['auto_confirm_started'] = True
            saved[binding] = candidate
            self.save_proofs(saved)
            # A repeated proof reuses the same challenge. Do not announce it
            # again, including after a restart that loaded it from disk.
            requests = {key: request for key, request in self.pairing_requests.items()
                        if key in saved and not saved[key].get('scan_verified')}
            if not old:
                requests[binding] = {'binding_id': binding, 'requested_at_ms': int(now * 1000),
                                     'expires_at_ms': int(candidate['expires_at'] * 1000)}
            self.pairing_requests = requests
            return {**candidate, **({'_confirmation': (context, confirmation)} if confirmation else {})}

    async def forward_http(self, channel, value, body):
        pin = self.pin(channel.binding)
        if not pin or not hmac.compare_digest(decode_key(pin['mobile_public_key']), channel.mobile):
            raise PermissionError('binding revoked')
        if channel.binding not in self.sessions:
            if len(self.sessions) >= 32:
                raise ValueError('local session capacity')
            self.sessions[channel.binding] = self.server.auth.new_session('127.0.0.1', 'Noise-approved mobile')
        token, session = self.sessions[channel.binding]
        if not self.server.auth.get(token) or not self.server.auth.permitted('127.0.0.1'):
            raise PermissionError('local session revoked')
        headers = {'Cookie': self.server.auth.cookie_name + '=' + token, 'Origin': self.local_origin,
                   'X-CSRF-Token': session['csrf'], 'Accept-Encoding': 'identity',
                   'Content-Type': value['content_type'], **value['headers']}
        # Upstream may reject a write before reading its body. Keep leftover
        # bytes out of the cloud connection pool without changing the handler.
        if body:
            headers['Connection'] = 'close'
        async with self.local.request(value['method'], self.local_origin + value['path'], headers=headers,
                                      data=bytes(body) if body else None, allow_redirects=False) as response:
            if 300 <= response.status < 400:
                raise PermissionError('local redirects forbidden')
            decorated = None
            if response.status == 200 and value['method'] == 'GET' and urlsplit(value['path']).path == '/api/mobile/events':
                raw = bytearray()
                async for chunk in response.content.iter_chunked(32767):
                    if len(raw) + len(chunk) > 2 * 1024 * 1024:
                        raise ValueError('notification snapshot size limit')
                    raw.extend(chunk)
                snapshot = self.notifications.decorate(self.config, channel.binding, pin,
                                                       decode_key(self.secret['preview_private']), json.loads(raw))
                decorated = json.dumps(snapshot, ensure_ascii=False, separators=(',', ':')).encode()
            result_headers = {'Content-Type': response.headers.get('Content-Type', 'application/octet-stream')}
            result_headers.update(download_headers({k: response.headers[k] for k in ('ETag', 'Content-Range', 'Accept-Ranges', 'X-Chunk-SHA256') if k in response.headers}, response=True))
            if 'Content-Disposition' in response.headers:
                disposition = response.headers['Content-Disposition']
                if len(disposition) > 4096 or any(ord(char) < 32 or ord(char) > 126 for char in disposition):
                    raise ValueError('Invalid download disposition')
                result_headers['Content-Disposition'] = disposition
            length = len(decorated) if decorated is not None else response.content_length
            if length is not None:
                if length > MAX_BODY:
                    raise ValueError('response size limit')
                result_headers['Content-Length'] = str(length)
                if length > 1024 * 1024:
                    await channel.promote_large()
            await channel.send({'kind': 'response_start', 'status': response.status, 'headers': result_headers})
            credits = 0
            transferred = 0
            event_stream = result_headers['Content-Type'].startswith('text/event-stream')
            async def chunks():
                if decorated is not None:
                    for offset in range(0, len(decorated), 32759):
                        yield decorated[offset:offset + 32759]
                else:
                    async for part in response.content.iter_chunked(32759):
                        yield part
            async for chunk in chunks():
                transferred += len(chunk)
                if not event_stream and transferred > MAX_BODY:
                    raise ValueError('response size limit')
                if not event_stream and transferred > 1024 * 1024:
                    await channel.promote_large()
                if not self.pin(channel.binding):
                    raise PermissionError('binding revoked')
                while not credits:
                    credit = await channel.receive(15)
                    if not isinstance(credit, dict) or set(credit) != {'kind', 'count'} or credit['kind'] != 'credit' or type(credit['count']) is not int or not 1 <= credit['count'] <= WINDOW:
                        raise ValueError('invalid response credit')
                    credits += credit['count']
                credits -= 1
                await channel.send_body(chunk)
            await channel.send({'kind': 'response_end'})
            channel.response_complete = True
            await self.wait_response_close(channel)

    @staticmethod
    async def wait_response_close(channel):
        # A stream acknowledgement releases this HTTP task, not the Noise session.
        async def drain():
            remaining = WINDOW
            while True:
                value = await channel.receive(10)
                if value == {'kind': 'response_ack'}:
                    return
                if (not isinstance(value, dict) or set(value) != {'kind', 'count'}
                        or value['kind'] != 'credit' or type(value['count']) is not int
                        or not 1 <= value['count'] <= remaining):
                    raise ValueError('invalid final response credit')
                remaining -= value['count']
        try:
            await asyncio.wait_for(drain(), 10)
        except asyncio.TimeoutError:
            pass

    async def disconnect(self):
        if self.ws and not self.ws.closed:
            await self.ws.close()

    async def block_binding(self, binding):
        # Deliver the WebSocket close while the overlay still exists. Killing the
        # helper first loses FIN/close and leaves the phone waiting for heartbeat.
        sockets = [c.socket for c in list(self.channels.values()) if c.binding == binding and getattr(c, 'socket', None)]
        for socket in sockets:
            try:
                await asyncio.wait_for(socket.close(code=1008, message=b'access_denied'), 3)
            except (TimeoutError, ConnectionError):
                pass
        tasks = [channel.task for channel in list(self.channels.values()) if channel.binding == binding and channel.task]
        for task in tasks:
            task.cancel()
        if binding in self.sessions:
            token, _ = self.sessions.pop(binding)
            self.server.auth.logout(token)
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)
        await self.transport.block(binding)

    async def stop_authority(self):
        if getattr(self, 'web', None):
            await self.web.disconnect()
        await asyncio.gather(*(self.block_binding(binding) for binding in
            {channel.binding for channel in list(self.channels.values())}), return_exceptions=True)
        await self.transport.close()
        self.clear_authority()

    def clear_authority(self):
        if hasattr(self, 'server'):
            for token, _ in self.sessions.values():
                self.server.auth.logout(token)
        self.sessions.clear()

    def configure_local_auth(self):
        from bridge.features.auth.session_transfer import namespace
        auth = self.server.auth
        auth.cookie_name = 'codex_cloud_' + scope(self.config['origin'], self.config['account_id']) + '_' + self.config['gateway_id']
        # Stable display-cache identity, independent of ephemeral loopback ports
        # and direct-login sessions. Re-pairing to another desktop key isolates it.
        peer = public_key(decode_key(self.secret['control_private'])).hex()
        auth.session_sync = namespace(None, auth.cookie_name + '_' + peer, '')

    async def connect(self, remote):
        import aiohttp
        if self.config and self.config != self.accounts.config():
            await self.stop_authority()
        self.config = self.accounts.config()
        if not self.relay_current():
            raise CloudError('entitlement_required')
        self.secret = self.accounts.secret(self.config)
        capabilities = await asyncio.to_thread(self.accounts.request, self.config['origin'], '/v1/capabilities')
        self.notification_feed = capabilities.get('notification_feed') == 'bridge-notifications-v1'
        if capabilities.get('transport', {}).get('protocol') != 'vnt-v1':
            raise CloudError('protocol_upgrade_required')
        self.configure_local_auth()
        url = self.config['origin'].replace('https://', 'wss://', 1) + '/v1/ws/gateway'
        async with remote.ws_connect(url, headers={'Authorization': 'Bearer ' + self.secret['device_token'],
                                                  'X-Bridge-Control': 'access-v1', 'X-Bridge-Events': 'directory-v1',
                                                  'X-Bridge-Notifications': 'bridge-notifications-v1',
                                                  'X-Bridge-Web': 'enabled' if self.accounts.web_access_state(self.config)['allowed'] else 'disabled'},
                                     # aiohttp rejects >= max_msg_size; wire decoder still enforces <=32818.
                                     protocols=('bridge-control-v1',), compress=0, max_msg_size=32819,
                                     heartbeat=20, autoping=True) as ws:
            self.ws = ws
            if not self.relay_current():
                raise CloudError('entitlement_required')
            if ws.protocol != 'bridge-control-v1':
                raise ValueError('relay protocol downgrade')
            self.status('connected')
            notices = set()
            try:
                await self.receive_control(ws, aiohttp, notices)
            finally:
                for task in notices:
                    task.cancel()
                await asyncio.gather(*notices, return_exceptions=True)

    async def receive_control(self, ws, aiohttp, notices):
        # aiohttp handles PING/PONG in receive(). Keep the sole reader running
        # while ordered authority checks or helper startup wait on cloud I/O.
        signals = asyncio.Queue(64)
        access_pending = asyncio.Event()
        reader = asyncio.create_task(self.read_control(ws, aiohttp, notices, signals, access_pending))
        worker = asyncio.create_task(self.process_control(signals, access_pending))
        failure = None
        try:
            done, _ = await asyncio.wait((reader, worker), return_when=asyncio.FIRST_COMPLETED)
            for task in done:
                task.result()
        except Exception as error:
            failure = error
        finally:
            reader.cancel()
            worker.cancel()
            await asyncio.gather(reader, worker, return_exceptions=True)
        # The server may close immediately after an access notice. Do not drop
        # that authoritative recheck when retiring slow transport preparation.
        if access_pending.is_set() and self.relay_current():
            await self.recheck_access(authority_only=True)
        if failure is not None:
            raise failure

    async def process_control(self, signals, access_pending):
        await self.transport.reconcile()
        self.desktop_directory_changed()
        self.notification_revision_sent = None
        self.notification_wake.set()
        while True:
            signal = await signals.get()
            if signal == {'kind': 'directory_changed'}:
                if self.relay_current():
                    self.desktop_directory_changed()
                    self.notification_wake.set()
                    await self.transport.reconcile()
            elif signal.get('kind') == 'transport_ready':
                try:
                    if signal.get('service') == 'bridge.mobile.v1':
                        await self.transport.prepare(signal['scope_id'])
                    elif signal.get('service') == 'bridge.web.v1':
                        await self.web.prepare(signal['scope_id'])
                except Exception as error:
                    LOG.warning('cloud transport preparation unavailable error_class=%s', type(error).__name__)
            else:
                # Recheck protects a newer local renewal from delayed notices.
                access_pending.clear()
                try:
                    await self.recheck_access(authority_only=True)
                except BaseException:
                    access_pending.set()
                    raise

    async def read_control(self, ws, aiohttp, notices, signals, access_pending):
        async for message in ws:
            if message.type == aiohttp.WSMsgType.TEXT:
                signal = json.loads(message.data)
                if not isinstance(signal, dict):
                    raise ValueError('invalid control signal')
                if signal.get('kind') == 'notification_request':
                    if self.notification_feed and len(notices) < 8:
                        from bridge.features.network.cloud_notices import reply
                        task = asyncio.create_task(reply(self, ws, signal))
                        notices.add(task)
                        task.add_done_callback(notices.discard)
                    continue
                if signal == {'kind': 'directory_changed'}:
                    signals.put_nowait(signal)
                    continue
                if (signal.get('origin') != self.config['origin'] or signal.get('account_id') != self.config['account_id']
                        or signal.get('device_id') != self.config['gateway_id']):
                    raise ValueError('invalid authority signal')
                if signal.get('kind') not in ('transport_ready', 'access_changed'):
                    raise ValueError('invalid authority signal')
                if signal['kind'] == 'access_changed':
                    access_pending.set()
                signals.put_nowait(signal)
                continue
            if message.type in (aiohttp.WSMsgType.CLOSE, aiohttp.WSMsgType.ERROR, aiohttp.WSMsgType.CLOSED):
                LOG.warning('relay_socket_end close_code=%s reason=%s', ws.close_code,
                            type(ws.exception()).__name__ if ws.exception() else 'peer_close')
                break
            raise ValueError('business data forbidden on control socket')

    async def run(self):
        import aiohttp
        self.wake = asyncio.Event()
        trace = aiohttp.TraceConfig()
        async def reject_redirect(*args):
            raise ValueError('relay redirects forbidden')
        trace.on_request_redirect.append(reject_redirect)
        async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=None, sock_connect=10, sock_read=80),
                                         cookie_jar=aiohttp.DummyCookieJar(), trust_env=False) as local:
            self.local = local
            async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=20),
                                             connector=aiohttp.TCPConnector(ssl=client_context()),
                                             cookie_jar=aiohttp.DummyCookieJar(), trust_env=True, trace_configs=[trace]) as remote:
                from bridge.features.network.cloud_http import CloudHTTP
                self.accounts.http_request = CloudHTTP(remote)
                pump = asyncio.create_task(self.notification_pump())
                policy = asyncio.create_task(self.watch_policy())
                from bridge.features.network.cloud_web import CloudWeb
                self.web = CloudWeb(self)
                web = asyncio.create_task(self.web.run(remote))
                failures = 0
                try:
                    while not self.closed.is_set():
                        started = time.monotonic()
                        denied = False
                        try:
                            config = self.accounts.config()
                            if not config or 'connection_generation' in config and not config['enabled']:
                                self.status('disabled')
                                await self.wait_for_change(1)
                                continue
                            self.status('connecting')
                            await self.connect(remote)
                        except CloudError as exc:
                            if exc.code in ('entitlement_required', 'access_denied', 'authentication_required', 'login_required') and self.credentials_current():
                                denied = exc.code != 'entitlement_required'
                                await self.stop_authority()
                            self.status('unavailable', exc.code)
                        except Exception as error:
                            status = getattr(error, 'status', 0)
                            code = {401: 'login_required', 402: 'entitlement_required', 403: 'access_denied',
                                    409: 'gateway_already_connected', 426: 'protocol_upgrade_required',
                                    429: 'capacity'}.get(status, 'connection_failed')
                            self.status('unavailable', code)
                            if status in (401, 402, 403) and self.credentials_current():
                                denied = status in (401, 403)
                                await self.stop_authority()
                            LOG.warning('relay_connect_failed reason=%s error_class=%s status=%s elapsed_ms=%.1f',
                                        code, type(error).__name__, status, (time.monotonic() - started) * 1000)
                        finally:
                            tasks = [c.task for c in self.channels.values() if not c.vnt]
                            for task in tasks:
                                task.cancel()
                            await asyncio.gather(*tasks, return_exceptions=True)
                            self.channels = {key: c for key, c in self.channels.items() if c.vnt}
                            self.ws = None
                            self.notification_wake.set()
                            if not self.transport.active():
                                self.clear_authority()
                        # Only the outbound link reconnects. In-flight HTTP operations are never replayed.
                        # Reusing rejected credentials cannot restore authority. An explicit
                        # login, account refresh or a new profile generation wakes the owner.
                        if denied:
                            failures = 0
                            await self.wait_for_change(None)
                            continue
                        failures = 0 if time.monotonic() - started >= 60 else min(failures + 1, 5)
                        await self.wait_for_change(min(15, 2 ** max(0, failures - 1) + secrets.randbelow(500) / 1000))
                finally:
                    await self.stop_authority()
                    pump.cancel()
                    policy.cancel()
                    web.cancel()
                    await asyncio.gather(pump, policy, web, return_exceptions=True)
                    self.accounts.http_request = None

    async def notification_pump(self):
        manager = self.gateway.notifications
        inbox = manager.mobile if manager else None
        wake = self.notification_wake
        loop = asyncio.get_running_loop()
        def changed():
            loop.call_soon_threadsafe(wake.set)
        if inbox:
            inbox.subscribe(changed)
        try:
            revision, retry_at, failures = None, None, 0
            while not self.closed.is_set():
                invalidated = self.notification_wake.is_set()
                self.notification_wake.clear()
                delay = None
                try:
                    connected = bool(self.ws and not self.ws.closed)
                    if self.relay_current() and (connected or self.transport.active()):
                        manager = self.gateway.notifications
                        current = notification_revision(manager) if manager else ()
                        if current != revision or invalidated:
                            revision, retry_at, failures = current, time.time(), 0
                        # Detached P2P still needs a periodic authority check.
                        if not connected or retry_at is not None and retry_at <= time.time():
                            retry_at = await self.recheck_access()
                            failures = 0
                        delay = NOTIFICATION_LOCAL_SCAN if manager or not connected else None
                        if retry_at is not None:
                            due = max(.1, retry_at - time.time())
                            delay = due if delay is None else min(delay, due)
                    else:
                        revision, retry_at, failures = None, None, 0
                except Exception:
                    failures += 1
                    delay = min(30, 2 ** min(failures, 5)) if failures <= 6 else 5
                    retry_at = time.time() + delay if failures <= 6 else None
                try:
                    await asyncio.wait_for(self.notification_wake.wait(), delay)
                except asyncio.TimeoutError:
                    pass
        finally:
            if inbox:
                inbox.unsubscribe(changed)

    def drain_notifications(self, *, authority_only=False):
        config = dict(self.config)
        policy_generation = self.policy_generation
        generations = dict(self.access_generations)
        token = self.accounts.secret(config)['device_token']
        manager = self.gateway.notifications
        notice_retry = None
        if not authority_only and manager is not None and self.notification_feed:
            revision = notification_revision(manager)
            if self.notification_revision_sent != revision:
                # This is only an empty invalidation hint. The server and the
                # snapshot reply still authorize every read; no content or grant
                # is released based on the local list of pinned bindings.
                pins = read_json(self.directory / 'cloud-bindings.json', {}).get(
                    scope(config['origin'], config['account_id']), {})
                ids = [binding for binding in list(pins)[:200] if self.pin(binding)]
                try:
                    if ids and self.authority_matches((config, token, policy_generation)):
                        self.accounts.device_request('/v1/gateway/notifications/changed', 'POST', {'binding_ids': ids})
                    if self.authority_matches((config, token, policy_generation)):
                        self.notification_revision_sent = revision
                except (CloudError, OSError):
                    notice_retry = time.time() + 5
        response = self.accounts.device_request('/v1/gateway/bindings', 'GET')
        if (config != self.accounts.config() or policy_generation != self.policy_generation
                or token != self.accounts.secret(config)['device_token']):
            return
        bindings = response['bindings']
        access = response.get('access', {})
        if (access.get('version') == 1 and access.get('origin') == config['origin']
                and access.get('account_id') == config['account_id'] and access.get('device_id') == config['gateway_id']):
            for binding in bindings:
                if (binding.get('access_allowed') is False and binding.get('status') != 'pending'
                        and config == self.accounts.config()
                        and generations.get((self.account_identity(config), binding['id']), 0)
                            == self.access_generations.get((self.account_identity(config), binding['id']), 0)):
                    if binding.get('status') == 'revoked':
                        with session_file_lock(self.accounts.lock_path):
                            if self.authority_matches((config, token, policy_generation)):
                                self.accounts.retire_local_binding(config, binding['id'])
                    asyncio.run_coroutine_threadsafe(self.block_if_current(
                        binding['id'], (config, token, policy_generation),
                        generations.get((self.account_identity(config), binding['id']), 0)), self.loop).result(timeout=10)
        if authority_only or manager is None:
            return
        def current():
            return self.authority_matches((config, token, policy_generation))
        def send(path, body):
            if not current():
                raise PermissionError('cloud account changed')
            binding = body.get('binding_id') or body.get('envelope', {}).get('binding_id')
            if path == '/v1/push/jobs' and not self.pin(binding):
                raise PermissionError('phone access disabled')
            return self.accounts.device_request(path, 'POST', body)
        push_retry = self.notifications.drain(config, bindings, self.pin, decode_key(self.secret['preview_private']),
                                              manager.mobile_snapshot(0), send, current)
        return min((due for due in (notice_retry, push_retry) if due is not None), default=None)

    def start(self, server_factory):
        import aiohttp  # Fail before starting any runtime if dependencies are unavailable.
        import noise.connection
        self.server = server_factory()
        self.local_origin = 'http://127.0.0.1:' + str(self.server.server_port)
        self.http_thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.http_thread.start()
        def worker():
            self.loop = asyncio.new_event_loop()
            asyncio.set_event_loop(self.loop)
            self.loop.run_until_complete(self.run())
            self.loop.close()
        self.thread = threading.Thread(target=worker, daemon=True)
        self.thread.start()

    def close(self):
        self.closed.set()
        if self.thread and self.thread.is_alive():
            loop = self.loop
            if loop is not None:
                def request_stop():
                    if self.wake:
                        self.wake.set()
                    asyncio.create_task(self.disconnect())
                try:
                    # Construct the coroutine only on the owning loop. The
                    # worker can close it between is_alive() and scheduling.
                    loop.call_soon_threadsafe(request_stop)
                except RuntimeError:
                    if not loop.is_closed():
                        raise
            self.thread.join(timeout=10)
        if self.http_thread:
            self.server.shutdown()
            self.http_thread.join(timeout=5)
            self.server.server_close()
        self.notifications.close()
        self.status('stopped')
