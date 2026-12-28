"""CLI history, retirement boundaries, and shared RPC contracts using fixtures."""
import http.client
import json
import sqlite3
import tempfile
import threading
import time
import unittest
import uuid
from contextlib import closing
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.api.httpd import GatewayServer
from bridge.app.service import Bridge, DirectCodexRetiredError
from bridge.clients.codex.ipc import IPCError
from bridge.features.auth.auth import password_record


ROOT = Path(__file__).resolve().parents[1]
(ROOT / '.tmp').mkdir(exist_ok=True)


class CliBridgeFixture(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.home = Path(self.temp.name)
        self.thread_id = str(uuid.uuid4())
        self.private_text = 'Private CLI conversation text'
        rollout = self.home / 'sessions' / 'rollout.jsonl'
        rollout.parent.mkdir()
        rollout.write_text(json.dumps({'type': 'response_item', 'payload': {'type': 'message',
            'role': 'assistant', 'content': [{'type': 'text', 'text': self.private_text}]}}) + '\n')
        with closing(sqlite3.connect(self.home / 'state_5.sqlite')) as db, db:
            db.execute('CREATE TABLE threads(id TEXT, title TEXT, cwd TEXT, updated_at INT, archived INT, '
                       'originator TEXT, source TEXT, rollout_path TEXT, model_provider TEXT)')
            db.execute('INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?)',
                       (self.thread_id, 'Private CLI title', '/private/user/project', 1, 0,
                        'codex_cli_rs', 'cli', str(rollout), 'openai'))
        self.native_state = {'id': self.thread_id, 'title': 'CLI fixture', 'cwd': '/private/user/project',
                             'modelProvider': 'openai', 'latestModel': 'test-model',
                             'threadRuntimeStatus': {'type': 'idle'}, 'turns': [], 'requests': []}
        self.cli = Mock()
        self.cli.available.return_value = True
        self.cli.attach.return_value = self.native_state
        self.cli.call.return_value = {'ok': True}
        self.bridge = Bridge(self.home, self.home / 'bridge-data', codex_bin=self.home / 'no-codex',
                             cli_sessions=self.cli)
        self.bridge.ipc.connect = Mock(side_effect=IPCError('desktop absent'))
        self.bridge.ipc.owner = Mock(side_effect=IPCError('no-client-found'))
        self.bridge.ipc.follow = Mock(side_effect=AssertionError('desktop follow'))

    def tearDown(self):
        deadline = time.monotonic() + 2
        while any(session.connecting for session in list(self.bridge.live.values())) and time.monotonic() < deadline:
            time.sleep(.01)
        self.bridge.close()
        self.temp.cleanup()

    def wait_for_background_read(self):
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            session = self.bridge.live.get(self.thread_id)
            if session and not session.connecting and session.history_state is not None:
                return
            time.sleep(.01)
        self.fail('passive history read did not settle')


class DirectCodexRetirementTests(CliBridgeFixture):
    def test_cli_history_remains_read_only_without_native_connection(self):
        rows = self.bridge.list(source='cli')
        self.assertEqual([row['id'] for row in rows], [self.thread_id])
        view = self.bridge.view(self.thread_id)
        self.assertEqual(view['access']['source'], 'cli')
        self.assertTrue(view['access']['readOnly'])
        self.assertFalse(any(view['access'][key] for key in (
            'canSend', 'canInterrupt', 'canApprove', 'canReconnect', 'canChangeModel', 'canSelectSkills')))
        self.assertIn(self.private_text, str(view))
        self.cli.attach.assert_not_called()
        self.cli.observe.assert_not_called()
        self.cli.call.assert_not_called()
        self.cli.create.assert_not_called()

    def test_cli_connection_and_mutation_operations_are_retired(self):
        row_before = self._stored_row()
        actions = (
            lambda: self.bridge.activate(self.thread_id),
            lambda: self.bridge.send(self.thread_id, 'not sent', str(uuid.uuid4())),
            lambda: self.bridge.interrupt(self.thread_id),
            lambda: self.bridge.respond(self.thread_id, 'approval', {'action': 'accept'}),
            lambda: self.bridge.catalog(self.thread_id, kind='models'),
            lambda: self.bridge.linux_permission_options(self.thread_id),
            lambda: self.bridge.archive(self.thread_id, True, str(uuid.uuid4())),
            lambda: self.bridge.deletion(self.thread_id),
            lambda: self.bridge.organization(self.thread_id),
            lambda: self.bridge.organization(self.thread_id, {'section': 'fixture'}),
        )
        for action in actions:
            with self.subTest(action=action), self.assertRaises(DirectCodexRetiredError):
                action()
        self.assertEqual(self._stored_row(), row_before)
        with patch('bridge.features.sessions.create._runtime_operation', side_effect=AssertionError('native metadata runtime')) as runtime:
            with self.assertRaises(DirectCodexRetiredError):
                self.bridge.organization(self.thread_id)
            runtime.assert_not_called()
        self.cli.attach.assert_not_called()
        self.cli.observe.assert_not_called()
        self.cli.call.assert_not_called()
        self.cli.create.assert_not_called()

    def _stored_row(self):
        with closing(sqlite3.connect(self.home / 'state_5.sqlite')) as db:
            return db.execute('SELECT title, archived, source FROM threads WHERE id=?',
                              (self.thread_id,)).fetchone()


class CliDiagnosticsHttpTests(CliBridgeFixture):
    @classmethod
    def setUpClass(cls):
        cls.password = password_record('integration password')

    def setUp(self):
        super().setUp()
        config = {'auth': {'mode': 'password', 'username': 'admin', **self.password}, 'origins': []}
        self.server = GatewayServer(('127.0.0.1', 0), self.bridge, config, ROOT / 'web')
        self.port = self.server.server_address[1]
        self.origin = 'http://127.0.0.1:' + str(self.port)
        self.server.origins.add(self.origin)
        self.server.hosts.add('127.0.0.1:' + str(self.port))
        self.worker = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.worker.start()

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.worker.join(timeout=2)
        super().tearDown()

    def request(self, method, path, body=None, headers=None):
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=3)
        request_headers = {'Origin': self.origin, 'Content-Type': 'application/json', **(headers or {})}
        conn.request(method, path, body=json.dumps(body) if body is not None else None,
                     headers=request_headers)
        response = conn.getresponse()
        result = response.status, dict(response.getheaders()), json.loads(response.read())
        conn.close()
        return result

    def test_diagnostics_requires_login_and_exports_only_aggregate_status(self):
        route = '/api/sessions/diagnostics?thread=' + self.thread_id
        self.assertEqual(self.request('GET', route)[0], 401)
        status, headers, login = self.request('POST', '/api/login',
            {'username': 'admin', 'password': 'integration password'})
        self.assertEqual(status, 200)
        cookie = headers['Set-Cookie'].split(';')[0]
        status, headers, report = self.request('GET', route, headers={'Cookie': cookie})
        self.assertEqual(status, 200)
        self.assertIn('attachment', headers['Content-Disposition'])
        local = report['hosts'][0]
        self.assertEqual(local['target']['origin'], 'cli')
        self.assertEqual(local['target']['read'], 'ready')
        self.assertFalse(local['target']['archived'])
        self.assertNotIn(self.private_text, str(report))
        self.assertNotIn('Private CLI title', str(report))
        self.assertNotIn('/private/user', str(report))
        self.assertNotIn(self.thread_id, str(report))

    def test_direct_reconnect_and_network_routes_are_not_exposed(self):
        status, headers, login = self.request('POST', '/api/login',
            {'username': 'admin', 'password': 'integration password'})
        self.assertEqual(status, 200)
        cookie = headers['Set-Cookie'].split(';')[0]
        route = '/api/sessions/' + self.thread_id
        self.assertEqual(self.request('POST', route + '/reconnect', {'activate': True},
                                      headers={'Cookie': cookie})[0], 403)
        auth = {'Cookie': cookie, 'X-CSRF-Token': login['csrf']}
        for body in ({}, {'progressive': True}, {'activate': True}, {'activate': True, 'rebuild': True},
                     {'sshLoadedCli': True}, {'activate': True, 'sshDesktop': True}):
            with self.subTest(body=body):
                status, _, result = self.request('POST', route + '/reconnect', body, headers=auth)
                self.assertEqual(status, 404)
                self.assertEqual(result, {'error': '接口不存在'})
        status, _, _ = self.request('GET', route + '/cli-network', headers=auth)
        self.assertEqual(status, 404)
        self.cli.attach.assert_not_called()

    def test_retired_cli_mutation_routes_are_not_exposed(self):
        _, headers, login = self.request('POST', '/api/login',
            {'username': 'admin', 'password': 'integration password'})
        auth = {'Cookie': headers['Set-Cookie'].split(';')[0], 'X-CSRF-Token': login['csrf']}
        route = '/api/sessions/' + self.thread_id
        for action, body in (
                ('archive', {'archived': True, 'id': str(uuid.uuid4())}),
                ('delete', {'id': str(uuid.uuid4()), 'scope': [self.thread_id], 'confirmed': True}),
                ('organization', {'sectionId': str(uuid.uuid4())})):
            with self.subTest(action=action):
                status, _, result = self.request('POST', route + '/' + action, body, headers=auth)
                self.assertEqual(status, 404)
                self.assertEqual(result, {'error': '接口不存在'})
        before = self.bridge.store.get(self.thread_id)
        self.assertEqual((before['origin'], before['title']), ('cli', 'Private CLI title'))
        self.cli.attach.assert_not_called()
        self.cli.call.assert_not_called()

    def test_cli_release_requires_login_and_csrf_and_does_not_activate(self):
        route = '/api/cli-connections'
        self.assertEqual(self.request('GET', route)[0], 401)
        _, headers, login = self.request('POST', '/api/login',
            {'username': 'admin', 'password': 'integration password'})
        cookie = headers['Set-Cookie'].split(';')[0]
        manager = Mock()
        manager.view.return_value = {'connections': [], 'operations': []}
        manager.submit.return_value = {'results': []}
        self.server.cli_connections = manager
        body = {'id': str(uuid.uuid4()), 'connections': ['a'], 'mode': 'wait'}
        self.assertEqual(self.request('POST', route, body, headers={'Cookie': cookie})[0], 403)
        manager.submit.assert_not_called()
        self.assertEqual(self.request('POST', route, body,
            headers={'Cookie': cookie, 'X-CSRF-Token': login['csrf']})[0], 200)
        manager.submit.assert_called_once_with(body)
        self.cli.attach.assert_not_called()


if __name__ == '__main__':
    unittest.main()
