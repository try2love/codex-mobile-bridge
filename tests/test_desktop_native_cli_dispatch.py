"""Persisted CLI overrides and explicit gateway actions have separate entries."""
import os
from pathlib import Path
import runpy
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from bridge.clients.codex import desktop_runtime_windows as windows

ROOT = Path(__file__).resolve().parents[1]


class DesktopNativeCliDispatchTests(unittest.TestCase):
    def test_owned_auxiliary_version_reaches_native_dispatch_before_gateway_parser(self):
        with patch.object(sys, 'argv', ['desktop.py','--version']), patch.object(sys, 'platform', 'win32'), \
             patch.dict(os.environ, {}, clear=True), patch.object(windows, 'inherited_cli', return_value=23) as native:
            with self.assertRaises(SystemExit) as result:
                runpy.run_path(str(ROOT/'desktop.py'), run_name='__fixture__')
        self.assertEqual(result.exception.code, 23)
        native.assert_called_once_with(['--version'])

    def test_native_cloud_command_keeps_its_original_cli_arguments(self):
        with patch.object(sys, 'argv', ['desktop.py','cloud','list']), patch.object(sys, 'platform', 'win32'), \
             patch.dict(os.environ, {}, clear=True), patch.object(windows, 'inherited_cli', return_value=23) as native:
            with self.assertRaises(SystemExit) as result:
                runpy.run_path(str(ROOT/'desktop.py'), run_name='__fixture__')
        self.assertEqual(result.exception.code, 23)
        native.assert_called_once_with(['cloud','list'])

    def test_gateway_management_never_enters_auxiliary_cli_dispatch(self):
        desktop = SimpleNamespace(Desktop=Mock())
        for action in ('management-stream','snapshot','network-settings','start','stop','accounts','cloud','--terminal-child'):
            arguments = ['desktop.py',action] + ([] if action=='--terminal-child' else ['--data-dir','/fixture/profile'])
            with self.subTest(action=action), patch.object(sys, 'argv', arguments), \
                 patch.object(sys, 'platform', 'win32'), patch.dict(os.environ, {}, clear=True), \
                 patch.dict(sys.modules, {'bridge.app.desktop':desktop}), \
                 patch.object(windows, 'inherited_cli') as native:
                runpy.run_path(str(ROOT/'desktop.py'), run_name='__fixture__')
                native.assert_not_called()

        with patch.object(sys, 'argv', ['desktop.py','cloud','--data-dir=/fixture/profile']), \
             patch.object(sys, 'platform', 'win32'), patch.dict(os.environ, {}, clear=True), \
             patch.dict(sys.modules, {'bridge.app.desktop':desktop}), patch.object(windows, 'inherited_cli') as native:
            runpy.run_path(str(ROOT/'desktop.py'), run_name='__fixture__')
            native.assert_not_called()


if __name__=='__main__':
    unittest.main()
