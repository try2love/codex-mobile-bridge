package io.github.try2love.codexbridge;
import java.net.URI;
import java.net.URLEncoder;

/** Origins are explicit user choices; credentials never move to another origin. */
public final class GatewayURL {
    static boolean cloudArchive(String value){return value!=null&&value.matches("https://[a-f0-9]{64}\\.cloud\\.codexbridge\\.invalid");}
    public static String origin(String value) throws Exception {
        URI u=new URI(value.trim());String host=u.getHost();
        if(host==null||u.getRawUserInfo()!=null||u.getRawQuery()!=null||u.getPort()>65535||u.getPort()==0)throw new Exception("请填写完整网关地址，不含账号或参数");
        String scheme=u.getScheme()==null?"":u.getScheme().toLowerCase();
        if(!scheme.equals("https")&&!(scheme.equals("http")&&local(host)))throw new Exception("公网地址必须使用 HTTPS；HTTP 仅限局域网");
        String path=u.getRawPath()==null?"":u.getRawPath();
        if(!path.isEmpty()&&!path.equals("/")&&!path.matches("/d/[a-f0-9]{32}/?"))throw new Exception("网关地址不应包含路径");
        return scheme+"://"+u.getRawAuthority().toLowerCase()+(path.startsWith("/d/")?path.replaceAll("/$",""):"");
    }
    static boolean local(String host){
        if(host.equalsIgnoreCase("localhost")||host.equals("[::1]"))return true;
        String[] p=host.split("\\.");if(p.length!=4)return false;
        int[] n=new int[4];try{for(int i=0;i<4;i++){n[i]=Integer.parseInt(p[i]);if(n[i]<0||n[i]>255||!p[i].equals(Integer.toString(n[i])))return false;}}catch(Exception e){return false;}
        return n[0]==10||n[0]==127||n[0]==192&&n[1]==168||n[0]==172&&n[1]>=16&&n[1]<=31;
    }
    static boolean direct(String base){
     try{
      URI uri=new URI(base);
      String host=uri.getHost();
      return host!=null&&!host.equals("127.0.0.1")&&!host.equals("localhost")&&!host.equals("[::1]")&&
          base.equals(httpOrigin(base))&&!cloudArchive(base);
     }catch(Exception e){return false;}
    }
    static boolean lan(String base){
     try{return direct(base)&&local(new URI(base).getHost());}catch(Exception e){return false;}
    }
    static String secure(String address){
     if(address!=null&&address.startsWith("http://")&&direct(httpOrigin(address)))return "https"+address.substring(4);
     return address;
    }
    public static String connection(String value)throws Exception {
        String base=origin(value);String fragment=new URI(value.trim()).getRawFragment();
        if(fragment!=null&&!fragment.isEmpty()&&!fragment.matches("pair=[A-Za-z0-9_-]{43}(&transfer=local)?"))throw new Exception("请使用电脑网关提供的地址或二维码");
        return base+"/"+(fragment==null?"":"#"+fragment);
    }
    public static String httpOrigin(String base){try{URI u=new URI(base);return u.getScheme()+"://"+u.getRawAuthority();}catch(Exception e){return "";}}
    public static String cookiePath(String base){return base.substring(httpOrigin(base).length())+"/";}
    public static String apiPath(String url,String base)throws Exception {String path=new URI(url).getRawPath();String prefix=cookiePath(base);return path.startsWith(prefix)?"/"+path.substring(prefix.length()):"";}
    public static boolean sameOrigin(String url,String origin){try{URI u=new URI(url);return u.getRawUserInfo()==null&&httpOrigin(url).equals(httpOrigin(origin))&&u.getRawPath()!=null&&u.getRawPath().startsWith(cookiePath(origin))&&!u.getRawPath().contains("%")&&!u.getRawPath().contains("/../");}catch(Exception e){return false;}}
    /** Only internal navigation accepts an allowlisted provider or explicit sign-in query. Manual addresses stay strict. */
    public static String targetBase(String value)throws Exception {
        URI u=new URI(value);String query=u.getRawQuery();
        if(query!=null&&!query.matches("client=(codex|claude|deepseek|zcode|antigravity)|login=password"))throw new Exception("聊天链接无效");
        String raw=value.split("[?#]",2)[0];return origin(raw);
    }
    static String passwordLogin(String base,String requested)throws Exception {
        if(!origin(base).equals(base)||cloudArchive(base))throw new Exception("聊天链接无效");
        String hash=requested==null?null:new URI(requested).getRawFragment();
        if(hash!=null&&(hash.startsWith("pair=")||hash.startsWith("cmb-cloud=")))hash=null;
        return base+"/?login=password"+(hash==null?"":"#"+hash);
    }
    public static boolean isChatPage(String url,String base){try{return base.equals(targetBase(url));}catch(Exception invalid){return false;}}
    static String[] offlineTarget(String base,String provider,String host,String id)throws Exception {
        String family=provider.split(":",2)[0], path;
        String query="mode=recent&indexOnly=1&limit=1";
        if(family.matches("claude|deepseek|zcode|antigravity")){
            if(!provider.equals(family)&&!provider.matches("(claude|deepseek):[a-f0-9]{32}"))throw new Exception("Invalid provider");
            host="desktop:"+provider;
            path="/api/desktop-sessions/"+family+"/sync?"+query+"&sessionId="+encode(id);
            if(!provider.equals(family))path+="&entry="+encode(provider);
        }else{
            if(!family.matches("codex|wsl")||!provider.equals(family)||host.startsWith("desktop:"))throw new Exception("Invalid provider");
            path="/api/sessions/"+encode(id)+"/sync?"+query+"&host="+encode(host);
        }
        return new String[]{chat(base,id,host),path};
    }
    private static String encode(String value)throws Exception {
        return URLEncoder.encode(value,"UTF-8").replace("+","%20");
    }
    public static String chat(String origin,String thread,String host)throws Exception {
        if(thread!=null&&thread.matches("quota-[a-f0-9]{32}-[1-9][0-9]{0,14}")&&host!=null&&host.matches("local|desktop:antigravity|codex:[a-f0-9]{32}"))
            return origin+"/#"+thread+"~"+URLEncoder.encode(host,"UTF-8");
        boolean desktop=host!=null&&(host.matches("desktop:(claude|deepseek)(:[0-9a-f]{32})?")||"desktop:zcode".equals(host)||"desktop:antigravity".equals(host));
        if(thread==null||host==null||thread.isEmpty()||thread.length()>512||host.length()>256||(thread+host).matches("(?s).*[\\x00-\\x1f\\x7f].*")||(!desktop&&(host.startsWith("desktop:")||!thread.matches("[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"))))throw new Exception("聊天链接无效");
        return origin+"/#"+URLEncoder.encode(thread,"UTF-8").replace("+","%20").replace("*","%2A")+"~"+URLEncoder.encode(host,"UTF-8").replace("+","%20");
    }
}
