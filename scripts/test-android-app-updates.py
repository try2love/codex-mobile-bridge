#!/usr/bin/env python3
"""Build and optionally run update-notification acceptance in a separate Android package."""
import argparse
import os
import re
from pathlib import Path
import subprocess
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = 'io.github.try2love.codexbridge.updatenotificationtest'
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--device', help='Existing ADB device; never creates or wipes one')
parser.add_argument('--keystore', type=Path, required=True)
parser.add_argument('--store-pass-env', default='CMB_ANDROID_STORE_PASSWORD')
parser.add_argument('--work-dir', type=Path, default=ROOT / '.tmp/android-update-notification-tests')
options = parser.parse_args()
work = options.work_dir.resolve()
work.relative_to(ROOT / '.tmp')
work.mkdir(parents=True, exist_ok=True)
tools = ROOT / '.local/tools/mobile'
jdk = next((tools / 'jdk').glob('*/Contents/Home'))
sdk = tools / 'sdk'
build = next(p for p in (sdk / 'build-tools').iterdir() if (p / 'aapt2').exists())
android = sdk / 'platforms/android-35/android.jar'
env = dict(os.environ, JAVA_HOME=str(jdk), PATH=str(jdk / 'bin') + os.pathsep + os.environ['PATH'])
if not options.keystore.is_file() or not env.get(options.store_pass_env):
    parser.error('Existing keystore and password environment required')


def run(*args, capture=False):
    return subprocess.run(list(map(str, args)), check=True, cwd=ROOT, env=env,
                          capture_output=capture, text=capture).stdout


source = ROOT / 'mobile/android'
manifest = (source / 'AndroidManifest.xml').read_text().replace(
    'io.github.try2love.codexbridge.preview', PACKAGE).replace('Codex Bridge', 'Update reminder checks')
if f'package="{PACKAGE}"' not in manifest:
    parser.error('Expected the isolated update-test package')
# Fixed older fixture identity keeps update-selection tests independent of the release under development.
manifest = re.sub(r'android:versionName="[^"]+"', 'android:versionName="2.2.3-preview.3"', manifest)
manifest = re.sub(r'android:versionCode="[^"]+"', 'android:versionCode="122"', manifest)
manifest = manifest.replace('</manifest>', '<instrumentation android:name="io.github.try2love.codexbridge.AppUpdateNotificationTests" '
                            'android:targetPackage="' + PACKAGE + '"/></manifest>')
(work / 'AndroidManifest.xml').write_text(manifest)
for name in ('gen', 'classes', 'dex'):
    (work / name).mkdir(exist_ok=True)
run(build / 'aapt2', 'compile', '--dir', source / 'res', '-o', work / 'resources.zip')
run(build / 'aapt2', 'link', '-I', android, '--manifest', work / 'AndroidManifest.xml', '--java', work / 'gen',
    '-o', work / 'base.apk', work / 'resources.zip')
zxing = tools / 'zxing-core-3.5.3.jar'
run(jdk / 'bin/javac', '--release', '8', '-encoding', 'UTF-8', '-cp', str(android) + os.pathsep + str(zxing),
    '-d', work / 'classes', *sorted((source / 'src').rglob('*.java')), *sorted((work / 'gen').rglob('*.java')),
    ROOT / 'mobile/tests/AppUpdateNotificationTests.java')
run(build / 'd8', '--lib', android, '--min-api', '26', '--output', work / 'dex',
    *sorted((work / 'classes').rglob('*.class')), zxing)
run('cargo', 'run', '--locked', '--quiet', '-p', 'bridge-tools', '--bin', 'build-offline-shell', '--', work / 'offline-shell')
with zipfile.ZipFile(work / 'base.apk', 'a') as archive:
    for path in (work / 'dex').glob('*.dex'):
        archive.write(path, path.name)
    for directory in (ROOT / 'mobile/shared/web', source / 'assets', ROOT / 'web/client-icons'):
        for asset in directory.glob('*.js'):
            archive.write(asset, 'assets/' + asset.name)
    for path in (work / 'offline-shell').rglob('*'):
        if path.is_file():
            archive.write(path, 'assets/offline-shell/' + path.relative_to(work / 'offline-shell').as_posix(), zipfile.ZIP_DEFLATED)
    for path in (ROOT / 'web/client-icons').glob('*.png'):
        archive.write(path, 'assets/' + path.name)
run(build / 'zipalign', '-f', '4', work / 'base.apk', work / 'aligned.apk')
run(build / 'apksigner', 'sign', '--ks', options.keystore, '--ks-pass', 'env:' + options.store_pass_env,
    '--out', work / 'test.apk', work / 'aligned.apk')
if options.device:
    adb = sdk / 'platform-tools/adb'

    def device(*args):
        return run(adb, '-s', options.device, *args, capture=True)

    existing = device('shell', 'pm', 'list', 'packages', PACKAGE)
    if 'package:' + PACKAGE in existing.splitlines():
        parser.error('Fixture already installed; inspect its ownership before removing or rerunning')
    device('install', work / 'test.apk')
    device('shell', 'pm', 'grant', PACKAGE, 'android.permission.POST_NOTIFICATIONS')
    cases = [(phase, []) for phase in ('normal', 'restart', 'denied', 'channel', 'settings', 'long')]
    for language in ('zh', 'en'):
        cases.append(('long', ['-e', 'widthDp', '300', '-e', 'fontScale', '1.3', '-e', 'language', language]))
    for phase, extra in cases:
        if phase == 'denied':
            device('shell', 'pm', 'revoke', PACKAGE, 'android.permission.POST_NOTIFICATIONS')
        elif phase == 'channel':
            device('shell', 'pm', 'grant', PACKAGE, 'android.permission.POST_NOTIFICATIONS')
        name = phase + ('-300-' + extra[-1] if extra else '')
        output = device('shell', 'am', 'instrument', '-w', '-e', 'phase', phase, '-e', 'evidence', name,
                        *extra, PACKAGE + '/io.github.try2love.codexbridge.AppUpdateNotificationTests')
        (work / (name + '.log')).write_text(output)
        print(output)
        if 'result=PASS ' + phase not in output:
            raise SystemExit('Acceptance failed; fixture retained for diagnosis')
    device('pull', '/sdcard/Android/data/' + PACKAGE + '/files/update-tests', work / 'evidence')
    device('uninstall', PACKAGE)
