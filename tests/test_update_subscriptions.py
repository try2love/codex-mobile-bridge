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

    def test_authorized_foreground_edit_is_shared_by_agents_but_never_by_scope_or_permission_state(self):
        from bridge.features.sessions import sync
        from test_session_sync import projection
        auth = self.login()
        self.server.bridge.local = True
        manager = Mock()
        manager.binding_epochs = dict.fromkeys(('claude', 'zcode', 'deepseek', 'antigravity'), 0)
        manager.resolve_instance.return_value = manager
        self.server.desktop_sessions = manager
        self.server.desktop_uploads = None
        text, requests, sequence = '', [], 0

        def read(options):
            timeline = projection([{'id': 'turn', 'status': 'inProgress', 'messages': [
                {'id': 'in', 'role': 'user', 'text': 'fixture'},
                {'id': 'out', 'role': 'assistant', 'kind': 'agentMessage', 'text': text}]}],
                sequence=sequence, requests=requests)
            return sync.read(timeline, 'recent', **options)

        def codex_read(sid, mode, sync_mode, **params):
            self.assertEqual((mode, sync_mode), ('sync', 'recent'))
            return read(params)

        def desktop_read(provider, sid, mode, params):
            self.assertEqual(mode, 'recent')
            return {**read(params), 'session': {'id': sid, 'status': 'running', 'requests': requests}}

        self.server.bridge.timeline_read = codex_read
        manager.history_sync.side_effect = desktop_read

        def push(conn, spec):
            source = self.server.updates.sources[self.server.updates._key(spec, None)]
            source.publish()
            return wire.TerminalSocketTests.receive(conn)[1]['heads']['0']

        with patch('bridge.api.updates.source_for', return_value=(lambda: 0, None, 60)):
            for target in ('codex', 'antigravity', 'claude', 'deepseek', 'zcode', 'deepseek:cli', 'claude:cli'):
                with self.subTest(target=target):
                    provider = target.split(':')[0]
                    entry = provider + ':' + 'a' * 32 if ':' in target else ''
                    spec = dict(kind='session', provider=provider, host='local', entry=entry, id=support.THREAD)
                    token = os.urandom(12).hex()
                    path = (f'/api/sessions/{support.THREAD}/sync?host=local' if provider == 'codex' else
                            f'/api/desktop-sessions/{provider}/sync?sessionId={support.THREAD}')
                    path += ('&entry=' + entry if entry else '') + '&mode=recent&follow=' + token
                    text, requests, sequence = '私有文本' * 8001, [], 1
                    conn, _ = self.websocket(auth)
                    wire.TerminalSocketTests.send(conn, {'specs': [dict(spec, follow=token)]})
                    first = wire.TerminalSocketTests.receive(conn)[1]['heads']['0']
                    self.assertNotIn('delta', first)
                    status, _, page = self.request('GET', path, headers=auth)
                    self.assertEqual(status, 200)
                    self.assertEqual(page.get('updateCursor'), first['cursor'])
                    text += '新增😀'
                    sequence += 1
                    head = push(conn, spec)
                    self.assertIn('delta', head)
                    self.assertNotIn('私有文本', str(head))
                    self.assertEqual(head['delta']['from'], page['updateCursor'])
                    self.assertEqual(head['delta']['baseFrame'], page['frame'])
                    self.assertEqual(head['delta']['edit']['bodyTail'], '新增😀')
                    text += '新'
                    sequence += 1
                    again = push(conn, spec)
                    self.assertEqual(again['delta']['from'], head['cursor'])
                    self.assertEqual(again['delta']['edit']['bodyTail'], '新')
                    requests = [{'id': 'private-approval'}]
                    text += 'changed'
                    control = push(conn, spec)
                    self.assertEqual(set(control), {'cursor'})
                    self.assertEqual(self.request('GET', path, headers=auth)[2]['meta']['requests'], requests)
                    requests = []
                    self.request('GET', path, headers=auth)
                    if provider != 'codex':
                        before = manager.history_sync.call_count
                        manager.binding_epochs[provider] += 1
                        text += 'rebound'
                        self.assertNotIn('delta', push(conn, spec))
                        self.assertEqual(manager.history_sync.call_count, before)
                    conn.close()

    def test_slow_reply_recovers_from_the_latest_authorized_read_without_reconnecting(self):
        from bridge.features.sessions import sync
        from test_session_sync import IncrementalBodyTests

        auth, other = self.login(), self.login()
        self.server.bridge.local = True
        broker = self.server.updates
        token = 'a' * 24
        spec = dict(kind='session', provider='codex', host='local', entry='', id=support.THREAD)
        path = f'/api/sessions/{support.THREAD}/sync?mode=recent&follow={token}&adaptive=1'
        text = 'initial'
        blocked = threading.Event()
        release = threading.Event()
        self.addCleanup(release.set)
        tasks = []
        submit = broker.readers.submit

        def track(*args):
            task = submit(*args)
            tasks.append(task)
            return task

        def read(sid, kind, sync_mode, **options):
            self.assertEqual((sid, kind, sync_mode), (support.THREAD, 'sync', 'recent'))
            self.assertIs(options.get('adaptive'), True)
            page = sync.read(IncrementalBodyTests.live(text), sync_mode, **options)
            if options.get('known') and not blocked.is_set():
                blocked.set()
                release.wait(5)
            return page

        def head(conn):
            return wire.TerminalSocketTests.receive(conn)[1]['heads']['0']

        def subscribe(headers):
            conn, _ = self.websocket(headers)
            wire.TerminalSocketTests.send(conn, {'specs': [dict(spec, follow=token)]})
            cursor = head(conn)['cursor']
            self.assertEqual(self.request('GET', path, headers=headers)[2]['updateCursor'], cursor)
            return conn

        self.server.bridge.timeline_read = read
        with patch('bridge.api.updates.source_for', return_value=(lambda: 0, None, 60)), \
                patch('bridge.features.network.updates.time') as clock, patch.object(broker.readers, 'submit', track):
            clock.monotonic.return_value = 1
            first = subscribe(auth)
            source = broker.sources[broker._key(spec, None)]
            text += ' slow'
            source.publish()
            self.assertEqual(set(head(first)), {'cursor'})
            self.assertTrue(blocked.wait(1))
            second = subscribe(other)
            self.request('GET', path, headers=auth)
            clock.monotonic.return_value = 60
            text += ' next'
            source.publish()
            self.assertEqual(set(head(first)), {'cursor'})
            self.assertIn('delta', head(second))
            self.assertEqual(len(tasks), 2, 'a blocked worker must not fan out on its stream')
            latest = self.request('GET', path, headers=auth)[2]
            finished = threading.Event()
            tasks[0].add_done_callback(lambda _: finished.set())
            release.set()
            self.assertTrue(finished.wait(2))
            clock.monotonic.return_value = 62
            text += ' healthy'
            source.publish()
            delta = head(first)['delta']
            self.assertEqual(delta['from'], latest['updateCursor'])
            self.assertEqual(delta['baseFrame'], latest['frame'])
            self.assertIn('healthy', str(delta['edit']))
            self.assertNotEqual(head(second)['delta']['from'], delta['from'])

    def test_revocation_during_a_foreground_projection_never_emits_text(self):
        from bridge.features.sessions import sync
        from test_session_sync import IncrementalBodyTests
        auth = self.login()
        self.server.bridge.local = True
        spec = dict(kind='session', provider='codex', host='local', entry='', id=support.THREAD)
        token = 'c' * 24
        path = f'/api/sessions/{support.THREAD}/sync?mode=recent&follow={token}'
        text = 'start'

        def read(_sid, _type, sync_mode, **options):
            if text != 'start':
                self.server.auth.logout(auth['Cookie'].split('=', 1)[1])
            return sync.read(IncrementalBodyTests.live(text), sync_mode, **options)

        self.server.bridge.timeline_read = read
        with patch('bridge.api.updates.source_for', return_value=(lambda: 0, None, 60)):
            conn, _ = self.websocket(auth)
            wire.TerminalSocketTests.send(conn, {'specs': [dict(spec, follow=token)]})
            wire.TerminalSocketTests.receive(conn)
            self.assertEqual(self.request('GET', path, headers=auth)[0], 200)
            text += 'secret'
            self.server.updates.sources[self.server.updates._key(spec, None)].publish()
            opcode, data = wire.TerminalSocketTests.receive(conn)
            if opcode == 1:
                self.assertEqual(set(data['heads']['0']), {'cursor'})
                opcode, data = wire.TerminalSocketTests.receive(conn)
            self.assertEqual((opcode, data), (8, struct.pack('!H', 4401)))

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
        self.assertNotIn('initialUpdates', self.request('GET', '/api/auth')[2])
        auth = self.login()
        status, _, value = self.request('GET', '/api/auth', headers=auth)
        self.assertEqual(status, 200)
        self.assertEqual(value['updateTopics'], sorted(KINDS))
        self.assertEqual(value['initialUpdates'], 1)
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
    def test_sustained_timeouts_throttle_only_new_events_and_reset_on_success(self):
        from concurrent.futures import Future, TimeoutError as FutureTimeoutError
        from bridge.features.network.updates import SessionFollow

        broker = UpdateBroker()
        self.addCleanup(broker.close)
        follow = SessionFollow(None, None)
        reader = Mock()
        with patch.object(broker.readers, 'submit') as submit, patch('bridge.features.network.updates.time') as clock:
            now = 10
            clock.monotonic.return_value = now

            def timeout(delay):
                nonlocal now
                pending = submit.return_value = Future()
                with patch.object(pending, 'result', side_effect=FutureTimeoutError):
                    self.assertIsNone(broker.delta(follow, reader, 'slow'))
                submit.assert_called_once_with(reader.prepare, 'slow')
                submit.reset_mock()
                now += 60
                clock.monotonic.return_value = now
                self.assertIsNone(broker.delta(follow, reader, 'still occupied'))
                pending.set_result('stale')
                now += delay
                clock.monotonic.return_value = now - .01
                for _ in range(40):
                    self.assertIsNone(broker.delta(follow, reader, 'busy'))
                clock.monotonic.return_value = now
                submit.assert_not_called()

            for delay in (1, 2, 4, 8, 16, 30, 30):
                timeout(delay)
            ready = submit.return_value = Future()
            ready.set_result('healthy')
            self.assertEqual(broker.delta(follow, reader, 'recovered'), 'healthy')
            submit.reset_mock()
            timeout(1)
            submit.return_value = ready
            self.assertEqual(broker.delta(follow, reader, 'again'), 'healthy')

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
