package io.github.try2love.codexbridge.bindingupgradetest;

import android.app.Instrumentation;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.webkit.CookieManager;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** Seed before APK replacement, verify after it. Only fixture-owned records are touched. */
public final class AndroidBindingUpgradeTests extends Instrumentation {
 private static final String ORIGIN="https://binding-upgrade-fixture.invalid";
 private static final String ROOT="https://eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee.route.invalid";
 private static final String NAME="codex_mobile_session_eeeeeeeeeeeeeeeeeeeeeeee";
 private static final String TOKEN="fixture_upgrade_token_01234567890123456789012345678901234567890123";
 private Bundle options;
 private Context app;
 private SharedPreferences journal,bindings;
 private Class<?> production;

 @Override public void onCreate(Bundle values){super.onCreate(values);options=values;start();}
 @Override public void onStart(){
  Bundle result=new Bundle();
  try{
   app=getTargetContext();journal=app.getSharedPreferences("cmb-binding-upgrade-fixture",0);
   bindings=app.getSharedPreferences("bridge-bindings",0);
   production=app.getClassLoader().loadClass("io.github.try2love.codexbridge.DeviceBinding");
   String mode=options.getString("phase","");
   if("seed".equals(mode))seed();
   else if("verify".equals(mode))verify();
   else if("cleanup".equals(mode))cleanup();
   else throw new AssertionError("phase must be seed, verify or cleanup");
   result.putString("result","PASS "+mode+" production AndroidKeyStore binding and CookieManager persistence");
   finish(-1,result);
  }catch(Throwable error){result.putString("failure",error.getClass().getSimpleName()+": "+error.getMessage());finish(0,result);}
 }
 private Object call(String name,Class<?>[] types,Object... args)throws Exception{
  Method method=production.getDeclaredMethod(name,types);method.setAccessible(true);return method.invoke(null,args);
 }
 private Object load(String origin)throws Exception{return call("load",new Class<?>[]{Context.class,String.class},app,origin);}
 private String field(Object credential,String name)throws Exception{
  if(credential==null)return "";Field field=credential.getClass().getDeclaredField(name);field.setAccessible(true);return (String)field.get(credential);
 }
 private void checkCredential(String origin)throws Exception{
  Object value=load(origin);check(NAME.equals(field(value,"name"))&&TOKEN.equals(field(value,"token")),"retained fixture credential mismatch");
 }
 private long version()throws Exception{return app.getPackageManager().getPackageInfo(app.getPackageName(),0).getLongVersionCode();}
 private String cookie(){String header=CookieManager.getInstance().getCookie(ORIGIN+"/");if(header!=null)for(String part:header.split(";"))if(part.trim().startsWith(NAME+"="))return part.trim();return "";}
 private void writeCookie(String value)throws Exception{
  CountDownLatch completed=new CountDownLatch(1);boolean[] accepted={false};
  runOnMainSync(()->CookieManager.getInstance().setCookie(ORIGIN+"/",value,ok->{accepted[0]=ok;completed.countDown();}));
  check(completed.await(8,TimeUnit.SECONDS)&&accepted[0],"fixture CookieManager write failed");
  CookieManager.getInstance().flush();
 }
 private void seed()throws Exception{
  check(!journal.getBoolean("seeded",false),"fixture already seeded; verify or clean it first");
  check(!bindings.contains(ORIGIN)&&!bindings.contains(ROOT)&&cookie().isEmpty(),"fixture namespace already occupied");
  for(String origin:new String[]{ORIGIN,ROOT})call("save",new Class<?>[]{Context.class,String.class,String.class,String.class},app,origin,NAME,TOKEN);
  checkCredential(ORIGIN);checkCredential(ROOT);
  // Commit the same preferences after the production apply calls, before replacing the APK.
  check(bindings.edit().commit(),"fixture encrypted preference flush failed");
  writeCookie(NAME+"="+TOKEN+"; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=86400");
  check(journal.edit().putBoolean("seeded",true).putLong("version",version())
   .putString("originCipher",bindings.getString(ORIGIN,""))
   .putString("rootCipher",bindings.getString(ROOT,"")).commit(),"fixture journal flush failed");
 }
 private void verify()throws Exception{
  check(journal.getBoolean("seeded",false),"seed phase missing");
  check(version()>journal.getLong("version",Long.MAX_VALUE),"APK version did not advance");
  checkCredential(ORIGIN);checkCredential(ROOT);
  check(journal.getString("originCipher","").equals(bindings.getString(ORIGIN,null)),"origin ciphertext changed during APK update");
  check(journal.getString("rootCipher","").equals(bindings.getString(ROOT,null)),"root ciphertext changed during APK update");
  check((NAME+"="+TOKEN).equals(cookie()),"WebView fixture cookie was not retained during APK update");
  cleanup();
 }
 private void cleanup()throws Exception{
  if(!journal.getBoolean("seeded",false))return;
  for(String origin:new String[]{ORIGIN,ROOT}){
   checkCredential(origin);
   call("clear",new Class<?>[]{Context.class,String.class},app,origin);
  }
  check(bindings.edit().commit(),"fixture cleanup flush failed");
  writeCookie(NAME+"=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0");
  check(!bindings.contains(ORIGIN)&&!bindings.contains(ROOT)&&cookie().isEmpty(),"fixture cleanup incomplete");
  check(journal.edit().clear().commit(),"fixture journal cleanup failed");
 }
 private static void check(boolean result,String reason){if(!result)throw new AssertionError(reason);}
}
