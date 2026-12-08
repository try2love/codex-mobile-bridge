package io.github.try2love.codexbridge;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import org.json.*;

/** Runs the production storage code in an isolated Android fixture directory. */
final class DisplayStorageTests {
 private static int checks;
 private static void check(boolean value){if(!value)throw new AssertionError("Display storage assertion "+(checks+1));checks++;}
 private static JSONObject command(String op,String key,Object value,boolean explicit)throws Exception{
  JSONObject c=new JSONObject().put("op",op).put("key",key).put("explicit",explicit);if(value!=null)c.put("value",value);return c;
 }
 private static Object read(File root,String binding,String gateway,String key)throws Exception{return DisplayStorage.execute(root,binding,gateway,command("read",key,null,false));}
 private static void write(File root,String binding,String gateway,String key,int value,boolean explicit)throws Exception{DisplayStorage.execute(root,binding,gateway,command("write",key,value,explicit));}
 private static void legacy(File root,String binding,String key,int value)throws Exception{
  File dir=new File(root,DisplayStorage.digest(binding));dir.mkdirs();
  Files.write(new File(dir,DisplayStorage.digest(key)+".json").toPath(),new JSONObject().put("key",key).put("value",value).toString().getBytes(StandardCharsets.UTF_8));
 }
 static int run(File root)throws Exception{
  checks=0;
  String a="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",b="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
  String direct=a+"\0token1",cloud="https://cloud-one.invalid\0cloud",other="https://cloud-two.invalid\0cloud";
  write(root,direct,"","appearance",18,true);
  check(read(root,cloud,a,"appearance").equals(18));
  write(root,cloud,a,"appearance",22,true);
  check(read(root,a+"\0token2","","appearance").equals(22));
  check(read(root,other,b,"appearance")==JSONObject.NULL);
  write(root,other,b,"appearance",30,true);
  check(read(root,cloud,a,"appearance").equals(22));
  write(root,cloud,"","appearance",25,true);
  check(read(root,cloud,a,"appearance").equals(25));
  check(read(root,direct,"","appearance").equals(25));
  check(read(root,cloud,"","appearance").equals(25));
  write(root,direct,"","appearance",26,true);
  check(read(root,cloud,a,"appearance").equals(26));
  write(root,cloud,a,"appearance",11,false);
  check(read(root,cloud,a,"appearance").equals(26));
  legacy(root,"https://old.invalid\\0preferences-v1","appearance",7);
  check(read(root,"https://old.invalid\0cloud",a,"appearance").equals(26));
  legacy(root,"https://legacy.invalid\0cloud","composer-preferences",8);
  check(read(root,"https://legacy.invalid\0cloud",a,"composer-preferences").equals(8));
  check(new File(new File(root,DisplayStorage.digest("https://legacy.invalid\0cloud")),DisplayStorage.digest("composer-preferences")+".json").isFile());
  write(root,cloud,a,"history:fixture",9,true);
  check(read(root,direct,"","history:fixture")==JSONObject.NULL);
  check(read(root,cloud,b,"history:fixture").equals(9));
  write(root,cloud,"invalid","composer-preferences",13,true);
  check(read(root,cloud,"","composer-preferences").equals(13));
  JSONObject auth=new JSONObject().put("authenticated",true).put("displayPreferences",new JSONObject().put("version",1).put("gatewayId",a));
  check(DisplayStorage.gateway(auth).equals(a));
  auth.put("authenticated",false);check(DisplayStorage.gateway(auth).isEmpty());
  auth.put("authenticated",true).getJSONObject("displayPreferences").put("version",2);check(DisplayStorage.gateway(auth).isEmpty());
  auth.getJSONObject("displayPreferences").put("version",1).put("gatewayId","cloud-account");check(DisplayStorage.gateway(auth).isEmpty());
  return checks;
 }
}
