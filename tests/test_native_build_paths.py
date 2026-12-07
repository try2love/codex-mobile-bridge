"""Native path privacy without compiling or accessing any real credentials."""
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location('native_build_paths', Path(__file__).resolve().parents[1] / 'scripts/native_build_paths.py')
paths = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(paths)


class BuildPathsTests(unittest.TestCase):
    def test_preserves_flags_and_remaps_source_and_dependency_paths_with_spaces(self):
        env = {'RUSTFLAGS': '-C opt-level=2', 'CARGO_HOME': '/fixture/user data/cargo'}
        result = paths.build_environment(env, Path('/fixture/project with spaces'))
        flags = result['CARGO_ENCODED_RUSTFLAGS'].split('\x1f')
        self.assertEqual(flags[:2], ['-C', 'opt-level=2'])
        self.assertIn('--remap-path-prefix=' + str(Path(env['CARGO_HOME']).resolve()) + '=/bridge/cargo', flags)
        self.assertIn('--remap-path-prefix=' + str(Path('/fixture/project with spaces').resolve()) + '=/bridge/source', flags)
        self.assertEqual(env['RUSTFLAGS'], '-C opt-level=2')
        self.assertNotIn('RUSTFLAGS', result)

    def test_encoded_flags_take_precedence_and_keep_sysroot_as_one_argument(self):
        env = {'RUSTFLAGS': '--ignored', 'CARGO_ENCODED_RUSTFLAGS': '-C\x1flinker=/fixture/linker path'}
        paths.append_rust_flags(env, ['--sysroot=/fixture/sdk with spaces'])
        flags = paths.build_environment(env, '/fixture/project')['CARGO_ENCODED_RUSTFLAGS'].split('\x1f')
        self.assertEqual(flags[:3], ['-C', 'linker=/fixture/linker path', '--sysroot=/fixture/sdk with spaces'])
        self.assertNotIn('--ignored', flags)

    def test_more_specific_checkout_map_follows_home(self):
        with patch.object(paths.Path, 'home', return_value=Path('/fixture/home')):
            flags = paths.build_environment({}, '/fixture/home/project')['CARGO_ENCODED_RUSTFLAGS'].split('\x1f')
        self.assertLess(flags.index('--remap-path-prefix=' + str(Path('/fixture/home').resolve()) + '=/bridge/home'),
                        flags.index('--remap-path-prefix=' + str(Path('/fixture/home/project').resolve()) + '=/bridge/source'))
