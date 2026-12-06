#!/usr/bin/env python3
"""Run the production cloud archive admission checks without an Android device."""
import os
from pathlib import Path
import subprocess
ROOT=Path(__file__).resolve().parents[1]
WORK=ROOT/'.tmp/android-cloud-cache-test'
WORK.mkdir(parents=True,exist_ok=True)
source=(ROOT/'mobile/android/src/io/github/try2love/codexbridge/OfflineBridge.java').read_text()
def method(signature):
 start=source.index(signature);end=source.index('{',start);depth=1
 while depth:
  end+=1;depth+=(source[end]=='{')-(source[end]=='}')
 return source[start:end+1]
a=source.index('   String type=command.getString("type")');b=source.index('   JSONObject result;',a)
java='''package io.github.try2love.codexbridge;
import java.util.*;import java.util.function.*;import java.util.concurrent.*;import org.json.*;
class ArtifactDownload {interface RequestHeaders {Map<String,String> read(String url)throws java.io.IOException;}static boolean accepts(String a,String b){return false;}}
class OfflineArchive {
 static class Account {String gateway="gateway",identity="identity",status="valid";}
 Account value=new Account();String address;
 Account forAddress(String address){if(!address.equals(this.address))throw new AssertionError("Wrong archive address");return value;}
}
public class CloudCacheTests {
 static class Link {CloudDownloadGrant grant;String address="http://127.0.0.1:41001",archiveAddress="https://peer.cloud.codexbridge.invalid";BooleanSupplier current=()->true;OfflineArchive.Account account;}
 static class Owner {void runOnUiThread(Runnable check){check.run();}}
 Owner owner=new Owner();Link link;boolean foreground=true;OfflineArchive archive=new OfflineArchive();
 METHODS
 static String action(JSONObject command)throws Exception {ACTION return type;}
 static CloudCacheTests valid()throws Exception {CloudCacheTests f=new CloudCacheTests();f.link=new Link();f.link.grant=new CloudDownloadGrant(f.link.address+"/#cmb-cloud="+"a".repeat(32));f.archive.address=f.link.archiveAddress;return f;}
 public static void main(String[] args)throws Exception {
  CloudCacheTests f=valid();if(f.previewAccount(f.link,"gateway","identity")!=f.archive.value||f.link.account!=null)throw new AssertionError("Preview changed live authority");
  for(int i=0;i<8;i++){
   f=valid();Link old=f.link;String gateway="gateway",identity="identity";
   switch(i){case 0:f.foreground=false;break;case 1:old.current=()->false;break;case 2:old.grant.close();break;case 3:old.grant=null;break;case 4:f.link=new Link();break;case 5:gateway="other";break;case 6:identity="other";break;case 7:f.archive.value=null;break;}
   try{f.previewAccount(old,gateway,identity);throw new AssertionError("Accepted stale view or other account "+i);}catch(IllegalStateException|java.io.IOException expected){}
  }
  for(String status:List.of("revoked","expired","loggedOut","unknownRejected")){
   f=valid();f.archive.value.status=status;try{f.previewAccount(f.link,"gateway","identity");throw new AssertionError("Accepted locked archive "+status);}catch(IllegalStateException expected){}
  }
  for(String read:List.of("list","session","transferAttachment"))if(!read.equals(action(new JSONObject().put("type","preview").put("action",read))))throw new AssertionError();
  for(String write:List.of("auth","merge","composerWrite","transferChunkPut","transferChunkFetch","transferRecordCommit","appearance"))try{action(new JSONObject().put("type","preview").put("action",write));throw new AssertionError("Allowed preview write "+write);}catch(IllegalArgumentException expected){}
  System.out.println("Cloud cache admission: current grant, account identity, archive status and read-only action boundaries passed");
 }
}
'''.replace('METHODS',method(' private static boolean same(')+'\n'+method(' private boolean currentOnUiThread(')+'\n'+method(' private OfflineArchive.Account previewAccount(')).replace('ACTION',source[a:b])
(WORK/'CloudCacheTests.java').write_text(java)
jdk=Path(os.environ['JAVA_HOME']);jar=Path(os.environ['BRIDGE_MOBILE_JSON_JAR']);src=ROOT/'mobile/android/src/io/github/try2love/codexbridge'
subprocess.run([str(jdk/'bin/javac'),'-encoding','UTF-8','-cp',str(jar),'-d',str(WORK),str(WORK/'CloudCacheTests.java'),str(src/'GatewayURL.java'),str(src/'CloudDownloadGrant.java')],check=True)
subprocess.run([str(jdk/'bin/java'),'-cp',str(WORK)+os.pathsep+str(jar),'io.github.try2love.codexbridge.CloudCacheTests'],check=True)
