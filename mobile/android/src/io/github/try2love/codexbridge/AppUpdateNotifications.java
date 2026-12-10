package io.github.try2love.codexbridge;

import android.app.*;
import android.content.*;
import org.json.*;

/** Device-wide update state shared by every authenticated direct/cloud inbox. */
final class AppUpdateNotifications {
 static final String AVAILABLE="available-app-update",ENABLED="appUpdateNotifications";
 static final String ACTION="io.github.try2love.codexbridge.APP_UPDATE";
 private static final String CHANNEL="app-updates",TAG="app-update";
 private static SharedPreferences prefs(Context context){return context.getSharedPreferences("bridge",0);}
 static String current(Context context){try{return context.getPackageManager().getPackageInfo(context.getPackageName(),0).versionName;}catch(Exception unavailable){return "0.0.0";}}
 static synchronized MobileRelease available(Context context){
  try{
   MobileRelease release=AppUpdateNotice.decode(new JSONObject(prefs(context).getString(AVAILABLE,"{}")));
   return release!=null&&MobileRelease.eligible(current(context),"v"+release.version,false,release.version.contains("-"),MobileRelease.asset(release.version),release.download)?release:null;
  }catch(Exception invalid){return null;}
 }
 static synchronized void receive(Context context,JSONObject snapshot){
  MobileRelease incoming=AppUpdateNotice.select(snapshot,current(context));if(incoming==null)return;
  MobileRelease previous=available(context);
  if(previous!=null&&MobileRelease.compare(previous.version,incoming.version)>0)return;
  try{
   String encoded=AppUpdateNotice.encode(incoming).toString();
   if(!encoded.equals(prefs(context).getString(AVAILABLE,""))&&!prefs(context).edit().putString(AVAILABLE,encoded).commit())return;
   if(!MonitorService.visible)notifyPending(context);
  }catch(JSONException ignored){/* An invalid release never breaks task notifications. */}
 }
 static synchronized boolean pending(Context context){
  SharedPreferences prefs=prefs(context);String current=current(context),channel=MobileRelease.channel(current);
  return prefs.getBoolean(ENABLED,true)&&AppUpdateNotice.pending(available(context),current,
      prefs.getString("shown-app-update:"+channel,""),prefs.getString("skip-mobile-update:"+channel,""));
 }
 static synchronized boolean shown(Context context,MobileRelease release){
  return prefs(context).edit().putString("shown-app-update:"+MobileRelease.channel(current(context)),release.version).commit();
 }
 static synchronized void skip(Context context,MobileRelease release){
  prefs(context).edit().putString("skip-mobile-update:"+MobileRelease.channel(current(context)),release.version).apply();
  clear(context);
 }
 static void clear(Context context){((NotificationManager)context.getSystemService(Context.NOTIFICATION_SERVICE)).cancel(TAG,1);}
 static synchronized void notifyPending(Context context){
  if(!pending(context))return;
  NotificationManager manager=(NotificationManager)context.getSystemService(Context.NOTIFICATION_SERVICE);
  if(!manager.areNotificationsEnabled())return;
  NotificationChannel channel=manager.getNotificationChannel(CHANNEL);
  if(channel==null){channel=new NotificationChannel(CHANNEL,MobileStrings.text(context,"应用更新"),NotificationManager.IMPORTANCE_DEFAULT);channel.setShowBadge(false);manager.createNotificationChannel(channel);}
  if(channel.getImportance()==NotificationManager.IMPORTANCE_NONE)return;
  MobileRelease release=available(context);if(release==null)return;
  Intent intent=new Intent(context,MainActivity.class).setAction(ACTION).setFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP|Intent.FLAG_ACTIVITY_SINGLE_TOP);
  PendingIntent open=PendingIntent.getActivity(context,17022,intent,PendingIntent.FLAG_UPDATE_CURRENT|PendingIntent.FLAG_IMMUTABLE);
  Notification value=new Notification.Builder(context,CHANNEL)
      .setSmallIcon(context.getResources().getIdentifier("ic_notification","drawable",context.getPackageName()))
      .setContentTitle(MobileStrings.text(context,"发现新版本")+" "+release.version)
      .setContentText(MobileStrings.text(context,"查看更新"))
      .setContentIntent(open).setAutoCancel(true).setOnlyAlertOnce(true).build();
  try{manager.notify(TAG,1,value);shown(context,release);}catch(SecurityException denied){/* Keep it pending for the next foreground entry. */}
 }
}
