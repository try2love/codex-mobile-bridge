package io.github.try2love.codexbridge;

import com.sun.net.httpserver.HttpServer;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.*;

/** Real loopback auth responses use the current view grant and never the direct binding. */
public final class CloudOfflineAuthorizationTests {
 static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
 public static void main(String[] args)throws Exception {
  HttpServer server=HttpServer.create(new InetSocketAddress("127.0.0.1",0),0);
  String base="http://127.0.0.1:"+server.getAddress().getPort(),cap="abcdef0123456789abcdef0123456789";
  AtomicInteger requests=new AtomicInteger(),redirected=new AtomicInteger();AtomicReference<String> mode=new AtomicReference<>("valid");
  server.createContext("/api/auth",exchange->{
   requests.incrementAndGet();
   check(cap.equals(exchange.getRequestHeaders().getFirst("X-CMB-Cloud-View")),"current cloud capability sent");
   check(exchange.getRequestHeaders().getFirst("Cookie")==null,"direct Cookie not sent");
   check(base.equals(exchange.getRequestHeaders().getFirst("Origin")),"only the real loopback origin sent");
   String value=mode.get(),body="{\"authenticated\":true,\"sessionSync\":{\"version\":1,\"gatewayId\":\"gateway\",\"identity\":\"cloud-phone\"}}";
   int status=200;
   if(value.equals("revoked")){status=401;body="{\"authenticated\":false,\"authStatus\":\"revoked\"}";}
   else if(value.equals("denied")){status=403;body="{\"error\":\"Cloud view required\"}";}
   else if(value.equals("redirect")){status=302;exchange.getResponseHeaders().set("Location",base+"/redirect-target");}
   else if(value.equals("oversize"))body=new String(new char[65537]).replace('\0','x');
   exchange.getResponseHeaders().set("Content-Type",value.equals("html")?"text/html":"application/json");
   byte[] bytes=body.getBytes(StandardCharsets.UTF_8);exchange.sendResponseHeaders(status,bytes.length);exchange.getResponseBody().write(bytes);exchange.close();
  });
  server.createContext("/redirect-target",exchange->{redirected.incrementAndGet();exchange.sendResponseHeaders(200,-1);exchange.close();});
  server.start();
  try{
   CloudDownloadGrant grant=new CloudDownloadGrant(base+"/#cmb-cloud="+cap);
   EventClient.OfflineVerification result=EventClient.verifyOffline(base,"/api/auth",null,grant::authorize);
   check(result.rejection==null&&result.value.getJSONObject("sessionSync").getString("identity").equals("cloud-phone"),"real authenticated scope retained");
   mode.set("revoked");result=EventClient.verifyOffline(base,"/api/auth",null,grant::authorize);
   check("revoked".equals(result.rejection)&&result.value==null,"explicit auth revocation retained");
   for(String failure:new String[]{"denied","redirect","oversize","html"}){
    mode.set(failure);try{EventClient.verifyOffline(base,"/api/auth",null,grant::authorize);throw new AssertionError("accepted "+failure);}catch(java.io.IOException expected){}
   }
   check(redirected.get()==0,"authorization never follows a redirect");
   int before=requests.get();grant.close();
   try{EventClient.verifyOffline(base,"/api/auth",null,grant::authorize);throw new AssertionError("closed grant accepted");}catch(java.io.IOException expected){}
   check(before==requests.get(),"closed view sends no auth request");
   check(android.webkit.CookieManager.getInstance().reads==0,"cloud authentication never reads direct Cookies");
   System.out.println("Cloud offline authorization passed (capability, no cookies, origin, auth status, bounds, redirects, close)");
  }finally{server.stop(0);}
 }
}
