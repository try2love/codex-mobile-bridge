"""VNT application scopes. Only the fixed Bridge Noise ingress is reachable."""
import asyncio
import hmac
import json
import os
import secrets
import subprocess
import uuid

from bridge.resources import project_root
from bridge.features.network.cloud_crypto import decode_frame, decode_key, encode_frame


def helper_path():
    name = 'bridge-vnt.exe' if os.name == 'nt' else 'bridge-vnt'
    root = project_root()
    for candidate in (root / 'vnt' / name, root / 'dist/vnt' / name,
                      root / 'native/bridge-vnt/target/release' / name):
        if candidate.is_file():
            return candidate
    return None


class Transport:
    def __init__(self, owner):
        self.owner = owner
        self.runner = None
        self.port = None
        self.scopes = {}
        self._lock = None

    @property
    def lock(self):
        # Construction also happens outside the connector's event-loop thread.
        if self._lock is None:
            self._lock = asyncio.Lock()
        return self._lock

    def active(self):
        return any(getattr(c, 'vnt', False) for c in self.owner.channels.values())

    def statistics(self):
        rows = [row.get('status', {}) for row in self.scopes.values()]
        return {'p2p_active': any(row.get('connected') and row.get('path') == 'p2p' for row in rows),
                'p2p_tx': sum(row.get('direct_sent', 0) for row in rows),
                'p2p_rx': sum(row.get('direct_received', 0) for row in rows),
                'tx': sum(row.get('relay_sent', 0) for row in rows),
                'rx': sum(row.get('relay_received', 0) for row in rows)}

    async def start(self):
        from aiohttp import web
        app = web.Application(client_max_size=32768)
        app.router.add_get('/bridge-vnt', self.accept)
        self.runner = web.AppRunner(app, access_log=None)
        await self.runner.setup()
        site = web.TCPSite(self.runner, '127.0.0.1', 0)
        await site.start()
        self.port = site._server.sockets[0].getsockname()[1]

    async def authority(self, binding):
        owner = self.owner
        context = owner.authority_context()
        config = context[0]
        generation = owner.access_generations.get((owner.account_identity(config), binding), 0)
        result = await asyncio.to_thread(owner.accounts.device_request,
                                        '/v1/transport/gateway/' + binding, 'POST', {})
        if (not owner.authority_matches(context)
                or generation != owner.access_generations.get((owner.account_identity(config), binding), 0)
                or result.get('protocol') != 'vnt-v1' or result.get('origin') != config['origin']
                or result.get('account_id') != config['account_id'] or result.get('device_id') != config['gateway_id']
                or result.get('binding', {}).get('id') != binding
                or result.get('settings', {}).get('scope_id') != binding
                or result.get('settings', {}).get('role') != 'gateway'
                or result.get('settings', {}).get('service') != 'bridge.mobile.v1'):
            raise PermissionError('transport authority changed')
        return result, context, generation

    async def prepare(self, binding):
        async with self.lock:
            result, context, generation = await self.authority(binding)
            identity = (self.owner.account_identity(context[0]), binding)
            settings = result['settings']
            probe_responder = (result.get('binding', {}).get('status') == 'active'
                               and result.get('probe_policy') == 'bridge-probe-backoff-v1')
            old = self.scopes.get(binding)
            if (old and old['settings'] == settings and old['generation'] == generation
                    and old.get('probe_responder') == probe_responder and old['process'].returncode is None):
                return
            if old:
                await self.stop_entry(self.scopes.pop(binding))
            executable = helper_path()
            if not executable:
                raise RuntimeError('VNT helper unavailable')
            if not self.runner:
                await self.start()
            if not self.owner.authority_matches(context) or generation != self.owner.access_generations.get(identity, 0):
                return
            options = {'creationflags': subprocess.CREATE_NO_WINDOW} if os.name == 'nt' else {}
            process = await asyncio.create_subprocess_exec(str(executable), stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL, limit=8192, **options)
            local_credential = secrets.token_urlsafe(32)
            try:
                process.stdin.write((json.dumps({'settings': settings, 'service_port': self.port,
                                                 'local_credential': local_credential,
                                                 'probe_responder': probe_responder}) + '\n').encode())
                await process.stdin.drain()
                ready = json.loads(await asyncio.wait_for(process.stdout.readline(), 30))
                if (ready.get('ready') is not True or ready.get('protocol') != 'vnt-v1'
                        or not self.owner.authority_matches(context)
                        or generation != self.owner.access_generations.get(identity, 0)):
                    raise PermissionError('transport setup invalidated')
                entry = {'settings': settings, 'process': process, 'generation': generation,
                         'probe_responder': probe_responder,
                         'local_credential': local_credential}
                self.scopes[binding] = entry
                async def monitor():
                    try:
                        while line := await process.stdout.readline():
                            value = json.loads(line)
                            if isinstance(value.get('status'), dict):
                                entry['status'] = value['status']
                                if self.scopes.get(binding) is entry:
                                    self.owner.transport_changed()
                    finally:
                        entry['status'] = {**entry.get('status', {}), 'connected': False, 'path': 'disconnected'}
                        if self.scopes.get(binding) is entry:
                            self.owner.transport_changed()
                entry['monitor'] = asyncio.create_task(monitor())
            except BaseException:
                await self.stop_process(process)
                raise

    async def reconcile(self):
        result = await asyncio.to_thread(self.owner.accounts.device_request, '/v1/gateway/bindings', 'GET')
        for row in result.get('bindings', []):
            if row['id'] not in self.scopes:
                continue
            if row.get('status') in ('active', 'pending'):
                try:
                    await self.prepare(row['id'])
                except Exception:
                    pass  # The next authenticated control event or reconnect retries setup.
            elif row['id'] in self.scopes:
                await self.owner.block_binding(row['id'])

    async def accept(self, request):
        from aiohttp import web, WSMsgType
        from bridge.features.network.cloud_connector import Channel
        owner = self.owner
        binding = request.headers.get('X-Bridge-Scope', '')
        entry = self.scopes.get(binding)
        if (request.headers.get('Origin') or not entry
                or not hmac.compare_digest(request.headers.get('X-Bridge-Local', '').encode(),
                                           entry['local_credential'].encode())
                or request.headers.get('X-Bridge-Generation') != str(entry['settings']['generation'])
                or len(owner.channels) >= 64):
            raise web.HTTPForbidden()
        try:
            result, context, generation = await self.authority(binding)
        except Exception:
            raise web.HTTPServiceUnavailable() from None
        if (self.scopes.get(binding) is not entry or result['settings'] != entry['settings']
                or entry['generation'] != generation):
            raise web.HTTPForbidden()
        ws = web.WebSocketResponse(protocols=('bridge-noise-v1',), max_msg_size=32819, compress=False)
        await ws.prepare(request)
        identity = (owner.account_identity(context[0]), binding)
        def current():
            return (owner.authority_matches(context) and self.scopes.get(binding) is entry
                    and generation == owner.access_generations.get(identity, 0))
        if not current():
            await ws.close(code=1008, message=b'access_changed')
            return ws
        channel_id = str(uuid.uuid4())
        channel = Channel(owner, binding, channel_id, decode_key(result['binding']['mobile_public_key']), ws, current)
        channel.pairing_only = result['binding']['status'] != 'active'
        owner.channels[channel_id] = channel
        channel.task = asyncio.create_task(channel.run())
        async def read():
            async for message in ws:
                if message.type != WSMsgType.BINARY:
                    raise ConnectionError('transport closed')
                kind, scope, identity, payload = decode_frame(message.data)
                if kind != 2 or scope != binding or identity != channel_id:
                    raise ValueError('invalid Noise route')
                await channel.queue.put(payload)
        tasks = [channel.task]
        try:
            await asyncio.wait_for(ws.send_bytes(encode_frame(1, binding, channel_id,
                decode_key(result['binding']['gateway_public_key']))), 5)
            tasks.append(asyncio.create_task(read()))
            await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
        finally:
            for task in tasks:
                task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)
            owner.channels.pop(channel_id, None)
            await ws.close()
        return ws

    @staticmethod
    async def stop_process(process):
        if process.stdin:
            process.stdin.close()
        try:
            await asyncio.wait_for(process.wait(), 5)
        except asyncio.TimeoutError:
            process.kill()
            await process.wait()

    async def stop_entry(self, entry):
        await self.stop_process(entry['process'])
        if entry.get('monitor'):
            entry['monitor'].cancel()
            await asyncio.gather(entry['monitor'], return_exceptions=True)

    async def block(self, binding):
        async with self.lock:
            entry = self.scopes.pop(binding, None)
            if entry:
                await self.stop_entry(entry)
                self.owner.transport_changed()

    async def close(self):
        for binding in list(self.scopes):
            await self.block(binding)
        if self.runner:
            await self.runner.cleanup()
            self.runner = None
