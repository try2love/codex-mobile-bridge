#!/usr/bin/env python3
"""Exercise the production Test clipboard export with a full timing buffer."""
import os
import shutil
from pathlib import Path
import subprocess
import hashlib
import urllib.request
ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / '.tmp/mobile-cloud-diagnostics-tests'
WORK.mkdir(parents=True, exist_ok=True)
jar = Path(os.environ.get('BRIDGE_MOBILE_JSON_JAR', WORK / 'json-20240303.jar'))
if not jar.exists():
    urllib.request.urlretrieve('https://repo.maven.apache.org/maven2/org/json/json/20240303/json-20240303.jar', jar)
assert hashlib.sha256(jar.read_bytes()).hexdigest() == '3cf6cd6892e32e2b4c1c39e0f52f5248a2f5b37646fdfbb79a66b46b618414ed'
stubs = {
'android/content/Context.java': 'package android.content; public class Context {public static final String CLIPBOARD_SERVICE="clipboard",POWER_SERVICE="power"; public String getPackageName(){return "bridge.reviewtest";} public Object getSystemService(String name){return name.equals(POWER_SERVICE)?new android.os.PowerManager():new ClipboardManager();}}',
'android/content/ClipData.java': 'package android.content; public class ClipData {public final String text; private ClipData(String value){text=value;} public static ClipData newPlainText(String label,CharSequence value){return new ClipData(value.toString());}}',
'android/content/ClipboardManager.java': 'package android.content; public class ClipboardManager {public static String text; public void setPrimaryClip(ClipData value){text=value.text;}}',
'android/os/SystemClock.java': 'package android.os; public class SystemClock {public static long elapsedRealtime(){return 12000;}public static long uptimeMillis(){return 10000;}}',
'android/os/PowerManager.java': 'package android.os; public class PowerManager {public boolean isInteractive(){return false;}public boolean isDeviceIdleMode(){return true;}}',
'io/github/try2love/codexbridge/MainActivity.java': 'package io.github.try2love.codexbridge; class MainActivity extends android.content.Context {String appVersion(){return "2.2.3-preview.fixture";}void message(String text){}}',
'io/github/try2love/codexbridge/MonitorService.java': 'package io.github.try2love.codexbridge; class MonitorService {static boolean visible=false;}',
'io/github/try2love/codexbridge/CloudNative.java': 'package io.github.try2love.codexbridge; class CloudNative {static String value="[]";static String diagnostics(){return value;}}',
}
for name, value in stubs.items():
    path=WORK/name
    path.parent.mkdir(parents=True,exist_ok=True)
    path.write_text(value)
def java_tool(name):
    return str(Path(os.environ['JAVA_HOME'])/'bin'/name) if os.environ.get('JAVA_HOME') else shutil.which(name)
subprocess.run([java_tool('javac'),'-encoding','UTF-8','-cp',str(jar),'-d',str(WORK),
    *[str(WORK/name) for name in stubs],str(ROOT/'mobile/android/src/io/github/try2love/codexbridge/CloudDiagnostics.java'),
    str(ROOT/'mobile/tests/CloudDiagnosticTests.java')],check=True)
subprocess.run([java_tool('java'),'-cp',str(WORK)+os.pathsep+str(jar),'io.github.try2love.codexbridge.CloudDiagnosticTests'],check=True)
