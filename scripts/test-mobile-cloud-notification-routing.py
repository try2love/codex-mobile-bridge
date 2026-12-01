#!/usr/bin/env python3
"""Exercise production cold notification routing without a live cloud session."""
import hashlib
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
WORK = Path(os.environ.get('BRIDGE_MOBILE_TEST_WORK', ROOT / '.tmp/mobile-cloud-notification-routing'))
WORK.mkdir(parents=True, exist_ok=True)


def method(source, signature):
    start = source.index(signature)
    end = source.index('{', start)
    depth = 1
    while depth:
        end += 1
        depth += (source[end] == '{') - (source[end] == '}')
    return source[start:end + 1]


java = r'''
package io.github.try2love.codexbridge;
import org.json.*;
class Prefs {java.util.Map<String,String> values=new java.util.HashMap<>();String getString(String key,String fallback){return values.getOrDefault(key,fallback);}}
class CloudNotificationSources {static class Source {String profile,binding,name;}static Source get(String address){return null;}}
class CloudComputers {String opened;void open(String profile,String binding,String name,String thread,String host,String provider){opened=profile+"|"+binding+"|"+name+"|"+thread+"|"+host+"|"+provider;}}
class MainActivity {CloudComputers cloud=new CloudComputers();Prefs prefs=new Prefs();String error;String L(String value){return value;}void message(String value){error=value;}
METHOD
}
public class CloudRoutingTests {
 public static void main(String[] args)throws Exception {
  MainActivity app=new MainActivity();String address="https://"+"a".repeat(64)+".cloud.codexbridge.invalid";
  app.prefs.values.put("cloud-notification-route:"+address,new JSONObject().put("profile","account-a").put("binding","binding-a").put("name","Computer A").toString());
  if(!app.openCloudNotification(address,"thread","desktop:claude")||!"account-a|binding-a|Computer A|thread|desktop:claude|null".equals(app.cloud.opened))throw new AssertionError("Cold cloud tap must reopen the exact persisted account and binding without an in-memory source");
  if(!app.openCloudNotification(address,null,"local","claude")||!"account-a|binding-a|Computer A|null|local|claude".equals(app.cloud.opened))throw new AssertionError("Agent icon must preserve its provider in the cloud route");
  app.cloud.opened=null;if(app.openCloudNotification("https://direct.invalid","thread","local")||app.cloud.opened!=null)throw new AssertionError("Direct notifications must retain their existing router");
  app.prefs.values.put("cloud-notification-route:"+address,"invalid");app.openCloudNotification(address,"thread","local");if(app.cloud.opened!=null||app.error==null)throw new AssertionError("Corrupt cloud routes cannot invent a binding");
  System.out.println("PASS Android cold cloud notification account/binding routing and direct-route isolation");
 }
}
'''
android = (ROOT / 'mobile/android/src/io/github/try2love/codexbridge/MainActivity.java').read_text()
android_methods = "\n".join(method(android, signature) for signature in (
    ' boolean openCloudNotification(String address,String thread,String host){',
    ' boolean openCloudNotification(String address,String thread,String host,String provider){',
))
(WORK / 'CloudRoutingTests.java').write_text(java.replace('METHOD', android_methods))
jar = Path(os.environ.get('BRIDGE_MOBILE_JSON_JAR', ROOT / '.tmp/mobile-tools/json-20240303.jar'))
if not jar.is_file():
    raise SystemExit('Set BRIDGE_MOBILE_JSON_JAR to the existing pinned org.json test fixture.')
assert hashlib.sha256(jar.read_bytes()).hexdigest() == '3cf6cd6892e32e2b4c1c39e0f52f5248a2f5b37646fdfbb79a66b46b618414ed'
jdk = Path(os.environ['JAVA_HOME'])
subprocess.run([str(jdk / 'bin/javac'), '-encoding', 'UTF-8', '-cp', str(jar), '-d', str(WORK), str(WORK / 'CloudRoutingTests.java')], check=True)
subprocess.run([str(jdk / 'bin/java'), '-cp', str(WORK) + os.pathsep + str(jar), 'io.github.try2love.codexbridge.CloudRoutingTests'], check=True)

swift = r'''
import Foundation
enum MobileStrings {static func text(_ value:String)->String {value}}
final class Controller {
 var cloudArchives:[String:[String:String]]=[:],saved:[String]=[]
 var opened:String?,direct:String?,error:String?
 func openCloud(_ profile:String,_ binding:String,_ name:String,thread:String?,host:String){opened=[profile,binding,name,thread ?? "",host].joined(separator:"|")}
 func info(_ value:String){error=value}
 func connect(_ target:URL,address:String,userInitiated:Bool=false){direct=address}
 func openSaved(_ address:String){direct=address}
 METHOD
}
let c=Controller(),address="https://"+String(repeating:"a",count:64)+".cloud.codexbridge.invalid"
c.cloudArchives[address]=["profile":"account-a","binding":"binding-a","name":"Computer A"]
c.openNotification(address,thread:"thread",host:"desktop:claude")
precondition(c.opened=="account-a|binding-a|Computer A|thread|desktop:claude","Cold cloud tap must use the persisted route without an active CloudConnection")
c.opened=nil;c.saved=["https://direct.invalid"];c.openNotification(c.saved[0],thread:nil,host:"local")
precondition(c.opened==nil && c.direct==c.saved[0],"Direct routes remain independent")
c.cloudArchives.removeAll();c.direct=nil;c.openNotification(address,thread:"thread",host:"local")
precondition(c.opened==nil && c.direct==nil && c.error != nil,"A missing cloud route cannot invent authority")
print("PASS iOS cold cloud notification account/binding routing and direct-route isolation")
'''
ios = (ROOT / 'mobile/ios/BridgePreview/App.swift').read_text()
(WORK / 'main.swift').write_text(swift.replace('METHOD', method(ios, '    func openNotification(')))
subprocess.run(['xcrun', 'swiftc', '-module-cache-path', str(WORK / 'cache'), str(ROOT / 'mobile/ios/BridgePreview/GatewayURL.swift'), str(WORK / 'main.swift'), '-o', str(WORK / 'ios-routing')], check=True)
subprocess.run([str(WORK / 'ios-routing')], check=True)
