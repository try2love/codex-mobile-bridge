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
from bridge.api.cloud_events import parse_spec
from bridge.features.network.cloud_updates import CloudUpdates
from bridge.features.notifications.events import MobileEvents


class CloudUpdatesTests(unittest.TestCase):
    def test_shared_source_coalesces_and_releases(self):
        broker = CloudUpdates(limit=2)
        value = [0]
        wake = threading.Event()
        factory = Mock(return_value=(lambda: value[0], lambda old, delay: wake.wait(delay), .01))
        key, first = broker.acquire({'kind': 'notifications'}, factory)
        _, second = broker.acquire({'kind': 'notifications'}, factory)
        self.assertIs(first, second)
        factory.assert_called_once()
        with self.assertRaises(OverflowError):
            broker.acquire({'kind': 'notifications'}, factory)
        time.sleep(.04)
        self.assertEqual(first.revision, 0)
        value[0] = 20
        wake.set()
        deadline = time.monotonic() + 1
        while first.revision == 0 and time.monotonic() < deadline:
            time.sleep(.005)
        self.assertEqual(first.revision, 1)
        broker.release(key, first)
        self.assertFalse(first.stop.is_set())
        broker.release(key, second)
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

    def test_real_cloud_listener_auth_stream_and_disconnect_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            mobile = MobileEvents(directory)
            manager = SimpleNamespace(data_dir=directory, mobile=mobile)
            gateway = SimpleNamespace(bridge=Mock(), web_dir=Path(__file__).resolve().parents[1] / 'web', notifications=manager, slots=threading.BoundedSemaphore(48), terminal_sockets=threading.BoundedSemaphore(8))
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
                self.assertEqual(response.fp.readline(), b'data: changed\n')
                self.assertEqual(response.fp.readline(), b'\n')
                mobile.changed()
                self.assertEqual(response.fp.readline(), b'data: changed\n')
                response.close()
                connection.close()
                deadline = time.monotonic() + 2
                while server.cloud_updates.count and time.monotonic() < deadline:
                    time.sleep(.02)
                self.assertEqual(server.cloud_updates.count, 0)
                connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=2)
                connection.request('GET', path, headers={'Cookie': server.auth.cookie_name + '=' + token})
                response = connection.getresponse()
                self.assertEqual(response.fp.readline(), b'data: changed\n')
                self.assertEqual(response.fp.readline(), b'\n')
                server.auth.logout(token)
                self.assertEqual(response.read(), b'')
                self.assertEqual(server.cloud_updates.count, 0)
                response.close()
            finally:
                connection.close()
                server.shutdown()
                server.server_close()
                mobile.close()
                thread.join(2)
