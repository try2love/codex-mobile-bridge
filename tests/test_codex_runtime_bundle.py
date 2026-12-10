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
