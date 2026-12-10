"""Account-Web requests, isolated from phone pairing and the encrypted relay."""
import asyncio
import hmac
import json
import logging
import re
import secrets
import struct
import time
import uuid
from contextlib import suppress
from urllib.parse import urlsplit

from relay.protocol import MAX_BODY, content_type, download_headers
from relay.http_framing import validate_http_request

PROTOCOL = 'bridge-web-proxy-v1'
CHUNK = 32768
WINDOW = 4
LOG = logging.getLogger(__name__)


class WebScope:
    def __init__(self, owner):
        self.owner = owner
        self.ws = None
        self.tasks = {}
        self.sessions = {}
        self.lock = asyncio.Lock()
        self.config = {}
        self.token = ''
        self.origin = ''
        self.revision = 0
        self.blocked = getattr(owner, 'blocked_web_scopes', set())
        self.wake = asyncio.Event()
        self.scope_id = ''
        self.web_session_id = ''
        self.generation = 0
        self.local_credential = secrets.token_urlsafe(32)
        self.retired = False
        self.connect_deadline = time.monotonic() + 60

    def denied(self, config):
        return tuple(config.get(key) for key in ('origin', 'account_id', 'gateway_id')) in self.blocked

    def current(self):
        grant = self.owner.accounts.web_access_state(self.config)
        return (not self.retired and (self.connect_deadline is None or time.monotonic() < self.connect_deadline)
                and not self.denied(self.config) and grant['allowed'] is True and grant['revision'] == self.revision
                and not self.owner.closed.is_set() and self.config == self.owner.accounts.config()
                and self.owner.relay_current(self.config)
                and self.token == self.owner.accounts.secret(self.config).get('device_token'))

    async def send(self, value, data=None):
        async with self.lock:
            if not self.ws or self.ws.closed or not self.current():
                raise ConnectionError('cloud Web disconnected')
            if data is None:
                await asyncio.wait_for(self.ws.send_str(json.dumps(value, separators=(',', ':'))), 10)
            else:
                await asyncio.wait_for(self.ws.send_bytes(b'\1' + struct.pack('>Q', value) + data), 10)

    def forget(self, session_id):
        entry = self.sessions.pop(session_id, None)
        if entry:
            self.owner.server.auth.logout(entry[0])
        for stream in list(self.tasks.values()):
            if stream['request']['session_id'] == session_id:
                stream['task'].cancel()

    async def disconnect(self):
        for session_id in list(self.sessions):
            self.forget(session_id)
        pending = [entry['task'] for entry in list(self.tasks.values())]
        for task in pending:
            task.cancel()
        await asyncio.gather(*pending, return_exceptions=True)
        if self.ws and not self.ws.closed:
            with suppress(TimeoutError, ConnectionError):
                await asyncio.wait_for(self.ws.close(), 3)

    def validate_request(self, request):
        if not self.current():
            raise PermissionError('desktop Web access required')
        if (request.get('account_id') != self.config['account_id']
                or request.get('base') != '/d/' + self.config['gateway_id']
                or request.get('origin') != self.origin):
            raise PermissionError('Web account scope mismatch')
        uuid.UUID(request['session_id'])
        if self.web_session_id and request['session_id'] != self.web_session_id:
            raise PermissionError('Web session scope mismatch')
        if not re.fullmatch(r'[A-Za-z0-9_-]{43}', request['csrf']):
            raise ValueError('invalid Web CSRF')
        if type(request['expires']) is not int or not time.time() < request['expires'] <= time.time() + 13 * 3600:
            raise ValueError('invalid Web session expiry')
        path, method, length = request['path'], request['method'], request['length']
        validate_http_request(method, path, length)
        if request.get('content_type'):
            content_type(request['content_type'])
        headers = dict(request.get('headers') or {})
        validator = headers.pop('If-None-Match', '')
        if not isinstance(validator, str) or len(validator) > 256 or any(ord(c) < 32 or ord(c) > 126 for c in validator):
            raise ValueError('invalid cache validator')
        download_headers(headers)

    async def forward(self, request, queue):
        stream_id = request['stream_id']
        stage = 'validation'
        try:
            self.validate_request(request)
            stage = 'forward'
            await asyncio.wait_for(self.forward_request(request, queue), request['expires'] - time.time())
        except asyncio.CancelledError:
            raise
        except Exception as error:
            LOG.warning('cloud_web_forward_failed stage=%s error_class=%s', stage, type(error).__name__)
            # A lost socket cannot receive an error; still retire the local task.
            with suppress(Exception):
                await self.send({'kind': 'stream_error', 'stream_id': stream_id})
        finally:
            self.tasks.pop(stream_id, None)

    async def forward_request(self, request, queue):
        sid, stream_id, length = request['session_id'], request['stream_id'], request['length']
        async def receive():
            return await asyncio.wait_for(queue.get(), 45)
        async def control(kind, **extra):
            await self.send({'kind': kind, 'stream_id': stream_id, **extra})
        body = bytearray()
        if length:
            await control('credit', count=WINDOW)
        while True:
            value = await receive()
            if isinstance(value, bytes):
                body.extend(value)
                if len(body) > length:
                    raise ValueError('Web request length exceeded')
                if len(body) < length:
                    await control('credit', count=1)
            elif value.get('kind') == 'request_end' and len(body) == length:
                break
            else:
                raise ValueError('invalid Web request body')
        if not self.current():
            raise PermissionError('Web account changed')
        for session_id, (_, _, expires) in list(self.sessions.items()):
            if expires <= time.time():
                self.forget(session_id)
        if sid not in self.sessions:
            if len(self.sessions) >= 32:
                raise ValueError('Web session capacity')
            token, session = self.owner.server.auth.new_session('127.0.0.1', 'Cloud account Web', remember=False)
            session['expires'] = min(session['expires'] or request['expires'], request['expires'])
            self.sessions[sid] = token, session, request['expires']
        token, session, _ = self.sessions[sid]
        if not self.owner.server.auth.get(token) or not self.owner.server.auth.permitted('127.0.0.1'):
            raise PermissionError('local Web session revoked')
        headers = {'Cookie': self.owner.server.auth.cookie_name + '=' + token,
                   'Origin': self.owner.local_origin, 'X-CSRF-Token': session['csrf'],
                   'Accept-Encoding': 'identity', **(request.get('headers') or {})}
        if request.get('content_type'):
            headers['Content-Type'] = request['content_type']
        # A rejected write can leave its body unread in the upstream handler.
        # Only this cloud hop closes; browser and relay sessions stay alive.
        if body:
            headers['Connection'] = 'close'
        path = urlsplit(request['path']).path
        # Auth and fixed resources are adapted; their validators describe the adapted bytes.
        adapted = path == '/api/auth' or self.owner.server.cloud_web_resource(path)
        if adapted:
            for name in ('If-None-Match', 'If-Range', 'Range'):
                headers.pop(name, None)
        async with self.owner.local.request(request['method'], self.owner.local_origin + request['path'],
                headers=headers, data=bytes(body) if body else None,
                allow_redirects=False) as response:
            if 300 <= response.status < 400 and response.status != 304:
                raise PermissionError('Web redirects forbidden')
            names = ('Content-Type', 'Content-Length', 'Content-Disposition', 'ETag', 'Cache-Control',
                     'Content-Range', 'Accept-Ranges', 'Content-Security-Policy', 'X-Frame-Options')
            result_headers = {k: response.headers[k] for k in names if k in response.headers}
            decorated = None
            if adapted and response.status == 200 and request['method'] != 'HEAD':
                raw = bytearray()
                async for part in response.content.iter_chunked(CHUNK):
                    raw.extend(part)
                    if len(raw) > MAX_BODY:
                        raise ValueError('Web asset too large')
                decorated, result_headers = self.owner.server.cloud_web_response(path, bytes(raw), result_headers,
                    {**request, 'local_origin': self.owner.local_origin})
            await control('response_start', status=response.status, headers=result_headers)
            async def chunks():
                if decorated is not None:
                    for offset in range(0, len(decorated), CHUNK):
                        yield decorated[offset:offset + CHUNK]
                else:
                    async for part in response.content.iter_chunked(CHUNK):
                        yield part
            credits, transferred = 0, 0
            events = result_headers.get('Content-Type', '').startswith('text/event-stream')
            async for part in chunks():
                transferred += len(part)
                if not events and transferred > MAX_BODY:
                    raise ValueError('Web response too large')
                if not credits:
                    value = await receive()
                    if not isinstance(value, dict) or value.get('kind') != 'credit' or type(value.get('count')) is not int or not 1 <= value['count'] <= WINDOW:
                        raise ValueError('invalid Web response credit')
                    credits = value['count']
                credits -= 1
                await self.send(stream_id, part)
            await control('response_end')

    async def accept(self, request):
        import aiohttp
        from aiohttp import web
        if (request.headers.get('Origin') or not self.current()
                or not hmac.compare_digest(request.headers.get('X-Bridge-Local', '').encode(),
                                           self.local_credential.encode())
                or request.headers.get('X-Bridge-Scope') != self.scope_id
                or request.headers.get('X-Bridge-Generation') != str(self.generation)
                or self.ws and not self.ws.closed):
            raise web.HTTPForbidden()
        # Opening a new application stream always checks current cloud authority.
        result = await asyncio.to_thread(self.owner.accounts.device_request,
            '/v1/transport/gateway/' + self.scope_id, 'POST', {})
        if (result.get('settings', {}).get('generation') != self.generation
                or result.get('web_session_id') != self.web_session_id or not self.current()):
            raise web.HTTPForbidden()
        ws = web.WebSocketResponse(protocols=(PROTOCOL,), compress=False, max_msg_size=CHUNK + 10,
                                   heartbeat=20, autoping=True)
        await ws.prepare(request)
        self.ws = ws
        self.connect_deadline = None
        try:
            await self.receive(ws)
        finally:
            # This scope belongs to one cloud-owned browser connection. A new
            # connection requires a fresh authenticated transport_ready event.
            self.retired = True
            await self.disconnect()
            self.ws = None
        return ws

    async def receive(self, ws):
        import aiohttp
        async for message in ws:
            if not self.current():
                return
            if message.type == aiohttp.WSMsgType.BINARY:
                data = message.data
                if not 9 < len(data) <= CHUNK + 9 or data[0] != 1:
                    raise ValueError('invalid Web frame')
                stream_id, value = struct.unpack('>Q', data[1:9])[0], data[9:]
            elif message.type == aiohttp.WSMsgType.TEXT:
                if len(message.data) > 16384:
                    raise ValueError('Web control limit')
                value = json.loads(message.data)
                if not isinstance(value, dict):
                    raise ValueError('invalid Web control')
                if value.get('kind') == 'close_session':
                    self.forget(value['session_id'])
                    if value['session_id'] == self.web_session_id:
                        self.retired = True
                        return
                    continue
                stream_id = value.get('stream_id')
            else:
                if message.type in (aiohttp.WSMsgType.CLOSE, aiohttp.WSMsgType.CLOSED, aiohttp.WSMsgType.ERROR):
                    return
                raise ValueError('invalid Web frame type')
            if type(stream_id) is not int or not 0 < stream_id < 2 ** 53:
                raise ValueError('invalid Web stream ID')
            if isinstance(value, dict) and value.get('kind') == 'request':
                if stream_id in self.tasks or len(self.tasks) >= 64:
                    raise ValueError('Web stream capacity')
                queue = asyncio.Queue(WINDOW + 4)
                task = asyncio.create_task(self.forward(value, queue))
                self.tasks[stream_id] = {'task': task, 'queue': queue, 'request': value}
            elif stream_id in self.tasks:
                stream = self.tasks[stream_id]
                if isinstance(value, dict) and value.get('kind') == 'cancel':
                    stream['task'].cancel()
                elif stream['queue'].full():
                    stream['task'].cancel()
                else:
                    stream['queue'].put_nowait(value)
    async def watch(self):
        while not self.owner.closed.is_set():
            try:
                current = not self.ws or self.current()
            except Exception:
                current = False
            if not current:
                await self.disconnect()
            for sid, (_, _, expires) in list(self.sessions.items()):
                if expires <= time.time():
                    self.forget(sid)
            await asyncio.sleep(1)


class CloudWeb:
    """Owns one fixed local application ingress per authenticated browser scope."""
    def __init__(self, owner):
        self.owner = owner
        self.scopes = {}
        self.wake = asyncio.Event()
        self.lock = asyncio.Lock()

    async def prepare(self, scope_id):
        from aiohttp import web
        from bridge.features.network.cloud_transport import Transport, helper_path
        import subprocess
        import os
        async with self.lock:
            config = dict(self.owner.accounts.config())
            grant = self.owner.accounts.web_access_state(config)
            if not grant['allowed'] or not self.owner.relay_current(config):
                return
            result = await asyncio.to_thread(self.owner.accounts.device_request,
                '/v1/transport/gateway/' + scope_id, 'POST', {})
            settings = result.get('settings', {})
            if (result.get('protocol') != 'vnt-v1' or result.get('origin') != config['origin']
                    or result.get('account_id') != config['account_id'] or result.get('device_id') != config['gateway_id']
                    or settings.get('scope_id') != scope_id or settings.get('role') != 'gateway'
                    or settings.get('service') != 'bridge.web.v1' or not result.get('web_session_id')):
                raise PermissionError('Web transport scope mismatch')
            old = self.scopes.get(scope_id)
            if (old and old['settings'] == settings and old['process'].returncode is None
                    and old['scope'].current()):
                return
            if old:
                await self.stop(self.scopes.pop(scope_id))
            elif len(self.scopes) >= 64:
                raise ValueError('Web transport capacity')
            scope = WebScope(self.owner)
            scope.config, scope.token, scope.origin, scope.revision = config, self.owner.accounts.secret(config)['device_token'], result['web_origin'], grant['revision']
            scope.scope_id, scope.web_session_id, scope.generation = scope_id, result['web_session_id'], settings['generation']
            if not scope.current():
                raise PermissionError('Web authorization changed')
            app = web.Application(client_max_size=CHUNK)
            app.router.add_get('/bridge-web-vnt', scope.accept)
            runner = web.AppRunner(app, access_log=None)
            await runner.setup()
            site = web.TCPSite(runner, '127.0.0.1', 0)
            await site.start()
            executable = helper_path()
            if not executable:
                await runner.cleanup()
                raise RuntimeError('VNT helper unavailable')
            options = {'creationflags': subprocess.CREATE_NO_WINDOW} if os.name == 'nt' else {}
            process = await asyncio.create_subprocess_exec(str(executable), stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL, limit=8192, **options)
            try:
                process.stdin.write((json.dumps({'settings': settings, 'service_port': site._server.sockets[0].getsockname()[1],
                                                 'local_credential': scope.local_credential}) + '\n').encode())
                await process.stdin.drain()
                ready = json.loads(await asyncio.wait_for(process.stdout.readline(), 30))
                if ready.get('ready') is not True or not scope.current():
                    raise PermissionError('Web transport invalidated')
                async def drain():
                    async for _ in process.stdout:
                        pass
                self.scopes[scope_id] = {'scope': scope, 'runner': runner, 'process': process,
                                         'settings': settings, 'drain': asyncio.create_task(drain())}
            except BaseException:
                await Transport.stop_process(process)
                await runner.cleanup()
                raise

    async def stop(self, entry):
        from bridge.features.network.cloud_transport import Transport
        await entry['scope'].disconnect()
        await Transport.stop_process(entry['process'])
        entry['drain'].cancel()
        await asyncio.gather(entry['drain'], return_exceptions=True)
        await entry['runner'].cleanup()

    async def disconnect(self):
        async with self.lock:
            for scope_id in list(self.scopes):
                await self.stop(self.scopes.pop(scope_id))

    async def run(self, remote):
        try:
            while not self.owner.closed.is_set():
                for scope_id, entry in list(self.scopes.items()):
                    if not entry['scope'].current() or entry['process'].returncode is not None:
                        async with self.lock:
                            if self.scopes.get(scope_id) is entry:
                                self.scopes.pop(scope_id)
                                await self.stop(entry)
                self.wake.clear()
                try:
                    await asyncio.wait_for(self.wake.wait(), 1)
                except asyncio.TimeoutError:
                    pass
        finally:
            await self.disconnect()
