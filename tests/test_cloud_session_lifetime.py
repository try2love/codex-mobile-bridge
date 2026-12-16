"""Cloud sessions use real loopback HTTP with synthetic bindings, never accounts."""
import asyncio
import base64
import json
import tempfile
import threading
import time
import unittest
import uuid
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock, patch

import aiohttp

from bridge.app.cloud import create_cloud_server
from bridge.features.auth.auth import Auth
from bridge.features.network.cloud_account import scope
from bridge.features.network.cloud_connector import Connector, validate_request
from bridge.features.notifications.channels import write_json
from bridge.features.sessions.display_preferences import DisplayPreferences


ROOT = Path(__file__).resolve().parents[1]


class CloudSessionLifetimeTests(unittest.IsolatedAsyncioTestCase):
    async def test_cloud_cache_identity_survives_listener_restart_and_separates_authority(self):
        self.connector.secret = {'control_private': base64.b64encode(b'\x07' * 32).decode()}
        self.connector.configure_local_auth()
        initial = dict(self.server.auth.session_sync)
        self.assertNotEqual(initial, self.gateway.auth.session_sync)
        self.assertIsNone(self.server.auth.path)
        replacement = create_cloud_server(self.gateway)
        try:
            self.connector.server = replacement
            self.connector.configure_local_auth()
            self.assertEqual(initial, replacement.auth.session_sync)
            for field in ('origin', 'account_id', 'gateway_id'):
                self.connector.config = {**self.config, field: 'https://other.example.test' if field == 'origin' else str(uuid.uuid4())}
                self.connector.configure_local_auth()
                self.assertNotEqual(initial, replacement.auth.session_sync, field)
            self.connector.config = dict(self.config)
            self.connector.secret['control_private'] = base64.b64encode(b'\x08' * 32).decode()
            self.connector.configure_local_auth()
            self.assertNotEqual(initial, replacement.auth.session_sync)
        finally:
            self.connector.server = self.server
            replacement.server_close()

    async def test_directory_upload_30_mib_uses_bounded_requests_and_live_gateway_policy(self):
        import hashlib
        from urllib.parse import urlencode
        from bridge.features.network.cloud_connector import validate_request
        from bridge.features.workspace.workspace import operate, UPLOAD_CHUNK
        from relay.protocol import MAX_BODY
        self.assertEqual(MAX_BODY, 20 * 1024 * 1024)
        target = self.directory / 'upload-target'; target.mkdir()
        self.server.transfer_directory = self.directory
        bridge = SimpleNamespace(workspace=lambda thread, action, params: operate(str(target), action, params))
        bridge.for_host = lambda host: bridge
        self.server.bridge = bridge
        start, _ = await self.forward_raw('POST', '/api/file-transfer', b'{"clickDownloadMiB":60}')
        self.assertEqual(start['status'], 200)
        thread, identifier = str(uuid.uuid4()), str(uuid.uuid4())
        total = 30 * UPLOAD_CHUNK
        async def send(action, body=b'', offset=0, digest='0' * 64):
            path = '/api/sessions/' + thread + '/workspace/upload?' + urlencode(dict(path='large.bin',
                uploadId=identifier, uploadAction=action, total=total, offset=offset, digest=digest))
            validate_request({'kind': 'request', 'id': str(uuid.uuid4()), 'method': 'POST', 'path': path,
                              'content_type': 'application/octet-stream', 'headers': {}, 'length': len(body)})
            self.assertLessEqual(len(body), UPLOAD_CHUNK)
            head, raw = await self.forward_raw('POST', path, body)
            return head['status'], json.loads(raw)
        status, result = await send('start'); self.assertEqual(status, 200, result)
        block, chain, complete = b'x' * UPLOAD_CHUNK, bytes(32), hashlib.sha256()
        digest = hashlib.sha256(block).digest()
        for index in range(30):
            status, result = await send('append', block, index * UPLOAD_CHUNK, digest.hex())
            self.assertEqual(status, 200, result)
            complete.update(block); chain = hashlib.sha256(chain + digest).digest()
        self.assertFalse((target / 'large.bin').exists())
        status, result = await send('finish', offset=total, digest=chain.hex())
        self.assertEqual(status, 200, result); self.assertEqual(result['sha256'], complete.hexdigest())
        actual = hashlib.sha256()
        with (target / 'large.bin').open('rb') as stream:
            for part in iter(lambda: stream.read(UPLOAD_CHUNK), b''): actual.update(part)
        self.assertEqual(actual.hexdigest(), complete.hexdigest())
        identifier = str(uuid.uuid4())
        self.assertEqual((await send('start'))[0], 200)
        self.assertEqual((await self.forward_raw('POST', '/api/file-transfer', b'{"clickDownloadMiB":10}'))[0]['status'], 200)
        self.assertEqual((await send('append', block, digest=digest.hex()))[0], 400)
        self.assertEqual((await send('cancel'))[0], 200)
        self.assertEqual(list(target.glob('.bridge-upload-*')), [])

    async def asyncSetUp(self):
        (ROOT / '.tmp').mkdir(exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)
        self.gateway = SimpleNamespace(bridge=Mock(), web_dir=ROOT / 'web',
            auth=Auth({'mode': 'none', 'sessionHours': 12}),
            display_preferences=DisplayPreferences(self.directory),
            ui_language_path=self.directory / 'ui-language.json',
            slots=threading.BoundedSemaphore(48), terminal_sockets=threading.BoundedSemaphore(8))
        self.connector = Connector(self.directory, self.gateway)
        self.server = create_cloud_server(self.gateway)
        self.connector.server = self.server
        self.connector.local_origin = 'http://127.0.0.1:' + str(self.server.server_port)
        self.worker = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.worker.start()
        self.local = aiohttp.ClientSession(cookie_jar=aiohttp.DummyCookieJar(), trust_env=False)
        self.connector.local = self.local
        # Response-close flow control has its own tests; only skip that final wait.
        self.connector.wait_response_close = AsyncMock()
        self.config = {'origin': 'https://cloud.example.test', 'account_id': str(uuid.uuid4()),
                       'gateway_id': str(uuid.uuid4()), 'login': 'synthetic', 'enabled': True}
        self.binding = str(uuid.uuid4())
        self.mobile = b'\x01' + b'\0' * 31
        write_json(self.connector.accounts.path, self.config)
        self.connector.config = dict(self.config)
        self.connector.policy_identity = self.connector.account_identity(self.config)
        self.connector.entitlement_deadline = None
        self.key = scope(self.config['origin'], self.config['account_id'])
        write_json(self.directory / 'cloud-bindings.json', {self.key: {self.binding: {
            'gateway_id': self.config['gateway_id'],
            'mobile_public_key': base64.b64encode(self.mobile).decode('ascii')}}})
        self.access = {'allowed': True, 'generation': 1, 'remote_revision': 1,
                       'remote_status': 'active', 'sync_state': 'confirmed'}
        self.set_access(True)

    async def asyncTearDown(self):
        self.connector.clear_authority()
        await self.local.close()
        await asyncio.to_thread(self.server.shutdown)
        self.worker.join(timeout=3)
        self.server.server_close()
        self.connector.notifications.close()

    def set_access(self, allowed):
        self.connector.accounts.access.save(self.key, self.config['gateway_id'], self.binding,
                                            {**self.access, 'allowed': allowed})

    async def forward_raw(self, method='GET', path='/api/auth', body=b'', headers=None):
        records, chunks = [], []
        channel = SimpleNamespace(binding=self.binding, mobile=self.mobile,
            send=AsyncMock(side_effect=records.append),
            receive=AsyncMock(return_value={'kind': 'credit', 'count': 4}),
            cipher=SimpleNamespace(encrypt=lambda value: value),
            send_body=AsyncMock(side_effect=chunks.append))
        await self.connector.forward_http(channel, {'method': method, 'path': path,
            'content_type': 'application/json', 'headers': headers or {}}, body)
        self.assertEqual(records[-1], {'kind': 'response_end'})
        return records[0], b''.join(chunks)

    async def forward(self, method='GET', path='/api/auth', body=b''):
        start, raw = await self.forward_raw(method, path, body)
        self.assertEqual(start['status'], 200)
        return json.loads(raw)

    async def test_display_preferences_pass_cloud_framing_and_keep_gateway_scope(self):
        path = '/api/display-preferences'
        payload = json.dumps({'key': 'appearance', 'value': {'fontSize': 22}}).encode()
        for method, body in (('POST', payload), ('GET', b'')):
            validate_request({'kind': 'request', 'id': str(uuid.uuid4()), 'method': method,
                              'path': path, 'content_type': 'application/json', 'headers': {}, 'length': len(body)})
            result = await self.forward(method, path, body)
            self.assertEqual(result['gatewayId'], self.gateway.auth.gateway_id)
            self.assertEqual(result['values'], {'appearance': {'fontSize': 22}})
        self.assertEqual(self.gateway.display_preferences.snapshot()['values'], result['values'])
        self.assertEqual((await self.forward())['displayPreferences'],
                         {'version': 1, 'gatewayId': self.gateway.auth.gateway_id, 'sync': True, 'sessionLists': True})
        self.set_access(False)
        with self.assertRaises(PermissionError):
            await self.forward('POST', path, payload)

    async def test_paired_download_retains_native_chunk_integrity_and_unicode_filename(self):
        import hashlib
        import io
        from urllib.parse import quote
        from bridge.api.httpd import Handler
        body = bytes(range(256)) * 257
        chunk_hash = hashlib.sha256(body).hexdigest()
        filename = '离线附件 + résumé.bin'
        class DownloadHandler(Handler):
            def _handle_method(self, write):
                self.check_request(write)
                if not self.authorized(write): return
                return self.download_response({'status': 206, 'length': len(body),
                    'etag': '"sha256-' + chunk_hash + '"',
                    'contentRange': 'bytes 0-%d/%d' % (len(body)-1, len(body)),
                    'chunkSha256': chunk_hash, 'name': filename}, io.BytesIO(body))
        self.server.RequestHandlerClass = DownloadHandler
        start, received = await self.forward_raw(path='/api/download-fixture',
            headers={'Range': 'bytes=0-%d' % (len(body)-1)})
        self.assertEqual(start['status'], 206)
        headers = start['headers']
        self.assertEqual(headers.get('X-Chunk-SHA256'), hashlib.sha256(received).hexdigest())
        self.assertEqual(headers.get('Content-Disposition'), "attachment; filename*=UTF-8''" + quote(filename, safe=''))
        self.assertEqual(headers['ETag'], '"sha256-' + chunk_hash + '"')
        self.assertEqual(headers['Content-Range'], 'bytes 0-%d/%d' % (len(body)-1, len(body)))
        self.assertNotIn('Set-Cookie', headers)
        self.assertEqual(received, body)

    async def test_noise_and_p2p_http_forwarding_accept_future_api_methods_and_bodies(self):
        from forwarding_fixture import FutureHandler
        from bridge.features.network.cloud_connector import validate_request
        self.server.RequestHandlerClass = FutureHandler
        payload = b'{"value":"forwarded-once"}'
        for method in ('POST', 'PUT', 'PATCH', 'DELETE'):
            with self.subTest(method=method):
                validate_request({'kind': 'request', 'id': str(uuid.uuid4()), 'method': method,
                    'path': '/api/future-fixture', 'length': len(payload),
                    'content_type': 'application/json', 'headers': {}})
                result = await self.forward(method, '/api/future-fixture', payload)
                self.assertEqual(result, {'method': method, 'body': json.loads(payload)})
        start, raw = await self.forward_raw('HEAD', '/api/future-fixture')
        self.assertEqual((start['status'], start['headers']['Content-Length'], raw), (200, '32', b''))
        start, raw = await self.forward_raw('GET', '/api/not-implemented')
        self.assertEqual((start['status'], json.loads(raw)), (404, {'error': '页面不存在'}))
        start, raw = await self.forward_raw('POST', '/api/not-implemented', b'{}')
        self.assertEqual((start['status'], json.loads(raw)), (404, {'error': '页面不存在'}))
        self.assertTrue((await self.forward())['authenticated'])

    async def test_connected_binding_survives_twelve_hours_and_direct_sessions_still_expire(self):
        self.assertTrue((await self.forward())['authenticated'])
        token, session = self.connector.sessions[self.binding]
        direct, _ = self.gateway.auth.new_session('127.0.0.1', 'synthetic direct browser')
        with patch('bridge.features.auth.auth.time.time', return_value=session['created'] + 13 * 3600):
            for _ in range(2):
                self.assertTrue((await self.forward())['authenticated'])
            self.assertEqual(self.connector.sessions[self.binding][0], token)
            self.assertIsNone(self.gateway.auth.get(direct))

    async def test_explicit_local_logout_does_not_reissue_a_session(self):
        await self.forward()
        token, session = self.connector.sessions[self.binding]
        await self.forward('POST', '/api/logout', b'{}')
        with patch.object(self.server.auth, 'new_session', wraps=self.server.auth.new_session) as create:
            with patch('bridge.features.auth.auth.time.time', return_value=session['created'] + 13 * 3600):
                for _ in range(2):
                    with self.assertRaisesRegex(PermissionError, 'local session revoked'):
                        await self.forward()
            create.assert_not_called()
        self.assertIsNone(self.server.auth.get(token))

    async def test_access_close_revokes_cached_session_and_reopen_needs_current_permission(self):
        await self.forward()
        old, _ = self.connector.sessions[self.binding]
        self.set_access(False)
        await self.connector.block_binding(self.binding)
        self.assertNotIn(self.binding, self.connector.sessions)
        self.assertIsNone(self.server.auth.get(old))
        with self.assertRaisesRegex(PermissionError, 'binding revoked'):
            await self.forward()
        self.set_access(True)
        self.assertTrue((await self.forward())['authenticated'])
        self.assertNotEqual(self.connector.sessions[self.binding][0], old)

    async def test_local_entitlement_is_display_only_but_logout_and_keys_still_block(self):
        await self.forward()
        self.connector.entitlement_deadline = time.monotonic() - 1
        self.assertTrue((await self.forward())['authenticated'])
        self.connector.entitlement_deadline = None
        write_json(self.connector.accounts.path, {})
        with self.assertRaisesRegex(PermissionError, 'binding revoked'):
            await self.forward()
        write_json(self.connector.accounts.path, self.config)
        self.mobile = b'\x02' + b'\0' * 31
        with self.assertRaisesRegex(PermissionError, 'binding revoked'):
            await self.forward()

    async def test_disconnect_clears_internal_authority_without_touching_direct_session(self):
        await self.forward()
        cloud, _ = self.connector.sessions[self.binding]
        direct, _ = self.gateway.auth.new_session('127.0.0.1', 'synthetic direct browser')
        self.connector.clear_authority()
        self.assertEqual(self.connector.sessions, {})
        self.assertIsNone(self.server.auth.get(cloud))
        self.assertIsNotNone(self.gateway.auth.get(direct))

    async def test_unknown_write_outcome_is_never_replayed(self):
        await self.forward()
        for method in ('POST', 'PUT', 'PATCH', 'DELETE'):
            with patch.object(self.local, 'request', side_effect=OSError('synthetic lost response')) as request:
                with self.assertRaisesRegex(OSError, 'synthetic lost response'):
                    await self.forward(method, '/api/future-fixture', b'{}')
                request.assert_called_once()
