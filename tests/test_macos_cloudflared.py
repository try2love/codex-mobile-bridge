"""Build the same tunnel source without inheriting the builder's OS floor."""
import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

from scripts import macos_cloudflared as build


class MacCloudflaredTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/'.tmp')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.commit = 'a'*40
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode='w:gz') as archive:
            member = tarfile.TarInfo('cloudflared-'+self.commit+'/go.mod')
            member.size = 7
            archive.addfile(member, io.BytesIO(b'fixture'))
        self.data = data.getvalue()
        self.lock = {'version': '2026.9.3', 'macosSource': {
            'commit': self.commit, 'sha256': hashlib.sha256(self.data).hexdigest(),
            'buildTime': '2026-09-24-15:31:10UTC'}}
        self.target = self.root/'cloudflared'

    def test_source_build_pins_both_go_and_cgo_to_the_package_floor(self):
        with patch.object(build, 'urlopen', return_value=io.BytesIO(self.data)), \
                patch.object(build, 'minimum_version', return_value='13.0'), \
                patch.object(build.subprocess, 'run') as run, \
                patch.object(build, 'verify_binary') as verify:
            run.side_effect = lambda *args, **kwargs: self.target.write_bytes(b'compiled')
            build.build(self.lock, 'arm64', self.root/'cache', self.target)
        command = run.call_args.args[0]
        self.assertIn('-trimpath', command)
        self.assertIn('-mod=readonly', command)
        self.assertIn('-buildvcs=false', command)
        self.assertIn('main.Version=2026.9.3', command[command.index('-ldflags')+1])
        env = run.call_args.kwargs['env']
        self.assertEqual(env['MACOSX_DEPLOYMENT_TARGET'], '13.0')
        self.assertEqual(env['GOTOOLCHAIN'], 'local')
        self.assertEqual(env['CGO_ENABLED'], '1')
        self.assertEqual(env['GOARCH'], 'arm64')
        for key in ('CGO_CFLAGS', 'CGO_CPPFLAGS', 'CGO_CXXFLAGS', 'CGO_LDFLAGS'):
            self.assertIn('-mmacosx-version-min=13.0', env[key])
        verify.assert_called_once_with(self.target, '13.0')

    def test_wrong_source_digest_never_reaches_compiler(self):
        with patch.object(build, 'urlopen', return_value=io.BytesIO(b'wrong source')), \
                patch.object(build.subprocess, 'run') as run:
            with self.assertRaisesRegex(ValueError, 'SHA-256'):
                build.build(self.lock, 'amd64', self.root/'cache', self.target)
        run.assert_not_called()

    def test_compiled_binary_with_a_newer_floor_is_rejected(self):
        with patch.object(build, 'urlopen', return_value=io.BytesIO(self.data)), \
                patch.object(build, 'minimum_version', return_value='13.0'), \
                patch.object(build.subprocess, 'run'), \
                patch.object(build, 'verify_binary', side_effect=ValueError('requires macOS 15.0')) as verify:
            with self.assertRaisesRegex(ValueError, 'requires macOS 15.0'):
                build.build(self.lock, 'amd64', self.root/'cache', self.target)
        verify.assert_called_once_with(self.target, '13.0')


if __name__ == '__main__':
    unittest.main()
