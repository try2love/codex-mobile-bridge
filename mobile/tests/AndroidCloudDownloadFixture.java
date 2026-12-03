package io.github.try2love.codexbridge;

import android.content.res.AssetManager;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.UUID;

/** Synthetic loopback for the production workspace preview, attachment menu and native transfer. */
final class AndroidCloudDownloadFixture {
    private final AssetManager assets;
    String mode="cloud";
    private final String run=UUID.randomUUID().toString();

    AndroidCloudDownloadFixture(AssetManager assets){this.assets=assets;}
    String name(String source){return "cmb-fixture-"+run+"-"+mode+"-"+source+".bin";}
    byte[] bytes(String source){return ("Android cloud "+source+"\n"+run).getBytes(StandardCharsets.UTF_8);}

    static byte[] read(InputStream stream)throws IOException {
        ByteArrayOutputStream result=new ByteArrayOutputStream();
        byte[] block=new byte[16384];
        for(int count;(count=stream.read(block))!=-1;)result.write(block,0,count);
        return result.toByteArray();
    }
    private void respond(OutputStream out,int status,String mime,String headers,byte[] data)throws IOException {
        String head="HTTP/1.1 "+status+" Response\r\nContent-Type: "+mime+"\r\nContent-Length: "+data.length
            +"\r\nCache-Control: no-store\r\nConnection: close\r\n"+headers+"\r\n";
        out.write(head.getBytes(StandardCharsets.UTF_8));
        out.write(data);
        out.flush();
    }
    boolean serve(String path,boolean grant,String cookie,String range,OutputStream out)throws Exception {
        String route=path.split("\\?",2)[0].replaceFirst("^/d/[0-9a-f-]{36}", "");
        if(route.equals("/")||route.isEmpty()||route.endsWith(".js")){
            String asset=(route.equals("/")||route.isEmpty())?"cloud-download.html":route.equals("/cmb-cloud-host.js")?"cmb-cloud-host.js":"offline-shell"+route;
            try(InputStream in=assets.open(asset)){
                respond(out,200,(route.equals("/")||route.isEmpty())?"text/html; charset=utf-8":"application/javascript","",read(in));
            }
            return true;
        }
        if(route.equals("/cmb-cloud-state")){
            respond(out,grant?200:403,"application/json","","{}".getBytes(StandardCharsets.UTF_8));
            return true;
        }
        if(!route.contains("/workspace/")&&!route.contains("/files/")&&!route.equals("/api/sessions/diagnostics"))return false;
        String source=route.contains("/workspace/")?"workspace":route.equals("/api/sessions/diagnostics")?"diagnostics":"chat";
        boolean metadata=route.endsWith("/preview")||path.contains("info=1");
        byte[] payload=bytes(source);
        boolean authorized=mode.equals("cloud")?grant:cookie.equals(mode.equals("direct")?"paired":"web");
        int status=!authorized?403:metadata||range.isEmpty()?200:206;
        CloudNative.requests.add(path+" "+status+" grant="+grant+" cookie="+cookie+" range="+range);
        if(!authorized)respond(out,status,"application/json","","{\"error\":\"Cloud view required\"}".getBytes(StandardCharsets.UTF_8));
        else if(metadata){
            String info="{\"name\":\""+name(source)+"\",\"path\":\""+source+".bin\",\"kind\":\"file\",\"size\":"
                +payload.length+",\"locatable\":true,\"clickDownloadMiB\":32}";
            respond(out,status,"application/json","",info.getBytes(StandardCharsets.UTF_8));
        }else{
            String headers="Content-Disposition: attachment; filename=\""+name(source)+"\"\r\nETag: \"fixture\"\r\n";
            if(status==206)headers+="Content-Range: bytes 0-"+(payload.length-1)+"/"+payload.length+"\r\n";
            respond(out,status,"application/octet-stream",headers,payload);
        }
        return true;
    }
}
