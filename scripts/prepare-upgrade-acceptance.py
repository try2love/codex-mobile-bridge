#!/usr/bin/env python3
"""Bind hosted acceptance to one build and verified official baseline packages."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.request

BASE = 'd4ed375414c5e90fd78fec6068301cf0f7fdda7b'
VERSION = '2.2.5'
BASELINES = (('2.2.1', 'old', False), ('2.2.2-preview.1', 'preview1', True),
             ('2.2.2-preview.2', 'preview2', True), ('2.2.2-preview.3', 'preview3', True),
             ('2.2.2-preview.4', 'preview4', True), ('2.2.3', 'previous-stable', False),
             ('2.2.3-preview.3', 'previous-preview', True),
             ('2.2.3-preview.4', 'current-preview', True),
             ('2.2.4-preview.1', 'preview-224-1', True),
             ('2.2.4-preview.2', 'preview-224-2', True),
             ('2.2.4-preview.3', 'preview-224-3', True),
             ('2.2.4-preview.4', 'preview-224-4', True),
             ('2.2.4-preview.5', 'preview-224-5', True),
             ('2.2.4', 'withdrawn-224', False))
ACCEPTANCE_FILES = {'scripts/prepare-upgrade-acceptance.py', 'scripts/smoke-published-upgrade.cjs',
                    'scripts/publish-preview-hotfix.cjs', 'tests/preview-hotfix.test.cjs',
                    '.github/workflows/preview4-desktop-assembly.yml',
                    'scripts/import-preview-local-mac.cjs', 'tests/preview-local-mac.test.cjs',
                    '.gitattributes',  # Generated SVG checkout line endings; stored assets are unchanged.
                    'README.md', 'README_EN.md',
                    'scripts/accept-windows-codex.py', 'tests/test_windows_official_acceptance.py',
                    'scripts/smoke-macos.cjs', 'tests/macos-smoke-readiness.test.cjs',
                    'scripts/smoke-windows.cjs', 'scripts/smoke-auth.cjs', 'tests/desktop.test.cjs',
                    '.github/workflows/upgrade-acceptance.yml', '.github/workflows/desktop.yml',
                    '.github/workflows/preview-patch-assets.yml', '.github/release-assets/pr132-preview-patch.json',
                    '.github/workflows/mobile.yml', '.github/workflows/tests.yml',
                    'mobile/ios/BridgeActivity/Info.plist',  # iOS-only metadata is absent from desktop packages.
                    'tests/published-upgrade.test.cjs', 'tests/test_published_upgrade.py',
                    'tests/test_ci_test_scope.py', 'tests/test_bridge.py', 'tests/test_hosted_desktop.py',
                    'tests/test_antigravity_account_switch.py', 'tests/test_api_balance.py',
                    'tests/test_antigravity_review.py', 'tests/test_antigravity_revert.py',
                    'tests/test_antigravity_reading.py', 'tests/test_retained_index_history.py',
                    'tests/test_history_control_separation.py', 'tests/test_progressive_loading.py',
                    'tests/browser/session-transfer-http.spec.cjs', 'tests/browser/chat-prefetch.spec.cjs',
                    'tests/browser/chat-customization.spec.cjs', 'tests/browser/chat-time.browser.js',
                    'tests/browser/desktop-clients-home.spec.cjs', 'tests/browser/desktop-overview.spec.cjs',
                    'tests/browser/send-feedback.spec.cjs',
                    'tests/desktop-appearance.test.cjs', 'tests/harmony-gateway-url.test.cjs',
                    'tests/test_claude_native_helper.py', 'tests/test_claude_reconnect.py',
                    'tests/test_windows_processes.py',  # Python 3.9 hard-link fixture only.
                    'tests/test_desktop.py', 'tests/test_desktop_discovery.py',
                    'tests/test_desktop_core_regressions.py', 'tests/test_goal_rpc.py',
                    'tests/test_notification_delivery_isolation.py',
                    'tests/test_deepseek_migration.py', 'tests/browser/cloud-web.spec.cjs',
                    'tests/test_cli_proxy_recovery.py',
                    '.github/workflows/browser-acceptance.yml',
                    'tests/browser/activity-groups.browser.js', 'tests/browser/history-batches.browser.js',
                    'tests/browser/chat-reading-state.browser.js', 'tests/browser/process-images.spec.cjs',
                    'tests/browser/turn-fold.browser.js',
                    'tests/browser/history-transfer-ui.spec.cjs', 'tests/browser/i18n.browser.js',
                    'tests/browser/offline-composer.spec.cjs',
                    'tests/browser/shared-agent-conversation.spec.cjs', 'tests/browser/codex-initialization.browser.js',
                    'tests/test_wsl_manual_profiles.py', 'tests/test_cli_network_recovery.py',
                    'tests/test_wsl_entries.py', 'tests/browser/critical.spec.cjs',
                    'tests/browser/composer-toolbar.spec.cjs', 'tests/browser/quota-rings.spec.cjs', 'tests/browser/chat-list-density.browser.js',
                    'tests/browser/agent-model-settings.browser.js', 'scripts/test-ios-events.py',
                    'mobile/tests/DownloadManagerTests.swift',  # Test diagnostics; absent from packaged applications.
                    'scripts/test-ios-downloads.py',  # Native test HTTP fixture; absent from packaged applications.
                    'scripts/reuse-desktop-artifacts.py', 'tests/test_desktop_reuse.py', 'tests/test_desktop_idle.py',
                    'tests/release-assets.test.cjs', 'tests/test_cloud_accounts.py',
                    'tests/test_artifact_privacy.py', 'tests/test_workspace.py', 'tests/test_host_files.py',
                    'scripts/smoke-update-controller.cjs', 'tests/update-smoke-contract.test.cjs',
                    'tests/offline-reader.test.cjs',
                    'tests/fixtures/claude-no-turn.cjs',
                    '.agents/notes/implemented/testing/2026-10-28-regression-and-dependency-gates.md',
                    '.agents/notes/implemented/testing/2026-11-18-published-package-upgrade.md'}


def api(route):
    request = urllib.request.Request('https://api.github.com/repos/' + os.environ['GITHUB_REPOSITORY'] + route,
                                     headers={'Authorization': 'Bearer ' + os.environ['GH_TOKEN'],
                                              'Accept': 'application/vnd.github+json'})
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)


# The Release was withdrawn after users installed it. Its public URL is gone.
# Bind the private download to the original checksum file, not a replacement build.
WITHDRAWN_ID = 502324281
WITHDRAWN_SUMS = '18d678127fb3fc7cc33eaa5f061506ff3c0f44855fd25a3af80527f0a889f87a'


def withdrawn_release():
    release = api('/releases/' + str(WITHDRAWN_ID))
    if (release.get('id') != WITHDRAWN_ID or release.get('draft') is not True
            or release.get('tag_name') != 'v2.2.4' or release.get('target_commitish') != BASE
            or release.get('prerelease') is not False):
        raise SystemExit('Unexpected withdrawn release identity')
    return release


def download_withdrawn(asset, destination):
    # gh follows GitHub asset redirects without passing the credential to storage.
    asset_id = int(asset['id'])
    repo = os.environ['GITHUB_REPOSITORY']
    with destination.open('wb') as output:
        subprocess.run(['gh', 'api', '--hostname', 'github.com', '-H', 'Accept: application/octet-stream',
                        f'repos/{repo}/releases/assets/{asset_id}'], check=True, stdout=output)
    with destination.open('rb') as handle:
        digest = hashlib.file_digest(handle, 'sha256').hexdigest()
    if (asset.get('digest') != 'sha256:' + digest or destination.stat().st_size != asset['size']
            or destination.name == 'SHA256SUMS.txt' and digest != WITHDRAWN_SUMS):
        raise SystemExit('Withdrawn release asset mismatch: ' + destination.name)


def main():
    source = os.environ['SOURCE_REF']
    if not re.fullmatch(r'[0-9a-f]{40}', source):
        raise SystemExit('Product source must be an exact 40-character commit SHA')
    subprocess.run(['git', 'merge-base', '--is-ancestor', BASE, source], check=True)
    product = json.loads(subprocess.check_output(['git', 'show', source + ':package.json']))
    if product['version'] != VERSION:
        raise SystemExit('Unexpected frozen product version')
    run = api('/actions/runs/' + str(int(os.environ['CANDIDATE_RUN_ID'])))
    build_source = run['head_sha']
    if not re.fullmatch(r'[0-9a-f]{40}', build_source):
        raise SystemExit('Candidate build source must be an exact commit SHA')
    build_changes = [] if build_source == source else subprocess.check_output(
        ['git', 'diff', '--name-only', source, build_source], text=True).splitlines()
    if set(build_changes) - ACCEPTANCE_FILES:
        raise SystemExit('Candidate build differs from product beyond acceptance-only files: ' + repr(build_changes))
    native_windows = os.environ.get('WINDOWS_NATIVE_ONLY') == 'true'
    if (run['path'] != '.github/workflows/desktop.yml'
            or run['status'] != 'completed' or not native_windows and run['conclusion'] != 'success'):
        raise SystemExit('Candidate must be a successful Desktop builds run of the frozen product commit')
    if native_windows:
        if (os.environ.get('SOURCE_ONLY') != 'true' or sys.platform != 'win32'
                or os.environ.get('GITHUB_ACTIONS') != 'true'
                or os.environ.get('RUNNER_ENVIRONMENT') != 'github-hosted'):
            raise SystemExit('Platform-only verification is limited to hosted Windows native acceptance')
        jobs = api('/actions/runs/' + str(int(os.environ['CANDIDATE_RUN_ID'])) + '/jobs?per_page=100')['jobs']
        windows = [job for job in jobs if job['name'] == 'package (windows-latest, x64)']
        if len(windows) != 1 or windows[0]['status'] != 'completed' or windows[0]['conclusion'] != 'success':
            raise SystemExit('Windows native acceptance requires one successful Windows package job')
    changed = subprocess.check_output(['git', 'diff', '--name-only', source, 'HEAD'], text=True).splitlines()
    if set(changed) - ACCEPTANCE_FILES:
        raise SystemExit('Workflow checkout differs from product beyond acceptance-only files: ' + repr(changed))
    if os.environ.get('SOURCE_ONLY') == 'true':
        print('Verified successful Windows package and acceptance-only checkout' if native_windows
              else 'Verified exact candidate build and acceptance-only checkout before signing')
        return
    work = Path('.tmp/published-upgrade')
    suffix = os.environ['OLD_ASSET_SUFFIX']
    # Check access before downloading the other thirteen packages.
    draft = withdrawn_release()
    baselines = []
    for version, folder, prerelease in BASELINES:
        withdrawn = version == '2.2.4'
        release = draft if withdrawn else api('/releases/tags/v' + version)
        if release['draft'] != withdrawn or release['prerelease'] != prerelease:
            raise SystemExit('Expected the official baseline release v' + version)
        directory = work / folder
        directory.mkdir(parents=True, exist_ok=True)
        assets = {row['name']: row for row in release['assets']}
        names = {'Codex-Mobile-Bridge-' + version + '-' + suffix}
        # Windows uses NSIS for manual bootstrap, ZIP for the genuine Updater.
        if suffix == 'Windows-x64-Setup.exe' and version in ('2.2.1', '2.2.2-preview.4', '2.2.3', '2.2.3-preview.3', '2.2.3-preview.4', '2.2.4-preview.1', '2.2.4-preview.2', '2.2.4-preview.3', '2.2.4-preview.4', '2.2.4-preview.5', '2.2.4'):
            names.add('Codex-Mobile-Bridge-' + version + '-Windows-x64.zip')
        filenames = ['SHA256SUMS.txt', 'bridge-update.json', *sorted(names)]
        for filename in filenames:
            asset = assets[filename]
            if withdrawn:
                download_withdrawn(asset, directory / filename)
                continue
            expected_url = ('https://github.com/' + os.environ['GITHUB_REPOSITORY']
                            + '/releases/download/v' + version + '/' + filename)
            if asset['browser_download_url'] != expected_url:
                raise SystemExit('Unexpected official release asset URL')
            urllib.request.urlretrieve(expected_url, directory / filename)
        checksums = {}
        for line in (directory / 'SHA256SUMS.txt').read_text().splitlines():
            digest, filename = line.split(maxsplit=1)
            checksums[filename.lstrip('*')] = digest
        digests = {}
        for filename in ['bridge-update.json', *sorted(names)]:
            with (directory / filename).open('rb') as stream:
                actual = hashlib.file_digest(stream, 'sha256').hexdigest()
            if actual != checksums[filename]:
                raise SystemExit('Official baseline checksum mismatch: ' + filename)
            digests[filename] = actual
        (directory / 'release.json').write_text(json.dumps(release, indent=2) + '\n', encoding='utf-8')
        baselines.append({'version': version, 'release': release['html_url'], 'sha256': digests})
    (work / 'provenance.json').write_text(json.dumps({'source': source, 'candidateRun': run['html_url'],
        'buildSource': build_source, 'sourceEquivalentChanges': build_changes,
        'baselines': baselines, 'acceptanceOnlyChanges': changed,
        'mode': 'original-preview3-preview4-224p1-224p2-224p3-224p4-224p5-withdrawn224-and-stable-updaters-to-ci-candidate-on-macos-windows; older-baselines-manual; updater-return-previous-stable',
        'candidateManifest': 'same-run CI signature using original shipped public key; no release publication',
        'catalogue': 'fixture release directory; original official baseline manifests/packages and signed CI candidate'}, indent=2) + '\n')
    print('Verified official stable and preview packages including withdrawn 2.2.4 and exact candidate build provenance')


if __name__ == '__main__':
    main()
