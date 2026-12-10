"""Reuse rejects unverified source, jobs and package contents."""
import hashlib
import importlib.util
from pathlib import Path
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('reuse', ROOT/'scripts/reuse-desktop-artifacts.py')
reuse = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reuse)


class DesktopReuseTests(unittest.TestCase):
    def setUp(self):
        self.source = 'a'*40
        self.name = 'desktop-Linux-x64'
        self.run = {'id': 123, 'head_sha': self.source, 'path': '.github/workflows/desktop.yml', 'status': 'completed', 'conclusion': 'cancelled'}
        self.job = {'id': 8, 'name': reuse.PLATFORMS[self.name][0], 'status': 'completed', 'conclusion': 'success', 'head_sha': self.source}
        self.artifact = {'id': 9, 'name': self.name, 'expired': False, 'size_in_bytes': 100, 'digest': 'sha256:'+'b'*64,
                         'workflow_run': {'id': 123, 'head_sha': self.source}}

    def validate(self, changed=()):
        return reuse.validate(self.run, self.source, [self.job], [self.artifact], self.name, changed)

    def test_successful_platform_can_be_reused_from_cancelled_overall_run(self):
        self.validate(['tests/test_bridge.py', 'tests/test_desktop_idle.py', 'tests/test_hosted_desktop.py'])

    def test_windows_path_and_utf8_fixture_repairs_preserve_product_packages(self):
        self.validate(['tests/test_antigravity_reading.py', 'tests/test_retained_index_history.py',
                       'tests/test_history_control_separation.py', 'tests/test_progressive_loading.py'])

    def test_cloud_watcher_fixture_repair_preserves_product_packages(self):
        self.validate(['tests/test_cloud_accounts.py', 'tests/test_desktop_reuse.py',
                       'scripts/prepare-upgrade-acceptance.py'])

    def test_windows_smoke_follows_live_network_settings_without_product_changes(self):
        self.validate(['scripts/smoke-windows.cjs', 'tests/desktop.test.cjs',
                       'scripts/prepare-upgrade-acceptance.py', 'tests/test_desktop_reuse.py'])

    def test_workflow_scopes_rebuild_and_keeps_default_all(self):
        workflow = (ROOT/'.github/workflows/desktop.yml').read_text()
        self.assertIn('options: [all, intel, mac-windows-reuse, windows-reuse, mac-arm-reuse, linux-reuse, local-mac-reuse]', workflow)
        self.assertIn('default: all', workflow)
        self.assertIn('jobs?filter=all', (ROOT/'scripts/reuse-desktop-artifacts.py').read_text())
        self.assertIn('Verify exact selected rebuild source', workflow)
        self.assertEqual(set(reuse.PLATFORMS), {'desktop-macOS-arm64', 'desktop-macOS-x64', 'desktop-Linux-x64', 'desktop-Linux-arm64', 'desktop-Windows-x64'})
        self.assertIn('inputs.reuse_mac_arm_source_ref', workflow)
        self.assertIn('name: reuse-provenance-${{ matrix.artifact }}', workflow)

    def test_mac_override_is_atomic_and_applies_only_to_original_mac_job(self):
        source = 'b'*40
        self.assertEqual(reuse.reuse_source('desktop-macOS-arm64', '1', self.source, '2', source), ('2', source))
        self.assertEqual(reuse.reuse_source('desktop-Linux-x64', '1', self.source, '2', source), ('1', self.source))
        for run, sha in [('2', ''), ('', source), ('2', 'branch')]:
            with self.assertRaises(SystemExit):
                reuse.reuse_source('desktop-macOS-arm64', '1', self.source, run, sha)
        with self.assertRaisesRegex(SystemExit, 'did not succeed'):
            reuse.validate(self.run, self.source, [{**self.job, 'name':'reuse (desktop-macOS-arm64)'}],
                           [self.artifact], 'desktop-macOS-arm64', [])

    def test_product_diff_is_rejected(self):
        with self.assertRaisesRegex(SystemExit, 'product changes'):
            self.validate(['bridge/app/service.py'])

    def test_mac_arm_reuse_accepts_verified_current_and_prior_runner_labels(self):
        self.name = 'desktop-macOS-arm64'
        self.artifact['name'] = self.name
        for runner in ('macos-15', 'macos-26'):
            self.job['name'] = f'package ({runner}, arm64, mac-arm64)'
            self.validate()

    def test_intel_override_does_not_replace_linux_or_arm_packages(self):
        source = 'c'*40
        self.assertEqual(reuse.reuse_source('desktop-macOS-x64', '1', self.source, '', '', '3', source), ('3', source))
        for name in ('desktop-Linux-x64', 'desktop-Linux-arm64', 'desktop-macOS-arm64'):
            self.assertEqual(reuse.reuse_source(name, '1', self.source, '', '', '3', source), ('1', self.source))
        for run, sha in [('3', ''), ('', source), ('3', 'branch')]:
            with self.assertRaises(SystemExit):
                reuse.reuse_source('desktop-macOS-x64', '1', self.source, '', '', run, sha)

    def test_wrong_source_or_workflow_is_rejected(self):
        for key, value in [('head_sha', 'c'*40), ('path', '.github/workflows/tests.yml'), ('status', 'in_progress')]:
            with self.subTest(key=key):
                old = self.run[key]
                self.run[key] = value
                with self.assertRaisesRegex(SystemExit, 'Unexpected upstream'):
                    self.validate()
                self.run[key] = old

    def test_windows_override_preserves_other_packages_and_requires_verified_build(self):
        source = 'd'*40
        for name in reuse.PLATFORMS:
            expected = ('4', source) if name == 'desktop-Windows-x64' else ('1', self.source)
            self.assertEqual(reuse.reuse_source(name, '1', self.source,
                             windows_run='4', windows_source=source), expected)
        for run, sha in [('4', ''), ('', source), ('4', 'branch')]:
            with self.assertRaises(SystemExit):
                reuse.reuse_source('desktop-Windows-x64', '1', self.source,
                                   windows_run=run, windows_source=sha)
        self.name = 'desktop-Windows-x64'
        self.artifact['name'] = self.name
        self.job['name'] = reuse.PLATFORMS[self.name][0]
        self.validate()
        with self.assertRaisesRegex(SystemExit, 'product changes'):
            self.validate(['bridge/platforms/windows/codex_runtime.py'])
        for conclusion in ('failure', 'cancelled', 'skipped'):
            self.job['conclusion'] = conclusion
            with self.assertRaisesRegex(SystemExit, 'did not succeed'):
                self.validate()
        workflow = (ROOT/'.github/workflows/desktop.yml').read_text()
        self.assertIn('REUSE_WINDOWS_RUN_ID: ${{ inputs.reuse_windows_run_id }}', workflow)
        self.assertIn('REUSE_WINDOWS_SOURCE_REF: ${{ inputs.reuse_windows_source_ref }}', workflow)

    def test_failed_platform_job_is_rejected(self):
        self.job['conclusion'] = 'failure'
        with self.assertRaisesRegex(SystemExit, 'did not succeed'):
            self.validate()

    def test_invalid_artifact_is_rejected(self):
        for key, value in [('expired', True), ('digest', ''), ('size_in_bytes', 0)]:
            old = self.artifact[key]
            self.artifact[key] = value
            with self.assertRaisesRegex(SystemExit, 'Invalid or expired'):
                self.validate()
            self.artifact[key] = old

    def test_nested_package_artifact_retains_separate_corresponding_source(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            root = Path(folder)
            archive = root/'upstream.zip'
            names = ['Codex-Mobile-Bridge-'+reuse.prepare.VERSION+'-'+suffix
                     for suffix in reuse.PLATFORMS[self.name][1]]
            with zipfile.ZipFile(archive, 'w') as package:
                for name in names:
                    package.writestr('desktop/'+name, b'original package')
                package.writestr('vnt/bridge-vnt-source.tar.gz', b'original corresponding source')
            self.artifact['digest'] = 'sha256:'+hashlib.sha256(archive.read_bytes()).hexdigest()
            hashes = reuse.extract(archive, self.artifact, self.name, root/'packages')
            self.assertEqual(set(hashes), set(names))
            self.assertEqual({p.name for p in (root/'packages').iterdir()}, set(names))
            self.assertEqual((root/'vnt/bridge-vnt-source.tar.gz').read_bytes(), b'original corresponding source')

    def test_nested_artifact_rejects_missing_source_or_extra_files(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            root = Path(folder)
            for variant in ('missing-source', 'extra-file'):
                archive = root/(variant+'.zip')
                with zipfile.ZipFile(archive, 'w') as package:
                    for suffix in reuse.PLATFORMS[self.name][1]:
                        package.writestr('desktop/Codex-Mobile-Bridge-'+reuse.prepare.VERSION+'-'+suffix, b'package')
                    if variant == 'extra-file':
                        package.writestr('vnt/bridge-vnt-source.tar.gz', b'source')
                        package.writestr('../unexpected', b'unexpected')
                self.artifact['digest'] = 'sha256:'+hashlib.sha256(archive.read_bytes()).hexdigest()
                with self.assertRaisesRegex(SystemExit, 'Incomplete'):
                    reuse.extract(archive, self.artifact, self.name, root/variant/'packages')

    def test_artifact_digest_and_complete_package_set_are_required(self):
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            root = Path(folder)
            archive = root/'upstream.zip'
            with zipfile.ZipFile(archive, 'w') as package:
                for suffix in reuse.PLATFORMS[self.name][1]:
                    package.writestr('Codex-Mobile-Bridge-'+reuse.prepare.VERSION+'-'+suffix, b'original bytes')
            self.artifact['digest'] = 'sha256:'+hashlib.sha256(archive.read_bytes()).hexdigest()
            self.assertEqual(len(reuse.extract(archive, self.artifact, self.name, root/'valid')), 2)
            self.artifact['digest'] = 'sha256:'+'0'*64
            with self.assertRaisesRegex(SystemExit, 'digest mismatch'):
                reuse.extract(archive, self.artifact, self.name, root/'bad')
            with zipfile.ZipFile(archive, 'w') as package:
                package.writestr('../unexpected', b'bad')
            self.artifact['digest'] = 'sha256:'+hashlib.sha256(archive.read_bytes()).hexdigest()
            with self.assertRaisesRegex(SystemExit, 'Incomplete'):
                reuse.extract(archive, self.artifact, self.name, root/'incomplete')

    def test_separate_vnt_source_requires_same_run_and_exact_contents(self):
        name = 'vnt-source-Linux-x64'
        artifact = {**self.artifact, 'name': name}
        self.assertIs(reuse.select_artifact(self.run, self.source, [artifact], name), artifact)
        for run in ({'id': 124, 'head_sha': self.source}, {'id': 123, 'head_sha': 'c'*40}):
            with self.assertRaisesRegex(SystemExit, 'Invalid or expired'):
                reuse.select_artifact(self.run, self.source, [{**artifact, 'workflow_run': run}], name)
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            root = Path(folder)
            archive = root/'source.zip'
            with zipfile.ZipFile(archive, 'w') as package:
                package.writestr('bridge-vnt-source.tar.gz', b'verified source')
            artifact['digest'] = 'sha256:'+hashlib.sha256(archive.read_bytes()).hexdigest()
            target = root/'vnt/bridge-vnt-source.tar.gz'
            reuse.extract_source(archive, artifact, target)
            self.assertEqual(target.read_bytes(), b'verified source')
            with self.assertRaisesRegex(SystemExit, 'digest mismatch'):
                reuse.extract_source(archive, {**artifact, 'digest': 'sha256:'+'0'*64}, root/'bad')
            with zipfile.ZipFile(archive, 'w') as package:
                package.writestr('../bridge-vnt-source.tar.gz', b'untrusted source')
            artifact['digest'] = 'sha256:'+hashlib.sha256(archive.read_bytes()).hexdigest()
            with self.assertRaisesRegex(SystemExit, 'Incomplete'):
                reuse.extract_source(archive, artifact, root/'rejected')
