package io.github.try2love.codexbridge;

import android.content.SharedPreferences;
import android.webkit.CookieManager;
import org.json.*;
import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

/** Production inbox receiver and transport against independent loopback computers. */
public final class MobileEventTests {
 static final List<String> logs=android.util.Log.messages;
 static final List<String> delivered=new CopyOnWriteArrayList<>();
 static final List<JSONObject> deliveredEvents=new CopyOnWriteArrayList<>();
 static final class Prefs implements SharedPreferences,SharedPreferences.Editor {
  final Map<String,Object> values=new ConcurrentHashMap<>();
  final AtomicInteger commits=new AtomicInteger();
  public boolean getBoolean(String k,boolean d){return (boolean)values.getOrDefault(k,d);}public String getString(String k,String d){return (String)values.getOrDefault(k,d);}public long getLong(String k,long d){return ((Number)values.getOrDefault(k,d)).longValue();}
  @SuppressWarnings("unchecked") public Set<String> getStringSet(String k,Set<String> d){return (Set<String>)values.getOrDefault(k,d);}
  public Editor edit(){return new Editor(){
   final Map<String,Object> staged=new HashMap<>();
   public Editor putString(String k,String v){staged.put(k,v);return this;}public Editor putBoolean(String k,boolean v){staged.put(k,v);return this;}public Editor putLong(String k,long v){staged.put(k,v);return this;}
   public boolean commit(){if(!writable)return false;staged.forEach((k,v)->{if(v==null)values.remove(k);else values.put(k,v);});commits.incrementAndGet();return true;}public void apply(){staged.forEach((k,v)->{if(v==null)values.remove(k);else values.put(k,v);});}
  };}public Editor putString(String k,String v){values.put(k,v);return this;}public Editor putBoolean(String k,boolean v){values.put(k,v);return this;}public Editor putLong(String k,long v){values.put(k,v);return this;}public volatile boolean writable=true;public boolean commit(){return writable;}public void apply(){}
 }
 static final class Gateway implements AutoCloseable {
  final ServerSocket socket=new ServerSocket(0,16,InetAddress.getByName("127.0.0.1"));
  final ExecutorService workers=Executors.newCachedThreadPool();
  final List<String> targets=new CopyOnWriteArrayList<>();
  final List<String> requestHeaders=new CopyOnWriteArrayList<>();
  final List<Integer> responseBytes=new CopyOnWriteArrayList<>();
  final Set<Socket> subscriptions=ConcurrentHashMap.newKeySet();
  void cutSubscriptions()throws IOException {for(Socket client:subscriptions)client.close();subscriptions.clear();}
  volatile String stream="fixture-stream";volatile int cursor=200,status=200,subscriptionStatus=200,unread=-1;volatile boolean enabled=true,pollCapable=false;
  volatile long revision;
  volatile boolean closeBeforeBaseline;
  volatile JSONObject appUpdate;
  synchronized void changed(){revision++;notifyAll();}
  void advance(int value){cursor=value;changed();}
  volatile CountDownLatch received,release;final AtomicBoolean slow=new AtomicBoolean();
  Gateway()throws Exception {workers.submit(()->{while(!socket.isClosed())try{Socket client=socket.accept();workers.submit(()->serve(client));}catch(IOException ignored){}});}
  String origin(){return "http://127.0.0.1:"+socket.getLocalPort();}
  void hold(){received=new CountDownLatch(1);release=new CountDownLatch(1);slow.set(true);}
  void serve(Socket client){try(client){
   ByteArrayOutputStream raw=new ByteArrayOutputStream();int c;while((c=client.getInputStream().read())!=-1){raw.write(c);byte[] b=raw.toByteArray();int n=b.length;if(n>=4&&b[n-4]==13&&b[n-3]==10&&b[n-2]==13&&b[n-1]==10)break;}
   String headers=raw.toString("UTF-8"),target=headers.split(" ")[1];targets.add(target);requestHeaders.add(headers);
   check(headers.toLowerCase(Locale.ROOT).contains("origin: "+origin()),"Origin header retained");check(headers.contains(EventClient.USER_AGENT)||headers.contains(MobileIdentity.userAgent(null)),"Native user agent retained");
   if(target.equals("/api/updates")){
    if(subscriptionStatus!=200){client.getOutputStream().write(("HTTP/1.1 "+subscriptionStatus+" Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").getBytes(StandardCharsets.US_ASCII));return;}
    subscriptions.add(client);
    OutputStream out=client.getOutputStream();out.write("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n".getBytes(StandardCharsets.US_ASCII));
    if(closeBeforeBaseline)return;
    long sent=-1;
    while(!socket.isClosed()){
     long current=revision;
     out.write((current==sent?": heartbeat\n\n":"data: changed\n\n").getBytes(StandardCharsets.US_ASCII));out.flush();sent=current;
     synchronized(this){if(sent==revision)wait(100);}
    }
    return;
   }
   if(slow.compareAndSet(true,false)){received.countDown();release.await(5,TimeUnit.SECONDS);}
   if(target.equals("/api/mobile/events/read"))unread=0;
   long after=target.equals("/api/mobile/events/read")?cursor:target.contains("?after=")?Long.parseLong(target.split("\\?after=")[1].split("&")[0]):0;
   if(target.contains("&wait=60&")&&target.contains("revision="+String.format("%032x",revision))){
    synchronized(this){wait(1000);}
   }
   // Keep events and metadata on one cursor while the test thread advances it.
   int responseCursor=cursor;
   JSONArray events=new JSONArray();for(int i=Math.max(1,responseCursor-199);i<=responseCursor;i++)if(i>after)events.put(new JSONObject().put("id","event-"+i).put("sequence",i).put("threadId","thread").put("host","local").put("kind",i==201?"attention":i%2==0?"request":"completion").put("title",i==201?"Codex 需要你处理":"任务提醒").put("body","消息内容".repeat(30)));
   JSONArray summary=new JSONArray().put(new JSONObject().put("provider","claude").put("kind",responseCursor%2==0?"request":"completion").put("sequence",responseCursor));
   JSONObject value=new JSONObject().put("clients",new JSONArray().put(new JSONObject().put("id","claude").put("enabled",true).put("unread",enabled?(unread<0?responseCursor:unread):0))).put("summary",summary).put("streamId",stream).put("cursor",responseCursor).put("events",events).put("enabled",enabled);
   if(pollCapable)value.put("longPoll",60).put("revision",String.format("%032x",revision));
   if(appUpdate!=null&&target.contains("appUpdates=1"))value.put("appUpdate",appUpdate);
   byte[] body=value.toString().getBytes(StandardCharsets.UTF_8);
   String head="HTTP/1.1 "+status+" OK\r\nContent-Type: application/json\r\nContent-Length: "+body.length+"\r\nConnection: close\r\n\r\n";
   client.getOutputStream().write(head.getBytes(StandardCharsets.UTF_8));client.getOutputStream().write(body);responseBytes.add(body.length);
  }catch(Exception ignored){}}
  public synchronized void close()throws Exception {socket.close();notifyAll();if(release!=null)release.countDown();workers.shutdownNow();}
 }
 static void check(boolean v,String message){if(!v)throw new AssertionError(message);}
 static final AtomicInteger statusChanges=new AtomicInteger();
 static final List<NotificationReceiver> receivers=new ArrayList<>();
 static NotificationReceiver receiver(App app){NotificationReceiver receiver=new NotificationReceiver(app,statusChanges::incrementAndGet);receivers.add(receiver);return receiver;}
 static final class App extends android.content.Context {
  final Prefs prefs=new Prefs();
  public SharedPreferences getSharedPreferences(String name,int mode){return prefs;}
 }
 static void until(java.util.function.BooleanSupplier predicate,String message)throws Exception {
  long deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(5);
  while(!predicate.getAsBoolean()&&System.nanoTime()<deadline)Thread.sleep(10);
  check(predicate.getAsBoolean(),message);
 }
 static long cursor(App app,String address){
  return NotificationCheckpoint.restore(app.prefs.getString("notificationCheckpoint:"+address,null),
   EventClient.tokenValue(EventClient.sessionCookie(CookieManager.getInstance().getCookie(address+"/"),address))).cursor;
 }
 static void poll(NotificationReceiver receiver,App app,String address,long expected)throws Exception {
  until(()->{receiver.refresh();return cursor(app,address)==expected;},"Checkpoint reaches "+expected);
 }
 static void count(NotificationReceiver receiver,Gateway gateway,int before)throws Exception {
  gateway.changed();
  until(()->{receiver.refresh();return gateway.responseBytes.size()>before;},"Request completed");
  Thread.sleep(50);
 }
 static void awaitHeld(NotificationReceiver receiver,Gateway gateway,String message)throws Exception {
  gateway.changed();
  // A checkpoint can become visible before the previous read finishes cleanup.
  until(()->{receiver.refresh();return gateway.received.getCount()==0;},message);
 }
 static void status(NotificationReceiver receiver,NotificationReceiver.Status expected)throws Exception {
  until(()->receiver.status()==expected,"Reception status reaches "+expected);
 }
 public static void main(String[] args)throws Exception {
  App app=new App();Prefs prefs=app.prefs;prefs.putBoolean("alerts",true);
  try(Gateway first=new Gateway();Gateway second=new Gateway()){
   String address=first.origin();prefs.values.put("origins",Set.of(address));
   first.hold();NotificationReceiver receiver=receiver(app);receiver.configure(true,true);
   check(receiver.status()==NotificationReceiver.Status.RETRYING,"Initial connection remains pending until a successful read");first.release.countDown();
   poll(receiver,app,address,200);check(delivered.isEmpty(),"Initial baseline suppresses history");
   int updateReads=AppUpdateNotifications.received.size();
   first.appUpdate=new JSONObject().put("schema",1).put("releases",new JSONArray());first.changed();
   until(()->AppUpdateNotifications.received.size()>updateReads,"Update invalidation reuses inbox subscription");
   check(cursor(app,address)==200&&delivered.isEmpty(),"Update-only invalidation does not produce task alerts or advance cursor");
   status(receiver,NotificationReceiver.Status.RECEIVING);int changes=statusChanges.get();
   int writes=prefs.commits.get(),requests=first.responseBytes.size();count(receiver,first,requests);
   check(prefs.commits.get()==writes,"Unchanged reads avoid synchronous checkpoint writes");
   check(statusChanges.get()==changes,"Unchanged reads avoid redundant status updates");
   check(first.targets.get(first.targets.size()-1).endsWith("?after=200&appUpdates=1"),"Incremental cursor and update opt-in");
   check(first.requestHeaders.get(first.requestHeaders.size()-1).contains("BridgeMobile/2.2.3-preview.4-Android BridgeBuild/137"),"Notification requests refresh the real installed device version");
   check(first.responseBytes.get(first.responseBytes.size()-1)<500,"Change reads avoid downloading old messages");
   first.advance(201);poll(receiver,app,address,201);check(delivered.size()==1,"Attention delivered");
   check(deliveredEvents.get(0).getString("kind").equals("attention")&&deliveredEvents.get(0).getString("title").equals("Codex 需要你处理"),"Attention copy reaches the original notification route");
   check(logs.stream().anyMatch(line->line.contains("receiveToPostMs=")&&line.contains("serverAgeMs=")),"System handoff stage is measured");
   check(logs.stream().noneMatch(line->line.contains("消息内容")||line.contains("任务提醒")||line.contains("codex_mobile_session")),"Timing logs omit notification content and credentials");
   requests=first.responseBytes.size();count(receiver,first,requests);check(delivered.size()==1,"Same cursor deduplicated");
   prefs.putLong("cleared:"+address+":"+first.stream,202);first.advance(202);poll(receiver,app,address,202);check(delivered.size()==1,"Cleared event suppressed");
   first.status=401;first.cursor=203;requests=first.responseBytes.size();count(receiver,first,requests);check(cursor(app,address)==202,"Expired login preserves checkpoint");
   status(receiver,NotificationReceiver.Status.SIGN_IN_REQUIRED);
   first.status=403;requests=first.responseBytes.size();count(receiver,first,requests);
   status(receiver,NotificationReceiver.Status.SIGN_IN_REQUIRED);
   check(logs.stream().anyMatch(line->line.contains("http=403")),"Access failure details remain in logs");
   first.status=503;requests=first.responseBytes.size();count(receiver,first,requests);
   status(receiver,NotificationReceiver.Status.RETRYING);check(cursor(app,address)==202,"Failed reads retain the inbox cursor");
   check(logs.stream().anyMatch(line->line.contains("http=503")),"Changed failure details remain in logs");
   first.status=200;first.enabled=false;requests=first.responseBytes.size();count(receiver,first,requests);
   status(receiver,NotificationReceiver.Status.RETRYING);
   first.enabled=true;first.changed();poll(receiver,app,address,203);status(receiver,NotificationReceiver.Status.RECEIVING);check(delivered.size()==2,"Reconnect catches up");
   receiver.close();first.cursor=205;receiver=receiver(app);receiver.configure(true,true);
   poll(receiver,app,address,205);check(delivered.size()==4,"Service recreation resumes persisted cursor");
   first.stream="replacement-stream";first.advance(1);poll(receiver,app,address,1);check(delivered.size()==4,"Stream replacement establishes baseline");
   first.advance(2);poll(receiver,app,address,2);check(delivered.size()==5,"New stream remains live");
   prefs.putBoolean("alerts",false);first.advance(3);poll(receiver,app,address,3);check(delivered.size()==5,"Muted reception still updates cursor");
   check(ComputerNotifications.clients(app,address).getJSONObject(0).optLong("unread")==3,"Computer badges continue updating");prefs.putBoolean("alerts",true);
   first.hold();first.cursor=4;awaitHeld(receiver,first,"Delayed request started");
   CookieManager.getInstance().value="codex_mobile_session=replaced-account";first.release.countDown();Thread.sleep(80);
   check(cursor(app,address)==0&&delivered.size()==5,"Previous login cannot deliver or restore a checkpoint");
   receiver.configure(true,true);poll(receiver,app,address,4);status(receiver,NotificationReceiver.Status.RECEIVING);check(delivered.size()==5,"New login baselines independently");
   first.hold();awaitHeld(receiver,first,"Removal request started");
   prefs.values.put("origins",Set.of());prefs.values.remove("notificationCheckpoint:"+address);receiver.configure(true,true);first.release.countDown();Thread.sleep(80);
   status(receiver,NotificationReceiver.Status.SIGN_IN_REQUIRED);
   check(!prefs.values.containsKey("notificationCheckpoint:"+address),"Removed connection never resurrects");
   prefs.values.put("origins",Set.of(address,second.origin()));receiver.configure(true,true);
   poll(receiver,app,address,4);poll(receiver,app,second.origin(),200);
   first.status=503;requests=first.responseBytes.size();count(receiver,first,requests);
   check(receiver.status()==NotificationReceiver.Status.RECEIVING,"A failed saved address must not hide reception from a healthy computer");
   first.status=401;requests=first.responseBytes.size();count(receiver,first,requests);
   check(receiver.status()==NotificationReceiver.Status.RECEIVING,"A stale login on another address leaves healthy reception visible");
   first.status=200;requests=first.responseBytes.size();count(receiver,first,requests);
   status(receiver,NotificationReceiver.Status.RECEIVING);
   first.hold();awaitHeld(receiver,first,"One computer blocks");
   second.advance(201);poll(receiver,app,second.origin(),201);check(delivered.size()==6,"Other computer delivers independently");
   first.release.countDown();receiver.configure(false,true);Thread.sleep(80);
   requests=first.targets.size()+second.targets.size();receiver.refresh();Thread.sleep(100);
   check(first.targets.size()+second.targets.size()==requests,"Paused receiver schedules no reads");
   receiver.close();prefs.values.put("origins",Set.of(address));first.cursor=10;
   receiver=receiver(app);receiver.configure(true,false);poll(receiver,app,address,10);
   check(delivered.size()==6,"Foreground-only return baselines rather than replaying background history");
   final NotificationReceiver receiverForRefresh=receiver;
   TaskNotifications.fail=12;first.advance(12);
   until(()->{receiverForRefresh.refresh();return cursor(app,address)==11;},"Successful event is committed before a later delivery fails");
   status(receiver,NotificationReceiver.Status.RETRYING);
   TaskNotifications.fail=-1;poll(receiver,app,address,12);
   int beforeFailure=delivered.size();prefs.writable=false;first.cursor=13;
   requests=first.responseBytes.size();count(receiver,first,requests);
   check(cursor(app,address)==12&&delivered.size()>beforeFailure,"Storage failure keeps the durable cursor behind the event");
   status(receiver,NotificationReceiver.Status.RETRYING);
   prefs.writable=true;poll(receiver,app,address,13);
   first.cursor=12;requests=first.responseBytes.size();count(receiver,first,requests);
   check(cursor(app,address)==13,"Same-stream regression never rewinds the cursor");
   status(receiver,NotificationReceiver.Status.RETRYING);
   receiver.close();
   String encoded=new NotificationCheckpoint("saved-stream",42).encode("binding");
   check(NotificationCheckpoint.restore(encoded,"other").cursor==0,"Persisted checkpoint isolates accounts");
   check(NotificationCheckpoint.restore("malformed","binding").cursor==0,"Corrupt checkpoint safely baselines");
   subscriptions();
   droppedSubscription();
   legacySubscriptions();
   sourceSelection();
   cloudSources();
   System.out.println("PASS inbox baseline, incremental reads, deduplication, clear/mute, reconnect, process recreation, stream reset, login/removal races, parallel subscriptions, idle silence and cancellation");
  }finally{for(NotificationReceiver receiver:receivers)receiver.close();}
 }
 static JSONObject cloudSource(Gateway gateway,String profile,String binding,String address,String authority)throws Exception {
  return new JSONObject().put("profile",profile).put("binding",binding).put("archiveOrigin",address).put("name","Cloud fixture")
   .put("entry",gateway.origin()+"/#cmb-cloud="+authority).put("authority",authority);
 }
 static long cloudCursor(App app,CloudNotificationSources.Source source){
  return NotificationCheckpoint.restore(app.prefs.getString("notificationCheckpoint:"+source.address,null),source.identity()).cursor;
 }
 static void cloudSources()throws Exception {
  App app=new App();app.prefs.putBoolean("alerts",true);CookieManager.getInstance().value="";
  int before=delivered.size();String a="https://"+"a".repeat(64)+".cloud.codexbridge.invalid",b="https://"+"b".repeat(64)+".cloud.codexbridge.invalid";
  try(Gateway first=new Gateway();Gateway second=new Gateway();Gateway restarted=new Gateway();NotificationReceiver receiver=new NotificationReceiver(app,()->{})){
   CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray()
    .put(cloudSource(first,"account-a","binding-a",a,"a".repeat(32)))
    .put(cloudSource(second,"account-b","binding-b",b,"b".repeat(32)))));
   CloudNotificationSources.Source sa=CloudNotificationSources.get(a),sb=CloudNotificationSources.get(b);
   receiver.configure(true,true);
   until(()->cloudCursor(app,sa)==200&&cloudCursor(app,sb)==200,"Cloud-only sources establish independent baselines without Cookie");
   check(delivered.size()==before,"Cloud first connection does not replay saved history");
   check(ComputerNotifications.clients(app,a).getJSONObject(0).optLong("unread")==200,"Cloud summary reaches computer badges");
   first.advance(201);until(()->cloudCursor(app,sa)==201,"Cloud events reach the production receiver");
   check(delivered.size()==before+1&&delivered.get(before).startsWith(a+":"),"Cloud notifications use stable computer identity");
   for(String headers:first.requestHeaders){check(headers.contains("X-CMB-Cloud-View: "+"a".repeat(32)),"Native cloud grant is attached");check(!headers.toLowerCase(Locale.ROOT).contains("cookie:"),"Cloud transport never falls back to Cookie");}
   EventClient.request(sa.origin,"/api/mobile/events/read",new JSONObject().put("streamId",first.stream).put("through",201),"fixture",sa);
   check(first.unread==0&&second.unread==-1,"Reading one cloud inbox does not clear another computer");
   int deliveredBeforeRestart=delivered.size();restarted.cursor=201;
   CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray()
    .put(cloudSource(restarted,"account-a","binding-a",a,"c".repeat(32)))
    .put(cloudSource(second,"account-b","binding-b",b,"b".repeat(32)))));
   CloudNotificationSources.Source rebound=CloudNotificationSources.get(a);receiver.configure(true,true);
   until(()->!restarted.responseBytes.isEmpty(),"New loopback port resumes persisted cloud checkpoint");
   check(restarted.targets.stream().anyMatch(target->target.endsWith("?after=201&appUpdates=1"))&&delivered.size()==deliveredBeforeRestart,"Port and authority changes do not replay cloud events");
   restarted.advance(202);until(()->cloudCursor(app,rebound)==202,"Recreated cloud source receives the next event");
   check(delivered.size()==deliveredBeforeRestart+1,"Next cloud event posts once after recreation");
   restarted.hold();restarted.advance(203);check(restarted.received.await(5,TimeUnit.SECONDS),"Cloud removal races an actual read");
   CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray().put(cloudSource(second,"account-b","binding-b",b,"b".repeat(32)))));
   receiver.configure(true,true);restarted.release.countDown();Thread.sleep(80);
   check(NotificationCheckpoint.restore(app.prefs.getString("notificationCheckpoint:"+a,null),rebound.identity()).cursor==202,"Removed profile cannot advance its cloud checkpoint");
   second.advance(201);CloudNotificationSources.Source remaining=CloudNotificationSources.get(b);
   until(()->cloudCursor(app,remaining)==201,"Another profile keeps receiving after cloud source removal");
   check(ComputerNotifications.clients(app,a).length()==0,"Removed cloud badges cannot leak into saved direct addresses");
   System.out.println("PASS cloud production receiver, multiple computers, native grants, stable checkpoint across port changes, per-source read and profile-removal race");
  }finally{CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray()));CookieManager.getInstance().value="codex_mobile_session=fixture";}
  cloudSubscriptionRecovery();
  cloudStartupRecovery();
  cloudLateResponses();
 }
 static void cloudSubscriptionRecovery()throws Exception {
  App app=new App();app.prefs.putBoolean("alerts",true);CookieManager.getInstance().value="";
  String address="https://"+"f".repeat(64)+".cloud.codexbridge.invalid";
  try(Gateway gateway=new Gateway();NotificationReceiver receiver=new NotificationReceiver(app,()->{})){
   CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray().put(cloudSource(gateway,"reconnect-account","reconnect-binding",address,"f".repeat(32)))));
   CloudNotificationSources.Source source=CloudNotificationSources.get(address);receiver.configure(true,true);
   until(()->cloudCursor(app,source)==200,"Initial notification subscription is ready");
   int before=delivered.size();long began=System.nanoTime();
   gateway.cutSubscriptions();gateway.advance(201);
   // No refresh(), configure(), app restart or network signal: a closed stream must recover itself.
   until(()->cloudCursor(app,source)==201,"Closed cloud subscription reconnects automatically");
   check(delivered.size()==before+1,"Missed notification posts exactly once after reconnect");
   check(CloudNotificationSources.get(address)==source,"Recovery preserves the native grant");
   long recovered=TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-began);
   int reads=gateway.responseBytes.size();Thread.sleep(350);
   check(gateway.responseBytes.size()==reads,"Healthy idle heartbeats do not cause snapshot polling");
   gateway.cutSubscriptions();status(receiver,NotificationReceiver.Status.RETRYING);
   began=System.nanoTime();gateway.advance(202);receiver.reconnect();
   until(()->cloudCursor(app,source)==202,"Network recovery interrupts subscription backoff");
   long handover=TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-began);
   check(handover<1000,"Network signal must bypass the pending four-second retry");
   check(recovered<2000,"A previously healthy subscription reconnects without the initial four-second delay");
   check(delivered.size()==before+2,"Handover retains the cursor without duplicate notices");
   System.out.println("PASS cloud subscription EOF recovery="+recovered+"ms, backoff interrupted="+handover+"ms, cursor/grant retained and idle silence");
  }finally{CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray()));CookieManager.getInstance().value="codex_mobile_session=fixture";}
 }
 static void droppedSubscription()throws Exception {
  App app=new App();app.prefs.putBoolean("alerts",true);
  try(Gateway gateway=new Gateway();NotificationReceiver receiver=new NotificationReceiver(app,()->{})){
   gateway.closeBeforeBaseline=true;app.prefs.values.put("origins",Set.of(gateway.origin()));
   receiver.configure(true,true);
   until(()->!gateway.targets.isEmpty(),"Stream handshake attempted");
   Thread.sleep(350);
   check(gateway.targets.equals(List.of("/api/updates")),"Empty stream without a baseline must back off");
  }
  try(Gateway gateway=new Gateway();NotificationReceiver receiver=new NotificationReceiver(app,()->{})){
   String address=gateway.origin();app.prefs.values.put("origins",Set.of(address));
   receiver.configure(true,true);
   until(()->cursor(app,address)==200,"Direct subscription baselines first");
   int before=delivered.size();long started=System.nanoTime();
   gateway.cutSubscriptions();gateway.advance(201);
   until(()->cursor(app,address)==201,"Direct subscription catches up after EOF without a network callback");
   long recovered=TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-started);
   check(recovered<2000,"Direct inbox waited "+recovered+"ms after a single stream loss");
   check(delivered.size()==before+1,"Direct inbox replays only the missed event");
   gateway.cutSubscriptions();status(receiver,NotificationReceiver.Status.RETRYING);
   gateway.advance(202);Thread.sleep(350);
   check(gateway.targets.stream().filter("/api/updates"::equals).count()==2,"Repeated stream loss must back off");
   receiver.reconnect();
   until(()->cursor(app,address)==202,"Network recovery interrupts repeated-loss backoff");
   check(delivered.size()==before+2,"Recovery preserves the cursor");
   System.out.println("PASS direct subscription EOF recovery="+recovered+"ms, repeated loss backs off");
  }
 }
 static void cloudStartupRecovery()throws Exception {
  App app=new App();app.prefs.putBoolean("cloud-account-enabled",true);
  CloudNative.offline=true;int before=CloudNative.calls;
  CloudNotificationSources.retry();CloudNotificationSources.configure(app,true,()->{});
  check(CloudNotificationSources.all().isEmpty()&&CloudNative.calls==before+1,"Offline cloud startup completes without a native hot loop");
  CloudNotificationSources.configure(app,true,()->{});
  check(CloudNative.calls==before+1,"Failed cloud startup does not immediately retry unchanged conditions");
  try(Gateway gateway=new Gateway()){
   CloudNative.offline=false;
   CloudNative.response=new JSONObject().put("sources",new JSONArray().put(cloudSource(gateway,"recovered-account","recovered-binding","https://"+"c".repeat(64)+".cloud.codexbridge.invalid","d".repeat(32))));
   CloudNotificationSources.retry();CloudNotificationSources.configure(app,true,()->{});
   check(CloudNative.calls==before+2&&CloudNotificationSources.all().size()==1,"Network recovery event reopens cloud sources after offline startup");
   CloudNative.response=new JSONObject().put("sources",new JSONArray());CloudNotificationSources.configure(app,false,()->{});
  }
 }
 static void cloudLateResponses()throws Exception {
  ExecutorService worker=Executors.newSingleThreadExecutor();
  try(Gateway gateway=new Gateway()){
   String address="https://"+"d".repeat(64)+".cloud.codexbridge.invalid";
   for(boolean markRead:new boolean[]{false,true}){
    CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray().put(cloudSource(gateway,"late-account","late-binding",address,"e".repeat(32)))));
    CloudNotificationSources.Source source=CloudNotificationSources.get(address);gateway.hold();
    Future<JSONObject> response=worker.submit(()->markRead?EventClient.request(source.origin,"/api/mobile/events/read",new JSONObject().put("through",gateway.cursor),"fixture",source):EventClient.read(source.origin,null,null,null,null,source));
    check(gateway.received.await(5,TimeUnit.SECONDS),"Actual cloud HTTP read is in flight before logout");
    CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray()));gateway.release.countDown();
    try{response.get(5,TimeUnit.SECONDS);throw new AssertionError("A cloud response returned after its profile was removed");}
    catch(ExecutionException expected){check(expected.getCause() instanceof IOException,"Revoked cloud grant rejects late inbox and mark-read responses");}
   }
  }finally{worker.shutdownNow();CloudNotificationSources.replace(new JSONObject().put("sources",new JSONArray()));}
 }
 static void legacySubscriptions()throws Exception {
  for(int code:new int[]{404,405,501})try(Gateway gateway=new Gateway()){
   gateway.subscriptionStatus=code;gateway.pollCapable=true;
   App app=new App();String address=gateway.origin();app.prefs.values.put("origins",Set.of(address));app.prefs.putBoolean("alerts",true);
   int before=delivered.size();NotificationReceiver reader=receiver(app);reader.configure(true,true);
   poll(reader,app,address,200);check(delivered.size()==before,"Legacy baseline suppresses history after HTTP "+code);
   until(()->{reader.refresh();return gateway.targets.stream().anyMatch(path->path.contains("&wait=60&streamId=fixture-stream&revision="));},"Legacy transport reuses the negotiated long poll");
   gateway.advance(201);poll(reader,app,address,201);check(delivered.size()==before+1,"Legacy transport delivers new events once");
   gateway.unread=0;gateway.changed();
   until(()->{reader.refresh();return ComputerNotifications.clients(app,address).optJSONObject(0).optLong("unread",-1)==0;},"Legacy same-cursor read updates unread count");
   check(gateway.targets.stream().filter(path->path.equals("/api/updates")).count()==1,"Capability absence is cached only for the current receiver");
   reader.configure(false,true);Thread.sleep(80);int stopped=gateway.targets.size();gateway.advance(202);reader.refresh();Thread.sleep(80);
   check(gateway.targets.size()==stopped&&cursor(app,address)==201,"Legacy pause retires in-flight reads");reader.close();
  }
  for(int code:new int[]{401,403})try(Gateway gateway=new Gateway()){
   gateway.subscriptionStatus=code;App app=new App();app.prefs.values.put("origins",Set.of(gateway.origin()));
   NotificationReceiver reader=receiver(app);reader.configure(true,true);status(reader,NotificationReceiver.Status.SIGN_IN_REQUIRED);
   check(gateway.targets.size()==1,"Authentication rejection never falls back to inbox reads");reader.close();
  }
  try(Gateway gateway=new Gateway()){
   gateway.subscriptionStatus=500;App app=new App();app.prefs.values.put("origins",Set.of(gateway.origin()));
   NotificationReceiver reader=receiver(app);reader.configure(true,true);until(()->!gateway.targets.isEmpty(),"Transient subscription failure observed");
   check(gateway.targets.stream().noneMatch(path->path.startsWith("/api/mobile/events")),"Transient errors do not select legacy mode");
   gateway.subscriptionStatus=200;poll(reader,app,gateway.origin(),200);
   check(gateway.targets.stream().filter(path->path.equals("/api/updates")).count()>=2,"Subscription is retried after transient failure");reader.close();
  }
  try(Gateway gateway=new Gateway()){
   gateway.status=404;App app=new App();app.prefs.values.put("origins",Set.of(gateway.origin()));
   NotificationReceiver reader=receiver(app);reader.configure(true,true);
   until(()->!gateway.responseBytes.isEmpty(),"Inbox failure observed behind a healthy subscription");
   gateway.status=200;poll(reader,app,gateway.origin(),200);
   check(gateway.targets.stream().filter(path->path.equals("/api/updates")).count()>=2,"An inbox 404 is not a subscription capability response");reader.close();
  }
 }
 static void subscriptions()throws Exception {
  try(Gateway a=new Gateway();Gateway b=new Gateway();Gateway c=new Gateway();Gateway d=new Gateway()){
   List<Gateway> gateways=List.of(a,b,c,d);
   App app=new App();Set<String> origins=new HashSet<>();
   for(Gateway gateway:gateways)origins.add(gateway.origin());
   app.prefs.values.put("origins",origins);app.prefs.putBoolean("alerts",true);
   CookieManager.getInstance().value="codex_mobile_session=subscription-account";
   NotificationReceiver receiver=receiver(app);receiver.configure(true,true);
   until(()->gateways.stream().allMatch(g->cursor(app,g.origin())==200),"Every computer gets a baseline");
   Thread.sleep(300);
   for(Gateway gateway:gateways){check(gateway.targets.size()==2,"One stream and one read per computer while idle");check(gateway.targets.get(0).equals("/api/updates"),"Stream opens before the baseline");}
   int before=delivered.size();d.advance(201);
   until(()->cursor(app,d.origin())==201,"Fourth computer delivers while the others wait");
   check(delivered.size()==before+1,"Incremental event delivered once");
   check(d.targets.size()==3,"Output reads only on change");
   int requests=a.targets.size();receiver.reconnect();
   until(()->a.targets.size()>requests,"Network availability restarts a pending read immediately");
   receiver.configure(false,true);Thread.sleep(100);
   int stopped=gateways.stream().mapToInt(g->g.targets.size()).sum();before=delivered.size();
   for(Gateway gateway:gateways)gateway.advance(202);
   receiver.refresh();Thread.sleep(100);
   check(gateways.stream().mapToInt(g->g.targets.size()).sum()==stopped&&delivered.size()==before,"Pause cancels pending waits and ignores late results");
   receiver.close();
  }
 }
 static void sourceSelection()throws Exception {
  try(Gateway a=new Gateway();Gateway b=new Gateway();Gateway c=new Gateway();Gateway d=new Gateway()){
   List<Gateway> gateways=List.of(a,b,c,d);App app=new App();Set<String> origins=new HashSet<>();
   for(Gateway gateway:gateways)origins.add(gateway.origin());
   app.prefs.values.put("origins",origins);app.prefs.putBoolean("alerts",true);
   NotificationReceiver reader=receiver(app);reader.configure(true,true);
   for(Gateway gateway:gateways)poll(reader,app,gateway.origin(),200);
   int before=delivered.size();for(Gateway gateway:gateways){gateway.advance(201);poll(reader,app,gateway.origin(),201);}
   check(delivered.size()==before+4,"Four saved addresses default to enabled");
   for(Gateway gateway:List.of(b,c,d))sourceEnabled(app,gateway.origin(),false);
   reader.configure(true,true);for(Gateway gateway:gateways)poll(reader,app,gateway.origin(),201);
   before=delivered.size();for(Gateway gateway:gateways){gateway.advance(202);poll(reader,app,gateway.origin(),202);}
   check(delivered.size()==before+1&&delivered.get(before).startsWith(a.origin()+":"),"Only the selected address alerts; other inboxes still advance");
   check(ComputerNotifications.clients(app,b.origin()).getJSONObject(0).optLong("unread")==202,"Muted address keeps its inbox badge");
   reader.close();reader=receiver(app);reader.configure(true,true);b.cursor=203;poll(reader,app,b.origin(),203);
   check(delivered.size()==before+1,"Source mute survives service recreation");
   b.hold();b.cursor=204;awaitHeld(reader,b,"Muted response remains in flight");
   sourceEnabled(app,b.origin(),true);sourceEnabled(app,b.origin(),false);sourceEnabled(app,b.origin(),true);
   reader.configure(true,true);b.release.countDown();poll(reader,app,b.origin(),204);
   check(delivered.size()==before+1,"Rapid toggles retire old responses and do not replay muted backlog");
   b.advance(205);poll(reader,app,b.origin(),205);check(delivered.size()==before+2,"Re-enabled source alerts for new events");
   b.hold();b.cursor=206;awaitHeld(reader,b,"Enabled response remains in flight");
   sourceEnabled(app,b.origin(),false);reader.configure(true,true);b.release.countDown();poll(reader,app,b.origin(),206);
   check(delivered.size()==before+2,"Disabling an address rejects its in-flight alert");reader.close();
  }
 }
 static void sourceEnabled(App app,String origin,boolean enabled){NotificationSources.setEnabled(app.prefs,origin,enabled);}
}
