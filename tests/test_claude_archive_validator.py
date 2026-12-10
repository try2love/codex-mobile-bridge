"""The native validator cannot approve missing screens or an unisolated probe."""
import importlib.util
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
if os.name == 'posix':
    spec = importlib.util.spec_from_file_location('claude_archive_validator', ROOT/'scripts/verify-claude-archive.py')
    validator = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(validator)


@unittest.skipUnless(os.name == 'posix', 'POSIX-only validator')
class NativeValidatorTests(unittest.TestCase):
    def setUp(self):
        (ROOT/'.tmp').mkdir(exist_ok=True)
        temporary = tempfile.TemporaryDirectory(prefix='native-validator-', dir=ROOT/'.tmp')
        self.addCleanup(temporary.cleanup)
        self.work = Path(temporary.name)/'isolated'
        self.work.mkdir()

    def test_screen_erases_hidden_titles_instead_of_matching_old_terminal_output(self):
        screen = validator.Screen()
        screen.feed('\x1b[2J\x1b[HResume session\r\nTARGET\r\nCONTROL')
        self.assertIn('TARGET', screen.text())
        screen.feed('\x1b[2;1H\x1b[KOTHER\x1b[3;1H\x1b[KCONTROL')
        self.assertNotIn('TARGET', screen.text())
        self.assertIn('OTHER', screen.text())
        self.assertIn('CONTROL', screen.text())
        screen.feed('\x1b[')
        screen.feed('2J\x1b[H\x1b[31mFresh\x1b[0m')
        self.assertNotIn('CONTROL', screen.text())
        self.assertIn('Fresh', screen.text())

    def test_isolation_preflight_rejects_readable_home_or_reachable_network(self):
        for output in ('{}', '{"outside":true,"home":false,"network":true}',
                       '{"outside":true,"home":true,"network":false}'):
            with patch.object(validator.subprocess, 'run', return_value=SimpleNamespace(returncode=0, stdout=output, stderr='')), \
                    patch.object(validator.socket, 'socket') as socket:
                socket.return_value.__enter__.return_value.getsockname.return_value = ('127.0.0.1', 12345)
                with self.assertRaisesRegex(RuntimeError, 'Isolation preflight failed'):
                    validator.check_isolation(['fixture-sandbox'], self.work, {})
        self.assertFalse((self.work.parent/(self.work.name+'-outside')).exists())

    def test_failed_picker_never_produces_a_successful_acceptance_record(self):
        binary = self.work.parent/'binary';binary.write_bytes(b'fixture executable')
        with patch.object(validator, 'sandbox_command', return_value=['fixture-sandbox']), \
                patch.object(validator, 'check_isolation'), \
                patch.object(validator, 'picker', side_effect=RuntimeError('No native picker')), \
                self.assertRaisesRegex(RuntimeError, 'No native picker'):
            validator.validate(binary, self.work)
        self.assertFalse((self.work/'acceptance.json').exists())

    def test_linux_missing_isolator_never_falls_back_to_unsandboxed_cli(self):
        with patch.object(validator.sys, 'platform', 'linux'), patch.object(validator.shutil, 'which', return_value=None), \
                self.assertRaisesRegex(RuntimeError, 'existing bubblewrap'):
            validator.sandbox_command(self.work, Path('/synthetic/claude'))


if __name__ == '__main__':
    unittest.main()
