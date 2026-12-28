#!/usr/bin/env python3
"""Exercise native startup notification logic with isolated OS permission fixtures."""
import os
import sys
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / '.tmp/mobile-notification-permissions'
WORK.mkdir(parents=True, exist_ok=True)


def section(source, start, end):
    return source[source.index(start):source.index(end, source.index(start))]


android = (ROOT / 'mobile/android/src/io/github/try2love/codexbridge/MainActivity.java').read_text(encoding="utf-8")
monitor = (ROOT / 'mobile/android/src/io/github/try2love/codexbridge/TaskNotifications.java').read_text(encoding="utf-8")
service = (ROOT / 'mobile/android/src/io/github/try2love/codexbridge/MonitorService.java').read_text(encoding="utf-8")
startup = section(service, '  static boolean startBackground(', '  private final CloudNetworkRecovery').replace('SharedPreferences ', 'Prefs ')
assert 'root.post(this::requestStartupNotifications)' in android
methods = section(android, ' void toggleBackgroundNotifications()', ' void testNotification()')
methods = methods.replace('SharedPreferences.Editor edit', 'Prefs edit')
methods += next(line for line in android.splitlines() if 'public void onRequestPermissionsResult(' in line)
channel = section(monitor, ' static void createChannel(', '\n}')
channel = channel.replace('android.media.AudioAttributes', 'AudioAttributes').replace('android.provider.Settings', 'Settings')
java = r'''
import java.util.*;
class Intent {Intent(Context context,Class<?> service){}}
class Context {
 static final String NOTIFICATION_SERVICE="notifications";NotificationManager manager=new NotificationManager();Object getSystemService(String name){return manager;}
 Prefs prefs=new Prefs();Prefs getSharedPreferences(String name,int mode){return prefs;}
 void startForegroundService(Intent intent){MonitorService.starts++;if(!MonitorService.succeeds)throw new IllegalStateException();}
}
class Activity extends Context {public void onRequestPermissionsResult(int code,String[] names,int[] results){}}
class Manifest {static class permission {static final String POST_NOTIFICATIONS="notifications";}}
class PackageManager {static final int PERMISSION_GRANTED=0;}
class Build {static class VERSION {static int SDK_INT=35;}}
class Settings {static class System {static final String DEFAULT_NOTIFICATION_URI="default-sound";}}
class AudioAttributes {static final int USAGE_NOTIFICATION=5,CONTENT_TYPE_SONIFICATION=4;int usage,type;static class Builder {AudioAttributes v=new AudioAttributes();Builder setUsage(int n){v.usage=n;return this;}Builder setContentType(int n){v.type=n;return this;}AudioAttributes build(){return v;}}}
class NotificationChannel {String id,sound;int importance;AudioAttributes audio;NotificationChannel(String i,String name,int level){id=i;importance=level;}void setSound(String uri,AudioAttributes attrs){sound=uri;audio=attrs;}}
class NotificationManager {static final int IMPORTANCE_HIGH=4;boolean enabled=true;int creates;Map<String,NotificationChannel> channels=new HashMap<>();boolean areNotificationsEnabled(){return enabled;}NotificationChannel getNotificationChannel(String id){return channels.get(id);}void createNotificationChannel(NotificationChannel value){creates++;channels.put(value.id,value);}}
class MobileStrings {static String text(Context c,String s){return s;}}
class AppUpdateNotifications {static final String ENABLED="appUpdateNotifications";}
class Prefs {Map<String,Boolean> values=new HashMap<>();boolean contains(String k){return values.containsKey(k);}boolean getBoolean(String k,boolean d){return values.getOrDefault(k,d);}Prefs edit(){return this;}Prefs putBoolean(String k,boolean v){values.put(k,v);return this;}void apply(){}}
class TaskNotifications extends Context { CHANNEL }
class MonitorService {static int starts,refreshes;static boolean succeeds=true;static void refresh(){refreshes++;} STARTUP }
class MainActivity extends Activity {
 Object cloudScanner;void launchCloudScanner(){}
 int permission=-1,requests,code,monitors,other;List<String> messages=new ArrayList<>();
 int checkSelfPermission(String p){return permission;}
 void requestPermissions(String[] p,int c){requests++;code=c;}
 String L(String v){return v;}void message(String v){messages.add(v);}void monitor(){monitors++;}void enableNativePush(){other++;}void scan(){other++;}void testNotification(){other++;}
 METHODS
}
public class NotificationPermissions {
 static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
 public static void main(String[] args){
  MainActivity fresh=new MainActivity();fresh.requestStartupNotifications();check(fresh.requests==1&&fresh.code==25,"first launch requests OS permission");check(!fresh.prefs.getBoolean("alerts",true),"wait for permission");fresh.requestStartupNotifications();check(fresh.requests==1,"no duplicate pending request");
  NotificationChannel c=fresh.manager.getNotificationChannel("foreground-tasks");check(c.importance==4&&"default-sound".equals(c.sound)&&c.audio.usage==5,"heads-up and notification sound defaults");c.importance=0;c.sound=null;fresh.requestStartupNotifications();check(fresh.manager.creates==1&&c.importance==0&&c.sound==null,"respect muted existing channel");
  fresh.onRequestPermissionsResult(25,new String[]{"notifications"},new int[]{0});check(fresh.prefs.getBoolean("alerts",false)&&fresh.monitors==1,"enable after grant");fresh.toggleNotifications();fresh.requestStartupNotifications();check(!fresh.prefs.getBoolean("alerts",true)&&fresh.requests==1,"explicit off survives restart");
  for(int[] result:new int[][]{new int[]{-1},new int[]{}}){MainActivity denied=new MainActivity();denied.requestStartupNotifications();denied.onRequestPermissionsResult(25,new String[]{"notifications"},result);denied.requestStartupNotifications();check(!denied.prefs.getBoolean("alerts",true)&&denied.requests==1&&denied.messages.isEmpty(),"deny or dismiss quietly without repeat");}
  for(boolean value:new boolean[]{false,true}){MainActivity saved=new MainActivity();saved.prefs.putBoolean("alerts",value);saved.requestStartupNotifications();check(saved.requests==0&&saved.prefs.getBoolean("alerts",!value)==value,"preserve existing preference");}
  MainActivity granted=new MainActivity();granted.permission=0;granted.requestStartupNotifications();check(granted.requests==0&&granted.prefs.getBoolean("alerts",false),"already authorized upgrade enables alerts");
  Build.VERSION.SDK_INT=32;MainActivity old=new MainActivity();old.requestStartupNotifications();check(old.requests==0&&old.prefs.getBoolean("alerts",false),"old Android enables without runtime prompt");MainActivity blocked=new MainActivity();blocked.manager.enabled=false;blocked.requestStartupNotifications();check(!blocked.prefs.getBoolean("alerts",true),"respect system block on old Android");
  Build.VERSION.SDK_INT=35;MainActivity manual=new MainActivity();manual.onRequestPermissionsResult(22,new String[]{"notifications"},new int[]{-1});check(manual.messages.get(0).equals("请在系统设置中允许通知。"),"notification denial must not show camera copy");
  MonitorService.starts=0;MonitorService.refreshes=0;MainActivity background=new MainActivity();background.permission=0;background.toggleBackgroundNotifications();check(background.prefs.getBoolean("backgroundNotifications",false)&&!background.prefs.getBoolean("alerts",false)&&MonitorService.starts==1,"background enabled manually without changing task alert choice");background.toggleBackgroundNotifications();check(!background.prefs.getBoolean("backgroundNotifications",true)&&MonitorService.refreshes==1,"manual pause refreshes service");
  MainActivity independent=new MainActivity();independent.prefs.putBoolean("alerts",true).putBoolean("backgroundNotifications",true);independent.toggleNotifications();check(independent.prefs.getBoolean("backgroundNotifications",false),"update reception survives task alerts off");independent.prefs.putBoolean("appUpdateNotifications",false).putBoolean("alerts",true);independent.toggleNotifications();check(!independent.prefs.getBoolean("backgroundNotifications",true),"no background when all alert types are off");
  MainActivity permission=new MainActivity();permission.toggleBackgroundNotifications();check(permission.code==26&&!permission.prefs.getBoolean("backgroundNotifications",false),"background waits for explicit permission");permission.permission=0;permission.onRequestPermissionsResult(26,new String[]{"notifications"},new int[]{0});check(permission.prefs.getBoolean("backgroundNotifications",false),"permission grant starts background");
  MonitorService.starts=0;MainActivity resumed=new MainActivity();
  resumed.prefs.putBoolean("alerts",true).putBoolean("backgroundNotifications",true).putBoolean("appUpdateNotifications",false);
  resumed.manager.enabled=false;check(MonitorService.startBackground(resumed)&&MonitorService.starts==0,"revoked permission must not start a service that cannot promote");
  check(resumed.prefs.getBoolean("backgroundNotifications",false)&&resumed.requests==0,"revocation preserves the user choice without prompting");
  resumed.manager.enabled=true;check(MonitorService.startBackground(resumed)&&MonitorService.starts==1,"restored permission resumes task alerts");
  resumed.prefs.putBoolean("alerts",false);check(MonitorService.startBackground(resumed)&&MonitorService.starts==1,"no launch with both notification types disabled");
  resumed.prefs.putBoolean("appUpdateNotifications",true);check(MonitorService.startBackground(resumed)&&MonitorService.starts==2,"update-only monitoring still starts");
  resumed.prefs.putBoolean("backgroundNotifications",false);check(MonitorService.startBackground(resumed)&&MonitorService.starts==2,"manual pause still blocks startup");
  MonitorService.succeeds=false;MainActivity failed=new MainActivity();failed.permission=0;failed.toggleBackgroundNotifications();check(!failed.prefs.getBoolean("backgroundNotifications",true)&&failed.messages.size()==1,"failed launch rolls back preference and explains recovery");
  System.out.println("PASS Android startup grant/deny/dismiss, upgrade, stored settings, channel sound and mute preservation");
 }
}
'''.replace('CHANNEL', channel).replace('METHODS', methods).replace('STARTUP', startup)
(WORK / 'NotificationPermissions.java').write_text(java, encoding="utf-8")
jdk = Path(os.environ['JAVA_HOME']) if os.environ.get('JAVA_HOME') else next((ROOT/'.tmp/mobile-tools/jdk').glob('*/Contents/Home'))
subprocess.run([str(jdk/'bin/javac'), '-encoding', 'UTF-8', '-d', str(WORK), str(WORK/'NotificationPermissions.java')], check=True)
subprocess.run([str(jdk/'bin/java'), '-cp', str(WORK), 'NotificationPermissions'], check=True)

if '--android-only' in sys.argv:
    raise SystemExit(0)

ios = (ROOT / 'mobile/ios/BridgePreview/App.swift').read_text(encoding="utf-8")
assert 'requestStartupNotifications()' in section(ios, '    override func viewDidAppear(', '    override func viewDidLayoutSubviews()')
assert 'completion([.banner, .sound])' in ios and 'content.sound = .default' in ios
methods = section(ios, '    private func requestStartupNotifications()', '    private func currentTask(').replace('private func', 'func')
swift = r'''
import Foundation
final class MemoryDefaults {var values:[String:Bool]=[:];func object(forKey k:String)->Any? {values[k]};func bool(forKey k:String)->Bool {values[k] ?? false};func set(_ value:Bool,forKey k:String){values[k]=value}}
enum MobileStrings {static func text(_ value:String)->String {value}}
enum Option:Hashable {case alert,sound,badge}
final class UNUserNotificationCenter {
 static let instance=UNUserNotificationCenter();static func current()->UNUserNotificationCenter {instance}
 var requests=0;var options:[Option]=[];var callback:((Bool,Error?)->Void)?
 func requestAuthorization(options:[Option],completionHandler:@escaping (Bool,Error?)->Void){requests+=1;self.options=options;callback=completionHandler}
 func complete(_ allowed:Bool){let saved=callback;callback=nil;saved?(allowed,nil);RunLoop.current.run(until:Date().addingTimeInterval(0.02))}
}
final class BridgeController {
 let defaults=MemoryDefaults();var foregroundBaselines=Set<String>();var synced=0;var messages:[String]=[]
 var subscribed=false
 func cancelSync(){subscribed=false}
 func sync(){if !subscribed {subscribed=true;synced+=1}}
 func info(_ value:String){messages.append(value)}
 METHODS
}
func check(_ value:Bool,_ message:String){precondition(value,message)}
let center=UNUserNotificationCenter.current(),fresh=BridgeController()
fresh.requestStartupNotifications();check(center.requests==1 && Set(center.options)==Set([.alert,.sound,.badge]),"first launch requests alert, sound and badge")
fresh.requestStartupNotifications();check(center.requests==1,"no duplicate pending request")
center.complete(true);check(fresh.defaults.bool(forKey:"foregroundAlerts") && fresh.synced==1,"grant enables alerts")
fresh.toggleForegroundAlerts();fresh.requestStartupNotifications();check(!fresh.defaults.bool(forKey:"foregroundAlerts") && center.requests==1,"explicit off survives relaunch")
let denied=BridgeController();denied.requestStartupNotifications();center.complete(false);let before=center.requests;denied.requestStartupNotifications();check(center.requests==before && denied.messages.isEmpty && !denied.defaults.bool(forKey:"foregroundAlerts"),"refusal stays quiet and does not repeat")
for enabled in [false,true] {let saved=BridgeController();saved.defaults.set(enabled,forKey:"foregroundAlerts");saved.requestStartupNotifications();check(center.requests==before && saved.defaults.bool(forKey:"foregroundAlerts")==enabled,"preserve existing user choice")}
denied.toggleForegroundAlerts();check(center.requests==before+1,"manual retry still works");center.complete(false);check(denied.messages.count==1,"manual denial gives settings guidance")
fresh.foregroundBaselines.insert("silent-inbox")
fresh.toggleForegroundAlerts();center.complete(true)
check(fresh.synced==2 && fresh.foregroundBaselines.isEmpty,"re-enabling alerts must re-subscribe immediately before the next task event")
print("PASS iOS startup options, grant/refusal, no repeated prompt, stored choices and manual retry")
'''.replace('METHODS', methods)
(WORK/'main.swift').write_text(swift, encoding="utf-8")
subprocess.run(['xcrun', 'swiftc', '-module-cache-path', str(WORK/'swift-cache'), str(WORK/'main.swift'), '-o', str(WORK/'ios-permissions')], check=True)
subprocess.run([str(WORK/'ios-permissions')], check=True)
