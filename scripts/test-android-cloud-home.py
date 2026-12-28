#!/usr/bin/env python3
"""Exercise the production Android home in an isolated fixture app with synthetic cloud devices."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = 'io.github.try2love.codexbridge.cloudhometests'
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--serial', required=True, help='Existing emulator-NNNN instance. Device data is retained.')
parser.add_argument('--keystore', required=True, type=Path)
parser.add_argument('--store-pass-env', default='CMB_ANDROID_STORE_PASSWORD')
parser.add_argument('--work-dir', type=Path, default=ROOT / '.tmp/android-cloud-home-tests')
parser.add_argument('--case', choices=['paired-light', 'paired-dark-narrow'], action='append')
parser.add_argument('--home-only', action='store_true', help='Run home layout, screenshots and native entry/action taps.')
parser.add_argument('--removal-only', action='store_true', help='Run local cloud-device removal, cancellation, failure and account-isolation checks.')
parser.add_argument('--downloads', action='store_true', help='Tap workspace and chat downloads and save them with Android DocumentsUI.')
args = parser.parse_args()
if args.downloads:
    PACKAGE = 'io.github.try2love.codexbridge.clouddownloadtests'
elif args.removal_only:
    PACKAGE = 'io.github.try2love.codexbridge.cloudremovaltests'
if not args.serial.startswith('emulator-') or not args.serial[9:].isdigit():
    parser.error('Select an existing Android emulator explicitly.')
if not args.keystore.is_file() or not os.environ.get(args.store_pass_env):
    parser.error('An existing fixture keystore and its password environment variable are required.')
tools = ROOT / '.local/tools/mobile'
if not tools.is_dir():
    tools = ROOT / '.tmp/mobile-tools'
jdk = next((tools / 'jdk').glob('*/Contents/Home'))
sdk = tools / 'sdk'
build_tools = next(folder for folder in (sdk / 'build-tools').iterdir() if (folder / 'aapt2').exists())
android = next((sdk / 'platforms').glob('*/android.jar'))
adb = sdk / 'platform-tools/adb'
work = args.work_dir.resolve()
work.mkdir(parents=True, exist_ok=True)
env = {**os.environ, 'JAVA_HOME': str(jdk), 'PATH': str(jdk / 'bin') + os.pathsep + os.environ['PATH']}


def run(*command):
    subprocess.run([str(part) for part in command], cwd=ROOT, env=env, check=True)


def device(*command):
    return subprocess.check_output([str(adb), '-s', args.serial, *map(str, command)], env=env, stderr=subprocess.STDOUT)


source = ROOT / 'mobile/android'
namespace = 'http://schemas.android.com/apk/res/android'
ET.register_namespace('android', namespace)
tree = ET.fromstring((source / 'AndroidManifest.xml').read_text())
original_package = tree.get('package')
for element in tree.iter():
    for attribute, value in list(element.attrib.items()):
        if original_package in value:
            element.set(attribute, value.replace(original_package, PACKAGE))
tree.find('application').set('{' + namespace + '}label', 'Cloud home tests')
tree.find('application').set('{' + namespace + '}debuggable', 'true')
ET.SubElement(tree, 'instrumentation', {
    '{' + namespace + '}name': 'io.github.try2love.codexbridge.AndroidCloudHomeTests',
    '{' + namespace + '}targetPackage': PACKAGE,
})
manifest = work / 'AndroidManifest.xml'
ET.ElementTree(tree).write(manifest, encoding='utf-8', xml_declaration=True)
for name in ['gen', 'classes', 'dex']:
    folder = work / name
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir()
run(build_tools / 'aapt2', 'compile', '--dir', source / 'res', '-o', work / 'resources.zip')
run(build_tools / 'aapt2', 'link', '-I', android, '--manifest', manifest, '--java', work / 'gen', '-o', work / 'base.apk', work / 'resources.zip')
java = [file for file in (source / 'src').rglob('*.java') if file.name != 'CloudNative.java']
java += list((work / 'gen').rglob('*.java')) + [ROOT / 'mobile/tests/AndroidCloudHomeTests.java', ROOT / 'mobile/tests/AndroidCloudDownloadFixture.java', ROOT / 'mobile/tests/DisplayStorageTests.java']
run(jdk / 'bin/javac', '--release', '8', '-encoding', 'UTF-8', '-classpath', str(android) + os.pathsep + str(tools / 'zxing-core-3.5.3.jar'), '-d', work / 'classes', *java)
run(build_tools / 'd8', '--lib', android, '--min-api', '26', '--output', work / 'dex', *list((work / 'classes').rglob('*.class')), tools / 'zxing-core-3.5.3.jar')
shell = work / 'offline-shell'
run('cargo', 'run', '--locked', '--quiet', '-p', 'bridge-tools', '--bin', 'build-offline-shell', '--', shell)
with zipfile.ZipFile(work / 'base.apk', 'a') as archive:
    archive.writestr('assets/cmb-cloud.enabled', 'fixture')
    archive.write(ROOT / 'mobile/shared/cloud/src/host.js', 'assets/cmb-cloud-host.js')
    archive.write(ROOT / 'mobile/tests/android-cloud-download.html', 'assets/cloud-download.html')
    for file in (work / 'dex').glob('*.dex'):
        archive.write(file, file.name)
    for directory in [ROOT / 'mobile/shared/web', source / 'assets']:
        for file in directory.glob('*.js'):
            archive.write(file, 'assets/' + file.name)
    for file in (ROOT / 'web/client-icons').glob('*.png'):
        archive.write(file, 'assets/' + file.name)
    for file in sorted(shell.rglob('*')):
        if file.is_file():
            archive.write(file, 'assets/offline-shell/' + file.relative_to(shell).as_posix(), zipfile.ZIP_DEFLATED)
run(build_tools / 'zipalign', '-f', '4', work / 'base.apk', work / 'aligned.apk')
run(build_tools / 'apksigner', 'sign', '--ks', args.keystore.resolve(), '--ks-pass', 'env:' + args.store_pass_env, '--out', work / 'fixture.apk', work / 'aligned.apk')
run(build_tools / 'apksigner', 'verify', work / 'fixture.apk')
print(device('install', '-r', work / 'fixture.apk').decode())
original = {name: device('shell', *command).decode().strip() for name, command in {
    'size': ['wm', 'size'], 'font': ['settings', 'get', 'system', 'font_scale'], 'night': ['cmd', 'uimode', 'night'],
}.items()}
try:
    for case in args.case or ['paired-light', 'paired-dark-narrow']:
        narrow = case.endswith('narrow')
        device('shell', 'wm', 'size', '840x1800' if narrow else 'reset')
        device('shell', 'settings', 'put', 'system', 'font_scale', '1.3' if narrow else '1.0')
        device('shell', 'cmd', 'uimode', 'night', 'yes' if narrow else 'no')
        scope = ['-e', 'scope', 'downloads'] if args.downloads else ['-e', 'scope', 'removal'] if args.removal_only else ['-e', 'scope', 'home'] if args.home_only else []
        output = device('shell', 'am', 'instrument', '-w', '-r', '-e', 'theme', 'dark' if narrow else 'light', '-e', 'language', 'en' if narrow else 'zh', '-e', 'name', case, *scope, PACKAGE + '/io.github.try2love.codexbridge.AndroidCloudHomeTests').decode()
        (work / (case + '.log')).write_text(output)
        print(output)
        target = work / case
        target.mkdir(exist_ok=True)
        files = device('shell', 'run-as', PACKAGE, 'ls', 'files/cloud-home-' + case).decode().splitlines()
        for filename in files:
            (target / filename).write_bytes(device('exec-out', 'run-as', PACKAGE, 'cat', 'files/cloud-home-' + case + '/' + filename))
        if 'INSTRUMENTATION_CODE: 0' not in output or 'failure=' in output or not (target / 'result.json').is_file() or json.loads((target / 'result.json').read_text()).get('status') != 'passed':
            raise SystemExit('Android cloud home regression failed. See ' + str(work / (case + '.log')))
finally:
    size = original['size']
    device('shell', 'wm', 'size', size.split('Override size: ')[1] if 'Override size: ' in size else 'reset')
    device('shell', 'settings', 'put', 'system', 'font_scale', original['font'])
    device('shell', 'cmd', 'uimode', 'night', original['night'].split(': ')[-1])
    device('shell', 'am', 'force-stop', PACKAGE)
print('PASS production Android cloud home regression. Device settings restored.')
