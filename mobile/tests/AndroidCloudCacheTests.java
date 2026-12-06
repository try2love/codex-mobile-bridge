package io.github.try2love.codexbridge.cachetest;

import android.app.*;
import android.content.*;
import android.os.*;
import android.webkit.WebView;
import java.io.*;
import java.lang.reflect.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.*;
import org.json.*;

/** Real WebView and production archive bridge; only the isolated cachefixture app is targeted. */
public class AndroidCloudCacheTests extends Instrumentation {
 static final String PACKAGE="io.github.try2love.codexbridge.cachefixture";
 static final String GATEWAY="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",IDENTITY=GATEWAY+GATEWAY,GRANT="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
 static final String ARCHIVE="https://"+IDENTITY+".cloud.codexbridge.invalid";
 Activity app;ServerSocket server;volatile boolean running=true;String origin;
 @Override public void onCreate(Bundle args){super.onCreate(args);start();}
 Object field(Object target,String name)throws Exception{Field f=target.getClass().getDeclaredField(name);f.setAccessible(true);return f.get(target);}
 Object call(Object target,String name,Class<?>[] types,Object...args)throws Exception{Method m=target.getClass().getDeclaredMethod(name,types);m.setAccessible(true);return m.invoke(target,args);}
 void check(boolean value,String why){if(!value)throw new AssertionError(why);}
 WebView web()throws Exception{return (WebView)field(app,"web");}
 String js(String script)throws Exception{
  CountDownLatch done=new CountDownLatch(1);String[] result={null};
  runOnMainSync(()->{try{web().evaluateJavascript(script,v->{result[0]=v;done.countDown();});}catch(Exception e){throw new RuntimeException(e);}});
  check(done.await(5,TimeUnit.SECONDS),"JavaScript callback timeout");return result[0];
 }
 String waitJs(String expression)throws Exception{
  long until=SystemClock.uptimeMillis()+7000;String value="null";
  do{value=js(expression);if(!"null".equals(value)&&!"false".equals(value))return value;Thread.sleep(100);}while(SystemClock.uptimeMillis()<until);
  throw new AssertionError("Page did not become ready: "+expression);
 }
 void serve()throws Exception{
  server=new ServerSocket(0,20,InetAddress.getByName("127.0.0.1"));origin="http://127.0.0.1:"+server.getLocalPort();
  new Thread(()->{while(running)try{Socket peer=server.accept();new Thread(()->{
   try(Socket socket=peer){BufferedReader input=new BufferedReader(new InputStreamReader(socket.getInputStream(),StandardCharsets.UTF_8));String first=input.readLine(),line;while((line=input.readLine())!=null&&!line.isEmpty()){}
    boolean auth=first!=null&&first.startsWith("GET /api/auth ");
    String body=auth?"{\"authenticated\":true,\"sessionSync\":{\"version\":1,\"gatewayId\":\""+GATEWAY+"\",\"identity\":\""+IDENTITY+"\"}}":"<!doctype html><html><head><meta name='viewport' content='width=device-width'><script>window.BridgeCloudWorkbench=true;</script></head><body>Cloud cache fixture</body></html>";
    byte[] bytes=body.getBytes(StandardCharsets.UTF_8);OutputStream out=socket.getOutputStream();out.write(("HTTP/1.1 200 OK\r\nContent-Type: "+(auth?"application/json":"text/html")+"\r\nContent-Length: "+bytes.length+"\r\nConnection: close\r\n\r\n").getBytes(StandardCharsets.UTF_8));out.write(bytes);
   }catch(Exception ignored){}
  },"fixture-http").start();}catch(Exception ignored){}},"fixture-listener").start();
 }
 @Override public void onStart(){Bundle result=new Bundle();try{
  check(PACKAGE.equals(getTargetContext().getPackageName()),"Refusing to touch a non-fixture app");serve();
  getTargetContext().getSharedPreferences("bridge",0).edit().putString("language","zh").putBoolean("askedNotifications",true).putBoolean("alerts",false).putBoolean("backgroundNotifications",false).commit();
  app=startActivitySync(new Intent().setClassName(PACKAGE,"io.github.try2love.codexbridge.MainActivity").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));waitForIdleSync();
  Object bridge=field(app,"offlineBridge"),archive=field(bridge,"archive");
  call(archive,"bind",new Class[]{String.class,String.class,String.class,String.class},ARCHIVE,"Cached desktop",GATEWAY,IDENTITY);
  runOnMainSync(()->{try{call(app,"connectCloud",new Class[]{String.class,String.class,String.class,String.class,String.class,String.class,String.class,String.class,String.class},origin+"/#cmb-cloud="+GRANT,"Fixture","fixture-profile","fixture-binding",ARCHIVE,GRANT,null,"local",null);}catch(Exception e){throw new RuntimeException(e);}});
  waitJs("!!window.CodexBridgeNativeOffline && window.BridgeChatForeground===true");
  Object link=field(bridge,"link");check(link!=null,"Production cloud bridge attached");
  // Invoke on this worker thread, exactly as OfflineBridge's archive executor does.
  try{call(bridge,"previewAccount",new Class[]{link.getClass(),String.class,String.class},link,GATEWAY,IDENTITY);}
  catch(InvocationTargetException e){throw new AssertionError("Production preview admission failed: "+e.getCause(),e.getCause());}
  js("window.cacheResult=null;CodexBridgeNativeOffline.request({type:'preview',action:'list',gatewayId:'"+GATEWAY+"',identity:'"+IDENTITY+"'}).then(v=>cacheResult='preview-ok',e=>cacheResult='preview-error');true");
  check("\"preview-ok\"".equals(waitJs("window.cacheResult")),"Local preview port response");
  check(field(link,"account")==null,"Preview must not grant live authority");
  js("window.cacheResult=null;CodexBridgeNativeOffline.request({type:'auth',status:'valid',gatewayId:'"+GATEWAY+"',identity:'"+IDENTITY+"'}).then(v=>cacheResult='auth-ok',e=>cacheResult='auth-error');true");
  check("\"auth-ok\"".equals(waitJs("window.cacheResult")),"Online cloud archive binding");
  check(field(link,"account")!=null,"Successful online auth binds archive");
  result.putString("result","PASS real WebView, worker admission, native preview message and online archive binding");
 }catch(Throwable error){result.putString("failure",android.util.Log.getStackTraceString(error));}finally{
  running=false;try{if(server!=null)server.close();}catch(Exception ignored){}
  if(app!=null)runOnMainSync(()->app.finish());finish(result.containsKey("failure")?Activity.RESULT_CANCELED:Activity.RESULT_OK,result);
 }}
}
