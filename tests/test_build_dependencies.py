"""Dependency verification must not trust downloaded bytes or Python assertions."""
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT/'scripts/build_dependencies.py'
spec = importlib.util.spec_from_file_location('build_dependencies', SCRIPT)
dependencies = importlib.util.module_from_spec(spec)
spec.loader.exec_module(dependencies)


class DependencyVerificationTests(unittest.TestCase):
    def setUp(self):
        (ROOT/'.tmp').mkdir(exist_ok=True)
        temporary = tempfile.TemporaryDirectory(prefix='dependency-check-', dir=ROOT/'.tmp')
        self.addCleanup(temporary.cleanup)
        self.work = Path(temporary.name)
        self.expected = b'reviewed artifact\x00\r\n'
        self.lock = {'fixture': {'url': 'https://example.invalid/artifact',
                                'sha256': hashlib.sha256(self.expected).hexdigest()}}
        self.artifact = self.work/'artifact'
        self.artifact.write_bytes(self.expected)

    def test_modified_and_truncated_downloads_are_rejected(self):
        with patch.object(dependencies, 'dependency', return_value=self.lock['fixture']):
            dependencies.verify('fixture', self.artifact)
            for altered in (b'', self.expected[:-1], self.expected+b'extra', b'untrusted download'):
                self.artifact.write_bytes(altered)
                with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                    dependencies.verify('fixture', self.artifact)

    def test_optimized_python_cli_still_enforces_reviewed_digest(self):
        script = self.work/SCRIPT.name
        shutil.copyfile(SCRIPT, script)
        (self.work/'build-dependencies.json').write_text(json.dumps(self.lock))
        command = [sys.executable, '-B', '-O', str(script)]
        result = subprocess.run(command+['url', 'fixture'], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), self.lock['fixture']['url'])
        result = subprocess.run(command+['verify', 'fixture', str(self.artifact)], capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.artifact.write_bytes(b'untrusted download')
        result = subprocess.run(command+['verify', 'fixture', str(self.artifact)], capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b'checksum mismatch', result.stderr)

    def test_unknown_dependency_never_learns_downloaded_identity(self):
        with self.assertRaises(KeyError):
            dependencies.verify('not-a-reviewed-dependency', self.artifact)


if __name__ == '__main__':
    unittest.main()
