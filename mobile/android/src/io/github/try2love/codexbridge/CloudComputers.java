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
 private final List<android.view.View> cards=new ArrayList<>();
 private CloudServicePage page;
 private boolean directoryPending,directoryUnavailable,opening;
 private String directoryError;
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
   if(Arrays.asList("login","pair","logout","remove","forgetBinding").contains(cmd.optString("op")))CloudNotificationSources.invalidate();
   if(generation==current&&!app.isDestroyed())done.accept(value);
  },error->{if(generation==current&&!app.isDestroyed())failed.accept(app.L(error));});
 }
 void closeView(){CloudNative.call(app,command("close"),value->{},error->{});}
 void leave(){
  generation++;rows=null;cards.clear();directoryPending=false;
  if(opening){opening=false;closeView();}
  if(page!=null){page.dismiss();page=null;}
 }
 void show(LinearLayout parent){rows=parent;if(enabled())refresh();}
 boolean hideUnpaired(){return app.prefs.getBoolean("cloud-hide-unpaired",true);}
 void hideUnpaired(boolean hidden){app.prefs.edit().putBoolean("cloud-hide-unpaired",hidden).apply();if(lastDirectory!=null)render(lastDirectory);}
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
      render(lastDirectory);if(page!=null&&page.isShowing())page.refreshDirectory();break;
     }
    }
   })).show();
 }
 void refresh(){
  if(!enabled()||rows==null)return;
  refreshDirectory();
 }
 void refreshDirectory(){
  if(directoryPending)return;
  directoryPending=true;directoryError=null;
  if(lastDirectory!=null)render(lastDirectory);
  else if(rows!=null){TextView loading=app.text(app.L("正在读取云电脑…"),14);loading.setTextColor(app.homeMutedColor());cards.add(loading);app.addHomeComputer(loading,"");}
  if(page!=null&&page.isShowing())page.refreshDirectory();
  call(command("devices","name","Android Bridge"),v->{directoryPending=false;directoryUnavailable=false;render(v);if(page!=null&&page.isShowing())page.refreshDirectory();},
   error->{directoryPending=false;directoryUnavailable=true;directoryError=error;if(lastDirectory!=null)render(lastDirectory);else clearCards();if(rows!=null){TextView failure=app.text(error,14);cards.add(failure);app.addHomeComputer(failure,"");}if(page!=null&&page.isShowing())page.refreshDirectory();});
 }
 private void clearCards(){for(android.view.View card:cards)app.removeHomeComputer(card);cards.clear();}
 private void render(JSONObject value){
  lastDirectory=value;if(value.has("profiles"))profiles=value.optJSONArray("profiles");
  if(rows==null)return;
  clearCards();JSONArray devices=value.optJSONArray("devices");if(devices==null)return;
  for(int i=0;i<devices.length();i++){
   JSONObject device=devices.optJSONObject(i),gateway=device==null?null:device.optJSONObject("gateway");if(gateway==null)continue;
   if(hideUnpaired()&&!paired(device))continue;
   LinearLayout card=deviceCard(device,true);String archive=device.optString("archiveOrigin");
   cards.add(card);app.addHomeComputer(card,GatewayURL.cloudArchive(archive)?archive:"cloud:"+device.optString("profile")+":"+gateway.optString("id"));
  }
  if(cards.isEmpty()){TextView empty=app.text(app.L(hideUnpaired()?"暂无已配对的云电脑":"暂无云电脑"),14);empty.setTextColor(app.homeMutedColor());cards.add(empty);app.addHomeComputer(empty,"");}
  JSONArray errors=value.optJSONArray("errors");if(errors!=null)for(int i=0;i<errors.length();i++){TextView error=app.text(errors.optString(i),14);cards.add(error);app.addHomeComputer(error,"");}
  app.sortHomeComputers();app.renderComputerNotifications();
 }
 private boolean paired(JSONObject device){String status=device.optString("status");return ("active".equals(status)||"disabled".equals(status))&&GatewayURL.cloudArchive(device.optString("archiveOrigin"));}
 private LinearLayout deviceCard(JSONObject device,boolean home){
  JSONObject gateway=device.optJSONObject("gateway");
   String id=device.optString("binding_id"),profile=device.optString("profile"),name=device.optString("name"),status=device.optString("status");
   String archive=device.optString("archiveOrigin");
   boolean known=!directoryUnavailable&&gateway.has("online")&&!gateway.isNull("online"),online=known&&gateway.optBoolean("online"),active="active".equals(status),disabled="disabled".equals(status)||active&&!device.optBoolean("access_allowed",true),pending="pending".equals(status),paired=(active||"disabled".equals(status))&&GatewayURL.cloudArchive(archive);
   Runnable pairing=()->{
    if(pending&&!id.isEmpty())pairingCode(profile,id,name,device.optString("safety"));
    else requestPairing(profile,gateway.optString("id"),id,name);
   };
   LinearLayout card=app.card(),heading=app.column();heading.setOrientation(0);heading.setGravity(android.view.Gravity.CENTER_VERTICAL);heading.addView(app.computerTitle(name),new LinearLayout.LayoutParams(0,-2,1));
   if(home&&GatewayURL.cloudArchive(archive))heading.addView(app.computerNotifications(archive));app.add(heading,card,4);
   String kind="custom".equals(device.optString("sourceKind"))?device.optString("customOrigin").replaceFirst("^https://",""):app.L("官方云服务");
   String connectivity=app.L(directoryPending?"正在刷新":!known?"状态未知":online?"在线":"离线");
   String pairingState=app.L(disabled&&paired?"已配对 · 连接已关闭":paired?"已配对":pending?"待扫码配对":"revoked".equals(status)?"配对已撤销":"未配对");
   LinearLayout state=app.column();state.setOrientation(LinearLayout.HORIZONTAL);state.setGravity(android.view.Gravity.CENTER_VERTICAL);
   android.view.View dot=app.computerStatusDot(known&&!directoryPending,online);LinearLayout.LayoutParams dotSize=new LinearLayout.LayoutParams(app.dp(10),app.dp(10));dotSize.setMarginEnd(app.dp(7));state.addView(dot,dotSize);
   TextView stateLabel=app.text(connectivity+" · "+pairingState,13);stateLabel.setTextColor(app.homeMutedColor());state.addView(stateLabel);app.add(state,card,0);
   TextView source=app.text(kind+" · "+device.optString("sourceLogin"),13);source.setTextColor(app.homeMutedColor());app.add(source,card,8);
   if(pending&&!device.optString("safety").isEmpty())app.add(app.text(device.optString("safety"),13),card,4);
   if(device.has("proofError"))app.add(app.text(app.L(device.optString("proofError")),13),card,4);
   app.add(app.computerActions(()->rename(profile,gateway.optString("id"),name),home?"管理云服务":"管理",anchor->{
    PopupMenu menu=new PopupMenu(anchor.getContext(),anchor,android.view.Gravity.END);
    if(home)menu.getMenu().add(0,0,0,app.L("管理云服务"));
    menu.getMenu().add(0,1,1,app.L(paired?"重新配对":"扫码配对"));
    if(paired)menu.getMenu().add(0,2,2,app.L("移除这台电脑"));
    menu.setOnMenuItemClickListener(item->{if(item.getItemId()==0)showPage(profile);else if(item.getItemId()==2)forget(profile,gateway.optString("id"),id,name);else pairing.run();return true;});menu.show();
   }),card,0);
   card.setOnClickListener(t->{if(disabled&&paired)showPage(profile);else if(active&&paired)open(profile,id,name);else if(online)pairing.run();else app.message(app.L(known?"这台电脑当前离线，请上线后配对":"电脑状态未知，请刷新状态"));});card.setFocusable(true);card.setContentDescription(app.L(disabled&&paired?"管理云服务":"连接 ")+name+" · "+connectivity+" · "+pairingState);
   return card;
 }
 private void forget(String profile,String gateway,String binding,String name){
  new AlertDialog.Builder(app).setTitle(app.L("移除这台电脑？")).setMessage(name+"\n\n"+app.L("仅移除此手机上的配对和电脑条目，保留缓存与草稿。云账号和电脑端不受影响。"))
   .setNegativeButton(app.L("取消"),null).setPositiveButton(app.L("移除"),(d,w)->
    call(command("forgetBinding","profile",profile,"gateway",gateway,"binding",binding),v->{
     try{JSONObject route=new JSONObject(app.prefs.getString(LAST,"{}"));if(profile.equals(route.optString("profile"))&&binding.equals(route.optString("binding")))rememberHome();}catch(JSONException ignored){}
     if(lastDirectory!=null){
      JSONArray devices=lastDirectory.optJSONArray("devices");
      if(devices!=null)for(int i=0;i<devices.length();i++){
       JSONObject row=devices.optJSONObject(i);if(row!=null&&profile.equals(row.optString("profile"))&&binding.equals(row.optString("binding_id")))row.remove("archiveOrigin");
      }
      render(lastDirectory);
     }
     app.cloudBindingForgotten(profile,binding,v.optString("archiveOrigin"));
     if(page!=null&&page.isShowing())page.refreshDirectory();
    })).show();
 }
 void directory(LinearLayout target,String profile){
  if(lastDirectory!=null){fillDirectory(target,profile);return;}
  target.removeAllViews();app.add(app.text(directoryError==null?app.L("正在读取云电脑…"):directoryError,14),target,8);
  if(!directoryUnavailable)refreshDirectory();
 }
 private void fillDirectory(LinearLayout target,String profile){
  target.removeAllViews();JSONArray devices=lastDirectory.optJSONArray("devices");int count=0;
  if(devices!=null)for(int i=0;i<devices.length();i++){
   JSONObject device=devices.optJSONObject(i);if(device==null||device.optJSONObject("gateway")==null||profile!=null&&!profile.equals(device.optString("profile")))continue;
   app.add(deviceCard(device,false),target,12);count++;
  }
  if(count==0)app.add(app.text(app.L("暂无云电脑"),14),target,8);
 }
 private void requestPairing(String profile,String gateway,String previous,String name){
  String title=app.L(previous.isEmpty()?"配对云电脑":"重新配对");
  new AlertDialog.Builder(app).setTitle(title).setMessage(name+"\n"+app.L("在这台电脑显示云服务配对二维码，然后扫描完成配对。"))
   .setNegativeButton(app.L("取消"),null).setPositiveButton(app.L("继续"),(d,w)->{
    JSONObject cmd=command("requestPairing","profile",profile,"gateway",gateway,"name","Android Bridge");
    try{if(!previous.isEmpty())cmd.put("replacesBinding",previous);}catch(JSONException error){throw new AssertionError(error);}
    call(cmd,v->{
     lastDirectory=null;refresh();if(page!=null&&page.isShowing())page.refreshDirectory();String binding=v.optString("binding");if(binding.isEmpty())binding=v.optString("binding_id");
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
   lastDirectory=null;refresh();if(page!=null&&page.isShowing())page.refreshDirectory();
   app.message(app.L("扫码配对已提交，请刷新电脑状态。")+(v.optString("safety").isEmpty()?"":"\n"+v.optString("safety")));
  });
 }
 boolean restore(){
  String raw=app.prefs.getString(LAST,null);if(raw==null)return false;
  if("home".equals(raw)){app.home();return true;}
  try{JSONObject route=new JSONObject(raw);if(!enabled())throw new JSONException("signed out");open(route.getString("profile"),route.getString("binding"),route.getString("name"),null,null,null,false);}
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
  open(profile,binding,name,thread,host,null);
 }
 void open(String profile,String binding,String name,String thread,String host,String provider){
  open(profile,binding,name,thread,host,provider,true);
 }
 private void open(String profile,String binding,String name,String thread,String host,String provider,boolean userRequested){
  if(opening)return;
  boolean reuse=app.sameCloudView(profile,binding);
  leave();opening=true;if(!reuse)app.cloudProgress(name);app.requestConnection(userRequested);
  call(command("open","profile",profile,"binding",binding,"name","Android Bridge"),v->{
   opening=false;
   if(v.has("entry")){
    String resolved=v.isNull("name")?name:v.optString("name");JSONObject route=new JSONObject();
    try{route.put("profile",profile).put("binding",binding).put("name",resolved);}catch(JSONException error){throw new AssertionError(error);}
    app.prefs.edit().putString(LAST,route.toString()).apply();
    app.connectCloud(v.optString("entry"),resolved,profile,binding,v.optString("archiveOrigin"),v.optString("authority"),thread,host,provider);
   }else{app.home();lastDirectory=null;refresh();app.message("这台电脑尚未完成配对，请扫码配对后刷新电脑状态。");}
  },error->{opening=false;if(!reuse)app.home();app.message(error);});
 }
}
