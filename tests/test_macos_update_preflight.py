import errno
import os
from pathlib import Path
import unittest
import subprocess
import sys
import tempfile
from unittest.mock import Mock, patch

from bridge.platforms.macos import updates
from bridge.features.updates import gateway


class MacUpdatePreflightTests(unittest.TestCase):
    def setUp(self):
        self.worker = Path('/fixture/Bridge Local.app/Contents/Resources/gateway/codex-mobile-gateway').resolve()
        self.owner = {'pid': 7, 'image': str(self.worker), 'uid': os.getuid() if hasattr(os, 'getuid') else 501,
                      'ruid': os.getuid() if hasattr(os, 'getuid') else 501, 'zombie': False, 'birth': [11, 1]}

    def check(self, *, identities=None, arguments=None, pids=(7,)):
        native = Mock()
        native.identity.side_effect = identities or [self.owner, self.owner]
        with patch.object(updates, 'Native', return_value=native), \
                patch.object(updates.os, 'getuid', return_value=self.owner['uid'], create=True), \
                patch.object(updates, 'processes', return_value=pids), \
                patch.object(updates, 'process_arguments', return_value=arguments or
                    [str(self.worker), 'codex-desktop-runtime', '--configuration', 'profile', '--', 'app-server']):
            try:
                updates.require_update_ready(self.worker)
            finally:
                native.terminate.assert_not_called()
                native.send_signal.assert_not_called()

    def test_live_adapter_blocks_upgrade_without_stopping_it(self):
        with self.assertRaisesRegex(ValueError, '正常退出 Codex'):
            self.check()

    def test_exit_other_image_and_gateway_roles_do_not_block(self):
        self.check(pids=())
        self.check(identities=ProcessLookupError(errno.ESRCH, 'exited'))
        self.check(identities=[{**self.owner, 'image': '/other/worker'}])
        self.check(identities=[{**self.owner, 'zombie': True}])
        for role in ('serve', 'snapshot-stream', 'update-apply'):
            self.check(arguments=[str(self.worker), role, '--data-dir', 'codex-desktop-runtime'])

    def test_identity_changes_and_unknown_reads_block_update(self):
        with self.assertRaisesRegex(ValueError, '实例已变化'):
            self.check(identities=[self.owner, {**self.owner, 'birth': [12, 1]}])
        with self.assertRaisesRegex(ValueError, '无法核验'):
            self.check(identities=PermissionError(errno.EPERM, 'denied'))

    def test_gateway_preflight_dispatches_to_macos_guard(self):
        with patch.object(gateway.sys, 'platform', 'darwin'), \
                patch.object(updates, 'require_update_ready', side_effect=ValueError('holder')) as guard:
            with self.assertRaisesRegex(ValueError, 'holder'):
                gateway.preflight(Path('/fixture/Bridge.app'))
            guard.assert_called_once_with(Path('/fixture/Bridge.app/Contents/Resources/gateway/codex-mobile-gateway'))

    def test_native_argument_read_preserves_system_error_for_exited_process(self):
        from bridge.platforms.macos import codex_daemon_env
        library = Mock()
        library.sysctl.return_value = -1
        for code in (errno.ESRCH, errno.EPERM):
            with self.subTest(code=code), \
                    patch.object(codex_daemon_env.ctypes, 'CDLL', return_value=library), \
                    patch.object(codex_daemon_env.ctypes, 'get_errno', return_value=code), \
                    self.assertRaises(OSError) as failure:
                codex_daemon_env.process_arguments(7)
            self.assertEqual(failure.exception.errno, code)

    @unittest.skipUnless(sys.platform == 'darwin', 'real macOS process-argument read')
    def test_native_process_arguments_preserve_spaces_and_find_only_the_fixture_holder(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root/'codex-desktop-runtime').write_text('import time\nprint("ready", flush=True)\ntime.sleep(30)\n')
            child = subprocess.Popen([sys.executable, 'codex-desktop-runtime', '--configuration', 'profile with spaces'],
                cwd=root, stdout=subprocess.PIPE, text=True)
            try:
                self.assertEqual(child.stdout.readline().strip(), 'ready')
                arguments = updates.process_arguments(child.pid)
                self.assertEqual(arguments[1:], ['codex-desktop-runtime', '--configuration', 'profile with spaces'])
                worker = updates.Native().identity(child.pid)['image']
                with patch.object(updates, 'processes', return_value=[child.pid]), \
                        self.assertRaisesRegex(ValueError, '正常退出 Codex'):
                    updates.require_update_ready(worker)
                self.assertIsNone(child.poll())
            finally:
                child.terminate(); child.wait(timeout=5); child.stdout.close()


if __name__ == '__main__':
    unittest.main()
