"""Account-Web exercises the live private listener with synthetic account authority."""
import asyncio
import json
import re
import sys
import tempfile
import threading
import time
import unittest
import uuid
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock, patch
from urllib.parse import urlencode

import aiohttp

from bridge.api import assets
from bridge.api.cloud_web import adapt_response, is_resource
from bridge.api.httpd import GatewayServer
from bridge.features.network.cloud_web import CloudWeb, WebScope, CHUNK
from bridge.features.network.cloud_account import Controller
from bridge.features.network.cloud_connector import Connector
from bridge.features.notifications.channels import write_json

ROOT = Path(__file__).resolve().parents[1]


class CloudWebTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.server = GatewayServer(('127.0.0.1', 0), Mock(),
            {'auth': {'mode': 'password', 'sessionHours': 0}, 'origins': [], 'localAccess': True}, ROOT / 'web')
        self.origin = 'http://127.0.0.1:' + str(self.server.server_port)
        self.server.origins.add(self.origin)
        self.server.hosts.add(self.origin.removeprefix('http://'))
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.local = aiohttp.ClientSession(cookie_jar=aiohttp.DummyCookieJar())
        self.config = {'origin': 'https://cloud.test', 'account_id': str(uuid.uuid4()), 'gateway_id': str(uuid.uuid4())}
        self.grant = {'allowed': True, 'revision': 1, 'error': ''}
        accounts = SimpleNamespace(config=lambda: self.config, secret=lambda _: {'device_token': 'synthetic'},
                                   web_access_state=lambda _: dict(self.grant))
        self.owner = SimpleNamespace(server=self.server, local_origin=self.origin, local=self.local,
            closed=threading.Event(), accounts=accounts, relay_current=lambda _: True)
        self.web = WebScope(self.owner)
        self.web.config, self.web.token, self.web.origin = dict(self.config), 'synthetic', 'https://cloud.test:18787'
        self.web.revision = 1
        self.session = str(uuid.uuid4())

    async def asyncTearDown(self):
        await self.web.disconnect()
        await self.local.close()
        await asyncio.to_thread(self.server.shutdown)
        self.thread.join(2)
        self.server.server_close()

    def request(self, path='/', **extra):
        return dict(kind='request', stream_id=1, account_id=self.config['account_id'],
            base='/d/' + self.config['gateway_id'], origin=self.web.origin, session_id=self.session,
            csrf='a'*43, expires=int(time.time())+3600, method='GET', path=path, length=0, headers={}, **extra)

    async def proxy(self, path, body=None, method=None):
        request, queue, records, data = self.request(path), asyncio.Queue(), [], bytearray()
        if body is not None:
            payload = json.dumps(body).encode()
            request.update(method='POST', length=len(payload), content_type='application/json')
            await queue.put(payload)
        if method is not None:
            request['method'] = method
        async def send(value, part=None):
            if part is not None:
                data.extend(part)
                await queue.put({'kind': 'credit', 'count': 1})
            else:
                records.append(value)
                if value['kind'] == 'response_start':
                    await queue.put({'kind': 'credit', 'count': 4})
        self.web.send = send
        await queue.put({'kind': 'request_end'})
        await asyncio.wait_for(self.web.forward(request, queue), 10)
        self.assertEqual(records[-1]['kind'], 'response_end', records)
        return next(row for row in records if row['kind'] == 'response_start'), bytes(data)

    async def test_request_deadline_cancels_forwarding_without_replay(self):
        for expired in (False, True):
            with self.subTest(expired=expired):
                request = self.request()
                request['expires'] = int(time.time()) + 10
                cancelled = asyncio.Event()
                async def forward(*_):
                    try:
                        await asyncio.Event().wait()
                    finally:
                        cancelled.set()
                self.web.forward_request = AsyncMock(side_effect=forward)
                self.web.send = AsyncMock()
                self.web.tasks[1] = {'request': request}
                now = request['expires'] + 1 if expired else request['expires'] - .05
                with patch('bridge.features.network.cloud_web.time.time', return_value=now):
                    await asyncio.wait_for(self.web.forward(request, asyncio.Queue()), 2)
                self.assertEqual(self.web.forward_request.await_count, 0 if expired else 1)
                self.assertEqual(cancelled.is_set(), not expired)
                self.web.send.assert_awaited_once_with({'kind': 'stream_error', 'stream_id': 1})
                self.assertNotIn(1, self.web.tasks)

    async def test_external_cancellation_stays_cancellation(self):
        entered, cancelled = asyncio.Event(), asyncio.Event()
        async def forward(*_):
            entered.set()
            try:
                await asyncio.Event().wait()
            finally:
                cancelled.set()
        self.web.forward_request = AsyncMock(side_effect=forward)
        self.web.send = AsyncMock()
        request = self.request()
        task = asyncio.create_task(self.web.forward(request, asyncio.Queue()))
        self.web.tasks[1] = {'request': request, 'task': task}
        await asyncio.wait_for(entered.wait(), 2)
        task.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await task
        self.assertTrue(cancelled.is_set())
        self.web.send.assert_not_awaited()
        self.assertNotIn(1, self.web.tasks)

    async def test_forward_failure_logs_stage_and_type_without_private_details_or_replay(self):
        private = 'private-token-query-and-conversation-content'
        self.web.forward_request = AsyncMock(side_effect=ConnectionError(private))
        self.web.send = AsyncMock()
        request = self.request()
        self.web.tasks[1] = {'request': request}
        with self.assertLogs('bridge.features.network.cloud_web', level='WARNING') as logged:
            await self.web.forward(request, asyncio.Queue())
        self.assertIn('stage=forward error_class=ConnectionError', logged.output[0])
        self.assertNotIn(private, '\n'.join(logged.output))
        self.web.forward_request.assert_awaited_once()
        self.web.send.assert_awaited_once_with({'kind': 'stream_error', 'stream_id': 1})
        self.assertNotIn(1, self.web.tasks)

    async def test_creation_models_keep_selected_project_host_and_entry_through_live_http(self):
        catalog = {'models': [{'id': 'chosen', 'efforts': ['high']}], 'cache': {'identity': 'project-account'}}
        target = self.server.bridge
        target.creation_models.return_value = catalog
        project = 'ssh:example|/home/user/Project with spaces'
        query = urlencode({'kind': 'desktop', 'project': project, 'refresh': 'true'})
        start, raw = await self.proxy('/api/projects/models?' + query)
        self.assertEqual(start['status'], 200, raw)
        self.assertEqual(json.loads(raw), catalog)
        target.creation_models.assert_called_once_with(project, refresh=True, kind='desktop')
        target.create_chat.assert_not_called()

        entry = 'codex:separate'
        separate = target.entries.get.return_value
        separate.creation_models.return_value = {**catalog, 'cache': {'identity': 'separate-account'}}
        query = urlencode({'entry': entry, 'kind': 'cli', 'host': entry, 'path': 'D:/Other Project'})
        start, raw = await self.proxy('/api/projects/models?' + query)
        self.assertEqual(start['status'], 200, raw)
        self.assertEqual(json.loads(raw)['cache']['identity'], 'separate-account')
        target.entries.get.assert_called_once_with(entry)
        separate.creation_models.assert_called_once_with(None, refresh=False, kind='cli', host=entry, path='D:/Other Project')
        separate.create_chat.assert_not_called()

    async def test_codex_directory_and_creation_reach_existing_validation_with_original_request_id(self):
        target = self.server.bridge
        target.project_directories.return_value = {'path': '/project', 'directories': []}
        browse = {'host': 'ssh:example', 'path': '/project', 'hidden': False, 'name': None, 'identity': None}
        start, _ = await self.proxy('/api/projects/browse', browse)
        self.assertEqual(start['status'], 200)
        target.project_directories.assert_called_once_with(**browse)
        target.register_project.return_value = {'key': 'ssh:example|/project'}
        start, _ = await self.proxy('/api/projects', {'host': 'ssh:example', 'path': '/project', 'createDirectory': False})
        self.assertEqual(start['status'], 200)
        target.register_project.assert_called_once_with('/project', False, 'ssh:example')
        target.project_trust.return_value = {'trusted': True}
        start, _ = await self.proxy('/api/projects/trust', {'key': 'ssh:example|/project', 'confirmed': True})
        self.assertEqual(start['status'], 200)
        target.project_trust.assert_called_once_with(key='ssh:example|/project', confirmed=True)
        target.create_chat.return_value = {'id': 'created', 'host': 'ssh:example'}
        identifier = str(uuid.uuid4())
        selection = {'model': 'chosen', 'effort': 'high', 'modelCatalogIdentity': 'project-account'}
        start, raw = await self.proxy('/api/sessions', {'id': identifier, 'project': 'ssh:example|/project', 'title': 'Test', **selection})
        self.assertEqual(start['status'], 200, raw)
        target.create_chat.assert_called_once_with('ssh:example|/project', 'Test', identifier, model_options=selection)

        start, _ = await self.proxy('/api/projects/browse', {**browse, 'arbitrary': 'forbidden'})
        self.assertEqual(start['status'], 400)
        self.assertEqual(target.project_directories.call_count, 1)

    async def test_desktop_creation_routes_keep_provider_and_environment_through_live_http(self):
        manager = self.server.desktop_sessions = Mock()
        manager.for_entry.return_value = manager
        for provider in ('claude', 'deepseek', 'zcode'):
            with self.subTest(provider=provider):
                manager.reset_mock()
                manager.call.return_value = {'models': [{'id': 'chosen'}], 'cache': {'identity': provider}}
                root = '/api/desktop-sessions/' + provider
                start, _ = await self.proxy(root + '/projects')
                self.assertEqual(start['status'], 200)
                query = urlencode({'environment': 'desktop|ssh:example|scope', 'projectKey': 'project', 'refresh': 'true'})
                start, raw = await self.proxy(root + '/create-models?' + query)
                self.assertEqual(start['status'], 200, raw)
                manager.call.assert_called_with(provider, 'create-models', None,
                    {'environment': 'desktop|ssh:example|scope', 'projectKey': 'project', 'refresh': True})
                manager.project_directories.return_value = {'path': '/project', 'directories': []}
                browse = {'environment': 'desktop|ssh:example|scope', 'path': '/project', 'hidden': False, 'name': None, 'identity': None}
                start, _ = await self.proxy(root + '/projects/browse', browse)
                self.assertEqual(start['status'], 200)
                manager.project_directories.assert_called_once_with(provider, **browse)
                manager.register_project.return_value = {'key': 'project'}
                start, _ = await self.proxy(root + '/projects/register', {'environment': browse['environment'], 'path': '/project', 'createDirectory': False})
                self.assertEqual(start['status'], 200)
                manager.register_project.assert_called_once_with(provider, browse['environment'], '/project', False)
                manager.project_trust.return_value = {'trusted': True}
                start, _ = await self.proxy(root + '/projects/trust', {'projectKey': 'project', 'confirmed': True})
                self.assertEqual(start['status'], 200)
                manager.project_trust.assert_called_once_with(provider, projectKey='project', confirmed=True)
                body = {'id': str(uuid.uuid4()), 'projectKey': 'project', 'environment': browse['environment'], 'model': 'chosen', 'modelCatalogIdentity': provider}
                start, _ = await self.proxy(root + '/create', body)
                self.assertEqual(start['status'], 200)
                manager.call.assert_called_with(provider, 'create', None, body)

    async def test_web_and_phone_share_framing_without_business_route_lists(self):
        from relay.http_framing import validate_http_request
        allowed = [('GET', '/api/projects/models'), ('POST', '/api/projects'),
                   ('POST', '/api/projects/browse'), ('POST', '/api/projects/trust')]
        for provider in ('claude', 'deepseek', 'zcode'):
            root = '/api/desktop-sessions/' + provider
            allowed += [('GET', root + '/create-models')]
            allowed += [('POST', root + '/projects/' + action) for action in ('browse', 'register', 'trust')]
        for method, path in allowed:
            with self.subTest(method=method, path=path):
                self.web.validate_request({**self.request(path), 'method': method})
                validate_http_request(method, path)
        forwarded = [('POST', '/api/projects/models'), ('GET', '/api/projects/browse'),
                  ('GET', '/api/projects/trust'), ('GET', '/api/projects/models/extra'),
                  ('PUT', '/api/a-future-resource'), ('PATCH', '/api/accounts')]
        for provider in ('claude', 'deepseek', 'zcode', 'arbitrary'):
            root = '/api/desktop-sessions/' + provider
            forwarded += [('POST', root + '/create-models'), ('GET', root + '/projects/register'),
                       ('GET', root + '/projects/browse'), ('POST', root + '/projects/remove'),
                       ('POST', root + '/install'), ('POST', root + '/scan')]
        forwarded += [('GET', '/api/desktop-sessions/arbitrary/create-models'), ('POST', '/api/desktop-sessions/arbitrary/create')]
        for method, path in forwarded:
            with self.subTest(method=method, path=path):
                self.web.validate_request({**self.request(path), 'method': method})

    async def test_future_api_and_write_bodies_reach_real_http_handler(self):
        from forwarding_fixture import FutureHandler
        self.server.RequestHandlerClass = FutureHandler
        for method in ('POST', 'PUT', 'PATCH', 'DELETE'):
            with self.subTest(method=method):
                start, raw = await self.proxy('/api/future-fixture', {'value': 'forwarded-once'}, method)
                self.assertEqual(start['status'], 200, raw)
                self.assertEqual(json.loads(raw), {'method': method, 'body': {'value': 'forwarded-once'}})
        start, raw = await self.proxy('/api/future-fixture', method='HEAD')
        self.assertEqual((start['status'], start['headers']['Content-Length'], raw), (200, '32', b''))
        for method, body in [('GET', None), ('POST', {})]:
            start, raw = await self.proxy('/api/not-implemented', body, method)
            self.assertEqual((start['status'], json.loads(raw)), (404, {'error': '页面不存在'}))
        start, raw = await self.proxy('/api/auth')
        self.assertEqual(start['status'], 200, raw)

    async def test_live_assets_and_private_auth_cross_the_actual_http_listener(self):
        start, html = await self.proxy('/')
        self.assertEqual(start['status'], 200)
        base = self.request()['base']
        self.assertIn((base + '/cloud-web.js?v=').encode(), html)
        self.assertIn((base + '/bootstrap.js?v=').encode(), html)
        self.assertNotIn(b'src="/bootstrap.js', html)
        self.assertRegex(html, rb'<link rel="manifest" crossorigin="use-credentials" href="' + re.escape(base.encode()) + rb'/manifest.webmanifest')
        theme_urls = re.findall(rb'data-icon-(?:light|dark)="([^"]+)"', html)
        self.assertTrue(theme_urls)
        self.assertTrue(all(url.startswith((base + '/').encode()) for url in theme_urls), theme_urls)
        self.assertIn(self.web.origin + base + '/html-preview-shell', start['headers']['Content-Security-Policy'])
        _, raw = await self.proxy('/api/auth')
        auth = json.loads(raw)
        self.assertTrue(auth['authenticated'])
        self.assertEqual(auth['csrf'], 'a'*43)
        self.assertNotIn('cookieName', auth)
        token, local, _ = self.web.sessions[self.session]
        self.assertNotEqual(auth['csrf'], local['csrf'])
        self.web.forget(self.session)
        self.assertIsNone(self.server.auth.get(token))

    async def test_updates_stream_keeps_cloud_web_scope_and_coexists_with_reads_until_access_revoked(self):
        revision = 1
        manager = self.server.desktop_sessions = Mock()
        manager.clients_status.side_effect = lambda: {'clients': [], 'revision': revision}
        queues, received, closed = {}, {}, asyncio.Event()

        async def send_str(raw):
            value = json.loads(raw)
            if value['kind'] == 'credit':
                return
            await received[value['stream_id']].put(value)
            if value['kind'] == 'response_start':
                await queues[value['stream_id']].put({'kind': 'credit', 'count': 4})

        async def send_bytes(raw):
            self.assertEqual(raw[0], 1)
            stream_id = int.from_bytes(raw[1:9], 'big')
            await received[stream_id].put(raw[9:])
            await queues[stream_id].put({'kind': 'credit', 'count': 1})

        async def close():
            self.web.ws.closed = True
            closed.set()

        self.web.ws = SimpleNamespace(closed=False, send_str=send_str, send_bytes=send_bytes, close=close)

        async def start(stream_id, path, body=None):
            request = self.request(path)
            request['stream_id'] = stream_id
            queues[stream_id], received[stream_id] = asyncio.Queue(), asyncio.Queue()
            if body is not None:
                payload = json.dumps(body).encode()
                request.update(method='POST', length=len(payload), content_type='application/json')
                await queues[stream_id].put(payload)
            await queues[stream_id].put({'kind': 'request_end'})
            task = asyncio.create_task(self.web.forward(request, queues[stream_id]))
            self.web.tasks[stream_id] = {'task': task, 'request': request}
            return task

        buffer = bytearray()

        async def next_event():
            while True:
                while b'\n\n' in buffer:
                    frame, _, remaining = buffer.partition(b'\n\n')
                    buffer[:] = remaining
                    if frame.startswith(b'data: '):
                        return json.loads(frame[6:])
                part = await asyncio.wait_for(received[1].get(), 3)
                self.assertIsInstance(part, bytes)
                buffer.extend(part)

        watcher = asyncio.create_task(self.web.watch())
        try:
            stream = await start(1, '/api/updates', {'specs': [{'kind': 'clients'}]})
            response = await asyncio.wait_for(received[1].get(), 3)
            self.assertEqual((response['kind'], response['status']), ('response_start', 200))
            self.assertEqual(response['headers']['Content-Type'], 'text/event-stream')
            self.assertNotIn('Content-Length', response['headers'])
            self.assertEqual(await next_event(), {'changed': [0], 'unavailable': []})
            revision = 2
            self.assertEqual(await next_event(), {'changed': [0], 'unavailable': []})
            self.assertFalse(stream.done())

            ordinary = await start(2, '/api/clients')
            response = await asyncio.wait_for(received[2].get(), 3)
            self.assertEqual(response['status'], 200)
            body = bytearray()
            while True:
                part = await asyncio.wait_for(received[2].get(), 3)
                if isinstance(part, dict):
                    self.assertEqual(part['kind'], 'response_end')
                    break
                body.extend(part)
            await asyncio.wait_for(ordinary, 3)
            self.assertEqual(json.loads(body), {'clients': [], 'revision': 2})
            self.assertFalse(stream.done(), 'ordinary reads must not close the update stream')

            token = self.web.sessions[self.session][0]
            self.grant.update(allowed=False, revision=2)
            result = await asyncio.wait_for(asyncio.gather(stream, return_exceptions=True), 3)
            self.assertIsInstance(result[0], asyncio.CancelledError)
            await asyncio.wait_for(closed.wait(), 3)
            self.assertTrue(self.web.ws.closed)
            self.assertIsNone(self.server.auth.get(token))
            self.assertFalse(self.web.tasks)
            with self.assertRaises(PermissionError):
                self.web.validate_request(self.request('/api/updates'))
            manager.toggle_client.assert_not_called()
            self.server.bridge.create_chat.assert_not_called()
        finally:
            watcher.cancel()
            await asyncio.gather(watcher, return_exceptions=True)
            await self.web.disconnect()

    async def test_light_and_dark_install_manifests_keep_the_account_computer_scope(self):
        base = self.request()['base']
        for path in ('/manifest.webmanifest', '/manifest-dark.webmanifest'):
            with self.subTest(path=path):
                start, raw = await self.proxy(path)
                self.assertEqual(start['status'], 200, raw)
                manifest = json.loads(raw)
                for field in ('id', 'scope', 'start_url'):
                    self.assertEqual(manifest[field], base + '/')
                self.assertTrue(manifest['icons'])
                for icon in manifest['icons']:
                    self.assertTrue(icon['src'].startswith(base + '/'), icon['src'])

    async def test_disabled_gate_never_looks_up_transport_or_starts_helper(self):
        self.grant['allowed'] = False
        self.owner.accounts.device_request = Mock(side_effect=AssertionError('cloud network used'))
        web = CloudWeb(self.owner)
        with patch('asyncio.create_subprocess_exec', new_callable=AsyncMock) as start:
            await web.prepare(str(uuid.uuid4()))
        self.owner.accounts.device_request.assert_not_called()
        start.assert_not_awaited()
        with self.assertRaises(PermissionError):
            self.web.validate_request(self.request())
        self.assertEqual(self.web.sessions, {})

    async def test_revoking_access_invalidates_live_sessions_and_pending_streams(self):
        await self.proxy('/api/auth')
        token = self.web.sessions[self.session][0]
        phone_token, _ = self.server.auth.new_session('127.0.0.1', 'Synthetic paired phone', remember=False)
        waiting = asyncio.create_task(asyncio.Event().wait())
        self.web.tasks[2] = {'task': waiting, 'request': {**self.request(), 'stream_id': 2}}
        async def close():
            self.assertIsNone(self.server.auth.get(token))
            self.assertTrue(waiting.cancelled())
        self.web.ws = SimpleNamespace(closed=False, close=AsyncMock(side_effect=close))
        self.grant.update(allowed=False, revision=2)
        await self.web.disconnect()
        self.assertEqual(self.web.sessions, {})
        self.assertIsNotNone(self.server.auth.get(phone_token))
        self.grant.update(allowed=True, revision=3)
        self.assertFalse(self.web.current(), 're-enabling must not restore an old connection')

    async def test_disable_during_transport_lookup_cannot_start_a_stale_helper(self):
        scope = str(uuid.uuid4())
        def transport(*_):
            self.grant.update(allowed=True, revision=3)
            return {**self.config, 'device_id': self.config['gateway_id'], 'protocol': 'vnt-v1',
                    'web_origin': self.web.origin, 'web_session_id': self.session,
                    'settings': {'scope_id': scope, 'role': 'gateway', 'service': 'bridge.web.v1', 'generation': 1}}
        self.owner.accounts.device_request = transport
        web = CloudWeb(self.owner)
        with patch('asyncio.create_subprocess_exec', new_callable=AsyncMock) as start:
            with self.assertRaises(PermissionError):
                await web.prepare(scope)
        start.assert_not_awaited()
        self.assertEqual(web.scopes, {})

    async def test_permission_is_checked_again_after_body_before_local_dispatch(self):
        queue = asyncio.Queue()
        await queue.put({'kind': 'request_end'})
        self.grant.update(allowed=False, revision=2)
        with patch.object(self.local, 'request') as local_request:
            with self.assertRaises(PermissionError):
                await self.web.forward_request(self.request(), queue)
            local_request.assert_not_called()
        self.assertEqual(self.web.sessions, {})

    async def check_transport_retirement(self, trigger):
        from aiohttp import web
        self.web.scope_id = str(uuid.uuid4())
        self.web.web_session_id, self.web.generation = self.session, 1
        self.owner.accounts.device_request = Mock(return_value={
            'settings': {'generation': 1}, 'web_session_id': self.session})
        app = web.Application()
        app.router.add_get('/bridge-web-vnt', self.web.accept)
        runner = web.AppRunner(app)
        await runner.setup()
        site = web.TCPSite(runner, '127.0.0.1', 0)
        await site.start()
        port = site._server.sockets[0].getsockname()[1]
        process = await asyncio.create_subprocess_exec(sys.executable, '-c',
            'import sys; sys.stdin.buffer.read()', stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE)
        manager = CloudWeb(self.owner)
        manager.scopes[self.web.scope_id] = {'scope': self.web, 'runner': runner,
            'process': process, 'drain': asyncio.create_task(process.stdout.read()), 'settings': {}}
        watcher = asyncio.create_task(manager.run(None))
        try:
            if trigger == 'timeout':
                self.web.connect_deadline = time.monotonic() - 1
            else:
                headers = {'X-Bridge-Local': self.web.local_credential, 'X-Bridge-Scope': self.web.scope_id,
                           'X-Bridge-Generation': '1'}
                async with self.local.ws_connect(f'http://127.0.0.1:{port}/bridge-web-vnt',
                        protocols=('bridge-web-proxy-v1',), headers=headers) as ws:
                    if trigger == 'logout':
                        await ws.send_json({'kind': 'close_session', 'session_id': self.session})
                        await asyncio.wait_for(ws.receive(), 3)
            await asyncio.wait_for(process.wait(), 3)
            # Process exit precedes listener cleanup; wait for the whole retirement.
            await asyncio.wait_for(manager.lock.acquire(), 3)
            manager.lock.release()
            self.assertEqual(process.returncode, 0, 'helper must exit through stdin EOF')
            self.assertFalse(self.web.current())
            self.assertNotIn(self.web.scope_id, manager.scopes)
            with self.assertRaises(OSError):
                await asyncio.open_connection('127.0.0.1', port)
        finally:
            watcher.cancel()
            await asyncio.gather(watcher, return_exceptions=True)

    async def test_web_disconnect_releases_helper_and_private_listener(self):
        await self.check_transport_retirement('disconnect')

    async def test_web_logout_releases_helper_and_private_listener(self):
        await self.check_transport_retirement('logout')

    async def test_web_unconnected_scope_expires_and_releases_helper(self):
        await self.check_transport_retirement('timeout')

    async def test_desktop_control_disconnects_real_web_sessions_only(self):
        with tempfile.TemporaryDirectory() as directory:
            controller = Controller(directory)
            write_json(controller.path, {**self.config, 'login': 'synthetic', 'enabled': True})
            controller.secret = lambda _: {'device_token': 'synthetic'}
            change = {'action': 'web-access', **self.config, 'allowed': True, 'expected_revision': 0}
            controller.control(change)
            connector = Connector(directory, None)
            try:
                connector.accounts = self.owner.accounts = controller
                self.web.config = controller.config()
                connector.web, connector.loop = self.web, asyncio.get_running_loop()
                self.web.blocked = connector.blocked_web_scopes
                connector.channels = {'phone-channel': object()}
                await self.proxy('/api/auth')
                token = self.web.sessions[self.session][0]
                self.web.ws = SimpleNamespace(closed=False, close=AsyncMock())
                result = await asyncio.to_thread(connector.control, {**change, 'allowed': False, 'expected_revision': 1})
                self.assertFalse(result['web_access']['allowed'])
                self.assertIsNone(self.server.auth.get(token))
                self.web.ws.close.assert_awaited()
                self.assertEqual(set(connector.channels), {'phone-channel'})
                self.assertEqual(connector.policy_generation, 0)
                await asyncio.to_thread(connector.control, {**change, 'expected_revision': 2})
                self.assertTrue(self.web.wake.is_set())
                self.assertFalse(self.web.current())
            finally:
                connector.notifications.close()

    async def test_boundaries_keep_account_authority_and_header_framing(self):
        good = self.request('/app.js?v=abcd&bridge_retry=1')
        good['headers'] = {'If-None-Match': '"previous"'}
        self.web.validate_request(good)
        for path in ('/api/cloud', '/api/login', '/api/connection/prove', '/app.js?other=1'):
            self.web.validate_request({**good, 'path': path})
        for changes in ({'path': 'https://elsewhere.test/'}, {'path': '/api/projects/\tmodels'},
                        {'path': '/api//projects/models'}, {'path': '/api/../private'},
                        {'path': '/%2e%2e/app.js'}, {'method': 'GET\r\nInjected: value'},
                        {'account_id': str(uuid.uuid4())}, {'origin': 'https://elsewhere.test'},
                        {'length': 1}, {'headers': {'Authorization': 'Bearer forbidden'}},
                        {'headers': {'If-None-Match': 'bad\r\nheader'}}, {'expires': int(time.time())-1}):
            with self.subTest(changes=changes), self.assertRaises((ValueError, PermissionError)):
                self.web.validate_request({**good, **changes})

    async def test_live_source_change_updates_html_version_without_server_copy(self):
        with tempfile.TemporaryDirectory() as directory:
            web = Path(directory)
            (web/'index.html').write_text('<html><head><script src="/app.js"></script></head></html>')
            (web/'app.js').write_text('window.version=1;')
            (web/'cloud.js').write_text('/* adapter */')
            routes = {'/': ('index.html','text/html'), '/app.js': ('app.js','text/javascript'), '/cloud-web.js': ('cloud.js','text/javascript')}
            server = SimpleNamespace(web_dir=web)
            with patch.dict(assets.STATIC, routes):
                def current():
                    return adapt_response(server, '/', assets.served_asset_bytes(web, '/'), {}, self.request())[0]
                first = current()
                (web/'app.js').write_text('window.version=2;')
                second = current()
                self.assertNotEqual(first, second)
                self.assertIn(assets.current_version(web, '/app.js').encode(), second)

    async def test_manifest_scopes_every_computer_and_resource_allowlist(self):
        _, raw = await self.proxy('/manifest.webmanifest')
        manifest = json.loads(raw)
        self.assertEqual(manifest['start_url'], self.request()['base']+'/')
        self.assertTrue(all(i['src'].startswith(self.request()['base']+'/') for i in manifest['icons']))
        self.assertFalse(is_resource('/hosts/cloud-web.js'))
        self.assertFalse(is_resource('/vendor/pdfjs/../../secrets'))

    async def test_revocation_cancels_only_matching_browser(self):
        one, two = asyncio.create_task(asyncio.sleep(10)), asyncio.create_task(asyncio.sleep(10))
        self.web.tasks = {1: {'task': one, 'request': {'session_id': self.session}},
                          2: {'task': two, 'request': {'session_id': str(uuid.uuid4())}}}
        self.web.forget(self.session)
        await asyncio.sleep(0)
        self.assertTrue(one.cancelled())
        self.assertFalse(two.done())
