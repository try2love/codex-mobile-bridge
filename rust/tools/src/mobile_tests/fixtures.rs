// Literal Java/Swift fixtures migrated from the former scripts/test-mobile-*.py drivers.

pub const JSON_ARRAY_JAVA: &str = r###"package org.json; import java.util.*; public class JSONArray {final List<String> data=new ArrayList<>();public JSONArray put(String s){data.add(s);return this;}public int length(){return data.size();}public String getString(int i){return data.get(i);}public String optString(int i){return data.get(i);}}"###;

pub const JSON_OBJECT_JAVA: &str = r###"package org.json; import java.util.*; public class JSONObject {static final Map<String,JSONObject> wire=new HashMap<>();final Map<String,Object> data=new HashMap<>();public JSONObject(){}public JSONObject(String s){data.putAll(wire.get(s).data);}public JSONObject put(String k,Object v){data.put(k,v);return this;}public String getString(String k){return (String)data.get(k);}public String optString(String k){return optString(k,"");}public String optString(String k,String d){return data.get(k) instanceof String?(String)data.get(k):d;}public int optInt(String k,int d){return data.get(k) instanceof Integer?(Integer)data.get(k):d;}public boolean optBoolean(String k){return Boolean.TRUE.equals(data.get(k));}public JSONObject getJSONObject(String k){return (JSONObject)data.get(k);}public JSONObject optJSONObject(String k){return (JSONObject)data.get(k);}public JSONArray getJSONArray(String k){return (JSONArray)data.get(k);}public JSONArray optJSONArray(String k){return (JSONArray)data.get(k);}public int length(){return data.size();}public String toString(){String id="fixture-"+UUID.randomUUID();wire.put(id,this);return id;}}"###;

pub const CHANNEL_BINDING_CONTEXT_JAVA: &str =
    r###"package android.content; public class Context {}"###;

pub const CHANNEL_BINDING_SHARED_PREFERENCES_JAVA: &str = r###"package android.content; import java.util.*; public interface SharedPreferences {String getString(String k,String d);Set<String> getStringSet(String k,Set<String> d);Map<String,?> getAll();}"###;

pub const CHANNEL_BINDING_DEVICE_BINDING_JAVA: &str = r###"package io.github.try2love.codexbridge;import android.content.Context;final class DeviceBinding {static Credential root;static final java.util.Map<String,Credential> aliases=new java.util.HashMap<>();static final class Credential{final String name,token;Credential(String n,String t){name=n;token=t;}}static Credential load(Context c,String key){return key.endsWith(".route.invalid")?root:aliases.get(key);}static boolean name(String n){return n.matches("codex_mobile_session_[a-f0-9]{24}");}}"###;

pub const CHANNEL_BINDING_EVENT_CLIENT_JAVA: &str = r###"package io.github.try2love.codexbridge;final class EventClient{static final String USER_AGENT="BridgeMobile/fixture";}"###;

pub const CHANNEL_BINDING_TESTS_JAVA: &str = r###"package io.github.try2love.codexbridge;
import java.net.*;import java.io.*;import java.nio.charset.StandardCharsets;import java.util.*;import android.content.*;import org.json.*;
public class ChannelBindingTests {
 static final String NAME="codex_mobile_session_"+"1".repeat(24),ID="a".repeat(32),ADDRESS="https://same.example",OTHER="http://192.168.1.1:8788",ROOT="r".repeat(64),NEW="n".repeat(64);
 static final Set<String> active=new HashSet<>();static boolean forged;static int calls;
 static class Prefs implements SharedPreferences {final Map<String,String> values=new HashMap<>();public String getString(String k,String d){return values.getOrDefault(k,d);}public Set<String> getStringSet(String k,Set<String> d){return d;}public Map<String,?> getAll(){return values;}}
 static void check(boolean ok,String msg){if(!ok)throw new AssertionError(msg);}
 static class Reply extends HttpURLConnection {
  byte[] body;Reply(URL u){super(u);}public void connect(){}public void disconnect(){}public boolean usingProxy(){return false;}
  public int getResponseCode()throws IOException{
   calls++;check(getRequestProperty("Cookie")==null&&!getInstanceFollowRedirects(),"proofs carry no credentials or redirects");
   Map<String,String> q=new HashMap<>();for(String pair:url.getQuery().split("&")){String[] v=pair.split("=");q.put(v[0],v[1]);}
   try {String found=null;for(String s:active)if(ConnectionDiscovery.hash(ConnectionDiscovery.hash(s)).equals(q.get("id")))found=s;
    if(found==null)return 403;String target=url.getProtocol()+"://"+url.getAuthority();
    body=new JSONObject().put("deviceId",forged?"b".repeat(32):ID).put("proof",GatewayChannels.sign(ConnectionDiscovery.hash(found),ID+"\n"+target+"\n"+q.get("challenge"))).toString().getBytes(StandardCharsets.UTF_8);return 200;
   }catch(Exception e){throw new IOException(e);}
  }
  public long getContentLengthLong(){return body==null?0:body.length;}public InputStream getInputStream(){return new ByteArrayInputStream(body);}
 }
 public static void main(String[] args)throws Exception {
  URL.setURLStreamHandlerFactory(p->new URLStreamHandler(){protected URLConnection openConnection(URL u){return new Reply(u);}});
  Context context=new Context();Prefs prefs=new Prefs();prefs.values.put("channel-anchor:"+ID,ADDRESS);
  JSONObject descriptor=new JSONObject().put("deviceId",ID).put("endpoints",new JSONArray().put(ADDRESS).put(OTHER));
  prefs.values.put("channels:"+ADDRESS,descriptor.toString());
  DeviceBinding.root=new DeviceBinding.Credential(NAME,ROOT);active.add(NEW);
  GatewayChannels.Enrollment fresh=GatewayChannels.enroll(context,prefs,OTHER,descriptor,NAME,NEW);
  check(fresh!=null,"fresh trusted login must replace a revoked root using proof of the fresh binding");
  check(fresh.root.token.equals(NEW)&&fresh.previous.token.equals(ROOT)&&fresh.descriptor.getString("anchor").equals(OTHER),"replacement carries the fresh root and anchor without mutating the vault before UI identity guards");
  String old=OTHER.replace("https://","http://");
  Prefs upgrade=new Prefs();
  upgrade.values.put("channel-anchor:"+ID,old);
  upgrade.values.put("channels:"+old,new JSONObject().put("deviceId",ID).put("endpoints",new JSONArray().put(old).put(ADDRESS)).toString());
  GatewayChannels.Enrollment migrated=GatewayChannels.enroll(context,upgrade,OTHER,descriptor,NAME,NEW);
  check(migrated!=null&&migrated.descriptor.getString("anchor").equals(OTHER)&&GatewayChannels.endpoints(migrated.descriptor).contains(ADDRESS),"verified HTTPS re-pair restores the public channel after a LAN upgrade");
  int before=calls;
  String different=OTHER.replace("8788","8787");
  JSONObject foreign=new JSONObject().put("deviceId",ID).put("endpoints",new JSONArray().put(different));
  check(GatewayChannels.enroll(context,upgrade,different,foreign,NAME,NEW)==null&&calls==before,"a different port cannot claim the saved computer");
  forged=true;
  check(GatewayChannels.enroll(context,upgrade,OTHER,descriptor,NAME,NEW)==null,"LAN migration still requires the new root proof");
  forged=false;
  int count=calls;String derived=GatewayChannels.token(ROOT,ADDRESS,OTHER);
  GatewayChannels.Enrollment retained=GatewayChannels.enroll(context,prefs,OTHER,descriptor,NAME,derived);
  check(retained.root.token.equals(ROOT)&&retained.descriptor.getString("anchor").equals(ADDRESS)&&calls==count,"a matching derived route keeps its proven root and anchor without another request");
  JSONObject outsider=new JSONObject().put("deviceId",ID).put("endpoints",new JSONArray().put("https://unrelated.example"));
  count=calls;check(GatewayChannels.enroll(context,prefs,"https://unrelated.example",outsider,NAME,NEW)==null&&calls==count,"a new origin cannot replace another computer by self-reporting its identity");
  forged=true;check(GatewayChannels.enroll(context,prefs,OTHER,descriptor,NAME,NEW)==null,"wrong identity cannot rebind");forged=false;
  active.clear();check(GatewayChannels.enroll(context,prefs,OTHER,descriptor,NAME,NEW)==null,"revoked new login cannot rebind");
  active.add(ROOT);check(GatewayChannels.enroll(context,prefs,OTHER,descriptor,NAME,"cmbroute1_"+"0".repeat(64))==null,"unrelated derived credential cannot become root");
  DeviceBinding.root=null;check(GatewayChannels.enroll(context,prefs,OTHER,descriptor,NAME,"cmbroute1_"+"0".repeat(64))==null,"a derived credential alone cannot bootstrap routes");
  prefs.values.remove("channels:"+ADDRESS);
  DeviceBinding.aliases.put(ADDRESS,new DeviceBinding.Credential(NAME,NEW));
  check(GatewayChannels.identity(context,prefs,ADDRESS).equals(ConnectionDiscovery.hash(NAME).substring(0,32)),"legacy saved aliases recover the authenticated instance identity");
  DeviceBinding.aliases.put(OTHER,new DeviceBinding.Credential("codex_mobile_session_"+"2".repeat(24),NEW));
  check(!GatewayChannels.identity(context,prefs,ADDRESS).equals(GatewayChannels.identity(context,prefs,OTHER)),"another gateway namespace cannot merge even on the same computer");
  DeviceBinding.aliases.put(OTHER,new DeviceBinding.Credential("codex_mobile_session",NEW));
  check(GatewayChannels.identity(context,prefs,OTHER).isEmpty(),"unscoped legacy names cannot establish identity");
  prefs.values.put("channels:"+OTHER,descriptor.toString());
  check(GatewayChannels.identity(context,prefs,OTHER).equals(ID),"a proven descriptor remains the authoritative identity");
  System.out.println("Native route binding: renewed login, revoked root, wrong identity, revoked fresh login and unrelated derived token passed");
 }
}"###;

pub const CLOUD_DIAGNOSTICS_CONTEXT_JAVA: &str = r###"package android.content; public class Context {public static final String CLIPBOARD_SERVICE="clipboard",POWER_SERVICE="power"; public String getPackageName(){return "bridge.reviewtest";} public Object getSystemService(String name){return name.equals(POWER_SERVICE)?new android.os.PowerManager():new ClipboardManager();}}"###;

pub const CLOUD_DIAGNOSTICS_CLIP_DATA_JAVA: &str = r###"package android.content; public class ClipData {public final String text; private ClipData(String value){text=value;} public static ClipData newPlainText(String label,CharSequence value){return new ClipData(value.toString());}}"###;

pub const CLOUD_DIAGNOSTICS_CLIPBOARD_MANAGER_JAVA: &str = r###"package android.content; public class ClipboardManager {public static String text; public void setPrimaryClip(ClipData value){text=value.text;}}"###;

pub const CLOUD_DIAGNOSTICS_SYSTEM_CLOCK_JAVA: &str = r###"package android.os; public class SystemClock {public static long elapsedRealtime(){return 12000;}public static long uptimeMillis(){return 10000;}}"###;

pub const CLOUD_DIAGNOSTICS_POWER_MANAGER_JAVA: &str = r###"package android.os; public class PowerManager {public boolean isInteractive(){return false;}public boolean isDeviceIdleMode(){return true;}}"###;

pub const CLOUD_DIAGNOSTICS_MAIN_ACTIVITY_JAVA: &str = r###"package io.github.try2love.codexbridge; class MainActivity extends android.content.Context {String appVersion(){return "2.2.3-preview.fixture";}void message(String text){}}"###;

pub const CLOUD_DIAGNOSTICS_MONITOR_SERVICE_JAVA: &str = r###"package io.github.try2love.codexbridge; class MonitorService {static boolean visible=false;}"###;

pub const CLOUD_DIAGNOSTICS_CLOUD_NATIVE_JAVA: &str = r###"package io.github.try2love.codexbridge; class CloudNative {static String value="[]";static String diagnostics(){return value;}}"###;

pub const CLOUD_ROUTING_TESTS_JAVA: &str = r###"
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
"###;

pub const CLOUD_ROUTING_SWIFT: &str = r###"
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
"###;

pub const CLOUD_RECOVERY_TESTS_JAVA: &str = r###"package io.github.try2love.codexbridge;
public class CloudRecoveryTests {
 static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
 public static void main(String[] args){
  CloudNetworkRecovery n=new CloudNetworkRecovery();
  n.available("wifi-a");n.capabilities("wifi-a",true);
  check(!n.consume(),"Initial callback must not reset a connection opened on this network");
  check(!n.available("wifi-a"),"Duplicate availability");check(!n.consume(),"Duplicate dispatch");
  n.available("5g");n.capabilities("5g",true);check(n.consume(),"Wi-Fi to 5G must recover");
  check(!n.lost("wifi-a"),"Late loss cannot retire the new default");check(!n.consume(),"Stale loss must not reconnect");
  n.available("wifi-a");n.capabilities("wifi-a",true);check(n.consume(),"5G to Wi-Fi must recover");
  n.available("wifi-b");n.capabilities("wifi-b",true);check(n.consume(),"Wi-Fi to different Wi-Fi must recover");
  n.available("5g");n.available("wifi-c");n.capabilities("wifi-c",true);check(n.consume(),"Burst changes coalesce to the final network");check(!n.consume(),"Only one recovery per burst");
  n.lost("wifi-c");check(!n.consume(),"No connection attempt while offline");
  n.available("wifi-c");n.capabilities("wifi-c",true);check(n.consume(),"Same network returning after loss must recover");
  n.capabilities("wifi-c",false);check(!n.consume(),"Validation loss is not a new network");
  n.capabilities("wifi-c",true);check(n.consume(),"Restored Internet validation clears failed connection backoff");
  check(!n.capabilities("wifi-c",true),"Repeated capabilities do not reconnect");
  n.capabilities("wifi-c",true,5);check(n.consume(),"VPN transport baseline changes must recover");
  n.capabilities("wifi-c",true,6);check(n.consume(),"Same VPN network ID moving from Wi-Fi to cellular must recover");
  check(!n.capabilities("wifi-c",true,6),"Unchanged transport capabilities cannot cause reconnect churn");
  System.out.println("PASS Android Wi-Fi/5G/default-network recovery, burst coalescing and stale callbacks");
 }
}"###;

pub const COMPUTER_ORDER_TESTS_JAVA: &str = r###"import java.util.*;

class JSONObject {
    final String deviceId;
    JSONObject(String deviceId) { this.deviceId = deviceId; }
    String optString(String key) { return deviceId; }
}
class GatewayChannels {
    static final Map<String, JSONObject> records = new HashMap<>();
    static JSONObject record(Object prefs, String address) { return records.get(address); }
}
class DshMobileStore {
    static List<String> ids(Object owner) { return Arrays.asList("old", "new"); }
}
class View {
    final String tag;
    View(String tag) { this.tag = tag; }
    Object getTag() { return tag; }
}
class Rows {
    final List<View> children = new ArrayList<>();
    int getChildCount() { return children.size(); }
    View getChildAt(int index) { return children.get(index); }
    void removeAllViews() { children.clear(); }
}
class ComputerOrderTests {
    static class Prefs {
        final Map<String, Long> values = new HashMap<>();
        long getLong(String key, long fallback) { return values.getOrDefault(key, fallback); }
        Prefs edit() { return this; }
        Prefs putLong(String key, long value) { values.put(key, value); return this; }
        void apply() {}
    }
    final Prefs prefs = new Prefs();
    final Rows homeComputers = new Rows();
    boolean userConnectionRequested;
    Set<String> saved() {
        return new LinkedHashSet<>(Arrays.asList("https://gateway-a", "https://gateway-b"));
    }
    void add(View card, Rows rows, int spacing) { rows.children.add(card); }
    METHODS

    void expectDirect(String... expected) {
        if (!recentComputers().equals(Arrays.asList(expected)))
            throw new AssertionError("Direct/DSH order: " + recentComputers());
    }
    void expectHome(String... expected) {
        List<String> actual = new ArrayList<>();
        for (View view : homeComputers.children) actual.add(view.tag);
        if (!actual.equals(Arrays.asList(expected))) throw new AssertionError("Home order: " + actual);
    }
    public static void main(String[] args) {
        ComputerOrderTests t = new ComputerOrderTests();
        String cloud = "https://" + "a".repeat(64) + ".cloud.codexbridge.invalid";
        t.prefs.values.put("last-opened:https://gateway-a", 100L);
        t.prefs.values.put("last-opened:https://gateway-b", 200L);
        t.prefs.values.put("last-opened:dsh:new", 300L);
        t.expectDirect("dsh:new", "https://gateway-b", "https://gateway-a", "dsh:old");

        for (String address : t.recentComputers()) t.homeComputers.children.add(new View(address));
        t.homeComputers.children.add(new View(cloud));
        t.prefs.values.put("recent-connected:" + cloud, 250L);
        t.sortHomeComputers();
        t.expectHome("dsh:new", cloud, "https://gateway-b", "https://gateway-a", "dsh:old");

        GatewayChannels.records.put("https://gateway-a", new JSONObject("device-a"));
        GatewayChannels.records.put("https://gateway-a-next", new JSONObject("device-a"));
        t.prefs.values.put("recent-connected:device-a", 400L);
        t.sortHomeComputers();
        t.expectHome("https://gateway-a", "dsh:new", cloud, "https://gateway-b", "dsh:old");
        if (t.lastConnected("https://gateway-a-next") != 400)
            throw new AssertionError("Connection-channel identity did not retain recency");
        t.prefs.values.put("recent-connected:https://gateway-a", 450L);
        if (t.lastConnected("https://gateway-a") != 450)
            throw new AssertionError("Enrollment hid a newer address connection behind an older device record");
        t.prefs.values.remove("recent-connected:https://gateway-a");

        t.requestConnection(false);
        t.rememberSuccessfulConnection(cloud);
        if (t.lastConnected(cloud) != 250) throw new AssertionError("Background work changed recency");
        t.requestConnection(true);
        t.rememberSuccessfulConnection(cloud);
        long connected = t.lastConnected(cloud);
        if (connected <= 400) throw new AssertionError("Successful user connection was not recorded");
        t.sortHomeComputers();
        t.expectHome(cloud, "https://gateway-a", "dsh:new", "https://gateway-b", "dsh:old");
        t.rememberSuccessfulConnection("https://gateway-b");
        if (t.lastConnected("https://gateway-b") != 200)
            throw new AssertionError("A consumed connection intent was reused");

        t.prefs.values.put("recent-connected:device-a", connected);
        t.sortHomeComputers();
        t.expectHome(cloud, "https://gateway-a", "dsh:new", "https://gateway-b", "dsh:old");
        if (t.saved().size() != 2) throw new AssertionError("Cloud/DSH entered direct-gateway storage");
        System.out.println("Android: mixed home order, legacy recency, stable device identity, user intent and ties passed");
    }
}
"###;

pub const COMPUTER_ORDER_SWIFT: &str = r###"import Foundation

enum DshMobileStore { static var ids = ["old", "new"] }
struct CloudConnection { ARCHIVE_HELPER }
final class Defaults {
    var values: [String: Double] = [:]
    func object(forKey key: String) -> Any? { values[key] }
    func double(forKey key: String) -> Double { values[key] ?? 0 }
    func set(_ value: Double, forKey key: String) { values[key] = value }
}
final class ComputerOrderTests {
    var saved = ["https://gateway-a", "https://gateway-b"]
    let defaults: Defaults
    var pageReady = true
    var cloudLastDirectory: [String: Any]?
    var hideUnpairedCloudDevices = true
    var records: [String: [String: Any]] = [:]
    init(_ defaults: Defaults) { self.defaults = defaults }
    func channelRecord(_ address: String) -> [String: Any]? { records[address] }
    HELPERS
}

let defaults = Defaults()
let t = ComputerOrderTests(defaults)
let cloud = "https://" + String(repeating: "a", count: 64) + ".cloud.codexbridge.invalid"
let disabled = "https://" + String(repeating: "b", count: 64) + ".cloud.codexbridge.invalid"
let pending = "https://" + String(repeating: "c", count: 64) + ".cloud.codexbridge.invalid"
let revoked = "https://" + String(repeating: "d", count: 64) + ".cloud.codexbridge.invalid"
defaults.set(0.1, forKey: "last-opened:https://gateway-a")
defaults.set(0.2, forKey: "last-opened:https://gateway-b")
defaults.set(0.3, forKey: "last-opened:dsh:new")
precondition(t.recentComputers == ["dsh:new", "https://gateway-b", "https://gateway-a", "dsh:old"])

t.cloudLastDirectory = ["devices": [
    ["profile": "p", "gateway": ["id": "active"], "status": "active", "archiveOrigin": cloud],
    ["profile": "p", "gateway": ["id": "disabled"], "status": "disabled", "archiveOrigin": disabled],
    ["profile": "p", "gateway": ["id": "pending"], "status": "pending", "archiveOrigin": pending],
    ["profile": "p", "gateway": ["id": "unpaired"], "status": "unpaired"],
    ["profile": "p", "gateway": ["id": "revoked"], "status": "revoked", "archiveOrigin": revoked]
]]
defaults.set(250.0, forKey: "recent-connected:" + cloud)
precondition(t.recentComputers == ["dsh:new", cloud, "https://gateway-b", "https://gateway-a", "dsh:old", disabled])
precondition(t.homeCloudDevices.count == 2)
t.hideUnpairedCloudDevices = false
precondition(t.homeCloudDevices.count == 5)
t.hideUnpairedCloudDevices = true

t.records["https://gateway-a"] = ["deviceId": "device-a"]
t.records["https://gateway-a-next"] = ["deviceId": "device-a"]
defaults.set(400.0, forKey: "recent-connected:device-a")
precondition(t.lastComputerConnection("https://gateway-a-next") == 400)
precondition(t.recentComputers.first == "https://gateway-a")
defaults.set(450.0, forKey: "recent-connected:https://gateway-a")
precondition(t.lastComputerConnection("https://gateway-a") == 450,
             "Enrollment must retain a newer address connection when the stable device record is older")
defaults.values.removeValue(forKey: "recent-connected:https://gateway-a")
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == 250)
t.pendingRecentConnection = cloud
t.recentAuthenticated = true
t.recentDocumentFailed = true
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == 250 && t.pendingRecentConnection == cloud)
t.recentDocumentFailed = false
t.recentAuthenticated = false
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == 250 && t.pendingRecentConnection == cloud)
t.recentAuthenticated = true
t.pageReady = false
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == 250 && t.pendingRecentConnection == cloud)
t.pageReady = true
t.rememberRecentConnection()
let connected = t.lastComputerConnection(cloud)
precondition(connected > 400 && t.pendingRecentConnection == nil)
precondition(t.recentComputers.first == cloud)
t.rememberRecentConnection()
precondition(t.lastComputerConnection(cloud) == connected)
defaults.set(connected, forKey: "recent-connected:device-a")
precondition(t.recentComputers.prefix(2) == ["https://gateway-a", cloud])
precondition(t.saved.count == 2)
print("iOS: mixed home order, pairing filter, legacy units, stable identity, consumed intent and ties passed")
"###;

pub const CONNECTION_ENTRY_HARNESS_PREFIX: &str = r###"
import java.util.*;
import java.util.concurrent.*;
import java.util.function.Consumer;
public class EntryTests {
 final ExecutorService worker=Executors.newSingleThreadExecutor();Future<?> connectionTask;
 final BlockingQueue<Runnable> ui=new LinkedBlockingQueue<>();int generation=1;
 String origin="https://one.example";WebView web=new WebView();Prefs prefs=new Prefs();
 Set<String> saved(){return new HashSet<>(Arrays.asList("https://one.example","https://two.example"));}
 void runOnUiThread(Runnable action){ui.add(action);}
 void drain()throws Exception{worker.submit(()->{}).get(2,TimeUnit.SECONDS);Runnable action;while((action=ui.poll())!=null)action.run();}
 void close(){worker.shutdownNow();}
"###;

pub const CONNECTION_ENTRY_HARNESS_SUFFIX: &str = r###"
 static void check(boolean valid,String message){if(!valid)throw new AssertionError(message);}
 static void reset(){CookieManager.instance.value="cookie=current";CookieManager.instance.sets=0;DeviceBinding.value=new DeviceBinding.Credential("cookie","current");DeviceBinding.gate=null;DeviceBinding.entered=null;DeviceBinding.checks=0;}
 public static void main(String[] args)throws Exception {
  boolean baseline=args.length>0;reset();EntryTests f=new EntryTests();CountDownLatch occupied=new CountDownLatch(1),release=new CountDownLatch(1);
  final CountDownLatch initiallyOccupied=occupied,initialRelease=release;
  try{
   f.worker.execute(()->{initiallyOccupied.countDown();try{initialRelease.await();}catch(InterruptedException ignored){}});check(occupied.await(1,TimeUnit.SECONDS),"fixture worker occupied");
   long began=System.nanoTime();f.loadWithRecovery(f.origin,f.origin+"/",f.web,1);long elapsed=TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-began);
   check(f.web.loads.size()==(baseline?0:1),"matching binding navigation must bypass occupied worker");
   check(DeviceBinding.checks==0,"matching cookie must not run network preflight");
   System.out.println((baseline?"Baseline reproduced: matching-cookie navigation queued behind blocked network worker":"Fixed: matching-cookie navigation proceeded while network worker remained blocked")+"; call elapsed "+elapsed+" ms");
  }finally{release.countDown();f.close();}
  if(baseline)return;
  reset();f=new EntryTests();try{WebView stale=f.web;f.generation++;f.loadWithRecovery(f.origin,f.origin+"/",stale,1);check(stale.loads.isEmpty(),"fast path cannot enter with stale generation");}finally{f.close();}
  reset();f=new EntryTests();try{DeviceBinding.value=null;f.loadWithRecovery(f.origin,f.origin+"/",f.web,1);check(f.web.loads.size()==1,"no backup must navigate directly to live auth");}finally{f.close();}
  reset();f=new EntryTests();try{
   DeviceBinding.value=new DeviceBinding.Credential("cookie","backup");DeviceBinding.gate=new CountDownLatch(1);DeviceBinding.entered=new CountDownLatch(1);
   WebView stale=f.web;f.loadWithRecovery(f.origin,f.origin+"/",stale,1);check(DeviceBinding.entered.await(1,TimeUnit.SECONDS),"verification started");
   f.generation++;f.origin="https://two.example";f.web=new WebView();DeviceBinding.gate.countDown();f.drain();
   check(stale.loads.isEmpty()&&f.web.loads.isEmpty()&&CookieManager.instance.sets==0,"late verification must not load or restore across computer identity");
  }finally{DeviceBinding.gate.countDown();f.close();}
  reset();f=new EntryTests();try{
   DeviceBinding.value=new DeviceBinding.Credential("cookie","backup");f.loadWithRecovery(f.origin,f.origin+"/",f.web,1);f.drain();
   check(f.web.loads.size()==1&&CookieManager.instance.value.equals("cookie=backup")&&CookieManager.instance.sets==1,"verified backup restores once");
  }finally{f.close();}
  reset();f=new EntryTests();occupied=new CountDownLatch(1);release=new CountDownLatch(1);final CountDownLatch ready=occupied,unlock=release;
  try{
   f.worker.execute(()->{ready.countDown();try{unlock.await();}catch(InterruptedException ignored){}});check(occupied.await(1,TimeUnit.SECONDS),"fixture queue occupied");
   DeviceBinding.value=new DeviceBinding.Credential("cookie","backup");f.loadWithRecovery(f.origin,f.origin+"/",f.web,1);Future<?> pending=f.connectionTask;
   CookieManager.instance.value="cookie=backup";f.loadWithRecovery(f.origin,f.origin+"/",f.web,1);
   check(pending.isCancelled(),"direct reentry cancels obsolete queued verification");release.countDown();f.drain();check(DeviceBinding.checks==0&&f.web.loads.size()==1,"cancelled recovery cannot verify or replay navigation");
  }finally{release.countDown();f.close();}
  System.out.println("Android entry: matching/no-backup fast paths, stale identity rejection, verified restore, queued cancellation passed");
 }
}
class WebView{final List<String> loads=new ArrayList<>();void loadUrl(String url){loads.add(url);}}
class CookieManager{
 static final CookieManager instance=new CookieManager();String value;int sets;static CookieManager getInstance(){return instance;}
 String getCookie(String url){return value;}void setCookie(String url,String header){value=header.split(";",2)[0];sets++;}
 void setCookie(String url,String header,Consumer<Boolean> callback){setCookie(url,header);callback.accept(true);}void flush(){}
}
class DeviceBinding{
 static Credential value;static CountDownLatch gate,entered;static int checks;
 static class Credential{final String name,token;Credential(String n,String t){name=n;token=t;}String cookie(){return name+"="+token;}}
 static Credential load(Object context,String address){return value;}static void clear(Object c,String address){value=null;}
 static Boolean verify(String address,Credential credential){checks++;if(entered!=null)entered.countDown();if(gate!=null)try{gate.await(1,TimeUnit.SECONDS);}catch(InterruptedException interrupted){Thread.currentThread().interrupt();return null;}return credential.token.equals("backup");}
}
class EventClient{static String sessionCookie(String cookie,String address){return cookie==null?"":cookie;}static void setName(String a,String n){}}
class GatewayURL{static String cookiePath(String address){return "/";}}
class MonitorService{static void bindingsChanged(){}}
class Prefs{Prefs edit(){return this;}Prefs putString(String k,String v){return this;}void apply(){}}
"###;

pub const DISCOVERY_JSON_OBJECT_JAVA: &str = r###"package org.json; import java.util.*;
public class JSONObject {
 static final Map<String,JSONObject> wire=new HashMap<>();final Map<String,Object> data=new HashMap<>();
 public JSONObject(){} public JSONObject(String text){data.putAll(wire.get(text).data);}
 public JSONObject put(String key,Object value){data.put(key,value);return this;}
 public String getString(String key){return (String)data.get(key);}public String optString(String key){return data.get(key) instanceof String?(String)data.get(key):"";}
 public boolean optBoolean(String key){return Boolean.TRUE.equals(data.get(key));}
 public JSONObject optJSONObject(String key){return (JSONObject)data.get(key);}public JSONArray getJSONArray(String key){return (JSONArray)data.get(key);}
 public String toString(){String id="fixture-"+UUID.randomUUID();wire.put(id,this);return id;}
}"###;

pub const DISCOVERY_JSON_ARRAY_JAVA: &str = r###"package org.json; import java.util.*; public class JSONArray {List<String> rows=new ArrayList<>();public JSONArray put(String v){rows.add(v);return this;}public int length(){return rows.size();}public String getString(int i){return rows.get(i);}}"###;

pub const DISCOVERY_EVENT_CLIENT_JAVA: &str = r###"package io.github.try2love.codexbridge;final class EventClient {static final String USER_AGENT="BridgeMobile/2.2.3-preview.4-Android";static String sessionCookie(String value){return value==null?"":value;}}"###;

pub const DISCOVERY_TESTS_JAVA: &str = r###"package io.github.try2love.codexbridge;
import java.net.*;import java.io.*;import java.nio.charset.StandardCharsets;import java.util.*;import javax.crypto.Mac;import javax.crypto.spec.SecretKeySpec;import org.json.*;
public class DiscoveryTests {
 static final String DEVICE="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",SECRET="fixture-mobile-cookie",OLD="https://old.example",NEXT="https://next.example";
 static int calls;static boolean forged,redirect,badIdentity;
 static String sign(String target,String nonce)throws Exception{String key=ConnectionDiscovery.hash(SECRET);Mac mac=Mac.getInstance("HmacSHA256");mac.init(new SecretKeySpec(key.getBytes(StandardCharsets.UTF_8),"HmacSHA256"));return ConnectionDiscovery.hex(mac.doFinal((DEVICE+"\n"+target+"\n"+nonce).getBytes(StandardCharsets.UTF_8)));}
 static void check(boolean ok){if(!ok)throw new AssertionError();}
 static class Reply extends HttpURLConnection {
  byte[] body;
  Reply(URL u){super(u);}
  public void connect(){} public void disconnect(){}public boolean usingProxy(){return false;}
  public int getResponseCode()throws IOException {
   calls++;check(getRequestProperty("Cookie")==null&&getRequestProperty("Authorization")==null&&!getInstanceFollowRedirects());
   JSONObject value;
   if(url.getPath().startsWith("/relay/discover/")){
    check("b".repeat(64).equals(getRequestProperty("X-Discovery-Key")));
    value=new JSONObject().put("deviceId",badIdentity?"wrong":DEVICE).put("endpoints",new JSONArray().put("http://10.0.0.1").put("https://evil.example").put(NEXT));
   }else{
    check(getRequestProperty("X-Discovery-Key")==null);
    Map<String,String> q=new HashMap<>();for(String pair:url.getQuery().split("&")){String[] v=pair.split("=");q.put(v[0],v[1]);}
    try{check(q.get("id").equals(ConnectionDiscovery.hash(ConnectionDiscovery.hash(SECRET))));value=new JSONObject().put("deviceId",DEVICE).put("proof",forged||url.getHost().equals("evil.example")?"0".repeat(64):sign(NEXT,q.get("challenge")));}catch(Exception e){throw new IOException(e);}
   }
   body=value.toString().getBytes(StandardCharsets.UTF_8);return redirect?302:200;
  }
  public long getContentLengthLong(){return body.length;}public InputStream getInputStream(){return new ByteArrayInputStream(body);}
 }
 public static void main(String[] args)throws Exception {
  URL.setURLStreamHandlerFactory(protocol->protocol.equals("https")?new URLStreamHandler(){protected URLConnection openConnection(URL u){return new Reply(u);}}:null);
  for(int status:new int[]{404,410,502,503,504,530})check(ConnectionDiscovery.retryableStatus(status));
  for(int status:new int[]{200,302,401,403,429})check(!ConnectionDiscovery.retryableStatus(status));
  JSONObject auth=new JSONObject().put("authenticated",true).put("connection",new JSONObject().put("relay","https://relay.example").put("deviceId",DEVICE).put("discoveryKey","b".repeat(64)));
  String cookie="codex_mobile_session="+SECRET;JSONObject descriptor=ConnectionDiscovery.descriptor(auth,cookie);check(descriptor!=null);
  check(new ConnectionDiscovery().resolve(OLD,descriptor,cookie).equals(NEXT));check(calls==3);
  forged=true;check(new ConnectionDiscovery().resolve(OLD,descriptor,cookie).equals(OLD));forged=false;
  badIdentity=true;int before=calls;check(new ConnectionDiscovery().resolve(OLD,descriptor,cookie).equals(OLD));check(calls==before+1);badIdentity=false;
  redirect=true;before=calls;check(new ConnectionDiscovery().resolve(OLD,descriptor,cookie).equals(OLD));check(calls==before+1);redirect=false;
  before=calls;check(new ConnectionDiscovery().resolve(OLD,descriptor,"codex_mobile_session=changed").equals(OLD));check(calls==before);
  ConnectionDiscovery cancelled=new ConnectionDiscovery();cancelled.cancel();check(cancelled.resolve(OLD,descriptor,cookie).equals(OLD));check(calls==before);
  check(GatewayURL.targetBase(NEXT+"/?client=claude").equals(NEXT));check(GatewayURL.targetBase(NEXT+"/?client=deepseek").equals(NEXT));
  try{GatewayURL.connection(NEXT+"/?client=claude");throw new AssertionError();}catch(Exception expected){}
  String scope=NEXT+"/d/"+DEVICE;check(GatewayURL.httpOrigin(scope).equals(NEXT));check(GatewayURL.cookiePath(scope).equals("/d/"+DEVICE+"/"));check(GatewayURL.sameOrigin(scope+"/api/auth",scope));check(!GatewayURL.sameOrigin(NEXT+"/api/auth",scope));
  System.out.println("Android discovery: identity, forged origin, redirects, cookie-free probe, binding replacement, cancel, scoped URL and provider route checks passed");
 }
}"###;

pub const DISCOVERY_SWIFT_SOURCE: &str = r###"import Foundation
enum MobileClientIdentity { static let userAgent = "BridgeMobile/2.2.3-preview.4-iOS" }
@main struct Tests {static func main() {
 let key=KEY, device=DEVICE, target=TARGET, nonce=NONCE, code=CODE
 for status in [404,410,502,503,504,530] { precondition(ConnectionDiscovery.retryableStatus(status)) }
 for status in [200,302,401,403,429] { precondition(!ConnectionDiscovery.retryableStatus(status)) }
 precondition(ConnectionDiscovery.hash("fixture-mobile-cookie")==key)
 precondition(ConnectionDiscovery.verify(code,key:key,device:device,target:target,nonce:nonce))
 precondition(!ConnectionDiscovery.verify(code,key:key,device:device,target:"https://evil.example",nonce:nonce))
 precondition(!ConnectionDiscovery.verify(code,key:key,device:device,target:target,nonce:String(repeating:"2",count:64)))
 precondition(!ConnectionDiscovery.verify(String(repeating:"0",count:64),key:key,device:device,target:target,nonce:nonce))
 let scoped=target+"/d/"+device
 precondition(GatewayURL.cookiePath(scoped)=="/d/"+device+"/")
 precondition(GatewayURL.same(URL(string:scoped+"/api/auth")!,scoped))
 precondition(!GatewayURL.same(URL(string:target+"/api/auth")!,scoped))
 print("iOS discovery: backend HMAC vector, forged origin/nonce/proof and scoped URL checks passed")
}}"###;

pub const EVENTS_CLOUD_DIAGNOSTICS_JAVA: &str = r###"package io.github.try2love.codexbridge;final class CloudDiagnostics {static void record(String stage,String state,long elapsed){}}"###;

pub const EVENTS_LOG_JAVA: &str = r###"package android.util;public class Log {public static final java.util.List<String> messages=new java.util.concurrent.CopyOnWriteArrayList<>();public static int w(String tag,String message){messages.add(message);return 0;}public static int i(String tag,String message){messages.add(message);return 0;}}"###;

pub const EVENTS_COOKIE_MANAGER_JAVA: &str = r###"package android.webkit;
public class CookieManager {
 private static final CookieManager instance=new CookieManager();
 public volatile String value="codex_mobile_session=fixture";
 public static CookieManager getInstance(){return instance;}
 public String getCookie(String url){return value;}
 public void setCookie(String url,String header){value=header.split(";",2)[0];}
 public void flush(){}
}"###;

pub const EVENTS_CONTEXT_JAVA: &str = r###"package android.content;
public abstract class Context {public abstract SharedPreferences getSharedPreferences(String name,int mode);}"###;

pub const EVENTS_SHARED_PREFERENCES_JAVA: &str = r###"package android.content;
import java.util.*;
public interface SharedPreferences {boolean getBoolean(String k,boolean d);String getString(String k,String d);long getLong(String k,long d);Set<String> getStringSet(String k,Set<String> d);Editor edit();interface Editor{Editor putString(String k,String v);Editor putBoolean(String k,boolean v);Editor putLong(String k,long v);boolean commit();void apply();}}"###;

pub const EVENTS_MOBILE_STRINGS_JAVA: &str = r###"package io.github.try2love.codexbridge;final class MobileStrings {static String text(android.content.Context c,String s){return s;}}"###;

pub const EVENTS_GATEWAY_CHANNELS_JAVA: &str = r###"package io.github.try2love.codexbridge;final class GatewayChannels {static boolean enabled(android.content.SharedPreferences p,String origin,String route){return true;}}"###;

pub const EVENTS_CLOUD_NATIVE_JAVA: &str = r###"package io.github.try2love.codexbridge;final class CloudNative {static org.json.JSONObject response;static boolean offline;static int calls;static void call(android.content.Context c,org.json.JSONObject command,java.util.function.Consumer<org.json.JSONObject> done,java.util.function.Consumer<String> failed){calls++;if(offline)failed.accept("offline fixture");else if(response!=null)done.accept(response);else throw new AssertionError("Native credential storage is outside this fixture");}}"###;

pub const EVENTS_MONITOR_SERVICE_JAVA: &str = r###"package io.github.try2love.codexbridge;final class MonitorService {static void bindingsChanged(){}}"###;

pub const EVENTS_MOBILE_IDENTITY_JAVA: &str = r###"package io.github.try2love.codexbridge;final class MobileIdentity {static String userAgent(android.content.Context c){return "BridgeMobile/2.2.3-preview.4-Android BridgeBuild/137";}}"###;

pub const EVENTS_APP_UPDATE_NOTIFICATIONS_JAVA: &str = r###"package io.github.try2love.codexbridge;final class AppUpdateNotifications {static final String ENABLED="appUpdateNotifications";static final java.util.List<org.json.JSONObject> received=new java.util.concurrent.CopyOnWriteArrayList<>();static void receive(android.content.Context c,org.json.JSONObject value){if(value!=null)received.add(value);}}"###;

pub const EVENTS_TASK_NOTIFICATIONS_JAVA: &str = r###"package io.github.try2love.codexbridge;
final class TaskNotifications {static long fail=-1;static void show(android.content.Context context,String origin,String stream,org.json.JSONObject event,String channel)throws Exception {if(event.getLong("sequence")==fail)throw new java.io.IOException("Delivery unavailable");MobileEventTests.deliveredEvents.add(event);MobileEventTests.delivered.add(origin+":"+stream+":"+event.getLong("sequence"));}}
"###;

pub const NOTIFICATION_PERMISSIONS_JAVA: &str = r###"
import java.util.*;
class Context {static final String NOTIFICATION_SERVICE="notifications";NotificationManager manager=new NotificationManager();Object getSystemService(String name){return manager;}}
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
class MonitorService {static int starts,refreshes;static boolean succeeds=true;static void refresh(){refreshes++;}static boolean startBackground(MainActivity app){starts++;if(!succeeds)app.prefs.putBoolean("backgroundNotifications",false);return succeeds;}}
class MainActivity extends Activity {
 Object cloudScanner;void launchCloudScanner(){}
 Prefs prefs=new Prefs();int permission=-1,requests,code,monitors,other;List<String> messages=new ArrayList<>();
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
  MonitorService.succeeds=false;MainActivity failed=new MainActivity();failed.permission=0;failed.toggleBackgroundNotifications();check(!failed.prefs.getBoolean("backgroundNotifications",true)&&failed.messages.size()==1,"failed launch rolls back preference and explains recovery");
  System.out.println("PASS Android startup grant/deny/dismiss, upgrade, stored settings, channel sound and mute preservation");
 }
}
"###;

pub const NOTIFICATION_PERMISSIONS_SWIFT: &str = r###"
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
 func sync(){synced+=1};func info(_ value:String){messages.append(value)}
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
print("PASS iOS startup options, grant/refusal, no repeated prompt, stored choices and manual retry")
"###;

pub const SESSION_COOKIE_MANAGER_JAVA: &str = r###"package android.webkit;
public class CookieManager {
 private static final CookieManager instance=new CookieManager();
 public volatile String value="codex_mobile_session=legacy-binding",lastSet="";public int flushes,reads;public Runnable afterRead;
 public static CookieManager getInstance(){return instance;}
 public String getCookie(String url){String snapshot=value;if(++reads==2&&afterRead!=null)afterRead.run();return snapshot;}
 public void setCookie(String url,String header){lastSet=header;value=header.split(";",2)[0];}
 public void flush(){flushes++;}
 public void reset(){value="codex_mobile_session=legacy-binding";lastSet="";flushes=0;reads=0;afterRead=null;}
}"###;

pub const SESSION_CONTEXT_JAVA: &str = r###"package android.content; public abstract class Context {public abstract SharedPreferences getSharedPreferences(String name,int mode);}"###;

pub const SESSION_SHARED_PREFERENCES_JAVA: &str = r###"package android.content;public interface SharedPreferences {boolean getBoolean(String key,boolean fallback);String getString(String key,String fallback);Editor edit();interface Editor{Editor putString(String key,String value);Editor putBoolean(String key,boolean value);void apply();}}"###;

pub const SESSION_JSON_OBJECT_JAVA: &str = r###"package org.json; public class JSONObject {public JSONObject(){}public JSONObject(String value){}public Object opt(String key){return null;}public boolean optBoolean(String key){return false;}public String optString(String key){return "";}public String optString(String key,String fallback){return fallback;}public String getString(String key){return "";}public JSONObject put(String key,Object value){return this;}}"###;
pub const HANDOFF_CONTEXT_JAVA: &str = r###"package android.content; public class Context {}"###;

pub const HANDOFF_SHARED_PREFERENCES_JAVA: &str = r###"package android.content;import java.util.*;public interface SharedPreferences {String getString(String k,String d);Set<String> getStringSet(String k,Set<String>d);Map<String,?> getAll();Editor edit();interface Editor{Editor putString(String k,String v);Editor putStringSet(String k,Set<String>v);Editor putBoolean(String k,boolean v);void apply();}}"###;

pub const HANDOFF_TOAST_JAVA: &str = r###"package android.widget;public class Toast{public static final int LENGTH_SHORT=0;public static Toast makeText(Object c,String s,int n){return new Toast();}public void show(){}}"###;

pub const HANDOFF_COOKIE_MANAGER_JAVA: &str = r###"package android.webkit;import java.net.*;import java.util.*;import java.util.function.Consumer;public class CookieManager{
 static final CookieManager INSTANCE=new CookieManager();static java.net.CookieManager jar;static final List<Runnable> callbacks=new ArrayList<>();public static int writes;public static Runnable afterSet;
 public static CookieManager getInstance(){return INSTANCE;}public static void reset(){jar=new java.net.CookieManager(null,CookiePolicy.ACCEPT_ALL);callbacks.clear();writes=0;afterSet=null;}
 public static void seed(String url,String value){try{jar.put(new URI(url),Map.of("Set-Cookie",List.of(value)));}catch(Exception e){throw new AssertionError(e);}}
 public String getCookie(String url){try{List<String> values=new ArrayList<>();for(String header:jar.get(new URI(url),Map.of()).getOrDefault("Cookie",List.of()))for(String part:header.split(";")){String item=part.trim();if(item.startsWith("$"))continue;int equal=item.indexOf('=');if(equal<0)continue;String value=item.substring(equal+1);if(value.startsWith("\"")&&value.endsWith("\""))value=value.substring(1,value.length()-1);values.add(item.substring(0,equal+1)+value);}return String.join("; ",values);}catch(Exception e){throw new AssertionError(e);}}
 public void setCookie(String url,String value){writes++;seed(url,value);}public void setCookie(String url,String value,Consumer<Boolean> callback){setCookie(url,value);callbacks.add(()->{Runnable hook=afterSet;afterSet=null;if(hook!=null)hook.run();callback.accept(true);});}
 public static void drain(){while(!callbacks.isEmpty())callbacks.remove(0).run();}
}"###;

pub const HANDOFF_DEVICE_BINDING_JAVA: &str = r###"package io.github.try2love.codexbridge;import android.content.Context;import java.util.*;final class DeviceBinding {static final Map<String,Credential> values=new HashMap<>();static final class Credential{final String name,token;Credential(String n,String t){name=n;token=t;}String cookie(){return name+"="+token;}}static Credential load(Context c,String key){return values.get(key);}static void save(Context c,String key,String name,String token){values.put(key,new Credential(name,token));}static boolean name(String n){return n.matches("codex_mobile_session_[a-f0-9]{24}");}}"###;

pub const HANDOFF_EVENT_CLIENT_JAVA: &str = r###"package io.github.try2love.codexbridge;import java.util.*;final class EventClient{static final String USER_AGENT="BridgeMobile/isolated-fixture";static final Map<String,String>names=new HashMap<>();static String cookieName(String a){return names.getOrDefault(a,"codex_mobile_session");}static void setName(String a,String n){names.put(a,n);}static String sessionCookie(String h,String a){return BindingSelection.cookie(h,cookieName(a));}static String tokenValue(String c){return c.isEmpty()?"":c.substring(c.indexOf('=')+1);}}"###;
