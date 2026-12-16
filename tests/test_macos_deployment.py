"""Reject a new-host-only helper before it can be executed or shipped."""
import plistlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts import macos_compat as compat


def commands(minimum='13.0', platform='1', sdk='26.5'):
    return f'Load command 11\n      cmd LC_BUILD_VERSION\n  cmdsize 32\n platform {platform}\n    minos {minimum}\n      sdk {sdk}\n'


class MacDeploymentTests(unittest.TestCase):
    def setUp(self):
        temporary = compat.ROOT/'.tmp'
        temporary.mkdir(exist_ok=True)
        self.directory = tempfile.TemporaryDirectory(dir=temporary)
        self.addCleanup(self.directory.cleanup)

    def binary(self, name):
        binary = Path(self.directory.name)/name
        binary.write_bytes(b'fixture')
        return binary

    def test_new_sdk_does_not_raise_the_deployment_floor(self):
        with patch.object(compat.subprocess, 'check_output', return_value=commands()):
            self.assertEqual(compat.verify_binary(self.binary('update-launcher'), '13.0'), ['13.0'])

    def test_released_macos_26_helper_is_rejected_even_on_a_new_host(self):
        with patch.object(compat.subprocess, 'check_output', return_value=commands('26.0')):
            with self.assertRaisesRegex(ValueError, r'update-launcher requires macOS 26.0; package supports 13.0'):
                compat.verify_binary(self.binary('update-launcher'), '13.0')

    def test_python_library_is_checked_even_when_its_launcher_supports_old_systems(self):
        library = self.binary('libpython3.13.dylib')
        with patch.object(compat, 'minimum_version', return_value='13.0'), \
                patch.object(compat, 'verify_binary', side_effect=[['11.0'], ValueError('requires macOS 14.0')]) as verify:
            with self.assertRaisesRegex(ValueError, 'compatible CPython distribution.*requires macOS 14.0'):
                compat.verify_python(library)
        self.assertEqual([call.args[0] for call in verify.call_args_list], [Path(compat.sys.executable).resolve(), library])

    def test_every_universal_slice_must_support_the_floor(self):
        output = 'helper (architecture arm64):\n'+commands()+'helper (architecture x86_64):\n'+commands('15.0')
        with patch.object(compat.subprocess, 'check_output', return_value=output):
            with self.assertRaisesRegex(ValueError, 'requires macOS 15.0'):
                compat.verify_binary(self.binary('helper'), '13.0')

    def test_parenthesized_electron_helper_is_inspected_as_a_file(self):
        with patch.object(compat.subprocess, 'check_output', return_value=commands()) as inspect:
            self.assertEqual(compat.verify_binary(self.binary('Bridge Helper (GPU)'), '13.0'), ['13.0'])
            args, kwargs = inspect.call_args
            self.assertEqual(args[0][-1], '/dev/fd/'+str(kwargs['pass_fds'][0]))

    def test_legacy_macos_load_command_is_supported(self):
        self.assertEqual(compat.deployment_versions('Load command 4\n cmd LC_VERSION_MIN_MACOSX\n cmdsize 16\n version 10.13\n sdk 15.0\n'), ['10.13'])

    def test_a_universal_slice_cannot_omit_its_minimum(self):
        output = 'helper (architecture arm64):\n'+commands()+'helper (architecture x86_64):\nLoad command 0\n cmd LC_UUID\n'
        with self.assertRaisesRegex(ValueError, 'no macOS deployment version'):
            compat.deployment_versions(output)

    def test_other_platform_and_missing_metadata_fail(self):
        for output in (commands(platform='2'), 'Load command 3\n cmd LC_UUID\n', commands().replace('minos 13.0', 'minos invalid')):
            with self.subTest(output=output), self.assertRaises(ValueError):
                compat.deployment_versions(output)

    def test_finished_bundle_audits_nested_native_dependencies(self):
        with tempfile.TemporaryDirectory(dir=self.directory.name) as directory:
            app = Path(directory)/'Test.app'
            native = app/'Contents/Resources/gateway/_internal/client-helpers/codex-launcher'
            native.parent.mkdir(parents=True)
            native.write_bytes(bytes.fromhex('cffaedfe')+b'fixture')
            (native.parent/'source.swift').write_text('not a native executable')
            (native.parent/'alias').symlink_to(native)
            (app/'Contents/Info.plist').write_bytes(plistlib.dumps({'LSMinimumSystemVersion': '13.0'}))
            with patch.object(compat, 'minimum_version', return_value='13.0'), patch.object(compat.subprocess, 'check_output', return_value=commands('26.0')):
                with self.assertRaisesRegex(ValueError, 'codex-launcher requires macOS 26.0'):
                    compat.verify_bundle(app)

    def test_package_metadata_cannot_overstate_compatibility(self):
        with tempfile.TemporaryDirectory(dir=self.directory.name) as directory:
            app = Path(directory)
            (app/'Contents').mkdir()
            (app/'Contents/Info.plist').write_bytes(plistlib.dumps({'LSMinimumSystemVersion': '26.0'}))
            with patch.object(compat, 'minimum_version', return_value='13.0'):
                with self.assertRaisesRegex(ValueError, 'does not match'):
                    compat.verify_bundle(app)

    def test_nested_launcher_metadata_cannot_require_a_newer_os(self):
        app = Path(self.directory.name)/'Test.app'
        nested = app/'Contents/Helpers/Starter.app/Contents/Info.plist'
        nested.parent.mkdir(parents=True)
        (app/'Contents/Info.plist').write_bytes(plistlib.dumps({'LSMinimumSystemVersion': '13.0'}))
        nested.write_bytes(plistlib.dumps({'LSMinimumSystemVersion': '26.0'}))
        with patch.object(compat, 'minimum_version', return_value='13.0'):
            with self.assertRaisesRegex(ValueError, 'Starter.app declares macOS 26.0'):
                compat.verify_bundle(app)


if __name__ == '__main__':
    unittest.main()
