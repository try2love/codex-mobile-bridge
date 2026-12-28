package io.github.try2love.codexbridge;
import android.content.*;import android.webkit.CookieManager;import org.json.*;import java.util.*;

/** The runner injects the exact production moveChannel and Peer declarations. */
public class ChannelMoveTests extends Context {
 static final String NAME="codex_mobile_session_"+"1".repeat(24),ID="a".repeat(32),ROOT="r".repeat(64),NEW="n".repeat(64);
 static final String SOURCE="https://10.248.248.248:8788",SAME="https://10.248.248.248:8790",HTTP="http://10.248.248.248:8790",OTHER="https://other-fixture.invalid";
 final Prefs prefs=new Prefs();final WebView web=new WebView();final Handler homeHandler=new Handler();final OfflineBridge offlineBridge=new OfflineBridge();
 int channelTicket=1;String origin,pageOrigin,directBase,arrivingVia="";boolean pageReady=true;
 final Map<String,String> channelCookieOwners=new HashMap<>();
 boolean submitted;Peer pendingPeer;final List<String> connected=new ArrayList<>();
 static class Prefs implements SharedPreferences,SharedPreferences.Editor {
  final Map<String,Object> data=new HashMap<>();public String getString(String k,String d){return data.get(k) instanceof String?(String)data.get(k):d;}
  @SuppressWarnings("unchecked") public Set<String> getStringSet(String k,Set<String>d){return data.get(k) instanceof Set?new HashSet<>((Set<String>)data.get(k)):d;}
  public Map<String,?> getAll(){return data;}public Editor edit(){return this;}public Editor putString(String k,String v){data.put(k,v);return this;}
  public Editor putStringSet(String k,Set<String>v){data.put(k,new HashSet<>(v));return this;}public Editor putBoolean(String k,boolean v){data.put(k,v);return this;}public void apply(){}
 }
 static class Handler{void postDelayed(Runnable r,long timeout){}}
 static class WebView{final Settings settings=new Settings();Settings getSettings(){return settings;}void evaluateJavascript(String s,Object callback){}}
 static class Settings{void setSupportMultipleWindows(boolean v){}void setJavaScriptCanOpenWindowsAutomatically(boolean v){}}
 static class NotificationCheckpoint{String stream="";static NotificationCheckpoint restore(String a,String b){return new NotificationCheckpoint();}String encode(String token){return "fixture";}}
 static class MonitorService{static void bindingsChanged(){}}
 static class OfflineBridge{void linkRoute(String from,String to){}}
 static String L(String value){return value;}
 void connect(String address){connected.add(address);}void changedChannel(String address){}
 void endPeerWindow(){}
 Set<String> saved(){return prefs.getStringSet("origins",Collections.emptySet());}
 List<String> addresses(String address){try{return GatewayChannels.endpoints(GatewayChannels.record(prefs,address));}catch(Exception e){throw new AssertionError(e);}}
 ChannelMoveTests(String from,String to,boolean foreign)throws Exception{
  origin=pageOrigin=from;CookieManager.reset();DeviceBinding.values.clear();EventClient.names.clear();EventClient.setName(from,NAME);
  prefs.putStringSet("origins",new HashSet<>(List.of(from))).putString("channel-anchor:"+ID,from);
  JSONObject d=new JSONObject().put("deviceId",ID).put("anchor",from).put("endpoints",new JSONArray().put(from).put(to).put(OTHER));prefs.putString("channels:"+from,d.toString());
  if(foreign)prefs.putString("channels:"+to,new JSONObject().put("deviceId","b".repeat(32)).toString());
  DeviceBinding.save(this,GatewayChannels.vault(ID),NAME,ROOT);DeviceBinding.save(this,from,NAME,ROOT);
  CookieManager.seed(from,NAME+"="+ROOT+"; Path=/; HttpOnly"+(from.startsWith("https://")?"; Secure":""));
 }
 void begin(String to,boolean opening){submitted=moveChannel(origin,GatewayChannels.record(prefs,origin),to,origin+"/#draft",opening,()->true,false);CookieManager.drain();}
 boolean finish(){Peer peer=pendingPeer;pendingPeer=null;return peer!=null&&peer.commit.getAsBoolean();}
 static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
 static String cookie(String address){return BindingSelection.cookie(CookieManager.getInstance().getCookie(address+"/"),NAME);}
 static int cases;
 public static void main(String[] args)throws Exception{
  for(boolean opening:new boolean[]{true,false})for(String[] pair:new String[][]{{SOURCE,SAME},{SOURCE,HTTP},{HTTP,SOURCE},{SOURCE,OTHER}}){
   ChannelMoveTests f=new ChannelMoveTests(pair[0],pair[1],false);f.begin(pair[1],opening);
   check(opening?f.connected.equals(List.of(pair[1]+"/#draft")):f.finish(),"known gateway moves "+Arrays.toString(pair)+" opening="+opening+" connected="+f.connected+" writes="+CookieManager.writes+" targetBound="+(DeviceBinding.load(f,pair[1])!=null));
   check(DeviceBinding.load(f,pair[1]).token.equals(GatewayChannels.token(ROOT,pair[0],pair[1])),"exact target credential");
   if(HTTP.equals(pair[1]))check(cookie(HTTP).isEmpty()&&!cookie(SAME).isEmpty(),"legacy LAN destinations only receive Secure cookies");
   cases++;
  }
  for(boolean opening:new boolean[]{true,false}){
   ChannelMoveTests foreign=new ChannelMoveTests(SOURCE,SAME,true);foreign.begin(SAME,opening);check(!foreign.submitted&&CookieManager.writes==0&&foreign.pendingPeer==null&&foreign.connected.isEmpty(),"foreign gateway never overwritten or auto-opened");cases++;
   ChannelMoveTests unknown=new ChannelMoveTests(SOURCE,OTHER,false);CookieManager.seed(OTHER,NAME+"="+NEW+"; Path=/; Secure; HttpOnly");unknown.begin(OTHER,opening);check(!unknown.submitted&&CookieManager.writes==0&&unknown.pendingPeer==null&&unknown.connected.isEmpty(),"unknown cookie rejects this route without consuming the next candidate");cases++;
  }
  ChannelMoveTests hidden=new ChannelMoveTests(HTTP,"http://10.248.248.248:8788",false);CookieManager.seed(SOURCE,NAME+"="+NEW+"; Path=/; Secure; HttpOnly");hidden.begin("http://10.248.248.248:8788",true);check(CookieManager.writes==0,"hidden secure unknown rejected");cases++;
  for(boolean opening:new boolean[]{true,false}){
   ChannelMoveTests renewed=new ChannelMoveTests(SOURCE,OTHER,false);
   String oldAlias=GatewayChannels.token(ROOT,SOURCE,OTHER);
   renewed.prefs.putString("channels:"+OTHER,GatewayChannels.record(renewed.prefs,SOURCE).toString());
   DeviceBinding.save(renewed,OTHER,NAME,oldAlias);
   CookieManager.seed(OTHER,NAME+"="+oldAlias+"; Path=/; Secure; HttpOnly");
   DeviceBinding.save(renewed,GatewayChannels.vault(ID),NAME,NEW);DeviceBinding.save(renewed,SOURCE,NAME,NEW);
   CookieManager.seed(SOURCE,NAME+"="+NEW+"; Path=/; Secure; HttpOnly");
   renewed.begin(OTHER,opening);
   check(opening?renewed.connected.equals(List.of(OTHER+"/#draft")):renewed.finish(),"proven rescanned root accepts retained alias cookie");
   check(DeviceBinding.load(renewed,OTHER).token.equals(GatewayChannels.token(NEW,SOURCE,OTHER)),"rescanned alias uses new root");cases++;
  }
  ChannelMoveTests enrolling=new ChannelMoveTests(SOURCE,OTHER,false);
  CookieManager.seed(SOURCE,NAME+"="+NEW+"; Path=/; Secure; HttpOnly");enrolling.begin(OTHER,false);
  check(CookieManager.writes==0&&enrolling.pendingPeer==null&&cookie(SOURCE).equals(NAME+"="+NEW),"new login awaiting root proof is not overwritten by an old channel result");cases++;
  ChannelMoveTests root=new ChannelMoveTests(SOURCE,SAME,false);CookieManager.afterSet=()->{CookieManager.seed(SOURCE,NAME+"="+NEW+"; Path=/; Secure; HttpOnly");check(cookie(SOURCE).equals(NAME+"="+NEW),"new cookie accepted before root");DeviceBinding.save(root,GatewayChannels.vault(ID),NAME,NEW);};root.begin(SAME,false);check(root.pendingPeer==null&&DeviceBinding.load(root,GatewayChannels.vault(ID)).token.equals(NEW)&&cookie(SOURCE).equals(NAME+"="+NEW)&&DeviceBinding.load(root,SAME)==null&&CookieManager.writes==1,"new login during write wins");cases++;
  ChannelMoveTests rollback=new ChannelMoveTests(SOURCE,SAME,false);rollback.begin(SAME,false);rollback.pendingPeer.rollback.run();check(cookie(SOURCE).equals(NAME+"="+ROOT),"failed peer restores source");cases++;
  ChannelMoveTests legacy=new ChannelMoveTests(HTTP,SOURCE,false);legacy.begin(SOURCE,false);legacy.pendingPeer.rollback.run();
  check(cookie(SOURCE).equals(NAME+"="+ROOT)&&cookie(HTTP).isEmpty(),"rollback upgrades a legacy login to Secure without losing it");cases++;
  ChannelMoveTests later=new ChannelMoveTests(SOURCE,SAME,false);later.begin(SAME,false);CookieManager.seed(SOURCE,NAME+"="+NEW+"; Path=/; Secure; HttpOnly");later.pendingPeer.rollback.run();check(cookie(SOURCE).equals(NAME+"="+NEW),"failure preserves later cookie");cases++;
  ChannelMoveTests stale=new ChannelMoveTests(SOURCE,SAME,false);stale.begin(SAME,false);stale.channelTicket++;check(!stale.finish()&&DeviceBinding.load(stale,SAME)==null&&cookie(SOURCE).equals(NAME+"="+DeviceBinding.load(stale,SOURCE).token)&&stale.channelCookieOwners.isEmpty(),"old ticket rejects commit and restores source");cases++;
  ChannelMoveTests anchor=new ChannelMoveTests(SOURCE,SAME,false);anchor.begin(SAME,false);anchor.prefs.putString("channel-anchor:"+ID,SAME);check(!anchor.finish()&&DeviceBinding.load(anchor,SAME)==null,"changed anchor cannot commit");cases++;
  ChannelMoveTests concurrent=new ChannelMoveTests(SOURCE,SAME,false);concurrent.moveChannel(SOURCE,GatewayChannels.record(concurrent.prefs,SOURCE),SAME,SOURCE+"/",false,()->true,false);concurrent.channelTicket++;
  concurrent.moveChannel(SOURCE,GatewayChannels.record(concurrent.prefs,SOURCE),OTHER,SOURCE+"/",false,()->true,false);CookieManager.drain();check(concurrent.finish()&&concurrent.origin.equals(OTHER)&&DeviceBinding.load(concurrent,SAME)==null,"older callback cannot overwrite newer switch");cases++;
  ChannelMoveTests ticket=new ChannelMoveTests(SOURCE,SAME,false);CookieManager.afterSet=()->ticket.channelTicket++;ticket.begin(SAME,false);check(cookie(SOURCE).equals(NAME+"="+ROOT)&&DeviceBinding.load(ticket,SAME)==null&&ticket.channelCookieOwners.isEmpty(),"ticket during callback restores source");cases++;
  ChannelMoveTests identical=new ChannelMoveTests(SOURCE,SAME,false);identical.begin(SAME,false);Peer old=identical.pendingPeer;identical.pendingPeer=null;identical.channelTicket++;
  CookieManager.afterSet=old.rollback;identical.begin(SAME,false);int count=CookieManager.writes;old.rollback.run();check(CookieManager.writes==count&&identical.finish()&&identical.channelCookieOwners.isEmpty(),"new same-token owner survives old rollback");cases++;
  ChannelMoveTests queued=new ChannelMoveTests(SOURCE,SAME,false);queued.begin(SAME,false);Peer previous=queued.pendingPeer;queued.pendingPeer=null;queued.channelTicket++;previous.rollback.run();
  check(queued.channelCookieOwners.isEmpty(),"rollback releases only its own claims after enqueue");queued.channelTicket++;queued.begin(SAME,false);check(queued.finish()&&queued.channelCookieOwners.isEmpty(),"new operation before rollback callback survives");cases++;
  ChannelMoveTests stable=new ChannelMoveTests(SOURCE,HTTP,false);
  String stableName="codex_mobile_session_"+"7".repeat(24);
  CookieManager.seed("http://10.248.248.248:8787",stableName+"="+NEW+"; Path=/; HttpOnly");
  stable.begin(HTTP,true);
  check(stable.submitted&&stable.connected.equals(List.of(HTTP+"/#draft")),"Test route starts without requiring the stable gateway cookie");
  check(BindingSelection.cookie(CookieManager.getInstance().getCookie("http://10.248.248.248:8787/"),stableName).equals(stableName+"="+NEW),"same-host stable 8787 namespace unchanged");cases++;
  String login=GatewayURL.passwordLogin(SOURCE,SOURCE+"/#aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee~local");
  check(login.equals(SOURCE+"/?login=password#aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee~local")&&GatewayURL.targetBase(login).equals(SOURCE),"explicit login preserves the requested chat");cases++;
  check(GatewayURL.passwordLogin(SOURCE,SOURCE+"/#pair="+ROOT).equals(SOURCE+"/?login=password"),"password fallback does not replay a pairing token");cases++;
  for(String url:new String[]{SOURCE+"/?login=password&token=secret",SOURCE+"/?login=other"}){
   try{GatewayURL.targetBase(url);throw new AssertionError("arbitrary auth query accepted");}catch(Exception expected){}cases++;
  }
  try{GatewayURL.connection(login);throw new AssertionError("manual addresses gained internal login query");}catch(Exception expected){}cases++;
  System.out.println("PASS exact Android moveChannel: "+cases+" cases; JDK CookieManager, not Android WebView acceptance");
 }
 // PRODUCTION_MOVE_CHANNEL
 // PRODUCTION_PEER
}
