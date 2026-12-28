import copy
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from bridge.clients.codex.cli_session import AppServerSessions, CodexCliRuntime, _local_cli, _managed_cli


ROOT = Path(__file__).resolve().parents[1]
MANAGED_NAME = 'codex.exe' if os.name == 'nt' else 'codex'


class FakeClient:
    def __init__(self, home):
        self.socket_path = str(home / 'app-server-control' / 'app-server-control.sock')
        self.command = ['codex', 'app-server', 'proxy', '--sock', self.socket_path]
        self.server_info = {'codexHome': str(home), 'userAgent': 'codex-mobile-bridge-cli/0.168.0 (fixture)'}
        self.process = object()
        self.sent = []
        self.replies = []
        self.loaded = True
        self.thread = {'id': 'thread-a', 'cwd': '/original/project', 'modelProvider': 'original-provider',
                       'model': 'original-model', 'status': {'type': 'idle'}, 'turns': [], 'name': 'CLI task'}

    def connect(self):
        return self.server_info

    def is_loaded(self, _thread_id):
        return self.loaded

    def request(self, method, params=None, **_kwargs):
        params = params or {}
        self.sent.append((method, params))
        if method == 'thread/read':
            return {'thread': copy.deepcopy(self.thread)}
        if method == 'thread/turns/list':
            return {'data': copy.deepcopy(self.thread.get('turns', [])[-params.get('limit', 200):]),
                    'nextCursor': None}
        if method == 'turn/start':
            return {'turn': {'id': 'turn-1'}}
        return {}

    def respond(self, request_id, result):
        self.replies.append((request_id, result))

    def close(self):
        self.process = None


class CliSessionSharedContractTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.home = Path(self.temp.name)
        self.sessions = CodexCliRuntime(self.home)

    def tearDown(self):
        self.sessions.close()
        self.temp.cleanup()

    def test_local_cli_inventory_never_connects_or_requires_a_socket(self):
        executable = self.home / 'bin' / MANAGED_NAME
        executable.parent.mkdir()
        executable.write_text('')
        executable.chmod(0o700)
        with patch('bridge.clients.codex.cli_session.shutil.which', return_value=str(executable)), \
                patch.object(self.sessions.client, 'connect') as connect:
            self.assertTrue(self.sessions.available())
        connect.assert_not_called()

    def test_missing_local_cli_is_not_available(self):
        with patch('bridge.clients.codex.cli_session.shutil.which', return_value=None), \
                patch('bridge.clients.codex.cli_session.Catalog.find_runtime', return_value=None):
            self.assertFalse(self.sessions.available())

    def test_retired_direct_entrypoints_are_absent(self):
        for name in ('attach', 'observe', 'refresh', 'call', '_event', '_server_request', '_disconnect',
                     'persisted_identity', 'create', 'archive_call', 'delete_call',
                     '_runtime_home', '_ssh_proxy_command', '_connect_explicit', '_attach_explicit',
                     '_cleanup_failed_join', 'cli_connections', 'release_connection', 'check_release_connection',
                     'model_catalog', 'get_kind', 'validate_skills', 'permission_options', 'supports_goal',
                     'get_goal', 'set_goal', 'set_goal_status', 'edit_goal', 'clear_goal'):
            with self.subTest(name=name):
                self.assertFalse(hasattr(self.sessions, name))

    def test_shared_session_adapter_requires_an_injected_owner_client(self):
        with self.assertRaises(TypeError):
            AppServerSessions(self.home, lambda *_: None, lambda *_: None)

    def test_state_projection_converts_native_timestamps(self):
        stamp = 1794211440
        metadata = {'cwd': '/project', 'modelProvider': 'openai', 'model': None}
        state = AppServerSessions._state({'id': 'thread', 'cwd': '/project', 'modelProvider': 'openai',
            'turns': [{'id': 'turn', 'status': 'completed', 'startedAt': stamp,
                       'completedAt': stamp + 5, 'items': []}]}, [], metadata)
        turn = state['turns'][0]
        self.assertEqual(turn['turnStartedAtMs'], stamp * 1000)
        self.assertEqual(turn['turnCompletedAtMs'], (stamp + 5) * 1000)
        self.assertEqual(state['cwd'], '/project')
        self.assertEqual(state['modelProvider'], 'openai')

    def test_daemon_status_uses_a_read_only_native_probe(self):
        socket_path = Path(self.sessions.client.socket_path)
        socket_path.parent.mkdir(parents=True)
        socket_path.touch()
        report = {'status': 'running', 'socketPath': str(socket_path)}
        with patch('bridge.clients.codex.cli_session._local_cli', return_value='/fixture/codex'), \
                patch('bridge.clients.codex.cli_session.subprocess.run', return_value=
                      subprocess.CompletedProcess([], 0, json.dumps(report))) as run:
            self.assertEqual(self.sessions.daemon_status(), 'running')
            self.assertTrue(self.sessions.daemon_may_be_running())
        self.assertEqual(run.call_args.args[0], ['/fixture/codex', 'app-server', 'daemon', 'version'])
        self.assertEqual(run.call_args.kwargs['env']['CODEX_HOME'], str(self.home))
        self.assertEqual(run.call_args.kwargs['encoding'], 'utf-8')
        self.assertEqual(run.call_args.kwargs['errors'], 'replace')

    def test_daemon_status_ignores_retired_pid_marker(self):
        state = self.home / 'app-server-daemon'
        state.mkdir()
        (state / 'app-server.pid').touch()
        with patch('bridge.clients.codex.cli_session.subprocess.run') as run:
            self.assertEqual(self.sessions.daemon_status(), 'stopped')
            self.assertFalse(self.sessions.daemon_may_be_running())
        run.assert_not_called()

    def test_daemon_probe_error_fails_closed(self):
        socket_path = Path(self.sessions.client.socket_path)
        socket_path.parent.mkdir(parents=True)
        socket_path.touch()
        with patch('bridge.clients.codex.cli_session._local_cli', return_value='/fixture/codex'), \
                patch('bridge.clients.codex.cli_session.subprocess.run', return_value=
                      subprocess.CompletedProcess([], 1, '')):
            self.assertEqual(self.sessions.daemon_status(), 'unknown')
            self.assertTrue(self.sessions.daemon_may_be_running())

    def test_only_independent_home_clears_default_database_environment(self):
        independent = CodexCliRuntime(self.home / 'independent', clear_sqlite_home=True)
        self.addCleanup(independent.close)
        socket_path = Path(independent.client.socket_path)
        socket_path.parent.mkdir(parents=True)
        socket_path.touch()
        with patch.dict('os.environ', {'CODEX_SQLITE_HOME': '/default/sqlite'}), \
                patch('bridge.clients.codex.cli_session._local_cli', return_value='/fixture/codex'), \
                patch('bridge.clients.codex.cli_session.subprocess.run', return_value=
                      subprocess.CompletedProcess([], 0, '{"status":"running"}')) as run:
            self.assertEqual(independent.daemon_status(), 'running')
        self.assertEqual(run.call_args.kwargs['env']['CODEX_HOME'], str(independent.home))
        self.assertNotIn('CODEX_SQLITE_HOME', run.call_args.kwargs['env'])

    def test_managed_cli_uses_only_the_app_server_daemon_package(self):
        executable = self.home / 'packages' / 'app-server-daemon' / 'current' / 'bin' / MANAGED_NAME
        executable.parent.mkdir(parents=True)
        executable.write_text('')
        executable.chmod(0o700)
        self.assertEqual(_managed_cli(self.home), executable)
        with patch('bridge.clients.codex.cli_session.shutil.which', return_value='/other/codex'), \
                patch('bridge.clients.codex.cli_session.Path.home', return_value=self.home):
            self.assertEqual(_local_cli(self.home, 'codex'), str(executable))

    def test_account_model_environment_names_remain_stable(self):
        names = CodexCliRuntime._required_model_environment(
            {'model_providers': {'openai': {'env_key': 'CMB_FIXTURE_KEY'}}}, 'openai', {})
        self.assertEqual(names, {'OPENAI_BASE_URL', 'CMB_FIXTURE_KEY'})
