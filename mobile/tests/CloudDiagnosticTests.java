package io.github.try2love.codexbridge;
import org.json.*;
import java.nio.charset.StandardCharsets;
public final class CloudDiagnosticTests {
 static void check(boolean value,String message){if(!value)throw new AssertionError(message);}
 public static void main(String[] args)throws Exception {
  MainActivity owner=new MainActivity();CloudDiagnostics.initialize(owner);
  CloudDiagnostics.record("notice.post","cloud#1 seq=38 age=2 trace=cb1d549b5bd5ebfd",17);
  for(int i=0;i<255;i++)CloudDiagnostics.record("native.devices","old-"+i,20);
  Thread.sleep(5);
  CloudDiagnostics.record("notice.inbox","latest-phone",27);
  JSONArray nativeRows=new JSONArray();long now=System.currentTimeMillis();
  for(int i=0;i<256;i++)nativeRows.put(new JSONObject().put("timeMs",now+i).put("stage","notice.snapshot").put("state",i==255?"latest-native":"end").put("elapsedMs",i));
  CloudNative.value=nativeRows.toString();CloudDiagnostics.copy(owner);
  String report=android.content.ClipboardManager.text;
  check(report.getBytes(StandardCharsets.UTF_8).length<=4096,"Clipboard report must fit 4096 bytes even with 512 events");
  check(report.startsWith("BridgeTestDiag/2"),"Compact export carries its format version");
  check(report.contains("latest-native"),"Newest native event survives");
  check(report.contains("latest-phone"),"Recent Android evidence survives a noisy native ring");
  check(!report.contains("old-0"),"Old records are dropped before recent records");
  check(report.contains("cb1d549b5bd5ebfd"),"Last posted notification survives unrelated activity");
  check(report.contains("I0D1F0"),"Read-only power and foreground state are exported");
  check(report.contains("sleep="),"CPU suspend evidence is exported");
  check(report.contains("kept="),"Export reports retained event count");
  CloudNative.value="[]";CloudDiagnostics.copy(owner);
  check(android.content.ClipboardManager.text.contains("latest-phone"),"Android diagnostics work without native rows");
  CloudDiagnostics.enabled=false;CloudDiagnostics.record("notice.post","must-not-appear",0);
  CloudDiagnostics.copy(owner);check(!android.content.ClipboardManager.text.contains("must-not-appear"),"Ordinary builds do not record");
  System.out.println("PASS bounded clipboard, latest Android/native retention, empty native, sleep evidence and disabled collection");
 }
}
