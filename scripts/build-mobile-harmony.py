#!/usr/bin/env python3
"""Build an unsigned HarmonyOS HAP and tracked source ZIP with an existing SDK."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
SOURCE_PATHS = ('mobile/harmony', 'mobile/shared/web', 'mobile/shared/cloud', 'native/bridge-vnt', 'web', 'package.json',
                'mobile/android/res', 'mobile/android/src/io/github/try2love/codexbridge/MobileStrings.java', 'scripts/harmony_native_ui.py',
                'scripts/build_dependencies.py', 'scripts/build-dependencies.json',
                'scripts/build-mobile-cloud-prototype.py', 'scripts/native_build_paths.py',
                'scripts/build-mobile-harmony.py', 'scripts/prepare-harmony.py',
                'scripts/build-offline-shell.py', 'bridge/api/assets.py',
                'bridge/api/html_preview.py', 'bridge/api/mermaid_render.py', 'bridge/api/visualize.py',
                'bridge/resources.py', 'bridge/__init__.py', 'bridge/api/__init__.py',
                'mobile/NOTICE.md', 'mobile/licenses', 'LICENSE', 'NOTICE')
REQUIRED_SOURCES = ('scripts/harmony_native_ui.py', 'mobile/android/res/values/colors.xml',
                    'mobile/android/res/values-night/colors.xml', 'mobile/android/src/io/github/try2love/codexbridge/MobileStrings.java',
                    'mobile/harmony/entry/src/main/ets/components/PhoneUi.ets',
                    'mobile/harmony/entry/src/main/resources/rawfile/native-en.json',
                    'mobile/harmony/AppScope/app.json5', 'mobile/harmony/build-profile.json5',
                    'scripts/build_dependencies.py', 'scripts/build-dependencies.json',
                    'mobile/harmony/entry/src/main/module.json5', 'mobile/harmony/README.md',
                    'mobile/harmony/INSTALL.md', 'scripts/build-mobile-harmony.py',
                    'scripts/prepare-harmony.py', 'scripts/build-offline-shell.py',
                    'mobile/shared/web/mobile-offline.js', 'web/assets.json', 'package.json', 'LICENSE',
                    'mobile/harmony/entry/src/main/cpp/bridge_cloud.cpp',
                    'mobile/harmony/entry/src/main/cpp/CMakeLists.txt',
                    'mobile/harmony/entry/src/main/cpp/exports.map',
                    'mobile/shared/cloud/Cargo.toml', 'mobile/shared/cloud/Cargo.lock',
                    'mobile/shared/cloud/src/lib.rs', 'mobile/shared/cloud/src/sealed_vault.rs',
                    'mobile/shared/cloud/LICENSE.upstream', 'scripts/build-mobile-cloud-prototype.py', 'scripts/native_build_paths.py',
                    'native/bridge-vnt/Cargo.toml', 'native/bridge-vnt/src/lib.rs',
                    'native/bridge-vnt/vendor/vnt-core/LICENSE', 'native/bridge-vnt/upstream.json')


def source_archive(root, destination):
    names = subprocess.check_output(['git', 'ls-files', '-z', '--', *SOURCE_PATHS], cwd=root).decode().split('\0')
    names = sorted(name for name in names if name)
    if not set(REQUIRED_SOURCES).issubset(names):
        raise RuntimeError('HarmonyOS source archive is missing project resources.')
    for name in names:
        file = root/name
        if (file.is_symlink() or not file.is_file() or not file.resolve().is_relative_to(root.resolve())
                or any(part in ('.idea', '.hvigor', 'oh_modules', 'build', 'signing') for part in Path(name).parts)
                or file.suffix.lower() in ('.p12', '.pfx', '.pem', '.jks', '.keystore', '.p7b', '.cer', '.hap')
                or file.name == 'local.properties'):
            raise RuntimeError('HarmonyOS source archive only accepts regular tracked source files: '+name)
    with zipfile.ZipFile(destination, 'w', compression=zipfile.ZIP_DEFLATED) as archive:
        for name in names:
            archive.write(root/name, name)
    return names


def verify_hap(file, metadata, generated):
    with zipfile.ZipFile(file) as archive:
        if archive.testzip() is not None:
            raise RuntimeError('Invalid HarmonyOS HAP.')
        app = json.loads(archive.read('module.json'))['app']
        if any(app.get(key) != metadata[key] for key in ('bundleName', 'versionName', 'versionCode')):
            raise RuntimeError('HarmonyOS package identity/version mismatch.')
        if not archive.read('ets/modules.abc'):
            raise RuntimeError('HarmonyOS package has no compiled entry module.')
        native = 'libs/arm64-v8a/libbridge_cloud.so'
        if native not in archive.namelist() or not archive.read(native).startswith(b'\x7fELF'):
            raise RuntimeError('HarmonyOS package has no native cloud library.')
        for source in generated.rglob('*'):
            if source.is_file() and archive.read('resources/rawfile/generated/'+source.relative_to(generated).as_posix()) != source.read_bytes():
                raise RuntimeError('HarmonyOS package resources do not match the source.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--source-only', action='store_true')
    parser.add_argument('--cloud-library', type=Path, help='Use an existing ARM64 OHOS libcmb_cloud.a instead of building it.')
    parser.add_argument('--output-dir', type=Path, default=ROOT/'dist/mobile-preview')
    parser.add_argument('--tools', type=Path, default=ROOT/'.local/tools/harmony/command-line-tools')
    parser.add_argument('--work-dir', type=Path, default=ROOT/'.tmp/harmony-build')
    args = parser.parse_args()
    version = json.loads((ROOT/'package.json').read_text())['version']
    metadata = json.loads((ROOT/'mobile/harmony/AppScope/app.json5').read_text())['app']
    if metadata['versionName'] != version:
        raise RuntimeError('HarmonyOS version must match package.json before building.')
    output = args.output_dir.resolve(); output.mkdir(parents=True, exist_ok=True)
    prefix = 'Codex-Mobile-Bridge-'+version+'-HarmonyOS'
    source = output/(prefix+'-source.zip')
    names = source_archive(ROOT, source)
    print('Tracked HarmonyOS source files:', len(names), flush=True)
    if not args.source_only:
        tools, work = args.tools.resolve(), args.work_dir.resolve()
        if not work.as_posix().isascii():
            raise RuntimeError('Hvigor requires an ASCII-only --work-dir path.')
        if not (tools/'bin/hvigorw').is_file() or not (tools/'ohpm/bin/ohpm').is_file():
            raise RuntimeError('Existing HarmonyOS Command Line Tools are required; no SDK is installed by this script.')
        if not os.environ.get('JAVA_HOME'):
            raise RuntimeError('Set JAVA_HOME to an existing compatible JDK.')
        work.mkdir(parents=True, exist_ok=True)
        if args.cloud_library:
            cloud_library = args.cloud_library.resolve()
        else:
            native_output = work/'cloud-native'
            subprocess.run([sys.executable, '-B', ROOT/'scripts/build-mobile-cloud-prototype.py',
                            'harmony', '--ohos-native', tools/'sdk/default/openharmony/native',
                            '--output-dir', native_output], check=True)
            cloud_library = native_output/'aarch64-unknown-linux-ohos/libcmb_cloud.a'
        if not cloud_library.is_file():
            raise RuntimeError('The OHOS cloud static library is missing.')
        with tempfile.TemporaryDirectory(prefix='source-', dir=work) as temporary:
            stage = Path(temporary)
            with zipfile.ZipFile(source) as archive: archive.extractall(stage)
            project = stage/'mobile/harmony'
            profile = json.loads((project/'build-profile.json5').read_text())
            if profile['app']['signingConfigs']:
                raise RuntimeError('The public HarmonyOS build must not contain signing configuration.')
            generated = project/'entry/src/main/resources/rawfile/generated'
            subprocess.run([sys.executable, '-B', stage/'scripts/prepare-harmony.py'], check=True)
            (project/'.ohpmrc').write_text('cache='+str(tools.parent/'ohpm-cache')+'\nstrict_ssl=true\n')
            env = {**os.environ, 'DEVECO_NODE_HOME': str(tools/'tool/node'), 'DEVECO_SDK_HOME': str(tools/'sdk'),
                   'PATH': str(tools/'tool/node/bin')+os.pathsep+os.environ['PATH'],
                   'CMB_CLOUD_LIBRARY': str(cloud_library),
                   'HVIGOR_USER_HOME': str(work/'hvigor-user'),
                   'npm_config_cache': str(tools.parent/'npm-cache')}
            subprocess.run([tools/'ohpm/bin/ohpm', 'install'], cwd=project, env=env, check=True)
            subprocess.run([tools/'bin/hvigorw', 'assembleHap', '--mode', 'module', '-p', 'product=default',
                            '-p', 'module=entry@default', '-p', 'buildMode=release', '--no-daemon'],
                           cwd=project, env=env, check=True)
            hap = project/'entry/build/default/outputs/default/entry-default-unsigned.hap'
            verify_hap(hap, metadata, generated)
            shutil.copy2(hap, output/(prefix+'-unsigned.hap'))
    for file in sorted(output.glob(prefix+'-*')):
        print(file.name, 'SHA-256', hashlib.sha256(file.read_bytes()).hexdigest())


if __name__ == '__main__':
    main()
