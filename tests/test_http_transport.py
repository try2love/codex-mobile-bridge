"""Transport evidence correlates hops without recording conversations or secrets."""
import http.client
import json
import logging
import socketserver
import time
import unittest
from unittest.mock import patch

import test_bridge
from bridge.features.network.named_tunnel import transport_failure


class TransportTests(unittest.TestCase):
    setUpClass = classmethod(test_bridge.HttpTests.setUpClass.__func__)
    setUp = test_bridge.HttpTests.setUp
    tearDown = test_bridge.HttpTests.tearDown
    request = test_bridge.HttpTests.request
    login = test_bridge.HttpTests.login

    def test_unread_post_does_not_corrupt_the_next_page_request(self):
        auth = self.login()
        headers = {'Origin': self.origin, 'Content-Type': 'application/json', **auth}
        # A newer page can try an unimplemented endpoint. A disabled feature
        # may also answer successfully without needing the submitted settings.
        self.server.notifications = None
        for path, expected in (('/api/future-updates', 404),
                               ('/api/sessions/' + test_bridge.THREAD + '/notifications', 200)):
            with self.subTest(path=path):
                conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
                self.addCleanup(conn.close)
                conn.request('POST', path, json.dumps({'enabled': True}), headers)
                response = conn.getresponse()
                response.read()
                self.assertEqual(response.status, expected)
                self.assertTrue(response.will_close)
                conn.request('GET', '/api/auth', headers=auth)
                response = conn.getresponse()
                self.assertEqual(response.status, 200)
                self.assertTrue(json.loads(response.read())['authenticated'])

    def test_consumed_post_keeps_the_connection_reusable(self):
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
        self.addCleanup(conn.close)
        conn.request('POST', '/api/login', json.dumps({'username': 'admin', 'password': 'correct password test'}),
                     {'Origin': self.origin, 'Content-Type': 'application/json'})
        response = conn.getresponse()
        response.read()
        self.assertEqual(response.status, 200)
        self.assertFalse(response.will_close)
        previous = conn.sock
        conn.request('GET', '/api/auth', headers={'Cookie': response.getheader('Set-Cookie').split(';')[0]})
        response = conn.getresponse()
        self.assertTrue(json.loads(response.read())['authenticated'])
        self.assertIs(conn.sock, previous)

    def test_fast_cloudflare_asset_keeps_id_without_routine_info_records(self):
        headers = {'CF-Ray': 'abcdef0123456789-SIN'}
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
        self.addCleanup(conn.close)
        # Python 3.9 has assertLogs but not assertNoLogs.
        with self.assertLogs('bridge.api.httpd', level='INFO') as captured:
            logging.getLogger('bridge.api.httpd').info('capture started')
            conn.request('GET', '/style.css', headers=headers)
            response = conn.getresponse()
            self.assertEqual(response.status, 200)
            self.assertRegex(response.getheader('X-Bridge-Request-Id'), r'^[a-f0-9]{16}$')
            self.assertTrue(response.read())
        self.assertEqual([record.getMessage() for record in captured.records], ['capture started'])

    def test_send_response_correlates_ray_without_private_request_data(self):
        headers = self.login()
        headers['CF-Ray'] = 'abcdef0123456789-SIN'
        self.server.bridge.send = lambda *a, **k: {'status': 'accepted'}
        with self.assertLogs('bridge.api.httpd', level='INFO') as logs:
            status, response, _ = self.request('POST', '/api/sessions/' + test_bridge.THREAD + '/send',
                {'id': 'ab7bd811-51aa-4a8c-b89f-4ad4d64c0ac0', 'text': 'PRIVATE_MESSAGE', 'mode': 'send'}, headers)
            # Receiving the body can precede the server's final response log.
            deadline = time.monotonic() + 2
            while len(logs.records) < 2 and time.monotonic() < deadline:
                time.sleep(.01)
        self.assertEqual(status, 200)
        identifier = response['X-Bridge-Request-Id']
        self.assertRegex(identifier, r'^[a-f0-9]{16}$')
        self.assertEqual(len(logs.output), 2)
        text = '\n'.join(logs.output)
        self.assertEqual(text.count('id=' + identifier), 2)
        self.assertIn('ray=abcdef0123456789-SIN', text)
        self.assertIn('status=200 written=True', text)
        for private in ('PRIVATE_MESSAGE', test_bridge.THREAD, headers['Cookie'], headers['X-CSRF-Token']):
            self.assertNotIn(private, text)

    def test_reconnect_yields_same_login_download_and_reports_only_safe_phases(self):
        from bridge.clients.codex.ipc import IPCError
        headers = self.login()
        seen = []
        priority = self.server.transfer_priority

        def reconnect(*_args, **_kwargs):
            seen.append(len(priority.active))
            raise IPCError('PRIVATE_OWNER')

        self.server.bridge.reconnect_session = reconnect
        with self.assertLogs('bridge.api.httpd', level='INFO') as logs:
            status, response, _ = self.request('POST', '/api/sessions/' + test_bridge.THREAD + '/reconnect',
                                               {'activate': True}, headers)
            deadline = time.monotonic() + 2
            while len(logs.records) < 2 and time.monotonic() < deadline:
                time.sleep(.01)
        self.assertEqual(status, 409)
        self.assertEqual(seen, [1])
        self.assertFalse(priority.active)
        self.assertEqual(len(logs.records), 2)
        text = logs.records[-1].getMessage()
        self.assertIn(response['X-Bridge-Request-Id'], text)
        for event in ('status=409', 'gateway_ms=', 'output_ms=', 'write_ms=', 'failure=ipc'):
            self.assertIn(event, text)
        for private in ('PRIVATE_', test_bridge.THREAD, headers['Cookie'], headers['X-CSRF-Token']):
            self.assertNotIn(private, text)

    def test_failed_read_only_diagnostics_do_not_add_headers_or_record_query(self):
        from bridge.features.sessions.store import StoreUnavailable
        headers = self.login()

        def read(*_args, **_kwargs):
            raise StoreUnavailable('PRIVATE_ERROR')

        self.server.bridge.timeline_read = read
        with self.assertLogs('bridge.api.httpd', level='WARNING') as logs:
            status, response, _ = self.request('GET',
                '/api/sessions/' + test_bridge.THREAD + '/detail?key=PRIVATE_QUERY', headers=headers)
            deadline = time.monotonic() + 2
            while not logs.records and time.monotonic() < deadline:
                time.sleep(.01)
        self.assertEqual(status, 409)
        self.assertNotIn('X-Bridge-Request-Id', response)
        self.assertEqual(len(logs.records), 1)
        text = logs.records[-1].getMessage()
        self.assertIn('route=detail', text)
        self.assertIn('failure=store', text)
        self.assertNotIn('PRIVATE_', text)
        self.assertNotIn(test_bridge.THREAD, text)

    def test_native_providers_use_fixed_route_names_without_new_headers(self):
        from unittest.mock import Mock
        from bridge.features.sessions.store import StoreUnavailable
        headers = self.login()
        manager = self.server.desktop_sessions = Mock()
        manager.list_with_activity.side_effect = StoreUnavailable('PRIVATE_ERROR')
        providers = ('claude', 'deepseek', 'zcode', 'antigravity')
        with self.assertLogs('bridge.api.httpd', level='WARNING') as logs:
            for provider in providers:
                status, response, _ = self.request('GET',
                    '/api/desktop-sessions/' + provider + '/list?sessionId=PRIVATE_ID', headers=headers)
                self.assertEqual(status, 409)
                self.assertNotIn('X-Bridge-Request-Id', response)
            deadline = time.monotonic() + 2
            while len(logs.records) < len(providers) and time.monotonic() < deadline:
                time.sleep(.01)
        self.assertEqual(len(logs.records), len(providers))
        text = '\n'.join(logs.output)
        for provider in providers:
            self.assertIn('route=' + provider + '.list', text)
        self.assertNotIn('PRIVATE_', text)

    def test_invalid_ray_is_not_echoed_and_failed_write_is_distinct_from_acceptance(self):
        headers = self.login()
        headers['CF-Ray'] = 'PRIVATE_NOT_A_RAY'
        accepted = []
        self.server.bridge.send = lambda *a, **k: accepted.append(True) or {'status': 'accepted'}
        original = socketserver._SocketWriter.write
        def interrupted(writer, data):
            if data.startswith(b'{"status": "accepted"'):
                raise BrokenPipeError('PRIVATE_ERROR')
            return original(writer, data)
        with self.assertLogs('bridge.api.httpd', level='INFO') as logs, patch.object(socketserver._SocketWriter, 'write', interrupted):
            with self.assertRaises(http.client.IncompleteRead):
                connection = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
                self.addCleanup(connection.close)
                connection.request('POST', '/api/sessions/' + test_bridge.THREAD + '/send',
                    json.dumps({'id': 'ab7bd811-51aa-4a8c-b89f-4ad4d64c0ac0', 'text': 'PRIVATE_MESSAGE', 'mode': 'send'}),
                    {**headers, 'Origin': self.origin, 'Content-Type': 'application/json'})
                connection.getresponse().read()
        self.assertEqual(accepted, [True])
        text = '\n'.join(logs.output)
        self.assertIn('ray=-', text)
        self.assertIn('status=200 written=False', text)
        self.assertNotIn('PRIVATE_', text)


class TunnelDiagnostics(unittest.TestCase):
    def test_provider_output_only_exposes_allowlisted_labels(self):
        line = 'ERR Request failed error="Unable to reach the origin service: connection refused" connIndex=2 cfRay=abcdef0123456789-ATL dest=https://private.example/secret?token=SECRET config=SECRET'
        self.assertEqual(transport_failure(line), {'cause': 'origin_refused', 'connection': '2', 'ray': 'abcdef0123456789-ATL'})
        self.assertEqual(transport_failure('ERR secret=PRIVATE'), {'cause': 'other', 'connection': '-', 'ray': '-'})
        self.assertIsNone(transport_failure('INF Updated config=PRIVATE'))
        self.assertIsNone(transport_failure('ERR Failed to send ICMP reply PRIVATE'))


if __name__ == '__main__':
    unittest.main()
