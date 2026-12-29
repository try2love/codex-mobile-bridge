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
  until(()->prompt()!=null&&prompt().getWindow().getDecorView().hasWindowFocus()&&prompt().findViewById(android.R.id.button1).getWidth()>0,"dialog actions laid out");Thread.sleep(200);
  Throwable[] failure={null};runOnMainSync(()->{try{int y=-1,end=-1,index=0;String[] expected={"GitHub Releases ↗",app.L("更新"),app.L("跳过")};for(int id:new int[]{android.R.id.button2,android.R.id.button1,android.R.id.button3}){
   android.widget.Button button=prompt().findViewById(id);int[] point=new int[2];button.getLocationOnScreen(point);
   android.graphics.Rect visible=new android.graphics.Rect();
   boolean shown=button.getGlobalVisibleRect(visible);checks.put("action bounds "+id+": "+visible+" / "+button.getWidth()+"x"+button.getHeight());
   // Window transforms can round an otherwise visible edge by one physical pixel.
   check(shown&&visible.height()>=button.getHeight()-1&&visible.width()>=button.getWidth()-1,"action is fully visible with release notes");
   check(expected[index++].contentEquals(button.getText()),"action keeps its label");
   check(y<0||point[1]==y,"action centers share one row");check(end<0||point[0]>=end,"actions do not overlap");
   y=point[1];end=point[0]+button.getWidth();
   android.text.Layout layout=button.getLayout();check(layout!=null&&layout.getLineCount()==1,"button label has layout");
   for(int line=0;line<layout.getLineCount();line++)check(layout.getEllipsisCount(line)==0&&layout.getLineWidth(line)<=button.getWidth()-button.getCompoundPaddingLeft()-button.getCompoundPaddingRight()+1,"button label is not clipped");
   check(button.getWidth()>=app.dp(48)&&button.getHeight()>=app.dp(48),"action has 48dp touch target");}
  }catch(Throwable error){failure[0]=error;}});if(failure[0]!=null)throw new AssertionError("dialog action layout",failure[0]);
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
 private void longNotes()throws Exception{
  prefs.edit().clear().putString("language",args.getString("language","zh")).putBoolean("notificationPrompted",true).putBoolean("alerts",false).putBoolean("backgroundNotifications",false).commit();
  app=(MainActivity)startActivitySync(new Intent().setClassName(PACKAGE,MainActivity.class.getName()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
  until(()->app.hasWindowFocus(),"home has focus before long release notes");
  StringBuilder notes=new StringBuilder();for(int i=0;i<120;i++)notes.append("本次更新改进会话连接、消息展示和应用更新体验。保留电脑连接、账号和草稿。\n");
  MobileRelease release=new MobileRelease("2.2.4",notes.toString(),123,new String(new char[64]).replace('\0','a'));
  runOnMainSync(()->{
   android.content.res.Configuration configuration=new android.content.res.Configuration();
   configuration.fontScale=Float.parseFloat(args.getString("fontScale","1"));
   ContextThemeWrapper themed=new ContextThemeWrapper(app,0);themed.applyOverrideConfiguration(configuration);
   themed.setTheme(app.getResources().getIdentifier("SettingsTheme","style",PACKAGE));
   try{field("ui").set(app,new SettingsUi(themed));}catch(Exception error){throw new RuntimeException(error);}
   app.showAppUpdateRelease(release,null);
   int width=Integer.parseInt(args.getString("widthDp","0"));if(width>0)prompt().getWindow().setLayout(app.dp(width),-2);
  });
  String evidence="long-"+args.getString("language","zh")+"-"+args.getString("widthDp","default");
  until(()->prompt().getWindow().getDecorView().hasWindowFocus(),"release notes visible");Thread.sleep(250);
  shot(evidence);buttons();
  View action=prompt().findViewById(android.R.id.button1);
  check(action.getResources().getConfiguration().fontScale==Float.parseFloat(args.getString("fontScale","1")),"requested text scale is applied");
  int[] before=new int[2],after=new int[2];
  runOnMainSync(()->{
   action.getLocationOnScreen(before);
   java.util.ArrayList<View> matches=new java.util.ArrayList<>();
   prompt().getWindow().getDecorView().findViewsWithText(matches,"本次更新改进",View.FIND_VIEWS_WITH_TEXT);
   android.widget.ScrollView scroll=(android.widget.ScrollView)matches.get(0).getParent();
   if(!args.containsKey("widthDp")){
    int width=app.getWindow().getDecorView().getWidth();
    checks.put("notes width "+scroll.getWidth()+" / "+width);
    check(scroll.getWidth()>=Math.min(width-app.dp(36),app.dp(560))-1&&scroll.getWidth()<=app.dp(560)+1,"wide phone dialog and bounded tablet width");
   }
   scroll.scrollTo(0,scroll.getChildAt(0).getHeight());
   check(scroll.getScrollY()>0&&!scroll.canScrollVertically(1),"release notes scroll to the end");
   action.getLocationOnScreen(after);
  });
  check(java.util.Arrays.equals(before,after),"actions stay fixed while release notes scroll");
  buttons();
  click(AlertDialog.BUTTON_POSITIVE);until(()->visible(app.L("手机下载"))&&visible(app.L("电脑下载")),"long notes keep download choices reachable");shot(evidence+"-download-methods");back();
  runOnMainSync(()->app.finish());
 }
 private void settingsEntry()throws Exception{
  // Use an isolated process and intercept the release endpoint before opening settings.
  java.util.concurrent.atomic.AtomicInteger requests=new java.util.concurrent.atomic.AtomicInteger();
  java.net.URL.setURLStreamHandlerFactory(protocol->!"https".equals(protocol)?null:new java.net.URLStreamHandler(){
   @Override protected java.net.URLConnection openConnection(java.net.URL url)throws IOException{
    if(!MobileRelease.API.equals(url.toString()))throw new IOException("Unexpected test request");
    requests.incrementAndGet();
    return new java.net.HttpURLConnection(url){
     public void connect(){} public void disconnect(){} public boolean usingProxy(){return false;}
     public int getResponseCode(){return 200;}
     public InputStream getInputStream(){return new ByteArrayInputStream("[]".getBytes());}
    };
   }
  });
  prefs.edit().clear().putString("language","en").putBoolean("notificationPrompted",true).putBoolean("alerts",false)
    .putString("skip-mobile-update:preview","2.2.3-preview.5").commit();
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.5"));
  app=(MainActivity)startActivitySync(new Intent().setClassName(PACKAGE,MainActivity.class.getName()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
  until(()->app.hasWindowFocus(),"skipped update does not interrupt home");
  runOnMainSync(app::settings);
  SettingsPage settings=(SettingsPage)field("settingsPage").get(app);
  View root=settings.getWindow().getDecorView();
  until(root::hasWindowFocus,"settings has focus");Thread.sleep(350);
  java.util.ArrayList<View> rows=new java.util.ArrayList<>();
  runOnMainSync(()->{
   root.findViewsWithText(rows,"Check for updates",View.FIND_VIEWS_WITH_TEXT);
   check(rows.isEmpty(),"no duplicate update row");
   root.findViewsWithText(rows,"App updates",View.FIND_VIEWS_WITH_TEXT);
   check(rows.size()==1,"one update row");
   View row=rows.get(0);while(!row.isClickable())row=(View)row.getParent();
   rows.set(0,row);row.requestRectangleOnScreen(new android.graphics.Rect(0,0,row.getWidth(),row.getHeight()),true);
  });
  View entry=rows.get(0);shot("settings-entry");runOnMainSync(entry::performClick);
  until(()->prompt()!=null,"settings opens skipped cached release");buttons();shot("settings-cached");
  check(visible("2.2.3-preview.5")&&requests.get()==0,"cached release requires no network");
  runOnMainSync(()->{
   java.util.ArrayList<View> refresh=new java.util.ArrayList<>();
   prompt().getWindow().getDecorView().findViewsWithText(refresh,"Check for updates",View.FIND_VIEWS_WITH_CONTENT_DESCRIPTION);
   check(refresh.size()==1,"manual refresh available inside details");refresh.get(0).performClick();
  });
  until(()->prompt()==null&&requests.get()==1&&entry.isEnabled(),"manual refresh rechecks once");
  runOnMainSync(()->prefs.edit().remove(AppUpdateNotifications.AVAILABLE).commit());
  runOnMainSync(entry::performClick);
  until(()->requests.get()==2&&entry.isEnabled(),"missing cache performs a manual check");
  runOnMainSync(()->{settings.dismiss();app.finish();});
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
  prefs.edit().putString("language","zh").commit();runOnMainSync(()->app.showAppUpdate());buttons();shot("foreground-update-zh");back();prefs.edit().putString("language","en").commit();until(()->prompt()==null,"back dismisses reminder");
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.4"));waitForIdleSync();
  check(prompt()==null&&!AppUpdateNotifications.pending(context),"same version across gateways does not repeat");
  AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.5"));until(()->prompt()!=null,"newer version can notify");
  click(AlertDialog.BUTTON_NEUTRAL);until(()->prompt()==null,"skip closes prompt");
  check(prefs.getString("skip-mobile-update:preview","").equals("2.2.3-preview.5"),"skip persists per channel");
  runOnMainSync(()->app.showAppUpdate());until(()->prompt()!=null,"manual view can reopen skipped version");back();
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
  until(()->{
   android.service.notification.StatusBarNotification[] active=manager.getActiveNotifications();
   return active.length==1&&active[0].getNotification().extras.getString(Notification.EXTRA_TITLE,"").contains("2.2.3-preview.7");
  },"background receipt posts the expected version once");
  check(!AppUpdateNotifications.pending(context),"posted version is acknowledged");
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
  else if("settings".equals(phase))settingsEntry();
  else if("long".equals(phase))longNotes();
  else if("restart".equals(phase)){AppUpdateNotifications.receive(context,snapshot("2.2.3-preview.8"));check(!AppUpdateNotifications.pending(context)&&manager.getActiveNotifications().length==0,"process restart does not repeat shown version");}
  else if("denied".equals(phase)||"channel".equals(phase)){
   boolean channel="channel".equals(phase);
   if(channel){
    check(manager.areNotificationsEnabled(),"system permission restored");
    manager.createNotificationChannel(new NotificationChannel("app-updates","App updates",NotificationManager.IMPORTANCE_NONE));
    check(manager.getNotificationChannel("app-updates").getImportance()==NotificationManager.IMPORTANCE_NONE,"update channel disabled");
   }else check(!manager.areNotificationsEnabled(),"system permission denied");
   String version=channel?"2.2.3-preview.10":"2.2.3-preview.9";
   AppUpdateNotifications.receive(context,snapshot(version));
   check(AppUpdateNotifications.pending(context)&&manager.getActiveNotifications().length==0,"missed update stays pending");
   app=(MainActivity)startActivitySync(new Intent().setClassName(PACKAGE,MainActivity.class.getName()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
   until(()->prompt()!=null&&visible(version),"foreground catches up with the missed version");
   buttons();shot("catchup-"+phase);back();
   AppUpdateNotifications.receive(context,snapshot(version));waitForIdleSync();
   check(!AppUpdateNotifications.pending(context)&&prompt()==null,"foreground catch-up is displayed once");
   runOnMainSync(()->app.finish());
  }
  else throw new AssertionError("unknown phase");
  passed=true;result.putString("result","PASS "+phase);
 }catch(Throwable error){result.putString("failure",android.util.Log.getStackTraceString(error));try{shot("failure");}catch(Throwable ignored){}}
 finally{try{File out=new File(context.getExternalFilesDir(null),"update-tests");out.mkdirs();try(FileOutputStream stream=new FileOutputStream(new File(out,args.getString("evidence",args.getString("phase","normal"))+".json"))){stream.write(new JSONObject().put("passed",passed).put("checks",checks).put("failure",result.getString("failure","")).toString(2).getBytes("UTF-8"));}}catch(Throwable ignored){}}
 result.putInt("checks",checks.length());finish(passed?Activity.RESULT_OK:Activity.RESULT_CANCELED,result);
 }
}
