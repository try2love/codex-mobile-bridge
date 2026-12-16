"""Isolated persistence and real HTTP boundaries for non-sensitive display state."""
import http.client
import json
import tempfile
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch

from bridge.api.httpd import GatewayServer
from bridge.api.update_sources import source_for
from bridge.api.updates import parse_specs
from bridge.app.cloud import create_cloud_server
from bridge.features.sessions.display_preferences import DisplayPreferences, MAX_BYTES, MAX_DEPTH

ROOT = Path(__file__).resolve().parents[1]


class DisplayPreferencesTests(unittest.TestCase):
    def setUp(self):
        parent = ROOT / '.tmp/display-preferences-tests'
        parent.mkdir(parents=True, exist_ok=True)
        self.temporary = tempfile.TemporaryDirectory(dir=parent)
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)
        self.store = DisplayPreferences(self.directory)

    def test_session_list_fields_survive_restart_and_merge_independently(self):
        profile = 'claude:' + 'f' * 32
        choices = {'list-source:codex': 'desktop', 'list-source:claude': 'code',
                   'list-source:antigravity': 'app', 'list-source:' + profile: 'cowork',
                   'list-mode:' + profile: 'project', 'list-mode:deepseek': 'recent'}
        with ThreadPoolExecutor(max_workers=3) as executor:
            list(executor.map(self.store.update, [{'key': key, 'value': {'value': value}}
                                                  for key, value in choices.items()]))
        saved = DisplayPreferences(self.directory).snapshot()
        self.assertEqual(saved['values'], {key: {'value': value} for key, value in choices.items()})
        self.assertEqual(self.store.update({'key': 'list-source:claude', 'value': {'value': 'all'},
                                            'ifAbsent': True}), saved)
        for key, value in [('list-source:claude', {'value': 'desktop'}),
                           ('list-source:codex:../../', {'value': 'cli'}),
                           ('list-source:deepseek', {'value': 'code'}),
                           ('list-mode:codex', {'value': 'recent', 'query': 'private'}),
                           ('list-mode:zcode', {'value': []}),
                           ('list-mode:antigravity', {'value': 'all'})]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.store.update({'key': key, 'value': value})
        self.assertEqual(self.store.snapshot(), saved)

    def test_persistence_and_copy_boundaries(self):
        value = {'chatLayouts': {'narrow': {'fontSize': 19, 'actionOrder': ['quote', 'copy']}}}
        saved = self.store.update({'key': 'appearance', 'value': value})
        self.assertEqual(saved['revision'], 1)
        value['chatLayouts']['narrow']['fontSize'] = 30
        saved['values']['appearance']['chatLayouts']['narrow']['fontSize'] = 4
        restored = DisplayPreferences(self.directory).snapshot()
        self.assertEqual(restored['values']['appearance']['chatLayouts']['narrow']['fontSize'], 19)
        self.assertEqual(restored, self.store.snapshot())
        self.assertLessEqual(self.store.path.stat().st_size, MAX_BYTES)

    def test_invalid_persisted_values_fail_before_gateway_resources_start(self):
        self.store.path.write_text('{"revision":1,"values":{"appearance":[]}}', encoding='utf-8')
        with patch('bridge.api.httpd.MobileUpdates') as updates, patch('bridge.api.httpd.Auth') as auth:
            with self.assertRaisesRegex(ValueError, '必须为对象'):
                GatewayServer(('127.0.0.1', 0), None,
                    {'auth': {'mode': 'password'}, 'origins': []}, ROOT / 'web', self.directory)
        updates.assert_not_called()
        auth.assert_not_called()

    def test_independent_memory_and_gateway_stores(self):
        self.store.update({'key': 'appearance', 'value': {'fontSize': 18}})
        for other in (DisplayPreferences(), DisplayPreferences(self.directory / 'other')):
            self.assertEqual(other.snapshot(), {'revision': 0, 'values': {}})
            other.update({'key': 'composer-preferences', 'value': {}})
            self.assertNotIn('composer-preferences', self.store.snapshot()['values'])

    def test_first_import_is_atomic_and_never_replaces_an_explicit_save(self):
        barrier = threading.Barrier(2)
        def import_value(size):
            barrier.wait()
            return self.store.update({'key': 'appearance', 'value': {'fontSize': size}, 'ifAbsent': True})
        with ThreadPoolExecutor(max_workers=2) as executor:
            results = list(executor.map(import_value, [16, 21]))
        self.assertEqual(results[0], results[1])
        self.assertEqual(self.store.version(), 1)
        saved = self.store.update({'key': 'appearance', 'value': {'fontSize': 24}})
        self.assertEqual(self.store.update({'key': 'appearance', 'value': {'fontSize': 10}, 'ifAbsent': True}), saved)
        self.store.update({'key': 'composer-preferences', 'value': {}, 'ifAbsent': True})
        empty = self.store.snapshot()
        self.assertEqual(self.store.update({'key': 'composer-preferences', 'value': {'legacy': True}, 'ifAbsent': True}), empty)

    def test_concurrent_keys_preserve_both_updates(self):
        with ThreadPoolExecutor(max_workers=2) as executor:
            list(executor.map(self.store.update, [{'key': key, 'value': {'enabled': True}}
                                                  for key in ('appearance', 'composer-preferences')]))
        self.assertEqual(self.store.version(), 2)
        self.assertEqual(set(self.store.snapshot()['values']), {'appearance', 'composer-preferences'})

    def test_invalid_values_and_total_size_leave_existing_data_unchanged(self):
        saved = self.store.update({'key': 'appearance', 'value': {'text': 'a' * 40000}})
        nested = {}
        for _ in range(MAX_DEPTH + 1):
            nested = {'next': nested}
        invalid = [None, [], {}, {'key': 'auth', 'value': {}}, {'key': 'appearance', 'value': []},
                   {'key': 'appearance', 'value': {}, 'token': 'not-a-setting'},
                   {'key': 'appearance', 'value': {}, 'ifAbsent': 1},
                   *({'key': 'appearance', 'value': {'number': number}} for number in (float('nan'), float('inf'), float('-inf'))),
                   {'key': 'appearance', 'value': nested}, {'key': 'appearance', 'value': {'invalid': '\ud800'}},
                   {'key': 'appearance', 'value': {1: 'not-a-string-key'}},
                   {'key': 'appearance', 'value': {'text': '大' * MAX_BYTES}},
                   {'key': 'composer-preferences', 'value': {'text': 'b' * 30000}}]
        contents = self.store.path.read_bytes()
        for body in invalid:
            with self.subTest(body_type=type(body).__name__), self.assertRaises(ValueError):
                self.store.update(body)
            self.assertEqual(self.store.snapshot(), saved)
            self.assertEqual(self.store.path.read_bytes(), contents)

    def test_failed_atomic_save_does_not_publish_or_replace_memory(self):
        saved = self.store.update({'key': 'appearance', 'value': {'fontSize': 18}})
        before = self.store.path.read_bytes()
        with patch('bridge.features.sessions.display_preferences.write_json', side_effect=OSError('disk full')):
            with self.assertRaises(OSError):
                self.store.update({'key': 'appearance', 'value': {'fontSize': 20}})
        self.assertEqual(self.store.snapshot(), saved)
        self.assertEqual(self.store.path.read_bytes(), before)
        self.assertFalse(self.store.wait(saved['revision'], .01))

    def test_condition_wait_wakes_for_real_changes_but_not_ignored_imports(self):
        started = threading.Event()
        def waiter():
            started.set()
            return self.store.wait(0, 1)
        with ThreadPoolExecutor(max_workers=1) as executor:
            future = executor.submit(waiter)
            self.assertTrue(started.wait(1))
            self.store.update({'key': 'appearance', 'value': {}})
            self.assertTrue(future.result(timeout=1))
        self.store.update({'key': 'appearance', 'value': {'legacy': True}, 'ifAbsent': True})
        self.assertFalse(self.store.wait(1, .01))


class DisplayPreferencesHttpTests(unittest.TestCase):
    def setUp(self):
        self.servers = []
        self.server = self.start(GatewayServer(('127.0.0.1', 0), None,
            {'auth': {'mode': 'password', 'sessionHours': 0}, 'origins': []}, ROOT / 'web'))
        self.auth = self.login(self.server)

    def start(self, server):
        origin = 'http://127.0.0.1:' + str(server.server_port)
        server.origins.add(origin)
        server.hosts.add(origin.removeprefix('http://'))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.servers.append((server, thread))
        return server

    def tearDown(self):
        for server, thread in reversed(self.servers):
            server.shutdown()
            server.server_close()
            thread.join(2)

    def login(self, server):
        token, session = server.auth.new_session('127.0.0.1', 'display-fixture')
        return {'Cookie': server.auth.cookie_name + '=' + token, 'X-CSRF-Token': session['csrf']}

    def request(self, server=None, *, body=None, raw=None, headers=None, origin=True, path='/api/display-preferences'):
        server = server or self.server
        fields = {'Content-Type': 'application/json', **(headers or {})}
        if origin is True:
            fields['Origin'] = 'http://127.0.0.1:' + str(server.server_port)
        elif origin:
            fields['Origin'] = origin
        connection = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=3)
        connection.request('POST' if body is not None or raw is not None else 'GET', path,
                           raw if raw is not None else json.dumps(body) if body is not None else None, fields)
        response = connection.getresponse()
        result = response.status, json.loads(response.read())
        connection.close()
        return result

    def test_real_route_rejects_missing_auth_csrf_and_cross_origin(self):
        payload = {'key': 'appearance', 'value': {'fontSize': 20}}
        self.assertEqual(self.request()[0], 401)
        self.assertEqual(self.request(body=payload)[0], 401)
        self.assertEqual(self.request(body=payload, headers={'Cookie': self.auth['Cookie']})[0], 403)
        self.assertEqual(self.request(body=payload, headers={**self.auth, 'X-CSRF-Token': 'wrong'})[0], 403)
        self.assertEqual(self.request(body=payload, headers=self.auth, origin=False)[0], 403)
        for body in (None, payload):
            self.assertEqual(self.request(body=body, headers=self.auth, origin='https://other.example')[0], 403)
            self.assertEqual(self.request(body=body, headers={**self.auth, 'Sec-Fetch-Site': 'cross-site'})[0], 403)
        self.assertEqual(self.server.display_preferences.version(), 0)
        self.assertEqual(self.request(body=payload, headers=self.auth)[0], 200)

    def test_shared_and_cloud_listeners_share_values_but_cloud_auth_remains_separate(self):
        shared = self.start(GatewayServer(('127.0.0.1', 0), None, {}, ROOT / 'web', shared=self.server))
        cloud = self.start(create_cloud_server(self.server))
        cloud_auth = self.login(cloud)
        self.assertIs(shared.display_preferences, self.server.display_preferences)
        self.assertIs(cloud.display_preferences, self.server.display_preferences)
        self.assertIs(cloud.updates, self.server.updates)
        status, saved = self.request(shared, body={'key': 'appearance', 'value': {'fontSize': 22}}, headers=self.auth)
        self.assertEqual(status, 200)
        self.assertEqual(self.request(cloud, headers=cloud_auth), (200, saved))
        self.assertEqual(self.request(cloud, headers=self.auth)[0], 401)
        self.assertEqual(self.request(headers=cloud_auth)[0], 401)
        status, updated = self.request(cloud, body={'key': 'composer-preferences', 'value': {'folded': True}}, headers=cloud_auth)
        self.assertEqual(status, 200)
        self.assertEqual(updated['revision'], 2)
        self.assertEqual(self.request(headers=self.auth), (200, updated))
        for server, auth in ((self.server, self.auth), (cloud, cloud_auth)):
            metadata = self.request(server, path='/api/auth', headers=auth)[1]
            self.assertEqual(metadata['displayPreferences'], {'version': 1, 'gatewayId': saved['gatewayId'], 'sync': True, 'sessionLists': True})
            self.assertIn('display-preferences', metadata['updateTopics'])
        self.server.auth.logout(self.auth['Cookie'].split('=', 1)[1])
        self.assertEqual(self.request(headers=self.auth)[0], 401)
        self.assertEqual(self.request(cloud, headers=cloud_auth)[0], 200)

    def test_different_gateway_stays_isolated(self):
        other = self.start(GatewayServer(('127.0.0.1', 0), None,
            {'auth': {'mode': 'password', 'sessionHours': 0}, 'origins': []}, ROOT / 'web'))
        self.request(body={'key': 'appearance', 'value': {'fontSize': 22}}, headers=self.auth)
        status, empty = self.request(other, headers=self.login(other))
        self.assertEqual(status, 200)
        self.assertNotEqual(empty['gatewayId'], self.server.display_gateway_id)
        self.assertEqual(empty['values'], {})

    def test_invalid_json_objects_reject_without_mutation(self):
        for raw in ('{"key":"appearance","value":{"x":NaN}}',
                    '{"key":"appearance","value":{"x":Infinity}}',
                    '{"key":"appearance","value":{"x":' + '[' * 2000 + '0' + ']' * 2000 + '}}'):
            with self.subTest(raw_prefix=raw[:30]):
                self.assertEqual(self.request(raw=raw, headers=self.auth)[0], 400)
        self.assertEqual(self.request(body={'key': 'auth', 'value': {}}, headers=self.auth)[0], 400)
        self.assertEqual(self.request(body={'key': 'appearance', 'value': {'text': 'x' * MAX_BYTES}}, headers=self.auth)[0], 400)
        for suffix in ('?', '?key=appearance', '?ignored'):
            for body in (None, {'key': 'appearance', 'value': {}}):
                self.assertEqual(self.request(path='/api/display-preferences' + suffix,
                                              body=body, headers=self.auth)[0], 400)
        self.assertEqual(self.server.display_preferences.version(), 0)

    def test_real_update_stream_wakes_on_shared_store_revision(self):
        cloud = self.start(create_cloud_server(self.server))
        cloud_auth = self.login(cloud)
        connection = http.client.HTTPConnection('127.0.0.1', self.server.server_port, timeout=3)
        self.addCleanup(connection.close)
        specs = {'specs': [{'kind': 'display-preferences'}]}
        connection.request('POST', '/api/updates', json.dumps(specs),
            {**self.auth, 'Origin': 'http://127.0.0.1:' + str(self.server.server_port), 'Content-Type': 'application/json'})
        response = connection.getresponse()
        self.addCleanup(response.close)
        self.assertEqual(response.status, 200)
        def event():
            for _ in range(6):
                line = response.readline()
                if line.startswith(b'data: '):
                    return json.loads(line.removeprefix(b'data: '))
            self.fail('No invalidation event')
        self.assertEqual(event(), {'changed': [0], 'unavailable': []})
        self.request(cloud, body={'key': 'appearance', 'value': {'fontSize': 22}}, headers=cloud_auth)
        self.assertEqual(event(), {'changed': [0], 'unavailable': []})
        probe, wait, _ = source_for(cloud, specs['specs'][0], 'other-owner')
        self.assertIs(probe.__self__, self.server.display_preferences)
        self.assertIs(wait.__self__, self.server.display_preferences)
        self.assertEqual(parse_specs(specs), specs['specs'])
        with self.assertRaises(ValueError):
            parse_specs({'specs': [{'kind': 'display-preferences', 'key': 'appearance'}]})


if __name__ == '__main__':
    unittest.main()
