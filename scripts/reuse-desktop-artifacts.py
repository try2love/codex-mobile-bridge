#!/usr/bin/env python3
"""Re-upload successful platform packages without rebuilding equivalent product bytes."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import zipfile

spec = importlib.util.spec_from_file_location('prepare', Path(__file__).with_name('prepare-upgrade-acceptance.py'))
prepare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(prepare)
PLATFORMS = {
    'desktop-Windows-x64': ('package (windows-latest, x64)', ('Windows-x64-Setup.exe', 'Windows-x64.zip')),
    'desktop-macOS-arm64': ('package (macos-26, arm64, mac-arm64)', ('macOS-arm64.dmg', 'macOS-arm64.zip')),
    'desktop-macOS-x64': ('package (macos-15-intel, x64, mac)', ('macOS-x64.dmg', 'macOS-x64.zip')),
    'desktop-Linux-x64': ('linux (ubuntu-22.04, x64, amd64, x86_64)', ('Linux-amd64.deb', 'Linux-x86_64.AppImage')),
    'desktop-Linux-arm64': ('linux (ubuntu-22.04-arm, arm64, arm64, arm64)', ('Linux-arm64.deb', 'Linux-arm64.AppImage')),
}


def validate(run, source, jobs, artifacts, name, changed):
    if not re.fullmatch('[0-9a-f]{40}', source):
        raise SystemExit('Reuse source must be an exact commit SHA')
    if run['head_sha'] != source or run['path'] != '.github/workflows/desktop.yml' or run['status'] != 'completed':
        raise SystemExit('Unexpected upstream Desktop builds run')
    if set(changed) - prepare.ACCEPTANCE_FILES:
        raise SystemExit('Reuse would include product changes: ' + repr(changed))
    job_name, _ = PLATFORMS[name]
    names = {job_name}
    if name == 'desktop-macOS-arm64':
        names.add('package (macos-15, arm64, mac-arm64)')
    matching = [job for job in jobs if job['name'] in names]
    job = max(matching, key=lambda row: row['id']) if matching else {}
    if job.get('status') != 'completed' or job.get('conclusion') != 'success' or job.get('head_sha') != source:
        raise SystemExit('Upstream platform job did not succeed: ' + job_name)
    return select_artifact(run, source, artifacts, name), job


def select_artifact(run, source, artifacts, name):
    matching = [row for row in artifacts if row['name'] == name]
    if len(matching) != 1:
        raise SystemExit('Expected exactly one upstream artifact: ' + name)
    artifact = matching[0]
    if (artifact['expired'] or artifact['size_in_bytes'] <= 0 or
            artifact.get('workflow_run', {}).get('head_sha') != source or
            artifact.get('workflow_run', {}).get('id') != run['id'] or
            not re.fullmatch('sha256:[0-9a-f]{64}', artifact.get('digest', ''))):
        raise SystemExit('Invalid or expired upstream artifact')
    return artifact


def extract_source(archive, artifact, target):
    if 'sha256:' + sha256(archive) != artifact['digest']:
        raise SystemExit('Corresponding source archive digest mismatch')
    with zipfile.ZipFile(archive) as package:
        if package.namelist() != ['bridge-vnt-source.tar.gz'] or package.testzip():
            raise SystemExit('Incomplete VNT corresponding source artifact')
        target.parent.mkdir(exist_ok=True)
        with package.open('bridge-vnt-source.tar.gz') as stream, target.open('xb') as output:
            shutil.copyfileobj(stream, output)


def api(route):
    return prepare.api(route)


def pages(route, field):
    rows = []
    for page in range(1, 101):
        batch = api(route + ('&' if '?' in route else '?') + f'per_page=100&page={page}')[field]
        rows.extend(batch)
        if len(batch) < 100:
            return rows
    raise SystemExit('Unexpected API pagination overflow')


def sha256(filename):
    digest = hashlib.sha256()
    with filename.open('rb') as stream:
        for block in iter(lambda: stream.read(1024*1024), b''):
            digest.update(block)
    return digest.hexdigest()


def extract(archive, artifact, name, directory):
    digest = sha256(archive)
    if 'sha256:' + digest != artifact['digest']:
        raise SystemExit('Upstream artifact archive digest mismatch')
    expected = {'Codex-Mobile-Bridge-' + prepare.VERSION + '-' + suffix for suffix in PLATFORMS[name][1]}
    with zipfile.ZipFile(archive) as package:
        names = package.namelist()
        source = 'vnt/bridge-vnt-source.tar.gz'
        nested = {'desktop/'+filename for filename in expected} | {source}
        if set(names) not in (expected, nested) or len(names) != len(set(names)) or package.testzip():
            raise SystemExit('Incomplete upstream platform artifact')
        directory.mkdir(parents=True, exist_ok=False)
        prefix = 'desktop/' if set(names) == nested else ''
        for filename in expected:
            with package.open(prefix+filename) as stream, (directory/filename).open('xb') as output:
                shutil.copyfileobj(stream, output)
        if prefix:
            target = directory.parent/source
            target.parent.mkdir(exist_ok=True)
            with package.open(source) as stream, target.open('xb') as output:
                shutil.copyfileobj(stream, output)
    return {filename: sha256(directory/filename) for filename in sorted(expected)}


def reuse_source(name, run_id, source, mac_run='', mac_source='', intel_run='', intel_source='',
                 windows_run='', windows_source=''):
    overrides = {'desktop-macOS-arm64': (mac_run, mac_source), 'desktop-macOS-x64': (intel_run, intel_source),
                 'desktop-Windows-x64': (windows_run, windows_source)}
    for platform, (run, sha) in overrides.items():
        if bool(run) != bool(sha):
            raise SystemExit(platform + ' override requires both run and source')
        if run and not re.fullmatch('[0-9a-f]{40}', sha):
            raise SystemExit(platform + ' override source must be an exact commit SHA')
    selected = overrides.get(name)
    return selected if selected and selected[0] else (run_id, source)


def main():
    name = os.environ['REUSE_ARTIFACT']
    selected_run, selected_source = reuse_source(name, os.environ['REUSE_RUN_ID'], os.environ['REUSE_SOURCE_REF'],
        os.environ.get('REUSE_MAC_ARM_RUN_ID', ''), os.environ.get('REUSE_MAC_ARM_SOURCE_REF', ''),
        os.environ.get('REUSE_MAC_INTEL_RUN_ID', ''), os.environ.get('REUSE_MAC_INTEL_SOURCE_REF', ''),
        os.environ.get('REUSE_WINDOWS_RUN_ID', ''), os.environ.get('REUSE_WINDOWS_SOURCE_REF', ''))
    source, checkout = selected_source, os.environ['SOURCE_REF']
    if not all(re.fullmatch('[0-9a-f]{40}', value) for value in (checkout, source)):
        raise SystemExit('Build and reuse sources must be exact commit SHAs')
    if subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip() != checkout:
        raise SystemExit('Build checkout differs from requested source')
    run_id = int(selected_run)
    changed = subprocess.check_output(['git', 'diff', '--name-only', source, checkout], text=True).splitlines()
    run = api(f'/actions/runs/{run_id}')
    artifacts = pages(f'/actions/runs/{run_id}/artifacts', 'artifacts')
    artifact, job = validate(run, source, pages(f'/actions/runs/{run_id}/jobs?filter=all', 'jobs'),
                             artifacts, name, changed)
    root = Path('.tmp/desktop-reuse')/name
    root.mkdir(parents=True, exist_ok=False)
    archive = root/'artifact.zip'
    with archive.open('wb') as output:
        subprocess.run(['gh', 'api', f'repos/{os.environ["GITHUB_REPOSITORY"]}/actions/artifacts/{artifact["id"]}/zip'], stdout=output, check=True)
    hashes = extract(archive, artifact, name, root/'packages')
    corresponding = root/'vnt/bridge-vnt-source.tar.gz'
    source_artifact = None
    if not corresponding.is_file():
        source_artifact = select_artifact(run, source, artifacts, 'vnt-source-' + name.removeprefix('desktop-'))
        source_zip = root/'source.zip'
        with source_zip.open('wb') as output:
            subprocess.run(['gh', 'api', f'repos/{os.environ["GITHUB_REPOSITORY"]}/actions/artifacts/{source_artifact["id"]}/zip'], stdout=output, check=True)
        extract_source(source_zip, source_artifact, corresponding)
    (root/'provenance.json').write_text(json.dumps({'productSource': source, 'buildSource': checkout,
        'upstreamRun': run['html_url'], 'upstreamJob': job['id'], 'artifact': artifact,
        'sourceEquivalentChanges': changed, 'packages': hashes,
        'correspondingSource': {'sha256': sha256(corresponding), 'artifact': source_artifact}}, indent=2)+'\n')


if __name__ == '__main__':
    main()
