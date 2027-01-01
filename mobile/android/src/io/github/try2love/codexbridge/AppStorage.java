package io.github.try2love.codexbridge;

import android.app.Dialog;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.system.StructStat;
import android.widget.LinearLayout;
import java.io.File;

/** On-demand snapshot of allocated bytes. Never open accounts, databases or WebView files. */
final class AppStorage {
 private enum Part {
  ARCHIVE("离线数据库"), JOURNAL("数据库日志"), WEB("网页数据"), SETTINGS("云服务与显示设置"),
  VOICES("朗读音色包"), UPDATE("更新文件"), OTHER("其他数据"), WEB_CACHE("网页缓存"), DOWNLOAD("临时下载"),
  CODE("代码缓存"), OTHER_CACHE("其他缓存");
  final String label;
  Part(String label){this.label=label;}
 }
 private final long[] bytes=new long[Part.values().length];

 static void show(MainActivity owner,SettingsUi ui){
  LinearLayout content=ui.column();
  content.addView(ui.text("正在统计…",14,ui.muted));
  Dialog page=owner.panel(owner.L("存储空间"),content);
  measure(owner,ui,page,content);
 }
 private static void measure(MainActivity owner,SettingsUi ui,Dialog page,LinearLayout content){
  if(!page.isShowing()||owner.isDestroyed()||owner.isFinishing())return;
  File root=owner.getDataDir();
  Thread worker=new Thread(()->{
   android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_BACKGROUND);
   AppStorage usage=new AppStorage();
   usage.count(root,null,0);
   if(Thread.currentThread().isInterrupted())return;
   owner.runOnUiThread(()->{
    if(!page.isShowing()||owner.isDestroyed()||owner.isFinishing())return;
    content.removeAllViews();
    usage.section(ui,content,"本机数据",Part.ARCHIVE,Part.JOURNAL,Part.WEB,Part.SETTINGS,Part.VOICES,Part.UPDATE,Part.OTHER);
    LinearLayout cache=usage.section(ui,content,"缓存",Part.WEB_CACHE,Part.DOWNLOAD,Part.CODE,Part.OTHER_CACHE);
    if(usage.bytes[Part.WEB_CACHE.ordinal()]>0){
     ui.action(cache,"清理网页缓存","",()->new android.app.AlertDialog.Builder(ui.context)
       .setTitle(owner.L("清理网页缓存")).setMessage(owner.L("下次打开网页时可能需要重新下载资源。保留登录、草稿和离线记录。"))
       .setNegativeButton(owner.L("取消"),null).setPositiveButton(owner.L("清理"),(dialog,which)->{
        if(!page.isShowing())return;
        try{owner.clearWebCache();}
        catch(RuntimeException error){android.widget.Toast.makeText(owner,owner.L("无法清理网页缓存"),android.widget.Toast.LENGTH_SHORT).show();return;}
        content.removeAllViews();content.addView(ui.text("正在统计…",14,ui.muted));
        content.postDelayed(()->measure(owner,ui,page,content),500);
       }).show());
    }
   });
  },"bridge-storage");
  page.setOnDismissListener(dialog->worker.interrupt());
  worker.start();
 }
 private LinearLayout section(SettingsUi ui,LinearLayout content,String title,Part... parts){
  LinearLayout list=ui.section(content,title);
  long total=0;
  for(Part part:parts){
   long size=bytes[part.ordinal()];
   if(size>0)row(ui,list,part.label,size);
   total+=size;
  }
  row(ui,list,"合计",total);
  return list;
 }
 private void row(SettingsUi ui,LinearLayout list,String name,long size){
  LinearLayout row=ui.row(name,"");
  ui.value(row,OfflineArchive.storageSize(size));ui.append(list,row);
 }

 // Classify only the top two levels. Nested files inherit their directory's category.
 private static Part classify(String parent,String name){
  if("cache".equals(parent)){
   if(name.equals("WebView"))return Part.WEB_CACHE;
   if(name.equals("opened-downloads")||name.startsWith("bridge-download-"))return Part.DOWNLOAD;
   return Part.OTHER_CACHE;
  }
  if("no_backup".equals(parent)){
   if(name.equals("voice-v1"))return Part.VOICES;
   if(name.equals("offline-archive.db"))return Part.ARCHIVE;
   if(name.startsWith("offline-archive.db-"))return Part.JOURNAL;
   if(name.equals("display-cache")||name.startsWith("cloud-"))return Part.SETTINGS;
  }
  if("files".equals(parent)&&name.equals("pending-update"))return Part.UPDATE;
  if(parent==null){
   if(name.equals("app_webview"))return Part.WEB;
   if(name.equals("code_cache"))return Part.CODE;
   if(name.equals("cache")||name.equals("no_backup")||name.equals("files"))return null;
  }
  return Part.OTHER;
 }
 private void count(File file,Part part,int depth){
  StructStat stat;
  try{stat=Os.lstat(file.getPath());}
  catch(ErrnoException removed){return;}
  if(OsConstants.S_ISREG(stat.st_mode)){
   if(part!=null)bytes[part.ordinal()]+=stat.st_blocks*512L;
  }else if(OsConstants.S_ISDIR(stat.st_mode)){
   File[] children=file.listFiles();
   if(children==null)return;
   for(File child:children){
    if(Thread.currentThread().isInterrupted())return;
    count(child,part!=null?part:classify(depth==0?null:file.getName(),child.getName()),depth+1);
   }
  }
 }
}
