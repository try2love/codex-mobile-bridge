#!/usr/bin/env python3
"""Build an APK with an existing signing key and project-local JDK/SDK."""
import hashlib
import argparse
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile
from build_dependencies import verify

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--output-dir', type=Path, default=ROOT/'dist/mobile-preview')
parser.add_argument('--keystore', type=Path, required=True)
parser.add_argument('--store-pass-env', default='CMB_ANDROID_STORE_PASSWORD')
parser.add_argument('--isolated-preview', action='store_true', help='Build the separate Bridge app (compatible with Bridge Preview); preserve the installed stable app.')
parser.add_argument('--cloud-libs', type=Path, required=True, help='Prepared ARM64 cloud JNI libraries and Android TLS verifier classes from build-mobile-cloud-prototype.py.')
parser.add_argument('--work-dir', type=Path, default=ROOT/'.tmp/mobile-preview/android-build')
options = parser.parse_args()
key = options.keystore.resolve()
if not key.is_file():
    parser.error('Signing keystore not found; an existing key is required. No replacement key will be generated.')
if not os.environ.get(options.store_pass_env):
    parser.error('Set the keystore password in the selected environment variable.')
tools = ROOT/'.local/tools/mobile'
if not tools.is_dir():
    tools = ROOT/'.tmp/mobile-tools'
jdks = list((tools/'jdk').glob('*/Contents/Home'))
if not jdks:
    raise SystemExit('An existing project-local JDK 17 is required.')
jdk = jdks[0]
sdk = tools/'sdk'
build_tools = next(p for p in (sdk/'build-tools').iterdir() if (p/'aapt2').exists())
android = next((sdk/'platforms').glob('*/android.jar'))
zxing = tools/'zxing-core-3.5.3.jar'
verify('android-zxing', zxing)
cloud = options.cloud_libs.resolve() if options.cloud_libs else None
if cloud:
    for name in ('arm64-v8a/libcmb_cloud.so', 'arm64-v8a/libcmb_cloud_android.so', 'verifier.jar', 'kotlin-stdlib.jar'):
        if not (cloud/name).is_file():
            parser.error('Missing prepared cloud input: '+str(cloud/name))
work = options.work_dir.resolve()
work.mkdir(parents=True, exist_ok=True)
for name in ('gen', 'classes', 'dex'):
    folder = work/name
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir()
env = {**os.environ, 'JAVA_HOME': str(jdk), 'PATH': str(jdk/'bin')+os.pathsep+os.environ['PATH']}
def run(*args):
    subprocess.run([str(a) for a in args], env=env, check=True, cwd=ROOT)
source = ROOT/'mobile/android'
manifest = source/'AndroidManifest.xml'
if options.isolated_preview:
    manifest = work/'AndroidManifest.xml'
    manifest.write_text((source/'AndroidManifest.xml').read_text().replace(
        'io.github.try2love.codexbridge.preview', 'io.github.try2love.codexbridge.previewchannel').replace(
        'android:label="Codex Bridge"', 'android:label="Bridge"'))
run(build_tools/'aapt2','compile','--dir',source/'res','-o',work/'resources.zip')
run(build_tools/'aapt2','link','-I',android,'--manifest',manifest,'--java',work/'gen','-o',work/'base.apk',work/'resources.zip')
java = list((source/'src').rglob('*.java')) + list((work/'gen').rglob('*.java'))
run(jdk/'bin/javac','-g:none','-encoding','UTF-8','--release','8','-classpath',str(android)+os.pathsep+str(zxing),'-d',work/'classes',*java)
classes = list((work/'classes').rglob('*.class'))
if cloud:
    run(jdk/'bin/java','-cp',build_tools/'lib/d8.jar','com.android.tools.r8.R8',
        '--release','--lib',android,'--min-api','26','--pg-conf',ROOT/'mobile/shared/cloud/android/shrink.pro',
        '--output',work/'dex',*classes,zxing,cloud/'verifier.jar',cloud/'kotlin-stdlib.jar')
else:
    run(build_tools/'d8','--lib',android,'--min-api','26','--output',work/'dex',*classes,zxing)
shutil.copy2(work/'base.apk',work/'unsigned.apk')
shell = work/'offline-shell'
run(sys.executable, '-B', ROOT/'scripts/build-offline-shell.py', shell)
with zipfile.ZipFile(work/'unsigned.apk','a') as archive:
    if cloud:
        archive.writestr('assets/cmb-cloud.enabled','v2')
        for name in ('libcmb_cloud.so','libcmb_cloud_android.so'):
            archive.write(cloud/'arm64-v8a'/name,'lib/arm64-v8a/'+name,zipfile.ZIP_DEFLATED)
        archive.write(ROOT/'mobile/shared/cloud/LICENSE.upstream','assets/Bridge-Mobile-LICENSE.txt')
        archive.write(ROOT/'native/bridge-vnt/vendor/vnt-core/LICENSE','assets/VNT-Apache-2.0.txt')
    for path in (work/'dex').glob('*.dex'):
        archive.write(path,path.name)
    for directory in (ROOT/'mobile/shared/web', source/'assets', ROOT/'web/client-icons'):
        for asset in directory.glob('*.js'):
            archive.write(asset,'assets/'+asset.name)
    for asset in sorted(shell.rglob('*')):
        if asset.is_file():
            archive.write(asset, 'assets/offline-shell/'+asset.relative_to(shell).as_posix(), zipfile.ZIP_DEFLATED)
    for provider in ('codex', 'claude', 'deepseek', 'zcode', 'antigravity'):
        archive.write(ROOT/'web/client-icons'/f'{provider}.png', 'assets/'+provider+'.png')
    for name in ('LICENSE', 'NOTICE'):
        archive.write(ROOT/name, 'assets/'+name)
    archive.write(ROOT/'mobile/NOTICE.md','assets/NOTICE.md')
    archive.write(ROOT/'mobile/licenses/ZXing-LICENSE.txt','assets/ZXing-LICENSE.txt')
run(build_tools/'zipalign','-f','4',work/'unsigned.apk',work/'aligned.apk')
# Test the actual packaged DEX. Keeping the method name alone does not expose it to WebView.
dump = subprocess.check_output([build_tools/'dexdump', '-a', work/'aligned.apk'], env=env, cwd=ROOT)
local_host = b'Lio/github/try2love/codexbridge/OfflinePages$LocalHost;'
descriptor = re.search(rb"Class descriptor\s*:\s*'" + re.escape(local_host) + rb"'", dump)
annotations = dump[:descriptor.start()].rsplit(b'Class descriptor', 1)[-1] if descriptor else b''
if not re.search(
        rb"Annotations on method #\d+ 'postMessage'\s+VISIBILITY_RUNTIME Landroid/webkit/JavascriptInterface;", annotations):
    raise SystemExit('Missing runtime @JavascriptInterface on OfflinePages.LocalHost.postMessage')
del dump, annotations
out = options.output_dir.resolve()
out.mkdir(parents=True,exist_ok=True)
version = ET.parse(manifest).getroot().attrib['{http://schemas.android.com/apk/res/android}versionName']
if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+(?:-[a-z]+\.[0-9]+)?', version):
    raise SystemExit('Invalid Android versionName')
run(sys.executable, '-B', ROOT/'scripts/verify-android-web.py', work/'aligned.apk')
apk = out/('Codex-Mobile-Bridge-'+version+'-Android.apk')
run(build_tools/'apksigner','sign','--ks',key,'--ks-pass','env:'+options.store_pass_env,'--out',apk,work/'aligned.apk')
run(build_tools/'apksigner','verify','--verbose',apk)
print(apk)
print('SHA-256',hashlib.sha256(apk.read_bytes()).hexdigest())
