"""Provenance failures must stop before downloading or installing packages."""
import importlib.util
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('upgrade_prepare', ROOT/'scripts/prepare-upgrade-acceptance.py')
prepare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(prepare)


class PublishedUpgradeProvenanceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        (ROOT/'.tmp').mkdir(exist_ok=True)

    def rejected(self, message, *, source='a'*40, head=None, version=prepare.VERSION, changed='', conclusion='success'):
        run = {'head_sha': head or source, 'path': '.github/workflows/desktop.yml',
               'status': 'completed', 'conclusion': conclusion}
        with patch.dict(os.environ, {'SOURCE_REF': source, 'CANDIDATE_RUN_ID': '123'}), \
                patch.object(prepare.subprocess, 'run') as ancestry, \
                patch.object(prepare.subprocess, 'check_output', side_effect=[json.dumps({'version': version}).encode(), changed, changed]), \
                patch.object(prepare, 'api', return_value=run), \
                patch.object(prepare.urllib.request, 'urlretrieve') as download:
            with self.assertRaisesRegex(SystemExit, message):
                prepare.main()
            download.assert_not_called()
            if len(source) == 40:
                ancestry.assert_called_once_with(['git', 'merge-base', '--is-ancestor', prepare.BASE, source], check=True)

    def test_branch_name_is_not_an_immutable_source(self):
        self.rejected('exact 40-character', source='release/v2.2.2-preview')

    def test_source_outside_reviewed_preview4_history_stops_before_version_or_api_reads(self):
        with patch.dict(os.environ, {'SOURCE_REF': 'a'*40}), \
                patch.object(prepare.subprocess, 'run', side_effect=subprocess.CalledProcessError(1, 'git')), \
                patch.object(prepare.subprocess, 'check_output') as source, \
                patch.object(prepare, 'api') as api, \
                patch.object(prepare.urllib.request, 'urlretrieve') as download:
            with self.assertRaises(subprocess.CalledProcessError):
                prepare.main()
            source.assert_not_called()
            api.assert_not_called()
            download.assert_not_called()

    def test_build_head_with_product_changes_is_rejected(self):
        self.rejected('differs from product', head='b'*40, changed='bridge/app/service.py\n')

    def test_failed_build_cannot_supply_acceptance_artifacts(self):
        self.rejected('successful Desktop builds', conclusion='failure')

    def test_withdrawn_baseline_must_remain_the_original_draft(self):
        original = dict(id=prepare.WITHDRAWN_ID, draft=True, tag_name='v2.2.4',
                        target_commitish=prepare.BASE, prerelease=False)
        for field, value in [('id', 1), ('draft', False), ('tag_name', 'v2.2.5'),
                             ('target_commitish', 'f'*40), ('prerelease', True)]:
            with self.subTest(field=field), patch.object(prepare, 'api', return_value={**original, field: value}):
                with self.assertRaisesRegex(SystemExit, 'withdrawn release identity'):
                    prepare.withdrawn_release()

    @unittest.skipUnless(hasattr(hashlib, 'file_digest'), 'Hosted downloads use Python 3.13')
    def test_draft_cannot_supply_a_replacement_checksum_file(self):
        data = b'replacement'
        asset = dict(id=42, size=len(data), digest='sha256:' + hashlib.sha256(data).hexdigest())
        def emit(command, *, check, stdout):
            self.assertTrue(check)
            self.assertEqual(command[-1], 'repos/try2love/codex-mobile-bridge/releases/assets/42')
            stdout.write(data)
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder, patch.object(
                prepare.subprocess, 'run', side_effect=emit), patch.dict(
                os.environ, GITHUB_REPOSITORY='try2love/codex-mobile-bridge'):
            with self.assertRaisesRegex(SystemExit, 'asset mismatch'):
                prepare.download_withdrawn(asset, Path(folder)/'SHA256SUMS.txt')

    def test_wrong_product_version_is_rejected(self):
        self.rejected('Unexpected frozen product version', version='2.2.4')
        self.rejected('Unexpected frozen product version', version='2.2.1')
        self.rejected('Unexpected frozen product version', version='2.2.2-preview.1')
        self.rejected('Unexpected frozen product version', version='2.2.2-preview.2')
        self.rejected('Unexpected frozen product version', version='2.2.2-preview.3')
        self.rejected('Unexpected frozen product version', version='2.2.2-preview.4')

    def test_native_acceptance_can_use_a_passed_windows_job_without_waiving_release_gates(self):
        run = {'head_sha': 'a'*40, 'path': '.github/workflows/desktop.yml',
               'status': 'completed', 'conclusion': 'failure'}
        job = {'name': 'package (windows-latest, x64)', 'status': 'completed', 'conclusion': 'success'}
        env = {'SOURCE_REF': 'a'*40, 'CANDIDATE_RUN_ID': '123', 'SOURCE_ONLY': 'true',
               'WINDOWS_NATIVE_ONLY': 'true', 'GITHUB_ACTIONS': 'true', 'RUNNER_ENVIRONMENT': 'github-hosted'}
        cases = [(env, [job], None),
                 ({**env, 'WINDOWS_NATIVE_ONLY': 'false'}, [job], 'successful Desktop builds'),
                 ({**env, 'SOURCE_ONLY': 'false'}, [job], 'limited to hosted Windows'),
                 ({**env, 'RUNNER_ENVIRONMENT': 'self-hosted'}, [job], 'limited to hosted Windows'),
                 (env, [], 'one successful Windows'),
                 (env, [job, job], 'one successful Windows'),
                 (env, [{**job, 'conclusion': 'failure'}], 'one successful Windows'),
                 (env, [{**job, 'name': 'package (macos-26, arm64, mac-arm64)'}], 'one successful Windows')]
        for environment, jobs, error in cases:
            with self.subTest(environment=environment, jobs=jobs), \
                    patch.dict(os.environ, environment, clear=True), \
                    patch.object(prepare.sys, 'platform', 'win32'), \
                    patch.object(prepare.subprocess, 'run'), \
                    patch.object(prepare.subprocess, 'check_output', side_effect=[json.dumps({'version': prepare.VERSION}).encode(), '']), \
                    patch.object(prepare, 'api', side_effect=[run, {'jobs': jobs}]), \
                    patch.object(prepare.urllib.request, 'urlretrieve') as download:
                if error:
                    with self.assertRaisesRegex(SystemExit, error):
                        prepare.main()
                else:
                    prepare.main()
                download.assert_not_called()

    def test_unbuilt_product_changes_are_rejected(self):
        self.rejected('differs from product', changed='bridge/app/service.py\n')
        self.rejected('differs from product', changed='tests/browser/unreviewed-fixture.spec.cjs\n')

    def test_signing_source_guard_checks_build_and_checkout_without_downloading_baselines(self):
        source = 'a'*40
        run = {'head_sha': source, 'path': '.github/workflows/desktop.yml',
               'status': 'completed', 'conclusion': 'success'}
        with patch.dict(os.environ, {'SOURCE_REF': source, 'CANDIDATE_RUN_ID': '123', 'SOURCE_ONLY': 'true'}), \
                patch.object(prepare.subprocess, 'run') as ancestry, \
                patch.object(prepare.subprocess, 'check_output', side_effect=[json.dumps({'version': prepare.VERSION}).encode(), '.github/workflows/desktop.yml\ntests/browser/codex-initialization.browser.js\ntests/test_windows_processes.py\n']), \
                patch.object(prepare, 'api', return_value=run) as api, \
                patch.object(prepare.urllib.request, 'urlretrieve') as download:
            prepare.main()
            ancestry.assert_called_once()
            api.assert_called_once_with('/actions/runs/123')
            download.assert_not_called()
        with patch.dict(os.environ, {'SOURCE_ONLY': 'true'}):
            self.rejected('differs from product', changed='desktop/main.cjs\n')

    def test_stable_guard_uses_actual_product_version_and_full_history_acceptance_checkout(self):
        product = json.loads((ROOT/'package.json').read_text(encoding='utf-8'))
        self.assertEqual(product['version'], prepare.VERSION)
        self.assertEqual(prepare.VERSION, '2.2.5')
        self.assertEqual(prepare.BASELINES, (('2.2.1', 'old', False), ('2.2.2-preview.1', 'preview1', True),
                                           ('2.2.2-preview.2', 'preview2', True), ('2.2.2-preview.3', 'preview3', True),
                                           ('2.2.2-preview.4', 'preview4', True), ('2.2.3', 'previous-stable', False),
                                           ('2.2.3-preview.3', 'previous-preview', True),
                                           ('2.2.3-preview.4', 'current-preview', True),
                                           ('2.2.4-preview.1', 'preview-224-1', True),
                                           ('2.2.4-preview.2', 'preview-224-2', True),
                                           ('2.2.4-preview.3', 'preview-224-3', True),
                                           ('2.2.4-preview.4', 'preview-224-4', True),
                                           ('2.2.4-preview.5', 'preview-224-5', True),
                                           ('2.2.4', 'withdrawn-224', False)))
        self.assertEqual(prepare.BASE, 'd4ed375414c5e90fd78fec6068301cf0f7fdda7b')
        workflow = (ROOT/'.github/workflows/upgrade-acceptance.yml').read_text(encoding='utf-8')
        self.assertIn('fetch-depth: 0', workflow)

    def test_draft_access_is_limited_to_upgrade_and_not_saved_in_checkout(self):
        workflows = ROOT/'.github/workflows'
        workflow = (workflows/'upgrade-acceptance.yml').read_text(encoding='utf-8')
        other, upgrade = workflow.split('\n  upgrade:\n', 1)
        self.assertNotIn('contents: write', other)
        self.assertIn('contents: write', upgrade.split('steps:', 1)[0])
        checkout = upgrade.split('uses: actions/checkout@v4', 1)[1].split('      - ', 1)[0]
        self.assertIn('persist-credentials: false', checkout)
        self.assertNotIn('GH_TOKEN:', upgrade.split('run: python scripts/prepare-upgrade-acceptance.py', 1)[1])
        caller = (workflows/'desktop.yml').read_text(encoding='utf-8').split('\n  published-upgrade:\n', 1)[1]
        self.assertIn('contents: write', caller.split('uses: ./.github/workflows/upgrade-acceptance.yml', 1)[0])

    def test_intel_supplement_executes_sha_checkout_and_version_guards(self):
        workflow = (ROOT/'.github/workflows/mobile.yml').read_text(encoding='utf-8')
        blocks = workflow.split("python3 - <<'PY'\n")[1:]
        self.assertEqual(len(blocks), 2)
        for block in blocks:
            code = compile(textwrap.dedent(block.split('\n          PY', 1)[0]), 'intel-source-guard', 'exec')
            source = 'a'*40
            def run(requested=source, checkout=source, version=prepare.VERSION):
                with patch.dict(os.environ, {'SOURCE_REF': requested}), \
                        patch('subprocess.check_output', return_value=checkout+'\n'), \
                        patch('builtins.open', return_value=io.StringIO(json.dumps({'version': version}))):
                    exec(code, {})
            run()
            for invalid in ('release/v2.2.2-preview.4', 'a'*39, 'a'*41, 'A'*40):
                with self.assertRaisesRegex(SystemExit, '40-character'):
                    run(requested=invalid)
            with self.assertRaisesRegex(SystemExit, 'checkout'):
                run(checkout='b'*40)
            with self.assertRaisesRegex(SystemExit, 'version'):
                run(version='2.2.2-preview.1')
            with self.assertRaisesRegex(SystemExit, 'version'):
                run(version='2.2.2-preview.3')

    @unittest.skipUnless(hasattr(hashlib, 'file_digest'), 'Published package downloads use Python 3.13')
    def test_official_preview4_includes_original_zip_and_digest_without_dropping_older_baselines(self):
        source, repository, suffix = 'a'*40, 'try2love/codex-mobile-bridge', 'Windows-x64-Setup.exe'
        run = {'head_sha': source, 'path': '.github/workflows/desktop.yml', 'status': 'completed',
               'conclusion': 'success', 'html_url': 'https://github.com/' + repository + '/actions/runs/123'}
        releases, content = {}, {}
        for version, _, prerelease in prepare.BASELINES:
            names = ['bridge-update.json', 'Codex-Mobile-Bridge-' + version + '-' + suffix]
            if version in ('2.2.1', '2.2.2-preview.4', '2.2.3', '2.2.3-preview.3', '2.2.3-preview.4', '2.2.4-preview.1', '2.2.4-preview.2', '2.2.4-preview.3', '2.2.4-preview.4', '2.2.4-preview.5', '2.2.4'):
                names.append('Codex-Mobile-Bridge-' + version + '-Windows-x64.zip')
            prefix = 'https://github.com/' + repository + '/releases/download/v' + version + '/'
            for name in names:
                content[prefix + name] = ('Synthetic official bytes ' + version + ' ' + name).encode()
            content[prefix + 'SHA256SUMS.txt'] = ''.join(
                hashlib.sha256(content[prefix + name]).hexdigest() + '  ' + name + '\n' for name in names).encode()
            releases['/releases/tags/v' + version] = {'draft': False, 'prerelease': prerelease,
                'html_url': 'https://github.com/' + repository + '/releases/tag/v' + version,
                'assets': [{'name': name, 'browser_download_url': prefix + name} for name in ['SHA256SUMS.txt', *names]]}
        withdrawn = releases.pop('/releases/tags/v2.2.4')
        withdrawn.update(id=prepare.WITHDRAWN_ID, draft=True, tag_name='v2.2.4', target_commitish=prepare.BASE)
        releases['/releases/' + str(prepare.WITHDRAWN_ID)] = withdrawn
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            work = Path(folder)/'published-upgrade'
            def download(url, destination):
                destination.write_bytes(content[url])
            with patch.dict(os.environ, {'SOURCE_REF': source, 'CANDIDATE_RUN_ID': '123',
                    'GITHUB_REPOSITORY': repository, 'OLD_ASSET_SUFFIX': suffix}), \
                    patch.object(prepare.subprocess, 'run'), \
                    patch.object(prepare.subprocess, 'check_output', side_effect=[json.dumps({'version': prepare.VERSION}).encode(), '']), \
                    patch.object(prepare, 'api', side_effect=lambda route: run if route == '/actions/runs/123' else releases[route]), \
                    patch.object(prepare, 'Path', return_value=work), \
                    patch.object(prepare, 'download_withdrawn', side_effect=lambda a, p: download(a['browser_download_url'], p)) as private, \
                    patch.object(prepare.urllib.request, 'urlretrieve', side_effect=download) as downloads:
                prepare.main()
            provenance = json.loads((work/'provenance.json').read_text())
            self.assertEqual([row['version'] for row in provenance['baselines']], [row[0] for row in prepare.BASELINES])
            self.assertEqual(provenance['source'], source)
            self.assertEqual(len(downloads.call_args_list), 49)
            self.assertEqual(private.call_count, 4)
            self.assertEqual({call.args[0] for call in downloads.call_args_list},
                             {url for url in content if '/v2.2.4/' not in url})
            for version, directory, _ in prepare.BASELINES:
                package = 'Codex-Mobile-Bridge-' + version + '-' + suffix
                self.assertEqual((work/directory/package).read_bytes(), content[
                    'https://github.com/' + repository + '/releases/download/v' + version + '/' + package])
                self.assertTrue((work/directory/'release.json').exists())
            for version, folder in [('2.2.2-preview.4', 'preview4'), ('2.2.3-preview.4', 'current-preview'),
                                    ('2.2.4-preview.1', 'preview-224-1'),
                                    ('2.2.4-preview.2', 'preview-224-2'),
                                    ('2.2.4-preview.3', 'preview-224-3'),
                                    ('2.2.4-preview.4', 'preview-224-4'),
                                    ('2.2.4-preview.5', 'preview-224-5'), ('2.2.4', 'withdrawn-224')]:
                name = 'Codex-Mobile-Bridge-' + version + '-Windows-x64.zip'
                original = (work/folder/name).read_bytes()
                self.assertEqual(next(row for row in provenance['baselines'] if row['version']==version)['sha256'][name], hashlib.sha256(original).hexdigest())

    def test_acceptance_platform_selector_preserves_all_or_selects_windows_only(self):
        workflow = (ROOT/'.github/workflows/upgrade-acceptance.yml').read_text(encoding='utf-8')
        code = textwrap.dedent(workflow.split("python3 - <<'PY'\n", 1)[1].split('\n          PY', 1)[0])
        with tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
            output = Path(folder)/'matrix'
            for target, count in [('all', 5), ('Windows', 1), ('remaining', 2), ('hosted-without-mac-arm', 4), ('unrecognized', 0)]:
                with self.subTest(target=target):
                    output.unlink(missing_ok=True)
                    result = subprocess.run([sys.executable, '-B', '-'], input=code, text=True, capture_output=True,
                        env={**os.environ, 'TARGET_OS': target, 'GITHUB_OUTPUT': str(output)})
                    if not count:
                        self.assertNotEqual(result.returncode, 0)
                        self.assertFalse(output.exists())
                        continue
                    self.assertEqual(result.returncode, 0, result.stderr)
                    rows = json.loads(output.read_text(encoding='utf-8').removeprefix('matrix='))['include']
                    self.assertEqual(len(rows), count)
                    expected = {'Windows': {'desktop-Windows-x64'}, 'remaining': {'desktop-Windows-x64', 'desktop-macOS-arm64'},
                                'hosted-without-mac-arm': {'desktop-Windows-x64', 'desktop-macOS-x64', 'desktop-Linux-x64', 'desktop-Linux-arm64'}}
                    self.assertEqual({row['artifact'] for row in rows}, expected.get(target,
                        {'desktop-macOS-arm64', 'desktop-macOS-x64', 'desktop-Windows-x64', 'desktop-Linux-x64', 'desktop-Linux-arm64'}))
                    if target == 'remaining':
                        self.assertEqual({row['os'] for row in rows}, {'windows-latest', 'macos-15'})
