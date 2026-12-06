#!/usr/bin/env python3
"""Build the unsigned Harmony package on an ephemeral GitHub Linux runner."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import urllib.parse
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
TOOLS_VERSION = '6.0.1.268'
METADATA_COMMIT = '3c035617b43ad1c352f91f6aae8e062876d5298c'
SDK_SHA256 = 'b2cb85f4ddd074d12d371e506072226776a709e80ab02d0b7c56f94a3daa6f0b'


def main():
    if os.environ.get('GITHUB_ACTIONS') != 'true' or os.environ.get('RUNNER_ENVIRONMENT') != 'github-hosted':
        raise SystemExit('This SDK setup is restricted to ephemeral GitHub-hosted runners')
    work = ROOT / '.tmp/harmony-ci'
    work.mkdir(parents=True, exist_ok=True)
    metadata_url = ('https://raw.githubusercontent.com/hhtczengjing/ohos_command_line_tools/' +
                    METADATA_COMMIT + '/versions/' + TOOLS_VERSION + '.json')
    with urllib.request.urlopen(metadata_url, timeout=30) as response:
        package = json.load(response)['platforms']['linux-x64']
    # Public metadata only supplies the Huawei download URL; the expected
    # official archive digest is frozen in this reviewed build script.
    url = urllib.parse.urlsplit(package['downloadUrl'])
    if (url.scheme != 'https' or url.hostname != 'contentcenter-vali-drcn.dbankcdn.cn'
            or package['sha256'] != SDK_SHA256
            or package['packageName'] != 'commandline-tools-linux-x64-' + TOOLS_VERSION + '.zip'):
        raise SystemExit('Unexpected Harmony SDK distribution metadata')
    archive = work / 'tools.zip'
    request = urllib.request.Request(package['downloadUrl'], headers={
        'User-Agent': 'Mozilla/5.0', 'Referer': 'https://developer.huawei.com/'})
    digest = hashlib.sha256()
    with urllib.request.urlopen(request, timeout=120) as response, archive.open('wb') as output:
        while chunk := response.read(1024 * 1024):
            output.write(chunk); digest.update(chunk)
    if digest.hexdigest() != SDK_SHA256:
        raise SystemExit('Harmony SDK checksum mismatch')
    subprocess.run(['unzip', '-q', str(archive), '-d', str(work / 'tools')], check=True)
    archive.unlink()
    tools = next((work / 'tools').rglob('bin/hvigorw')).parent.parent
    env = dict(os.environ, RUSTUP_TOOLCHAIN='1.95.0', CARGO_BUILD_JOBS='2',
               CARGO_TARGET_DIR=str(work / 'target'), BRIDGE_MOBILE_CLOUD_WORK=str(work / 'cloud-work'))
    subprocess.run(['rustup', 'toolchain', 'install', '1.95.0', '--profile', 'minimal',
                    '--target', 'aarch64-unknown-linux-ohos'], env=env, check=True)
    subprocess.run(['python3', 'scripts/build-mobile-harmony.py', '--tools', str(tools),
                    '--work-dir', str(work / 'build'), '--output-dir', str(work / 'artifacts')], env=env, check=True)
    subprocess.run(['python3', 'scripts/check-artifact-privacy.py', str(work / 'artifacts'),
                    '--report', str(work / 'privacy.json')], env=env, check=True)


if __name__ == '__main__':
    main()
