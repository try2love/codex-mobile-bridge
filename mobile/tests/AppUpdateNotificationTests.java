package io.github.try2love.codexbridge;

import android.app.*;
import android.content.*;
import android.graphics.Bitmap;
import android.os.*;
import android.view.*;
import android.webkit.WebView;
import java.io.*;
import java.lang.reflect.Field;
import java.util.concurrent.*;
import java.util.function.BooleanSupplier;
import org.json.*;

/** Actual Android state, notification channel and Activity; isolated fixture package only. */
public final class AppUpdateNotificationTests extends Instrumentation {
 private Context context;private SharedPreferences prefs;private NotificationManager manager;
 private MainActivity app;private Bundle args;private final JSONArray checks=new JSONArray();
 private static final String PACKAGE="io.github.try2love.codexbridge.updatenotificationtest";
 @Override public void onCreate(Bundle arguments){super.onCreate(arguments);args=arguments;start();}
 private void check(boolean value,String name){if(!value)throw new AssertionError(name);checks.put(name);}
 private void until(BooleanSupplier condition,String name)throws Exception {long end=SystemClock.elapsedRealtime()+8000;while(!condition.getAsBoolean()&&SystemClock.elapsedRealtime()<end)Thread.sleep(80);check(condition.getAsBoolean(),name);}
 private JSONObject release(String version)throws Exception{return new JSONObject().put("version",version).put("notes","更新提醒验证\n保留登录状态和草稿。").put("size",123).put("sha256",new String(new char[64]).replace('\0','a')).put("prerelease",version.contains("-"));}
 private JSONObject snapshot(String version)throws Exception{return new JSONObject().put("schema",1).put("releases",new JSONArray().put(release(version)));}
 private Field field(String name)throws Exception{Field field=MainActivity.class.getDeclaredField(name);field.setAccessible(true);return field;}
 private AlertDialog prompt(){try{return (AlertDialog)field("appUpdatePrompt").get(app);}catch(Exception error){throw new RuntimeException(error);}}
 private void shot(String name)throws Exception{waitForIdleSync();Bitmap bitmap=getUiAutomation().takeScreenshot();File output=new File(context.getExternalFilesDir(null),"update-tests");output.mkdirs();try(FileOutputStream stream=new FileOutputStream(new File(output,name+".png"))){bitmap.compress(Bitmap.CompressFormat.PNG,100,stream);}bitmap.recycle();}
 private void back()throws Exception{AlertDialog current=prompt();if(current!=null)until(()->current.getWindow().getDecorView().hasWindowFocus(),"prompt owns back gesture");waitForIdleSync();Thread.sleep(200);sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);if(current!=null)until(()->!current.isShowing(),"prompt closed by back gesture");}
 private boolean visible(String text){android.view.accessibility.AccessibilityNodeInfo root=getUiAutomation().getRootInActiveWindow();return root!=null&&!root.findAccessibilityNodeInfosByText(text).isEmpty();}
 private void buttons()throws Exception{
  until(()->prompt()!=null&&prompt().getWindow().getDecorView().hasWindowFocus()&&prompt().findViewById(android.R.id.button1).getWidth()>0,"horizontal actions laid out");Thread.sleep(200);
  runOnMainSync(()->{int y=-1,end=-1;for(int id:new int[]{android.R.id.button2,android.R.id.button1,android.R.id.button3}){
   android.widget.Button button=prompt().findViewById(id);int[] point=new int[2];button.getLocationOnScreen(point);
   check(y<0||point[1]==y,"action centers share one row");check(end<0||point[0]>=end,"actions do not overlap");
   check(button.getPaint().measureText(button.getText().toString())<=button.getWidth()-button.getPaddingLeft()-button.getPaddingRight(),"button label is not clipped");
   check(button.getHeight()>=48*context.getResources().getDisplayMetrics().density,"action has 48dp touch target");y=point[1];end=point[0]+button.getWidth();}
  });
 }
 private void click(int which)throws Exception{AlertDialog dialog=prompt();until(()->dialog.getWindow().getDecorView().hasWindowFocus()&&dialog.findViewById(which==AlertDialog.BUTTON_POSITIVE?android.R.id.button1:which==AlertDialog.BUTTON_NEGATIVE?android.R.id.button2:android.R.id.button3).getWidth()>0&&dialog.findViewById(which==AlertDialog.BUTTON_POSITIVE?android.R.id.button1:which==AlertDialog.BUTTON_NEGATIVE?android.R.id.button2:android.R.id.button3).getHeight()>0,"dialog action laid out");Thread.sleep(200);int[] point=new int[2];runOnMainSync(()->{View button=dialog.findViewById(which==AlertDialog.BUTTON_POSITIVE?android.R.id.button1:which==AlertDialog.BUTTON_NEGATIVE?android.R.id.button2:android.R.id.button3);button.getLocationOnScreen(point);point[0]+=button.getWidth()/2;point[1]+=button.getHeight()/2;});long down=SystemClock.uptimeMillis();MotionEvent event=MotionEvent.obtain(down,down,MotionEvent.ACTION_DOWN,point[0],point[1],0);sendPointerSync(event);event.recycle();event=MotionEvent.obtain(down,SystemClock.uptimeMillis(),MotionEvent.ACTION_UP,point[0],point[1],0);sendPointerSync(event);event.recycle();waitForIdleSync();}
 private void selection()throws Exception{
  JSONObject both=new JSONObject().put("schema",1).put("releases",new JSONArray().put(release("2.2.4-preview.1")).put(release("2.2.3")));
  check(AppUpdateNotice.select(both,"2.2.2").version.equals("2.2.3"),"stable excludes previews");
  check(AppUpdateNotice.select(both,"2.2.3-preview.3").version.equals("2.2.4-preview.1"),"preview chooses latest applicable release");
  check(AppUpdateNotice.select(both,"2.3.0")==null,"newer installation receives nothing");
  for(String key:new String[]{"version","size","sha256","notes"}){JSONObject row=release("2.2.4");row.put(key,key.equals("size")?true:JSONObject.NULL);check(AppUpdateNotice.decode(row)==null,"reject malformed "+key);}
  check(AppUpdateNotice.select(new JSONObject().put("schema",2).put("releases",both.getJSONArray("releases")),"2.0.0")==null,"reject unknown protocol");
  JSONObject extra=snapshot("2.2.4");extra.getJSONArray("releases").put(release("2.2.5")).put(release("2.2.6"));
  check(AppUpdateNotice.select(extra,"2.0.0")==null,"reject oversized candidate set");
  JSONObject url=release("2.2.4").put("download","https://attacker.invalid/update.apk");
  check(AppUpdateNotice.decode(url).download.startsWith(MobileRelease.REPO+"/releases/"),"download URL derived from official repository");
  check(MobileIdentity.userAgent(context).contains("BridgeMobile/2.2.3-preview.3-Android")&&MobileIdentity.userAgent(context).contains("BridgeBuild/122"),"native identity reports actual package version and build");
 }
 private void normal()throws Exception{
  // This package is dedicated to this test. Never clear the user's Test preferences.
  prefs.edit().clear().putString("language","en").putBoolean("notificationPrompted",true).putBoolean("alerts",false).putBoolean("backgroundNotifications",false)
      .putString("fixture-binding","bound-device").putString("fixture-draft","保留草稿").putLong("fixture-unread",7).commit();
  manager.cancelAll();selection();
  app=(MainActivity)startActivitySync(new Intent().setClassName(PACKAGE,MainActivity.class.getName()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
  until(()->app.hasWindowFocus(),"home has focus");
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.4"));
  until(()->prompt()!=null&&prompt().isShowing(),"first available update appears on home");buttons();shot("foreground-update");
  click(AlertDialog.BUTTON_POSITIVE);until(()->visible("Download on phone")&&visible("Download on computer"),"Update opens existing phone/computer download chooser");shot("download-methods");back();until(()->app.hasWindowFocus(),"download chooser closes without downloading");
  prefs.edit().putString("language","zh").commit();runOnMainSync(()->app.showAppUpdate(null));buttons();shot("foreground-update-zh");back();prefs.edit().putString("language","en").commit();until(()->prompt()==null,"back dismisses reminder");
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.4"));waitForIdleSync();
  check(prompt()==null&&!AppUpdateNotifications.pending(context),"same version across gateways does not repeat");
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.5"));until(()->prompt()!=null,"newer version can notify");
  click(AlertDialog.BUTTON_NEUTRAL);until(()->prompt()==null,"skip closes prompt");
  check(prefs.getString("skip-mobile-update:preview","").equals("2.2.3-preview.5"),"skip persists per channel");
  runOnMainSync(()->app.showAppUpdate(null));until(()->prompt()!=null,"manual view can reopen skipped version");back();
  until(()->app.hasWindowFocus(),"home restored");
  // A real local WebView represents an active chat; no gateway or Agent is contacted.
  WebView[] chat={null};runOnMainSync(()->{try{chat[0]=new WebView(app);chat[0].loadData("<textarea>保留草稿</textarea>","text/html","UTF-8");field("web").set(app,chat[0]);}catch(Exception error){throw new RuntimeException(error);}});
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.6"));
  until(()->manager.getActiveNotifications().length==1,"in-chat update uses system notification");
  check(prompt()==null,"update never interrupts chat with a modal");
  android.service.notification.StatusBarNotification notice=manager.getActiveNotifications()[0];
  check("app-updates".equals(notice.getNotification().getChannelId()),"update has its own channel");
  check(!manager.getNotificationChannel("app-updates").canShowBadge(),"update does not add launcher badge");
  notice.getNotification().contentIntent.send();
  until(()->prompt()!=null,"notification opens release details");
  check(field("web").get(app)==chat[0],"opening details keeps the active WebView");back();
  runOnMainSync(()->{try{field("web").set(app,null);chat[0].destroy();app.settings();}catch(Exception error){throw new RuntimeException(error);}});
  until(()->{android.view.accessibility.AccessibilityNodeInfo window=getUiAutomation().getRootInActiveWindow();return window!=null&&!window.findAccessibilityNodeInfosByText("Update alerts").isEmpty();},"settings exposes update reminder toggle");
  Thread.sleep(400);shot("settings-update");
  runOnMainSync(()->{try{((SettingsPage)field("settingsPage").get(app)).dismiss();app.finish();}catch(Exception error){throw new RuntimeException(error);}});
  until(()->!MonitorService.visible,"activity moves to background");
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.7"));
  check(manager.getActiveNotifications().length==1&&!AppUpdateNotifications.pending(context),"background receipt posts once");
  AppUpdateNotifications.clear(context);until(()->manager.getActiveNotifications().length==0,"notification cancellation completes");AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.7"));
  check(manager.getActiveNotifications().length==0,"dismissed notification stays dismissed");
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.4"));
  check(AppUpdateNotifications.available(context).version.equals("2.2.3-preview.7"),"older gateway cannot replace latest candidate");
  prefs.edit().putBoolean(AppUpdateNotifications.ENABLED,false).commit();
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.8"));
  check(manager.getActiveNotifications().length==0&&!AppUpdateNotifications.pending(context),"disabled reminders remain quiet");
  prefs.edit().putBoolean(AppUpdateNotifications.ENABLED,true).commit();
  check(AppUpdateNotifications.pending(context),"re-enabling permits the latest missed update");
  AppUpdateNotifications.notifyPending(context);AppUpdateNotifications.clear(context);until(()->manager.getActiveNotifications().length==0,"final notification dismissed");
  check(prefs.getString("fixture-binding","").equals("bound-device")&&prefs.getString("fixture-draft","").equals("保留草稿")&&prefs.getLong("fixture-unread",0)==7,"bindings drafts and unread untouched");
 }
 @Override public void onStart(){Bundle result=new Bundle();boolean passed=false;try{
  context=getTargetContext();check(PACKAGE.equals(context.getPackageName()),"isolated package boundary");prefs=context.getSharedPreferences("bridge",0);manager=(NotificationManager)context.getSystemService(Context.NOTIFICATION_SERVICE);
  String phase=args.getString("phase","normal");
  if("normal".equals(phase))normal();
  else if("restart".equals(phase)){AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.8"));check(!AppUpdateNotifications.pending(context)&&manager.getActiveNotifications().length==0,"process restart does not repeat shown version");}
  else if("denied".equals(phase)){check(!manager.areNotificationsEnabled(),"system permission denied");AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.9"));check(AppUpdateNotifications.pending(context)&&manager.getActiveNotifications().length==0,"denied notification stays pending for foreground catch-up");
   app=(MainActivity)startActivitySync(new Intent().setClassName(PACKAGE,MainActivity.class.getName()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));until(()->prompt()!=null,"foreground catches up despite denied system permission");back();runOnMainSync(()->app.finish());}
  else if("channel".equals(phase)){manager.createNotificationChannel(new NotificationChannel("app-updates","App updates",NotificationManager.IMPORTANCE_NONE));check(manager.getNotificationChannel("app-updates").getImportance()==NotificationManager.IMPORTANCE_NONE,"update channel disabled");AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.10"));check(manager.getActiveNotifications().length==0&&AppUpdateNotifications.pending(context),"disabled channel retains foreground catch-up");}
  else throw new AssertionError("unknown phase");
  passed=true;result.putString("result","PASS "+phase);
 }catch(Throwable error){result.putString("failure",android.util.Log.getStackTraceString(error));try{shot("failure");}catch(Throwable ignored){}}
 finally{try{File out=new File(context.getExternalFilesDir(null),"update-tests");out.mkdirs();try(FileOutputStream stream=new FileOutputStream(new File(out,args.getString("phase","normal")+".json"))){stream.write(new JSONObject().put("passed",passed).put("checks",checks).put("failure",result.getString("failure","")).toString(2).getBytes("UTF-8"));}}catch(Throwable ignored){}}
 result.putInt("checks",checks.length());finish(passed?Activity.RESULT_OK:Activity.RESULT_CANCELED,result);
 }
}
