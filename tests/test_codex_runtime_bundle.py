"""Isolated onedir fixtures exercise launch commands and gateway replacement."""
import json
import os
from pathlib import Path
import shlex
import shutil
import tempfile
import unittest
from unittest.mock import patch

from bridge.clients.codex import desktop_runtime as runtime

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipIf(os.name == 'nt', 'macOS bundle fixture uses POSIX modes and symlinks')
class RuntimeBundleTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(temporary.cleanup)
        self.area = Path(temporary.name)
        self.home = self.area / 'home'
        self.home.mkdir(mode=0o700)
        self.source = self.area / 'Bridge.app/Contents/Resources/gateway'
        internal = self.source / '_internal'
        internal.mkdir(parents=True)
        self.executable = self.source / 'codex-mobile-gateway'
        self.executable.write_bytes(b'fixture executable')
        self.executable.chmod(0o755)
        (internal / 'library').write_bytes(b'dependency-one')
        (internal / 'library-link').symlink_to('library')
        self.application = self.area / 'Codex.app/Contents/MacOS/Codex'
        self.cli = self.area / 'native-codex'
        self.helper = self.area / 'helper'
        self.helper.write_bytes(b'helper')
        self.helper.chmod(0o700)
        for name, value in [('platform', 'darwin'), ('frozen', True), ('executable', str(self.executable))]:
            patched = patch.object(runtime.sys, name, value, create=True)
            patched.start()
            self.addCleanup(patched.stop)

    def configure(self):
        runtime._configure(self.home, self.application, self.cli)
        command = shlex.split((runtime.directory(self.home) / 'codex-cli').read_text().splitlines()[-1])
        return Path(command[1])

    def test_shell_and_ordinary_launch_use_complete_independent_bundle(self):
        from bridge.platforms.macos import codex_launch, updates
        executable = self.configure()
        self.assertNotEqual(executable, self.executable)
        self.assertTrue(executable.is_relative_to(runtime.directory(self.home)))
        with patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
                patch.object(codex_launch, 'get_environment', return_value=None), \
                patch.object(codex_launch, 'set_environment'), \
                patch.object(codex_launch, 'install_login_environment'):
            runtime.enable_ordinary_launch(self.home, self.application)
        record = runtime._read(runtime.directory(self.home) / 'ordinary-launch.json')
        self.assertEqual(record['command'][0], str(executable))
        # An adapter executing this copy cannot match the installation being replaced.
        with patch.object(updates, 'processes', side_effect=lambda matches: [7] if matches(str(executable)) else []), \
                patch.object(updates, 'Native') as native:
            updates.require_update_ready(self.executable)
            native.assert_not_called()
        shutil.rmtree(self.source)
        self.assertEqual(executable.read_bytes(), b'fixture executable')
        self.assertEqual((executable.parent / '_internal/library-link').read_bytes(), b'dependency-one')
        self.assertTrue((executable.parent / '_internal/library-link').is_symlink())

    def test_linux_launcher_survives_replacing_gateway_installation(self):
        with patch.object(runtime.sys, 'platform', 'linux'):
            executable = self.configure()
            shutil.rmtree(self.source)
            self.assertEqual(executable.read_bytes(), b'fixture executable')
            self.assertEqual((executable.parent / '_internal/library-link').read_bytes(), b'dependency-one')
            self.assertEqual(runtime.launch_environment(self.home, self.application)['CODEX_CLI_PATH'],
                             str(runtime.directory(self.home) / 'codex-cli'))

    def test_dependency_update_creates_new_generation_and_preserves_old_for_rollback(self):
        first = self.configure()
        first_stat = first.stat()
        self.assertEqual(self.configure(), first)
        self.assertEqual(first.stat().st_ino, first_stat.st_ino)
        (self.source / '_internal/library').write_bytes(b'dependency-two')
        second = self.configure()
        self.assertNotEqual(second, first)
        self.assertEqual((first.parent / '_internal/library').read_bytes(), b'dependency-one')
        (self.source / '_internal/library').write_bytes(b'dependency-one')
        self.assertEqual(self.configure(), first)

    def test_active_registered_and_staged_bundles_are_independent(self):
        from types import SimpleNamespace
        first = self.configure()
        self.executable.write_bytes(b'new registration')
        registered = self.configure()
        self.executable.write_bytes(b'new gateway')
        runtime.record_preparation(self.home, 'completed', complete=True)
        ipc = SimpleNamespace(hosted=True, hosted_generation='a', component_revision=0)
        app = {'pid': 8}
        endpoint = {'generation': 'a', 'record': {'app': app, 'adapter': {'image': str(first)}}}
        config = runtime.settings(self.home)
        with patch.object(runtime, 'hosted_endpoint', return_value=endpoint):
            target = runtime.update_target(self.home, config, ipc)
            self.assertEqual(target[:2], ('a', app))
            self.assertNotIn(Path(target[2]), (first, registered))
            runtime.check_update_target(self.home, config, target)
            self.assertEqual(config, runtime.settings(self.home))
            for revision in (None, True, '0', runtime.HOST_REVISION, runtime.HOST_REVISION + 1):
                ipc.component_revision = revision
                self.assertIsNone(runtime.update_target(self.home, config, ipc))
            ipc.component_revision = 0
            ipc.composer_predictions = ipc.prediction_options = True
            self.assertIsNone(runtime.update_target(self.home, config, ipc))
            ipc.composer_predictions = ipc.prediction_options = False
            with patch.object(runtime, 'owns_registration', return_value=False):
                self.assertIsNone(runtime.update_target(self.home, config, ipc))
            endpoint['generation'] = 'b'
            with self.assertRaises(ValueError):
                runtime.check_update_target(self.home, config, target)
            endpoint['generation'] = 'a'
            first.write_bytes(b'not the verified adapter')
            with self.assertRaises(ValueError):
                runtime.update_target(self.home, config, ipc)

    def test_completed_upgrade_stages_both_launch_paths_and_keeps_running_owner(self):
        from bridge.platforms.macos import codex_launch
        first = self.configure()
        root = runtime.directory(self.home)
        runtime.record_preparation(self.home, 'prepared', complete=True)
        runtime._write(root / 'active.json', json.dumps({'ready': True, 'adapter': {'image': str(first)}}))
        original = {file: (root/file).read_bytes() for file in ('settings.json', 'preparation.json', 'active.json')}
        self.executable.write_bytes(b'upgraded executable')
        with patch.object(runtime, 'ordinary_launch_helper', return_value=self.helper), \
                patch.object(codex_launch, 'get_environment', return_value=None), \
                patch.object(codex_launch, 'set_environment'), patch.object(codex_launch, 'install_login_environment'), \
                patch.object(runtime, 'configure', side_effect=AssertionError('live reconfiguration')):
            with runtime.exclusive_lock(self.home, 'runtime'):
                runtime.repair_ordinary_launch(self.home, self.application, self.cli)
                gui = runtime._read(root/'ordinary-launch.json')
                second = Path(gui['command'][0])
                self.assertNotEqual(first, second)
                self.assertEqual(second.read_bytes(), b'upgraded executable')
                self.assertEqual(shlex.split((root/'codex-cli').read_text().splitlines()[-1])[1], str(second))
                self.assertTrue(runtime.owned_cli_override(self.home, str(root/'codex-cli'), set()))
                stamp = (root/'codex-cli').stat().st_mtime_ns
                runtime.repair_ordinary_launch(self.home, self.application, self.cli)
                self.assertEqual((root/'codex-cli').stat().st_mtime_ns, stamp)
        self.assertEqual({file:(root/file).read_bytes() for file in original}, original)
        self.assertEqual(first.read_bytes(), b'fixture executable')

    def test_only_the_prepared_generation_can_become_the_next_writer(self):
        from bridge.platforms.linux import codex_launch
        with patch.object(runtime.sys, 'platform', 'linux'), patch.object(codex_launch, 'install'):
            first = self.configure()
            config = runtime.settings(self.home)
            self.executable.write_bytes(b'upgrade')
            runtime.record_preparation(self.home, 'pending', complete=False)
            self.assertIsNone(runtime.repair_ordinary_launch(self.home, self.application, self.cli))
            runtime.record_preparation(self.home, 'pending', complete=True)
            self.assertEqual(runtime.repair_ordinary_launch(self.home, self.application, self.cli)['state'], 'ready')
            script = runtime.directory(self.home)/'codex-cli'
            second = Path(shlex.split(script.read_text().splitlines()[-1])[1])
            self.assertNotEqual(first, second)
            with self.assertRaises(ValueError):
                runtime.launched_generation(self.home, config)
            with patch.object(runtime.sys, 'executable', str(second)):
                selected = runtime.launched_generation(self.home, config)
                self.assertEqual(selected, {**config, 'command': [str(second)]})
                self.assertEqual(runtime.settings(self.home), config)
                script.write_text('# custom command\n' + script.read_text())
                with self.assertRaises(ValueError):
                    runtime.launched_generation(self.home, config)

    def test_first_desktop_initialize_after_natural_exit_commits_only_the_ready_generation(self):
        from bridge.platforms.linux import codex_launch
        from bridge.clients.codex import desktop_runtime_host as host
        with patch.object(runtime.sys, 'platform', 'linux'), patch.object(codex_launch, 'install'):
            first = self.configure()
            self.executable.write_bytes(b'next gateway')
            runtime.record_preparation(self.home, 'ok', complete=True)
            runtime.repair_ordinary_launch(self.home, self.application, self.cli)
            root = runtime.directory(self.home)
            next_image = shlex.split((root/'codex-cli').read_text().splitlines()[-1])[1]
            self.assertNotEqual(str(first), next_image)
            path = root/'settings.json'
            with patch.object(runtime.sys, 'executable', next_image), \
                    patch.dict(os.environ, {'CODEX_HOME':str(self.home)}, clear=True), \
                    patch.object(host, 'process_identity'), patch.object(host, 'DesktopInput') as reader, \
                    patch.object(runtime, 'desktop_owner', return_value=({}, None)), \
                    patch('bridge.clients.codex.desktop_host.serve', return_value=0) as serve:
                reader.return_value.readline.return_value = b'{"method":"initialize","params":{"clientInfo":{"name":"Codex Desktop"}}}\n'
                with runtime.exclusive_lock(self.home, 'runtime'), self.assertRaises(runtime.DesktopRuntimeBusy):
                    host.run(path, ['app-server'])
                self.assertEqual(runtime.settings(self.home)['command'], [str(first)])
                self.assertEqual(host.run(path, ['app-server']), 0)
                self.assertEqual(runtime.settings(self.home)['command'], [next_image])
                self.assertEqual(serve.call_args.args[0], runtime.settings(self.home))
                self.assertEqual(first.read_bytes(), b'fixture executable')

    def test_other_gateway_never_replaces_registration_or_stages_its_own_bundle(self):
        self.configure()
        root = runtime.directory(self.home)
        runtime.record_preparation(self.home, 'prepared', complete=True)
        original = (root/'codex-cli').read_bytes()
        with patch.object(runtime.sys, 'executable', str(self.area/'Test'/self.executable.name)), \
                patch.object(runtime, 'ordinary_launch_helper', side_effect=AssertionError('foreign registration')), \
                patch.object(runtime, '_runtime_command', side_effect=AssertionError('foreign bundle')):
            self.assertIsNone(runtime.repair_ordinary_launch(self.home, self.application, self.cli))
            self.assertFalse(runtime.enable_ordinary_launch(self.home, self.application))
        self.assertEqual(original, (root/'codex-cli').read_bytes())
        self.assertFalse((root/'ordinary-launch.json').exists())

    def test_linux_next_launch_updates_a_verified_script_only(self):
        from bridge.platforms.linux import codex_launch
        with patch.object(runtime.sys, 'platform', 'linux'), patch.object(codex_launch, 'install'):
            first = self.configure()
            root = runtime.directory(self.home)
            runtime.record_preparation(self.home, 'prepared', complete=True)
            launcher = root/'codex-cli'
            self.executable.write_bytes(b'new version')
            runtime.enable_ordinary_launch(self.home, self.application)
            next_path = Path(shlex.split(launcher.read_text().splitlines()[-1])[1])
            self.assertNotEqual(first, next_path)
            self.assertTrue(runtime.owned_cli_override(self.home, str(launcher), set()))
            self.assertEqual(first.read_bytes(), b'fixture executable')
            self.executable.write_bytes(b'another upgrade')
            runtime.enable_ordinary_launch(self.home, self.application)
            self.assertNotIn(str(next_path), launcher.read_text())
            launcher.write_text('preserve my override')
            with self.assertRaises(ValueError):
                runtime.enable_ordinary_launch(self.home, self.application)
            self.assertEqual(launcher.read_text(), 'preserve my override')

    def test_corrupt_existing_bundle_is_rejected_without_overwrite(self):
        first = self.configure()
        first.write_bytes(b'corrupt')
        with self.assertRaisesRegex(ValueError, '运行时副本'):
            self.configure()
        self.assertEqual(first.read_bytes(), b'corrupt')

    def test_external_dependency_link_is_rejected_before_publishing_launcher(self):
        outside = self.area / 'outside'
        outside.write_bytes(b'not part of bundle')
        (self.source / '_internal/escape').symlink_to(outside)
        with self.assertRaisesRegex(ValueError, '运行时.*路径'):
            self.configure()
        self.assertFalse((runtime.directory(self.home) / 'codex-cli').exists())

    def test_owned_launcher_verification_is_read_only_and_survives_gateway_upgrade(self):
        self.configure()
        launcher = runtime.directory(self.home) / 'codex-cli'
        self.executable.write_bytes(b'new executable')
        with patch.object(runtime, '_runtime_command', side_effect=AssertionError('read must not stage')):
            self.assertTrue(runtime.owned_cli_override(self.home, str(launcher), set()))
        self.assertEqual(len(list((runtime.directory(self.home) / 'bundles').iterdir())), 1)

    def test_legacy_shell_registration_remains_owned_without_staging(self):
        root = runtime.private_directory(runtime.directory(self.home))
        config = {'version': 1, 'home': str(self.home), 'application': str(self.application), 'cli': str(self.cli)}
        runtime._write(root / 'settings.json', json.dumps(config))
        runtime._write(root / 'codex-cli', runtime._shell_launcher_script(self.home, self.cli), 0o700)
        self.assertTrue(runtime.owned_cli_override(self.home, str(root / 'codex-cli'), set()))
        self.assertFalse((root / 'bundles').exists())


@unittest.skipUnless(os.name == 'nt', 'Requires real Windows private-directory ACLs')
class WindowsRuntimeBundleTests(unittest.TestCase):
    def test_configured_dispatcher_keeps_private_bundle_after_installation_replacement(self):
        from bridge.platforms.windows import codex_launch, local_service
        with tempfile.TemporaryDirectory(dir=ROOT / '.tmp') as temporary:
            area = Path(temporary).resolve()
            home = area / 'home'; home.mkdir()
            source = area / 'installed/gateway'
            internal = source / '_internal'; internal.mkdir(parents=True)
            executable = source / 'codex-mobile-gateway.exe'; executable.write_bytes(b'fixture executable')
            (internal / 'dependency.dll').write_bytes(b'dependency-one')
            application, cli = area / 'Codex.exe', area / 'codex.exe'
            with patch.object(runtime.sys, 'frozen', True, create=True), \
                    patch.object(runtime.sys, 'executable', str(executable)), \
                    patch.object(runtime, 'launcher_settings', return_value={'launcher': str(executable), 'sandboxFamily': 'fixture'}):
                runtime._configure(home, application, cli)
                value = runtime.settings(home)
                retained = Path(value['launcher'])
                self.assertEqual(value['command'], [str(retained)])
                self.assertNotEqual(retained, executable)
                local_service.directory(retained.parent)
                shutil.rmtree(source)
                with patch.object(codex_launch, 'install', return_value=area / 'helper.exe') as install, \
                        patch.object(runtime, 'ordinary_launch_helper', return_value=area / 'helper.exe'):
                    runtime.launch_environment(home, application)
                self.assertEqual(install.call_args.args[3][0], str(retained))
                self.assertEqual(retained.read_bytes(), b'fixture executable')
                self.assertEqual((retained.parent / '_internal/dependency.dll').read_bytes(), b'dependency-one')
                self.assertEqual(runtime.settings(home), value)
                retained.write_bytes(b'corrupt')
                with self.assertRaisesRegex(ValueError, '运行时副本'):
                    runtime.launch_environment(home, application)
