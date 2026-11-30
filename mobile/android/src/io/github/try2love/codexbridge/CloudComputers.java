package io.github.try2love.codexbridge;

import android.app.AlertDialog;
import android.widget.*;
import java.util.*;
import java.util.function.Consumer;
import org.json.*;

/** Cloud configuration is independent of direct connections and loaded only on explicit use. */
final class CloudComputers {
 private static final String LAST="last-cloud-view";
 private final MainActivity app;
 private LinearLayout rows;
 private JSONObject lastDirectory;
 private JSONArray profiles;
 private CloudServicePage page;
 private boolean directoryPending,opening;
 private int generation;
 CloudComputers(MainActivity app){this.app=app;}
 boolean enabled(){return app.prefs.getBoolean("cloud-account-enabled",false);}
 JSONObject command(String op,String... kv){
  JSONObject value=new JSONObject();
  try{value.put("op",op);for(int i=0;i<kv.length;i+=2)value.put(kv[i],kv[i+1]);}
  catch(JSONException invalid){throw new IllegalArgumentException(invalid);}
  return value;
 }
 private void call(JSONObject cmd,Consumer<JSONObject> done){call(cmd,done,app::message);}
 private void call(JSONObject cmd,Consumer<JSONObject> done,Consumer<String> failed){
  int current=generation;
  CloudNative.call(app,cmd,value->{
   if(Arrays.asList("login","pair","logout","remove").contains(cmd.optString("op")))CloudNotificationSources.invalidate();
   if(generation==current&&!app.isDestroyed())done.accept(value);
  },error->{if(generation==current&&!app.isDestroyed())failed.accept(app.L(error));});
 }
 void closeView(){CloudNative.call(app,command("close"),value->{},error->{});}
 void leave(){
  generation++;rows=null;directoryPending=false;
  if(opening){opening=false;closeView();}
  if(page!=null){page.dismiss();page=null;}
 }
 void show(LinearLayout parent){rows=app.column();app.add(rows,parent,0);if(enabled())refresh();}
 String profileTitle(JSONObject p){
  String kind="custom".equals(p.optString("serverType"))?p.optString("customOrigin").replaceFirst("^https://",""):app.L("官方云服务");
  return kind+" · "+p.optString("login");
 }
 private void showPage(String selected){
  if(page!=null)page.dismiss();
  CloudServicePage next=new CloudServicePage(app,this);page=next;
  next.list(profiles);next.show();
  if(profiles!=null&&selected!=null)next.update(profiles,selected);
  if(profiles!=null)return;
  call(command("profiles"),v->{
   profiles=v.optJSONArray("profiles");
   if(profiles!=null){
    app.prefs.edit().putBoolean("cloud-account-enabled",profiles.length()>0).apply();
    if(page==next&&next.isShowing()){if(profiles.length()==0){next.list(profiles);next.edit(null);}else next.update(profiles,selected);}
   }
  });
 }
 void account(){showPage(null);}
 void login(JSONObject cmd,Runnable finished){
  call(cmd,v->{
   String old=cmd.optString("replaceProfile");
   if(!old.isEmpty()){forgetRoute(old);app.cloudProfileSignedOut(old);}
   lastDirectory=null;profiles=null;
   app.prefs.edit().putBoolean("cloud-account-enabled",true).apply();
   finished.run();if(page!=null){page.dismiss();page=null;}
   app.cloudAccountsChanged(old,v.optString("profile"));
   if(!v.optBoolean("remoteConfirmed",true))app.message("本机配置已更新，远端退出暂未确认。");
  },error->{finished.run();app.message(error);});
 }
 void confirm(JSONObject p,boolean remove){
  JSONArray devices=p.optJSONArray("computers");StringBuilder affected=new StringBuilder(profileTitle(p)).append("\n");
  affected.append(app.L(remove?"从本机清除此配置、设备别名、配对密钥和云页面草稿。":"退出此账号下所有电脑，保留配置和设备别名。"));
  if(devices!=null)for(int i=0;i<devices.length();i++)affected.append("\n").append(devices.optString(i));
  String title=app.L(remove?"删除云服务配置":"退出云账号");
  new AlertDialog.Builder(app).setTitle(title).setMessage(affected.toString()).setNegativeButton(app.L("取消"),null)
   .setPositiveButton(title,(d,w)->{
    String profile=p.optString("id");app.closeCloudProfile(profile);
    call(command(remove?"remove":"logout","profile",profile),v->{
     lastDirectory=null;profiles=v.optJSONArray("profiles");forgetRoute(profile);
     app.prefs.edit().putBoolean("cloud-account-enabled",profiles!=null&&profiles.length()>0).apply();
     app.cloudProfileSignedOut(profile);if(page!=null){page.dismiss();page=null;}app.cloudAccountsChanged(profile);
     if(!v.optBoolean("remoteConfirmed"))app.message("本机配置已更新，远端退出暂未确认。");
    });
   }).show();
 }
 private void rename(String profile,String gateway,String name){
  EditText entry=new EditText(app);entry.setText(name);entry.setSingleLine(true);entry.selectAll();
  new AlertDialog.Builder(app).setTitle(app.L("重命名")).setView(entry).setNegativeButton(app.L("取消"),null)
   .setPositiveButton(app.L("保存"),(d,w)->call(command("rename","profile",profile,"gateway",gateway,"name",entry.getText().toString()),v->{
    if(lastDirectory==null)return;
    JSONArray devices=lastDirectory.optJSONArray("devices");if(devices==null)return;
    for(int i=0;i<devices.length();i++){
     JSONObject row=devices.optJSONObject(i),computer=row==null?null:row.optJSONObject("gateway");
     if(row!=null&&computer!=null&&profile.equals(row.optString("profile"))&&gateway.equals(computer.optString("id"))){
      try{row.put("name",v.getString("name"));}catch(JSONException error){throw new AssertionError(error);}
      render(lastDirectory);break;
     }
    }
   })).show();
 }
 void refresh(){
  if(!enabled()||rows==null)return;
  if(lastDirectory!=null)render(lastDirectory);
  if(directoryPending)return;
  directoryPending=true;
  call(command("devices","name","Android Bridge"),v->{directoryPending=false;render(v);},
   error->{directoryPending=false;if(rows!=null)app.add(app.text(error,14),rows,4);});
 }
 private void render(JSONObject value){
  if(rows==null)return;
  lastDirectory=value;if(value.has("profiles"))profiles=value.optJSONArray("profiles");
  rows.removeAllViews();JSONArray devices=value.optJSONArray("devices");if(devices==null)return;
  for(int i=0;i<devices.length();i++){
   JSONObject device=devices.optJSONObject(i),gateway=device==null?null:device.optJSONObject("gateway");if(gateway==null)continue;
   String id=device.optString("binding_id"),profile=device.optString("profile"),name=device.optString("name"),status=device.optString("status");
   boolean online=gateway.optBoolean("online"),active="active".equals(status),pending="pending".equals(status);
   Runnable pairing=()->{
    if(pending&&!id.isEmpty())pairingCode(profile,id,name,device.optString("safety"));
    else requestPairing(profile,gateway.optString("id"),id,name);
   };
   LinearLayout card=app.card(),heading=app.column();heading.setOrientation(0);heading.setGravity(android.view.Gravity.CENTER_VERTICAL);heading.addView(app.computerTitle(name),new LinearLayout.LayoutParams(0,-2,1));heading.addView(app.computerMore(name,new String[]{"重命名","管理云服务",active?"重新配对":"扫码配对"},new Runnable[]{()->rename(profile,gateway.optString("id"),name),()->showPage(profile),pairing}),new LinearLayout.LayoutParams(app.dp(48),app.dp(48)));app.add(heading,card,4);
   String archive=device.optString("archiveOrigin");if(!archive.isEmpty())app.add(app.computerNotifications(archive),card,4);
   String kind="custom".equals(device.optString("sourceKind"))?device.optString("customOrigin").replaceFirst("^https://",""):app.L("官方云服务");
   String state=app.L(online?"在线":"离线")+" · "+app.L(active?"已配对":pending?"待扫码配对":"未配对");
   TextView stateLabel=app.text(state,13);stateLabel.setTextColor(app.homeMutedColor());app.add(stateLabel,card,0);
   TextView source=app.text(kind+" · "+device.optString("sourceLogin"),13);source.setTextColor(app.homeMutedColor());app.add(source,card,8);
   if(pending&&!device.optString("safety").isEmpty())app.add(app.text(device.optString("safety"),13),card,4);
   if(device.has("proofError"))app.add(app.text(app.L(device.optString("proofError")),13),card,4);
   Button connect=app.button(app.L(active?"连接":"扫码配对"),active?()->open(profile,id,name):pairing);connect.setEnabled(online);connect.setAlpha(online?1f:.5f);app.add(connect,card,0);
   if(online){card.setOnClickListener(t->{if(active)open(profile,id,name);else pairing.run();});card.setContentDescription(app.L("连接 ")+name);}
   app.add(card,rows,12);
  }
  JSONArray errors=value.optJSONArray("errors");if(errors!=null)for(int i=0;i<errors.length();i++)app.add(app.text(errors.optString(i),14),rows,4);
 }
 private void requestPairing(String profile,String gateway,String previous,String name){
  String title=app.L(previous.isEmpty()?"配对云电脑":"重新配对");
  new AlertDialog.Builder(app).setTitle(title).setMessage(name+"\n"+app.L("在这台电脑显示云服务配对二维码，然后扫描完成配对。"))
   .setNegativeButton(app.L("取消"),null).setPositiveButton(app.L("继续"),(d,w)->{
    JSONObject cmd=command("requestPairing","profile",profile,"gateway",gateway,"name","Android Bridge");
    try{if(!previous.isEmpty())cmd.put("replacesBinding",previous);}catch(JSONException error){throw new AssertionError(error);}
    call(cmd,v->{
     lastDirectory=null;refresh();String binding=v.optString("binding");if(binding.isEmpty())binding=v.optString("binding_id");
     if(!binding.isEmpty())pairingCode(profile,binding,name,v.optString("safety"));
     else app.message("配对请求已提交，请刷新电脑状态。");
    },error->app.message(error+"\n"+app.L("配对请求结果未知时，请刷新电脑列表后查看。")));
   }).show();
 }
 private void pairingCode(String profile,String binding,String name,String safety){
  new AlertDialog.Builder(app).setTitle(app.L("扫码配对")+" · "+name)
   .setMessage(app.L("扫描这台电脑显示的云服务配对二维码。")+(safety.isEmpty()?"":"\n"+safety))
   .setNegativeButton(app.L("取消"),null)
   .setPositiveButton(app.L("扫码配对"),(d,w)->{int ticket=generation;app.scanCloud(code->{if(ticket==generation)pair(profile,binding,name,code);});})
   .setNeutralButton(app.L("粘贴配对码"),(d,w)->{
    EditText field=new EditText(app);field.setSingleLine(true);field.setInputType(17);
    new AlertDialog.Builder(app).setTitle(app.L("粘贴配对码")).setView(field).setNegativeButton(app.L("取消"),null)
     .setPositiveButton(app.L("继续"),(dialog,which)->pair(profile,binding,name,field.getText().toString())).show();
   }).show();
 }
 private void pair(String profile,String binding,String name,String code){
  call(command("pair","profile",profile,"binding",binding,"name","Android Bridge","code",code),v->{
   lastDirectory=null;refresh();
   app.message(app.L("扫码配对已提交，请刷新电脑状态。")+(v.optString("safety").isEmpty()?"":"\n"+v.optString("safety")));
  });
 }
 boolean restore(){
  String raw=app.prefs.getString(LAST,null);if(raw==null)return false;
  if("home".equals(raw)){app.home();return true;}
  try{JSONObject route=new JSONObject(raw);if(!enabled())throw new JSONException("signed out");open(route.getString("profile"),route.getString("binding"),route.getString("name"));}
  catch(JSONException invalid){forgetRoute(null);app.home();app.message("上次使用的云配置不可用");}
  return true;
 }
 void forgetRoute(String profile){
  if(profile!=null)try{if(!profile.equals(new JSONObject(app.prefs.getString(LAST,"{}")).optString("profile")))return;}catch(JSONException ignored){}
  rememberHome();
 }
 void rememberHome(){app.prefs.edit().putString(LAST,"home").apply();}
 void selectDirect(){app.prefs.edit().remove(LAST).apply();}
 boolean isOpening(){return opening;}
 private void open(String profile,String binding,String name){
  open(profile,binding,name,null,null);
 }
 void open(String profile,String binding,String name,String thread,String host){
  if(opening)return;
  leave();opening=true;app.cloudProgress(name);
  call(command("open","profile",profile,"binding",binding,"name","Android Bridge"),v->{
   opening=false;
   if(v.has("entry")){
    String resolved=v.isNull("name")?name:v.optString("name");JSONObject route=new JSONObject();
    try{route.put("profile",profile).put("binding",binding).put("name",resolved);}catch(JSONException error){throw new AssertionError(error);}
    app.prefs.edit().putString(LAST,route.toString()).apply();
    app.connectCloud(v.optString("entry"),resolved,profile,v.optString("archiveOrigin"),v.optString("authority"));
    if(thread!=null&&!thread.isEmpty())app.cloudNotificationChat(thread,host);
   }else{app.home();lastDirectory=null;refresh();app.message("这台电脑尚未完成配对，请扫码配对后刷新电脑状态。");}
  },error->{opening=false;app.home();app.message(error);});
 }
}
