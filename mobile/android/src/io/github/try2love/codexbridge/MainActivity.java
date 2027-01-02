package io.github.try2love.codexbridge;
import android.Manifest;
import android.app.*;
import android.content.*;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.*;
import android.view.*;
import android.webkit.*;
import android.widget.*;
import org.json.*;
import java.util.*;
import java.util.concurrent.*;

public final class MainActivity extends Activity implements SharedPreferences.OnSharedPreferenceChangeListener {
 private GatewayMenu gatewayPopup;
 private CloudComputers cloud;
 private boolean cloudView;
 private boolean userConnectionRequested;
 private boolean recentDocumentFailed;
 private int documentEpoch;
 private SystemReader reader;
 private VoiceLibrary voiceLibrary;
 private long voiceTap;
 private void leaveLibrary(){
  if(voiceLibrary!=null)voiceLibrary.cancel(null);
  voiceLibrary=null;voiceTap=0;
 }
 @Override public void onTrimMemory(int level){
  super.onTrimMemory(level);
  if(level>=TRIM_MEMORY_RUNNING_LOW)SystemReader.trim(this);
 }
 private void stopReading(){
  if(reader!=null){reader.close();reader=null;}
 }
 private LinearLayout homeComputers;
 private String cloudProfile="",cloudBinding="",cloudArchiveOrigin="",cloudNotificationTarget;
 private CloudDownloadGrant cloudDownloadGrant;
 private java.util.function.Consumer<String> cloudScanner;
 private OfflineBridge offlineBridge;
 private OfflinePages offlinePages;
 void retainedOffline(){offlinePages.retained();}
 void clearOffline(){offlinePages.clearSelection();}
 long forgetOfflineHistory(Set<String> scopes)throws Exception {
  if(scopes.isEmpty())return 0;
  return displayStorage.submit(()->DisplayStorage.forgetHistory(new java.io.File(getNoBackupFilesDir(),"display-cache"),scopes)).get();
 }
 JSONObject offlineAppearance(String address)throws Exception {
  if(address==null)return null;
  return displayStorage.submit(()->{
   if(GatewayURL.cloudArchive(address)){
    Object value=DisplayStorage.execute(new java.io.File(getNoBackupFilesDir(),"display-cache"),address+"\0cloud",prefs.getString("display-gateway:"+address,""),new JSONObject().put("op","read").put("key","appearance"));
    return value instanceof JSONObject?(JSONObject)value:null;
   }
   JSONObject record=GatewayChannels.record(prefs,address);
   String id=record==null?"":record.optString("deviceId");
   DeviceBinding.Credential credential=id.isEmpty()?null:DeviceBinding.load(this,GatewayChannels.vault(id));
   if(credential==null)return null;
   Object value=DisplayStorage.execute(new java.io.File(getNoBackupFilesDir(),"display-cache"),id+"\0"+credential.token,new JSONObject().put("op","read").put("key","appearance"));
   return value instanceof JSONObject?(JSONObject)value:null;
  }).get();
 }
 JSONObject offlineNativeTheme()throws JSONException {
  return new JSONObject().put("theme",SettingsUi.theme(this)).put("dark",ui.dark);
 }
 void closeOfflineReader(long account){offlinePages.closeReader(account);}
 void offlineReaderRejected(long account,String status){offlinePages.rejected(account,status);}
 boolean offlineForeground(){return resumed;}
 String offlineLanguage(){return prefs.getString("language",Locale.getDefault().getLanguage()).startsWith("en")?"en":"zh";}
 void offlineHome(){home();}
 void presentOffline(WebView reader){
  if(settingsPage!=null&&settingsPage.isShowing())settingsPage.dismiss();
  dismissGatewayMenu();cancelConnectionDeadline();stopComputerChecks();cancelChannelJobs();channelTicket++;
  root.setVisibility(View.INVISIBLE);
  screen.addView(reader,new FrameLayout.LayoutParams(-1,-1));
  reader.requestFocus();
 }
 void dismissOffline(WebView reader){
  screen.removeView(reader);
  root.setVisibility(View.VISIBLE);
 }
 void reconnectOffline(String address,String gateway,String identity,String session,JSONObject anchor,
                       java.util.function.BooleanSupplier current,java.util.function.BiConsumer<Runnable,Runnable> confirm,
                       java.util.function.Consumer<String> failure){
  if(!resumed||!saved().contains(address)||!current.getAsBoolean()){failure.accept(L("暂时无法连接电脑"));return;}
  final int ticket=generation;
  List<String> candidates=new ArrayList<>();
  List<String> enabled=addresses(address);
  if(enabled.contains(address))candidates.add(address);
  if(!"manual".equals(prefs.getString(preferenceKey("channel-mode",address),"auto")))
   for(String route:enabled)if(!route.equals(address)&&saved().contains(route))candidates.add(route);
  worker.execute(()->{
   for(String route:candidates)try{
    CookieManager cookies=CookieManager.getInstance();
    String snapshot=cookies.getCookie(DirectTransport.secure(route)+"/");
    String before=EventClient.sessionCookie(snapshot,route);
    if(before.isEmpty())continue;
    EventClient.OfflineVerification authResult=EventClient.verifyOffline(route,"/api/auth",snapshot);
    if(authResult.rejection!=null){
     if(route.equals(address))offlineBridge.reconnectStatus(address,gateway,identity,before,authResult.rejection);
     if(route.equals(address))break;
     continue;
    }
    JSONObject auth=authResult.value;
    String after=EventClient.sessionCookie(cookies.getCookie(DirectTransport.secure(route)+"/"),route);
    if(!before.equals(after))continue;
    JSONObject scope=auth.optJSONObject("sessionSync");
    if(!auth.optBoolean("authenticated"))continue;
    if(scope==null||scope.optInt("version")!=1||!gateway.equals(scope.optString("gatewayId"))||!identity.equals(scope.optString("identity")))continue;
    String requested=route+"/";
    if(!session.isEmpty()){
     JSONArray parts=new JSONArray(session);
     if(parts.length()!=3)throw new JSONException("Invalid session");
     String[] target=GatewayURL.offlineTarget(route,parts.getString(0),parts.getString(1),parts.getString(2));
     EventClient.OfflineVerification proof=EventClient.verifyOffline(route,target[1],snapshot);
     if(proof.rejection!=null){
      offlineBridge.reconnectStatus(route,gateway,identity,before,proof.rejection);
      break;
     }
     if(proof.value.optJSONArray("index")==null)continue;
     requested=target[0];
    }
    final String destination=requested;
    runOnUiThread(()->{
     if(ticket!=generation||!current.getAsBoolean()||!saved().contains(route)){failure.accept(L("暂时无法连接电脑"));return;}
     confirm.accept(()->{
      if(ticket!=generation||!current.getAsBoolean()||!saved().contains(route)||!addresses(address).contains(route)||
         !address.equals(route)&&"manual".equals(prefs.getString(preferenceKey("channel-mode",address),"auto"))){
       failure.accept(L("暂时无法连接电脑"));return;
      }
      if(!after.equals(EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(route)+"/"),route))){failure.accept(L("登录状态需要验证。请使用原账号重新连接并打开要恢复的会话。"));return;}
      connect(destination,anchor);
     },()->failure.accept(L("暂时无法连接电脑")));
    });
    return;
   }catch(Exception ignored){}
   runOnUiThread(()->failure.accept(L("暂时无法连接电脑")));
  });
 }
 private final ExecutorService displayStorage=Executors.newSingleThreadExecutor();
 private int channelTicket; private boolean channelSettling; private long lastProbeMs; private String lastProbeNetwork="";
 private android.net.ConnectivityManager.NetworkCallback channelNetwork;
 private final Runnable routeChanged=()->{channelSettling=false;if(this.resumed){offlineBridge.networkChanged();if(offlinePages.showing())offlinePages.networkChanged();else if(this.web==null)checkComputers();else if(this.pendingEntryRecovery!=null){
   this.channelTicket++;
   if(this.entryFallback!=null)this.homeHandler.removeCallbacks(this.entryFallback);
   this.entryFallback=null;this.pendingEntryRecovery.run();
  }else if(offlineBridge.networkAvailable())checkChannels(this.web.getUrl(),false,"network");}};
 private final Runnable channelCatalogTick=new Runnable(){
  public void run(){
   if(!resumed)return;
   if(!offlinePages.showing()&&web!=null&&offlineBridge.networkAvailable())checkChannels(web.getUrl(),false,"tick");
   homeHandler.postDelayed(this,30000);
  }
 };
 private void watchChannels(){
  if(channelNetwork!=null)return;homeHandler.postDelayed(channelCatalogTick,30000);
  channelNetwork=new android.net.ConnectivityManager.NetworkCallback(){
   private String path;
   private void changed(){
    homeHandler.post(()->{
     if(channelNetwork!=this||!resumed)return;
     offlineBridge.networkChanged();
     // The new default may be announced before its Wi-Fi transport is
     // visible. Ignore repeated signal-strength updates on the same path.
     String current=getSystemService(android.net.ConnectivityManager.class).getActiveNetwork()+"|"+offlineBridge.networkAvailable()+"|"+onWifi();
     if(current.equals(path))return;
     path=current;channelSettling=true;
     if(pageReady&&!cloudView){channelTicket++;lastProbeNetwork="";endPeerWindow();rollbackPeer();}
     homeHandler.removeCallbacks(routeChanged);homeHandler.postDelayed(routeChanged,400);
    });
   }
   @Override public void onLost(android.net.Network n){changed();}
   @Override public void onCapabilitiesChanged(android.net.Network n,android.net.NetworkCapabilities c){changed();}
   @Override public void onAvailable(android.net.Network n){changed();}
  };
  getSystemService(android.net.ConnectivityManager.class).registerDefaultNetworkCallback(channelNetwork);
 }
 private void stopWatchingChannels(){
  if(entryFallback!=null){homeHandler.removeCallbacks(entryFallback);entryFallback=null;}
  rollbackPeer();cancelChannelJobs();channelTicket++;channelSettling=false;lastProbeNetwork="";homeHandler.removeCallbacks(routeChanged);homeHandler.removeCallbacks(channelCatalogTick);
  if(channelNetwork!=null){getSystemService(android.net.ConnectivityManager.class).unregisterNetworkCallback(channelNetwork);channelNetwork=null;}
 }
 private boolean onWifi(){
  android.net.ConnectivityManager cm=getSystemService(android.net.ConnectivityManager.class);
  android.net.NetworkCapabilities capabilities=cm.getNetworkCapabilities(cm.getActiveNetwork());
  return capabilities!=null&&(capabilities.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI)||capabilities.hasTransport(android.net.NetworkCapabilities.TRANSPORT_ETHERNET));
 }
 private final Map<String,Map<String,Long>> routeTimes=new HashMap<>();
 private final Map<String,Long> routeTraffic=new HashMap<>();
 private final Map<String,LinearLayout> addressLists=new HashMap<>();
 private final Map<String,TextView> computerTitles=new HashMap<>();
 private final Map<String,Long> manifestReads=new HashMap<>();
 private String arrivingVia; private Runnable deferredRoute;
 private List<String> catalog(String address){
  JSONObject record=GatewayChannels.record(prefs,address);
  if(record!=null)try{return GatewayChannels.endpoints(record);}catch(Exception ignored){}
  return Collections.singletonList(address);
 }
 private String preferenceKey(String name,String address){
  return GatewayChannels.preferenceKey(prefs,name,address);
 }
 private List<String> addresses(String address){
  List<String> enabled=new ArrayList<>(catalog(address));
  enabled.removeIf(url->!GatewayChannels.enabled(prefs,address,url));return enabled;
 }
 private void manageComputer(String address){
  List<String> urls=catalog(address);String key=preferenceKey("disabled-channels",address);
  Set<String> disabled=GatewayChannels.disabled(prefs,address);
  LinearLayout content=ui.column();content.setPadding(dp(16),dp(8),dp(16),dp(8));
  for(String url:urls){
   SettingsUi.ToggleRow[] row=new SettingsUi.ToggleRow[1];
   String id=GatewayChannels.selectionId(url);row[0]=ui.toggle(content,url,!disabled.contains(id),()->{if(!disabled.remove(id))disabled.add(id);row[0].checked(!disabled.contains(id));});
  }
  ScrollView scroll=new ScrollView(ui.context);scroll.addView(content);
  new AlertDialog.Builder(ui.context).setTitle(L("管理这台电脑")).setView(scroll)
   .setNeutralButton(L("移除此电脑"),(dialog,which)->confirmRemove(address))
   .setPositiveButton(L("保存"),(dialog,which)->{prefs.edit().putStringSet(key,disabled).apply();MonitorService.bindingsChanged();paintAddresses(address);checkComputers();}).show();
 }
 private Map<String,Long> times(JSONObject d){return routeTimes.computeIfAbsent(d.optString("deviceId"),key->new LinkedHashMap<>());}
 private void paintAddresses(String address){
  LinearLayout list=addressLists.get(address);if(list==null)return;
  List<String> urls=addresses(address);JSONObject record=GatewayChannels.record(prefs,address);
  if(urls.equals(list.getTag())){
   for(int i=0;i<urls.size();i++){boolean ok=record!=null&&times(record).getOrDefault(urls.get(i),-1L)>=0;TextView dot=(TextView)((LinearLayout)list.getChildAt(i)).getChildAt(0);dot.setText(ok?"●":"○");dot.setTextColor(ok?(ui.dark?0xff73cda6:0xff23815b):mutedColor());}
   return;
  }
  list.setTag(urls);list.removeAllViews();
  for(String url:urls){
   boolean online=record!=null&&times(record).getOrDefault(url,-1L)>=0;
   LinearLayout line=new LinearLayout(ui.context);line.setGravity(Gravity.CENTER_VERTICAL);line.setBaselineAligned(false);
   TextView dot=text(online?"●":"○",14);
   dot.setTextColor(online?(ui.dark?0xff73cda6:0xff23815b):mutedColor());line.addView(dot);
   TextView value=text(url,13);value.setPadding(dp(7),0,0,0);value.setTextColor(mutedColor());value.setSingleLine(false);value.setBreakStrategy(android.text.Layout.BREAK_STRATEGY_SIMPLE);
   line.addView(value,new LinearLayout.LayoutParams(0,-2,1));list.addView(line);
   if(record==null)homeStates.put(address,dot);
  }
 }
 void clearWebCache(){
  if(web!=null){web.clearCache(true);return;}
  WebView temporary=new WebView(ui.context);
  try{temporary.clearCache(true);}finally{temporary.destroy();}
 }
 private int inspectionGeneration=-1;
 private JSONObject channelMenu(){
  JSONObject d=GatewayChannels.record(prefs,origin),out=new JSONObject();if(d==null)return out;
  try{JSONArray rows=new JSONArray();for(String url:addresses(origin))rows.put(new JSONObject().put("url",url).put("ms",times(d).getOrDefault(url,-1L)));
   out.put("localNetwork",onWifi()).put("settling",channelSettling).put("probing",inspectionGeneration==generation).put("current",origin).put("rows",rows).put("mode",prefs.getString(preferenceKey("channel-mode",origin),"auto"));
  }catch(Exception ignored){}return out;
 }
 private void changedChannel(String next){android.widget.Toast.makeText(this,L("已切换连接信道")+" · "+next,android.widget.Toast.LENGTH_SHORT).show();}
 private void refreshRoutes(String address,JSONObject d,String via,DeviceBinding.Credential root){
  String id=d.optString("deviceId");long now=android.os.SystemClock.elapsedRealtime();
  if(now-manifestReads.getOrDefault(id,-90000L)<90000)return;
  manifestReads.put(id,now);
  worker.execute(()->{try{
   JSONObject next=GatewayChannels.refresh(d,via,root);
   runOnUiThread(()->{
    String active=activeChannel(address);JSONObject previous=GatewayChannels.record(prefs,active);
    DeviceBinding.Credential live=DeviceBinding.load(this,GatewayChannels.vault(id));
    if(!saved().contains(active)||previous==null||!id.equals(previous.optString("deviceId"))||live==null||!live.token.equals(root.token))return;
    if(previous.toString().equals(next.toString()))return;
    prefs.edit().putString("channels:"+active,next.toString()).apply();paintAddresses(active);
    TextView title=computerTitles.get(active);if(title!=null)title.setText(computerName(active));
    if(web!=null&&active.equals(origin))web.evaluateJavascript("window.BridgeMobileChannels?.bound();window.dispatchEvent(new Event('bridge-channel-sample'))",null);
   });
  }catch(Exception ignored){}});
 }
 private final List<Future<?>> channelJobs=new ArrayList<>();
 private void cancelChannelJobs(){inspectionGeneration=-1;for(Future<?> job:channelJobs)job.cancel(true);channelJobs.clear();}
 private interface ChannelSample { void accept(String url,long millis,boolean select); }
 private void sweep(String address,JSONObject d,List<String> targets,java.util.function.BooleanSupplier current,ChannelSample sample,Runnable exhausted){
  sweep(address,d,targets,current,sample,exhausted,()->{});
 }
 private void sweep(String address,JSONObject d,List<String> targets,java.util.function.BooleanSupplier current,ChannelSample sample,Runnable exhausted,Runnable finished){
  sweep(address,d,targets,current,false,sample,exhausted,finished);
 }
 private void sweep(String address,JSONObject d,List<String> targets,java.util.function.BooleanSupplier current,boolean compare,ChannelSample sample,Runnable exhausted,Runnable finished){
  DeviceBinding.Credential primary=DeviceBinding.load(this,GatewayChannels.vault(d.optString("deviceId")));
  if(primary==null){exhausted.run();finished.run();return;}
  boolean[] any={false};
  channelJobs.removeIf(Future::isDone);
  channelJobs.add(probes.submit(()->{try{
   GatewayChannels.probe(d,primary.token,targets,(url,ms)->runOnUiThread(()->{
    if(!current.getAsBoolean())return;
    DeviceBinding.Credential live=DeviceBinding.load(this,GatewayChannels.vault(d.optString("deviceId")));
    if(live==null||!live.cookie().equals(primary.cookie())||!d.optString("anchor").equals(GatewayChannels.record(prefs,address)==null?"":GatewayChannels.record(prefs,address).optString("anchor")))return;
    long trafficAt=routeTraffic.getOrDefault(url,-30000L);
    long result=ms<0&&pageReady&&url.equals(origin)&&android.os.SystemClock.elapsedRealtime()-trafficAt<30000?times(d).getOrDefault(url,-1L):ms;
    times(d).put(url,result);
    boolean first=ms>=0&&!any[0];
    if(first){any[0]=true;refreshRoutes(address,d,url,primary);}
    JSONObject policy=d.optJSONObject("race");
    sample.accept(url,ms,(first||compare&&ms>=0)&&(policy==null||"firstVerified".equals(policy.optString("select"))));
   }));
  }catch(Exception ignored){}finally{runOnUiThread(()->{if(current.getAsBoolean()&&!any[0])exhausted.run();finished.run();});}}));
 }
 private boolean checkChannels(String requested,boolean failure){return checkChannels(requested,failure,"signal");}
 private boolean checkChannels(String requested,boolean failure,String reason){
  if(passwordLoginPending)return true;
  if(cloudView||web==null||GatewayChannels.record(prefs,origin)==null)return false;
  if(pageReady)web.evaluateJavascript("window.BridgeChannelLink?.check("+JSONObject.quote(reason)+")",null);
  else if(failure && !"manual".equals(prefs.getString(preferenceKey("channel-mode",origin),"auto"))){
   List<String> candidates=addresses(origin);candidates.removeIf(url->url.equals(origin)||(!DirectTransport.lan(origin)&&!(onWifi()&&DirectTransport.lan(url))));
   if(!candidates.isEmpty())raceActive(requested,true,null,false,candidates,false);
  }
  return true;
 }
 private String channelCommand(String cmd){
  JSONObject d=GatewayChannels.record(prefs,origin);if(d==null||cmd==null)return null;
  String key=preferenceKey("channel-mode",origin);
  if(cmd.equals("mode:auto")||cmd.equals("mode:manual")){endPeerWindow();rollbackPeer();channelTicket++;lastProbeNetwork="";prefs.edit().putString(key,cmd.substring(5)).apply();return channelMenu().toString();}
  if(cmd.startsWith("verify:")&&cmd.substring(7).matches("[0-9]{1,12}")){
   String address=origin,id=cmd.substring(7);WebView page=web;int document=documentEpoch;
   java.util.function.BooleanSupplier valid=()->resumed&&web==page&&document==documentEpoch&&address.equals(origin);
   sweep(address,d,Collections.singletonList(address),valid,(u,ms,first)->{if(ms>=0)page.evaluateJavascript("window.BridgeChannelLink?.result("+id+",true,"+ms+")",null);},
    ()->page.evaluateJavascript("window.BridgeChannelLink?.result("+id+",false)",null));return "started";
  }
  if(cmd.startsWith("traffic:")&&cmd.substring(8).matches("[0-9]{1,6}")){
   long ms=Long.parseLong(cmd.substring(8));if(ms>120000)return "invalid";
   routeTraffic.put(origin,android.os.SystemClock.elapsedRealtime());times(d).put(origin,ms);return "ok";
  }
  if(cmd.equals("unreachable")){channelUnavailable();return "ok";}
  boolean prefer=cmd.startsWith("prefer:"),adaptive=cmd.startsWith("adaptive:");
  if(prefer||adaptive||cmd.startsWith("outage:")||cmd.startsWith("retry:")){
   if(!"manual".equals(prefs.getString(key,"auto"))&&cmd.length()<32768)try{
    JSONArray selection=new JSONArray(cmd.substring(cmd.indexOf(':')+1));List<String> urls=new ArrayList<>();
    boolean local=onWifi(),fromLan=DirectTransport.lan(origin);
    for(int i=0;i<selection.length();i++){
     String url=selection.getString(i);
     if(!url.equals(origin)&&(DirectTransport.lan(url)?local:fromLan&&!prefer))urls.add(url);
    }
    if(!adaptive||fromLan&&local)raceActive(web.getUrl(),!prefer&&!adaptive,null,false,urls,cmd.startsWith("outage:"));
   }catch(JSONException invalid){return "invalid";}
   return "ok";
  }
  if(pendingPeer!=null&&cmd.equals("ready:"+pendingPeer.nonce)){
   Peer next=pendingPeer;endPeerWindow();pendingPeer=null;
   if(next.commit.getAsBoolean())return "accepted";
   channelUnavailable();return "expired";
  }
  if(pendingPeer!=null&&cmd.equals("failed:"+pendingPeer.nonce)){
   endPeerWindow();rollbackPeer();Toast.makeText(this,L("信道暂不可达"),Toast.LENGTH_SHORT).show();return "ok";
  }
  return null;
 }
 private void channelUnavailable(){Toast.makeText(this,L("当前信道不可达，请手动切换连接信道"),Toast.LENGTH_LONG).show();}
 private boolean raceActive(String requested,boolean failure,String forced,boolean inspect){return raceActive(requested,failure,forced,inspect,null,false);}
 private boolean raceActive(String requested,boolean failure,String forced,boolean inspect,List<String> allowed,boolean notifyFailure){
  final String address=origin;final JSONObject d=GatewayChannels.record(prefs,address);
  if(d==null||web==null||!resumed||passwordLoginPending)return false;
  List<String> targets=addresses(address);if(forced!=null&&!targets.contains(forced))return false;
  if(allowed!=null)targets.retainAll(allowed);
  if(targets.isEmpty()){if(notifyFailure)channelUnavailable();return false;}
  if(inspect && inspectionGeneration==generation)return true;
  if(inspect)inspectionGeneration=generation;
  String net=address+"|"+getSystemService(android.net.ConnectivityManager.class).getActiveNetwork()+"|"+documentEpoch+"|"+targets;
  long now=android.os.SystemClock.elapsedRealtime();
  if(!inspect&&!notifyFailure&&forced==null&&net.equals(lastProbeNetwork)&&now-lastProbeMs<3000)return true;
  if(!inspect){lastProbeNetwork=net;lastProbeMs=now;}
  final int ticket=inspect?channelTicket:++channelTicket,screen=generation;
  boolean compare=!failure&&allowed!=null;boolean[] chosen={false};
  java.util.function.BooleanSupplier current=()->ticket==channelTicket&&screen==generation&&resumed&&origin.equals(address)&&web!=null;
  sweep(address,d,forced==null?targets:Collections.singletonList(forced),current,compare,(url,ms,select)->{
   web.evaluateJavascript("window.dispatchEvent(new Event('bridge-channel-sample'))",null);
   if(compare){
    String script="window.BridgeChannelLink?.sample("+JSONObject.quote(url)+","+ms+")";
    web.evaluateJavascript(script,accepted->{
     if(!chosen[0]&&select&&"true".equals(accepted)&&current.getAsBoolean()&&onWifi()){
      chosen[0]=true;moveChannel(address,d,url,requested,false,current,false);
     }
    });
    return;
   }
   if(inspect||!select)return;
   if(url.equals(address)&&pageReady)web.evaluateJavascript("window.BridgeChannelLink?.check()",null);
   if(!url.equals(address)){
    boolean started=moveChannel(address,d,url,requested,false,current,failure,accepted->{
     if(!accepted&&forced!=null&&current.getAsBoolean())channelUnavailable();
    });
    if(!started&&forced!=null&&current.getAsBoolean())
     Toast.makeText(this,L("未能验证此信道的登录，已保留当前连接"),Toast.LENGTH_LONG).show();
   }
  },()->{if(notifyFailure)channelUnavailable();else if(forced!=null)android.widget.Toast.makeText(this,L("信道暂不可达"),android.widget.Toast.LENGTH_SHORT).show();},()->{
   if(inspect&&inspectionGeneration==screen){inspectionGeneration=-1;if(web!=null)web.evaluateJavascript("window.dispatchEvent(new Event('bridge-channel-sample'))",null);}
  });
  return true;
 }
 private void openComputer(String address,String suffix){
  openComputer(address,suffix,true);
 }
 private void openComputer(String address,String suffix,boolean userRequested){
  userConnectionRequested=userRequested;
  if(GatewayURL.cloudArchive(address)){if(!openCloudNotification(address,null,"local"))message(L("云连接不可用，请从云服务重新连接"));return;}
  if(addresses(address).isEmpty()){manageComputer(address);return;}
  JSONObject d=GatewayChannels.record(prefs,address);if(d==null){connect(address+suffix);return;}
  clear();header(true);origin=address;status.setVisibility(View.VISIBLE);final int screen=generation;
  bar.removeAllViews();bar.setVisibility(View.VISIBLE);bar.addView(icon("ic_menu_monitor",L("返回电脑列表"),this::home),new LinearLayout.LayoutParams(dp(48),dp(48)));bar.addView(text(L("连接电脑"),18),new LinearLayout.LayoutParams(0,-2,1));ImageButton menu=icon("ic_more",L("电脑与聊天选项"),()->{});menu.setOnClickListener(v->gatewayMenu(v));bar.addView(menu,new LinearLayout.LayoutParams(dp(48),dp(48)));
  List<String> targets=addresses(address);
  if("manual".equals(prefs.getString(preferenceKey("channel-mode",address),"auto"))){
   targets.retainAll(Collections.singleton(address));
   if(targets.isEmpty()){home();manageComputer(address);return;}
  }
  Map<String,Long> progress=new HashMap<>();Set<String> loginRequired=new HashSet<>(),incomplete=new HashSet<>();
  status.setVisibility(View.GONE);LinearLayout panel=ui.column();panel.setGravity(Gravity.CENTER_VERTICAL);panel.setPadding(dp(24),0,dp(24),0);
  entryProgress=panel;root.addView(panel,new LinearLayout.LayoutParams(-1,0,1));TextView title=text(computerName(address),20);panel.addView(title);
  LinearLayout rows=ui.column();rows.setPadding(0,dp(12),0,0);panel.addView(rows);
  Runnable render=()->{rows.removeAllViews();for(String url:targets){
   LinearLayout line=new LinearLayout(ui.context);line.setGravity(Gravity.CENTER_VERTICAL);line.setBaselineAligned(false);
   TextView host=text(url,14);line.addView(host,new LinearLayout.LayoutParams(0,-2,1));
   Long ms=progress.get(url);TextView sample=text(loginRequired.contains(url)?L("需验证登录"):incomplete.contains(url)?L("连接未完成"):ms==null?L("连接中…"):ms<0?"○":ms+" ms",14);sample.setPadding(dp(10),0,0,0);line.addView(sample);line.setPadding(0,dp(5),0,dp(5));rows.addView(line);
  }};
  render.run();
  add(button(L("使用密码登录"),()->passwordLogin(address+suffix)),panel,12);
  add(button(L("重试"),()->openComputer(address,suffix,userRequested)),panel,12);
  add(button(L("返回电脑列表"),this::home),panel,0);
  java.util.function.BooleanSupplier visible=()->generation==screen&&resumed&&web==null&&origin.equals(address);
  java.util.function.BooleanSupplier current=()->visible.getAsBoolean()&&!offlinePages.showing();
  // Pausing cancels the probe pool. Only restart the same unfinished selection.
  pendingEntryRecovery=()->{if(current.getAsBoolean()&&entryProgress==panel&&saved().contains(address))openComputer(address,suffix,userRequested);};
  DeviceBinding.Credential probedRoot=DeviceBinding.load(this,GatewayChannels.vault(d.optString("deviceId")));
  java.util.function.BooleanSupplier bindingUnchanged=()->{
   DeviceBinding.Credential live=DeviceBinding.load(this,GatewayChannels.vault(d.optString("deviceId")));
   return probedRoot!=null&&live!=null&&live.cookie().equals(probedRoot.cookie());
  };
  boolean[] moved={false};ArrayDeque<String> verified=new ArrayDeque<>();Set<String> attempted=new HashSet<>();
  Runnable advance=new Runnable(){public void run(){
   if(!current.getAsBoolean()||moved[0])return;
   if(!bindingUnchanged.getAsBoolean()){
    while(!verified.isEmpty())incomplete.add(verified.removeFirst());render.run();return;
   }
   while(!verified.isEmpty()){
    String url=verified.removeFirst();if(attempted.contains(url))continue;attempted.add(url);moved[0]=true;
    if(url.equals(address)){connect(address+suffix);return;}
    boolean started=moveChannel(address,d,url,address+suffix,true,current,false,accepted->{
     if(!accepted&&current.getAsBoolean()){moved[0]=false;incomplete.add(url);render.run();this.run();}
    });
    if(started)return;
    moved[0]=false;loginRequired.add(url);render.run();
   }
  }};
  if(targets.contains(address)&&"/".equals(suffix)&&saved().contains(address)){
   final int opening=directOpening;
   watchSavedArchive(address,()->current.getAsBoolean()&&!moved[0]&&entryProgress==panel&&directOpening==opening&&
     gatewayPopup==null&&saved().contains(address)&&bindingUnchanged.getAsBoolean()&&addresses(address).contains(address),
     ()->offlinePages.list(address,true,visible,()->{}));
  }
  sweep(address,d,targets,current,(url,ms,select)->{
   progress.put(url,ms);render.run();
   if(ms>=0&&!attempted.contains(url)&&!verified.contains(url))verified.addLast(url);
   advance.run();
  },()->{offlinePages.list(address,true,visible,()->{if(current.getAsBoolean()&&targets.contains(address))connect(address+suffix);});},()->{
   if(current.getAsBoolean()){for(String url:targets)progress.putIfAbsent(url,-1L);render.run();}
  });
 }
 private final Map<String,String> channelCookieOwners=new HashMap<>();
 private boolean moveChannel(String address,JSONObject d,String next,String requested,boolean opening,java.util.function.BooleanSupplier current,boolean failure){
  return moveChannel(address,d,next,requested,opening,current,failure,accepted->{});
 }
 private boolean moveChannel(String address,JSONObject d,String next,String requested,boolean opening,java.util.function.BooleanSupplier current,boolean failure,java.util.function.Consumer<Boolean> settled){
  String id=d.optString("deviceId"),anchor=d.optString("anchor");
  DeviceBinding.Credential primary=DeviceBinding.load(this,GatewayChannels.vault(id));
  if(primary==null||!current.getAsBoolean()||!EventClient.cookieName(address).equals(primary.name))return false;
  final int ticket=channelTicket;
  java.util.function.BooleanSupplier rooted=()->{
   DeviceBinding.Credential live=DeviceBinding.load(this,GatewayChannels.vault(id));JSONObject record=GatewayChannels.record(prefs,address);
   return live!=null&&live.cookie().equals(primary.cookie())&&record!=null&&
    id.equals(record.optString("deviceId"))&&anchor.equals(record.optString("anchor"))&&
    anchor.equals(prefs.getString("channel-anchor:"+id,anchor));
  };
  java.util.function.BooleanSupplier valid=()->current.getAsBoolean()&&ticket==channelTicket&&rooted.getAsBoolean()&&addresses(address).contains(next);
  try{
   String nextToken=GatewayChannels.token(primary.token,anchor,next),nextCookie=primary.name+"="+nextToken;
   CookieManager store=CookieManager.getInstance();
   String sourceCookie=EventClient.sessionCookie(store.getCookie(DirectTransport.secure(address)+"/"),address);
   if(!opening&&sourceCookie.isEmpty())return false;
   String existing=BindingSelection.cookie(store.getCookie(DirectTransport.secure(next)+"/"),primary.name);
   String secureAddress="https://"+new java.net.URI(next).getRawAuthority()+"/";
   String stored=BindingSelection.cookie(store.getCookie(secureAddress),primary.name);
   DeviceBinding.Credential retained=DeviceBinding.load(this,next);
   Set<String> aliases=new HashSet<>(GatewayChannels.endpoints(d));aliases.add(address);aliases.add(next);aliases.add(anchor);
   Set<String> known=new HashSet<>();
   for(String alias:aliases){
    known.add(primary.name+"="+GatewayChannels.token(primary.token,anchor,alias));
    DeviceBinding.Credential saved=DeviceBinding.load(this,alias);
    if(id.equals(GatewayChannels.identity(this,prefs,alias))&&saved!=null&&saved.name.equals(primary.name))known.add(saved.cookie());
   }
   String identity=GatewayChannels.identity(this,prefs,next);
   if((!identity.isEmpty()&&!identity.equals(id))||(retained!=null&&!retained.name.equals(primary.name))||
      (!stored.isEmpty()&&!known.contains(stored))||(!existing.isEmpty()&&!known.contains(existing))||(!sourceCookie.isEmpty()&&!known.contains(sourceCookie))){
    return false;
   }
   String base=opening?address:pageOrigin;
   if(requested==null||!GatewayURL.sameOrigin(requested,base))return false;
   final String destination=next+requested.substring(base.length());
   boolean shared=new java.net.URI(address).getHost().equals(new java.net.URI(next).getHost())&&GatewayURL.cookiePath(address).equals("/");
   String expectedSource=shared?nextCookie:sourceCookie;
   java.util.function.BooleanSupplier written=()->nextCookie.equals(BindingSelection.cookie(store.getCookie(DirectTransport.secure(next)+"/"),primary.name))&&
    expectedSource.equals(EventClient.sessionCookie(store.getCookie(DirectTransport.secure(address)+"/"),address));
   String retainedCookie=retained==null?"":retained.cookie(),owner=UUID.randomUUID().toString();
   String targetKey=primary.name+"\n"+new java.net.URI(next).getHost()+"\n/",sourceKey=primary.name+"\n"+new java.net.URI(address).getHost()+"\n"+GatewayURL.cookiePath(address);
   Runnable release=()->{for(String key:new String[]{targetKey,sourceKey})if(owner.equals(channelCookieOwners.get(key)))channelCookieOwners.remove(key);};
   java.util.function.BooleanSupplier owned=()->owner.equals(channelCookieOwners.get(targetKey))&&owner.equals(channelCookieOwners.get(sourceKey));
   Runnable rollback=()->{
    DeviceBinding.Credential live=DeviceBinding.load(this,next);
    if(!rooted.getAsBoolean()||!owner.equals(channelCookieOwners.get(targetKey))||!written.getAsBoolean()||!retainedCookie.equals(live==null?"":live.cookie())){release.run();return;}
    // A failed handoff must not restore a legacy login's plaintext scope.
    store.setCookie(secureAddress,(stored.isEmpty()?primary.name+"=; Max-Age=0":stored+"; Max-Age=34560000")+
      "; Path=/; HttpOnly; SameSite=Strict; Secure",ignored->{});
    release.run();
   };
   if(!valid.getAsBoolean())return false;
   channelCookieOwners.put(targetKey,owner);channelCookieOwners.put(sourceKey,owner);
   store.setCookie(secureAddress,nextCookie+"; Path=/; HttpOnly; SameSite=Strict; Secure; Max-Age=34560000",ok->{
    if(!ok||!valid.getAsBoolean()||!owned.getAsBoolean()||!written.getAsBoolean()){rollback.run();settled.accept(false);return;}
    java.util.function.BooleanSupplier commit=()->{
     DeviceBinding.Credential live=DeviceBinding.load(this,next);
     if(!valid.getAsBoolean()||!owned.getAsBoolean()||!written.getAsBoolean()||!retainedCookie.equals(live==null?"":live.cookie())){rollback.run();return false;}
     try{DeviceBinding.save(this,next,primary.name,nextToken);}catch(Exception e){rollback.run();return false;}
     SharedPreferences.Editor edit=prefs.edit();Set<String> all=saved();all.remove(address);all.add(next);
     JSONObject latest=GatewayChannels.record(prefs,address);
     edit.putStringSet("origins",all).putString("channels:"+next,(latest==null?d:latest).toString()).putString("cookieName:"+next,primary.name);
     for(String prefix:new String[]{"notificationsMuted:","computer-name:"}){Object v=prefs.getAll().get(prefix+address);if(v instanceof String)edit.putString(prefix+next,(String)v);if(v instanceof Boolean)edit.putBoolean(prefix+next,(Boolean)v);}
     try{NotificationCheckpoint cp=NotificationCheckpoint.restore(prefs.getString("notificationCheckpoint:"+address,null),EventClient.tokenValue(sourceCookie));if(!cp.stream.isEmpty())edit.putString("notificationCheckpoint:"+next,cp.encode(nextToken));}catch(Exception ignored){}
     edit.putString("active",next).apply();offlineBridge.linkRoute(address,next);EventClient.setName(next,primary.name);MonitorService.bindingsChanged();
     release.run();
     if(opening||!pageReady){connect(destination);arrivingVia=next;}
     else {origin=next;changedChannel(next);}
     return true;
    };
    if(opening||!pageReady)settled.accept(commit.getAsBoolean());
    else {
     Peer peer=new Peer(next,id,commit,rollback);rollbackPeer();pendingPeer=peer;
     if(directBase!=null){
      final WebView view=web;String local=directBase;
      DirectTransport.stage(local,next,nextCookie,peer.nonce,()->{
       if(pendingPeer==peer&&web==view&&local.equals(directBase)&&valid.getAsBoolean())
        view.evaluateJavascript("window.BridgeChannelLink?.prepare("+JSONObject.quote(next)+","+JSONObject.quote(peer.nonce)+","+JSONObject.quote(peer.device)+")",null);
       else if(pendingPeer==peer){rollbackPeer();settled.accept(false);}
      },()->{if(pendingPeer==peer){rollbackPeer();settled.accept(false);}});
      homeHandler.postDelayed(()->{if(pendingPeer==peer){rollbackPeer();settled.accept(false);}},12000);
      return;
     }
     if(!next.equals(pageOrigin)){
      web.getSettings().setSupportMultipleWindows(true);web.getSettings().setJavaScriptCanOpenWindowsAutomatically(true);
     }
     homeHandler.postDelayed(()->{if(pendingPeer==peer){endPeerWindow();pendingPeer=null;peer.rollback.run();settled.accept(false);}},12000);
     web.evaluateJavascript("window.BridgeChannelLink?.prepare("+JSONObject.quote(next)+","+JSONObject.quote(peer.nonce)+","+JSONObject.quote(peer.device)+")",null);
    }
   });
   return true;
  }catch(Exception ignored){return false;}
 }
 private void rollbackPeer(){Peer peer=pendingPeer;pendingPeer=null;if(peer!=null)peer.rollback.run();}
 private LinearLayout entryProgress;
 private void hideEntryProgress(){if(entryProgress!=null&&entryProgress.getParent() instanceof ViewGroup)((ViewGroup)entryProgress.getParent()).removeView(entryProgress);entryProgress=null;}
 private String directBase;
 private int directOpening;
 private String pageOrigin="";private boolean pageReady,passwordLoginPending;
 private static final class Peer{
  final String next,device,nonce=UUID.randomUUID().toString();final java.util.function.BooleanSupplier commit;final Runnable rollback;
  boolean opened;
  Peer(String next,String device,java.util.function.BooleanSupplier commit,Runnable rollback){this.next=next;this.device=device;this.commit=commit;this.rollback=rollback;}
  boolean matches(String url){return (next+"/mobile-channel#"+nonce).equals(url);}
 }
 private Peer pendingPeer;
 private final Set<WebView> peerViews=new HashSet<>();
 private void closePeer(WebView peer){
  if(!peerViews.remove(peer))return;
  if(peer.getParent() instanceof ViewGroup)((ViewGroup)peer.getParent()).removeView(peer);peer.stopLoading();peer.destroy();
 }
 private void endPeerWindow(){if(web!=null){web.getSettings().setJavaScriptCanOpenWindowsAutomatically(false);web.getSettings().setSupportMultipleWindows(false);}}
 private boolean openPeer(WebView parent,Message reply){
  Peer p=pendingPeer;
  if(parent!=web||p==null||p.opened||!resumed||!GatewayURL.sameOrigin(parent.getUrl(),pageOrigin))return false;
  p.opened=true;String from=pageOrigin;
  WebView child=new WebView(ui.context);WebSettings settings=child.getSettings();settings.setJavaScriptEnabled(true);settings.setAllowFileAccess(false);settings.setAllowContentAccess(false);settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
  settings.setUserAgentString(parent.getSettings().getUserAgentString());CookieManager.getInstance().setAcceptThirdPartyCookies(child,false);
  child.setFocusable(false);child.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);child.setAlpha(0.01f);
  ((FrameLayout)parent.getParent()).addView(child,0,new FrameLayout.LayoutParams(1,1));peerViews.add(child);
  child.setWebViewClient(new WebViewClient(){
   @Override public boolean shouldOverrideUrlLoading(WebView view,WebResourceRequest request){return !request.isForMainFrame()||!p.matches(request.getUrl().toString());}
   @Override public void onPageFinished(WebView view,String url){
    if(pendingPeer!=p||!p.matches(url)||!url.equals(view.getUrl()))return;
    try{view.evaluateJavascript(MobileWebScripts.route(getAssets())+";window.BridgeChannelLink.worker("+JSONObject.quote(from)+","+JSONObject.quote(p.nonce)+","+JSONObject.quote(p.device)+")",null);}catch(java.io.IOException ignored){}
   }
  });
  child.setWebChromeClient(new WebChromeClient(){@Override public void onCloseWindow(WebView view){view.post(()->closePeer(view));}});
  ((WebView.WebViewTransport)reply.obj).setWebView(child);reply.sendToTarget();parent.post(()->{if(pendingPeer==p)endPeerWindow();});return true;
 }
 private void clearChannels(String address){
  JSONObject known=GatewayChannels.record(prefs,address);
  uu.remove(known==null?UURemote.device(prefs.getString("cookieName:"+address,"")):known.optString("deviceId"));
  JSONObject record=GatewayChannels.record(prefs,address);prefs.edit().remove(preferenceKey("disabled-channels",address)).remove(preferenceKey("channel-mode",address)).apply();if(record==null)return;
  String id=record.optString("deviceId");channelTicket++;
  DeviceBinding.clear(this,GatewayChannels.vault(id));prefs.edit().remove("name:"+id).apply();
  SharedPreferences.Editor e=prefs.edit().remove("channel-anchor:"+id);
  for(String key:prefs.getAll().keySet())if(key.startsWith("channels:")){
   String alias=key.substring(9);JSONObject d=GatewayChannels.record(prefs,alias);
   if(d!=null&&id.equals(d.optString("deviceId"))){
    DeviceBinding.clear(this,alias);e.remove(key).remove("connection:"+alias);
    String name=EventClient.cookieName(alias);CookieManager.getInstance().setCookie(alias+"/",name+"=; Path=/; Max-Age=0"+(alias.startsWith("https://")?"; Secure":""));EventClient.forget(alias);
   }
  }
  e.apply();
 }
 private String activeChannel(String address){
  JSONObject current=GatewayChannels.record(prefs,address);
  if(current!=null)for(String saved:saved()){JSONObject d=GatewayChannels.record(prefs,saved);if(d!=null&&current.optString("deviceId").equals(d.optString("deviceId")))return saved;}
  return address;
 }
 private LinearLayout root,bar;private WebView web;private String origin="";private TextView status;private SystemBars systemBars;
 android.content.SharedPreferences prefs;private final ExecutorService worker=Executors.newSingleThreadExecutor();
 private final ExecutorService probes=Executors.newFixedThreadPool(3);
 private Future<?> connectionTask;private Runnable connectionDeadline;
 private final Handler homeHandler=new Handler(Looper.getMainLooper());
 private final Map<String,TextView> homeStates=new LinkedHashMap<>();
 private final Map<String,LinearLayout> homeNotifications=new LinkedHashMap<>();
 private final Map<String,android.graphics.Bitmap> clientIcons=new HashMap<>();
 private final List<GatewayProbe> homeProbes=new ArrayList<>();
 private final List<Future<?>> probeTasks=new ArrayList<>();
 private int probeGeneration;private boolean resumed;
 private ConnectionDiscovery routeDiscovery;private boolean routeAttempted;private String pendingStorage;
 private final Runnable homeRefresh=()->checkComputers();
 private long homeBackAt;private Toast exitToast;
 private final ExecutorService downloads=Executors.newSingleThreadExecutor();
 private FrameLayout screen;private DownloadCard downloadCard;private ArtifactDownload.Task downloadTask,choosingDownload;private UpdateInstallSession updateSession;private boolean savingDownload,openingDownload,restoringUpdate,autoInstallUpdate;
 private String choosingUpdateFile;private Bundle pendingSaveResult;
 private GatewayUpdate preparingUpdate;
 private ServiceConnection monitor;private ValueCallback<Uri[]> files;private WebView fileView;private int fileGeneration;private int generation;private int navigationRequest;private boolean authLossAttempted;
 private UURemote uu;
 private String uuAvailability="checking";
 private SettingsPage settingsPage;private SettingsUi ui;private ImageButton chatMenu;
 private int pageColor(){return ui.dark?ui.page:0xfff5f5f3;}
 private int textColor(){return ui.dark?ui.text:0xff202124;}
 private int mutedColor(){return ui.dark?ui.muted:0xff777b80;}
 int homeMutedColor(){return ui.dark?ui.muted:0xff62666b;}
 private int surfaceColor(){return ui.dark?ui.surface:0xffffffff;}
 private int buttonColor(){return ui.dark?ui.pressed:0xfff4f5f7;}
 private void syncWebTheme(){if(web!=null&&GatewayURL.sameOrigin(web.getUrl(),pageOrigin))web.evaluateJavascript("window.BridgeNativeTheme={theme:"+JSONObject.quote(SettingsUi.theme(this))+",dark:"+ui.dark+"};document.dispatchEvent(new Event(\"bridge-native-theme\"));",null);}
 private void applyTheme(){
  dismissGatewayMenu();
  ui=new SettingsUi(SettingsUi.themed(this));root.setBackgroundColor(pageColor());status.setTextColor(mutedColor());
  if(web==null){if(!offlinePages.showing())home();}else{web.setBackgroundColor(pageColor());if(chatMenu!=null)chatMenu.setColorFilter(textColor());syncWebTheme();}
 }
 @Override public void onSharedPreferenceChanged(SharedPreferences preferences,String key){
  if("settingsTheme".equals(key))applyTheme();
  if("language".equals(key)){
   if(web!=null&&GatewayURL.sameOrigin(web.getUrl(),pageOrigin)){
    web.evaluateJavascript("window.BridgeNativeLanguage?.apply("+JSONObject.quote(offlineLanguage())+")",null);
    if(chatMenu!=null)chatMenu.setContentDescription(L("电脑与聊天选项"));
   }else if(web==null&&!offlinePages.showing()&&entryProgress==null)home();
   renderDownload();
  }
  if(AppUpdateNotifications.AVAILABLE.equals(key))maybeAppUpdate();
 }
 private AlertDialog appUpdatePrompt;
 @Override public void onWindowFocusChanged(boolean focused){super.onWindowFocusChanged(focused);
  if(focused)resumeVoiceLibrary();
  if(focused&&prefs!=null)maybeAppUpdate();}
 private void resumeVoiceLibrary(){
  if(voiceLibrary==null||web==null||!resumed||!pageReady||!web.hasWindowFocus()||
     navigationFailed||connectionError!=null||!GatewayURL.isChatPage(web.getUrl(),pageOrigin))return;
  web.evaluateJavascript("window.BridgeVoiceDevice?.resume?.()",null);
  voiceLibrary.resume();
 }
 void maybeAppUpdate(){
  if(!resumed||isFinishing()||isDestroyed()||!hasWindowFocus()||appUpdatePrompt!=null||!AppUpdateNotifications.pending(this))return;
  // Never place an update dialog over a chat, its draft, or a permission card.
  if(web!=null||settingsPage!=null&&settingsPage.isShowing()){AppUpdateNotifications.notifyPending(this);return;}
  showAppUpdate();
 }
 void showAppUpdate(){
  MobileRelease release=AppUpdateNotifications.available(this);if(release!=null)showAppUpdateRelease(release,null);
 }
 void showAppUpdateRelease(MobileRelease release,SettingsPage parent){
  if(appUpdatePrompt!=null||isFinishing()||isDestroyed())return;
  LinearLayout content=column();
  ScrollView notes=new ScrollView(ui.context);TextView body=text(release.notes,16);
  body.setPadding(dp(22),dp(12),dp(22),dp(12));notes.addView(body);
  content.addView(notes,new LinearLayout.LayoutParams(-1,-2,1));
  LinearLayout actions=new LinearLayout(ui.context);actions.setOrientation(LinearLayout.HORIZONTAL);actions.setGravity(Gravity.CENTER_VERTICAL|Gravity.END);actions.setPadding(dp(8),dp(4),dp(8),dp(8));
  HorizontalScrollView actionStrip=new HorizontalScrollView(ui.context){
   private int fittedWidth;
   @Override protected void onMeasure(int widthSpec,int heightSpec){
    super.onMeasure(widthSpec,heightSpec);
    if(getMeasuredWidth()==fittedWidth)return;
    fittedWidth=getMeasuredWidth();
    // Fit ordinary narrow dialogs first. At accessibility sizes keep the row scrollable.
    for(int size=14;size>=12;size--){
     for(int i=0;i<actions.getChildCount();i++)((Button)actions.getChildAt(i)).setTextSize(size);
     super.onMeasure(widthSpec,heightSpec);
     if(actions.getMeasuredWidth()<=fittedWidth)break;
    }
   }
  };
  actionStrip.setFillViewport(true);actionStrip.addView(actions,new FrameLayout.LayoutParams(-1,-2));
  content.addView(actionStrip,new LinearLayout.LayoutParams(-1,-2));
  String title=L("发现新版本")+" "+release.version;
  AlertDialog.Builder builder=new AlertDialog.Builder(ui.context).setView(content);
  LinearLayout header=null;
  if(parent==null)builder.setTitle(title);
  else{
   header=new LinearLayout(ui.context);header.setGravity(Gravity.CENTER_VERTICAL);header.setPadding(dp(22),dp(12),dp(8),0);
   header.addView(text(title,20),new LinearLayout.LayoutParams(0,-2,1));
   builder.setCustomTitle(header);
  }
  AlertDialog prompt=builder.create();
  if(parent!=null){
   ImageButton refresh=icon("ic_menu_refresh_cw",L("检查更新"),()->{prompt.dismiss();parent.checkUpdate();});
   refresh.setTooltipText(L("检查更新"));
   header.addView(refresh,new LinearLayout.LayoutParams(dp(48),dp(48)));
  }
  String[] labels={"GitHub Releases ↗",L("更新"),L("跳过")};int[] ids={android.R.id.button2,android.R.id.button1,android.R.id.button3};
  Runnable[] next={()->openUpdateUrl(release.page()),()->chooseUpdateDownload(release,parent),()->AppUpdateNotifications.skip(this,release)};
  for(int i=0;i<labels.length;i++){
   Button action=new Button(ui.context);action.setId(ids[i]);action.setText(labels[i]);action.setAllCaps(false);action.setTextSize(14);action.setTextColor(i==2?ui.muted:ui.accent);action.setSingleLine(true);
   action.setMinimumWidth(dp(48));action.setMinWidth(dp(48));action.setMinHeight(dp(48));action.setPadding(dp(4),0,dp(4),0);
   final Runnable click=next[i];ui.clickable(action,()->{prompt.dismiss();click.run();});
   actions.addView(action,new LinearLayout.LayoutParams(-2,-2));
  }
  appUpdatePrompt=prompt;prompt.setOnDismissListener(d->appUpdatePrompt=null);prompt.show();
  // The system dialog background already insets the surface on most phones.
  Window window=prompt.getWindow();View frame=window.getDecorView();
  int inset=frame.getPaddingLeft()+frame.getPaddingRight();
  int width=root.getWidth()>0?root.getWidth():getResources().getDisplayMetrics().widthPixels;
  window.setLayout(Math.min(dp(560)+inset,width-Math.max(0,dp(24)-inset)),ViewGroup.LayoutParams.WRAP_CONTENT);
  AppUpdateNotifications.shown(this,release);AppUpdateNotifications.clear(this);
 }
 void toggleAppUpdateNotifications(){
  boolean enabled=!prefs.getBoolean(AppUpdateNotifications.ENABLED,true);
  prefs.edit().putBoolean(AppUpdateNotifications.ENABLED,enabled).apply();
  if(!enabled)AppUpdateNotifications.clear(this);
  MonitorService.refreshAppUpdates();if(enabled)maybeAppUpdate();
 }
 String L(String value){return MobileStrings.text(this,value);}
 int dp(int n){return (int)(getResources().getDisplayMetrics().density*n);}
 TextView text(String value,int size){TextView t=new TextView(ui.context);t.setText(value);t.setTextSize(size);t.setTextColor(textColor());t.setPadding(0,dp(5),0,dp(5));return t;}
 android.graphics.drawable.GradientDrawable background(int color,int radius){android.graphics.drawable.GradientDrawable d=new android.graphics.drawable.GradientDrawable();d.setColor(color);d.setCornerRadius(dp(radius));return d;}
 Button button(String value,Runnable action){Button b=new Button(ui.context);b.setText(value);b.setTextSize(16);b.setTextColor(textColor());b.setAllCaps(false);b.setMinHeight(dp(54));b.setStateListAnimator(null);b.setElevation(0);b.setTranslationZ(0);b.setPadding(dp(18),dp(10),dp(18),dp(10));android.graphics.drawable.GradientDrawable face=background(buttonColor(),12);b.setBackground(new android.graphics.drawable.RippleDrawable(android.content.res.ColorStateList.valueOf(ui.dark?ui.pressed:0x18202124),face,null));b.setOnClickListener(v->action.run());return b;}
 LinearLayout column(){LinearLayout c=new LinearLayout(ui.context);c.setOrientation(1);return c;}
 void add(View v,LinearLayout parent,int bottom){LinearLayout.LayoutParams p=new LinearLayout.LayoutParams(-1,-2);p.bottomMargin=dp(bottom);parent.addView(v,p);}
 LinearLayout card(){LinearLayout c=column();c.setPadding(dp(20),dp(16),dp(20),dp(16));c.setBackground(background(surfaceColor(),22));return c;}
 ImageButton icon(String name,String description,Runnable action){ImageButton b=new ImageButton(ui.context);b.setImageResource(getResources().getIdentifier(name,"drawable",getPackageName()));b.setColorFilter(textColor());b.setContentDescription(description);b.setPadding(dp(12),dp(12),dp(12),dp(12));android.util.TypedValue ripple=new android.util.TypedValue();ui.context.getTheme().resolveAttribute(android.R.attr.selectableItemBackgroundBorderless,ripple,true);b.setBackgroundResource(ripple.resourceId);b.setOnClickListener(v->action.run());return b;}
 void header(boolean chat){bar.setVisibility(chat?View.GONE:View.VISIBLE);if(chat)return;bar.removeAllViews();ImageView logo=new ImageView(ui.context);logo.setImageResource(getResources().getIdentifier("ic_bridge","drawable",getPackageName()));LinearLayout.LayoutParams lp=new LinearLayout.LayoutParams(dp(30),dp(30));lp.setMarginEnd(dp(8));bar.addView(logo,lp);TextView title=text("Codex Bridge",18);title.setTypeface(null,android.graphics.Typeface.BOLD);bar.addView(title,new LinearLayout.LayoutParams(0,-2,1));bar.addView(icon("ic_bell",L("通知收件箱"),this::inbox),new LinearLayout.LayoutParams(dp(48),dp(48)));bar.addView(icon("ic_settings",L("手机设置"),this::settings),new LinearLayout.LayoutParams(dp(48),dp(48)));}
 void webAction(String selector){if(web!=null&&GatewayURL.sameOrigin(web.getUrl(),pageOrigin))web.evaluateJavascript("document.querySelector("+JSONObject.quote(selector)+")?.click()",null);}
 void rememberConnection(){
  if(passwordLoginPending)return;
  final int document=documentEpoch;
  if(cloudView){
   if(cloudDownloadGrant==null)return;
   final String address=origin,archive=cloudArchiveOrigin;final int ticket=generation;final CloudDownloadGrant grant=cloudDownloadGrant;
   worker.execute(()->{try{JSONObject auth=EventClient.request(address,"/api/auth",null,null,grant::authorize);runOnUiThread(()->{
    if(ticket==generation&&document==documentEpoch&&cloudView&&grant==cloudDownloadGrant&&pageReady&&!recentDocumentFailed&&!navigationFailed&&web!=null&&GatewayURL.isChatPage(web.getUrl(),pageOrigin)&&auth.optBoolean("authenticated")){
     String id=DisplayStorage.gateway(auth),key="display-gateway:"+archive;
     if(!id.isEmpty()&&GatewayURL.cloudArchive(archive)&&!id.equals(prefs.getString(key,""))){
      prefs.edit().putString(key,id).apply();
      web.evaluateJavascript("document.dispatchEvent(new Event('bridge-display-identity'))",null);
     }
     rememberSuccessfulConnection(archive);
    }
   });}catch(Exception ignored){}});
   return;
  }
  final String address=origin;final int ticket=generation;final String snapshot=CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/");
  worker.execute(()->{try{JSONObject auth=EventClient.request(address,"/api/auth",null,null);String name=auth.optString("cookieName","codex_mobile_session");String binding=BindingSelection.cookie(CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),name);JSONObject data=ConnectionDiscovery.optionalDescriptor(auth,binding);
   GatewayChannels.Enrollment enrollment=auth.optBoolean("authenticated")&&auth.optBoolean("trustedDevice")?GatewayChannels.enroll(this,prefs,address,auth.optJSONObject("mobileRoutes"),name,EventClient.tokenValue(binding)):null;
   runOnUiThread(()->{String current=BindingSelection.match(snapshot,CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),name);
    if(ticket!=generation||!saved().contains(address)||current.isEmpty()||!binding.equals(current))return;
    if(auth.optBoolean("authenticated")){
     if(document==documentEpoch&&pageReady&&!recentDocumentFailed&&!navigationFailed&&web!=null&&GatewayURL.isChatPage(web.getUrl(),pageOrigin))rememberSuccessfulConnection(address);
     prefs.edit().putString("cookieName:"+address,name).apply();
     if(address.equals(arrivingVia)){changedChannel(address);arrivingVia=null;}
    }
    if(auth.optBoolean("authenticated")&&auth.optBoolean("trustedDevice")&&DeviceBinding.name(name))try{DeviceBinding.save(this,address,name,EventClient.tokenValue(current));}catch(Exception ignored){}
    else if(!auth.optBoolean("authenticated")&&!auth.has("deviceConfirmation")){
     offlineBridge.status(address,OfflineBridge.rejection(auth.optString("authStatus")));
     DeviceBinding.clear(this,address);
    }
    if(enrollment!=null){try{
     JSONObject channels=enrollment.descriptor;String id=channels.getString("deviceId"),vault=GatewayChannels.vault(id);
     DeviceBinding.Credential live=DeviceBinding.load(this,vault);
     if((live==null&&enrollment.previous==null)||(live!=null&&enrollment.previous!=null&&live.token.equals(enrollment.previous.token))){
      boolean replaced=live==null||!live.token.equals(enrollment.root.token)||!live.name.equals(enrollment.root.name);
      if(replaced)DeviceBinding.save(this,vault,enrollment.root.name,enrollment.root.token);
      live=DeviceBinding.load(this,vault);
      if(live!=null&&live.token.equals(enrollment.root.token)){
       Set<String> entries=saved();SharedPreferences.Editor edit=prefs.edit();Set<String> migrated=new HashSet<>();
       List<String> aliases=new ArrayList<>(entries);aliases.remove(address);aliases.add(address);
       long legacyRecent=prefs.getLong("last-opened:"+id,0),connectedRecent=prefs.getLong("recent-connected:"+id,0);
       for(String other:aliases)if(id.equals(GatewayChannels.identity(this,prefs,other))||other.equals(address)){
        legacyRecent=Math.max(legacyRecent,prefs.getLong("last-opened:"+other,0));
        connectedRecent=Math.max(connectedRecent,prefs.getLong("recent-connected:"+other,0));
        for(String key:new String[]{"name:","channel-mode:","disabled-channels:"})if(!prefs.contains(key+id)&&prefs.contains(key+other)&&migrated.add(key)){
         Object value=prefs.getAll().get(key+other);if(value instanceof String)edit.putString(key+id,(String)value);
         if(value instanceof Set)edit.putStringSet(key+id,new HashSet<>((Set<String>)value));
        }
       }
       entries.removeIf(other->!other.equals(address)&&id.equals(GatewayChannels.identity(this,prefs,other)));
       edit.putString("channels:"+address,channels.toString()).putString("channel-anchor:"+id,channels.getString("anchor")).putStringSet("origins",entries).putLong("last-opened:"+id,legacyRecent).putLong("recent-connected:"+id,connectedRecent).apply();
       if(replaced){manifestReads.remove(id);MonitorService.bindingsChanged();}
       JSONArray unbound=channels.optJSONArray("unbound");
       if(unbound!=null&&unbound.length()>0)refreshRoutes(address,channels,address,enrollment.root);
      }
     }
    }catch(Exception ignored){}}
    JSONObject computer=auth.optJSONObject("computer");
    String platform=computer==null?"":computer.optString("platform");
    uu.scope=auth.optBoolean("authenticated")&&("Windows".equals(platform)||"Darwin".equals(platform))?UURemote.device(name):"";
    uuAvailability=!uu.scope.isEmpty()?"ready":auth.optBoolean("authenticated")&&!platform.isEmpty()?"unsupported":"unavailable";
    if(web!=null)web.evaluateJavascript("window.BridgeUURemote?.refresh()",null);
    if(web!=null&&origin.equals(address)&&GatewayChannels.record(prefs,address)!=null)
     web.evaluateJavascript("window.BridgeMobileChannels?.bound();window.dispatchEvent(new Event('bridge-channel-sample'))",null);
    if(data!=null)prefs.edit().putString("connection:"+address,data.toString()).apply();else prefs.edit().remove("connection:"+address).apply();});
  }catch(Exception ignored){runOnUiThread(()->{if(ticket==generation&&address.equals(origin)){uuAvailability="unavailable";if(web!=null)web.evaluateJavascript("window.BridgeUURemote?.refresh()",null);}});}});
 }
 void loadWithRecovery(String address,String url,WebView current,int ticket){
  if(ticket!=generation||web!=current||!address.equals(origin)||!saved().contains(address))return;
  final String before=EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),address);
  if(connectionTask!=null)connectionTask.cancel(true);
  final DeviceBinding.Credential saved=DeviceBinding.load(this,address);
  if(saved==null||saved.cookie().equals(before)){current.loadUrl(url);return;}
  connectionTask=worker.submit(()->{
   if(ticket!=generation||Thread.currentThread().isInterrupted())return;
   boolean recover=false;
   if(saved!=null&&!saved.cookie().equals(before)){
    Boolean existing=before.isEmpty()?false:DeviceBinding.verify(address,new DeviceBinding.Credential(before.substring(0,before.indexOf('=')),before.substring(before.indexOf('=')+1)));
    if(Boolean.FALSE.equals(existing)){
     Boolean valid=DeviceBinding.verify(address,saved);
     if(Boolean.TRUE.equals(valid))recover=true;
     else if(Boolean.FALSE.equals(valid)){DeviceBinding.Credential latest=DeviceBinding.load(this,address);if(latest!=null&&latest.cookie().equals(saved.cookie()))DeviceBinding.clear(this,address);}
    }
   }
   final boolean restore=recover;runOnUiThread(()->{
    if(ticket!=generation||web!=current||!address.equals(origin)||!saved().contains(address)||connectionError!=null||offlinePages.showing())return;
    DeviceBinding.Credential latest=DeviceBinding.load(this,address);
    if(!restore||latest==null||!latest.cookie().equals(saved.cookie())||!before.equals(EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),address))){current.loadUrl(url);return;}
    EventClient.setName(address,saved.name);
    CookieManager.getInstance().setCookie(address+"/",saved.cookie()+"; Path="+GatewayURL.cookiePath(address)+"; HttpOnly; SameSite=Strict; Max-Age=34560000"+(address.startsWith("https://")?"; Secure":""),ok->{
     DeviceBinding.Credential retained=DeviceBinding.load(this,address);
     if(ticket!=generation||web!=current||!address.equals(origin)||!saved().contains(address)||connectionError!=null||offlinePages.showing()||retained==null||!retained.cookie().equals(saved.cookie())){if(ok&&CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/")!=null&&CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/").contains(saved.cookie()))CookieManager.getInstance().setCookie(address+"/",saved.name+"=; Path="+GatewayURL.cookiePath(address)+"; Max-Age=0");return;}
     if(ok){prefs.edit().putString("cookieName:"+address,saved.name).apply();CookieManager.getInstance().flush();MonitorService.bindingsChanged();}
     current.loadUrl(url);
    });
   });
  });
 }
 void recoverConnection(String requested){if(cloudView)return;if(!checkChannels(requested,true))recoverLegacy(requested);}
 void recoverLegacy(String requested){
  if(routeAttempted||!resumed||web==null)return;routeAttempted=true;
  final String address=origin,encoded=prefs.getString("connection:"+address,null),cookie=EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),address);final int ticket=generation;
  if(encoded==null||cookie.isEmpty())return;
  final ConnectionDiscovery resolver=new ConnectionDiscovery();routeDiscovery=resolver;
  worker.execute(()->{try{String next=resolver.resolve(address,new JSONObject(encoded),cookie);runOnUiThread(()->{
   if(ticket!=generation||!resumed||routeDiscovery!=resolver||next.equals(address)||!saved().contains(address)||!cookie.equals(EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),address)))return;
   final String[] snapshot={null};
   Runnable relocate=()->{String existing=EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(next)+"/"),next);if(!existing.isEmpty()&&!existing.equals(cookie))return;if(ticket!=generation||!resumed||routeDiscovery!=resolver||!saved().contains(address)||!cookie.equals(EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),address)))return;
    CookieManager.getInstance().setCookie(next+"/",cookie+"; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=34560000",ok->{if(!ok||ticket!=generation||!resumed||routeDiscovery!=resolver||!saved().contains(address)||!cookie.equals(EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),address)))return;
     if(!saved().contains(next))NotificationSources.setEnabled(prefs,next,NotificationSources.enabled(prefs,address));
     Set<String> values=saved();values.remove(address);values.add(next);android.content.SharedPreferences.Editor edit=prefs.edit().putStringSet("origins",values).putString("connection:"+next,encoded).remove("connection:"+address).remove("notificationsMuted:"+address).remove("notificationSourceRevision:"+address);
     for(String prefix:new String[]{"name:","computer-name:","notificationCheckpoint:","last-opened:","recent-connected:","cookieName:"}){Object value=prefs.getAll().get(prefix+address);if(value instanceof String)edit.putString(prefix+next,(String)value);else if(value instanceof Long)edit.putLong(prefix+next,Math.max((Long)value,prefs.getLong(prefix+next,0)));edit.remove(prefix+address);}edit.apply();
     DeviceBinding.Credential backup=DeviceBinding.load(MainActivity.this,address);if(backup!=null&&backup.cookie().equals(cookie)&&DeviceBinding.load(MainActivity.this,next)==null)try{DeviceBinding.save(MainActivity.this,next,backup.name,backup.token);DeviceBinding.clear(MainActivity.this,address);}catch(Exception ignored){}EventClient.setName(next,EventClient.cookieName(address));EventClient.forget(address);connect(next+requested.substring(address.length()));pendingStorage=snapshot[0];routeAttempted=true;arrivingVia=next;
    });};
   if(web!=null&&GatewayURL.sameOrigin(web.getUrl(),address))web.evaluateJavascript("(()=>{if(typeof saveDraft==='function')saveDraft();return JSON.stringify(Object.fromEntries(Object.entries(localStorage)));})()",value->{if(ticket!=generation)return;try{Object parsed=new org.json.JSONTokener(value).nextValue();if(parsed instanceof String&&((String)parsed).length()<524288){JSONObject data=new JSONObject((String)parsed);snapshot[0]=data.toString();}}catch(Exception ignored){}relocate.run();});else relocate.run();
  });}catch(Exception ignored){}});
 }
 void webAccounts(){if(web!=null&&GatewayURL.sameOrigin(web.getUrl(),pageOrigin))web.evaluateJavascript("(()=>{if(typeof window.BridgeNavigation?.accounts==='function')return window.BridgeNavigation.accounts();document.getElementById('accounts-button')?.click();return true;})()",null);}
 void dismissGatewayMenu(){GatewayMenu popup=gatewayPopup;gatewayPopup=null;if(popup!=null)popup.dismiss();}
 private void updateGatewayMenu(View menu,String state){
  boolean available="closed".equals(state);
  if(!available)dismissGatewayMenu();
  menu.setVisibility("immersive".equals(state)||connectionError!=null?View.GONE:View.VISIBLE);
  menu.setEnabled(available);menu.setClickable(available);menu.setFocusable(available);
  menu.setAlpha(available?1f:.35f);
  menu.setImportantForAccessibility(available?View.IMPORTANT_FOR_ACCESSIBILITY_AUTO:View.IMPORTANT_FOR_ACCESSIBILITY_NO);
 }
 void gatewayMenu(View anchor){
  if((web==null&&entryProgress==null)||!anchor.isShown()||!anchor.isEnabled())return;
  dismissGatewayMenu();
  final WebView current=web;final String address=origin;final int ticket=generation;
  GatewayMenu menu=new GatewayMenu(ui.context);gatewayPopup=menu;
  menu.setOnDismissListener(()->{if(gatewayPopup==menu)gatewayPopup=null;});
  menu.add(L("返回电脑列表"),"ic_menu_monitor",this::home);
  if(current==null){menu.add(L("使用密码登录"),"ic_menu_user_round",()->passwordLogin(address+"/"));menu.add(L("通知收件箱"),"ic_menu_bell",this::inbox);menu.add(L("手机设置"),"ic_menu_settings",this::settings);menu.show(anchor);return;}
  menu.separator();
  menu.add(L("账号与接入"),"ic_menu_user_round",this::webAccounts);
  menu.add(L("通知收件箱"),"ic_menu_bell",this::inbox);
  menu.separator();
  menu.add(L("外观与显示"),"ic_menu_palette",()->webAction("[data-open-appearance]"));
  menu.add(L("手机设置"),"ic_menu_settings",this::settings);
  menu.separator();
  menu.add(L("刷新页面"),"ic_menu_refresh_cw",()->{if(web==current&&generation==ticket){routeAttempted=false;if(pageReady&&!offlineBridge.networkAvailable()){offlineBridge.publish();return;}if(origin.equals(pageOrigin))current.reload();else connect(origin+current.getUrl().substring(pageOrigin.length()));}});
  final String uuDevice=uu.scope;
  if(uu.enabled()&&uuContext())current.evaluateJavascript("window.BridgeUURemote?.menu("+uu.settings("read")+")||[]", value->{
   if(web!=current||generation!=ticket||gatewayPopup!=menu||!uuDevice.equals(uu.scope)||!uuContext())return;
   try{JSONArray actions=new JSONArray(value);
    for(int i=0;i<actions.length();i++){
     JSONObject action=actions.getJSONObject(i);String mode=action.getString("mode");
     if(!("pip".equals(mode)||"full".equals(mode)))continue;
     menu.add(action.getString("title"),"ic_menu_monitor",()->{
      if(web==current&&generation==ticket&&uuDevice.equals(uu.scope)&&uuContext())uuNotice(uu.open(mode));
     });
    }
    menu.resize(anchor);
   }catch(org.json.JSONException ignored){}
  });
  final LinearLayout appIcons=menu.add(L("隐藏底部 APP 图标"),"ic_menu_eye_off",()->{if(web==current&&generation==ticket)webAction("#client-switch-toggle");});
  appIcons.setVisibility(View.GONE);
  current.evaluateJavascript("(()=>{const button=document.getElementById('client-switch-toggle');return document.getElementById('app')?.hidden===false&&button&&!button.hidden?button.getAttribute('aria-expanded')==='false':null;})()",value->{
   if(web!=current||generation!=ticket||gatewayPopup!=menu||!GatewayURL.sameOrigin(current.getUrl(),pageOrigin))return;
   if("true".equals(value)||"false".equals(value)){
    boolean hidden="true".equals(value);
    menu.update(appIcons,L(hidden?"显示底部 APP 图标":"隐藏底部 APP 图标"),hidden?"ic_menu_eye":"ic_menu_eye_off");
    appIcons.setVisibility(View.VISIBLE);menu.resize(anchor);
   }
  });
  current.evaluateJavascript("(()=>{const style=getComputedStyle(document.documentElement),color=name=>style.getPropertyValue(name).trim();return {surface:color('--raised'),text:color('--text'),muted:color('--muted'),line:color('--line'),pressed:color('--surface')};})()",value->{
   if(web!=current||generation!=ticket||gatewayPopup!=menu||!anchor.isShown()||!anchor.isEnabled()||!GatewayURL.sameOrigin(current.getUrl(),pageOrigin))return;
   menu.palette(value);if(!menu.isShowing())menu.show(anchor);
  });
  anchor.postDelayed(()->{if(web==current&&generation==ticket&&gatewayPopup==menu&&anchor.isShown()&&anchor.isEnabled()&&!menu.isShowing())menu.show(anchor);},120);
 }

 private boolean uuContext(){
  if(web==null||!resumed||!saved().contains(origin)||!GatewayURL.sameOrigin(web.getUrl(),pageOrigin))return false;
  String cookie=prefs.getString("cookieName:"+origin,"");
  return !uu.scope.isEmpty()&&uu.scope.equals(UURemote.device(cookie))&&!BindingSelection.cookie(CookieManager.getInstance().getCookie(DirectTransport.secure(origin)+"/"),cookie).isEmpty();
 }
 private void uuNotice(String text){if(text!=null&&!text.isEmpty())Toast.makeText(this,L(text),Toast.LENGTH_LONG).show();}
 void message(String value){resetExitGesture();new AlertDialog.Builder(ui.context).setMessage(L(value)).setPositiveButton(L("好"),null).show();}
 Set<String> saved(){Set<String> values=new LinkedHashSet<>(prefs.getStringSet("origins",new HashSet<>()));values.removeIf(GatewayURL::cloudArchive);return values;}
 void migrateCloudComputerRecords(){
  Set<String> previous=prefs.getStringSet("origins",Collections.emptySet()),direct=saved();
  SharedPreferences.Editor edit=prefs.edit();boolean changed=!previous.equals(direct);
  if(changed)edit.putStringSet("origins",direct);
  if(GatewayURL.cloudArchive(prefs.getString("active",""))){edit.remove("active");changed=true;}
  if(changed)edit.apply();
 }
 @Override public void onCreate(Bundle state){super.onCreate(state);DirectTransport.initialize(this);CloudDiagnostics.initialize(this);prefs=getSharedPreferences("bridge",0);migrateCloudComputerRecords();try(java.io.InputStream marker=getAssets().open("cmb-cloud.enabled")){cloud=new CloudComputers(this);}catch(java.io.IOException notBundled){}uu=new UURemote(this,prefs);ui=new SettingsUi(SettingsUi.themed(this));prefs.registerOnSharedPreferenceChangeListener(this);for(String address:saved())EventClient.setName(address,prefs.getString("cookieName:"+address,null));root=new LinearLayout(ui.context);root.setOrientation(1);root.setBackgroundColor(pageColor());screen=new FrameLayout(this);screen.addView(root,new FrameLayout.LayoutParams(-1,-1));setContentView(screen);systemBars=new SystemBars(this,screen,()->{if(downloadCard!=null)downloadCard.post(downloadCard::place);});
  if(state!=null){choosingUpdateFile=state.getString("choosingUpdateFile");pendingSaveResult=state.getBundle("pendingSaveResult");}
  if(Build.VERSION.SDK_INT>=33)getOnBackInvokedDispatcher().registerOnBackInvokedCallback(android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT,this::handleBack);
  bar=new LinearLayout(ui.context);bar.setGravity(Gravity.CENTER_VERTICAL);bar.setPadding(dp(20),dp(4),dp(12),dp(4));root.addView(bar);header(false);
  downloadCard=new DownloadCard(this,screen,this::downloadAction,this::openDownload,this::cancelDownload);
  status=text("",12);status.setTextColor(mutedColor());status.setGravity(Gravity.CENTER);root.addView(status);
  offlineBridge=new OfflineBridge(this);offlinePages=new OfflinePages(this,offlineBridge);
  String uuResult=uu.callback(getIntent().getData());uuNotice(uuResult);
  if((uuResult!=null||!openIntent(getIntent()))&&(cloud==null||!cloud.restore())){String active=prefs.getString("active","");if(saved().contains(active))connect(active+"/");else home();}monitor();root.post(this::requestStartupNotifications);restoreUpdate();
  if(state!=null&&state.getBoolean("settingsOpen",false)){int offset=state.getInt("settingsScroll",0);root.post(()->{settingsPage=new SettingsPage(this,offset,false);settingsPage.show();});}
 }
 private View connectionError;private boolean navigationFailed;
 private Runnable pendingEntryRecovery,entryFallback;
 private void clearEntryRecovery(){
  if(entryFallback!=null)homeHandler.removeCallbacks(entryFallback);
  entryFallback=null;pendingEntryRecovery=null;
 }
 // A failed main document may never have installed the shared script.
 // Keep the requested route, but only try peers of this verified binding.
 private void recoverEntry(String address,String url,java.util.function.BooleanSupplier visible){
  if(!visible.getAsBoolean()||pageReady||cloudView||!resumed||entryFallback!=null)return;
  JSONObject d=GatewayChannels.record(prefs,address);
  List<String> candidates=addresses(address);
  candidates.removeIf(next->next.equals(address)||(DirectTransport.lan(next)?!onWifi():!DirectTransport.lan(address)));
  if(d==null||passwordLoginPending||arrivingVia!=null||url.contains("#pair=")||url.contains("login=password")||
      !offlineBridge.networkAvailable()||!GatewayURL.sameOrigin(url,pageOrigin)||!addresses(address).contains(address)||
      "manual".equals(prefs.getString(preferenceKey("channel-mode",address),"auto"))||candidates.isEmpty()){
   pendingEntryRecovery=null;
   offlinePages.list(address,true,visible,()->{if(d==null)recoverConnection(url);});
   return;
  }
  final int ticket=++channelTicket,document=documentEpoch;
  String requested=address+url.substring(pageOrigin.length());
  java.util.function.BooleanSupplier current=()->ticket==channelTicket&&document==documentEpoch&&resumed&&
    !pageReady&&web!=null&&!offlinePages.showing()&&visible.getAsBoolean()&&!passwordLoginPending&&saved().contains(address)&&
    !"manual".equals(prefs.getString(preferenceKey("channel-mode",address),"auto"));
  Runnable fallback=()->{
   if(!current.getAsBoolean())return;
   clearEntryRecovery();channelTicket++;offlinePages.list(address,true,visible,()->{});
  };
  entryFallback=fallback;homeHandler.postDelayed(fallback,12000);
  sweep(address,d,candidates,current,(next,ms,select)->{
   if(!select||!current.getAsBoolean())return;
   if(!moveChannel(address,d,next,requested,true,current,true,accepted->{if(!accepted)fallback.run();}))fallback.run();
  },fallback);
 }
 void hideConnectionError(){clearEntryRecovery();if(connectionError!=null){((ViewGroup)connectionError.getParent()).removeView(connectionError);connectionError=null;if(chatMenu!=null)chatMenu.setVisibility(View.VISIBLE);}}
 void showConnectionError(String url,boolean automatic){
  if(web==null||connectionError!=null)return;
  if(cloudView){showCloudConnectionError();return;}
  hideEntryProgress();status.setVisibility(View.GONE);if(chatMenu!=null)chatMenu.setVisibility(View.GONE);
  final String address=origin;final int ticket=generation;LinearLayout content=column();connectionError=content;
  content.setGravity(Gravity.CENTER_VERTICAL);content.setPadding(dp(24),dp(24),dp(24),dp(24));content.setBackgroundColor(pageColor());
  TextView title=text(L("暂时无法连接电脑"),22);title.setTypeface(null,android.graphics.Typeface.BOLD);add(title,content,12);
  add(text(L("网关暂时无法访问。请检查电脑和网络后重试，或返回电脑列表。"),15),content,20);
  add(button(L("重试"),()->{if(ticket==generation&&saved().contains(address))openComputer(address,url.substring(pageOrigin.length()));}),content,12);
  add(button(L("使用密码登录"),()->{if(ticket==generation)passwordLogin(url);}),content,12);
  java.util.function.BooleanSupplier current=()->ticket==generation&&address.equals(origin)&&connectionError==content;
  add(button(L("离线聊天"),()->{clearEntryRecovery();channelTicket++;offlinePages.list(address,false,current,()->{});}),content,12);
  add(button(L("管理这台电脑"),()->{if(ticket==generation)manageComputer(address);}),content,12);
  add(button(L("返回电脑列表"),this::home),content,0);
  ((FrameLayout)web.getParent()).addView(content,new FrameLayout.LayoutParams(-1,-1));
  if(automatic){
   pendingEntryRecovery=()->recoverEntry(address,url,current);
   pendingEntryRecovery.run();
  }
 }
 private void showCloudConnectionError(){
  hideEntryProgress();status.setVisibility(View.GONE);if(chatMenu!=null)chatMenu.setVisibility(View.GONE);
  final int ticket=generation;final String archive=cloudArchiveOrigin;
  LinearLayout content=column();connectionError=content;content.setGravity(Gravity.CENTER_VERTICAL);content.setPadding(dp(24),dp(24),dp(24),dp(24));content.setBackgroundColor(pageColor());
  add(text(L("暂时无法连接电脑"),22),content,12);
  add(text(L("请检查云服务、电脑和网络后重试。"),15),content,20);
  add(button(L("重试"),()->{if(ticket==generation&&cloudView&&cloud!=null)cloud.restore();}),content,12);
  java.util.function.BooleanSupplier current=()->ticket==generation&&cloudView&&archive.equals(cloudArchiveOrigin)&&connectionError==content;
  add(button(L("离线聊天"),()->offlinePages.list(archive,false,current,()->{})),content,12);
  add(button(L("返回电脑列表"),this::home),content,0);
  ((FrameLayout)web.getParent()).addView(content,new FrameLayout.LayoutParams(-1,-1));
 }
 void cancelConnectionDeadline(){if(connectionDeadline!=null){homeHandler.removeCallbacks(connectionDeadline);connectionDeadline=null;}}
 void watchConnection(String url,WebView current,int ticket){
  cancelConnectionDeadline();connectionDeadline=()->{
   if(ticket!=generation||web!=current)return;
   connectionDeadline=null;showConnectionError(url,true);
  };homeHandler.postDelayed(connectionDeadline,30000);
 }
 void watchSavedArchive(String address,java.util.function.BooleanSupplier pending,Runnable show){
  homeHandler.postDelayed(()->{
   if(!pending.getAsBoolean())return;
   offlinePages.whenReadable(address,()->{if(pending.getAsBoolean())show.run();});
  },4000);
 }
 void watchSavedEntry(String address,String url,WebView view,int ticket){
  final Runnable deadline=connectionDeadline;
  java.util.function.BooleanSupplier pending=()->ticket==generation&&resumed&&web==view&&!pageReady&&!navigationFailed&&
    connectionDeadline==deadline&&connectionError==null&&address.equals(origin)&&saved().contains(address)&&
    !offlinePages.showing()&&!passwordLoginPending&&!cloudView;
  watchSavedArchive(address,pending,()->{
   cancelConnectionDeadline();
   navigationFailed=true;view.stopLoading();
   showConnectionError(url,true);
  });
 }
 void clear(){stopReading();leaveLibrary();directOpening++;DirectTransport.close(directBase);directBase=null;if(cloudDownloadGrant!=null){cloudDownloadGrant.close();if(downloadTask!=null&&downloadTask.requestHeaders==cloudDownloadGrant)cancelDownload();cloudDownloadGrant=null;}cloudView=false;cloudProfile="";cloudBinding="";cloudArchiveOrigin="";cloudNotificationTarget=null;offlinePages.close();offlineBridge.detach();hideConnectionError();navigationFailed=false;routeTraffic.clear();if(uu!=null)uu.scope="";uuAvailability="checking";hideEntryProgress();pageReady=false;passwordLoginPending=false;rollbackPeer();for(WebView peer:new ArrayList<>(peerViews))closePeer(peer);cancelChannelJobs();dismissGatewayMenu();cancelConnectionDeadline();if(connectionTask!=null){connectionTask.cancel(true);connectionTask=null;}if(preparingUpdate!=null){preparingUpdate.cancel();preparingUpdate=null;}pendingStorage=null;if(routeDiscovery!=null){routeDiscovery.cancel();routeDiscovery=null;}if(files!=null){files.onReceiveValue(null);files=null;fileView=null;}stopComputerChecks();homeStates.clear();addressLists.clear();computerTitles.clear();arrivingVia=null;deferredRoute=null;homeNotifications.clear();resetExitGesture();generation++;if(web!=null){web.stopLoading();web.destroy();web=null;}systemBars.update(pageColor(),pageColor());while(root.getChildCount()>2)root.removeViewAt(2);}
 void home(){userConnectionRequested=false;if(cloud!=null){if(cloudView||cloud.isOpening())cloud.rememberHome();cloud.leave();if(cloudView)cloud.closeView();}clear();header(false);status.setVisibility(View.GONE);ScrollView scroll=new ScrollView(ui.context);scroll.setFillViewport(true);LinearLayout content=column();content.setPadding(dp(20),dp(16),dp(20),dp(24));scroll.addView(content);root.addView(scroll,new LinearLayout.LayoutParams(-1,0,1));
  ImageView icon=new ImageView(ui.context);icon.setImageResource(getResources().getIdentifier("ic_computer","drawable",getPackageName()));icon.setColorFilter(textColor());icon.setScaleType(ImageView.ScaleType.FIT_CENTER);icon.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);LinearLayout.LayoutParams ip=new LinearLayout.LayoutParams(dp(48),dp(44));ip.gravity=Gravity.CENTER;ip.bottomMargin=dp(12);content.addView(icon,ip);
  TextView headline=text(L("电脑上的工作，\n带在身边。"),26);headline.setTypeface(null,android.graphics.Typeface.BOLD);headline.setGravity(Gravity.CENTER);add(headline,content,8);
  TextView intro=text(L("继续聊天、查看结果，让电脑替你运行。"),14);intro.setTextColor(mutedColor());intro.setGravity(Gravity.CENTER);add(intro,content,20);
  add(homeConnections(),content,12);
  LinearLayout sectionRow=new LinearLayout(ui.context);sectionRow.setGravity(Gravity.CENTER_VERTICAL);TextView section=text(L("我的电脑"),19);section.setTypeface(null,android.graphics.Typeface.BOLD);sectionRow.addView(section,new LinearLayout.LayoutParams(0,-2,1));Button refresh=homeTextButton(L("刷新状态"),()->{checkComputers();MonitorService.retrySources();if(cloud!=null)cloud.refresh();});sectionRow.addView(refresh);add(sectionRow,content,8);
  homeComputers=column();add(homeComputers,content,0);
  if(saved().isEmpty()&&DshMobileStore.ids(this).isEmpty()&&(cloud==null||!cloud.enabled())){LinearLayout empty=card();add(text(L("还没有连接的电脑"),17),empty,6);TextView hint=text(L("在电脑网关中展开“扫码登录”，然后用上方按钮扫描。"),14);hint.setTextColor(mutedColor());add(hint,empty,0);add(empty,content,18);}
  for(String entry:recentComputers()){
   if(entry.startsWith("dsh:")){addHomeComputer(dshComputer(entry.substring(4)),entry);continue;}
   LinearLayout computer=card(),heading=new LinearLayout(ui.context);heading.setGravity(Gravity.CENTER_VERTICAL);
   TextView name=computerTitle(computerName(entry));heading.addView(name,new LinearLayout.LayoutParams(0,-2,1));heading.addView(computerNotifications(entry));add(heading,computer,4);
   computerTitles.put(entry,name);LinearLayout addresses=column();addressLists.put(entry,addresses);paintAddresses(entry);add(addresses,computer,10);
   add(computerActions(()->renameComputer(entry),"管理这台电脑",v->manageComputer(entry)),computer,0);
   computer.setOnClickListener(v->openComputer(entry,"/"));computer.setContentDescription(L("连接 ")+computerName(entry));addHomeComputer(computer,entry);
  }
  if(cloud!=null)cloud.show(homeComputers);
  TextView foot=text(L("外出使用 HTTPS 地址；局域网地址需要连接同一网络。"),13);foot.setTextColor(mutedColor());foot.setGravity(Gravity.CENTER);add(foot,content,0);renderComputerNotifications();checkComputers();
 }
 Button homeTextButton(String title,Runnable action){Button value=button(title,action);value.setTextSize(14);value.setTextColor(homeMutedColor());value.setMinHeight(dp(48));value.setPadding(dp(8),dp(8),dp(8),dp(8));android.util.TypedValue ripple=new android.util.TypedValue();ui.context.getTheme().resolveAttribute(android.R.attr.selectableItemBackground,ripple,true);value.setBackgroundResource(ripple.resourceId);return value;}
 Button primaryConnectionButton(String title,Runnable action){
  Button value=button(L(title),action);value.setGravity(Gravity.CENTER);value.setPadding(dp(12),dp(10),dp(12),dp(10));value.setTextColor(surfaceColor());value.setBackground(new android.graphics.drawable.RippleDrawable(android.content.res.ColorStateList.valueOf(ui.dark?0x33ffffff:0x33000000),background(textColor(),12),null));return value;
 }
 LinearLayout homeConnections(){
  LinearLayout group=card(),primary=column(),alternatives=new LinearLayout(ui.context);primary.setMeasureWithLargestChildEnabled(true);alternatives.setBaselineAligned(false);
  if(cloud!=null){
   LinearLayout.LayoutParams size=new LinearLayout.LayoutParams(-1,-2,1);size.bottomMargin=dp(8);primary.addView(primaryConnectionButton("云服务",cloud::account),size);
  }
  primary.addView(primaryConnectionButton("扫码连接电脑",this::scan),new LinearLayout.LayoutParams(-1,-2,1));add(primary,group,8);
  Button address=button(L("输入网关地址"),this::manualAddress),dsh=button("DSH Mobile",this::manualDsh);address.setTextSize(14);dsh.setTextSize(14);address.setPadding(dp(12),dp(10),dp(12),dp(10));
  if(getResources().getConfiguration().screenWidthDp/getResources().getConfiguration().fontScale<320){alternatives.setOrientation(LinearLayout.VERTICAL);add(address,alternatives,8);add(dsh,alternatives,0);}
  else{LinearLayout.LayoutParams first=new LinearLayout.LayoutParams(0,-1,1);first.setMarginEnd(dp(8));alternatives.addView(address,first);alternatives.addView(dsh,new LinearLayout.LayoutParams(0,-1,1));}
  add(alternatives,group,0);return group;
 }
 View computerNotifications(String address){
  LinearLayout apps=new LinearLayout(ui.context);apps.setGravity(Gravity.CENTER_VERTICAL);homeNotifications.put(address,apps);
  HorizontalScrollView strip=new HorizontalScrollView(ui.context){
   @Override protected void onMeasure(int width,int height){super.onMeasure(View.MeasureSpec.makeMeasureSpec(Math.round(View.MeasureSpec.getSize(width)*.58f),View.MeasureSpec.AT_MOST),height);}
  };
  strip.setHorizontalScrollBarEnabled(false);strip.setHorizontalFadingEdgeEnabled(true);strip.setFadingEdgeLength(dp(12));strip.addView(apps);return strip;
 }
 LinearLayout computerActions(Runnable rename,String manageTitle,View.OnClickListener manage){
  LinearLayout actions=new LinearLayout(ui.context);actions.setBaselineAligned(false);
  Button first=button(L("重命名"),rename),second=button(L("管理"),()->{});second.setContentDescription(L(manageTitle));second.setOnClickListener(manage);
  for(Button action:new Button[]{first,second}){action.setTextSize(14);action.setMinHeight(dp(48));action.setPadding(dp(8),dp(8),dp(8),dp(8));}
  LinearLayout.LayoutParams size=new LinearLayout.LayoutParams(0,-1,1);size.setMarginEnd(dp(8));actions.addView(first,size);actions.addView(second,new LinearLayout.LayoutParams(0,-1,1));return actions;
 }
 String computerRecencyKey(String address){JSONObject record=GatewayChannels.record(prefs,address);String id=record==null?"":record.optString("deviceId");return id.isEmpty()?address:id;}
 long lastConnected(String address){String key=computerRecencyKey(address);long recent=Math.max(prefs.getLong("recent-connected:"+key,0),prefs.getLong("recent-connected:"+address,0));return recent>0?recent:Math.max(prefs.getLong("last-opened:"+key,0),prefs.getLong("last-opened:"+address,0));}
 void requestConnection(boolean requested){userConnectionRequested=requested;}
 void rememberSuccessfulConnection(String address){if(!userConnectionRequested||address==null||address.isEmpty())return;userConnectionRequested=false;prefs.edit().putLong("recent-connected:"+computerRecencyKey(address),System.currentTimeMillis()).apply();}
 void addHomeComputer(View card,String key){card.setTag(key);add(card,homeComputers,12);}
 void removeHomeComputer(View card){if(card.getTag() instanceof String)homeNotifications.remove((String)card.getTag());if(homeComputers!=null)homeComputers.removeView(card);}
 void sortHomeComputers(){if(homeComputers==null)return;List<View> cards=new ArrayList<>();for(int i=0;i<homeComputers.getChildCount();i++)cards.add(homeComputers.getChildAt(i));cards.sort((a,b)->Long.compare(lastConnected(String.valueOf(b.getTag())),lastConnected(String.valueOf(a.getTag()))));homeComputers.removeAllViews();for(View card:cards)add(card,homeComputers,12);}
 List<String> recentComputers(){List<String> entries=new ArrayList<>(saved());for(String id:DshMobileStore.ids(this))entries.add("dsh:"+id);entries.sort((a,b)->{int order=Long.compare(lastConnected(b),lastConnected(a));return order!=0?order:a.compareTo(b);});return entries;}
 LinearLayout dshComputer(String id){
  String url=DshMobileStore.load(this,id);LinearLayout item=card();
  TextView name=text("DSH Mobile",17);name.setTypeface(null,android.graphics.Typeface.BOLD);add(name,item,4);
  String address=L("连接凭据不可用");try{address=DshMobileURL.display(url);}catch(Exception ignored){}
  TextView detail=text(address,13);detail.setTextColor(mutedColor());add(detail,item,4);
  Runnable connect=()->{if(url==null)message(L("连接凭据不可用，请移除后重新添加"));else openDsh(id,url);};
  LinearLayout actions=new LinearLayout(ui.context);Button open=button(L("连接"),connect);
  Button remove=button(L("移除这台电脑"),()->new AlertDialog.Builder(ui.context).setMessage(L("移除这台电脑")+"？").setNegativeButton(L("取消"),null).setPositiveButton(L("移除"),(d,w)->{DshMobileStore.remove(this,id);prefs.edit().remove("last-opened:dsh:"+id).remove("recent-connected:dsh:"+id).apply();home();}).show());remove.setTextColor(ui.dark?ui.danger:0xffb44235);
  LinearLayout.LayoutParams size=new LinearLayout.LayoutParams(0,-1,1);size.setMarginEnd(dp(8));actions.addView(open,size);actions.addView(remove,new LinearLayout.LayoutParams(0,-1,1));add(actions,item,0);
  item.setOnClickListener(v->connect.run());item.setContentDescription(L("连接 ")+"DSH Mobile · "+address);return item;
 }
 String computerNameKey(String address){JSONObject d=GatewayChannels.record(prefs,address);return "name:"+(d==null?address:d.optString("deviceId",address));}
 String computerName(String address){CloudNotificationSources.Source cloudSource=CloudNotificationSources.get(address);if(cloudSource!=null&&!cloudSource.name.isEmpty())return cloudSource.name;JSONObject d=GatewayChannels.record(prefs,address);return prefs.getString(computerNameKey(address),prefs.getString("name:"+address,d==null?Uri.parse(address).getHost():d.optString("name",Uri.parse(address).getHost())));}
 void renameComputer(String address){
  EditText field=new EditText(ui.context);field.setSingleLine();field.setFilters(new android.text.InputFilter[]{new android.text.InputFilter.LengthFilter(80)});field.setText(computerName(address));field.selectAll();field.setPadding(dp(24),dp(16),dp(24),dp(16));
  new AlertDialog.Builder(ui.context).setTitle(L("重命名电脑")).setMessage(address+"\n"+L("留空恢复默认名称")).setView(field).setNegativeButton(L("取消"),null).setPositiveButton(L("保存"),(d,w)->{String name=field.getText().toString().trim();android.content.SharedPreferences.Editor edit=prefs.edit();edit.remove("name:"+address);if(name.isEmpty())edit.remove(computerNameKey(address));else edit.putString(computerNameKey(address),name);edit.apply();home();}).show();
 }
 void renderComputerNotifications(){
  if(!resumed||web!=null)return;
  for(Map.Entry<String,LinearLayout> entry:homeNotifications.entrySet()){
   LinearLayout apps=entry.getValue();apps.removeAllViews();JSONArray rows=ComputerNotifications.clients(this,entry.getKey());
   for(int i=0;i<rows.length();i++){
    JSONObject row=rows.optJSONObject(i);if(row==null||!row.optBoolean("enabled"))continue;
    String provider=row.optString("id"),name=provider.equals("codex")?"Codex":provider.equals("claude")?"Claude":provider.equals("deepseek")?"DeepSeek Harness":provider.equals("zcode")?"ZCode":provider.equals("antigravity")?"Antigravity":"";if(name.isEmpty())continue;
    long count=Math.max(0,row.optLong("unread"));FrameLayout slot=new FrameLayout(this);ImageButton app=new ImageButton(ui.context);app.setBackgroundColor(android.graphics.Color.TRANSPARENT);app.setScaleType(ImageView.ScaleType.FIT_CENTER);app.setPadding(dp(11),dp(11),dp(11),dp(11));
    if(!clientIcons.containsKey(provider))try(java.io.InputStream input=getAssets().open(provider+".png")){clientIcons.put(provider,android.graphics.BitmapFactory.decodeStream(input));}catch(java.io.IOException ignored){}
    app.setImageBitmap(clientIcons.get(provider));app.setContentDescription(name+(row.has("connected")&&!row.isNull("connected")&&!row.optBoolean("connected")?" · "+L("尚未连接"):"")+" · "+L("未读通知")+" "+count);app.setOnClickListener(v->openComputerClient(entry.getKey(),provider));slot.addView(app,new FrameLayout.LayoutParams(dp(48),dp(48)));
    if(count>0){TextView badge=text(count>99?"99+":String.valueOf(count),10);badge.setPadding(dp(4),0,dp(4),0);badge.setMinWidth(dp(18));badge.setGravity(Gravity.CENTER);badge.setTextColor(0xffffffff);badge.setBackground(background(0xffcf3939,10));badge.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);slot.addView(badge,new FrameLayout.LayoutParams(-2,dp(18),Gravity.TOP|Gravity.START));}
    slot.setAlpha(ComputerNotifications.fresh(entry.getKey())&&(!row.has("connected")||row.isNull("connected")||row.optBoolean("connected"))?1f:.5f);apps.addView(slot,new LinearLayout.LayoutParams(dp(48),dp(48)));
   }
  }
 }
 void openComputerClient(String address,String provider){
  if(!provider.matches("codex|claude|deepseek|zcode|antigravity"))return;
  if(GatewayURL.cloudArchive(address)){if(!openCloudNotification(address,null,"local",provider))message(L("云连接不可用，请从云服务重新连接"));return;}
  openComputer(address,"/?client="+provider);
 }
 void stopComputerChecks(){probeGeneration++;homeHandler.removeCallbacks(homeRefresh);for(GatewayProbe probe:homeProbes)probe.cancel();homeProbes.clear();for(Future<?> task:probeTasks)task.cancel(true);probeTasks.clear();}
 void checkComputers(){
  stopComputerChecks();if(!resumed||web!=null||addressLists.isEmpty())return;final int ticket=probeGeneration;
  for(String address:addressLists.keySet()){JSONObject d=GatewayChannels.record(prefs,address);if(d!=null)
   sweep(address,d,addresses(address),()->ticket==probeGeneration&&web==null&&resumed,(url,ms,select)->paintAddresses(address),()->{});}
  for(Map.Entry<String,TextView> entry:homeStates.entrySet()){
   entry.getValue().setText("○");entry.getValue().setTextColor(mutedColor());GatewayProbe probe=new GatewayProbe();homeProbes.add(probe);
   probeTasks.add(probes.submit(()->{boolean online=probe.check(entry.getKey());runOnUiThread(()->{if(ticket!=probeGeneration||!resumed||web!=null)return;TextView label=entry.getValue();label.setText(online?"●":"○");label.setTextColor(online?(ui.dark?0xff73cda6:0xff23815b):mutedColor());});}));
  }
  homeHandler.postDelayed(homeRefresh,30000);
 }
 void manualAddress(){resetExitGesture();EditText field=new EditText(ui.context);field.setSingleLine();field.setInputType(17);field.setText("https://");field.setSelection(field.length());field.setPadding(dp(24),dp(16),dp(24),dp(16));new AlertDialog.Builder(ui.context).setTitle(L("连接电脑")).setMessage(L("粘贴电脑网关提供的访问地址")).setView(field).setPositiveButton(L("继续"),(d,w)->choose(field.getText().toString())).setNegativeButton(L("取消"),null).show();}
 boolean isolatedPreviewShell(String target){return target!=null&&(target.equals(pageOrigin+"/html-preview-shell")||target.equals(pageOrigin+"/visualize-shell"));}
 void manualDsh(){EditText field=new EditText(ui.context);field.setSingleLine();field.setInputType(17);field.setHint("https://…/?auth=…");new AlertDialog.Builder(ui.context).setTitle("DSH Mobile").setMessage(L("粘贴 DSH 客户端 Mobile 功能提供的完整链接")).setView(field).setPositiveButton(L("继续"),(d,w)->chooseDsh(field.getText().toString())).setNegativeButton(L("取消"),null).show();}
 void chooseDsh(String input){try{String url=DshMobileURL.connection(input);new AlertDialog.Builder(ui.context).setTitle(L("连接 DSH Mobile？")).setMessage(DshMobileURL.display(url)+L("\n请确认这是你自己的 DSH 客户端。将打开它自带的手机界面。")).setPositiveButton(L("连接"),(d,w)->{try{String id=DshMobileStore.save(this,url);openDsh(id,url);}catch(Exception invalid){message(L("无法保存 DSH Mobile 连接"));}}).setNegativeButton(L("取消"),null).show();}catch(Exception invalid){message(invalid.getMessage());}}
 void openDsh(String id,String url){home();if(Build.VERSION.SDK_INT<28){new AlertDialog.Builder(ui.context).setMessage(L("Android 8 请使用浏览器打开 DSH Mobile；App 内连接需要 Android 9 或更高版本。")).setPositiveButton(L("打开"),(d,w)->startActivity(new Intent(Intent.ACTION_VIEW,Uri.parse(url)))).setNegativeButton(L("取消"),null).show();return;}startActivityForResult(new Intent(this,DshMobileActivity.class).putExtra("url",url).putExtra("computer",id).putExtra("theme",SettingsUi.theme(this)),33);}
 void choose(String value){resetExitGesture();try{String target=GatewayURL.connection(value);String base=GatewayURL.origin(value);new AlertDialog.Builder(ui.context).setTitle(L("连接到这台电脑？")).setMessage(base+L("\n请确认这是你自己的网关。")).setPositiveButton(L("连接"),(d,w)->{requestConnection(true);connect(target);}).setNeutralButton("DSH Mobile",(d,w)->chooseDsh(value)).setNegativeButton(L("取消"),null).show();}catch(Exception e){chooseDsh(value);}}

 void passwordLogin(String requested){
  if(cloudView)return;
  String address=origin;final int ticket=generation;List<String> targets=addresses(address);
  java.util.function.Consumer<String> open=target->{if(ticket!=generation||!resumed||!address.equals(origin))return;try{requestConnection(true);connect(GatewayURL.passwordLogin(target,requested));}catch(Exception invalid){message(invalid.getMessage());}};
  if(targets.contains(address)){open.accept(address);return;}
  if(targets.size()==1){open.accept(targets.get(0));return;}
  if(targets.isEmpty()){manageComputer(address);return;}
  new AlertDialog.Builder(ui.context).setTitle(L("使用密码登录")).setItems(targets.toArray(new String[0]),(dialog,which)->open.accept(targets.get(which))).setNegativeButton(L("取消"),null).show();
 }
 void connect(String url){connect(url,null);}
 private void connect(String target,JSONObject offlineAnchor){routeAttempted=false;try{String base=GatewayURL.targetBase(target);
  String url=target;
  if(offlineAnchor!=null&&target.indexOf('#')>=0){
   int fragment=target.indexOf('#');
   url=target.substring(0,fragment)+"?offlineAnchor="+Uri.encode(offlineAnchor.toString())+target.substring(fragment);
  }
  connectDocument(url,target,base);
 }catch(Exception invalid){message(invalid.getMessage());}}
 private void connectDocument(String url,String targetUrl,String base){
  if(GatewayURL.cloudArchive(base)){if(!openCloudNotification(base,null,"local"))message(L("云连接不可用，请从云服务重新连接"));return;}
  if(saved().contains(base)&&!GatewayChannels.enabled(prefs,base,base)){openComputer(base,targetUrl.substring(base.length()),userConnectionRequested);return;}
  if(cloud!=null){cloud.leave();if(cloudView)cloud.closeView();cloud.selectDirect();}
  if(DirectTransport.direct(base)){
   final int request=++directOpening,screen=generation;
   DirectTransport.open(base,url,local->{
    if(request!=directOpening||screen!=generation||isDestroyed()){DirectTransport.close(local);return;}
    openDocument(local+url.substring(base.length()),local+targetUrl.substring(base.length()),base,null,null,null,null,local);
   },error->{if(request==directOpening&&screen==generation)message(L(error));});
  }else openDocument(url,targetUrl,base,null,null,null,null,null);
 }
 Set<String> notificationAddresses(){Set<String> addresses=new TreeSet<>(saved());for(CloudNotificationSources.Source source:CloudNotificationSources.all())addresses.add(source.address);return addresses;}
 void cloudNotificationChat(String thread,String host){try{if(!cloudView)return;cloudNotificationTarget=GatewayURL.chat(origin,thread,host==null?"local":host);if(pageReady&&web!=null){String target=cloudNotificationTarget;cloudNotificationTarget=null;if(!target.equals(web.getUrl()))web.loadUrl(target);}}catch(Exception invalid){message(L("聊天链接无效"));}}
 void cloudNotificationClient(String provider){if(cloudView&&provider!=null&&provider.matches("codex|claude|deepseek|zcode|antigravity")){cloudNotificationTarget=origin+"/?client="+provider;if(pageReady&&web!=null){String target=cloudNotificationTarget;cloudNotificationTarget=null;if(!target.equals(web.getUrl()))web.loadUrl(target);}}}
 boolean openCloudNotification(String address,String thread,String host){
  return openCloudNotification(address,thread,host,null);
 }
 boolean openCloudNotification(String address,String thread,String host,String provider){
  CloudDiagnostics.record("notification.tap","open",0);
  if(cloud==null)return false;
  String raw=prefs.getString("cloud-notification-route:"+address,null);CloudNotificationSources.Source source=CloudNotificationSources.get(address);
  try{JSONObject route=raw==null?null:new JSONObject(raw);if(route==null&&source==null)return false;
   String profile=source==null?route.getString("profile"):source.profile,binding=source==null?route.getString("binding"):source.binding,name=source==null?route.optString("name"):source.name;
   int request=++navigationRequest;
   if(thread==null||thread.isEmpty()||!reuseCloudChat(address,profile,binding,name,thread,host,request))cloud.open(profile,binding,name,thread,host,provider);
   return true;
  }catch(Exception invalid){message(L("通知链接无效"));return true;}
 }
 private boolean currentCloudWorkbench(String address,String profile,String binding){
  return cloud!=null&&cloud.enabled()&&cloudView&&cloudDownloadGrant!=null&&web!=null&&pageReady&&!navigationFailed&&connectionError==null
      &&address.equals(cloudArchiveOrigin)&&profile.equals(cloudProfile)&&binding.equals(cloudBinding)&&GatewayURL.isChatPage(web.getUrl(),pageOrigin);
 }
 private boolean reuseCloudChat(String address,String profile,String binding,String name,String thread,String host,int request)throws Exception {
  if(!currentCloudWorkbench(address,profile,binding))return false;
  String hash=new java.net.URI(GatewayURL.chat(origin,thread,host==null?"local":host)).getRawFragment();
  final WebView current=web;final int ticket=generation,epoch=documentEpoch;
  current.evaluateJavascript("(()=>typeof window.BridgeOpenChatLink==='function'&&window.BridgeOpenChatLink("+JSONObject.quote("#"+hash)+"))()",accepted->{
   if(web!=current||ticket!=generation||epoch!=documentEpoch||request!=navigationRequest||!currentCloudWorkbench(address,profile,binding))return;
   if(!"true".equals(accepted))cloud.open(profile,binding,name,thread,host,null);
   else rememberConnection();
  });
  return true;
 }
 private boolean notificationCurrent(String address,CloudNotificationSources.Source source,String binding){return source==null?saved().contains(address)&&binding.equals(EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(address)+"/"),address)):CloudNotificationSources.get(address)==source;}
 boolean sameCloudView(String profile,String binding){return cloudView&&web!=null&&!navigationFailed&&profile.equals(cloudProfile)&&binding.equals(cloudBinding);}
 void connectCloud(String entry,String name,String profile,String binding,String archiveOrigin,String authority,String thread,String host,String provider){try{
  CloudDownloadGrant grant=new CloudDownloadGrant(entry);
  if(!grant.matches(authority)||!archiveOrigin.matches("https://[a-f0-9]{64}\\.cloud\\.codexbridge\\.invalid"))throw new java.io.IOException("云连接无效，请重新连接电脑");
  String base=GatewayURL.targetBase(entry);
  if(sameCloudView(profile,binding)&&base.equals(pageOrigin)&&archiveOrigin.equals(cloudArchiveOrigin)&&cloudDownloadGrant!=null&&cloudDownloadGrant.matches(authority)){
   grant.close();hideEntryProgress();hideConnectionError();
   if(thread!=null&&!thread.isEmpty())cloudNotificationChat(thread,host);else cloudNotificationClient(provider);
   return;
  }
  String key="cloud-archives:"+profile;Set<String> archives=new HashSet<>(prefs.getStringSet(key,Collections.emptySet()));archives.add(archiveOrigin);prefs.edit().putStringSet(key,archives).apply();
  String target=entry;
  if(thread!=null&&!thread.isEmpty()){
   String chat=GatewayURL.chat(base,thread,host==null?"local":host);
   target=entry+"&chat="+java.net.URLEncoder.encode(chat.substring(chat.indexOf('#')+1),"UTF-8").replace("+","%20");
  }
  else if(provider!=null&&provider.matches("codex|claude|deepseek|zcode|antigravity"))target=base+"/?client="+provider+"#cmb-cloud="+authority;
  openDocument(target,target,base,name,profile,archiveOrigin,grant,null);cloudBinding=binding;
 }catch(Exception invalid){if(cloud!=null)cloud.closeView();home();message(invalid.getMessage());}}
 private void openDocument(String url,String targetUrl,String base,String cloudName,String profile,String archiveOrigin,CloudDownloadGrant grant,String local){try{boolean savedHome=grant==null&&saved().contains(base)&&url.equals((local==null?base:local)+"/");String offlineTarget=url.equals(targetUrl)?null:url;clear();header(true);status.setVisibility(View.VISIBLE);origin=base;directBase=local;pageOrigin=local==null?base:local;passwordLoginPending="login=password".equals(new java.net.URI(url).getRawQuery());cloudView=grant!=null;cloudProfile=cloudView?profile:"";cloudArchiveOrigin=cloudView?archiveOrigin:"";cloudDownloadGrant=grant;if(!cloudView){Set<String> saved=saved();saved.add(origin);prefs.edit().putStringSet("origins",saved).putString("active",origin).apply();}status.setText(L("正在连接 · ")+(cloudView?cloudName:computerName(origin)));
  FrameLayout viewport=new FrameLayout(this);root.addView(viewport,new LinearLayout.LayoutParams(-1,0,1));web=new WebView(ui.context);web.setBackgroundColor(pageColor());viewport.addView(web,new FrameLayout.LayoutParams(-1,-1));ImageButton menu=icon("ic_more",L("电脑与聊天选项"),()->{});chatMenu=menu;menu.setOnClickListener(v->gatewayMenu(v));FrameLayout.LayoutParams menuPosition=new FrameLayout.LayoutParams(dp(48),dp(48),Gravity.TOP|Gravity.END);menuPosition.topMargin=dp(4);menuPosition.setMarginEnd(dp(8));viewport.addView(menu,menuPosition);final String clipboardToken=UUID.randomUUID().toString();final String appearance=MobileWebScripts.appearance(getAssets()).replace("__BRIDGE_CLIPBOARD_TOKEN__",clipboardToken).replace("__BRIDGE_ROUTE_BOUND__",GatewayChannels.record(prefs,origin)==null?"no":"yes").replace("'__BRIDGE_CONNECTION_NAME__'",JSONObject.quote(cloudView?cloudName:computerName(origin))).replace("'__BRIDGE_NATIVE_LANGUAGE__'",JSONObject.quote(prefs.getString("language",java.util.Locale.getDefault().getLanguage()).startsWith("en")?"en":"zh"));WebSettings s=web.getSettings();s.setJavaScriptEnabled(true);s.setDomStorageEnabled(true);s.setAllowFileAccess(false);s.setAllowContentAccess(true);s.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);s.setSupportMultipleWindows(false);s.setUserAgentString(s.getUserAgentString()+" "+mobileUserAgent());CookieManager.getInstance().setAcceptThirdPartyCookies(web,false);
  // Keep the WebView glyph size aligned with the terminal's 6px lower bound.
  s.setMinimumFontSize(6);s.setMinimumLogicalFontSize(6);
  web.setOnTouchListener((view,event)->{
   if(event.getActionMasked()==MotionEvent.ACTION_UP)voiceTap=SystemClock.elapsedRealtime();
   return false;
  });
  web.setWebViewClient(new WebViewClient(){
   // WebView may report a main-frame HTTP failure before onPageStarted.
   private String failedMainDocument;
   private boolean failedMainNavigation;
   public void onPageStarted(WebView view,String target,android.graphics.Bitmap favicon){if(view==web){stopReading();leaveLibrary();documentEpoch++;pageReady=false;recentDocumentFailed=target.equals(failedMainDocument);offlineBridge.detach();channelTicket++;rollbackPeer();navigationFailed=recentDocumentFailed&&failedMainNavigation;dismissGatewayMenu();updateGatewayMenu(menu,"closed");}}
   public boolean shouldOverrideUrlLoading(WebView view,WebResourceRequest request){String target=request.getUrl().toString();if(!request.isForMainFrame())return !isolatedPreviewShell(target);if(isolatedPreviewShell(target))return true;if(target.equals("codexbridge://home")&&request.hasGesture()&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)){home();return true;}if(view==web&&ArtifactDownload.accepts(target,ArtifactDownload.documentScope(view.getUrl(),pageOrigin))&&request.hasGesture()){if(!cloudView)downloadArtifact(target);return true;}if(GatewayURL.sameOrigin(target,pageOrigin))return false;if(request.hasGesture()&&("https".equals(request.getUrl().getScheme())||"http".equals(request.getUrl().getScheme())))new AlertDialog.Builder(ui.context).setMessage(L("在浏览器打开外部链接？\n")+request.getUrl().getHost()).setPositiveButton(L("打开"),(d,w)->startActivity(new Intent(Intent.ACTION_VIEW,request.getUrl()))).setNegativeButton(L("取消"),null).show();return true;}
   public void onPageCommitVisible(WebView view,String target){if(view==web&&!navigationFailed&&GatewayURL.sameOrigin(target,pageOrigin)){cancelConnectionDeadline();hideConnectionError();hideEntryProgress();syncWebTheme();status.setVisibility(View.GONE);}}
   public void onPageFinished(WebView view,String target){if(view==web&&cloudView)CloudDiagnostics.record("web.document","loaded",0);if(view==web&&target.equals(failedMainDocument))failedMainDocument=null;if(view==web&&!navigationFailed&&GatewayURL.sameOrigin(target,pageOrigin)){cancelConnectionDeadline();hideConnectionError();hideEntryProgress();pageReady=true;CookieManager.getInstance().flush();view.evaluateJavascript("window.BridgeMobileCapabilities = Object.freeze({ diagnosticsExport: true, fileDownload: true });",null);int epoch=documentEpoch;view.evaluateJavascript(appearance,ignored->{
     String loaded=view.getUrl();boolean restore=target.equals(offlineTarget);
     String document=pageOrigin;
     if(view==web&&epoch==documentEpoch&&!navigationFailed&&
        (restore&&(java.util.Objects.equals(loaded,offlineTarget)||GatewayURL.isChatPage(loaded,document))||
         GatewayURL.isChatPage(loaded,document)&&GatewayURL.isChatPage(target,document))){
      int ticket=generation;
      java.util.function.BooleanSupplier current=()->view==web&&ticket==generation&&epoch==documentEpoch&&
       !navigationFailed&&connectionError==null&&(java.util.Objects.equals(view.getUrl(),offlineTarget)||GatewayURL.isChatPage(view.getUrl(),document));
      if(cloudView)offlineBridge.attachCloud(view,document,cloudName,clipboardToken,cloudArchiveOrigin,cloudDownloadGrant,current);
      else if(directBase!=null)offlineBridge.attachDirect(view,document,origin,computerName(origin),clipboardToken,current);
      else offlineBridge.attach(view,document,computerName(origin),clipboardToken,current);
     }
    });syncWebTheme();status.setVisibility(View.GONE);if(directBase==null){registerPushToken();rememberConnection();}
    if(cloudView&&cloudNotificationTarget!=null){String targetChat=cloudNotificationTarget;cloudNotificationTarget=null;view.loadUrl(targetChat);return;}
    if(pendingStorage!=null){String snapshot=pendingStorage;pendingStorage=null;view.evaluateJavascript("(()=>{const data=JSON.parse("+JSONObject.quote(snapshot)+");if(data.version===2){window.BridgeMobileHandoff?.restore(data);return;}if(data&&typeof data==='object'){for(const [k,v] of Object.entries(data))if(typeof v==='string')localStorage.setItem(k,v);location.reload();}})()",null);}}}
   public void onReceivedError(WebView view,WebResourceRequest req,WebResourceError e){if(view==web&&req.isForMainFrame()){
    failedMainDocument=req.getUrl().toString();failedMainNavigation=true;recentDocumentFailed=true;navigationFailed=true;cancelConnectionDeadline();int code=e.getErrorCode();
    showConnectionError(url,code==ERROR_HOST_LOOKUP||code==ERROR_CONNECT||code==ERROR_TIMEOUT||code==ERROR_IO||code==ERROR_UNKNOWN);
   }}
   public void onReceivedHttpError(WebView view,WebResourceRequest req,WebResourceResponse response){if(view==web&&req.isForMainFrame()&&GatewayURL.sameOrigin(req.getUrl().toString(),pageOrigin)){if(response.getStatusCode()>=400){failedMainDocument=req.getUrl().toString();failedMainNavigation=ConnectionDiscovery.retryableStatus(response.getStatusCode());recentDocumentFailed=true;}if(ConnectionDiscovery.retryableStatus(response.getStatusCode())){navigationFailed=true;cancelConnectionDeadline();showConnectionError(url,true);}}}
  });
  web.setWebChromeClient(new WebChromeClient(){
   @Override public boolean onCreateWindow(WebView parent,boolean dialog,boolean gesture,Message reply){return openPeer(parent,reply);}
   @Override public boolean onJsAlert(WebView view,String url,String message,JsResult result){if(view==web&&isolatedPreviewShell(url)){result.cancel();return true;}return super.onJsAlert(view,url,message,result);}
   @Override public boolean onJsConfirm(WebView view,String url,String message,JsResult result){if(view==web&&isolatedPreviewShell(url)){result.cancel();return true;}return super.onJsConfirm(view,url,message,result);}
   @Override public boolean onJsPrompt(WebView view,String url,String prompt,String value,JsPromptResult result){
    if(isolatedPreviewShell(url)){result.cancel();return true;}
    if(prompt.startsWith("codexbridge-download:")){
     String scope=ArtifactDownload.documentScope(view.getUrl(),pageOrigin);
     if(!prompt.equals("codexbridge-download:"+clipboardToken)||view!=web||!resumed||!view.hasWindowFocus()||!pageReady||navigationFailed||connectionError!=null||
        (cloudView?cloudDownloadGrant==null:directBase==null||!directBase.equals(pageOrigin))||
        !GatewayURL.isChatPage(url,pageOrigin)||!GatewayURL.isChatPage(view.getUrl(),pageOrigin)||
        scope==null||!scope.equals(ArtifactDownload.documentScope(url,pageOrigin))||value==null||value.length()>16384||!ArtifactDownload.accepts(value,scope)){result.cancel();return true;}
     result.confirm("queued");downloadArtifact(value);return true;
    }
    if(prompt.startsWith("codexbridge-read-aloud:")||prompt.startsWith("codexbridge-voice:")){
     boolean library=prompt.equals("codexbridge-voice:"+clipboardToken);
     if((!library&&!prompt.equals("codexbridge-read-aloud:"+clipboardToken))||view!=web||!pageReady||
        navigationFailed||connectionError!=null||
        !GatewayURL.isChatPage(url,pageOrigin)||!GatewayURL.isChatPage(view.getUrl(),pageOrigin)){
      result.cancel();return true;
     }
     if(!resumed||!view.hasWindowFocus()){
      // A chunk requested before the window lost focus may have just arrived.
      // Do not accept it here. The same document must submit it again on resume.
      if(library&&voiceLibrary!=null)result.confirm("waitForFocus");else result.cancel();
      return true;
     }
     if(library){
      if(voiceLibrary==null){
       final int epoch=documentEpoch;
       java.util.function.BooleanSupplier valid=()->view==web&&resumed&&pageReady&&!navigationFailed&&
         connectionError==null&&documentEpoch==epoch&&GatewayURL.isChatPage(view.getUrl(),pageOrigin);
       voiceLibrary=new VoiceLibrary(MainActivity.this,valid,(id,kind,data)->{
        if(valid.getAsBoolean())view.evaluateJavascript("window.BridgeVoiceDevice?.receive("+
          JSONObject.quote(id)+","+JSONObject.quote(kind)+","+JSONObject.quote(data)+")",null);
       });
      }
      boolean tapped=voiceTap>0&&SystemClock.elapsedRealtime()-voiceTap<1600;
      voiceTap=0;
      if(voiceLibrary.command(value,tapped))result.confirm("queued");else result.cancel();
      return true;
     }
     if(reader==null){
      final int epoch=documentEpoch;
      reader=new SystemReader(MainActivity.this,(id,status,position,duration)->{
       if(view==web&&resumed&&pageReady&&documentEpoch==epoch&&GatewayURL.isChatPage(view.getUrl(),pageOrigin))
        view.evaluateJavascript("window.BridgeDeviceReading?.receive("+JSONObject.quote(clipboardToken)+","+
          JSONObject.quote(id)+","+JSONObject.quote(status)+","+position+","+duration+")",null);
      });
     }
     String response=reader.command(value);
     if(response!=null)result.confirm(response);else result.cancel();
     return true;
    }
    if(prompt.equals("codexbridge-system-bars:"+clipboardToken)){
     if(view==web&&view.hasWindowFocus()&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)&&value!=null&&value.length()<100){try{JSONObject colors=new JSONObject(value);String top=colors.getString("top"),bottom=colors.getString("bottom");if(top.matches("#[0-9a-fA-F]{6}")&&bottom.matches("#[0-9a-fA-F]{6}")){systemBars.update(android.graphics.Color.parseColor(top),android.graphics.Color.parseColor(bottom));result.confirm("saved");return true;}}catch(Exception ignored){}}
     result.cancel();return true;
    }
    if(prompt.equals("codexbridge-display:"+clipboardToken)){
     if(view!=web||!resumed||!view.hasWindowFocus()||!GatewayURL.sameOrigin(url,pageOrigin)||!GatewayURL.sameOrigin(view.getUrl(),pageOrigin)||value==null){result.cancel();return true;}
     final String address=origin,document=pageOrigin,cloudStorage=cloudView?cloudArchiveOrigin+"\0cloud":null;final CloudDownloadGrant storageGrant=cloudDownloadGrant;final int screen=generation;
     final String displayGateway=cloudStorage==null?"":prefs.getString("display-gateway:"+cloudArchiveOrigin,"");
     final JSONObject command;try{command=new JSONObject(value);if(!command.getString("id").matches("[0-9]+"))throw new JSONException("id");}catch(Exception invalid){result.cancel();return true;}
     result.confirm("queued");
     displayStorage.execute(()->{
      Object reply=JSONObject.NULL;boolean ok=false;
      try{
       if(cloudStorage!=null&&storageGrant!=null){storageGrant.authorize(address+"/api/auth");reply=DisplayStorage.execute(new java.io.File(getNoBackupFilesDir(),"display-cache"),cloudStorage,displayGateway,command);ok=true;}
       else{JSONObject record=GatewayChannels.record(prefs,address);String id=record==null?"":record.optString("deviceId");
        DeviceBinding.Credential credential=id.isEmpty()?null:DeviceBinding.load(MainActivity.this,GatewayChannels.vault(id));
        if(credential!=null){reply=DisplayStorage.execute(new java.io.File(getNoBackupFilesDir(),"display-cache"),id+"\0"+credential.token,command);ok=true;}}
      }catch(Exception unavailable){}
      final Object response=reply;final boolean success=ok;
      runOnUiThread(()->{if(view==web&&screen==generation&&resumed&&GatewayURL.sameOrigin(view.getUrl(),document))try{
       JSONObject envelope=new JSONObject().put("id",command.getString("id")).put("ok",success).put("value",response);
       view.evaluateJavascript("window.BridgeMobileStorage?.receive("+JSONObject.quote(clipboardToken)+","+envelope.toString()+")",null);
      }catch(Exception ignored){}});
     });return true;
    }
    if(prompt.equals("codexbridge-uu:"+clipboardToken)){
     if(view==web&&view.hasWindowFocus()&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)&&
       ("read".equals(value)||"retry".equals(value))){
      if("retry".equals(value)&&saved().contains(origin)){uuAvailability="checking";rememberConnection();}
      if(uuContext())result.confirm(uu.settings("read"));
      else result.confirm("{\"supported\":false,\"availability\":\""+uuAvailability+"\"}");
      return true;
     }
     if(view==web&&view.hasWindowFocus()&&GatewayURL.sameOrigin(url,pageOrigin)&&uuContext()&&
       ("enable".equals(value)||"disable".equals(value)||"forget".equals(value)))result.confirm(uu.settings(value));else result.cancel();
     return true;
    }
    if(prompt.equals("codexbridge-modal:"+clipboardToken)){
     if(view==web&&view.hasWindowFocus()&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)&&("open".equals(value)||"closed".equals(value)||"immersive".equals(value))){
      updateGatewayMenu(menu,value);result.confirm("saved");
     }else result.cancel();
     return true;
    }
    if(prompt.equals("codexbridge-session:"+clipboardToken)){
     if(view==web&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)){passwordLoginPending=false;authLossAttempted=false;
      if(directBase!=null){
       final String address=origin,localBase=directBase;final int ticket=generation,epoch=documentEpoch;
       DirectTransport.remember(localBase,address,()->view==web&&ticket==generation&&epoch==documentEpoch&&
        localBase.equals(directBase)&&address.equals(origin)&&saved().contains(address)&&GatewayURL.sameOrigin(view.getUrl(),localBase),
        ()->{view.evaluateJavascript("window.BridgeDirect?.saved()",null);
          MonitorService.bindingsChanged();rememberConnection();registerPushToken();offlineBridge.publish();});
      }else{CookieManager.getInstance().flush();MonitorService.bindingsChanged();rememberConnection();}
      result.confirm("saved");}else result.cancel();return true;
    }
    if(prompt.equals("codexbridge-chat-visible:"+clipboardToken)){
     if(view==web&&resumed&&view.hasWindowFocus()&&saved().contains(origin)&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)&&value!=null&&value.length()<=4096){
      try{JSONObject chat=new JSONObject(value);String thread=chat.getString("threadId"),host=chat.getString("host");GatewayURL.chat(origin,thread,host);TaskNotifications.clearChat(MainActivity.this,origin,thread,host);result.confirm("cleared");}catch(Exception e){result.cancel();}
     }else result.cancel();return true;
    }
    if(prompt.equals("codexbridge-auth-lost:"+clipboardToken)){
     if(!cloudView&&!passwordLoginPending&&view==web&&view.hasWindowFocus()&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)&&!authLossAttempted){authLossAttempted=true;if(directBase!=null)view.loadUrl(directBase+"/");else loadWithRecovery(origin,origin+"/",view,generation);result.confirm("recovering");}else result.cancel();return true;
    }
    if(prompt.equals("codexbridge-channels:"+clipboardToken)){
     if(passwordLoginPending||cloudView||view!=web||!resumed||!GatewayURL.sameOrigin(url,pageOrigin)||!GatewayURL.sameOrigin(view.getUrl(),pageOrigin)){result.cancel();return true;}
     String response=channelCommand(value);if(response!=null){result.confirm(response);return true;}
     if("settled".equals(value)){Runnable retry=deferredRoute;deferredRoute=null;if(retry!=null)retry.run();}
     else if("probe".equals(value))raceActive(view.getUrl(),false,null,true);
     else if(value!=null&&value.startsWith("pick:")){
      if(!raceActive(view.getUrl(),false,value.substring(5),false))channelUnavailable();
     }
     result.confirm(channelMenu().toString());return true;
    }
    if(prompt.equals("codexbridge-channel-failure:"+clipboardToken)){
     if(view==web&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)){offlineBridge.publish();if(offlineBridge.networkAvailable())checkChannels(view.getUrl(),true);}
     result.confirm("");return true;
    }
    if(prompt.equals("codexbridge-logout:"+clipboardToken)){
     if(view==web&&view.hasWindowFocus()&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)){
      if(cloudView){offlineBridge.status(cloudArchiveOrigin,"loggedOut");result.confirm("cleared");homeHandler.post(MainActivity.this::home);return true;}
      offlineBridge.status(pageOrigin,"loggedOut");
      clearChannels(origin);DeviceBinding.clear(MainActivity.this,origin);EventClient.forget(origin);MonitorService.bindingsChanged();result.confirm("cleared");
     }else result.cancel();return true;
    }
    if(prompt.equals("codexbridge-theme:"+clipboardToken)){
     if(view==web&&view.hasWindowFocus()&&GatewayURL.sameOrigin(url,pageOrigin)&&GatewayURL.sameOrigin(view.getUrl(),pageOrigin)&&("system".equals(value)||"light".equals(value)||"dark".equals(value))){prefs.edit().putString("settingsTheme",value).apply();result.confirm("saved");}else result.cancel();return true;
    }
    if(prompt.equals("codexbridge-language:"+clipboardToken)){
     if(view!=web||!GatewayURL.sameOrigin(url,pageOrigin)||!GatewayURL.sameOrigin(view.getUrl(),pageOrigin))result.cancel();
     else if("".equals(value))result.confirm(offlineLanguage());
     else if("en".equals(value)||"zh".equals(value)){prefs.edit().putString("language",value).apply();result.confirm("saved");}
     else result.cancel();
     return true;
    }
    if(!prompt.startsWith("codexbridge-copy:"))return false;
    if(view!=web||!view.hasWindowFocus()||!GatewayURL.sameOrigin(url,pageOrigin)||!GatewayURL.sameOrigin(view.getUrl(),pageOrigin)||!prompt.equals("codexbridge-copy:"+clipboardToken)||value==null||value.length()>262144){result.cancel();return true;}
    try{android.content.ClipboardManager clipboard=(android.content.ClipboardManager)getSystemService(CLIPBOARD_SERVICE);clipboard.setPrimaryClip(ClipData.newPlainText("Codex Bridge",value));result.confirm("copied");}catch(RuntimeException e){result.cancel();}
    return true;
   }
   public boolean onShowFileChooser(WebView view,ValueCallback<Uri[]> callback,FileChooserParams params){
    if(files!=null)files.onReceiveValue(null);files=callback;fileView=view;fileGeneration=generation;
    Intent picker=new Intent(Intent.ACTION_OPEN_DOCUMENT);picker.addCategory(Intent.CATEGORY_OPENABLE);picker.setType("*/*");picker.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);picker.putExtra(Intent.EXTRA_ALLOW_MULTIPLE,params.getMode()==FileChooserParams.MODE_OPEN_MULTIPLE);
    ArrayList<String> types=new ArrayList<>();for(String type:params.getAcceptTypes())if(type!=null&&type.contains("/"))types.add(type);
    if(types.size()==1)picker.setType(types.get(0));else if(!types.isEmpty())picker.putExtra(Intent.EXTRA_MIME_TYPES,types.toArray(new String[0]));
    try{startActivityForResult(picker,31);}catch(Exception e){files.onReceiveValue(null);files=null;fileView=null;message(L("没有可用的文件选择器"));}return true;
   }});

  // Only legacy pages lack a view grant. Download callbacks expose no initiating frame.
  WebView downloadView=web;
  web.setDownloadListener((target,agent,disposition,mime,length)->{if(web==downloadView&&!cloudView&&directBase==null)downloadArtifact(target);});
  watchConnection(url,web,generation);
  if(savedHome)watchSavedEntry(base,url,web,generation);
  if(directBase!=null||cloudView||passwordLoginPending)web.loadUrl(url);else loadWithRecovery(base,url,web,generation);monitor();
 }catch(Exception e){message(e.getMessage());}}
 void renderDownload(){downloadCard.render(downloadTask,savingDownload||choosingDownload!=null,openingDownload,updateSession!=null);}
 void downloadArtifact(String target){
  if(preparingUpdate!=null){message(L("电脑正在准备更新，请稍候"));return;}
  if(downloadTask!=null){downloadCard.showTask();renderDownload();message(L("已有下载任务，请先完成或取消"));return;}
  String scope=web==null?null:ArtifactDownload.documentScope(web.getUrl(),pageOrigin);
  if(scope==null||!ArtifactDownload.accepts(target,scope)){message(L("此下载不是当前电脑的附件，请在浏览器中打开"));return;}
  startDownload(origin+target.substring(pageOrigin.length()),origin,origin+scope.substring(pageOrigin.length()),cloudDownloadGrant);
 }
 void startDownload(String target,String base,String scope,ArtifactDownload.RequestHeaders grant){
  if(restoringUpdate){message(L("正在恢复更新，请稍候"));return;}
  try{downloadTask=new ArtifactDownload.Task(target,base,scope,getCacheDir(),grant);downloadCard.showTask();renderDownload();runDownload(downloadTask);}catch(java.io.IOException e){message(e.getMessage());}
 }
 void runDownload(ArtifactDownload.Task task){
  final UpdateInstallSession session=updateSession;task.state=ArtifactDownload.State.READY;renderDownload();
  downloads.execute(()->task.run(()->CookieManager.getInstance().getCookie(DirectTransport.secure(task.url)),value->{
   // Snapshot the event before posting: queued progress callbacks must not become completion events.
   boolean complete=value.state==ArtifactDownload.State.COMPLETE;
   if(complete&&session!=null)try{session.save();}catch(java.io.IOException e){complete=false;if(value.state!=ArtifactDownload.State.CANCELLED){value.state=ArtifactDownload.State.FAILED;value.restartRequired=true;value.error="无法保存待安装更新，请重新下载";}}
   final boolean finished=complete;
   runOnUiThread(()->{if(downloadTask!=value||isFinishing()||isDestroyed())return;renderDownload();if(finished&&session!=null&&updateSession==session&&session.completed()){autoInstallUpdate=true;resumeUpdateInstall();}
   });
  }));
 }
 void downloadAction(){
  ArtifactDownload.Task task=downloadTask;if(task==null||savingDownload||choosingDownload!=null||openingDownload)return;
  if(task.state==ArtifactDownload.State.RUNNING){task.pause();renderDownload();}
  else if(task.state==ArtifactDownload.State.FAILED&&updateSession!=null){chooseUpdateDownload(updateSession.release,null);}
  else if(task.state==ArtifactDownload.State.PAUSED||task.state==ArtifactDownload.State.FAILED){
   if(task.resumable()){runDownload(task);}else{MobileRelease release=updateSession==null?null:updateSession.release;String target=task.url,base=task.origin,scope=task.scope;boolean assisted=task.gatewayUpdate;cancelDownload();if(release!=null){if(assisted)startGatewayUpdate(release,base);else startUpdateDownload(release);}else startDownload(target,base,scope,task.requestHeaders);}
  }else if(task.state==ArtifactDownload.State.COMPLETE){
   Intent save=new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("application/octet-stream").putExtra(Intent.EXTRA_TITLE,task.name);
   try{choosingUpdateFile=updateSession==null?null:task.result().file.getName();choosingDownload=task;renderDownload();startActivityForResult(save,32);}catch(Exception e){choosingDownload=null;choosingUpdateFile=null;renderDownload();message(L("没有可用的文件保存器"));}
  }
 }
 boolean openOfflineTransferAttachment(Uri target){
  if(!resumed||isFinishing()||isDestroyed()||target==null)return false;
  Intent view=new Intent(Intent.ACTION_VIEW).setDataAndType(target,getContentResolver().getType(target))
    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
  view.setClipData(ClipData.newRawUri("",target));
  try{startActivity(view);return true;}
  catch(RuntimeException error){message(L("暂无可打开此文件的应用"));return false;}
 }
 void openDownload(){
  if(updateSession!=null){if(downloadTask!=null&&downloadTask.state==ArtifactDownload.State.FAILED)openUpdateUrl(updateSession.release.download);else installDownloadedUpdate();return;}
  ArtifactDownload.Task task=downloadTask;if(task==null||task.state!=ArtifactDownload.State.COMPLETE||savingDownload||choosingDownload!=null||openingDownload)return;
  openingDownload=true;renderDownload();downloads.execute(()->{
   Uri uri=null;try{uri=DownloadProvider.prepare(this,task.result());}catch(java.io.IOException ignored){}
   final Uri target=uri;runOnUiThread(()->{
    openingDownload=false;if(isFinishing()||isDestroyed())return;renderDownload();if(task!=downloadTask)return;
    if(target==null){message(L("打开失败，请重试或保存文件"));return;}
    Intent view=new Intent(Intent.ACTION_VIEW).setDataAndType(target,getContentResolver().getType(target)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
    view.setClipData(ClipData.newRawUri("",target));
    try{startActivity(view);}catch(ActivityNotFoundException e){message(L("暂无可打开此文件的应用"));}catch(Exception e){message(L("打开失败，请重试或保存文件"));}
   });
  });
 }
 void cancelDownload(){if(preparingUpdate!=null){preparingUpdate.cancel();preparingUpdate=null;}if(updateSession!=null)updateSession.cancel();else if(downloadTask!=null)downloadTask.cancel();downloadTask=null;updateSession=null;autoInstallUpdate=false;renderDownload();}
 void saveDownload(int result,Intent data){
  if(restoringUpdate&&choosingUpdateFile!=null){pendingSaveResult=new Bundle();pendingSaveResult.putInt("result",result);pendingSaveResult.putParcelable("data",data);return;}
  ArtifactDownload.Task task=choosingDownload;choosingDownload=null;choosingUpdateFile=null;
  if(result!=RESULT_OK||data==null||data.getData()==null){renderDownload();return;}
  if(task==null){renderDownload();message(L("保存失败，请重试"));return;}
  Uri target=data.getData();savingDownload=true;renderDownload();downloads.execute(()->{
   boolean ok=false;
   try{if(task==null||task.state!=ArtifactDownload.State.COMPLETE)throw new java.io.IOException();ArtifactDownload.Result download=task.result();
    try(java.io.InputStream in=new java.io.FileInputStream(download.file);java.io.OutputStream out=getContentResolver().openOutputStream(target,"w")){
     if(out==null)throw new java.io.IOException();byte[] buffer=new byte[16384];int count;while((count=in.read(buffer))!=-1){if(task.state!=ArtifactDownload.State.COMPLETE)throw new java.io.IOException();out.write(buffer,0,count);}
    }if(task.state!=ArtifactDownload.State.COMPLETE)throw new java.io.IOException();ok=true;
   }catch(Exception e){try{android.provider.DocumentsContract.deleteDocument(getContentResolver(),target);}catch(Exception ignored){}}
   final boolean saved=ok;runOnUiThread(()->{savingDownload=false;if(isFinishing()||isDestroyed())return;if(task==downloadTask){if(saved)cancelDownload();else renderDownload();Toast.makeText(this,L(saved?"文件已保存":"保存失败，请重试"),Toast.LENGTH_LONG).show();}else renderDownload();});
  });
 }
 boolean openIntent(Intent intent){if(AppUpdateNotifications.ACTION.equals(intent.getAction())){root.post(()->showAppUpdate());return web!=null;}final int request=++navigationRequest;try{String base=intent.getStringExtra("origin"),thread=intent.getStringExtra("thread"),host=intent.getStringExtra("host");Uri link=intent.getData();if(link!=null){if(!"codexbridge".equals(link.getScheme())||!"open".equals(link.getHost()))return false;base=link.getQueryParameter("origin");thread=link.getQueryParameter("thread");host=link.getQueryParameter("host");}if(base==null)return false;if(openCloudNotification(base,thread,host==null?"local":host))return true;base=activeChannel(base);if(!saved().contains(base)){message(L("请先扫码保存通知对应的电脑，再打开聊天。"));return false;}String target=thread==null||thread.isEmpty()?base+"/":GatewayURL.chat(base,thread,host==null?"local":host);requestConnection(true);if(thread==null||thread.isEmpty()||!reuseChat(target,base,request))connect(target);return true;}catch(Exception e){message(L("通知链接无效"));return false;}}
 boolean reuseChat(String target,String base,int request){
  if(web==null||!base.equals(origin)||!GatewayURL.isChatPage(web.getUrl(),pageOrigin))return false;
  final WebView current=web;final int ticket=generation;
  final String binding=EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(base)+"/"),base);
  if(binding.isEmpty())return false;
  String hash="#"+Uri.parse(target).getEncodedFragment();
  current.evaluateJavascript("(()=>typeof window.BridgeOpenChatLink==='function'&&window.BridgeOpenChatLink("+JSONObject.quote(hash)+"))()",accepted->{
   if(web!=current||ticket!=generation||request!=navigationRequest||!base.equals(origin)||!saved().contains(base)||!GatewayURL.isChatPage(current.getUrl(),pageOrigin)||!binding.equals(EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(base)+"/"),base)))return;
   if(!"true".equals(accepted))connect(target);else rememberConnection();
  });
  return true;
 }
 @Override protected void onNewIntent(Intent intent){super.onNewIntent(intent);setIntent(intent);String result=uu.callback(intent.getData());if(result==null)openIntent(intent);else uuNotice(result);}
 void computerChoice(LinearLayout content,String name,String detail,Runnable select){
  LinearLayout card=column();card.setBackground(ui.face(ui.surface,16));card.setClipToOutline(true);
  LinearLayout row=ui.row(name,detail);
  ((TextView)((LinearLayout)row.getChildAt(0)).getChildAt(0)).setTypeface(android.graphics.Typeface.create("sans-serif-medium",0));
  row.addView(ui.icon("chevron",ui.muted),new LinearLayout.LayoutParams(dp(24),dp(24)));
  ui.clickable(row,select);card.addView(row);add(card,content,12);
 }
 Dialog panel(String title,LinearLayout content){
  resetExitGesture();
  Dialog dialog=new Dialog(ui.context);dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
  LinearLayout body=column();body.setBackground(background(pageColor(),22));body.setPadding(dp(18),dp(12),dp(18),dp(12));
  LinearLayout heading=new LinearLayout(ui.context);heading.setGravity(Gravity.CENTER_VERTICAL);TextView name=text(title,23);name.setTypeface(null,android.graphics.Typeface.BOLD);heading.addView(name,new LinearLayout.LayoutParams(0,-2,1));Button done=button(L("完成"),dialog::dismiss);heading.addView(done);body.addView(heading);
  ScrollView scroll=new ScrollView(ui.context);content.setPadding(0,dp(20),0,dp(16));scroll.addView(content);body.addView(scroll,new LinearLayout.LayoutParams(-1,0,1));
  dialog.setContentView(body);dialog.show();dialog.getWindow().setBackgroundDrawableResource(android.R.color.transparent);dialog.getWindow().setLayout(getResources().getDisplayMetrics().widthPixels-dp(24),getResources().getDisplayMetrics().heightPixels-dp(100));return dialog;
 }
 void clearInbox(String base,JSONObject data,Runnable done){
  final int ticket=generation;final CloudNotificationSources.Source source=CloudNotificationSources.get(base);final String network=source==null?base:source.origin;final String binding=source==null?EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(base)+"/"),base):source.identity();worker.execute(()->{try{
   JSONObject auth=EventClient.request(network,"/api/auth",null,null,source);
   if(!notificationCurrent(base,source,binding))return;
   JSONObject snapshot=EventClient.request(network,"/api/mobile/events/read",new JSONObject().put("provider","all").put("streamId",data.getString("streamId")).put("through",data.getLong("cursor")),auth.getString("csrf"),source);
   runOnUiThread(()->{if(ticket!=generation||!notificationCurrent(base,source,binding))return;ComputerNotifications.update(base,binding,snapshot);done.run();});
  }catch(Exception error){runOnUiThread(()->{if(ticket==generation)message(error.getMessage());});}});
 }
 void inbox(){
  LinearLayout content=column();
  Dialog dialog=panel(L("通知"),content);
  Set<String> sources=notificationAddresses();
  if(sources.size()==1)readInbox(dialog,content,sources.iterator().next());
  else chooseInbox(dialog,content);
 }
 private String inboxChannel(String base){
  return GatewayURL.cloudArchive(base)?L("云服务"):OfflineArchive.channelLabel(base);
 }
 private void chooseInbox(Dialog dialog,LinearLayout content){
  content.removeAllViews();
  List<String> addresses=new ArrayList<>(notificationAddresses());
  addresses.sort((a,b)->Long.compare(lastConnected(b),lastConnected(a)));
  if(addresses.isEmpty()){add(text(L("请先连接并登录电脑"),16),content,0);return;}
  for(String base:addresses)computerChoice(content,computerName(base),inboxChannel(base),()->readInbox(dialog,content,base));
 }
 private void readInbox(Dialog dialog,LinearLayout content,String base){
  if(!notificationAddresses().contains(base)){chooseInbox(dialog,content);return;}
  content.removeAllViews();
  LinearLayout actions=new LinearLayout(ui.context);
  Button choose=button(L("选择电脑"),()->chooseInbox(dialog,content));
  Button refresh=button(L("刷新"),()->readInbox(dialog,content,base));
  for(Button button:new Button[]{choose,refresh}){
   button.setTextSize(14);button.setMinHeight(dp(48));button.setPadding(dp(6),dp(6),dp(6),dp(6));
   LinearLayout.LayoutParams size=new LinearLayout.LayoutParams(0,-1,1);
   if(button==choose)size.setMarginEnd(dp(8));
   actions.addView(button,size);
  }
  add(actions,content,12);
  add(computerTitle(computerName(base)),content,0);
  TextView channel=text(inboxChannel(base),13);channel.setTextColor(mutedColor());add(channel,content,12);
  TextView loading=text(L("正在读取通知…"),16);add(loading,content,12);
  final CloudNotificationSources.Source source=CloudNotificationSources.get(base);
  if(source==null&&GatewayURL.cloudArchive(base)){loading.setText(L("电脑暂未连接，请连接后重试"));return;}
  final String network=source==null?base:source.origin;
  final String binding=source==null?EventClient.sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(base)+"/"),base):source.identity();
  final int ticket=generation;
  java.util.function.BooleanSupplier current=()->dialog.isShowing()&&actions.getParent()==content&&ticket==generation;
  refresh.setEnabled(false);
  worker.execute(()->{try{JSONObject data=EventClient.read(network,null,null,null,null,source);runOnUiThread(()->{
   if(!current.getAsBoolean())return;
   refresh.setEnabled(true);
   if(!notificationCurrent(base,source,binding)){loading.setText(L("电脑暂未连接，请连接后重试"));return;}
   if(!data.optBoolean("enabled")){loading.setText(L("请在电脑 Preview 的手机通知中开启“手机 App 通知收件箱”并保存。"));return;}
   content.removeView(loading);
   String clearKey="cleared:"+base+":"+data.optString("streamId");long cleared=prefs.getLong(clearKey,0);JSONArray events=new JSONArray();JSONArray all=data.optJSONArray("events");if(all!=null)for(int n=0;n<all.length();n++){JSONObject e=all.optJSONObject(n);if(e!=null&&e.optLong("sequence")>cleared)events.put(e);}
   if(events.length()>0)add(button(L("清空通知"),()->new AlertDialog.Builder(ui.context)
    .setTitle(L("清空通知？")).setMessage(computerName(base)).setNegativeButton(L("取消"),null)
    .setPositiveButton(L("清空通知"),(d,w)->{
     if(!current.getAsBoolean()||!notificationCurrent(base,source,binding))return;
     clearInbox(base,data,()->{prefs.edit().putLong(clearKey,data.optLong("cursor")).apply();renderComputerNotifications();android.app.NotificationManager nm=(android.app.NotificationManager)getSystemService(NOTIFICATION_SERVICE);Set<String> tags=new HashSet<>();if(all!=null)for(int n=0;n<all.length();n++){JSONObject e=all.optJSONObject(n);if(e!=null&&e.optLong("sequence")<=data.optLong("cursor"))tags.add(e.optString("id"));}for(android.service.notification.StatusBarNotification note:nm.getActiveNotifications()){Bundle extra=note.getNotification().extras;String prefix="bridge|"+base+"|";boolean remote=false;if(note.getTag()!=null&&note.getTag().startsWith(prefix)){try{remote=Long.parseLong(note.getTag().substring(prefix.length()))<=data.optLong("cursor");}catch(NumberFormatException ignored){}}if(remote||tags.contains(note.getTag())||(base.equals(extra.getString("bridgeOrigin"))&&extra.getLong("bridgeSequence",0)<=data.optLong("cursor")))nm.cancel(note.getTag(),note.getId());}if(current.getAsBoolean())readInbox(dialog,content,base);
     });
    }).show()),content,12);
   if(events.length()==0){LinearLayout empty=card();add(text(L("暂无通知"),18),empty,8);add(text(L("在聊天中开启“提醒”，任务完成或需要你处理时，会记录在这里。"),14),empty,0);add(empty,content,12);return;}
   for(int i=events.length()-1;i>=0;i--){JSONObject event=events.optJSONObject(i);if(event==null)continue;LinearLayout item=card();TextView title=text(event.optString("title",L("任务提醒")),17);title.setTypeface(null,android.graphics.Typeface.BOLD);add(title,item,8);
    String detail=event.optString("quotaDetail",event.optString("body"));
    if(!detail.isEmpty())add(text(detail,14),item,8);
    if(event.has("createdAt")){TextView time=text(java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.SHORT,java.text.DateFormat.SHORT).format(new Date((long)(event.optDouble("createdAt")*1000))),12);time.setTextColor(mutedColor());add(time,item,8);}
    String thread=event.optString("quotaRoute",event.optString("threadId")),host=event.optString("host");
    if(!thread.isEmpty())add(button(L(event.has("quotaRoute")?"查看额度  ↗":"查看聊天  ↗"),()->{
     if(!current.getAsBoolean()||!notificationCurrent(base,source,binding))return;
     try{String target=GatewayURL.chat(base,thread,host);dialog.dismiss();if(!openCloudNotification(base,thread,host)){requestConnection(true);connect(target);}}
     catch(Exception e){message(L("聊天链接无效"));}
    }),item,0);
    add(item,content,12);
   }
  });}catch(Exception e){runOnUiThread(()->{
   if(!current.getAsBoolean())return;
   refresh.setEnabled(true);loading.setText(L("电脑暂未连接，请连接后重试"));
  });}});
 }
 boolean cloudAvailable(){return cloud!=null;}
 void cloudAccount(){if(cloud!=null)cloud.account();}
 void cloudAccountsChanged(String... profiles){if(web==null){home();return;}if(cloudView)for(String profile:profiles)if(profile.equals(cloudProfile)){home();return;}}
 void closeCloudProfile(String profile){if(cloudView&&profile.equals(cloudProfile))home();}
 void cloudProfileSignedOut(String profile){for(String address:prefs.getStringSet("cloud-archives:"+profile,Collections.emptySet()))offlineBridge.status(address,"loggedOut");}
 void cloudBindingForgotten(String profile,String binding,String address){
  if(GatewayURL.cloudArchive(address)){
   offlineBridge.status(address,"loggedOut");
   String key="cloud-archives:"+profile;Set<String> archives=new HashSet<>(prefs.getStringSet(key,Collections.emptySet()));archives.remove(address);
   prefs.edit().putStringSet(key,archives).remove("last-opened:"+address).remove("recent-connected:"+address).remove("cloud-notification-route:"+address).apply();
  }
  MonitorService.bindingsChanged();
  if(cloudView&&profile.equals(cloudProfile)&&binding.equals(cloudBinding))home();
 }
 TextView computerTitle(String name){TextView title=text(name,17);title.setTypeface(null,android.graphics.Typeface.BOLD);title.setMaxLines(2);title.setEllipsize(android.text.TextUtils.TruncateAt.END);title.setPadding(0,dp(5),dp(8),dp(5));return title;}
 View computerStatusDot(boolean known,boolean online){View dot=new View(ui.context);android.graphics.drawable.GradientDrawable shape=new android.graphics.drawable.GradientDrawable();shape.setShape(android.graphics.drawable.GradientDrawable.OVAL);shape.setColor(known&&online?(ui.dark?0xff73cda6:0xff23815b):android.graphics.Color.TRANSPARENT);if(!known||!online)shape.setStroke(ui.dp(1.5f),homeMutedColor());dot.setBackground(shape);dot.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);return dot;}
 void cloudProgress(String name){clear();header(true);status.setVisibility(View.GONE);LinearLayout panel=column();panel.setGravity(Gravity.CENTER_VERTICAL);panel.setPadding(dp(24),0,dp(24),0);entryProgress=panel;root.addView(panel,new LinearLayout.LayoutParams(-1,0,1));panel.addView(text(L("正在连接 · ")+name,20));panel.addView(button(L("取消"),this::home));}
 void settings(){if(settingsPage==null||!settingsPage.isShowing()){settingsPage=new SettingsPage(this,0);settingsPage.show();}}
 void reopenSettings(SettingsPage previous){if(previous!=settingsPage||!previous.isShowing()||previous.isClosing())return;SettingsPage replacement=previous.replacement();previous.dismiss();settingsPage=replacement;settingsPage.show();}
 String mobileUserAgent(){return MobileIdentity.userAgent(this);}
 String appVersion(){try{return getPackageManager().getPackageInfo(getPackageName(),0).versionName;}catch(Exception e){return "2.0.0";}}
 void openUpdateUrl(String url){try{startActivity(new Intent(Intent.ACTION_VIEW,Uri.parse(url)));}catch(ActivityNotFoundException e){message(L("没有可用的浏览器，请在电脑上打开 GitHub Release。"));}}
 void checkUpdate(SettingsPage dialog,View check,TextView updateStatus){
  check.setEnabled(false);updateStatus.setText(L("正在检查更新…"));final String current=appVersion(),gateway=selectedUpdateGateway();final int ticket=generation;
  worker.execute(()->{
   MobileRelease candidate=null;String problem=null;
   java.net.HttpURLConnection connection=null;
   try{
    connection=(java.net.HttpURLConnection)new java.net.URL(MobileRelease.API).openConnection();connection.setConnectTimeout(15000);connection.setReadTimeout(15000);connection.setInstanceFollowRedirects(false);connection.setRequestProperty("Accept","application/vnd.github+json");connection.setRequestProperty("User-Agent","Codex-Mobile-Bridge/"+current);
    if(connection.getResponseCode()!=200)throw new java.io.IOException();
    java.io.ByteArrayOutputStream bytes=new java.io.ByteArrayOutputStream();
    try(java.io.InputStream in=connection.getInputStream()){byte[] block=new byte[8192];int n;while((n=in.read(block))!=-1){if(bytes.size()+n>4*1024*1024)throw new java.io.IOException();bytes.write(block,0,n);}}
    JSONArray rows=new JSONArray(bytes.toString("UTF-8"));
    for(int i=0;i<rows.length();i++){JSONObject row=rows.getJSONObject(i);JSONArray assets=row.optJSONArray("assets");if(assets==null)continue;
     for(int j=0;j<assets.length();j++){JSONObject asset=assets.getJSONObject(j);String tag=row.optString("tag_name");if(!MobileRelease.eligible(current,tag,row.optBoolean("draft",true),row.optBoolean("prerelease",true),asset.optString("name"),asset.optString("browser_download_url")))continue;
      String version=tag.substring(1);if(candidate==null||MobileRelease.compare(version,candidate.version)>0){String notes=row.optString("body");String digest=asset.optString("digest",null);candidate=new MobileRelease(version,notes.substring(0,Math.min(notes.length(),12000)),asset.optLong("size",-1),digest);}
     }
    }
   }catch(Exception e){problem=L("检查失败，请检查网络后重试。也可以打开版本页面。");}finally{if(connection!=null)connection.disconnect();}
   if(problem!=null&&!gateway.isEmpty()){
    runOnUiThread(()->{if(dialog.isShowing())updateStatus.setText(L("正在通过电脑检查更新…"));});
    try{candidate=new GatewayUpdate(gateway,()->CookieManager.getInstance().getCookie(gateway+"/")).check(current);problem=null;}catch(Exception e){problem=L("手机无法连接 GitHub，电脑协助更新也未成功。")+"\n"+L(e.getMessage()==null?"请检查网络后重试":e.getMessage());}
   }
   final MobileRelease result=candidate;final String error=problem;
   runOnUiThread(()->{if(isFinishing()||isDestroyed()||!dialog.isShowing())return;check.setEnabled(true);if(ticket!=generation){updateStatus.setText(L("电脑连接已变化，请重新检查更新"));return;}
    if(error!=null){updateStatus.setText(error);new AlertDialog.Builder(ui.context).setMessage(error).setNegativeButton(L("关闭"),null).setPositiveButton(L("打开 GitHub 版本页"),(d,w)->openUpdateUrl(MobileRelease.REPO+"/releases")).show();return;}
    if(result==null){updateStatus.setText(L("当前已是此通道最新版本。"));return;}
    final String skipKey="skip-mobile-update:"+MobileRelease.channel(current),title=L(result.version.equals(prefs.getString(skipKey,""))?"已跳过此版本，仍可手动更新":"发现新版本")+" "+result.version;
    updateStatus.setText(title);
    try{AppUpdateNotifications.receive(this,new JSONObject().put("schema",1).put("releases",new JSONArray().put(AppUpdateNotice.encode(result).put("prerelease",result.version.contains("-")))));}catch(JSONException ignored){}
    showAppUpdateRelease(result,dialog);
   });
  });
 }
 java.io.File updateDirectory(){return new java.io.File(getFilesDir(),"pending-update");}
 void updateProblem(String text,MobileRelease release){new AlertDialog.Builder(ui.context).setMessage(L(text)).setNegativeButton(L("关闭"),null).setPositiveButton(L("打开 GitHub 版本页"),(d,w)->openUpdateUrl(release.page())).show();}
 void chooseUpdateDownload(MobileRelease release,Dialog settingsDialog){
  Dialog dialog=new Dialog(ui.context);dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
  LinearLayout content=column();content.setPadding(dp(22),dp(22),dp(22),dp(16));content.setBackground(background(surfaceColor(),26));
  TextView title=text(L("选择下载方式"),22);title.setTypeface(null,android.graphics.Typeface.BOLD);title.setPadding(0,0,0,0);add(title,content,22);
  add(updateDownloadOption("ic_phone","手机下载","从 GitHub 直接下载到手机",()->{if(startUpdateDownload(release)){dialog.dismiss();if(settingsDialog!=null)settingsDialog.dismiss();}}),content,10);
  add(updateDownloadOption("ic_computer","电脑下载","电脑从 GitHub 下载，再传到手机",()->{if(startGatewayUpdate(release,selectedUpdateGateway())){dialog.dismiss();if(settingsDialog!=null)settingsDialog.dismiss();}}),content,14);
  Button cancel=button(L("取消"),dialog::dismiss);cancel.setTextColor(0xff727782);cancel.setBackground(new android.graphics.drawable.RippleDrawable(android.content.res.ColorStateList.valueOf(0x10202124),background(surfaceColor(),12),null));add(cancel,content,0);
  ScrollView scroll=new ScrollView(ui.context);scroll.setFillViewport(true);scroll.addView(content);dialog.setContentView(scroll);dialog.setCanceledOnTouchOutside(true);dialog.show();
  Window window=dialog.getWindow();window.setBackgroundDrawableResource(android.R.color.transparent);window.setDimAmount(.34f);window.setLayout(Math.min(dp(420),getResources().getDisplayMetrics().widthPixels-dp(32)),WindowManager.LayoutParams.WRAP_CONTENT);
 }
 LinearLayout updateDownloadOption(String drawable,String title,String detail,Runnable action){
  LinearLayout row=new LinearLayout(ui.context);row.setGravity(Gravity.CENTER_VERTICAL);row.setPadding(dp(14),dp(17),dp(12),dp(17));row.setMinimumHeight(dp(88));row.setBackground(new android.graphics.drawable.RippleDrawable(android.content.res.ColorStateList.valueOf(0x14202124),background(0xfff5f6f8,17),null));
  ImageView image=new ImageView(ui.context);image.setImageResource(getResources().getIdentifier(drawable,"drawable",getPackageName()));image.setScaleType(ImageView.ScaleType.FIT_CENTER);image.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);row.addView(image,new LinearLayout.LayoutParams(dp(30),dp(30)));
  LinearLayout labels=column();LinearLayout.LayoutParams labelParams=new LinearLayout.LayoutParams(0,-2,1);labelParams.setMarginStart(dp(13));labelParams.setMarginEnd(dp(8));row.addView(labels,labelParams);
  TextView heading=text(L(title),16);heading.setTypeface(null,android.graphics.Typeface.BOLD);heading.setPadding(0,0,0,dp(5));heading.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);labels.addView(heading);
  TextView description=text(L(detail),13);description.setTextColor(0xff747983);description.setPadding(0,0,0,0);description.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);labels.addView(description);
  TextView arrow=text("›",24);arrow.setTextColor(0xffa3a7ae);arrow.setPadding(0,0,0,0);arrow.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);row.addView(arrow);
  row.setContentDescription(L(title)+"，"+L(detail));row.setFocusable(true);row.setOnClickListener(v->action.run());return row;
 }
 String selectedUpdateGateway(){return !origin.isEmpty()&&saved().contains(origin)?origin:"";}
 boolean startUpdateDownload(MobileRelease release){
  if(restoringUpdate){message(L("正在恢复更新，请稍候"));return false;}
  if(preparingUpdate!=null||(downloadTask!=null&&(updateSession==null||downloadTask.state!=ArtifactDownload.State.FAILED))){message(L("已有下载任务，请先完成或取消"));return false;}
  if(downloadTask!=null){
   if(!downloadTask.gatewayUpdate&&updateSession.release==release&&downloadTask.resumable()){runDownload(downloadTask);return true;}
   cancelDownload();
  }
  try{java.io.File directory=updateDirectory();if(!directory.isDirectory()&&!directory.mkdirs())throw new java.io.IOException("无法保存待安装更新，请重新下载");
   downloadTask=new ArtifactDownload.Task(release.download,MobileRelease.REPO,directory,release.size,release.sha256,MobileRelease.asset(release.version));updateSession=new UpdateInstallSession(release,downloadTask,directory);downloadCard.showTask();renderDownload();runDownload(downloadTask);return true;
  }catch(java.io.IOException e){updateSession=null;downloadTask=null;updateProblem(e.getMessage(),release);return false;}
 }
 boolean startGatewayUpdate(MobileRelease release,String gateway){
  if(restoringUpdate||preparingUpdate!=null||(downloadTask!=null&&(updateSession==null||downloadTask.state!=ArtifactDownload.State.FAILED))){message(L("已有下载任务，请先完成或取消"));return false;}
  if(gateway.isEmpty()||!gateway.equals(selectedUpdateGateway())){updateProblem("请先连接并登录电脑网关",release);return false;}
  if(downloadTask!=null&&downloadTask.gatewayUpdate&&updateSession.release==release&&gateway.equals(downloadTask.origin)&&downloadTask.resumable()){runDownload(downloadTask);return true;}
  final GatewayUpdate helper;try{helper=new GatewayUpdate(gateway,()->CookieManager.getInstance().getCookie(gateway+"/"));}catch(java.io.IOException e){updateProblem(e.getMessage(),release);return false;}
  preparingUpdate=helper;final int ticket=generation;LinearLayout content=column();content.setPadding(dp(24),dp(12),dp(24),dp(12));
  TextView detail=text(L("电脑正在下载更新…"),15);add(detail,content,12);ProgressBar progress=new ProgressBar(this,null,android.R.attr.progressBarStyleHorizontal);progress.setMax(1000);progress.setIndeterminate(true);add(progress,content,8);
  AlertDialog dialog=new AlertDialog.Builder(ui.context).setTitle(L("通过电脑更新")+" · "+release.version).setView(content).setNegativeButton(L("取消"),(d,w)->{helper.cancel();if(preparingUpdate==helper)preparingUpdate=null;}).create();dialog.setCanceledOnTouchOutside(false);dialog.setOnCancelListener(d->{helper.cancel();if(preparingUpdate==helper)preparingUpdate=null;});dialog.show();
  downloads.execute(()->{
   ArtifactDownload.Task ready=null;String error=null;
   try{String identifier=helper.prepare(release,(downloaded,size)->runOnUiThread(()->{if(preparingUpdate!=helper||isDestroyed())return;progress.setIndeterminate(false);progress.setProgress((int)(downloaded*1000/size));detail.setText(L("电脑正在下载更新…")+" "+(downloaded*100/size)+"%");}));
    java.io.File directory=updateDirectory();if(!directory.isDirectory()&&!directory.mkdirs())throw new java.io.IOException("无法保存待安装更新，请重新下载");ready=ArtifactDownload.Task.gatewayUpdate(gateway,identifier,release,directory);
   }catch(Exception e){error=e.getMessage()==null?"电脑协助更新失败，请重试":e.getMessage();}
   final ArtifactDownload.Task task=ready;final String problem=error;
   runOnUiThread(()->{
    if(isDestroyed()||isFinishing()||preparingUpdate!=helper||ticket!=generation||!gateway.equals(selectedUpdateGateway())){if(task!=null)task.cancel();if(!isDestroyed())dialog.dismiss();return;}
    preparingUpdate=null;dialog.dismiss();
    if(problem!=null){updateProblem(problem,release);return;}
    if(updateSession!=null)updateSession.cancel();else if(downloadTask!=null)downloadTask.cancel();
    downloadTask=task;updateSession=new UpdateInstallSession(release,task,updateDirectory());downloadCard.showTask();renderDownload();runDownload(task);
   });
  });return true;
 }
 void restoreUpdate(){
  restoringUpdate=true;final String current=appVersion();downloads.execute(()->{
   UpdateInstallSession saved=null;boolean invalid=false;try{saved=UpdateInstallSession.restore(updateDirectory(),current);}catch(java.io.InterruptedIOException interrupted){return;}catch(java.io.IOException e){if(Thread.currentThread().isInterrupted())return;invalid=true;UpdateInstallSession.discard(updateDirectory());}
   final UpdateInstallSession recovered=saved;final boolean failed=invalid;runOnUiThread(()->{
    if(isFinishing()||isDestroyed())return;restoringUpdate=false;
    if(recovered!=null){updateSession=recovered;downloadTask=recovered.task;try{if(downloadTask.result().file.getName().equals(choosingUpdateFile))choosingDownload=downloadTask;}catch(java.io.IOException ignored){}downloadCard.showTask();renderDownload();}
    else if(failed)message(L("待安装更新已失效，请重新检查更新"));
    if(pendingSaveResult!=null){Bundle result=pendingSaveResult;pendingSaveResult=null;saveDownload(result.getInt("result"),result.getParcelable("data"));}
    resumeUpdateInstall();
   });
  });
 }
 void resumeUpdateInstall(){
  if(!resumed||updateSession==null||savingDownload||choosingDownload!=null)return;
  if(updateSession.waitingPermission()){
   try{updateSession.permissionReturned();}catch(java.io.IOException e){updateProblem("无法保存待安装更新，请重新下载",updateSession.release);return;}
   if(Build.VERSION.SDK_INT>=26&&!getPackageManager().canRequestPackageInstalls()){updateProblem("请在系统设置中允许此应用安装未知来源应用。",updateSession.release);return;}
   installDownloadedUpdate();
  }else if(autoInstallUpdate){autoInstallUpdate=false;installDownloadedUpdate();}
 }
 void installDownloadedUpdate(){
  final ArtifactDownload.Task task=downloadTask;final UpdateInstallSession session=updateSession;if(!resumed||task==null||session==null||task.state!=ArtifactDownload.State.COMPLETE||openingDownload||savingDownload||choosingDownload!=null||!session.beginInstall())return;
  if(Build.VERSION.SDK_INT>=26&&!getPackageManager().canRequestPackageInstalls()){try{session.awaitPermission();startActivity(new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,Uri.parse("package:"+getPackageName())));}catch(Exception e){try{session.permissionReturned();}catch(java.io.IOException ignored){}session.finishInstall();updateProblem("无法打开安装权限设置，请在系统设置中允许此应用安装未知来源应用。",session.release);}return;}
  openingDownload=true;renderDownload();downloads.execute(()->{
   Uri uri=null;try{task.verifyCompletedUpdate();uri=DownloadProvider.prepare(this,task.result());}catch(java.io.IOException ignored){}
   final Uri target=uri;runOnUiThread(()->{openingDownload=false;session.finishInstall();if(isFinishing()||isDestroyed()||task!=downloadTask)return;renderDownload();if(target==null){updateProblem("安装包准备失败，请重新下载",session.release);return;}if(!resumed)return;Intent install=new Intent(Intent.ACTION_VIEW).setDataAndType(target,"application/vnd.android.package-archive").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);install.setClipData(ClipData.newRawUri("",target));try{startActivity(install);}catch(ActivityNotFoundException e){updateProblem("系统没有可用的安装器，请保存 APK 后手动安装",session.release);}catch(Exception e){updateProblem("打开安装器失败，请重试",session.release);}});
  });
 }
 void enableNativePush(){
  if(Build.VERSION.SDK_INT>=33&&checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS},24);return;}
  try{Class<?> provider=Class.forName("io.github.try2love.codexbridge.FirebaseBootstrap");prefs.edit().putBoolean("nativePushEnabled",true).apply();provider.getMethod("enable",MainActivity.class).invoke(null,this);}catch(Exception e){prefs.edit().putBoolean("nativePushEnabled",false).apply();message(L("此预览尚未配置系统推送项目。当前仅同步收件箱；配置 Firebase 或厂商推送后才能启用后台任务提醒。"));}
 }
 void registerPushToken(){if(cloudView)return;String token=prefs.getString("fcmToken","");if(!token.isEmpty()&&prefs.getBoolean("nativePushEnabled",false))worker.execute(()->{try{EventClient.register(this,token);}catch(Exception ignored){/* Retry after authenticated page load or resume. */}});}
 void toggleBackgroundNotifications(){
  if(prefs.getBoolean("backgroundNotifications",false)){prefs.edit().putBoolean("backgroundNotifications",false).apply();MonitorService.refresh();return;}
  if(Build.VERSION.SDK_INT>=33&&checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS},26);return;}
  if(!((NotificationManager)getSystemService(NOTIFICATION_SERVICE)).areNotificationsEnabled()){message(L("请在系统设置中允许通知。"));return;}
  prefs.edit().putBoolean("backgroundNotifications",true).apply();monitor();
  if(!MonitorService.startBackground(this))message(L("后台通知启动失败，请重新打开 App 后再试。"));
 }
 void requestStartupNotifications(){
  TaskNotifications.createChannel(this,"foreground-tasks");
  // A stored false is an explicit choice (including a denied startup request).
  if(prefs.contains("alerts"))return;
  prefs.edit().putBoolean("alerts",false).apply();
  if(Build.VERSION.SDK_INT>=33&&checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS},25);return;}
  prefs.edit().putBoolean("alerts",((NotificationManager)getSystemService(NOTIFICATION_SERVICE)).areNotificationsEnabled()).apply();
 }
 void toggleNotifications(){if(prefs.getBoolean("alerts",false)){SharedPreferences.Editor edit=prefs.edit().putBoolean("alerts",false);if(!prefs.getBoolean(AppUpdateNotifications.ENABLED,true))edit.putBoolean("backgroundNotifications",false);edit.apply();MonitorService.refresh();return;}if(Build.VERSION.SDK_INT>=33&&checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS},22);return;}if(!((NotificationManager)getSystemService(NOTIFICATION_SERVICE)).areNotificationsEnabled()){message(L("请在系统设置中允许通知。"));return;}prefs.edit().putBoolean("alerts",true).apply();monitor();}
 void testNotification(){if(Build.VERSION.SDK_INT>=33&&checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS},23);return;}String base=origin;new Handler().postDelayed(()->{try{TaskNotifications.show(this,base,new JSONObject().put("id","test").put("title",L("手机通知测试")).put("body",L("本机通知已开启")));}catch(Exception ignored){}},10000);message(L("10 秒后显示本地测试通知，可以先返回桌面。此测试不代表远程推送已经接通。"));}
 void confirmRemove(){confirmRemove(origin);}
 void confirmRemove(String target){
  CheckBox erase=new CheckBox(ui.context);erase.setText(L("同时删除缓存"));erase.setChecked(false);erase.setPadding(dp(20),0,dp(20),0);
  new AlertDialog.Builder(ui.context).setTitle(L("移除这台电脑？")).setMessage(target+"\n\n"+L("清除本机保存的连接和登录状态，电脑上的聊天不受影响。")).setView(erase)
   .setNegativeButton(L("取消"),null).setPositiveButton(L("移除"),(d,w)->{
    CookieManager cookies=CookieManager.getInstance();
    String cloudCookie=ArtifactDownload.cloudCookie(cookies.getCookie(DirectTransport.secure(target)+"/"),target);
    if(downloadTask!=null&&downloadTask.origin.equals(target))cancelDownload();
    if(target.equals(origin))offlineBridge.detach();
    final int ticket=generation;
    offlineBridge.unlink(target,erase.isChecked(),()->worker.execute(()->{
     try{
      JSONObject auth=EventClient.request(target,"/api/auth",null,null);
      if(auth.optBoolean("authenticated"))EventClient.request(target,"/api/logout",new JSONObject(),auth.getString("csrf"));
     }catch(Exception ignored){/* Offline removal is local; server session expiry still applies. */}
     DeviceBinding.clear(this,target);
     runOnUiThread(()->{
      clearChannels(target);Set<String> values=saved();values.remove(target);EventClient.forget(target);
      String expired=ArtifactDownload.expiredCloudCookie(target,cloudCookie,cookies.getCookie(DirectTransport.secure(target)+"/"));
      if(!expired.isEmpty()){cookies.setCookie(target+"/",expired);cookies.flush();}
      android.content.SharedPreferences.Editor edit=prefs.edit().putStringSet("origins",values).remove("notificationCheckpoint:"+target).remove("cursor:"+target).remove("stream:"+target).remove("connection:"+target).remove("name:"+target).remove("last-opened:"+target).remove("cookieName:"+target).remove("notificationsMuted:"+target).remove("notificationSourceRevision:"+target);
      if(target.equals(prefs.getString("active","")))edit.remove("active");
      edit.apply();MonitorService.bindingsChanged();if(target.equals(origin))origin="";if(ticket==generation)home();
     });
    }));
   }).show();
 }

 void monitor(){if(monitor==null){monitor=new ServiceConnection(){public void onServiceConnected(ComponentName n,IBinder b){}public void onServiceDisconnected(ComponentName n){}};getApplicationContext().bindService(new Intent(this,MonitorService.class),monitor,BIND_AUTO_CREATE);}}
 void scanCloud(java.util.function.Consumer<String> callback){cloudScanner=callback;launchCloudScanner();}
 private void launchCloudScanner(){
  if(cloudScanner==null)return;
  if(checkSelfPermission(Manifest.permission.CAMERA)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.CAMERA},27);return;}
  startActivityForResult(new Intent(this,ScanActivity.class).putExtra("cloudPairing",true),28);
 }
 void scan(){if(checkSelfPermission(Manifest.permission.CAMERA)!=PackageManager.PERMISSION_GRANTED){requestPermissions(new String[]{Manifest.permission.CAMERA},21);return;}startActivityForResult(new Intent(this,ScanActivity.class),20);}
 @Override public void onRequestPermissionsResult(int code,String[] names,int[] results){super.onRequestPermissionsResult(code,names,results);boolean allowed=results.length>0&&results[0]==PackageManager.PERMISSION_GRANTED;if(code==27){if(allowed)launchCloudScanner();else{cloudScanner=null;message("未获得权限，可继续粘贴配对码使用。");}return;}if(code==25){prefs.edit().putBoolean("alerts",allowed).apply();if(allowed)monitor();return;}if(!allowed){message(L(code==21?"未获得权限，可继续粘贴地址使用。":"请在系统设置中允许通知。"));return;}if(code==26)toggleBackgroundNotifications();if(code==24)enableNativePush();if(code==21)scan();if(code==23)testNotification();if(code==22){prefs.edit().putBoolean("alerts",true).apply();monitor();}}
 void selectedFiles(int result,Intent data){
  ValueCallback<Uri[]> callback=files;WebView target=fileView;int ticket=fileGeneration;files=null;fileView=null;
  if(callback==null)return;
  if(result!=RESULT_OK||target!=web||ticket!=generation){callback.onReceiveValue(null);return;}
  LinkedHashSet<Uri> selected=new LinkedHashSet<>();
  if(data!=null){ClipData clips=data.getClipData();if(clips!=null)for(int i=0;i<clips.getItemCount();i++){Uri uri=clips.getItemAt(i).getUri();if(uri!=null)selected.add(uri);}if(data.getData()!=null)selected.add(data.getData());}
  if(selected.isEmpty()){callback.onReceiveValue(null);message(L("未收到所选文件，请重新选择。"));return;}
  worker.execute(()->{
   boolean readable=true;
   try{for(Uri uri:selected){if(!"content".equals(uri.getScheme()))throw new java.io.IOException();android.content.pm.ProviderInfo provider=getPackageManager().resolveContentProvider(uri.getAuthority(),0);if(provider==null||provider.applicationInfo.uid==android.os.Process.myUid())throw new java.io.IOException();try(android.content.res.AssetFileDescriptor descriptor=getContentResolver().openAssetFileDescriptor(uri,"r")){if(descriptor==null)throw new java.io.IOException();}}}catch(Exception e){readable=false;}
   final boolean accepted=readable;
   runOnUiThread(()->{if(target!=web||ticket!=generation){callback.onReceiveValue(null);return;}callback.onReceiveValue(accepted?selected.toArray(new Uri[0]):null);if(!accepted)message(L("无法读取所选文件，请从系统文件选择器重新选择。"));});
  });
 }
 @Override protected void onActivityResult(int code,int result,Intent data){super.onActivityResult(code,result,data);
  if(code==VoiceLibrary.PICK){if(voiceLibrary!=null)voiceLibrary.picked(result,data);return;}
  if(code==28){java.util.function.Consumer<String> callback=cloudScanner;cloudScanner=null;if(result==RESULT_OK&&data!=null&&callback!=null)callback.accept(data.getStringExtra("code"));return;}if(code==33){if(result==RESULT_OK&&data!=null){String id=data.getStringExtra("computer");long connected=data.getLongExtra("connectedAt",0);if(id!=null&&DshMobileStore.ids(this).contains(id)&&connected>0)prefs.edit().putLong("recent-connected:dsh:"+id,connected).apply();}if(web==null)home();return;}if(code==OfflinePages.VERIFY_DEVICE){offlinePages.verificationResult(result);return;}if(code==32){saveDownload(result,data);return;}if(code==20&&result==RESULT_OK&&data!=null)choose(data.getStringExtra("code"));if(code==31)selectedFiles(result,data);}
 @Override protected void onSaveInstanceState(Bundle state){state.putString("choosingUpdateFile",choosingUpdateFile);if(pendingSaveResult!=null)state.putBundle("pendingSaveResult",pendingSaveResult);if(settingsPage!=null&&settingsPage.isShowing()&&!settingsPage.isClosing()){state.putBoolean("settingsOpen",true);state.putInt("settingsScroll",settingsPage.scrollPosition());}super.onSaveInstanceState(state);}
 @Override protected void onResume(){super.onResume();resumed=true;resumeVoiceLibrary();offlineBridge.foreground(true);offlinePages.resume();watchChannels();if(pendingEntryRecovery!=null)pendingEntryRecovery.run();if(ui.dark!=new SettingsUi(SettingsUi.themed(this)).dark)applyTheme();ComputerNotifications.onChange=()->runOnUiThread(this::renderComputerNotifications);checkComputers();MonitorService.setVisible(true);if(!MonitorService.startBackground(this))message(L("后台通知启动失败，请重新打开 App 后再试。"));if(web!=null)web.onResume();registerPushToken();resumeUpdateInstall();root.post(this::maybeAppUpdate);if(settingsPage!=null&&settingsPage.isShowing())settingsPage.refresh();}
 // Keep the live WebView and its drafts/tabs when rotating or resizing the window.
 @Override public void onConfigurationChanged(android.content.res.Configuration config){super.onConfigurationChanged(config);dismissGatewayMenu();if("system".equals(SettingsUi.theme(this))&&ui.dark!=new SettingsUi(SettingsUi.themed(this)).dark)applyTheme();screen.requestApplyInsets();downloadCard.post(downloadCard::place);if(web!=null){web.requestLayout();web.invalidate();}if(settingsPage!=null&&"system".equals(SettingsUi.theme(this)))reopenSettings(settingsPage);}
 @Override protected void onPause(){stopReading();stopWatchingChannels();dismissGatewayMenu();if(routeDiscovery!=null){routeDiscovery.cancel();routeDiscovery=null;}routeAttempted=false;ComputerNotifications.onChange=null;resumed=false;offlinePages.pause();offlineBridge.foreground(false);stopComputerChecks();resetExitGesture();MonitorService.setVisible(false);AppUpdateNotifications.notifyPending(this);if(web!=null)web.onPause();CookieManager.getInstance().flush();super.onPause();}
 void resetExitGesture(){homeBackAt=0;if(exitToast!=null){exitToast.cancel();exitToast=null;}}
 @Override public void onBackPressed(){handleBack();}
 void handleBack(){if(offlinePages.back())return;if(gatewayPopup!=null){dismissGatewayMenu();return;}if(entryProgress!=null&&web==null){home();return;}if(web==null){long now=SystemClock.elapsedRealtime();if(homeBackAt!=0&&now-homeBackAt<=2000){resetExitGesture();finishAndRemoveTask();}else{homeBackAt=now;if(exitToast!=null)exitToast.cancel();exitToast=Toast.makeText(this,L("再按一次返回退出 App"),Toast.LENGTH_SHORT);exitToast.show();}return;}resetExitGesture();if(!GatewayURL.sameOrigin(web.getUrl(),pageOrigin)){home();return;}final int ticket=generation;web.evaluateJavascript("(()=>{const dialog=document.querySelector('dialog[open]');if(dialog){if(dialog.dispatchEvent(new Event('cancel',{cancelable:true})))dialog.close();return true;}if(typeof window.BridgeNavigation?.back==='function')return window.BridgeNavigation.back();if(window.BridgeWorkbench?.back())return true;if(document.getElementById('app')?.classList.contains('chat-open')){document.getElementById('back')?.click();return true;}return false;})()",result->{if(ticket==generation&&!"true".equals(result))home();});}
 @Override public void onDestroy(){stopReading();leaveLibrary();if(cloud!=null){cloud.leave();cloud.closeView();}cloudScanner=null;prefs.unregisterOnSharedPreferenceChangeListener(this);if(settingsPage!=null)settingsPage.dismiss();if(downloadTask!=null&&(updateSession==null||downloadTask.state!=ArtifactDownload.State.COMPLETE))downloadTask.cancel();downloads.shutdownNow();displayStorage.shutdown();clear();offlineBridge.destroy();probes.shutdownNow();worker.shutdownNow();if(monitor!=null)getApplicationContext().unbindService(monitor);super.onDestroy();}
}
