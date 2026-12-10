package io.github.try2love.codexbridge;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.MessageDigest;
import org.json.*;

/** Private display data only. Binding-derived directories are never supplied by a page. */
final class DisplayStorage {
 static String digest(String value)throws Exception {
  StringBuilder out=new StringBuilder();for(byte b:MessageDigest.getInstance("SHA-256").digest(value.getBytes(StandardCharsets.UTF_8)))out.append(String.format("%02x",b&255));return out.toString();
 }
 static long forgetHistory(File root,java.util.Set<String> scopes)throws IOException {
  if(scopes.isEmpty())return 0;
  long released=0;
  File[] bindings=root.listFiles(File::isDirectory);
  if(bindings==null)return 0;
  for(File dir:bindings){
   File[] records=dir.listFiles(file->file.getName().endsWith(".json"));
   if(records==null)continue;
   for(File file:records){
    try{
     byte[] bytes=Files.readAllBytes(file.toPath());
     String key=new JSONObject(new String(bytes,StandardCharsets.UTF_8)).optString("key");
     if(key.startsWith("history:")&&scopes.contains(new JSONArray(key.substring(8)).getString(0))&&Files.deleteIfExists(file.toPath()))released+=bytes.length;
    }catch(JSONException invalid){/* An unrelated display record cannot identify an archive scope. */}
   }
  }
  return released;
 }
 static Object execute(File root,String binding,JSONObject command)throws Exception {
  return execute(root,binding,"",command);
 }
 static String gateway(JSONObject auth){
  JSONObject display=auth.optJSONObject("displayPreferences");
  String id=display==null?"":display.optString("gatewayId");
  return auth.optBoolean("authenticated")&&display!=null&&display.optInt("version")==1&&id.matches("[0-9a-f]{32}")?id:"";
 }
 private static JSONObject row(File file,String key)throws Exception {
  if(!file.isFile())return null;
  JSONObject row=new JSONObject(new String(Files.readAllBytes(file.toPath()),StandardCharsets.UTF_8));
  if(!key.equals(row.getString("key"))||!row.has("value"))throw new IOException("Invalid display record");
  return row;
 }
 private static void save(File file,JSONObject value)throws Exception {
  Files.createDirectories(file.getParentFile().toPath());File pending=new File(file.getParentFile(),file.getName()+".pending");
  Files.write(pending.toPath(),value.toString().getBytes(StandardCharsets.UTF_8));
  Files.move(pending.toPath(),file.toPath(),StandardCopyOption.REPLACE_EXISTING,StandardCopyOption.ATOMIC_MOVE);
 }
 static Object execute(File root,String binding,String gateway,JSONObject command)throws Exception {
  File dir=new File(root,digest(binding));String op=command.getString("op"),key=command.optString("key");
  File legacyDir=dir;
  // Only non-sensitive display preferences survive credential rotation.
  int separator=binding.indexOf('\0');
  boolean preference=(key.equals("appearance")||key.equals("composer-preferences"))&&separator>=0;
  File previousDir=dir;
  if(preference){
   previousDir=new File(root,digest(binding.substring(0,separator)+"\\0preferences-v1"));
   dir=gateway.matches("[0-9a-f]{32}")?new File(root,digest(gateway+"\\0preferences-v1")):previousDir;
  }
  if(key.length()>8192)throw new IOException("Invalid display key");
  if(op.equals("list")){
   JSONArray keys=new JSONArray();File[] files=dir.listFiles();if(files!=null)for(File file:files){
    if(!file.getName().endsWith(".json"))continue;
    try{JSONObject row=new JSONObject(new String(Files.readAllBytes(file.toPath()),StandardCharsets.UTF_8));String stored=row.getString("key");if(stored.startsWith(key))keys.put(stored);}catch(Exception ignored){}
   }return keys;
  }
  File file=new File(dir,digest(key)+".json");
  if(preference&&(op.equals("read")||op.equals("write"))){
   JSONObject selected=row(file,key);boolean changed=false;
   for(File source:new File[]{new File(previousDir,file.getName()),new File(legacyDir,file.getName())}){
    if(source.equals(file))continue;
    JSONObject old=row(source,key);
    // Untimestamped legacy values only fill an empty destination. A later
    // explicit save can win, but old files stay available for rollback.
    if(old!=null&&(selected==null||old.optLong("updatedAt",0)>selected.optLong("updatedAt",0))){selected=old;changed=true;}
   }
   if(changed)save(file,selected);
  }
  if(op.equals("read")){
   if(!file.isFile()){
    File legacy=new File(legacyDir,file.getName());
    if(dir.equals(legacyDir)||!legacy.isFile())return JSONObject.NULL;
    Files.createDirectories(dir.toPath());Files.copy(legacy.toPath(),file.toPath());
   }
   return new JSONObject(new String(Files.readAllBytes(file.toPath()),StandardCharsets.UTF_8)).get("value");}
  if(op.equals("remove")){Files.deleteIfExists(file.toPath());return true;}
  if(!op.equals("write"))throw new IOException("Invalid display operation");
  JSONObject previous=preference?row(file,key):null;
  boolean explicit=command.optBoolean("explicit",true);
  if(preference&&!explicit&&previous!=null)return true;
  JSONObject value=new JSONObject().put("key",key).put("value",command.get("value"));
  if(preference&&explicit){
   File clock=new File(root,"preferences-clock.json");
   long last=clock.isFile()?new JSONObject(new String(Files.readAllBytes(clock.toPath()),StandardCharsets.UTF_8)).getLong("updatedAt"):0;
   long next=Math.max(System.currentTimeMillis(),Math.max(last,previous==null?0:previous.optLong("updatedAt",0))+1);
   save(clock,new JSONObject().put("updatedAt",next));value.put("updatedAt",next);
  }
  save(file,value);return true;
 }
}
