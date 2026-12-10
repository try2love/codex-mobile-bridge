"""Inspect compressed native payloads without printing sensitive matches."""
import importlib.util
import io
from pathlib import Path
import unittest
from unittest.mock import patch
import zipfile

SPEC = importlib.util.spec_from_file_location('artifact_privacy', Path(__file__).resolve().parents[1] / 'scripts/check-artifact-privacy.py')
privacy = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(privacy)


class ArtifactPrivacyTests(unittest.TestCase):
    def test_only_generic_hosted_runner_metadata_is_classified_as_public(self):
        hosted = {'GITHUB_ACTIONS': 'true', 'RUNNER_ENVIRONMENT': 'github-hosted'}
        with patch.dict(privacy.os.environ, hosted, clear=True):
            self.assertTrue(privacy.public_runner_path('/home/runner/.cargo'))
            self.assertTrue(privacy.public_runner_path('/Users/runner/work/_temp'))
            self.assertFalse(privacy.public_runner_path('/Users/private-builder/.cargo'))
            self.assertFalse(privacy.public_runner_path('/home/runner-private'))
        with patch.dict(privacy.os.environ, {**hosted, 'RUNNER_ENVIRONMENT': 'self-hosted'}, clear=True):
            self.assertFalse(privacy.public_runner_path('/home/runner/.cargo'))

    def test_checkout_and_target_paths_still_fail_on_public_hosted_runner(self):
        with patch.object(privacy.Path, 'home', return_value=Path('/fixture/private-builder')), patch.dict(privacy.os.environ, {'GITHUB_ACTIONS': 'true', 'RUNNER_ENVIRONMENT': 'github-hosted',
                'GITHUB_WORKSPACE': '/home/runner/work/private-project', 'CARGO_TARGET_DIR': '/home/runner/target'}, clear=True):
            needles = privacy.builder_paths()
        findings = []
        privacy.inspect_bytes(b'/home/runner/work/private-project/source.rs /home/runner/target/generated.rs', 'native', needles, findings)
        self.assertEqual({finding['kind'] for finding in findings}, {'github_workspace', 'cargo_target_dir'})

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
