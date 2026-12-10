"""Synthetic sources prove idle silence and shared cloud collection."""
import http.client
import json
import tempfile
import threading
import time
import unittest
from pathlib import Path
from types import SimpleNamespace
from urllib.parse import urlencode
from unittest.mock import Mock

from bridge.app.cloud import create_cloud_server
from bridge.api.httpd import GatewayServer
from bridge.api.cloud_updates import PATH, parse_spec
from bridge.features.auth.auth import Auth
from bridge.features.network.updates import UpdateBroker
from bridge.features.notifications.events import MobileEvents
from bridge.features.sessions.display_preferences import DisplayPreferences


class CloudUpdatesTests(unittest.TestCase):
    def test_shared_source_coalesces_and_releases(self):
        broker = UpdateBroker(streams=2, sources=2)
        value = [0]
        wake = threading.Event()
        factory = Mock(return_value=(lambda: value[0], lambda old, delay: wake.wait(delay), .01))
        first_event, second_event = threading.Event(), threading.Event()
        specs = [{'kind': 'notifications'}]
        first_ref = broker.acquire(specs, factory, first_event, owner=None)
        second_ref = broker.acquire(specs, factory, second_event, owner=None)
        first, second = first_ref[0][1], second_ref[0][1]
        self.assertIs(first, second)
        factory.assert_called_once()
        self.assertTrue(broker.streams.acquire(blocking=False))
        self.assertTrue(broker.streams.acquire(blocking=False))
        self.assertFalse(broker.streams.acquire(blocking=False))
        broker.streams.release()
        broker.streams.release()
        time.sleep(.04)
        self.assertEqual(first.state, (1, False))
        value[0] = 20
        wake.set()
        deadline = time.monotonic() + 1
        while first.state[0] == 1 and time.monotonic() < deadline:
            time.sleep(.005)
        self.assertEqual(first.state, (2, False))
        broker.release(first_ref, first_event)
        self.assertFalse(first.stop.is_set())
        broker.release(second_ref, second_event)
        first.thread.join(1)
        self.assertFalse(first.thread.is_alive())
        self.assertEqual(broker.sources, {})

    def test_strict_scopes_and_canonical_activity(self):
        for raw in ('[]', '{}', '{"kind":"notifications","url":"/send"}',
                    '{"kind":"activity","provider":"codex","entry":"","hosts":{}}'):
            with self.assertRaises(ValueError):
                parse_spec(raw)
        value = parse_spec(json.dumps({'kind': 'activity', 'provider': 'codex', 'entry': '', 'hosts': {'local': ['b', 'a', 'a']}}))
        self.assertEqual(value['hosts'], {'local': ['a', 'b']})

    def test_terminal_sources_are_not_shared_between_logins(self):
        broker = UpdateBroker()
        spec = {'kind': 'terminal'}
        factory = lambda spec: (lambda: 0, None, 1)
        first_event, second_event = threading.Event(), threading.Event()
        first = broker.acquire([spec], factory, first_event, owner='login-a')
        second = broker.acquire([spec], factory, second_event, owner='login-b')
        self.assertIsNot(first[0][1], second[0][1])
        broker.release(first, first_event)
        broker.release(second, second_event)

    def test_real_cloud_listener_auth_stream_and_disconnect_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            mobile = MobileEvents(directory)
            manager = SimpleNamespace(data_dir=directory, mobile=mobile)
            gateway = SimpleNamespace(bridge=Mock(), web_dir=Path(__file__).resolve().parents[1] / 'web',
                auth=Auth({'mode': 'none'}), display_preferences=DisplayPreferences(directory),
                notifications=manager, slots=threading.BoundedSemaphore(48), terminal_sockets=threading.BoundedSemaphore(8))
            server = create_cloud_server(gateway)
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=2)
            path = '/api/cloud/events?' + urlencode({'spec': json.dumps({'kind': 'notifications'})})
            try:
                connection.request('GET', path)
                self.assertEqual(connection.getresponse().status, 401)
                connection.close()
                token, auth = server.auth.new_session('127.0.0.1', 'cloud-test')
                connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=2)
                connection.request('GET', path, headers={'Cookie': server.auth.cookie_name + '=' + token})
                response = connection.getresponse()
                self.assertEqual(response.status, 200)
                self.assertEqual(next(line for line in response.fp if not line.startswith((b':', b'\n'))), b'data: changed\n')
                self.assertEqual(response.fp.readline(), b'\n')
                mobile.changed()
                self.assertEqual(response.fp.readline(), b'data: changed\n')
                response.close()
                connection.close()
                deadline = time.monotonic() + 2
                while len(server.updates.sources) and time.monotonic() < deadline:
                    time.sleep(.02)
                self.assertEqual(len(server.updates.sources), 0)
                connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=2)
                connection.request('GET', path, headers={'Cookie': server.auth.cookie_name + '=' + token})
                response = connection.getresponse()
                self.assertEqual(next(line for line in response.fp if not line.startswith((b':', b'\n'))), b'data: changed\n')
                self.assertEqual(response.fp.readline(), b'\n')
                server.auth.logout(token)
                self.assertEqual(response.read(), b'')
                self.assertEqual(len(server.updates.sources), 0)
                response.close()
            finally:
                connection.close()
                server.shutdown()
                server.server_close()
                mobile.close()
                thread.join(2)

    def test_direct_batch_auth_and_ordinary_capacity(self):
        with tempfile.TemporaryDirectory() as directory:
            mobile = MobileEvents(directory)
            server = GatewayServer(('127.0.0.1', 0), Mock(), {'auth': {'mode': 'password'}, 'origins': []}, '.')
            server.notifications = SimpleNamespace(data_dir=directory, mobile=mobile)
            states = {'clients': []}
            server.desktop_sessions = SimpleNamespace(clients_status=lambda: dict(states))
            server.slots = threading.BoundedSemaphore(1)
            host = f'127.0.0.1:{server.server_port}'
            server.hosts.add(host)
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            token, auth = server.auth.new_session('127.0.0.1', 'direct-test')
            headers = {'Cookie': f'{server.auth.cookie_name}={token}', 'Origin': f'http://{host}',
                       'Content-Type': 'application/json', 'X-CSRF-Token': auth['csrf']}
            body = json.dumps({'specs': [{'kind': 'notifications'}, {'kind': 'clients'}]})
            event = http.client.HTTPConnection(host, timeout=3)
            short = http.client.HTTPConnection(host, timeout=3)
            try:
                event.request('POST', PATH, body, {**headers, 'X-CSRF-Token': 'invalid'})
                denied = event.getresponse()
                self.assertEqual(denied.status, 403)
                denied.read()
                denied.close()
                event.close()
                deadline = time.monotonic() + 2
                while not server.slots.acquire(blocking=False):
                    self.assertLess(time.monotonic(), deadline, 'denied request retained its slot')
                    time.sleep(.01)
                server.slots.release()
                event.request('POST', PATH, body, headers)
                response = event.getresponse()
                self.assertEqual(response.status, 200)
                seen = set()
                while seen != {0, 1}:
                    line = response.fp.readline()
                    self.assertTrue(line)
                    if line.startswith(b'data: '):
                        seen.update(json.loads(line[6:])['changed'])
                short.request('GET', '/api/health')
                self.assertEqual(short.getresponse().status, 200)
                states['clients'] = [{'id': 'codex'}]
                event_line = next(line for line in response.fp if line.startswith(b'data: '))
                self.assertEqual(json.loads(event_line[6:]), {'changed': [1], 'unavailable': []})
                server.auth.logout(token)
                self.assertEqual(response.read().strip(), b'')
            finally:
                short.close()
                event.close()
                server.shutdown()
                server.server_close()
                mobile.close()
                thread.join(2)
