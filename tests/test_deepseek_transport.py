"""Connector transport boundaries; servers and credentials are isolated fixtures."""
import json
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch

from bridge.clients.deepseek.adapter import BRIDGE_REVISION, DeepSeek
from bridge.clients.errors import BridgeUnavailable, HistoryPageTooLarge

ROOT = Path(__file__).resolve().parents[1]


class DeepSeekProfileErrorTests(unittest.TestCase):
    def test_web_profile_missing_binding_does_not_offer_desktop_restart_or_create_profile(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as tmp:
            root = Path(tmp)
            profile = root/'home/profiles/web/cordis.patch.yml'
            profile.parent.mkdir(parents=True)
            profile.write_text('[]')
            adapter = DeepSeek(root/'gateway', root/'home')
            with self.assertRaisesRegex(BridgeUnavailable, 'Web.*扫描并绑定'):
                adapter.call('list')
            self.assertFalse((root/'home/profiles/desktop').exists())
            self.assertFalse(adapter.directory.exists())
            desktop = root/'home/profiles/desktop/cordis.patch.yml'
            desktop.parent.mkdir()
            desktop.write_text('[]')
            with self.assertRaisesRegex(BridgeUnavailable, 'DeepSeek 桌面未连接'):
                adapter.call('list')


class DeepSeekTransportTests(unittest.TestCase):
    def server(self, handler):
        server = ThreadingHTTPServer(('127.0.0.1', 0), handler)
        thread = threading.Thread(target=server.serve_forever, kwargs={'poll_interval': .01}, daemon=True)
        thread.start()
        def close():
            server.shutdown(); thread.join(timeout=2); server.server_close()
        self.addCleanup(close)
        return server

    def setUp(self):
        (ROOT/'.tmp').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(self.temp.cleanup)
        self.received, self.forwarded, self.bodies = [], [], []
        self.status = 200
        owner = self
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args): pass
            def do_POST(self):
                owner.bodies.append(json.loads(self.rfile.read(int(self.headers.get('Content-Length', '0')))))
                owner.received.append((self.path, self.headers.get('Authorization')))
                if owner.bodies[-1]['action'] == 'status':
                    data = getattr(owner, 'status_response', None) or json.dumps({'connected': True, 'bridgeRevision': BRIDGE_REVISION, 'sessionEvents': True, 'error': 'Fixture rejected'}).encode()
                else:
                    data = getattr(owner, 'response', None) or b'{"sessions":[],"capabilities":{}}'
                self.send_response(owner.status)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Length', str(len(data)))
                if 300 <= owner.status < 400:
                    self.send_header('Location', 'http://127.0.0.1:'+str(owner.target.server_port)+'/redirected')
                self.end_headers(); self.wfile.write(data)
        class Target(BaseHTTPRequestHandler):
            def log_message(self, *args): pass
            def do_GET(self):
                owner.forwarded.append(self.headers.get('Authorization'))
                self.send_response(200); self.send_header('Content-Length', '2'); self.end_headers(); self.wfile.write(b'{}')
            do_POST = do_GET
        self.target = self.server(Target)
        self.source = self.server(Handler)
        directory = Path(self.temp.name)
        (directory/'connection.json').write_text(json.dumps({'token': 'fixture-secret', 'endpoint': str(directory/'endpoint.json')}))
        (directory/'connection.json').chmod(0o600)
        (directory/'endpoint.json').write_text(json.dumps({'port': self.source.server_port}))
        self.adapter = DeepSeek(directory, directory/'home')
        profile = self.adapter.home/'profiles/desktop/cordis.patch.yml'
        profile.parent.mkdir(parents=True)
        profile.write_text('[]')
        self.adapter.ensure_installed()

    def test_session_wait_is_authenticated_and_idle_timeouts_do_not_request_history(self):
        self.response = json.dumps({'connected': True, 'bridgeRevision': BRIDGE_REVISION,
                                    'sessionEvents': True, 'cursor': 'first'}).encode()
        wait = self.adapter.native_watch('native')
        self.assertEqual(wait.revision, 0)
        wait((0, 0), .25)
        self.assertEqual(wait.revision, 0)
        self.response = b'{"cursor":"next"}'
        wait((0, 0), .5)
        self.assertEqual(wait.revision, 1)
        self.assertEqual([x['action'] for x in self.bodies],
                         ['status', 'status', 'watch-session', 'status', 'watch-session', 'status', 'watch-session'])
        self.assertEqual(self.bodies[-1]['body'], {'cursor': 'first', 'waitMs': 500})
        self.assertEqual(self.received, [('/mobile', 'Bearer fixture-secret')]*7)
        self.response = b'{"cursor":false}'
        with self.assertRaises(BridgeUnavailable):
            wait((0, 1), .5)

    def test_session_wait_rejects_old_hosts(self):
        self.status_response = b'{"connected":true,"bridgeRevision":12}'
        self.assertIsNone(self.adapter.native_watch('native'))
        self.assertEqual([x['action'] for x in self.bodies], ['status'])

    def test_redirects_never_forward_connector_credentials(self):
        for code in (301, 302, 303, 307, 308):
            with self.subTest(status=code):
                self.status = code
                self.forwarded.clear()
                rejected = False
                try: self.adapter.call('list')
                except BridgeUnavailable: rejected = True
                self.assertEqual(self.forwarded, [], 'Connector credential reached the redirect destination')
                self.assertTrue(rejected)

    def test_direct_request_ignores_proxy_environment_and_keeps_authentication(self):
        proxy = 'http://127.0.0.1:'+str(self.target.server_port)
        with patch.dict('os.environ', {'http_proxy': proxy, 'HTTP_PROXY': proxy, 'no_proxy': '', 'NO_PROXY': ''}):
            self.assertEqual(self.adapter.call('list')['sessions'], [])
        self.assertEqual([body['action'] for body in self.bodies], ['status', 'list'])
        self.assertEqual(self.received, [('/mobile', 'Bearer fixture-secret')]*2)
        self.assertEqual(self.forwarded, [])

    def test_native_error_remains_an_adapter_error(self):
        self.status = 401
        with self.assertRaisesRegex(BridgeUnavailable, 'Fixture rejected'):
            self.adapter.call('list')
        self.assertEqual(self.forwarded, [])

    def test_size_signal_only_applies_to_paged_history_reads(self):
        self.response = json.dumps({'capabilities': {}, 'payload': 'x'*128}).encode()
        with patch('bridge.clients.deepseek.adapter.MAX_RESPONSE_BYTES', 100):
            with self.assertRaises(HistoryPageTooLarge):
                self.adapter.call('detail', 'fixture', {'historyLimit': 40})
            with self.assertRaises(BridgeUnavailable) as failure:
                self.adapter.call('list', 'fixture')
            self.assertNotIsInstance(failure.exception, HistoryPageTooLarge)
            self.assertIn('messages', self.adapter.call('detail', 'fixture'))
        self.assertEqual([body['action'] for body in self.bodies], ['status', 'detail', 'status', 'list', 'status', 'detail'])

    def test_single_native_record_streams_past_page_budget_and_preserves_text(self):
        from bridge.features.sessions.stream_json import StoredString
        body = '完整的语句' * 50000 + '末尾'
        self.response = json.dumps({'capabilities': {}, 'records': [{'event': {'type': 'assistant/message', 'seq': 4,
            'data': {'message': {'content': body}}}}]}, ensure_ascii=False).encode()
        with patch('bridge.clients.deepseek.adapter.MAX_RESPONSE_BYTES', 4096):
            for options in ({'historyLimit': 1}, {}):
                result = self.adapter.call('detail', 'fixture', options)
                text = result['messages'][0]['text']
                self.assertIsInstance(text, StoredString)
                self.assertEqual(text.slice(0, text.chars), body)
        self.assertEqual([body['action'] for body in self.bodies], ['status', 'detail']*2)

    def test_malformed_http_responses_map_to_bridge_unavailable(self):
        # 半包 HTTPException、非法 JSON 响应体及非字典 HTTPError 错误体都应统一转为 BridgeUnavailable。
        import http.client
        import io
        import urllib.error

        class FakeOpener:
            def __init__(self, outcome):
                self.outcome = outcome
            def open(self, req, timeout=30):
                if isinstance(self.outcome, Exception):
                    raise self.outcome
                return self.outcome

        class RawResponse:
            def __init__(self, payload):
                self.payload = payload
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def read(self, limit): return self.payload

        for outcome in (
            http.client.IncompleteRead(b'{"sessions":', 5),
            RawResponse(b'<html>502</html>'),
            RawResponse(b'\xff\xfe'),
            RawResponse(b'[1, 2]'),
            urllib.error.HTTPError('http://127.0.0.1/mobile', 502, 'Bad Gateway', {}, io.BytesIO(b'[1, 2]')),
        ):
            with self.subTest(outcome=type(outcome).__name__):
                with patch('urllib.request.build_opener', return_value=FakeOpener(outcome)):
                    with self.assertRaises(BridgeUnavailable):
                        self.adapter.call('status')

    def test_native_project_mentions_keep_the_existing_plugin_protocol(self):
        body = {'id': 'fixture-id', 'text': '检查文件', 'resolvedReferences': [
            {'path': '/project/中文 文件.md', 'kind': 'file'}, {'path': '/project/folder', 'kind': 'directory'}]}
        self.adapter.call('send', 'native-chat', body)
        self.assertEqual(self.bodies, [{'action': 'status', 'sid': None, 'body': {}}, {'action': 'send', 'sid': 'native-chat', 'body': {
            'id': 'fixture-id', 'text': '检查文件\n\n@"/project/中文 文件.md"\n@/project/folder/'}}])
        self.assertIn('resolvedReferences', body)


if __name__ == '__main__': unittest.main()
