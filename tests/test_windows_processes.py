"""Path-only desktop discovery must stay fresh and scoped to the gateway session."""
import ctypes
import ntpath
import os
import sys
import tempfile
import unittest
from ctypes import wintypes
from pathlib import Path
from unittest.mock import Mock, call, patch

from bridge.platforms.windows import desktop


class WindowsProcessTests(unittest.TestCase):
    def test_invalid_display_row_cannot_make_a_running_client_look_stopped(self):
        from bridge.clients.desktop_app import process_inventory

        path = Path(sys.executable).resolve()
        row = {'ProcessId': 'unknown', 'ExecutablePath': str(path)}
        with patch.object(sys, 'platform', 'win32'), patch.object(desktop, '_cim_rows', return_value=[row]):
            with self.assertRaises(ValueError):
                process_inventory([path])

    def test_worker_arguments_follow_only_the_selected_local_installation(self):
        from bridge.platforms import antigravity
        with tempfile.TemporaryDirectory() as folder:
            target, other, alias = (Path(folder)/name for name in ('installed', 'other', 'link'))
            target.mkdir()
            other.mkdir()
            executable = target/'Antigravity.exe'
            executable.write_bytes(b'app')
            (other/executable.name).hardlink_to(executable)
            if os.name == 'nt':
                import _winapi
                _winapi.CreateJunction(str(target), str(alias))
            else:
                alias.symlink_to(target, target_is_directory=True)
            for candidate, matched in [(alias/executable.name, True), (other/executable.name, False),
                                       (alias/'missing.exe', False), (executable.name, False)]:
                with self.subTest(candidate=candidate), patch.object(sys, 'platform', 'win32'):
                    self.assertEqual(desktop.matches_installation_file(candidate, executable), matched)
                    self.assertEqual(antigravity.is_scoped_electron_helper(
                        4, parent=2, gui_pid=2, server_pid=3, expected_image=executable,
                        command=f'"{candidate}" --type=renderer'), matched)
            with patch.object(desktop.os.path, 'samefile', side_effect=PermissionError):
                self.assertFalse(desktop.matches_installation_file(alias/executable.name, executable))

    def test_only_verified_local_drive_aliases_share_an_image_key(self):
        plain = r'F:\程序\ChatGPT.exe'
        extended = '\\\\?\\' + plain
        with patch.object(desktop.os.path, 'samefile', return_value=True) as same:
            self.assertEqual(desktop.image_key(extended), desktop.image_key(plain))
            same.assert_called_once_with(extended, plain)
        for outcome in (False, OSError('cannot verify')):
            with self.subTest(outcome=outcome), patch.object(desktop.os.path, 'samefile', side_effect=[outcome]):
                self.assertNotEqual(desktop.image_key(extended), desktop.image_key(plain))
        with patch.object(desktop.os.path, 'samefile') as same:
            for name in (r'\\?\UNC\host\share\app.exe', r'\\?\Volume{test}\app.exe',
                         r'\\.\C:\app.exe', r'\\?\C:relative.exe', plain):
                self.assertEqual(desktop.image_key(name), os.path.normcase(name))
            same.assert_not_called()

    @unittest.skipUnless(sys.platform == 'win32', 'requires Windows paths')
    def test_extended_and_plain_image_spellings_agree_across_fresh_inventories(self):
        from bridge.clients.desktop_app import DesktopApp, process_inventory

        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder).resolve()
            plain = home/'桌面 程序.exe'
            other = home/'other'/plain.name
            other.parent.mkdir()
            for path in (plain, other):
                path.touch()
            extended = Path('\\\\?\\' + str(plain))
            rows = [{'ProcessId': i, 'ExecutablePath': str(path), 'CommandLine': str(path)}
                    for i, path in enumerate((plain, extended, other), 1)]
            with patch.object(desktop, '_process_paths', return_value={1: str(plain), 3: str(other)}), \
                    patch.object(desktop, '_cim_rows', return_value=rows) as cim:
                self.assertEqual(DesktopApp(extended, home).processes(), [1])
                cim.assert_not_called()
                for scan in (process_inventory, desktop.process_inventory):
                    by_path = scan([plain, extended, other])
                    for selected in (plain, extended):
                        self.assertEqual(by_path[selected]['pids'], [1, 2])
                        self.assertEqual(by_path[selected]['commands'][2], str(extended))
                    self.assertEqual(by_path[other]['pids'], [3])

    def test_full_pid_buffer_is_retried_instead_of_reporting_an_incomplete_list(self):
        kernel = Mock()

        def enumerate_pids(buffer, size, used):
            if kernel.K32EnumProcesses.call_count == 1:
                used._obj.value = size
            else:
                buffer[:2] = [17, 21]
                used._obj.value = 2 * ctypes.sizeof(wintypes.DWORD)
            return True

        kernel.K32EnumProcesses.side_effect = enumerate_pids
        self.assertEqual(desktop._process_ids(kernel), [17, 21])
        first, second = kernel.K32EnumProcesses.call_args_list
        self.assertGreater(second.args[1], first.args[1])

    def test_same_session_full_paths_and_handle_cleanup(self):
        kernel = Mock()
        target = r'C:\程序\桌面客户端.exe'
        images = {10: 'gateway.exe', 11: target, 12: target, 13: r'D:\其他\桌面客户端.exe', 15: target}

        def session(pid, output):
            output._obj.value = 2 if pid == 12 else 1
            return True

        def open_process(access, inherit, pid):
            # The elevated fixture is visible with limited query rights only.
            return None if pid == 15 and access == 0x0400 else pid

        def image(handle, flags, output, length):
            if handle == 14:  # Exited after OpenProcess.
                return False
            output.value = images[handle]
            return True

        def win_error(code):
            error = OSError()
            error.winerror = code
            return error

        kernel.OpenProcess.side_effect = open_process
        kernel.ProcessIdToSessionId.side_effect = session
        kernel.QueryFullProcessImageNameW.side_effect = image
        with patch.object(desktop, '_process_api', return_value=kernel), \
                patch.object(desktop, '_process_ids', return_value=[0, 10, 11, 12, 13, 14, 15]), \
                patch.object(os, 'getpid', return_value=10), \
                patch.object(ctypes, 'get_last_error', side_effect=[87, 5], create=True), \
                patch.object(ctypes, 'WinError', side_effect=win_error, create=True), \
                patch.object(desktop, '_cim_rows', side_effect=AssertionError('unexpected PowerShell')):
            self.assertEqual(desktop.processes(lambda path: ntpath.normcase(path) == ntpath.normcase(target)), [11])
        self.assertEqual(kernel.CloseHandle.call_args_list, [call(pid) for pid in range(10, 15)])
        self.assertEqual([args.args[0] for args in kernel.QueryFullProcessImageNameW.call_args_list],
                         [10, 11, 13, 14])

    def test_unexpected_native_failure_discards_partial_results(self):
        kernel = Mock()
        kernel.OpenProcess.side_effect = [1, 2]
        kernel.QueryFullProcessImageNameW.side_effect = [True, OSError('native query failed')]
        with patch.object(desktop, '_process_api', return_value=kernel), \
                patch.object(desktop, '_process_ids', return_value=[os.getpid(), 123]), \
                patch.object(desktop, '_cim_rows', return_value=[{'ProcessId': 35, 'ExecutablePath': 'app.exe'}]):
            match = Mock(return_value=True)
            self.assertEqual(desktop.processes(match), [35])
        match.assert_called_once_with('app.exe')
        self.assertEqual(kernel.CloseHandle.call_args_list, [call(1), call(2)])

    def test_missing_gateway_falls_back_and_cim_errors_propagate(self):
        rows = [{'ProcessId': 29, 'ExecutablePath': 'app.exe'}]
        with patch.object(desktop, '_process_api', return_value=Mock()), \
                patch.object(desktop, '_process_ids', return_value=[]), \
                patch.object(desktop, '_cim_rows', side_effect=[rows, OSError('CIM failed')]):
            self.assertEqual(desktop.processes(lambda path: path == 'app.exe'), [29])
            with self.assertRaisesRegex(OSError, 'CIM failed'):
                desktop.processes(lambda _: True)

    def test_fresh_lookup_and_match_errors_never_replay_via_cim(self):
        with patch.object(desktop, '_process_paths', side_effect=[{11: 'a'}, {24: 'a'}, {32: 'a'}]), \
                patch.object(desktop, '_cim_rows', side_effect=AssertionError('unexpected PowerShell')):
            self.assertEqual(desktop.processes(bool), [11])
            self.assertEqual(desktop.processes(bool), [24])
            with self.assertRaisesRegex(OSError, 'path error'):
                desktop.processes(Mock(side_effect=OSError('path error')))

    def test_antigravity_discovery_uses_the_same_path_only_inventory(self):
        from bridge.platforms import antigravity
        from bridge.platforms.windows import zcode_pipe

        trusted = r'C:\Apps\Antigravity\language_server.exe'
        with patch.object(sys, 'platform', 'win32'), \
                patch.object(desktop, '_process_paths', return_value={14: trusted, 17: 'unrelated.exe'}), \
                patch.object(antigravity, '_trusted_image', side_effect=lambda p: p == trusted), \
                patch.object(zcode_pipe, 'process_args', return_value=['server']) as args, \
                patch.object(desktop, '_cim_rows', side_effect=AssertionError('unexpected PowerShell')):
            self.assertEqual(list(antigravity._candidates()), [(14, ['server'])])
        args.assert_called_once_with(14)

    def test_generic_image_failure_only_skips_confirmed_exit(self):
        kernel = Mock()
        kernel.OpenProcess.side_effect = lambda rights, inherit, pid: pid
        kernel.QueryFullProcessImageNameW.side_effect = [True, False, True, False]
        codes = iter([0, 259])

        def exit_code(handle, out):
            out._obj.value = next(codes)
            return True

        kernel.GetExitCodeProcess.side_effect = exit_code
        with patch.object(desktop, '_process_api', return_value=kernel), \
                patch.object(desktop, '_process_ids', return_value=[os.getpid(), os.getpid() + 1]), \
                patch.object(ctypes, 'get_last_error', return_value=31, create=True), \
                patch.object(ctypes, 'WinError', return_value=OSError('image unavailable'), create=True), \
                patch.object(desktop, '_cim_rows', return_value=[]) as cim:
            self.assertEqual([r['ProcessId'] for r in desktop._rows()], [os.getpid()])
            cim.assert_not_called()
            self.assertEqual(desktop._rows(timeout=4), [])
            cim.assert_called_once_with(timeout=4)

    @unittest.skipUnless(sys.platform == 'win32', 'requires Windows')
    def test_current_interpreter_found_without_subprocess(self):
        with patch.object(desktop.subprocess, 'run', side_effect=AssertionError('unexpected subprocess')):
            self.assertIn(os.getpid(), desktop.processes(ntpath.isabs))
