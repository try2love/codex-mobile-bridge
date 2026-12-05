import io.github.try2love.codexbridge.ArtifactDownload;
import com.sun.net.httpserver.HttpServer;
import java.net.*;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.atomic.AtomicInteger;

public class ArtifactDownloadTests {
 public static void main(String[] args)throws Exception {
  Path directory=Paths.get(args[0]);Files.createDirectories(directory);
  HttpServer server=HttpServer.create(new InetSocketAddress("127.0.0.1",0),0);
  String base="http://127.0.0.1:"+server.getAddress().getPort();
  String path="/api/sessions/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/files/"+String.join("",Collections.nCopies(64,"a"));
  String cloud=base+"/d/01234567-89ab-cdef-0123-456789abcdef";
  byte[] payload=new byte[600123];new Random(7).nextBytes(payload);
  AtomicInteger leaked=new AtomicInteger();
  server.createContext("/redirect-target",e->{leaked.incrementAndGet();e.sendResponseHeaders(200,-1);e.close();});
  com.sun.net.httpserver.HttpHandler attachment=e->{
   String query=e.getRequestURI().getQuery();
   if("redirect".equals(query)){e.getResponseHeaders().set("Location",base+"/redirect-target");e.sendResponseHeaders(302,-1);e.close();return;}
   String expectedCookie=e.getRequestURI().getPath().startsWith("/d/")?"bridge_dev_web_client=fixture":"fixture=session";
   if(e.getRequestURI().getPath().startsWith("/d/")&&!base.equals(e.getRequestHeaders().getFirst("Origin"))){e.sendResponseHeaders(403,-1);e.close();return;}
   if("unauthorized".equals(query)||!expectedCookie.equals(e.getRequestHeaders().getFirst("Cookie"))){e.sendResponseHeaders(401,-1);e.close();return;}
   if("oversize".equals(query)){e.sendResponseHeaders(200,9007199254740992L);e.close();return;}
   e.getResponseHeaders().set("Content-Disposition","attachment; filename*=UTF-8''Bridge%20Preview.apk");
   e.sendResponseHeaders(200,payload.length);e.getResponseBody().write(payload);e.close();
  };
  server.createContext(path,attachment);
  server.createContext(cloud.substring(base.length())+path,attachment);
  byte[] diagnostics="{\"hosts\":[],\"phase\":\"discovery\"}".getBytes("UTF-8");
  server.createContext("/api/sessions/diagnostics",e->{
   if(!"fixture=session".equals(e.getRequestHeaders().getFirst("Cookie"))){e.sendResponseHeaders(401,-1);e.close();return;}
   e.getResponseHeaders().set("Content-Disposition","attachment; filename=codex-session-diagnostics.json");
   e.sendResponseHeaders(200,diagnostics.length);e.getResponseBody().write(diagnostics);e.close();
  });
  server.start();
  try{
   String cloudScope=ArtifactDownload.documentScope(cloud+"/?client=claude#chat",base);
   check(cloud.equals(cloudScope),"cloud scope captured from current main document");
   check(base.equals(ArtifactDownload.documentScope(base+"/#chat",base)),"direct document unchanged");
   String legacy=base+"/d/"+String.join("",Collections.nCopies(32,"a"));
   check(legacy.equals(ArtifactDownload.documentScope(legacy+"/#chat",legacy)),"legacy scope unchanged");
   check(!ArtifactDownload.accepts(cloud+path,base),"cloud root alone cannot authorize a computer download");
   for(String document:new String[]{"https://evil.invalid/",cloud.replace("01234567-","0123456-")+"/",cloud+"/html-preview-shell",cloud+"/../",cloud+"/%2e%2e/",base+"/d/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"})
    check(ArtifactDownload.documentScope(document,base)==null,"invalid cloud document rejected: "+document);
   String other=base+"/d/ffffffff-ffff-ffff-ffff-ffffffffffff";
   for(String target:new String[]{other+path,base+path,cloud+"/api/auth",cloud+"/../"+path,cloud+"/%2e%2e/"+path,cloud.replace("http://","http://user@")+path,"https://evil.invalid"+cloud.substring(base.length())+path}) {
    check(!ArtifactDownload.accepts(target,cloudScope),"cloud download scope rejected: "+target);
    try{new ArtifactDownload.Task(target,base,cloudScope,directory.toFile());throw new AssertionError("invalid task accepted: "+target);}catch(java.io.IOException expected){}
   }
   for(String invalidScope:new String[]{other,"https://evil.invalid",cloud+"/html-preview-shell"}) {
    try{new ArtifactDownload.Task(cloud+path,base,invalidScope,directory.toFile());throw new AssertionError("invalid task scope accepted");}catch(java.io.IOException expected){}
   }
   for(String route:new String[]{path,"/api/desktop-sessions/claude/workspace/download?path=README.md","/api/sessions/diagnostics","/api/sessions/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/desktop-images/"+String.join("",Collections.nCopies(64,"a"))+"?download=1"})
    check(ArtifactDownload.accepts(cloud+route,cloudScope),"cloud route accepted: "+route);
   ArtifactDownload.Task cloudTask=new ArtifactDownload.Task(cloud+path,base,cloudScope,directory.toFile());
   check(cloudTask.origin.equals(base)&&cloudTask.scope.equals(cloud),"saved connection owner is independent of the computer scope");
   cloudTask.run(()->"codex_mobile_session=paired; bridge_dev_web_client_guest=guest; bridge_dev_web_client=fixture",null);
   check(cloudTask.state==ArtifactDownload.State.COMPLETE,"cloud attachment completes");
   check(Arrays.equals(Files.readAllBytes(cloudTask.result().file.toPath()),payload),"cloud download exact bytes");cloudTask.cancel();
   for(String query:new String[]{"redirect","unauthorized"}) {
    ArtifactDownload.Task rejected=new ArtifactDownload.Task(cloud+path+"?"+query,base,cloudScope,directory.toFile());
    rejected.run(()->"bridge_dev_web_client=fixture",null);
    check(rejected.state==ArtifactDownload.State.FAILED&&rejected.downloaded==0,"cloud "+query+" rejected");rejected.cancel();
   }
   ArtifactDownload.Result r=ArtifactDownload.fetch(base+path+"?host=local",base,"fixture=session",directory.toFile());
   check(Arrays.equals(Files.readAllBytes(r.file.toPath()),payload),"download exact bytes");
   check(r.name.equals("Bridge Preview.apk"),"UTF-8 suggested filename");r.file.delete();
   check(!ArtifactDownload.accepts("https://evil.example"+path,base),"external origin rejected");
   check(!ArtifactDownload.accepts(base+"/api/auth",base),"non-artifact route rejected");
   String report=base+"/api/sessions/diagnostics";
   String thread="aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
   for(String imagePath:new String[]{"/api/sessions/"+thread+"/uploads/"+thread+"/preview","/api/sessions/"+thread+"/desktop-images/"+String.join("",Collections.nCopies(64,"a")),"/api/desktop-sessions/zcode/uploads/"+thread+"/preview","/api/desktop-sessions/antigravity/uploads/"+thread+"/preview","/api/desktop-sessions/antigravity/images/"+String.join("",Collections.nCopies(64,"a")),"/api/desktop-sessions/claude/images/"+String.join("",Collections.nCopies(64,"a"))}){
    check(ArtifactDownload.accepts(base+imagePath+"?download=1&sessionId=fixture",base),"image save accepted");
    for(String suffix:new String[]{"","?download=0","?download=1&download=0","?download=1#fragment"})check(!ArtifactDownload.accepts(base+imagePath+suffix,base),"preview stays out of download navigation");
    check(!ArtifactDownload.accepts("https://other.invalid"+imagePath+"?download=1",base),"image origin is retained");
   }
   check(ArtifactDownload.accepts(report,base),"diagnostic route accepted");
   check(ArtifactDownload.accepts(report+"?thread="+thread,base),"targeted diagnostic accepted");
   for(String suffix:new String[]{"?thread=bad","?thread="+thread+"&extra=1","?other=1","/extra","#fragment"})
    check(!ArtifactDownload.accepts(report+suffix,base),"invalid diagnostic route rejected: "+suffix);
   String scope=base+"/d/"+String.join("",Collections.nCopies(32,"a"));
   check(ArtifactDownload.accepts(scope+"/api/sessions/diagnostics",scope),"scoped diagnostic accepted");
   check(!ArtifactDownload.accepts(scope+"/api/sessions/diagnostics",base+"/d/"+String.join("",Collections.nCopies(32,"b"))),"other relay scope rejected");
   ArtifactDownload.Result reportResult=ArtifactDownload.fetch(report,base,"fixture=session",directory.toFile());
   check(Arrays.equals(Files.readAllBytes(reportResult.file.toPath()),diagnostics),"diagnostic 200 bytes saved");
   check(reportResult.name.equals("codex-session-diagnostics.json"),"diagnostic filename saved");reportResult.file.delete();
   for(String query:new String[]{"redirect","unauthorized","oversize"}){
    try{ArtifactDownload.fetch(base+path+"?"+query,base,"fixture=session",directory.toFile());throw new AssertionError(query);}catch(java.io.IOException expected){}
   }
   check(ArtifactDownload.accepts(base+"/api/sessions/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/workspace/download?path=README.md",base),"workspace download accepted");
   check(!ArtifactDownload.accepts(base+"/api/sessions/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/workspace/upload",base),"workspace upload not downloaded");
   check(leaked.get()==0,"redirect never followed");
   check(ArtifactDownload.filename("attachment; filename*=UTF-8''%E6%96%87%E4%BB%B6%2B1.apk").equals("文件+1.apk"),"Unicode and plus preserved");
   check(ArtifactDownload.filename("attachment; filename=\"../../escape.apk\"").equals("escape.apk"),"path traversal removed");
   check(ArtifactDownload.filename("attachment; filename=\"..\"").equals("download"),"dot filename rejected");
   try(java.util.stream.Stream<Path> files=Files.list(directory)){check(files.count()==0,"failed transfers leave no files");}
   System.out.println("Download checks passed (cloud/direct/relay scope, authenticated bytes, filenames, redirects, errors, cleanup)");
  }finally{server.stop(0);}
 }
 static void check(boolean value,String label){if(!value)throw new AssertionError(label);}
}
