package io.github.try2love.codexbridge;

import android.content.Context;
import java.io.IOException;
import java.net.URI;
import java.util.*;
import org.json.*;

/** Native-only, notification-scoped grants. No account credentials enter the WebView. */
final class CloudNotificationSources {
 static final class Source implements EventClient.Headers {
  final String profile,binding,name,address,origin,authority;
  Source(JSONObject row)throws Exception {
   profile=row.getString("profile");binding=row.getString("binding");name=row.optString("name");address=row.getString("archiveOrigin");
   URI entry=new URI(row.getString("entry"));String fragment=entry.getRawFragment();
   if(!address.matches("https://[a-f0-9]{64}\\.cloud\\.codexbridge\\.invalid")||!"http".equals(entry.getScheme())||!"127.0.0.1".equals(entry.getHost())||entry.getPort()<1||entry.getPort()>65535||entry.getRawUserInfo()!=null||entry.getRawQuery()!=null||!"/".equals(entry.getRawPath())||fragment==null||!fragment.matches("cmb-cloud=[a-f0-9]{32}"))throw new IOException("云通知连接无效");
   origin="http://127.0.0.1:"+entry.getPort();authority=fragment.substring("cmb-cloud=".length());
   if(!authority.equals(row.getString("authority")))throw new IOException("云通知连接无效");
  }
  String identity(){return address+"\n"+binding;}
  public Map<String,String> read(String target)throws IOException {
   if(!GatewayURL.sameOrigin(target,origin)||target.contains("#"))throw new IOException("云通知连接已关闭");
   String path;try{path=GatewayURL.apiPath(target,origin);}catch(Exception invalid){throw new IOException("云通知请求无效");}
   if(!Arrays.asList("/api/auth","/api/updates","/api/mobile/events","/api/mobile/events/read").contains(path))throw new IOException("云通知请求无效");
   synchronized(CloudNotificationSources.class){if(sources.get(address)!=this)throw new IOException("云通知连接已关闭");}
   return Collections.singletonMap("X-CMB-Cloud-View",authority);
  }
 }
 private static final Map<String,Source> sources=new LinkedHashMap<>();
 private static boolean active,dirty=true;
 private static long generation;
 static synchronized Collection<Source> all(){return new ArrayList<>(sources.values());}
 static synchronized Source get(String address){return sources.get(address);}
 static synchronized void retry(){dirty=true;}
 static synchronized void invalidate(){dirty=true;generation++;sources.clear();MonitorService.bindingsChanged();}
 static synchronized void configure(Context context,boolean wanted,Runnable changed){
  boolean next=wanted&&context.getSharedPreferences("bridge",0).getBoolean("cloud-account-enabled",false);
  if(next==active&&!dirty)return;
  dirty=false;boolean previous=active;active=next;long ticket=++generation;
  if(!next){sources.clear();if(!previous)return;}
  JSONObject command=new JSONObject();
  try{command.put("op","notificationSources").put("active",next);}catch(JSONException invalid){throw new AssertionError(invalid);}
  CloudNative.call(context,command,value->{
   synchronized(CloudNotificationSources.class){
    if(ticket!=generation)return;
    try{
     replace(value);
     android.content.SharedPreferences.Editor edit=context.getSharedPreferences("bridge",0).edit();
     for(Source source:sources.values())edit.putString("cloud-notification-route:"+source.address,new JSONObject().put("profile",source.profile).put("binding",source.binding).put("name",source.name).toString());
     edit.apply();
    }catch(Exception invalid){sources.clear();}
   }
   ComputerNotifications.stale();
   changed.run();
  },error->{synchronized(CloudNotificationSources.class){if(ticket!=generation)return;sources.clear();}ComputerNotifications.stale();changed.run();});
 }
 static synchronized void replace(JSONObject value)throws Exception {
  Map<String,Source> next=new LinkedHashMap<>();JSONArray rows=value.getJSONArray("sources");
  for(int i=0;i<rows.length();i++){
   Source source=new Source(rows.getJSONObject(i)),prior=sources.get(source.address);
   if(prior!=null&&source.identity().equals(prior.identity())&&source.profile.equals(prior.profile)&&source.origin.equals(prior.origin)&&source.authority.equals(prior.authority)&&source.name.equals(prior.name))source=prior;
   next.put(source.address,source);
  }
  sources.clear();sources.putAll(next);
 }
}
