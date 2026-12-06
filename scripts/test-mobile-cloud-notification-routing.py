#!/usr/bin/env python3
"""Exercise production cloud notification routing without a live cloud session."""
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
import java.util.*;
import java.util.function.Consumer;
import org.json.*;
class CloudDiagnostics {static void record(String stage,String state,long elapsed){}}
class Prefs {Map<String,String> values=new HashMap<>();String getString(String key,String fallback){return values.getOrDefault(key,fallback);}}
class CloudNotificationSources {static class Source {String profile,binding,name;}static Source get(String address){return null;}}
class CloudComputers {
 String opened;boolean enabled=true;boolean enabled(){return enabled;}
 void open(String profile,String binding,String name,String thread,String host,String provider){opened=profile+"|"+binding+"|"+name+"|"+thread+"|"+host+"|"+provider;}
}
class WebView {
 String url,script;Consumer<String> callback;
 WebView(String url){this.url=url;}String getUrl(){return url;}
 void evaluateJavascript(String script,Consumer<String> callback){this.script=script;this.callback=callback;}
}
class ArtifactDownload {
 interface RequestHeaders {Map<String,String> read(String target)throws java.io.IOException;}
 static boolean accepts(String target,String origin){return false;}
}
class MainActivity {
 CloudComputers cloud=new CloudComputers();Prefs prefs=new Prefs();String error;
 String cloudProfile,cloudBinding,cloudArchiveOrigin,origin,pageOrigin;
 boolean cloudView,pageReady,navigationFailed;Object connectionError;
 CloudDownloadGrant cloudDownloadGrant;WebView web;int generation,documentEpoch,navigationRequest,remembered;
 String L(String value){return value;}void message(String value){error=value;}void rememberConnection(){remembered++;}
METHOD
}
public class CloudRoutingTests {
 static final String ADDRESS="https://"+"a".repeat(64)+".cloud.codexbridge.invalid";
 static MainActivity warm()throws Exception {
  MainActivity app=new MainActivity();
  app.prefs.values.put("cloud-notification-route:"+ADDRESS,new JSONObject().put("profile","account-a").put("binding","binding-a").put("name","Computer A").toString());
  app.cloudProfile="account-a";app.cloudBinding="binding-a";app.cloudArchiveOrigin=ADDRESS;
  app.origin=app.pageOrigin="http://127.0.0.1:41001";
  app.cloudDownloadGrant=new CloudDownloadGrant(app.origin+"/#cmb-cloud="+"b".repeat(32));
  app.cloudView=app.pageReady=true;app.web=new WebView(app.origin+"/#existing~desktop%3Aclaude");
  return app;
 }
 static void tap(MainActivity app,String thread){if(!app.openCloudNotification(ADDRESS,thread,"desktop:claude"))throw new AssertionError("Cloud route was not handled");}
 static void fallback(MainActivity app,String thread){
  if(!("account-a|binding-a|Computer A|"+thread+"|desktop:claude|null").equals(app.cloud.opened))throw new AssertionError("Unavailable page must retain the exact authorized open target");
 }
 public static void main(String[] args)throws Exception {
  MainActivity app=new MainActivity();
  app.prefs.values.put("cloud-notification-route:"+ADDRESS,new JSONObject().put("profile","account-a").put("binding","binding-a").put("name","Computer A").toString());
  tap(app,"thread");fallback(app,"thread");
  if(!app.openCloudNotification(ADDRESS,null,"local","claude")||!"account-a|binding-a|Computer A|null|local|claude".equals(app.cloud.opened))throw new AssertionError("Agent icon must preserve its provider");
  app.cloud.opened=null;if(app.openCloudNotification("https://direct.invalid","thread","local")||app.cloud.opened!=null)throw new AssertionError("Direct notification route changed");
  app.prefs.values.put("cloud-notification-route:"+ADDRESS,"invalid");tap(app,"thread");if(app.cloud.opened!=null||app.error==null)throw new AssertionError("Corrupt route invented a binding");
  app=warm();WebView active=app.web;tap(app,"thread/child");
  if(app.cloud.opened!=null||app.web!=active||active.script==null||!active.script.contains("BridgeOpenChatLink(\"#thread%2Fchild~desktop%3Aclaude\")"))throw new AssertionError("Warm notification must skip native open and keep the live page");
  active.callback.accept("true");if(app.remembered!=1||app.cloud.opened!=null)throw new AssertionError("Accepted route reopened native workbench");
  app=warm();tap(app,"old");Consumer<String> stale=app.web.callback;
  tap(app,"latest");stale.accept("false");stale.accept("true");
  if(app.cloud.opened!=null||app.remembered!=0)throw new AssertionError("Stale notification callback changed navigation");
  app.web.callback.accept("false");fallback(app,"latest");
  for(int change=0;change<12;change++){
   app=warm();tap(app,"old");Consumer<String> callback=app.web.callback;
   switch(change){
    case 0:app.generation++;break;case 1:app.documentEpoch++;break;
    case 2:app.web=new WebView(app.origin+"/");break;case 3:app.cloudBinding="other";break;
    case 4:app.cloudProfile="other";break;case 5:app.cloudArchiveOrigin="other";break;
    case 6:app.cloud.enabled=false;break;case 7:app.pageReady=false;break;
    case 8:app.navigationFailed=true;break;case 9:app.connectionError=new Object();break;
    case 10:app.web.url="https://other.invalid/";break;case 11:app.cloudDownloadGrant=null;break;
   }
   callback.accept("false");callback.accept("true");
   if(app.cloud.opened!=null||app.remembered!=0)throw new AssertionError("Callback crossed page/identity boundary "+change);
  }
  for(int unavailable=0;unavailable<8;unavailable++){
   app=warm();
   switch(unavailable){
    case 0:app.cloudBinding="other";break;case 1:app.cloudProfile="other";break;
    case 2:app.cloudArchiveOrigin="other";break;case 3:app.pageReady=false;break;
    case 4:app.navigationFailed=true;break;case 5:app.connectionError=new Object();break;
    case 6:app.cloudDownloadGrant=null;break;case 7:app.web.url="https://other.invalid/";break;
   }
   tap(app,"fallback");fallback(app,"fallback");if(app.web.callback!=null)throw new AssertionError("Unusable page received a chat route "+unavailable);
  }
  System.out.println("PASS Android cold/warm routes, latest notification, 12 stale callback boundaries and 8 fallback conditions");
 }
}
'''
android = (ROOT / 'mobile/android/src/io/github/try2love/codexbridge/MainActivity.java').read_text()
android_methods = "\n".join(method(android, signature) for signature in (
    ' boolean openCloudNotification(String address,String thread,String host){',
    ' boolean openCloudNotification(String address,String thread,String host,String provider){',
    ' private boolean currentCloudWorkbench(',
    ' private boolean reuseCloudChat(',
))
(WORK / 'CloudRoutingTests.java').write_text(java.replace('METHOD', android_methods))
jar = Path(os.environ.get('BRIDGE_MOBILE_JSON_JAR', ROOT / '.tmp/mobile-tools/json-20240303.jar'))
if not jar.is_file():
    raise SystemExit('Set BRIDGE_MOBILE_JSON_JAR to the existing pinned org.json test fixture.')
assert hashlib.sha256(jar.read_bytes()).hexdigest() == '3cf6cd6892e32e2b4c1c39e0f52f5248a2f5b37646fdfbb79a66b46b618414ed'
jdk = Path(os.environ['JAVA_HOME'])
android_source = ROOT / 'mobile/android/src/io/github/try2love/codexbridge'
subprocess.run([str(jdk / 'bin/javac'), '-encoding', 'UTF-8', '-cp', str(jar), '-d', str(WORK),
                str(android_source / 'GatewayURL.java'), str(android_source / 'CloudDownloadGrant.java'),
                str(WORK / 'CloudRoutingTests.java')], check=True)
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
