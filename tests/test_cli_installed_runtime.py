"""Cold local CLI continuation uses an installed executable without an App."""
import subprocess
from pathlib import Path
from unittest.mock import Mock, patch

from bridge.app.service import Bridge, DirectCodexRetiredError
from tests.test_cli_bridge_integration import CliBridgeFixture
from tests.test_codex_cli_session import FakeClient


class InstalledLocalCliTests(CliBridgeFixture):
    def setUp(self):
        super().setUp()
        self.bridge.close()
        self.installed = self.home / 'installed-bin' / 'codex'
        self.installed.parent.mkdir()
        self.installed.write_text('#!/bin/sh\nexit 0\n')
        self.installed.chmod(0o700)
        self.path_cli = patch('bridge.clients.codex.cli_session.shutil.which', return_value=str(self.installed))
        self.path_cli.start()
        self.addCleanup(self.path_cli.stop)
        self.bridge = Bridge(self.home, self.home / 'bridge-data')
        self.bridge.ipc.connect = Mock(side_effect=AssertionError('CLI must not connect App'))
        self.native = self.bridge.cli_sessions
        self.fake = FakeClient(self.home)
        self.fake.loaded = False
        self.fake.thread.update(id=self.thread_id, cwd=self.native_state['cwd'], modelProvider='openai')
        original_request = self.fake.request
        def request(method, params, **kwargs):
            result = original_request(method, params, **kwargs)
            if method == 'thread/resume':
                result['modelProvider'] = self.fake.thread['modelProvider']
            return result
        self.fake.request = request
        self.native.client = self.fake

    def test_installed_cli_inventory_does_not_enable_direct_reconnect(self):
        self.assertFalse((self.home / 'packages').exists())
        self.assertFalse((self.home / 'app-server-control').exists())
        self.assertTrue(self.native.available())
        access = self.bridge._access('cli')
        self.assertFalse(access['canReconnect'])
        self.assertIn('Direct Codex', access['reason'])
        with patch('bridge.clients.codex.cli_session.subprocess.run') as run, \
                patch.object(self.fake, 'connect') as connect:
            with self.assertRaises(DirectCodexRetiredError):
                self.bridge.activate(self.thread_id)
        run.assert_not_called()
        connect.assert_not_called()
        self.assertFalse(any(method in ('thread/resume', 'thread/start', 'turn/start')
                             for method, _ in self.fake.sent))
        self.bridge.ipc.connect.assert_not_called()

    def test_installed_cli_inventory_never_connects_to_the_runtime(self):
        with patch.object(self.fake, 'connect') as connect:
            self.assertTrue(self.native.available())
        connect.assert_not_called()

    def test_existing_control_socket_without_proxy_executable_is_not_reconnectable(self):
        socket = Path(self.fake.socket_path)
        socket.parent.mkdir(parents=True)
        socket.touch()
        self.native.configured_cli = str(self.home / 'missing-codex')
        with patch('bridge.clients.codex.cli_session.shutil.which', return_value=None), \
                patch('bridge.clients.codex.cli_session.Catalog.find_runtime', return_value=None):
            self.assertFalse(self.native.available())

    def test_installed_cli_cannot_resume_through_retired_python_gateway(self):
        control_socket = Path(self.fake.socket_path)
        control_socket.parent.mkdir(parents=True)
        control_socket.touch()
        self.fake.server_info['codexHome'] = str(self.home / 'another-home')
        with patch.object(self.fake, 'connect') as connect:
            with self.assertRaises(DirectCodexRetiredError):
                self.bridge.activate(self.thread_id)
        connect.assert_not_called()
        self.assertEqual(self.fake.sent, [])
        self.bridge.ipc.connect.assert_not_called()

    def test_only_an_independent_home_clears_the_default_database_environment(self):
        extra = self.home / 'independent-home'
        extra.mkdir()
        independent = Bridge(extra, extra / 'bridge-data', host='codex:' + '1' * 32,
                             codex_bin=self.installed)
        self.addCleanup(independent.close)
        for native, expected in ((self.native, '/default/sqlite'), (independent.cli_sessions, None)):
            with self.subTest(home=str(native.home)), patch.dict('os.environ', {'CODEX_SQLITE_HOME': '/default/sqlite'}):
                socket = Path(native.client.socket_path)
                socket.parent.mkdir(parents=True, exist_ok=True)
                socket.touch()
                with patch('bridge.clients.codex.cli_session.subprocess.run', return_value=
                        subprocess.CompletedProcess([], 0, '{"status":"running"}')) as run:
                    self.assertEqual(native.daemon_status(), 'running')
                self.assertEqual(run.call_args.kwargs['env']['CODEX_HOME'], str(native.home))
                self.assertEqual(run.call_args.kwargs['env'].get('CODEX_SQLITE_HOME'), expected)
