"""Default Desktop initialization also prepares ordinary GUI launches."""
import json
import os
import plistlib
import tempfile
import threading
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

from bridge.clients.codex import desktop_runtime as runtime

ROOT = Path(__file__).resolve().parents[1]


class OrdinaryLaunchTests(unittest.TestCase):
    def setUp(self):
        from bridge.platforms.macos import codex_launch
        self.login_patch = patch.object(codex_launch, 'install_login_environment')
        self.login_patch.start()
        self.addCleanup(self.login_patch.stop)
        temporary = tempfile.TemporaryDirectory(dir=ROOT/'.tmp')
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name)
        self.root = self.home/'bridge-desktop-runtime'
        self.root.mkdir(mode=0o700)
        self.helper = self.home/'helper'
        self.helper.write_bytes(b'fixture helper'); self.helper.chmod(0o700)
        self.application = self.home/'Codex.app/Contents/MacOS/Codex'
        self.config = {'version': 1, 'home': str(self.home), 'application': str(self.application),
                       'cli': str(self.home/'Codex.app/Contents/Resources/codex')}
        configuration = self.root/'settings.json'
        configuration.write_text(json.dumps(self.config), encoding='utf-8')
        configuration.chmod(0o600)

    @unittest.skipIf(os.name == 'nt', 'macOS launcher fixture uses POSIX ownership, modes and flock')
    def test_connected_runtime_can_prepare_ordinary_launch_without_rewriting_live_archive(self):
        from bridge.platforms.macos import codex_launch
        with patch.object(runtime.sys, 'platform', 'darwin'), \
             patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
             patch.object(codex_launch, 'get_environment', return_value=None), \
             patch.object(codex_launch, 'set_environment') as install:
            self.assertTrue(runtime.enable_ordinary_launch(self.home, self.application))
            launcher = Path(install.call_args.args[0])
            self.assertEqual(launcher.read_bytes(), self.helper.read_bytes())
            record = runtime._read(self.root/'ordinary-launch.json')
            self.assertEqual(record['application'], str(self.application))
            self.assertEqual(record['home'], str(self.home))
            self.assertEqual(record['cli'], self.config['cli'])
            self.assertIn('codex-desktop-runtime', record['command'])
            first = launcher.read_bytes()
            self.helper.write_bytes(b'new helper')
            runtime.enable_ordinary_launch(self.home, self.application)
            self.assertNotEqual(Path(install.call_args.args[0]), launcher)
            self.assertEqual(launcher.read_bytes(), first)

    @unittest.skipIf(os.name == 'nt', 'macOS launcher fixture uses POSIX ownership, modes and flock')
    def test_other_software_launch_override_is_preserved(self):
        from bridge.platforms.macos import codex_launch
        with patch.object(runtime.sys, 'platform', 'darwin'), \
             patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
             patch.object(codex_launch, 'get_environment', return_value='/external/custom-codex'), \
             patch.object(codex_launch, 'set_environment') as install:
            with self.assertRaisesRegex(ValueError, '启动配置'):
                runtime.enable_ordinary_launch(self.home, self.application)
            install.assert_not_called()
            self.assertFalse((self.root/'ordinary-launch.json').exists())

    @unittest.skipIf(os.name == 'nt', 'macOS launcher fixture uses POSIX ownership, modes and flock')
    def test_existing_owned_launch_path_is_refreshed_without_overwriting_other_keys(self):
        from bridge.platforms.macos import codex_launch
        old = self.root/'gui'/'old-generation'/'codex-launcher'
        with patch.object(runtime.sys, 'platform', 'darwin'), \
             patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
             patch.object(codex_launch, 'get_environment', return_value=str(old)), \
             patch.object(codex_launch, 'set_environment') as install:
            self.assertTrue(runtime.enable_ordinary_launch(self.home, self.application))
            self.assertEqual(len(install.call_args.args), 1)

    @unittest.skipIf(os.name == 'nt', 'macOS registration update ordering')
    def test_loaded_job_is_updated_before_final_environment_write(self):
        from bridge.platforms.macos import codex_launch
        order = []
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
                patch.object(codex_launch, 'get_environment', return_value=None), \
                patch.object(codex_launch, 'install_login_environment', side_effect=lambda *_: order.append('job')), \
                patch.object(codex_launch, 'set_environment', side_effect=lambda *_: order.append('environment')):
            self.assertTrue(runtime.enable_ordinary_launch(self.home, self.application))
        self.assertEqual(order, ['job', 'environment'])

    @unittest.skipIf(os.name == 'nt', 'macOS registration update ordering')
    def test_external_environment_changed_during_job_update_is_preserved(self):
        from bridge.platforms.macos import codex_launch
        environment = [None]
        def update(*_):
            environment[0] = '/external/new-override'
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
                patch.object(codex_launch, 'get_environment', side_effect=lambda: environment[0]), \
                patch.object(codex_launch, 'install_login_environment', side_effect=update), \
                patch.object(codex_launch, 'set_environment') as write:
            with self.assertRaisesRegex(ValueError, '保留原配置'):
                runtime.enable_ordinary_launch(self.home, self.application)
        write.assert_not_called()

    def test_other_platforms_and_changed_app_are_not_registered(self):
        with patch.object(runtime.sys, 'platform', 'freebsd'):
            self.assertFalse(runtime.enable_ordinary_launch(self.home, self.application))
        with patch.object(runtime.sys, 'platform', 'darwin'), patch.object(runtime, 'settings', return_value=self.config):
            with self.assertRaisesRegex(ValueError, '程序已变化'):
                runtime.enable_ordinary_launch(self.home, self.home/'Other.app/Contents/MacOS/Other')

    @unittest.skipIf(os.name == 'nt', 'macOS login job verifies POSIX ownership and permission modes')
    def test_login_job_is_private_idempotent_and_bound_to_owned_dispatcher(self):
        from bridge.platforms.macos import codex_launch
        launcher = self.root/'gui'/'generation'/'codex-launcher'
        # Exercise the real writer under an isolated user Library.
        self.login_patch.stop()
        launch_agents = self.home/'Library/LaunchAgents'
        launch_agents.mkdir(parents=True, exist_ok=True)
        launch_agents.chmod(0o700)
        with patch.object(codex_launch.Path, 'home', return_value=self.home), \
                patch.object(codex_launch, '_login_service', return_value=None), \
                patch.object(codex_launch, '_sync_login_environment'):
            codex_launch.install_login_environment(launcher)
            target = self.home/'Library/LaunchAgents'/(codex_launch.LABEL+'.plist')
            value = plistlib.loads(target.read_bytes())
            self.assertEqual(value['ProgramArguments'], [str(launcher), '--register-environment'])
            self.assertEqual(target.stat().st_mode & 0o777, 0o600)
            before = target.stat().st_mtime_ns
            codex_launch.install_login_environment(launcher)
            self.assertEqual(target.stat().st_mtime_ns, before)
            value['ProgramArguments'] = ['/other/command', '--register-environment']
            target.write_bytes(plistlib.dumps(value))
            with self.assertRaisesRegex(ValueError, '保留原配置'):
                codex_launch.install_login_environment(launcher)

    @unittest.skipIf(os.name == 'nt', 'macOS registration uses POSIX ownership and flock')
    def test_missing_registration_is_repaired_without_active_runtime_or_new_initialization(self):
        from bridge.platforms.macos import codex_launch
        runtime.record_preparation(self.home, str(uuid.uuid4()), complete=True)
        before = {name: (self.root/name).read_bytes() for name in ('settings.json', 'preparation.json')}
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
                patch.object(codex_launch, 'get_environment', return_value=None), \
                patch.object(codex_launch, 'set_environment') as install, \
                patch.object(runtime, 'configure') as configure, patch.object(runtime, 'connect') as connect:
            result = runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'])
            self.assertEqual(result['state'], 'ready')
            install.assert_called_once()
            self.assertFalse((self.root/'active.json').exists())
            configure.assert_not_called(); connect.assert_not_called()
            launcher = install.call_args.args[0]
            with patch.object(codex_launch, 'get_environment', return_value=str(launcher)):
                mtime = (self.root/'ordinary-launch.json').stat().st_mtime_ns
                runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'])
                self.assertEqual((self.root/'ordinary-launch.json').stat().st_mtime_ns, mtime)
                install.assert_called_once()
            # Loss of the GUI environment is repaired even when the files survived.
            runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'])
            self.assertEqual(install.call_count, 2)
        self.assertEqual({name: (self.root/name).read_bytes() for name in before}, before)

    @unittest.skipIf(os.name == 'nt', 'macOS registration uses POSIX ownership and flock')
    def test_repair_preserves_pending_absent_or_invalid_initialization(self):
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'enable_ordinary_launch') as install:
            self.assertIsNone(runtime.repair_ordinary_launch(self.home, self.application, self.config['cli']))
            runtime.record_preparation(self.home, str(uuid.uuid4()))
            before = (self.root/'preparation.json').read_bytes()
            self.assertIsNone(runtime.repair_ordinary_launch(self.home, self.application, self.config['cli']))
            self.assertEqual((self.root/'preparation.json').read_bytes(), before)
            (self.root/'preparation.json').write_text('{}')
            result = runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'])
            self.assertEqual(result['state'], 'failed')
            self.assertEqual(runtime.ordinary_launch_status(self.home)['lastError'], result['error'])
            install.assert_not_called()

    @unittest.skipIf(os.name == 'nt', 'macOS registration uses POSIX ownership and flock')
    def test_repair_checks_selected_identity_lock_and_cancellation(self):
        runtime.record_preparation(self.home, str(uuid.uuid4()), complete=True)
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'enable_ordinary_launch') as install:
            result = runtime.repair_ordinary_launch(self.home, self.home/'Other.app', self.config['cli'])
            self.assertEqual(result['state'], 'failed')
            result = runtime.repair_ordinary_launch(self.home, self.application, self.home/'other-cli')
            self.assertEqual(result['state'], 'failed')
            self.assertIsNone(runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'], cancelled=lambda: True))
            with runtime.initialization_lock(self.home), self.assertRaises(runtime.DesktopRuntimeBusy):
                runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'])
            install.assert_not_called()

    @unittest.skipIf(os.name == 'nt', 'macOS registration uses POSIX ownership and flock')
    def test_repair_failure_is_persistent_and_not_misreported_as_current_readiness(self):
        from bridge.platforms.macos import codex_launch
        runtime.record_preparation(self.home, str(uuid.uuid4()), complete=True)
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
                patch.object(codex_launch, 'get_environment', return_value='/external/override'), \
                patch.object(codex_launch, 'set_environment') as install:
            result = runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'])
            self.assertEqual(result['state'], 'failed')
            self.assertIn('保留原配置', result['error'])
            saved = runtime.ordinary_launch_status(self.home)
            self.assertEqual(saved['state'], 'unchecked')
            self.assertEqual(saved['lastError'], result['error'])
            self.assertEqual((self.root/'ordinary-launch-status.json').stat().st_mode & 0o777, 0o600)
            install.assert_not_called()
            self.assertFalse((self.root/'ordinary-launch.json').exists())

    @unittest.skipIf(os.name == 'nt', 'macOS registration uses POSIX ownership and flock')
    def test_cancellation_during_environment_read_does_not_publish_registration(self):
        from bridge.platforms.macos import codex_launch
        runtime.record_preparation(self.home, str(uuid.uuid4()), complete=True)
        cancelled = threading.Event()
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
                patch.object(codex_launch, 'get_environment', side_effect=lambda: cancelled.set()), \
                patch.object(codex_launch, 'set_environment') as install:
            self.assertIsNone(runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'], cancelled=cancelled.is_set))
            install.assert_not_called()
        self.assertFalse((self.root/'ordinary-launch.json').exists())
        self.assertFalse((self.root/'gui').exists())

    @unittest.skipIf(os.name == 'nt', 'macOS registration uses POSIX ownership and flock')
    def test_invalid_configuration_and_receipt_shapes_never_register(self):
        runtime.record_preparation(self.home, str(uuid.uuid4()), complete=True)
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'enable_ordinary_launch') as install:
            for name in ('settings.json', 'preparation.json'):
                target = self.root/name
                original = target.read_bytes()
                for value in ([], None, 'invalid'):
                    with self.subTest(name=name, value=value):
                        target.write_text(json.dumps(value))
                        result = runtime.repair_ordinary_launch(self.home, self.application, self.config['cli'])
                        self.assertEqual(result['state'], 'failed')
                        self.assertEqual(runtime.ordinary_launch_status(self.home)['lastError'], result['error'])
                        self.assertEqual(json.loads(target.read_text()), value)
                target.write_bytes(original)
            install.assert_not_called()

    @unittest.skipIf(os.name == 'nt', 'macOS registration uses POSIX ownership and flock')
    def test_repair_preserves_durable_release_and_unconfigured_homes(self):
        runtime.record_preparation(self.home, str(uuid.uuid4()), complete=True)
        runtime._write(self.root/'takeover.json', json.dumps({
            'version': 1, 'home': str(self.home), 'enabled': False}))
        with patch.object(runtime.sys, 'platform', 'darwin'), \
                patch.object(runtime, 'enable_ordinary_launch') as install:
            self.assertIsNone(runtime.repair_ordinary_launch(self.home, self.application, self.config['cli']))
            fresh = self.home/'unconfigured'
            self.assertIsNone(runtime.repair_ordinary_launch(fresh, self.application, self.config['cli']))
            self.assertFalse(fresh.exists())
            install.assert_not_called()
        self.assertFalse((self.root/'ordinary-launch-status.json').exists())

    @unittest.skipIf(os.name == 'nt', 'macOS status receipt uses POSIX ownership')
    @patch.object(runtime.sys, 'platform', 'darwin')
    def test_status_history_retains_failure_without_reusing_readiness_or_rewriting_each_check(self):
        with patch.object(runtime.time, 'time', return_value=1000):
            runtime.record_ordinary_launch_status(self.home, error='fixture conflict')
        with patch.object(runtime.time, 'time', return_value=1001):
            repaired = runtime.record_ordinary_launch_status(self.home, ready=True)
        self.assertEqual(repaired['state'], 'ready')
        self.assertIsNone(repaired['error'])
        self.assertEqual(repaired['lastError'], 'fixture conflict')
        target = self.root/'ordinary-launch-status.json'
        saved = target.read_bytes()
        with patch.object(runtime.time, 'time', return_value=1031):
            runtime.record_ordinary_launch_status(self.home, ready=True)
        self.assertEqual(target.read_bytes(), saved)
        self.assertEqual(runtime.ordinary_launch_status(self.home),
            {'state': 'unchecked', 'lastCheckedAt': 1001, 'lastError': 'fixture conflict'})

    @unittest.skipIf(os.name == 'nt', 'macOS status receipt uses POSIX ownership')
    @patch.object(runtime.sys, 'platform', 'darwin')
    def test_status_history_rejects_invalid_data(self):
        runtime.record_ordinary_launch_status(self.home, ready=True)
        target = self.root/'ordinary-launch-status.json'
        original = runtime._read(target)
        for value in ([], None, {**original, 'checkedAt': 'invalid'}, {**original, 'lastError': {}},
                      {**original, 'home': '/other/home'}, {**original, 'state': 'unknown'}):
            with self.subTest(value=value):
                target.write_text(json.dumps(value))
                with self.assertRaisesRegex(ValueError, '记录无法核验'):
                    runtime.ordinary_launch_status(self.home)

    @unittest.skipIf(os.name == 'nt', 'macOS actual attachment evidence')
    @patch.object(runtime.sys, 'platform', 'darwin')
    def test_registration_ready_does_not_prove_this_app_loaded_the_component(self):
        runtime.record_ordinary_launch_status(self.home, ready=True)
        self.assertEqual(runtime.current_launch_status(self.home), {'state': 'not-loaded'})

    @unittest.skipIf(os.name == 'nt', 'macOS actual attachment evidence')
    @patch.object(runtime.sys, 'platform', 'darwin')
    def test_loaded_status_checks_live_processes_and_endpoint_without_exposing_token(self):
        generation = str(uuid.uuid4())
        app = {'pid': 11, 'parent': 1, 'image': str(self.application)}
        adapter = {'pid': 12, 'parent': 11, 'image': '/fixture/adapter'}
        native = {'pid': 13, 'parent': 12, 'image': self.config['cli']}
        record = {**self.config, 'ready': True, 'app': app, 'adapter': adapter, 'runtime': native,
                  'generation': generation, 'socket': str(runtime.socket_path(self.home, generation)),
                  'transport': 'desktop-stdio', 'controlToken': 'a' * 64}
        runtime._write(self.root / 'active.json', json.dumps(record))
        identities = {11: app, 12: adapter, 13: native}
        with patch.object(runtime, 'process_identity', side_effect=identities.__getitem__), \
                patch.object(runtime, 'verified_socket', return_value=('fixture socket', 1)), \
                patch.object(runtime, 'connect') as connect:
            self.assertEqual(runtime.current_launch_status(self.home),
                {'state': 'loaded', 'appPid': 11, 'adapterPid': 12, 'runtimePid': 13})
            identities[13] = {**native, 'parent': 99}
            self.assertEqual(runtime.current_launch_status(self.home), {'state': 'unavailable'})
            identities[13] = native
            record['home'] = '/another/profile'
            runtime._write(self.root / 'active.json', json.dumps(record))
            self.assertEqual(runtime.current_launch_status(self.home), {'state': 'unavailable'})
            connect.assert_not_called()

    @unittest.skipIf(os.name == 'nt', 'macOS actual attachment evidence')
    @patch.object(runtime.sys, 'platform', 'darwin')
    def test_broken_or_released_attachment_is_not_loaded(self):
        runtime._write(self.root / 'active.json', '[]')
        self.assertEqual(runtime.current_launch_status(self.home), {'state': 'unavailable'})
        runtime._write(self.root / 'takeover.json', json.dumps({
            'version': 1, 'home': str(self.home), 'enabled': False}))
        self.assertEqual(runtime.current_launch_status(self.home), {'state': 'disabled'})


if __name__ == '__main__':
    unittest.main()
