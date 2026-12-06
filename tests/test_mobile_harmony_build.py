import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('build_mobile_harmony', ROOT/'scripts/build-mobile-harmony.py')
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


class HarmonyReleaseBuildTests(unittest.TestCase):
    def setUp(self):
        (ROOT/'.tmp').mkdir(exist_ok=True)
        temporary = tempfile.TemporaryDirectory(prefix='harmony-release-test-', dir=ROOT/'.tmp')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def sources(self):
        for name in builder.REQUIRED_SOURCES:
            file = self.root/name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text('source fixture')
        return list(builder.REQUIRED_SOURCES)

    def test_archive_contains_rebuild_inputs_and_excludes_untracked_signing_files(self):
        names = self.sources()
        (self.root/'mobile/harmony/local-signing.p12').write_text('private fixture')
        with patch.object(builder.subprocess, 'check_output', return_value=('\0'.join(names)+'\0').encode()):
            builder.source_archive(self.root, self.root/'source.zip')
        with zipfile.ZipFile(self.root/'source.zip') as archive:
            self.assertEqual(set(archive.namelist()), set(builder.REQUIRED_SOURCES))

    def test_archive_rejects_missing_inputs_and_tracked_private_build_files(self):
        names = self.sources()
        for extra in ('mobile/harmony/local-signing.p12', 'mobile/harmony/local.properties',
                      'mobile/harmony/.hvigor/cache.json', 'mobile/harmony/oh_modules/module.js'):
            file = self.root/extra; file.parent.mkdir(parents=True, exist_ok=True); file.write_text('private fixture')
            with self.subTest(extra=extra), patch.object(builder.subprocess, 'check_output', return_value=('\0'.join(names+[extra])+'\0').encode()):
                with self.assertRaisesRegex(RuntimeError, 'regular tracked source'):
                    builder.source_archive(self.root, self.root/'source.zip')
        with patch.object(builder.subprocess, 'check_output', return_value=('\0'.join(names[1:])+'\0').encode()):
            with self.assertRaisesRegex(RuntimeError, 'missing project resources'):
                builder.source_archive(self.root, self.root/'source.zip')

    def test_archive_rejects_symlinks(self):
        names = self.sources()
        with patch.object(builder.subprocess, 'check_output', return_value=('\0'.join(names)+'\0').encode()), patch.object(Path, 'is_symlink', return_value=True):
            with self.assertRaisesRegex(RuntimeError, 'regular tracked source'):
                builder.source_archive(self.root, self.root/'source.zip')

    def test_hap_requires_matching_version_compiled_entry_and_generated_resources(self):
        metadata = {'bundleName': 'fixture.app', 'versionName': '2.2.3-preview.1', 'versionCode': 111}
        generated = self.root/'generated'; generated.mkdir(); (generated/'script.js').write_text('shared source')
        hap = self.root/'test.hap'
        for changes, source, code, expected in (({}, 'shared source', b'compiled', None),
                ({'versionCode': 110}, 'shared source', b'compiled', 'identity/version'),
                ({}, 'stale', b'compiled', 'resources'), ({}, 'shared source', b'', 'compiled entry')):
            with self.subTest(changes=changes, source=source, code=bool(code)):
                with zipfile.ZipFile(hap, 'w') as archive:
                    archive.writestr('module.json', json.dumps({'app': {**metadata, **changes}}))
                    archive.writestr('ets/modules.abc', code)
                    archive.writestr('libs/arm64-v8a/libbridge_cloud.so', b'\x7fELFfixture')
                    archive.writestr('resources/rawfile/generated/script.js', source)
                if expected:
                    with self.assertRaisesRegex(RuntimeError, expected): builder.verify_hap(hap, metadata, generated)
                else: builder.verify_hap(hap, metadata, generated)

    def test_hap_rejects_missing_or_invalid_native_cloud_library(self):
        metadata = {'bundleName': 'fixture.app', 'versionName': 'test', 'versionCode': 1}
        generated = self.root/'generated'; generated.mkdir()
        for native in (None, b'not an ELF library'):
            hap = self.root/'missing-native.hap'
            with zipfile.ZipFile(hap, 'w') as archive:
                archive.writestr('module.json', json.dumps({'app': metadata}))
                archive.writestr('ets/modules.abc', b'compiled')
                if native is not None:
                    archive.writestr('libs/arm64-v8a/libbridge_cloud.so', native)
            with self.assertRaisesRegex(RuntimeError, 'native cloud library'):
                builder.verify_hap(hap, metadata, generated)
