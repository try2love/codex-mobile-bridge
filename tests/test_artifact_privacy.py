"""Inspect compressed native payloads without printing sensitive matches."""
import importlib.util
import io
from pathlib import Path
import unittest
import zipfile

SPEC = importlib.util.spec_from_file_location('artifact_privacy', Path(__file__).resolve().parents[1] / 'scripts/check-artifact-privacy.py')
privacy = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(privacy)


class ArtifactPrivacyTests(unittest.TestCase):
    def test_detects_runtime_string_inside_compressed_native_library(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, 'w', compression=zipfile.ZIP_DEFLATED) as output:
            output.writestr('lib/arm64/libcloud.so', b'\x7fELF/fixture/private/.cargo/file.rs')
        findings = []
        privacy.inspect_bytes(archive.getvalue(), 'client.apk', [('home', b'/fixture/private/')], findings)
        self.assertEqual(findings, [{'file': 'client.apk!lib/arm64/libcloud.so', 'kind': 'home'}])
        self.assertNotIn('private', str(findings))

    def test_remapped_paths_and_generic_product_examples_are_not_builder_paths(self):
        findings = []
        privacy.inspect_bytes(b'/bridge/cargo/file.rs /home/user/example', 'runtime', [('home', b'/fixture/private/')], findings)
        self.assertEqual(findings, [])
