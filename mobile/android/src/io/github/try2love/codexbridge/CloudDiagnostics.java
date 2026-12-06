package io.github.try2love.codexbridge;

import android.content.*;
import android.os.PowerManager;
import android.os.SystemClock;
import org.json.*;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.*;

/** Test-only phase timings; never records addresses, account identities or message bodies. */
final class CloudDiagnostics {
 static volatile boolean enabled;
 private static PowerManager power;
 private static final ArrayDeque<JSONObject> rows=new ArrayDeque<>(),notices=new ArrayDeque<>();
 static void initialize(Context context){
  enabled=context.getPackageName().endsWith(".reviewtest");
  if(enabled)power=(PowerManager)context.getSystemService(Context.POWER_SERVICE);
 }
 static synchronized void record(String stage,String state,long elapsed){
  if(!enabled)return;
  try{
   JSONObject row=new JSONObject().put("timeMs",System.currentTimeMillis()).put("stage",stage).put("state",state).put("elapsedMs",elapsed)
       .put("sleepMs",SystemClock.elapsedRealtime()-SystemClock.uptimeMillis()).put("foreground",MonitorService.visible);
   if(power!=null)row.put("interactive",power.isInteractive()).put("idle",power.isDeviceIdleMode());
   if(rows.size()==256)rows.removeFirst();rows.addLast(row);
   if(stage.equals("notice.post")){if(notices.size()==8)notices.removeFirst();notices.addLast(row);}
  }catch(JSONException ignored){}
 }
 private static int append(StringBuilder out,String label,JSONArray source,int budget,SimpleDateFormat time){
  out.append('[').append(label).append("] newest first\n");
  int kept=0,used=0;
  for(int i=source.length()-1;i>=0;i--){
   JSONObject row=source.optJSONObject(i);if(row==null)continue;
   String line=time.format(new Date(row.optLong("timeMs")))+" "+row.optString("stage")+" "+row.optString("state")+" ms="+row.optLong("elapsedMs");
   if(row.has("sleepMs"))line+=" sleep="+row.optLong("sleepMs")+" I"+(row.optBoolean("interactive")?1:0)+"D"+(row.optBoolean("idle")?1:0)+"F"+(row.optBoolean("foreground")?1:0);
   line+="\n";int size=line.getBytes(StandardCharsets.UTF_8).length;
   if(used+size>budget)break;
   out.append(line);used+=size;kept++;
  }
  return kept;
 }
 static synchronized void copy(MainActivity owner){
  try{
   SimpleDateFormat time=new SimpleDateFormat("HH:mm:ss.SSS",Locale.ROOT);
   StringBuilder out=new StringBuilder("BridgeTestDiag/2 ").append(owner.appVersion()).append(" now=").append(System.currentTimeMillis()).append(" tz=").append(time.getTimeZone().getID()).append('\n')
       .append("ms=stage duration; sleep=cumulative CPU sleep ms; I/D/F=interactive/idle/foreground; age=desktop snapshot age ms\n");
   JSONArray nativeRows=new JSONArray(CloudNative.diagnostics());
   int posted=append(out,"Last notifications",new JSONArray(notices),800,time);
   int android=append(out,"Android",new JSONArray(rows),1700,time);
   int nativeCount=append(out,"Native",nativeRows,1000,time);
   out.append("kept=notices:").append(posted).append('/').append(notices.size()).append(" android:").append(android).append('/').append(rows.size()).append(" native:").append(nativeCount).append('/').append(nativeRows.length()).append('\n');
   ((ClipboardManager)owner.getSystemService(Context.CLIPBOARD_SERVICE)).setPrimaryClip(ClipData.newPlainText("Bridge Test 云连接诊断",out.toString()));
   owner.message("云连接诊断已复制");
  }catch(JSONException error){owner.message("云连接诊断暂不可用");}
 }
}
