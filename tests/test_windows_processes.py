"""Path-only desktop discovery must stay fresh and scoped to the gateway session."""
import ctypes
import ntpath
import os
import sys
import unittest
from ctypes import wintypes
from unittest.mock import Mock, call, patch

from bridge.platforms.windows import desktop


class WindowsProcessTests(unittest.TestCase):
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
                patch.object(desktop, '_rows', side_effect=AssertionError('unexpected PowerShell')):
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
                patch.object(desktop, '_rows', return_value=[{'ProcessId': 35, 'ExecutablePath': 'app.exe'}]):
            match = Mock(return_value=True)
            self.assertEqual(desktop.processes(match), [35])
        match.assert_called_once_with('app.exe')
        self.assertEqual(kernel.CloseHandle.call_args_list, [call(1), call(2)])

    def test_missing_gateway_falls_back_and_cim_errors_propagate(self):
        rows = [{'ProcessId': 29, 'ExecutablePath': 'app.exe'}]
        with patch.object(desktop, '_process_api', return_value=Mock()), \
                patch.object(desktop, '_process_ids', return_value=[]), \
                patch.object(desktop, '_rows', side_effect=[rows, OSError('CIM failed')]):
            self.assertEqual(desktop.processes(lambda path: path == 'app.exe'), [29])
            with self.assertRaisesRegex(OSError, 'CIM failed'):
                desktop.processes(lambda _: True)

    def test_fresh_lookup_and_match_errors_never_replay_via_cim(self):
        with patch.object(desktop, '_process_paths', side_effect=[{11: 'a'}, {24: 'a'}, {32: 'a'}]), \
                patch.object(desktop, '_rows', side_effect=AssertionError('unexpected PowerShell')):
            self.assertEqual(desktop.processes(bool), [11])
            self.assertEqual(desktop.processes(bool), [24])
            with self.assertRaisesRegex(OSError, 'path error'):
                desktop.processes(Mock(side_effect=OSError('path error')))

    @unittest.skipUnless(sys.platform == 'win32', 'requires Windows')
    def test_current_interpreter_found_without_subprocess(self):
        with patch.object(desktop.subprocess, 'run', side_effect=AssertionError('unexpected subprocess')):
            self.assertIn(os.getpid(), desktop.processes(ntpath.isabs))
