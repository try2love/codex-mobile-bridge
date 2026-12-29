package io.github.try2love.codexbridge;

import android.content.Context;
import android.webkit.CookieManager;

import org.json.JSONObject;

import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.URI;
import java.net.URL;

/** All direct traffic uses one device signer. Only the document surface gets
 * a per-view capability. Native calls still supply their own scoped cookie. */
final class DirectTransport {
 private static volatile Context app;
 static void initialize(Context context){app=context.getApplicationContext();}
 static boolean direct(String base){return GatewayURL.direct(base);}
 static boolean lan(String base){return GatewayURL.lan(base);}
 static String secure(String address){return GatewayURL.secure(address);}
 static String saved(String base){
  DeviceBinding.Credential binding=app==null?null:DeviceBinding.load(app,base);
  String cookie=EventClient.sessionCookie(CookieManager.getInstance().getCookie(secure(base)+"/"),base);
  return !cookie.isEmpty()?cookie:binding!=null?binding.cookie():"";
 }
 static void close(String base){
  if(base==null||app==null)return;
  try{CloudNative.call(app,new JSONObject().put("op","directClose").put("base",base),r->{},e->{});}catch(Exception ignored){}
 }
 static String local(String address,String secret)throws Exception{
  String origin=GatewayURL.httpOrigin(address);
  if(!direct(origin)||!address.startsWith(origin+"/api/"))return address;
  if(app==null||!GatewayURL.origin(origin).equals(origin))throw new IOException("无效的网关地址");
  JSONObject cmd=new JSONObject().put("op","directRoute").put("origin",origin);
  if(secret==null||secret.isEmpty())cmd.put("cookie",saved(origin));
  else if(secret.contains("="))cmd.put("cookie",secret);
  else cmd.put("secret",secret);
  String local=CloudNative.direct(app,cmd).getString("base");
  if(!local.matches("http://127\\.0\\.0\\.1:[0-9]+/d/[a-f0-9]{32}"))throw new IOException("连接地址无效");
  return local+address.substring(origin.length());
 }
 static HttpURLConnection connect(String address)throws IOException{
  return connect(address,"");
 }
 static HttpURLConnection connect(String address,String secret)throws IOException{
  try{
   HttpURLConnection connection=(HttpURLConnection)new URL(local(address,secret)).openConnection();
   connection.setInstanceFollowRedirects(false);
   return connection;
  }catch(Exception|LinkageError e){throw new IOException("无法验证电脑连接");}
 }
 static void open(String origin,String target,java.util.function.Consumer<String> ready,java.util.function.Consumer<String> failed){
  try{
   JSONObject command=new JSONObject().put("op","directOpen").put("origin",origin);
   String fragment=new URI(target).getRawFragment();
   if(fragment!=null&&fragment.matches("pair=[A-Za-z0-9_-]{43}(&transfer=local)?"))command.put("secret",fragment.substring(5,48));
   else command.put("cookie",saved(origin));
   CloudNative.call(app,command,r->{
    String value=r.optString("base");
    if(value.matches("http://127\\.0\\.0\\.1:[0-9]+/d/[a-f0-9]{32}"))ready.accept(value);
    else failed.accept("连接地址无效");
   },failed);
  }catch(Exception e){failed.accept("无法验证电脑连接");}
 }
 static void stage(String base,String destination,String cookie,String nonce,Runnable ready,Runnable failed){
  try{CloudNative.call(app,new JSONObject().put("op","directStage").put("base",base).put("origin",destination)
      .put("cookie",cookie).put("nonce",nonce),r->ready.run(),e->failed.run());}catch(Exception e){failed.run();}
 }
 static void remember(String base,String origin,java.util.function.BooleanSupplier current,Runnable done){
  try{CloudNative.call(app,new JSONObject().put("op","directCookie").put("origin",origin).put("base",base),r->{
   if(!current.getAsBoolean())return;
   String cookie=r.optString("cookie");int i=cookie.indexOf('=');
   if(i<0||!DeviceBinding.name(cookie.substring(0,i))||!cookie.substring(i+1).matches("[A-Za-z0-9_-]{32,128}"))return;
   String name=cookie.substring(0,i);
   EventClient.setName(origin,name);
   CookieManager.getInstance().setCookie(secure(origin)+"/",cookie+"; HttpOnly; Secure; Path=/; SameSite=Strict; Max-Age=34560000",ok->{
    if(!ok||!current.getAsBoolean())return;
    CookieManager.getInstance().flush();done.run();
   });
  },e->{});}catch(Exception ignored){}
 }
}
