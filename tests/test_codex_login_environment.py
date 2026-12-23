"""Isolated launchd job lifecycle; never touch the user's LaunchAgents/domain."""
import os
from pathlib import Path
import plistlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from bridge.platforms.macos import codex_launch

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipIf(os.name == 'nt', 'macOS private launchd job fixture')
class LoginEnvironmentTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name).resolve()
        self.root = self.home / 'profile/bridge-desktop-runtime'
        self.launcher = self.root / 'gui/first/codex-launcher'
        self.target = self.home / 'Library/LaunchAgents' / (codex_launch.LABEL + '.plist')
        self.loaded = None
        self.calls = []
        self.fail_bootstrap = False
        self.patch_home = patch.object(codex_launch.Path, 'home', return_value=self.home)
        self.patch_home.start(); self.addCleanup(self.patch_home.stop)
        mock = patch.object(codex_launch.subprocess, 'run', side_effect=self.launchctl)
        mock.start(); self.addCleanup(mock.stop)

    def launchctl(self, command, **options):
        self.assertEqual(command[0], '/bin/launchctl')
        self.calls.append(command[1:])
        action = command[1]
        code, output = 0, ''
        if action == 'print':
            if self.loaded is None:
                code = 113
            else:
                output = ('fixture = {\n\tpath = ' + str(self.target) + '\n\tprogram = ' +
                    self.loaded['ProgramArguments'][0] + '\n\targuments = {\n' +
                    ''.join('\t\t' + arg + '\n' for arg in self.loaded['ProgramArguments']) +
                    '\t}\n\trun interval = ' + str(self.loaded.get('StartInterval', 0)) + ' seconds\n}')
        elif action == 'bootstrap':
            if self.fail_bootstrap:
                code = 5
            else:
                self.loaded = plistlib.loads(self.target.read_bytes())
        elif action == 'bootout':
            self.loaded = None
        else:
            self.fail('Unexpected launchctl mutation: ' + repr(command))
        result = subprocess.CompletedProcess(command, code, stdout=output, stderr='')
        if options.get('check') and code:
            raise subprocess.CalledProcessError(code, command)
        return result

    def test_job_is_loaded_now_and_recreated_after_service_loss(self):
        codex_launch.install_login_environment(self.launcher)
        self.assertIsNotNone(self.loaded)
        self.assertEqual(self.loaded['StartInterval'], 30)
        self.assertTrue(self.loaded['RunAtLoad'])
        before = self.target.stat().st_mtime_ns
        self.calls.clear()
        codex_launch.install_login_environment(self.launcher)
        self.assertEqual(self.target.stat().st_mtime_ns, before)
        self.assertFalse(any(c[0] in ('bootstrap', 'bootout') for c in self.calls))
        self.loaded = None
        codex_launch.install_login_environment(self.launcher)
        self.assertEqual(self.loaded['ProgramArguments'][0], str(self.launcher))

    def test_update_replaces_loaded_old_generation_without_touching_codex(self):
        codex_launch.install_login_environment(self.launcher)
        replacement = self.root / 'gui/second/codex-launcher'
        self.calls.clear()
        codex_launch.install_login_environment(replacement)
        self.assertEqual(self.loaded['ProgramArguments'], [str(replacement), '--register-environment'])
        self.assertEqual([c[0] for c in self.calls].count('bootout'), 1)
        self.assertEqual([c[0] for c in self.calls].count('bootstrap'), 1)

    def test_foreign_loaded_service_is_preserved_even_with_owned_plist(self):
        codex_launch.install_login_environment(self.launcher)
        self.loaded['ProgramArguments'] = ['/external/launcher', '--register-environment']
        before = self.target.read_bytes()
        self.calls.clear()
        with self.assertRaisesRegex(ValueError, '保留'):
            codex_launch.install_login_environment(self.root / 'gui/new/codex-launcher')
        self.assertEqual(self.target.read_bytes(), before)
        self.assertFalse(any(c[0] in ('bootstrap', 'bootout') for c in self.calls))

    def test_failed_bootstrap_is_not_reported_as_registered_and_can_retry(self):
        self.fail_bootstrap = True
        with self.assertRaises((ValueError, subprocess.CalledProcessError)):
            codex_launch.install_login_environment(self.launcher)
        self.assertIsNone(self.loaded)
        self.fail_bootstrap = False
        codex_launch.install_login_environment(self.launcher)
        self.assertIsNotNone(self.loaded)

    def test_release_unloads_periodic_job_and_removes_only_owned_plist(self):
        codex_launch.install_login_environment(self.launcher)
        self.assertTrue(codex_launch.remove_login_environment(self.root))
        self.assertIsNone(self.loaded)
        self.assertFalse(self.target.exists())
        self.assertFalse(codex_launch.remove_login_environment(self.root))

    def test_read_access_time_alone_does_not_block_removal(self):
        codex_launch.install_login_environment(self.launcher)
        lstat = Path.lstat
        checks = []

        def with_access_time(path):
            current = lstat(path)
            if path != self.target:
                return current
            checks.append(current)
            values = list(current)
            values[7] += len(checks)
            return os.stat_result(values, {'st_atime_ns': current.st_atime_ns + len(checks)*10**9,
                                           'st_mtime_ns': current.st_mtime_ns, 'st_ctime_ns': current.st_ctime_ns})

        with patch.object(Path, 'lstat', with_access_time):
            self.assertTrue(codex_launch.remove_login_environment(self.root))
        self.assertGreaterEqual(len(checks), 3)
        self.assertFalse(self.target.exists())
        self.assertIsNone(self.loaded)

    def test_release_preserves_same_bytes_replaced_during_service_check(self):
        codex_launch.install_login_environment(self.launcher)
        original = self.target.stat()
        raw = self.target.read_bytes()

        def replace(target, root):
            other = target.with_suffix('.replacement')
            other.write_bytes(raw)
            other.chmod(0o600)
            os.utime(other, ns=(original.st_atime_ns, original.st_mtime_ns))
            os.replace(other, target)

        with patch.object(codex_launch, '_login_service', side_effect=replace):
            with self.assertRaisesRegex(ValueError, '正在变化'):
                codex_launch.remove_login_environment(self.root)
        self.assertNotEqual(self.target.stat().st_ino, original.st_ino)
        self.assertEqual(self.target.read_bytes(), raw)
