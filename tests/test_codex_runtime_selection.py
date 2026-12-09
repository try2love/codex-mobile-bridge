"""Automatic discovery follows a verified live App before disk candidates."""
from copy import deepcopy
from pathlib import Path
import os
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from bridge.clients.codex.catalog import Catalog
from bridge.clients.codex import desktop_runtime as runtime
from bridge.clients.codex import desktop_runtime_selection as selection


ROOT = Path(__file__).resolve().parents[1]


class RuntimeSelectionTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=ROOT / '.tmp')
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name).resolve()
        self.old, self.new = self.home/'old-cli', self.home/'new-cli'
        self.old.touch(); self.new.touch()
        self.config = {'version': 1, 'home': str(self.home), 'cli': str(self.old), 'application': 'App'}
        self.record = {**self.config, 'ready': True, 'app': {'image': 'App'}}
        patches = [patch.object(runtime, 'settings', return_value=self.config),
                   patch.object(runtime, '_read', side_effect=lambda *_: deepcopy(self.record)),
                   patch.object(runtime, 'takeover_disabled', return_value=False),
                   patch.object(runtime, 'verify_record')]
        self.settings, self.read, self.disabled, self.verify = [item.start() for item in patches]
        for item in patches:
            self.addCleanup(item.stop)

    def test_active_cli_requires_fresh_process_proof_and_matching_home_configuration(self):
        self.assertEqual(selection.active_cli(self.home, application='App'), self.old)
        self.verify.assert_called_once_with(self.record)
        self.verify.side_effect = ProcessLookupError('old App exited')
        self.assertIsNone(selection.active_cli(self.home))

    def test_mismatched_or_unready_records_are_not_runtime_selection_evidence(self):
        original = deepcopy(self.record)
        for changed in ({'version': 2}, {'ready': False}, {'home': str(self.home/'other')},
                        {'cli': str(self.new)}, {'app': {'image': 'Other App'}}):
            with self.subTest(changed=changed):
                self.record = {**original, **changed}
                self.assertIsNone(selection.active_cli(self.home))
        self.record = original
        self.assertIsNone(selection.active_cli(self.home, application='New App'))
        self.disabled.return_value = True
        self.assertIsNone(selection.active_cli(self.home))
        self.verify.assert_not_called()

    def test_configuration_or_generation_change_during_verification_is_rejected(self):
        self.settings.side_effect = [self.config, {**self.config, 'cli': str(self.new)}]
        self.assertIsNone(selection.active_cli(self.home))
        self.settings.side_effect = None
        self.read.side_effect = [self.record, {**self.record, 'generation': 'replaced'}]
        self.assertIsNone(selection.active_cli(self.home))

    def test_automatic_catalog_keeps_live_source_across_installed_runtime_changes(self):
        with patch.object(Catalog, 'find_runtime', return_value=self.new) as find:
            reader = Catalog(self.home)
            self.assertEqual(reader.executable, self.old)
            self.assertFalse(reader.follow_runtime(self.old, self.new))
            self.assertEqual(reader.executable, self.old)
            find.assert_not_called()

    def test_catalog_reads_source_changes_without_rechecking_processes_on_every_read(self):
        stamp = [1]
        with patch.object(selection, 'record_stamp', side_effect=lambda *_: tuple(stamp)), \
             patch.object(Catalog, 'find_runtime', return_value=self.new) as find:
            reader = Catalog(self.home)
            for _ in range(3):
                self.assertEqual(reader.executable, self.old)
            self.verify.assert_called_once()
            self.verify.side_effect = ProcessLookupError('old App exited')
            stamp[0] = 2
            self.assertEqual(reader.executable, self.new)
            find.assert_called_once()

    def test_explicit_or_inherited_runtime_never_uses_automatic_desktop_selection(self):
        with patch.object(selection, 'active_cli') as active, patch.object(selection, 'record_stamp') as stamp:
            reader = Catalog(self.home, self.new)
            inherited = Catalog(self.home, executable_getter=lambda: self.new)
            self.assertEqual(reader.executable, self.new)
            self.assertEqual(inherited.executable, self.new)
            self.assertFalse(reader.follow_runtime(self.new, self.old))
            active.assert_not_called(); stamp.assert_not_called()

    def test_windows_auxiliary_caller_preserves_the_verified_live_cli(self):
        from bridge.clients.codex import desktop_runtime_windows as windows
        from bridge.platforms.windows import codex_launch
        gateway = self.home / 'gateway.exe'
        gateway.touch()
        env = {'CODEX_HOME': str(self.home), 'USERPROFILE': str(self.home), 'CODEX_CLI_PATH': str(gateway)}
        process = SimpleNamespace(frozen=True, executable=str(gateway), stdin=None, stdout=None, stderr=None)
        with patch.object(windows, 'sys', process), patch.dict(os.environ, env, clear=True), \
                patch.object(windows, '_read', return_value=self.config), \
                patch.object(selection, 'active_cli', return_value=self.old) as active, \
                patch.object(codex_launch, 'registered_cli', return_value=str(self.new)) as fallback, \
                patch.object(codex_launch, 'owned_launcher', return_value=False), \
                patch.object(windows.subprocess, 'CREATE_NO_WINDOW', 0, create=True), \
                patch.object(windows.subprocess, 'call', return_value=23) as call:
            self.assertEqual(windows.inherited_cli(['--version']), 23)
            self.assertEqual(call.call_args.args[0], [str(self.old), '--version'])
            self.assertEqual(call.call_args.kwargs['env']['CODEX_CLI_PATH'], str(self.old))
            active.assert_called_once_with(self.home)
            fallback.assert_not_called()
            active.return_value = None
            self.assertEqual(windows.inherited_cli(['--version']), 23)
            self.assertEqual(call.call_args.args[0], [str(self.new), '--version'])
            fallback.assert_called_once_with(self.config)


if __name__ == '__main__':
    unittest.main()
