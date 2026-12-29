package io.github.try2love.codexbridge;
import android.webkit.CookieManager;
import org.json.*;
import java.net.*;
import java.io.*;
import java.nio.charset.StandardCharsets;

final class EventClient {
 static final String USER_AGENT="BridgeMobile/0.1-Android";
 static final int POLL_SECONDS=60;
 static final class AuthenticationRequired extends IOException {
  AuthenticationRequired(){super("登录已失效，请重新连接电脑");}
 }
 static final class SubscriptionUnavailable extends IOException {
  SubscriptionUnavailable(){super("Notification subscription unavailable");}
 }
 static final class HttpFailure extends IOException {
  final int status;
  HttpFailure(int status){super("Gateway returned HTTP "+status);this.status=status;}
 }
 private static final java.util.Map<String,String> names=new java.util.concurrent.ConcurrentHashMap<>();
 static void setName(String origin,String name){if(name!=null&&name.matches("codex_mobile_session_[a-f0-9]{24}|codex_mobile_session"))names.put(origin,name);}
 static String cookieName(String origin){return names.getOrDefault(origin,"codex_mobile_session");}
 static final class Read {
  boolean appUpdates;
  boolean lostSubscription;
  String userAgent=USER_AGENT;
  private volatile boolean cancelled;
  private final java.util.Set<HttpURLConnection> connections=new java.util.HashSet<>();
  synchronized void attach(HttpURLConnection value)throws IOException {check();connections.add(value);}
  synchronized void detach(HttpURLConnection value){connections.remove(value);}
  void check()throws IOException {if(cancelled)throw new InterruptedIOException("Notification check cancelled");}
  void cancel(){HttpURLConnection[] current;synchronized(this){cancelled=true;current=connections.toArray(new HttpURLConnection[0]);connections.clear();}for(HttpURLConnection value:current)value.disconnect();}
 }
 static String sessionCookie(String header,String origin){String wanted=cookieName(origin)+"=";if(header!=null)for(String part:header.split(";"))if(part.trim().startsWith(wanted))return part.trim();return "";}
 static String tokenValue(String cookie){return cookie.isEmpty()?"":cookie.substring(cookie.indexOf('=')+1);}
 static synchronized void forget(String origin){CookieManager store=CookieManager.getInstance();store.setCookie(DirectTransport.secure(origin)+"/",cookieName(origin)+"=; Path="+GatewayURL.cookiePath(origin)+"; Max-Age=0");store.flush();names.remove(origin);}
 static synchronized void renew(HttpURLConnection connection,String origin,String sent){
  CookieManager store=CookieManager.getInstance();String previous=sessionCookie(sent,origin);
  if(previous.isEmpty()||!previous.equals(sessionCookie(store.getCookie(DirectTransport.secure(origin)+"/"),origin)))return;
  // Only renew the same authenticated binding. A late response must not
  // restore a removed connection or overwrite a newer sign-in.
  for(java.util.Map.Entry<String,java.util.List<String>> field:connection.getHeaderFields().entrySet())if("Set-Cookie".equalsIgnoreCase(field.getKey()))for(String value:field.getValue()){
   String replacement=value.split(";",2)[0].trim();
   if(!previous.equals(replacement)&&!(previous.startsWith("codex_mobile_session=")&&replacement.startsWith("codex_mobile_session_")&&replacement.endsWith(previous.substring(previous.indexOf('=')))))continue;
   try{java.util.List<HttpCookie> parsed=HttpCookie.parse(value);if(parsed.size()!=1||parsed.get(0).getDomain()!=null||!GatewayURL.cookiePath(origin).equals(parsed.get(0).getPath()))continue;}catch(IllegalArgumentException invalid){continue;}
   store.setCookie(DirectTransport.secure(origin)+"/",value);store.flush();if(replacement.startsWith("codex_mobile_session_"))setName(origin,replacement.substring(0,replacement.indexOf('=')));return;
  }
 }
 static JSONObject read(String origin)throws Exception {
  return read(origin,null,null);
 }
 static JSONObject read(String origin,Long after,Read pending)throws Exception {
  return read(origin,after,pending,null,null);
 }
 static JSONObject read(String origin,Long after,Read pending,String stream,String revision)throws Exception {
  return read(origin,after,pending,stream,revision,null);
 }
 static JSONObject read(String origin,Long after,Read pending,String stream,String revision,Headers headers)throws Exception {
  if(!GatewayURL.origin(origin).equals(origin))throw new IOException("连接地址无效");
  String cookie=headers==null?CookieManager.getInstance().getCookie(DirectTransport.secure(origin)+"/"):null,binding=sessionCookie(cookie,origin);if(headers==null&&binding.isEmpty())throw new AuthenticationRequired();
  boolean waiting=after!=null&&stream!=null&&revision!=null;
  String query=after==null?"":"?after="+Math.max(0,after);
  if(waiting)query+="&wait="+POLL_SECONDS+"&streamId="+URLEncoder.encode(stream,"UTF-8")+"&revision="+URLEncoder.encode(revision,"UTF-8");
  if(pending!=null&&pending.appUpdates)query+=(query.isEmpty()?"?":"&")+"appUpdates=1";
  HttpURLConnection c=DirectTransport.connect(origin+"/api/mobile/events"+query);
  c.setInstanceFollowRedirects(false);c.setConnectTimeout(7000);c.setReadTimeout(waiting?80000:10000);if(headers==null)c.setRequestProperty("Cookie",cookie);else for(java.util.Map.Entry<String,String> header:headers.read(c.getURL().toString()).entrySet())c.setRequestProperty(header.getKey(),header.getValue());c.setRequestProperty("Origin",DirectTransport.secure(GatewayURL.httpOrigin(origin)));c.setRequestProperty("User-Agent",pending==null?USER_AGENT:pending.userAgent);
  long headersAt=System.nanoTime();
  try{if(pending!=null)pending.attach(c);int code=c.getResponseCode();CloudDiagnostics.record("notice.headers","status="+code,java.util.concurrent.TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-headersAt));long bodyAt=System.nanoTime();if(code==401)throw new AuthenticationRequired();if(code!=200)throw new HttpFailure(code);
   if(pending!=null)pending.check();
   if(headers==null)renew(c,origin,cookie);
   ByteArrayOutputStream out=new ByteArrayOutputStream();try(InputStream in=c.getInputStream()){byte[] b=new byte[8192];int n;while((n=in.read(b))!=-1){if(pending!=null)pending.check();if(out.size()+n>512000)throw new IOException("通知数据过大");out.write(b,0,n);}}
   if(pending!=null){pending.check();if(headers==null&&!tokenValue(binding).equals(tokenValue(sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(origin)+"/"),origin))))throw new IOException("登录已失效，请重新连接电脑");}
   CloudDiagnostics.record("notice.body","bytes="+out.size(),java.util.concurrent.TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-bodyAt));
   JSONObject result=new JSONObject(out.toString("UTF-8"));
   if(headers!=null)headers.read(c.getURL().toString());
   return result;
  }finally{if(pending!=null)pending.detach(c);c.disconnect();}
 }
 interface Change { void read() throws Exception; }
 static void subscribe(String origin,Read pending,Change changed)throws Exception {
  subscribe(origin,pending,changed,null);
 }
 static void subscribe(String origin,Read pending,Change changed,Headers headers)throws Exception {
  if(!GatewayURL.origin(origin).equals(origin))throw new IOException("连接地址无效");
  String cookie=headers==null?CookieManager.getInstance().getCookie(DirectTransport.secure(origin)+"/"):null,binding=sessionCookie(cookie,origin);
  if(headers==null&&binding.isEmpty())throw new AuthenticationRequired();
  HttpURLConnection c=DirectTransport.connect(origin+"/api/updates");
  c.setInstanceFollowRedirects(false);c.setConnectTimeout(7000);c.setReadTimeout(45000);
  if(headers==null)c.setRequestProperty("Cookie",cookie);else for(java.util.Map.Entry<String,String> header:headers.read(c.getURL().toString()).entrySet())c.setRequestProperty(header.getKey(),header.getValue());c.setRequestProperty("Origin",DirectTransport.secure(GatewayURL.httpOrigin(origin)));c.setRequestProperty("User-Agent",pending==null?USER_AGENT:pending.userAgent);
  try{
   pending.attach(c);int code=c.getResponseCode();if(code==401||code==403)throw new AuthenticationRequired();
   if(code==404||code==405||code==501)throw new SubscriptionUnavailable();
   if(code!=200||!"text/event-stream".equals(c.getContentType()))throw new HttpFailure(code);
   try(Reader stream=new BufferedReader(new InputStreamReader(c.getInputStream(),StandardCharsets.UTF_8))){
    StringBuilder line=new StringBuilder();boolean established=false;
    while(true){
     int ch;
     try{ch=stream.read();if(ch<0)throw new EOFException("Notification subscription closed");}
     catch(IOException failure){pending.lostSubscription=established;throw failure;}
     pending.check();
     if(ch!='\n'){if(line.length()>=128)throw new IOException("Invalid notification event");line.append((char)ch);continue;}
     String value=line.toString();line.setLength(0);
     if(value.isEmpty()||value.startsWith(":"))continue;
     if(!value.equals("data: changed"))throw new IOException("Invalid notification event");
     if(headers!=null)headers.read(c.getURL().toString());else if(!binding.equals(sessionCookie(CookieManager.getInstance().getCookie(DirectTransport.secure(origin)+"/"),origin)))throw new AuthenticationRequired();
     CloudDiagnostics.record("notice.signal",headers==null?"direct":"cloud",0);
     changed.read();
     established=true;
    }
   }
  }finally{pending.detach(c);c.disconnect();}
 }
 static void register(android.content.Context context,String token)throws Exception {
  android.content.SharedPreferences prefs=context.getSharedPreferences("bridge",0);
  if(!prefs.getBoolean("nativePushEnabled",false))return;
  String origin=prefs.getString("active","");if(origin.isEmpty())return;
  JSONObject auth=request(origin,"/api/auth",null,null);if(!auth.optBoolean("authenticated"))return;
  String id=prefs.getString("pushDeviceID",null);if(id==null){id=java.util.UUID.randomUUID().toString();prefs.edit().putString("pushDeviceID",id).apply();}
  request(origin,"/api/mobile/push",new JSONObject().put("kind","fcm").put("token",token).put("deviceId",id).put("sourceIcon",true),auth.getString("csrf"));
  prefs.edit().putBoolean("pushRegistered:"+origin,true).apply();
 }
 static final class OfflineVerification {
  final JSONObject value;
  final String rejection;
  OfflineVerification(JSONObject value,String rejection){this.value=value;this.rejection=rejection;}
 }
 interface Headers {java.util.Map<String,String> read(String target)throws IOException;}
 static OfflineVerification verifyOffline(String origin,String path,String cookie)throws Exception {
  return verifyOffline(origin,path,cookie,null);
 }
 static OfflineVerification verifyOffline(String origin,String path,String cookie,Headers headers)throws Exception {
  if(!GatewayURL.origin(origin).equals(origin)||(headers==null&&(cookie==null||cookie.isEmpty())))throw new IOException("Invalid binding");
  if(!GatewayURL.sameOrigin(origin+path,origin)||path.contains("#"))throw new IOException("Invalid binding");
  HttpURLConnection c=DirectTransport.connect(origin+path);
  c.setInstanceFollowRedirects(false);c.setConnectTimeout(7000);c.setReadTimeout(10000);
  if(headers!=null){for(java.util.Map.Entry<String,String> header:headers.read(origin+path).entrySet())c.setRequestProperty(header.getKey(),header.getValue());}
  else c.setRequestProperty("Cookie",cookie);
  c.setRequestProperty("Origin",DirectTransport.secure(GatewayURL.httpOrigin(origin)));c.setRequestProperty("User-Agent",USER_AGENT);
  try{
   int code=c.getResponseCode();
   if(code!=200&&code!=401&&code!=403)throw new HttpFailure(code);
   String type=c.getContentType();
   if(type==null||!"application/json".equalsIgnoreCase(type.split(";",2)[0].trim()))throw new HttpFailure(code);
   ByteArrayOutputStream out=new ByteArrayOutputStream();
   try(InputStream in=code==200?c.getInputStream():c.getErrorStream()){
    if(in==null)throw new HttpFailure(code);
    byte[] block=new byte[4096];int n;
    while((n=in.read(block))!=-1){if(out.size()+n>65536)throw new IOException("响应过大");out.write(block,0,n);}
   }
   JSONObject message=new JSONObject(out.toString("UTF-8"));
   if(message.has("deviceConfirmation"))throw new IOException("手机等待电脑确认");
   if(code==200&&(!"/api/auth".equals(path)||!Boolean.FALSE.equals(message.opt("authenticated"))))
    return new OfflineVerification(message,null);
   String status=message.optString("authStatus");
   if(status.equals("expired")||status.equals("revoked")||status.equals("loggedOut")||status.equals("unknownRejected"))
    return new OfflineVerification(null,status);
   if(code==401&&(Boolean.FALSE.equals(message.opt("authenticated"))||"unauthenticated".equals(message.optString("code")))
       ||code==200&&Boolean.FALSE.equals(message.opt("authenticated")))
    return new OfflineVerification(null,"unknownRejected");
   throw new HttpFailure(code);
  }finally{c.disconnect();}
 }
 static JSONObject request(String origin,String path,JSONObject body,String csrf)throws Exception {
  return request(origin,path,body,csrf,null);
 }
 static JSONObject request(String origin,String path,JSONObject body,String csrf,Headers headers)throws Exception {
  if(!GatewayURL.origin(origin).equals(origin))throw new IOException("连接地址无效");
  HttpURLConnection c=DirectTransport.connect(origin+path);c.setInstanceFollowRedirects(false);c.setConnectTimeout(7000);c.setReadTimeout(10000);
  String cookie=headers==null?CookieManager.getInstance().getCookie(DirectTransport.secure(origin)+"/"):null;if(cookie!=null)c.setRequestProperty("Cookie",cookie);if(headers!=null)for(java.util.Map.Entry<String,String> header:headers.read(c.getURL().toString()).entrySet())c.setRequestProperty(header.getKey(),header.getValue());c.setRequestProperty("Origin",DirectTransport.secure(GatewayURL.httpOrigin(origin)));c.setRequestProperty("User-Agent",USER_AGENT);
  try{if(body!=null){c.setRequestMethod("POST");c.setDoOutput(true);c.setRequestProperty("Content-Type","application/json");c.setRequestProperty("X-CSRF-Token",csrf);try(OutputStream out=c.getOutputStream()){out.write(body.toString().getBytes(StandardCharsets.UTF_8));}}
   if(c.getResponseCode()!=200)throw new IOException("电脑未配置系统推送，或登录已失效");
   if(headers==null)renew(c,origin,cookie);else headers.read(c.getURL().toString());
   ByteArrayOutputStream out=new ByteArrayOutputStream();try(InputStream in=c.getInputStream()){byte[] b=new byte[4096];int n;while((n=in.read(b))!=-1){if(out.size()+n>65536)throw new IOException("响应过大");out.write(b,0,n);}}JSONObject result=new JSONObject(out.toString("UTF-8"));if(headers!=null)headers.read(c.getURL().toString());if("/api/auth".equals(path))setName(origin,result.optString("cookieName",null));return result;
  }finally{c.disconnect();}
 }

}
