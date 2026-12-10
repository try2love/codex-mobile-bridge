"""The real-App acceptance must never run on a daily or self-hosted Windows PC."""
import importlib.util
import copy
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('official_acceptance', ROOT/'scripts/accept-windows-codex.py')
acceptance = importlib.util.module_from_spec(spec)
spec.loader.exec_module(acceptance)


class OfficialWindowsAcceptanceGuardTests(unittest.TestCase):
    def test_native_menu_readiness_requires_the_exact_invokable_owned_file_menu(self):
        item = {'id': 'application-menu-trigger-file-menu', 'pidMatches': True,
                'type': 'ControlType.MenuItem', 'enabled': True, 'offscreen': False,
                'patterns': ['ExpandCollapsePatternIdentifiers.Pattern'], 'expandState': 'Collapsed'}
        window = {'selected': True, 'visible': True, 'menus': [item]}
        self.assertTrue(acceptance.quit_menu_ready([window]))
        for field, value in [('id', 'other-menu'), ('pidMatches', False), ('enabled', False),
                             ('offscreen', True), ('expandState', 'LeafNode'), ('patterns', [])]:
            with self.subTest(field=field):
                self.assertFalse(acceptance.quit_menu_ready([{**window, 'menus': [{**item, field: value}]}]))
        self.assertFalse(acceptance.quit_menu_ready([window, window]))
        self.assertFalse(acceptance.quit_menu_ready([{**window, 'menus': [item, item]}]))
        self.assertTrue(acceptance.quit_menu_ready([{**window, 'menus': [{**item,
            'patterns': ['InvokePatternIdentifiers.Pattern'], 'expandState': 'LeafNode'}]}]))

    def test_previous_installer_requires_exact_published_identity_and_bytes(self):
        name = f'Codex-Mobile-Bridge-{acceptance.BASELINE}-Windows-x64-Setup.exe'
        payload = b'isolated installer fixture'
        asset = {'name': name, 'state': 'uploaded', 'size': len(payload),
                 'digest': 'sha256:' + hashlib.sha256(payload).hexdigest(),
                 'browser_download_url': f'https://github.com/try2love/codex-mobile-bridge/releases/download/v{acceptance.BASELINE}/{name}'}
        (ROOT/'.tmp').mkdir(exist_ok=True)
        for scenario in ('valid', 'changed-bytes', 'wrong-url', 'missing-digest', 'duplicate', 'invalid-signature'):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory(dir=ROOT/'.tmp') as folder:
                work = Path(folder)
                selected = dict(asset)
                if scenario == 'wrong-url':
                    selected['browser_download_url'] = 'https://example.invalid/installer.exe'
                if scenario == 'missing-digest':
                    selected.pop('digest')
                release = {'draft': False, 'prerelease': True, 'tag_name': 'v' + acceptance.BASELINE,
                           'assets': [selected] * (2 if scenario == 'duplicate' else 1)}
                def download(*args, **kwargs):
                    (work/'previous-preview'/name).write_bytes(payload if scenario != 'changed-bytes' else b'changed')
                signature = subprocess.CalledProcessError(1, 'node') if scenario == 'invalid-signature' else '{}'
                with patch.object(acceptance, 'require_hosted_windows'), \
                        patch.object(acceptance.subprocess, 'check_output', side_effect=[json.dumps(release), signature]), \
                        patch.object(acceptance.subprocess, 'run', side_effect=download) as fetch:
                    if scenario == 'valid':
                        self.assertEqual(acceptance.previous_gateway(work).read_bytes(), payload)
                    else:
                        with self.assertRaises((RuntimeError, subprocess.CalledProcessError)):
                            acceptance.previous_gateway(work)
                    if scenario in ('wrong-url', 'missing-digest', 'duplicate'):
                        fetch.assert_not_called()

    def test_runtime_references_must_match_packaged_launcher_and_generated_pipe(self):
        launcher = ROOT/'fixture-runtime.exe'
        before = {'model_provider': 'isolated_acceptance', 'mcp_servers': {'node_repl': {'env': {
            'CODEX_CLI_PATH': str(ROOT/'original-runtime.exe'),
            'SKY_CUA_NATIVE_PIPE_DIRECTORY': r'\\.\pipe\codex-computer-use-00000000-0000-4000-8000-000000000001'}}}}
        after = copy.deepcopy(before)
        after['mcp_servers']['node_repl']['env'].update(CODEX_CLI_PATH=str(launcher),
            SKY_CUA_NATIVE_PIPE_DIRECTORY=r'\\.\pipe\codex-computer-use-00000000-0000-4000-8000-000000000002')
        self.assertEqual(len(acceptance.preserved_user_configuration(before, after, launcher)), 2)
        for field, value in [('CODEX_CLI_PATH', str(ROOT/'unrelated.exe')),
                             ('SKY_CUA_NATIVE_PIPE_DIRECTORY', r'\\remote\pipe\unrelated'),
                             ('SKY_CUA_NATIVE_PIPE_DIRECTORY', r'\\.\pipe\codex-computer-use-invalid')]:
            invalid = copy.deepcopy(after)
            invalid['mcp_servers']['node_repl']['env'][field] = value
            with self.subTest(field=field, value=value), self.assertRaises(RuntimeError):
                acceptance.preserved_user_configuration(before, invalid, launcher)
        for value in ['other', None]:
            invalid = {**after, 'model_provider': value}
            with self.assertRaises(RuntimeError):
                acceptance.preserved_user_configuration(before, invalid, launcher)

    def test_native_bootstrap_only_adds_known_defaults_without_overwriting_configuration(self):
        before = {'model_provider': 'isolated_acceptance',
                  'plugins': {'pdf@openai-primary-runtime': {'enabled': True}}}
        after = {**before, 'marketplaces': {'openai-primary-runtime': {'source_type': 'local', 'source': 'fixture'}}}
        self.assertEqual(acceptance.native_bootstrap_additions(before, after), [
            'marketplaces.openai-primary-runtime.source', 'marketplaces.openai-primary-runtime.source_type'])
        invalid = [
            {**after, 'model_provider': 'other'},
            {**after, 'plugins': {'pdf@openai-primary-runtime': {'enabled': False}}},
            {**after, 'openai_base_url': 'https://example.invalid'},
            {**after, 'plugins': {'pdf@openai-primary-runtime': {'enabled': True},
                                 'documents@openai-primary-runtime': {'enabled': False}}},
        ]
        for config in invalid:
            with self.subTest(config=config), self.assertRaises(RuntimeError):
                acceptance.native_bootstrap_additions(before, config)

    def test_daily_non_windows_and_self_hosted_do_not_reach_download_or_files(self):
        for platform, actions, runner in [('win32', '', ''), ('win32', 'true', 'self-hosted'),
                                          ('darwin', 'true', 'github-hosted')]:
            with self.subTest(platform=platform, runner=runner), \
                    patch.object(acceptance.sys, 'platform', platform), \
                    patch.dict(os.environ, {'GITHUB_ACTIONS': actions, 'RUNNER_ENVIRONMENT': runner}), \
                    patch.object(acceptance.Path, 'mkdir') as mkdir, \
                    patch.object(acceptance.urllib.request, 'urlopen') as download:
                with self.assertRaisesRegex(RuntimeError, 'disposable GitHub-hosted'):
                    acceptance.main()
                mkdir.assert_not_called()
                download.assert_not_called()

    def test_only_disposable_windows_passes_entry_guard(self):
        with patch.object(acceptance.sys, 'platform', 'win32'), \
                patch.dict(os.environ, {'GITHUB_ACTIONS': 'true', 'RUNNER_ENVIRONMENT': 'github-hosted'}):
            acceptance.require_hosted_windows()

    def test_previous_gateway_and_installation_cannot_run_on_a_daily_machine(self):
        with patch.object(acceptance.sys, 'platform', 'win32'), \
                patch.dict(os.environ, {'GITHUB_ACTIONS': '', 'RUNNER_ENVIRONMENT': ''}), \
                patch.object(acceptance.subprocess, 'run') as run, \
                patch.object(acceptance.subprocess, 'check_output') as output:
            with self.assertRaisesRegex(RuntimeError, 'disposable GitHub-hosted'):
                acceptance.previous_gateway(ROOT/'fixture')
            with self.assertRaisesRegex(RuntimeError, 'disposable GitHub-hosted'):
                acceptance.install_gateway(ROOT/'fixture.exe', ROOT/'fixture')
            run.assert_not_called()
            output.assert_not_called()

    def test_installer_rejects_shell_metacharacters_before_running(self):
        with patch.object(acceptance, 'require_hosted_windows'), \
                patch.object(acceptance.subprocess, 'run') as run:
            for name in ('unsafe&name', 'unsafe%name', 'unsafe\nname', 'unsafe"name'):
                with self.subTest(name=name), self.assertRaisesRegex(RuntimeError, 'Unsafe'):
                    acceptance.install_gateway(Path(name), ROOT/'fixture')
            run.assert_not_called()
