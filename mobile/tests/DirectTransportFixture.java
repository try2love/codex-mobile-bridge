package io.github.try2love.codexbridge;

import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.URL;

/** JDK-only transport for loopback fixtures and intercepted URL handlers.
 * Real LAN routing and signer ownership are covered in test-mobile-direct.py. */
final class DirectTransport {
 static String secure(String address){return GatewayURL.secure(address);}
 static String local(String address,String secret){return secure(address);}
 static HttpURLConnection connect(String address)throws IOException{return connect(address,"");}
 static HttpURLConnection connect(String address,String secret)throws IOException{
  HttpURLConnection c=(HttpURLConnection)new URL(local(address,secret)).openConnection();
  c.setInstanceFollowRedirects(false);
  return c;
 }
 static void stage(String base,String target,String cookie,String nonce,Runnable ready,Runnable failed){
  if(base==null||!cookie.startsWith("codex_mobile_session_")||nonce.isEmpty())failed.run();
  else ready.run();
 }
}
