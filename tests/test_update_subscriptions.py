"""Exercise authenticated updates over the gateway's actual HTTP listener."""
import base64
import http.client
import os
import socket
import struct
import tempfile
import threading
import time
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

from bridge.features.network.updates import UpdateBroker
import test_bridge as support
import test_terminal_websocket as wire


class UpdateSubscriptionTests(unittest.TestCase):
    setUpClass = classmethod(support.HttpTests.setUpClass.__func__)
    setUp = support.HttpTests.setUp
    tearDown = support.HttpTests.tearDown
    request = support.HttpTests.request
    login = support.HttpTests.login

    def websocket(self, auth, *, origin=None, csrf=None):
        conn = socket.create_connection(('127.0.0.1', self.port), timeout=3)
        self.addCleanup(conn.close)
        fields = {'Host': f'127.0.0.1:{self.port}', 'Origin': origin or self.origin,
                  'Cookie': auth.get('Cookie', ''), 'Upgrade': 'websocket', 'Connection': 'Upgrade',
                  'Sec-WebSocket-Key': base64.b64encode(os.urandom(16)).decode(), 'Sec-WebSocket-Version': '13',
                  'Sec-WebSocket-Protocol': 'bridge.updates.v1, ' + (csrf or auth.get('X-CSRF-Token', ''))}
        conn.sendall(('GET /api/updates HTTP/1.1\r\n' + ''.join(f'{key}: {value}\r\n' for key, value in fields.items()) + '\r\n').encode())
        header = bytearray()
        while not header.endswith(b'\r\n\r\n'):
            chunk = conn.recv(1)
            self.assertTrue(chunk)
            header.extend(chunk)
        return conn, bytes(header)

    def test_handshake_keeps_auth_origin_and_csrf_checks(self):
        auth = self.login()
        for result, credentials, origin, csrf in ((401, {}, None, None), (403, auth, 'https://wrong.example', None),
                                                   (403, auth, None, 'incorrect')):
            conn, header = self.websocket(credentials, origin=origin, csrf=csrf)
            self.assertIn(f' {result} '.encode(), header.splitlines()[0])
            conn.close()

    def test_first_recent_receipt_precedes_concurrent_approval_and_is_bound_to_one_stream(self):
        auth = self.login()
        token = 'd' * 24
        spec = dict(kind='session', provider='codex', host='local', entry='', id=support.THREAD, follow=token)
        path = f'/api/sessions/{support.THREAD}/sync?mode=recent&follow={token}'
        changed = threading.Event()
        observed = threading.Event()

        def source(_, topic, owner):
            self.assertNotIn('follow', topic)
            def probe():
                if changed.is_set():
                    observed.set()
                return changed.is_set()
            return probe, None, .01

        def read(*args, **kwargs):
            self.assertNotIn('follow', kwargs)
            changed.set()
            self.assertTrue(observed.wait(1))
            return {'sourceVersion': 'f' * 24, 'index': [], 'meta': {'requests': []}}

        def subscribe():
            conn, _ = self.websocket(auth)
            wire.TerminalSocketTests.send(conn, {'specs': [spec]})
            return conn, wire.TerminalSocketTests.receive(conn)[1]['heads']['0']['cursor']

        self.server.bridge.timeline_read = Mock(side_effect=read)
        with patch('bridge.api.updates.source_for', source):
            first, cursor = subscribe()
            self.assertEqual(self.request('GET', path)[0], 401)
            reply = self.request('GET', path, headers=auth)[2]
            self.assertEqual(reply['updateCursor'], cursor)
            next_cursor = wire.TerminalSocketTests.receive(first)[1]['heads']['0']['cursor']
            self.assertNotEqual(cursor, next_cursor)
            self.assertEqual(self.request('GET', path, headers=auth)[2]['updateCursor'], next_cursor)
            self.assertNotIn('updateCursor', self.request('GET', path, headers=self.login())[2])
            second, resumed = subscribe()
            self.assertNotEqual(resumed, next_cursor)
            first.close()
            second.close()

    def test_follow_is_one_optional_session_field_only(self):
        from bridge.api.updates import parse_specs
        from bridge.features.sessions.sync import parse_query
        spec = dict(kind='session', provider='antigravity', host='local', entry='', id='test', follow='a' * 24)
        for invalid in ('', ['x'], True, 'A' * 24, '0' * 23, 'a' * 25):
            with self.assertRaises(ValueError):
                parse_specs({'specs': [dict(spec, follow=invalid)]})
        for specs in ([spec, spec], [dict(kind='notifications', follow='a' * 24)]):
            with self.assertRaises(ValueError):
                parse_specs({'specs': specs})
        for query in (dict(follow=['1']), dict(follow=['a' * 24] * 2), dict(follow=['a' * 24], mode=['older'])):
            with self.assertRaises(ValueError):
                parse_query(query)

    def test_shared_probes_idle_changes_reconnect_and_revocation(self):
        auth = self.login()
        revision = 0
        factory_calls = []

        def source(_server, spec, _owner):
            factory_calls.append(spec['kind'])
            return lambda: revision, None, .01

        def connect():
            conn, header = self.websocket(auth)
            self.assertIn(b'101 Switching Protocols', header)
            wire.TerminalSocketTests.send(conn, {'specs': [{'kind': 'clients'}, {'kind': 'notifications'}]})
            self.expect_changes(conn)
            return conn

        with patch('bridge.api.updates.source_for', source):
            first, second = connect(), connect()
            self.assertCountEqual(factory_calls, ['clients', 'notifications'])
            first.settimeout(.15)
            with self.assertRaises(socket.timeout):
                first.recv(1)
            first.settimeout(3)
            revision += 1
            self.expect_changes(first)
            self.expect_changes(second)
            first.close()
            recovered = connect()
            self.assertEqual(len(factory_calls), 2)
            self.server.auth.logout(auth['Cookie'].split('=', 1)[1])
            for conn in (second, recovered):
                self.assertEqual(wire.TerminalSocketTests.receive(conn), (8, struct.pack('!H', 4401)))
            deadline = time.monotonic() + 3
            while self.server.updates.sources and time.monotonic() < deadline:
                time.sleep(.01)
            self.assertFalse(self.server.updates.sources)

    def test_flutter_and_native_endpoints_share_sources_and_revoke_together(self):
        from urllib.parse import urlencode
        import json
        auth = self.login()
        factory = Mock(return_value=(lambda: 0, None, .01))
        with patch('bridge.api.updates.source_for', factory):
            native, header = self.websocket(auth)
            self.assertIn(b'101 Switching Protocols', header)
            wire.TerminalSocketTests.send(native, {'specs': [{'kind': 'notifications'}]})
            self.assertEqual(wire.TerminalSocketTests.receive(native), (1, {'changed': [0], 'unavailable': []}))
            flutter = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
            self.addCleanup(flutter.close)
            flutter.request('GET', '/api/cloud/events?' + urlencode({'spec': json.dumps({'kind': 'notifications'})}), headers=auth)
            response = flutter.getresponse()
            self.addCleanup(response.close)
            self.assertEqual(response.status, 200)
            self.assertEqual(self.next_event(response), b'data: changed\n')
            factory.assert_called_once()
            self.server.auth.logout(auth['Cookie'].split('=', 1)[1])
            self.assertEqual(wire.TerminalSocketTests.receive(native), (8, struct.pack('!H', 4401)))
            self.assertEqual(response.read().strip(), b'')
            deadline = time.monotonic() + 3
            while self.server.updates.sources and time.monotonic() < deadline:
                time.sleep(.01)
            self.assertFalse(self.server.updates.sources)

    def expect_changes(self, conn):
        seen = set()
        while seen != {0, 1}:
            opcode, value = wire.TerminalSocketTests.receive(conn)
            self.assertEqual(opcode, 1)
            if not value.get('heartbeat'):
                self.assertEqual(value['unavailable'], [])
                seen.update(value['changed'])

    def test_quota_continuation_observes_public_state_without_running_tasks(self):
        auth = self.login()
        continuation = Mock()
        continuation.public.return_value = {'enabled': False}
        accounts = SimpleNamespace(monitor=SimpleNamespace(continuation=continuation))
        with patch.object(self.server.bridge, 'accounts', accounts, create=True):
            conn, header = self.websocket(auth)
            self.assertIn(b'101 Switching Protocols', header)
            wire.TerminalSocketTests.send(conn, {'specs': [{'kind': 'quota-continuation'}]})
            self.assertEqual(wire.TerminalSocketTests.receive(conn), (1, {'changed': [0], 'unavailable': []}))
            continuation.public.return_value = {'enabled': True}
            self.assertEqual(wire.TerminalSocketTests.receive(conn), (1, {'changed': [0], 'unavailable': []}))
            conn.close()
            self.assertTrue(all(call[0] == 'public' for call in continuation.mock_calls))

    def test_quota_subscription_rejects_mutation_fields(self):
        from bridge.api.updates import parse_specs
        for field in ('enabled', 'threadId', 'excluded'):
            with self.assertRaises(ValueError):
                parse_specs({'specs': [{'kind': 'quota-continuation', field: True}]})

    def test_authenticated_topic_capabilities_match_the_subscription_validator(self):
        from bridge.api.updates import KINDS
        self.assertNotIn('updateTopics', self.request('GET', '/api/auth')[2])
        auth = self.login()
        status, _, value = self.request('GET', '/api/auth', headers=auth)
        self.assertEqual(status, 200)
        self.assertEqual(value['updateTopics'], sorted(KINDS))
        self.assertIn('quota-continuation', value['updateTopics'])

    def test_native_subscription_wakes_only_on_notification_revisions(self):
        from bridge.features.notifications.events import MobileEvents
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        events = MobileEvents(directory.name)
        self.server.notifications = SimpleNamespace(mobile=events, data_dir=events.path.parent)
        auth = self.login()
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
        self.addCleanup(conn.close)
        conn.request('GET', '/api/updates', headers=auth)
        response = conn.getresponse()
        self.addCleanup(response.close)
        self.assertEqual(response.status, 200)
        self.assertEqual(response.getheader('Content-Type'), 'text/event-stream')
        self.assertEqual(self.next_event(response), b'data: changed\n')
        events.append(['event'], {'id': 'fixture', 'host': 'local'}, 'Private title', 'Private body', True)
        self.assertEqual(self.next_event(response), b'data: changed\n')
        self.assertEqual(self.request('GET', '/api/auth', headers=auth)[0], 200)

    def next_event(self, response):
        for _ in range(5):
            line = response.readline()
            if line.startswith(b'data: '):
                return line
        self.fail('No event')


class BrokerTests(unittest.TestCase):
    def test_direct_response_requires_the_same_single_session_viewer(self):
        broker = UpdateBroker()
        self.addCleanup(broker.close)
        spec = {'kind': 'session', 'id': 'same'}
        def factory(_):
            return lambda: 0, None, 30
        one, two = threading.Event(), threading.Event()
        self.assertIsNone(broker.sole_listener_check(spec, owner='first'))
        a = broker.acquire([spec], factory, one, owner='first')
        guard = broker.sole_listener_check(spec, owner='first')
        self.assertTrue(guard())
        self.assertIsNone(broker.sole_listener_check(spec, owner='second'))
        b = broker.acquire([spec], factory, two, owner='first')
        self.assertFalse(guard())
        self.assertIsNone(broker.sole_listener_check(spec, owner='first'))
        broker.release(a, one)
        self.assertFalse(guard())
        self.assertTrue(broker.sole_listener_check(spec, owner='first')())
        broker.release(b, two)
        self.assertIsNone(broker.sole_listener_check(spec, owner='first'))

    def test_terminal_revisions_are_not_shared_between_logins(self):
        broker = UpdateBroker(sources=2)
        self.addCleanup(broker.close)
        one, two = threading.Event(), threading.Event()
        specs = [{'kind': 'terminal', 'id': 'same'}]
        def factory(_):
            return lambda: 0, None, 30
        a = broker.acquire(specs, factory, one, owner='first')
        b = broker.acquire(specs, factory, two, owner='second')
        self.assertIsNot(a[0][1], b[0][1])
        with self.assertRaises(OverflowError):
            broker.acquire(specs, factory, threading.Event(), owner='third')
        broker.release(a, one)
        broker.release(b, two)
        self.assertFalse(broker.sources)
