package io.github.try2love.codexbridge;
import android.app.*;
import android.content.*;
import android.graphics.Bitmap;
import android.os.*;
import android.view.*;
import android.webkit.*;
import android.webkit.CookieManager;
import android.widget.*;
import java.io.*;
import java.net.*;
import java.util.*;
import java.util.function.BooleanSupplier;
import org.json.*;
/** Production Android home, routing and WebView callbacks against local synthetic devices. */
public final class AndroidCloudHomeTests extends Instrumentation {
    private Bundle options;
    private MainActivity app;
    private File output;
    private final JSONObject result=new JSONObject();
    private static final String PACKAGE="io.github.try2love.codexbridge.cloudhometests";
    public void onCreate(Bundle args) {
        options=args;
        start();
    }
    private void check(boolean value,String message)throws Exception {
        if(!value)throw new AssertionError(message);
        result.put(message,true);
    }
    private void until(BooleanSupplier condition)throws Exception {
        long end=SystemClock.elapsedRealtime()+15000;
        while(!condition.getAsBoolean()) {
            if(SystemClock.elapsedRealtime()>end)throw new AssertionError("Timed out waiting for production callback");
            SystemClock.sleep(100);
        }
        waitForIdleSync();
    }
    private Object field(Object owner,String name) {
        try {
            java.lang.reflect.Field value=owner.getClass().getDeclaredField(name);
            value.setAccessible(true);
            return value.get(owner);
        }
        catch(Exception error) {
            throw new RuntimeException(error);
        }
    }
    private ArrayList<View> views(View view) {
        ArrayList<View> all=new ArrayList<>();
        all.add(view);
        if(view instanceof ViewGroup) {
            ViewGroup group=(ViewGroup)view;
            for(int i=0;i<group.getChildCount();i++)all.addAll(views(group.getChildAt(i)));
        }
        return all;
    }
    private View label(View root,String title) {
        for(View view:views(root))if(view instanceof TextView&&((TextView)view).getText().toString().equals(app.L(title)))return view;
        return null;
    }
    private View card(String key) {
        LinearLayout list=(LinearLayout)field(app,"homeComputers");
        for(int i=0;i<list.getChildCount();i++)if(key.equals(list.getChildAt(i).getTag()))return list.getChildAt(i);
        return null;
    }
    private List<String> keys() {
        List<String> keys=new ArrayList<>();
        LinearLayout list=(LinearLayout)field(app,"homeComputers");
        for(int i=0;i<list.getChildCount();i++) {
            Object key=list.getChildAt(i).getTag();
            if(key instanceof String&&!((String)key).isEmpty())keys.add((String)key);
        }
        return keys;
    }
    private void capture(String name)throws Exception {
        waitForIdleSync();
        getUiAutomation().waitForIdle(150,3000);
        Bitmap image=getUiAutomation().takeScreenshot();
        try(FileOutputStream stream=new FileOutputStream(new File(output,name+".png"))) {
            image.compress(Bitmap.CompressFormat.PNG,100,stream);
        }
        image.recycle();
    }
    private void scroll(View root,boolean bottom) {
        for(View view:views(root))if(view instanceof ScrollView) {
            ScrollView scroll=(ScrollView)view;
            runOnMainSync(()->scroll.scrollTo(0,bottom?scroll.getChildAt(0).getHeight():0));
            waitForIdleSync();
            break;
        }
    }
    private void reveal(View view) {
        runOnMainSync(()->view.requestRectangleOnScreen(new android.graphics.Rect(0,0,view.getWidth(),view.getHeight()),true));
        waitForIdleSync();
    }
    private void tap(View view) {
        reveal(view);
        android.graphics.Rect bounds=new android.graphics.Rect();
        if(!view.getGlobalVisibleRect(bounds))throw new AssertionError("Control is outside the visible viewport");
        tap(bounds.centerX(),bounds.centerY());
    }
    private void tap(float x,float y) {
        long when=SystemClock.uptimeMillis();
        MotionEvent down=MotionEvent.obtain(when,when,MotionEvent.ACTION_DOWN,x,y,0);
        MotionEvent up=MotionEvent.obtain(when,when+30,MotionEvent.ACTION_UP,x,y,0);
        sendPointerSync(down);
        sendPointerSync(up);
        down.recycle();
        up.recycle();
        waitForIdleSync();
    }
    private int screenTop(View view) {
        int[] position=new int[2];
        view.getLocationOnScreen(position);
        return position[1];
    }
    private JSONObject connectionGeometry(Button row)throws Exception {
        int[] screen=new int[2];
        row.getLocationOnScreen(screen);
        return new JSONObject()
            .put("screenBounds",new JSONArray(new int[]{screen[0],screen[1],screen[0]+row.getWidth(),screen[1]+row.getHeight()}))
            .put("padding",new JSONArray(new int[]{row.getPaddingLeft(),row.getPaddingTop(),row.getPaddingRight(),row.getPaddingBottom()}))
            .put("gravity",row.getGravity())
            .put("textSize",row.getTextSize())
            .put("baseline",row.getBaseline())
            .put("labelLines",row.getLineCount())
            .put("label",row.getText().toString());
    }
    private boolean activeText(String title) {
        android.view.accessibility.AccessibilityNodeInfo root=getUiAutomation().getRootInActiveWindow();
        return root!=null&&!root.findAccessibilityNodeInfosByText(app.L(title)).isEmpty();
    }
    private void clickActive(String title)throws Exception {
        until(()->activeText(title));
        android.view.accessibility.AccessibilityNodeInfo node=null;
        for(android.view.accessibility.AccessibilityNodeInfo candidate:getUiAutomation().getRootInActiveWindow().findAccessibilityNodeInfosByText(app.L(title)))
            if(app.L(title).contentEquals(candidate.getText()==null?"":candidate.getText())){node=candidate;break;}
        if(node==null||!node.isEnabled()||!node.isVisibleToUser())throw new AssertionError("Active control is not available "+title);
        android.graphics.Rect bounds=new android.graphics.Rect();node.getBoundsInScreen(bounds);
        if(bounds.isEmpty())throw new AssertionError("Active control has no touch bounds "+title);
        tap(bounds.centerX(),bounds.centerY());
        waitForIdleSync();
        getUiAutomation().waitForIdle(150,3000);
    }
    private void assertCardLayout(String key,String manageTitle)throws Exception {
        LinearLayout computer=(LinearLayout)card(key),heading=(LinearLayout)computer.getChildAt(0);
        TextView name=(TextView)heading.getChildAt(0);
        HorizontalScrollView strip=(HorizontalScrollView)heading.getChildAt(1);
        check(name.getWidth()>=heading.getWidth()*.4f&&name.getMaxLines()==2,"long computer name retains space "+key);
        LinearLayout agents=(LinearLayout)strip.getChildAt(0);
        check(agents.getChildCount()==5&&label(agents,"7")!=null&&label(agents,"2")!=null&&label(agents,"99+")!=null,"five Agent icons and per-Agent unread badges share name row "+key);
        for(View view:views(agents))if(view instanceof ImageButton)check(view.getWidth()>=app.dp(48)&&view.getHeight()>=app.dp(48),"Agent touch target "+key+" "+view.getContentDescription());
        View rename=label(computer,"重命名"),manage=label(computer,"管理");
        check(rename instanceof Button&&manage instanceof Button&&rename.getParent()==manage.getParent()&&((View)rename.getParent()).getParent()==computer&&screenTop(rename)>screenTop(name),"visible rename and management action row "+key);
        check(app.L(manageTitle).contentEquals(manage.getContentDescription()),"management action keeps its full accessible name "+key);
        check(rename.getHeight()>=app.dp(48)&&manage.getHeight()>=app.dp(48),"visible action touch targets "+key);
    }
    private void notifications()throws Exception {
        runOnMainSync(()-> {
            try {
                CloudNotificationSources.replace(new JSONObject(CloudNative.sources()));
                CloudNotificationSources.Source source=CloudNotificationSources.get(CloudNative.A);
                JSONObject data=new JSONObject("{\"clients\":[{\"id\":\"codex\",\"enabled\":true,\"connected\":true,\"unread\":7},{\"id\":\"claude\",\"enabled\":true,\"connected\":true,\"unread\":2},{\"id\":\"deepseek\",\"enabled\":true,\"connected\":true,\"unread\":0},{\"id\":\"zcode\",\"enabled\":true,\"connected\":true,\"unread\":105},{\"id\":\"antigravity\",\"enabled\":true,\"connected\":true,\"unread\":1}]}");
                ComputerNotifications.update(source.address,source.identity(),data);
                String direct=CloudNative.base();
                ComputerNotifications.update(direct,EventClient.sessionCookie(CookieManager.getInstance().getCookie(direct+"/"),direct),data);
                app.renderComputerNotifications();
            }
            catch(Exception error) {
                throw new RuntimeException(error);
            }
        });
        waitForIdleSync();
    }
    private void home()throws Exception {
        runOnMainSync(app::home);
        waitForIdleSync();
        until(()->card(CloudNative.A)!=null);
        notifications();
    }
    private void assertTextFits(View root)throws Exception {
        for(View view:views(root))if(view.isShown()&&view instanceof TextView) {
            TextView text=(TextView)view;
            if(text.getLayout()!=null&&text.getEllipsize()==null)check(view.getHeight()>=text.getLayout().getHeight()+text.getCompoundPaddingTop()+text.getCompoundPaddingBottom(),"text fits "+text.getText());
        }
    }
    private void traceWebCallbacks() {
        WebView web=(WebView)field(app,"web");
        WebViewClient original=web.getWebViewClient();
        web.setWebViewClient(new WebViewClient() {
            public void onPageStarted(WebView view,String url,Bitmap icon) {
                CloudNative.requests.add("WEB started "+url);
                original.onPageStarted(view,url,icon);
            }
            public void onPageCommitVisible(WebView view,String url) {
                CloudNative.requests.add("WEB committed "+url);
                original.onPageCommitVisible(view,url);
            }
            public void onPageFinished(WebView view,String url) {
                CloudNative.requests.add("WEB finished "+url);
                original.onPageFinished(view,url);
            }
            public void onReceivedHttpError(WebView view,WebResourceRequest request,WebResourceResponse response) {
                CloudNative.requests.add("WEB HTTP "+response.getStatusCode()+" main="+request.isForMainFrame()+" url="+request.getUrl()+" pageOrigin="+field(app,"pageOrigin"));
                original.onReceivedHttpError(view,request,response);
            }
            public void onReceivedError(WebView view,WebResourceRequest request,WebResourceError error) {
                CloudNative.requests.add("WEB error "+error.getErrorCode()+" main="+request.isForMainFrame());
                original.onReceivedError(view,request,error);
            }
            public boolean shouldOverrideUrlLoading(WebView view,WebResourceRequest request) {
                return original.shouldOverrideUrlLoading(view,request);
            }
        });
    }
    private void tapWeb(String selector)throws Exception {
        WebView web=(WebView)field(app,"web");
        String script="(()=>{const el=document.querySelector("+JSONObject.quote(selector)+");if(!el)return null;el.scrollIntoView({block:'center'});const r=el.getBoundingClientRect();return [(r.x+r.width/2)*devicePixelRatio,(r.y+r.height/2)*devicePixelRatio];})()";
        long deadline=SystemClock.elapsedRealtime()+12000;
        while(SystemClock.elapsedRealtime()<deadline){
            java.util.concurrent.ArrayBlockingQueue<String> result=new java.util.concurrent.ArrayBlockingQueue<>(1);
            runOnMainSync(()->web.evaluateJavascript(script,result::offer));
            String value=result.poll(1,java.util.concurrent.TimeUnit.SECONDS);
            if(value!=null&&value.startsWith("[")){
                JSONArray point=new JSONArray(value);
                int[] location=new int[2];
                runOnMainSync(()->web.getLocationOnScreen(location));
                tap(location[0]+(float)point.getDouble(0),location[1]+(float)point.getDouble(1));
                return;
            }
            SystemClock.sleep(100);
        }
        throw new AssertionError("Missing WebView control "+selector);
    }
    private android.view.accessibility.AccessibilityNodeInfo saveButton() {
        android.view.accessibility.AccessibilityNodeInfo root=getUiAutomation().getRootInActiveWindow();
        if(root==null||root.getPackageName()==null||!root.getPackageName().toString().endsWith(".documentsui"))return null;
        for(String id:new String[]{"android:id/button1",root.getPackageName()+":id/button_save"}){
            List<android.view.accessibility.AccessibilityNodeInfo> nodes=root.findAccessibilityNodeInfosByViewId(id);
            if(!nodes.isEmpty())return nodes.get(0);
        }
        return null;
    }
    private void cloudDownloads()throws Exception {
        tap(label(app.getWindow().getDecorView(),"云服务"));
        CloudComputers cloud=(CloudComputers)field(app,"cloud");
        until(()->field(cloud,"page")!=null);
        CloudServicePage page=(CloudServicePage)field(cloud,"page");
        until(()->label(page.getWindow().getDecorView(),CloudNative.NAME)!=null);
        tap(label(page.getWindow().getDecorView(),CloudNative.NAME));
        until(()->Boolean.TRUE.equals(field(app,"pageReady")));
        check(CloudNative.opens==1&&"binding-a".equals(CloudNative.lastBinding),"cloud directory opens the selected computer");
        for(String mode:new String[]{"cloud","direct","web"}){
        CloudNative.downloadFixture.mode=mode;
        if(!mode.equals("cloud")){
            String target=CloudNative.base()+(mode.equals("web")?"/d/22222222-2222-4222-8222-222222222222/":"/");
            runOnMainSync(()->{CookieManager.getInstance().setCookie(CloudNative.base(),"bridge_dev_web_client="+(mode.equals("web")?"fixture":"; Max-Age=0")+"; Path=/");CookieManager.getInstance().setCookie(CloudNative.base(),"codex_mobile_session="+(mode.equals("direct")?"fixture":"; Max-Age=0")+"; Path=/");app.connect(CloudNative.base()+"/");});
            until(()->Boolean.TRUE.equals(field(app,"pageReady")));
            if(mode.equals("web")){
                runOnMainSync(()->((WebView)field(app,"web")).loadUrl(target));
                until(()->("\""+target+"\"").equals(js("location.href"))&&Boolean.TRUE.equals(field(app,"pageReady")));
            }
        }
        tapWeb("#files");
        for(String source:mode.equals("cloud")?new String[]{"workspace","chat","diagnostics"}:new String[]{"workspace","chat"}){
            tapWeb(source.equals("workspace")?"#preview a.wb-download":source.equals("diagnostics")?"#session-diagnostics-export":"#message a");
            if(!source.equals("diagnostics")&&!mode.equals("web"))tapWeb("dialog[open] a[data-direct-download]");
            until(()->field(app,"downloadTask")!=null);
            ArtifactDownload.Task task=(ArtifactDownload.Task)field(app,"downloadTask");
            until(()->task.state==ArtifactDownload.State.COMPLETE||task.state==ArtifactDownload.State.FAILED);
            DownloadCard panel=(DownloadCard)field(app,"downloadCard");
            String name=CloudNative.downloadFixture.name(source);
            check(task.state==ArtifactDownload.State.COMPLETE&&panel.isShown()&&name.equals(task.name),mode+" "+source+" native panel completed");
            check(Arrays.equals(java.nio.file.Files.readAllBytes(task.result().file.toPath()),CloudNative.downloadFixture.bytes(source)),mode+" "+source+" native download bytes");
            capture(mode+"-"+source+"-panel");
            tap(label(panel,"保存"));
            until(()->saveButton()!=null);
            capture(mode+"-"+source+"-picker");
            check(saveButton().performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK),mode+" "+source+" DocumentsUI accepts Save");
            until(()->field(app,"downloadTask")==null);
            String destination="/sdcard/Download/"+name;
            try(InputStream in=new ParcelFileDescriptor.AutoCloseInputStream(getUiAutomation().executeShellCommand("cat "+destination))){
                check(Arrays.equals(AndroidCloudDownloadFixture.read(in),CloudNative.downloadFixture.bytes(source)),mode+" "+source+" saved bytes in Downloads");
            }
            getUiAutomation().executeShellCommand("rm "+destination).close();
        }
        if(mode.equals("web")){
            String wrong=CloudNative.base()+"/d/33333333-3333-4333-8333-333333333333/api/sessions/11111111-1111-4111-8111-111111111111/files/"+CloudNative.repeat('a',64);
            check(js("location.pathname").contains("/d/22222222-2222-4222-8222-222222222222/"),"account Web test is on its actual computer document");
            check(!ArtifactDownload.accepts(wrong,ArtifactDownload.documentScope(new JSONArray("["+js("location.href")+"]").getString(0),CloudNative.base())),"account Web retains current computer destination scope");
        }
        }
        result.put("requests",new JSONArray(CloudNative.requests));
    }
    private String js(String source){
        try{
            java.util.concurrent.ArrayBlockingQueue<String> result=new java.util.concurrent.ArrayBlockingQueue<>(1);
            runOnMainSync(()->((WebView)field(app,"web")).evaluateJavascript(source,result::offer));
            return result.poll(2,java.util.concurrent.TimeUnit.SECONDS);
        }catch(Exception error){throw new RuntimeException(error);}
    }
    private View directoryCard(CloudServicePage page,String name) {
        View view=label(page.getWindow().getDecorView(),name);
        while(view!=null&&label(view,"管理")==null)view=view.getParent() instanceof View?(View)view.getParent():null;
        if(view==null)throw new AssertionError("Cloud directory card missing: "+name);
        return view;
    }
    private void cloudDisplayPreferences()throws Exception {
        String gateway=CloudNative.repeat('7',32);
        File storage=new File(app.getNoBackupFilesDir(),"display-cache");
        DisplayStorage.execute(storage,gateway+"\0synthetic-direct",new JSONObject().put("op","write").put("key","appearance").put("explicit",true).put("value",new JSONObject().put("fontSize",23)));
        CloudNative.displayGateway=gateway;
        tap(card(CloudNative.A));until(()->Boolean.TRUE.equals(field(app,"pageReady")));
        until(()->gateway.equals(app.prefs.getString("display-gateway:"+CloudNative.A,"")));
        check(CloudNative.grantedAuth>0,"cloud display identity is learned by the native authorized auth request");
        until(()->"\"function\"".equals(js("typeof window.BridgeMobileStorage?.request")));
        js("window.__displayRead=null;window.BridgeMobileStorage.request('read','appearance').then(v=>window.__displayRead=v)");
        until(()->"23".equals(js("window.__displayRead?.fontSize")));
        check(true,"cloud WebView bridge restores the same gateway's direct appearance");
        js("window.__displayWrite=false;window.BridgeMobileStorage.request('write','appearance',{fontSize:25},true).then(v=>window.__displayWrite=v)");
        until(()->"true".equals(js("window.__displayWrite")));
        Object current=DisplayStorage.execute(storage,gateway+"\0rotated-direct",new JSONObject().put("op","read").put("key","appearance"));
        check(current instanceof JSONObject&&((JSONObject)current).getInt("fontSize")==25,"cloud explicit save is restored by a rotated direct binding");
        app.prefs.edit().remove("display-gateway:"+CloudNative.A).apply();CloudNative.authenticated=false;
        runOnMainSync(app::rememberConnection);SystemClock.sleep(200);waitForIdleSync();
        check(!app.prefs.contains("display-gateway:"+CloudNative.A),"unauthenticated auth metadata never creates a canonical preference mapping");
        CloudNative.authenticated=true;
        runOnMainSync(()->{try{java.lang.reflect.Field intent=app.getClass().getDeclaredField("userConnectionRequested");intent.setAccessible(true);intent.set(app,false);}catch(Exception error){throw new RuntimeException(error);}app.rememberConnection();});
        until(()->gateway.equals(app.prefs.getString("display-gateway:"+CloudNative.A,"")));
        check(true,"restored cloud connections also refresh verified preference identity");
        runOnMainSync(app::home);until(()->card(CloudNative.A)!=null);CloudNative.displayGateway="";
    }
    private void retainedHistory()throws Exception {
        Context storage=new ContextWrapper(app) {
            final File root=new File(app.getCacheDir(),"archive-test-"+System.nanoTime());
            public File getNoBackupFilesDir(){return root;}
            public File getCacheDir(){return new File(root,"cache");}
        };
        String first="http://192.0.2.1:8787",other="http://192.0.2.1:8788",last="https://tunnel.example";
        String gateway="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",identity=gateway+gateway;
        try(OfflineArchive archive=new OfflineArchive(storage)) {
            OfflineArchive.Account account=archive.bind(first,"A",gateway,identity);
            String session=new JSONArray(Arrays.asList("codex","local","12345678-1234-4234-9234-123456789010")).toString();
            JSONObject msg=new JSONObject().put("key","answer").put("version","1").put("role","assistant").put("text","Saved").put("order",1);
            long now=System.currentTimeMillis();
            JSONObject turn=new JSONObject().put("id","turn").put("questionTime",now).put("messages",new JSONArray().put(msg));
            JSONObject event=new JSONObject().put("sessionId",session).put("title","Test").put("syncedAt",now).put("clearRevision",0).put("turns",new JSONArray().put(turn));
            archive.merge(account,event,false,"");
            int[] copies={0};
            DownloadProvider.OfflineWriter write=out->{copies[0]++;out.write(42);};
            android.net.Uri original=DownloadProvider.prepareOffline(storage,account,now,identity,"saved.bin",1,write);
            check(original.equals(DownloadProvider.prepareOffline(storage,account,now,identity,"saved.bin",1,write))
                &&copies[0]==1,"reopening an offline attachment reuses the verified copy");
            check(!original.equals(DownloadProvider.prepareOffline(storage,account,now,"changed","saved.bin",1,write)),
                "equal length, different version never reuses the copy");
            OfflineArchive.Account secondary=archive.bind(other,"B",gateway,"other");
            check(!original.equals(DownloadProvider.prepareOffline(storage,secondary,now,identity,"saved.bin",1,write)),
                "the same attachment in another account has a separate grant");
            check(DownloadProvider.clearOffline(storage,java.util.Collections.singletonList(account.id),now,now+1)==2,
                "clear only the matching account and time range");
            DownloadProvider.prepareOffline(storage,account,now,identity,"saved.bin",1,write);
            check(copies[0]==4,"after clearing, opening rebuilds the copy");
            archive.status(account,"expired");
            check(archive.linkRoute(first,last),"verified handoff links a new route");
            OfflineArchive.Account renewed=archive.bind(first,"A",gateway,identity,last);
            check(renewed.epoch==account.epoch+1&&archive.sessions(renewed).size()==1,"same identity renewal preserves readable sessions only");
            check(!archive.linkRoute(first,other)&&archive.summary(renewed,true).startsWith("tunnel.example\n"),"conflicting handoff cannot replace latest successful channel");
            archive.unlink(first,false);
            OfflineArchive.Account detached=archive.account(renewed.id);
            check(archive.forAddress(last)==null&&archive.sessions(detached).size()==1&&archive.summary(detached,true).contains("tunnel.example"),"removal retains last channel and offline data without routes");
            archive.status(detached,"expired");
            account=archive.bind(first,"A",gateway,identity);
            check(archive.sessions(account).isEmpty(),"late expiry cannot undo unlink");
            archive.merge(account,event,false,"");
            archive.status(account,"revoked");
            archive.status(account,"expired");
            account=archive.bind(first,"A",gateway,identity);
            check(!archive.hasReadableContent(account),"relogin after revocation needs per-session proof");
            archive.status(account,"expired");
            account=archive.bind(first,"A",gateway,identity);
            check(!archive.hasReadableContent(account),"later renewal cannot restore revoked content");
        }
    }
    private void cloudRemoval(String direct)throws Exception {
        retainedHistory();
        int initialOpens=CloudNative.opens;
        result.put("productionDisplayStorageAssertions",DisplayStorageTests.run(new File(app.getFilesDir(),"display-preference-tests-"+System.nanoTime())));
        CloudNative.extraProfile=true;
        CloudComputers cloud=(CloudComputers)field(app,"cloud");
        runOnMainSync(cloud::refresh);until(()->card(CloudNative.E)!=null);
        SharedPreferences prefs=app.prefs;
        DeviceBinding.save(app,direct,"codex_mobile_session",CloudNative.repeat('d',43));
        String directCookie=DeviceBinding.load(app,direct).cookie();
        String last=new JSONObject().put("profile","fixture-profile").put("binding","binding-a").put("name",CloudNative.NAME).toString();
        prefs.edit().putString("last-cloud-view",last).putStringSet("cloud-archives:fixture-profile",new HashSet<>(Arrays.asList(CloudNative.A,CloudNative.B))).putStringSet("cloud-archives:other-profile",new HashSet<>(Arrays.asList(CloudNative.E))).apply();
        OfflineArchive archive=new OfflineArchive(app);OfflineArchive.Account account=archive.bind(CloudNative.A,"Retained cloud computer","cloud-gateway","cloud-identity");archive.saveAppearance(account,new JSONObject().put("fixture","retained-cloud-cache"));archive.close();
        runOnMainSync(app::cloudAccount);waitForIdleSync();
        CloudServicePage page=(CloudServicePage)field(cloud,"page");
        JSONObject profile=CloudNative.directory().getJSONArray("profiles").getJSONObject(0);
        runOnMainSync(()->page.manage(profile));waitForIdleSync();
        tap(label(directoryCard(page,CloudNative.NAME),"管理"));
        until(()->activeText("移除这台电脑"));
        check(!activeText("管理云服务")&&activeText("重新配对")&&activeText("移除这台电脑"),"cloud directory menu omits self-navigation and offers local removal");
        clickActive("移除这台电脑");until(()->activeText("移除"));check(activeText(CloudNative.NAME),"local removal confirmation identifies the computer");
        clickActive("取消");check(CloudNative.forgotten.isEmpty()&&page.isShowing()&&card(CloudNative.A)!=null,"cancel leaves the pairing and cloud management page unchanged");
        CloudNative.failForget=true;
        tap(label(directoryCard(page,CloudNative.NAME),"管理"));clickActive("移除这台电脑");clickActive("移除");until(()->CloudNative.forgetAttempts==1);clickActive("好");
        check(CloudNative.forgotten.isEmpty()&&last.equals(prefs.getString("last-cloud-view",""))&&card(CloudNative.A)!=null,"failed local write keeps pairing and saved route available for retry");
        CloudNative.failForget=false;
        tap(label(directoryCard(page,CloudNative.NAME),"管理"));clickActive("移除这台电脑");clickActive("移除");until(()->CloudNative.forgotten.size()==1&&card(CloudNative.A)==null);
        check(page.isShowing()&&field(cloud,"page")==page,"successful removal refreshes the current cloud page without navigating");
        check("home".equals(prefs.getString("last-cloud-view","")),"removing the saved cloud binding clears only its resume route");
        check(!prefs.contains("cloud-notification-route:"+CloudNative.A)&&prefs.contains("cloud-notification-route:"+CloudNative.archive('f')),"forgotten notifications cannot restore the deleted route and other cached routes remain");
        check(card(CloudNative.B)!=null&&card(CloudNative.E)!=null&&prefs.getStringSet("cloud-archives:fixture-profile",Collections.emptySet()).contains(CloudNative.B)&&prefs.getStringSet("cloud-archives:other-profile",Collections.emptySet()).contains(CloudNative.E),"other cloud device and same binding ID in another account are retained");
        check(prefs.getStringSet("origins",Collections.emptySet()).contains(direct)&&DeviceBinding.load(app,direct).cookie().equals(directCookie),"cloud removal never touches direct connection credentials");
        archive=new OfflineArchive(app);account=archive.forAddress(CloudNative.A);check(account!=null&&"retained-cloud-cache".equals(archive.appearance(account).getString("fixture")),"local removal preserves production offline cache records");archive.close();
        tap(label(directoryCard(page,CloudNative.NAME),"管理"));check(activeText("扫码配对")&&!activeText("移除这台电脑"),"forgotten computer remains discoverable with an explicit pairing action");sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);waitForIdleSync();
        String otherRoute=new JSONObject().put("profile","other-profile").put("binding","binding-a").put("name","Other account computer").toString();prefs.edit().putString("last-cloud-view",otherRoute).apply();
        tap(label(directoryCard(page,"离线云电脑"),"管理"));clickActive("移除这台电脑");clickActive("移除");until(()->CloudNative.forgotten.size()==2&&card(CloudNative.B)==null);
        check(otherRoute.equals(prefs.getString("last-cloud-view",""))&&card(CloudNative.E)!=null,"offline cloud removal retains another account's saved route");
        check(CloudNative.destructiveCalls==0&&CloudNative.pairRequests==0&&CloudNative.opens==initialOpens,"local removals never logout, revoke, pair or open remote devices");capture("cloud-device-removal");
    }
    public void onStart() {
        try {
            result.put("scope",options.getString("scope","full"));
            boolean downloads="downloads".equals(options.getString("scope"));
            check((downloads?"io.github.try2love.codexbridge.clouddownloadtests":"removal".equals(options.getString("scope"))?"io.github.try2love.codexbridge.cloudremovaltests":PACKAGE).equals(getTargetContext().getPackageName()),"isolated fixture package");
            if(downloads)CloudNative.downloadFixture=new AndroidCloudDownloadFixture(getTargetContext().getAssets());
            CloudNative.start();

            // Seed a historical polluted record and production offline storage.
            SharedPreferences prefs=getTargetContext().getSharedPreferences("bridge",0);
            String direct=CloudNative.base(),polluted=CloudNative.archive('f');
            prefs.edit().clear().putString("language",options.getString("language","zh")).putString("settingsTheme",options.getString("theme","light")).putBoolean("cloud-account-enabled",true).putBoolean("alerts",false)
            .putStringSet("origins",new HashSet<>(Arrays.asList(direct,"https://direct-offline.invalid",polluted))).putString("active",polluted).putString("name:"+direct,"办公室电脑 · MacBook Pro 2026").putString("name:https://direct-offline.invalid","离线直连电脑")
            .putLong("recent-connected:"+CloudNative.A,300000).putLong("recent-connected:"+direct,200000).putLong("last-opened:"+CloudNative.B,100000)
            .putString("notificationCheckpoint:"+polluted,"preserved-checkpoint").putString("cloud-notification-route:"+polluted,"{\"profile\":\"fixture-profile\",\"binding\":\"archived-binding\",\"name\":\"Old cloud computer\"}")
            .putStringSet("cloud-archives:fixture-profile",new HashSet<>(Arrays.asList(polluted))).apply();
            OfflineArchive archive=new OfflineArchive(getTargetContext());
            OfflineArchive.Account offline=archive.bind(polluted,"Retained computer","fixture-gateway","fixture-identity");
            archive.saveAppearance(offline,new JSONObject().put("fixture","preserved-offline"));
            archive.close();
            Intent intent=new Intent(getTargetContext(),MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            app=(MainActivity)startActivitySync(intent);
            waitForIdleSync();
            until(()->card(CloudNative.A)!=null);
            notifications();
            output=new File(getTargetContext().getFilesDir(),"cloud-home-"+options.getString("name","paired-light"));
            if(output.isDirectory())for(File previous:output.listFiles())if(!previous.delete())throw new IOException("Could not clear prior fixture output "+previous);
            output.mkdirs();
            if(CloudNative.downloadFixture!=null){
                cloudDownloads();
                writePassed();
                return;
            }
            check(!prefs.getStringSet("origins",Collections.emptySet()).contains(polluted)&&!prefs.contains("active"),"legacy internal origin removed from direct storage");
            check("preserved-checkpoint".equals(prefs.getString("notificationCheckpoint:"+polluted,""))&&prefs.contains("cloud-notification-route:"+polluted)&&prefs.getStringSet("cloud-archives:fixture-profile",Collections.emptySet()).contains(polluted),"migration preserves notification and cloud archive routes");
            archive=new OfflineArchive(getTargetContext());
            OfflineArchive.Account retained=archive.forAddress(polluted);
            check(retained!=null&&"preserved-offline".equals(archive.appearance(retained).getString("fixture")),"migration preserves production offline database");
            archive.close();

            if("removal".equals(options.getString("scope"))) {
                cloudDisplayPreferences();cloudRemoval(direct);writePassed();return;
            }

            // Check the shared list and native home presentation.
            check(keys().subList(0,3).equals(Arrays.asList(CloudNative.A,direct,CloudNative.B)),"mixed cloud and direct recent ordering");
            check(card(CloudNative.C)!=null&&card(CloudNative.D)!=null&&card("cloud:fixture-profile:unpaired")==null,"default hide retains disabled and unknown paired computers");
            Button scan=(Button)label(app.getWindow().getDecorView(),"扫码连接电脑");
            View heading=label(app.getWindow().getDecorView(),"我的电脑");
            check(scan!=null&&heading!=null&&screenTop(scan)<screenTop(heading),"connect actions appear before computer list");
            String cloudEntryText=app.L("云服务");
            Button cloudEntry=(Button)label(app.getWindow().getDecorView(),cloudEntryText);
            check(cloudEntry!=null&&label(app.getWindow().getDecorView(),"国内直连最佳")==null,"home cloud service shows only its title");
            LinearLayout primary=(LinearLayout)scan.getParent();
            check(cloudEntry.getParent()==primary&&primary.getChildAt(0)==cloudEntry&&((ViewGroup)primary.getParent()).getChildAt(0)==primary&&screenTop(cloudEntry)<screenTop(scan),"cloud service is first in the shared connection card");
            check(views(app.getWindow().getDecorView()).stream().filter(view->view instanceof TextView&&((TextView)view).getText().toString().equals(cloudEntryText)).count()==1,"home has one cloud service entry");
            android.graphics.drawable.RippleDrawable cloudFace=(android.graphics.drawable.RippleDrawable)cloudEntry.getBackground(),scanFace=(android.graphics.drawable.RippleDrawable)scan.getBackground();
            android.graphics.drawable.GradientDrawable cloudShape=(android.graphics.drawable.GradientDrawable)cloudFace.getDrawable(0),scanShape=(android.graphics.drawable.GradientDrawable)scanFace.getDrawable(0);
            check(cloudShape.getColor().getDefaultColor()==scanShape.getColor().getDefaultColor(),"cloud service matches the scan button background in the current theme");
            check(cloudEntry.getCurrentTextColor()==scan.getCurrentTextColor(),"cloud service matches the scan button foreground in the current theme");
            check(cloudShape.getCornerRadius()==scanShape.getCornerRadius(),"cloud service matches the scan button corners");
            check(cloudEntry.getWidth()==scan.getWidth()&&cloudEntry.getHeight()==scan.getHeight()&&cloudEntry.getLeft()==scan.getLeft()&&cloudEntry.getRight()==scan.getRight(),"cloud and scan have equal actual bounds and horizontal alignment");
            check(cloudEntry.getPaddingLeft()==scan.getPaddingLeft()&&cloudEntry.getPaddingTop()==scan.getPaddingTop()&&cloudEntry.getPaddingRight()==scan.getPaddingRight()&&cloudEntry.getPaddingBottom()==scan.getPaddingBottom(),"cloud and scan have equal content insets");
            check(cloudEntry.getGravity()==Gravity.CENTER&&scan.getGravity()==Gravity.CENTER,"cloud and scan use the same centered content layout");
            check(cloudEntry.getTextSize()==scan.getTextSize()&&cloudEntry.getTypeface().equals(scan.getTypeface())&&cloudEntry.getMinHeight()==scan.getMinHeight(),"cloud and scan have the same type and minimum height");
            check(scan.getTop()-cloudEntry.getBottom()==app.dp(8),"primary entries retain the shared spacing");
            for(Button entry:Arrays.asList(cloudEntry,scan)) {
                check(Arrays.stream(entry.getCompoundDrawablesRelative()).allMatch(Objects::isNull),"primary entry has no icon or arrow "+entry.getText());
                android.text.Layout textLayout=entry.getLayout();
                for(int line=0;line<textLayout.getLineCount();line++)check(Math.abs(textLayout.getLineLeft(line)+textLayout.getLineRight(line)-textLayout.getWidth())<=1,"primary text line is horizontally centered "+entry.getText()+" "+line);
                check(entry.getHeight()>=textLayout.getHeight()+entry.getCompoundPaddingTop()+entry.getCompoundPaddingBottom()&&entry.getEllipsize()==null,"primary label remains fully visible "+entry.getText());
                check(entry.isClickable()&&entry.isFocusable()&&Button.class.getName().contentEquals(entry.getAccessibilityClassName()),"primary entry preserves button accessibility "+entry.getText());
            }
            int equalHeight=cloudEntry.getHeight(),primaryHeight=primary.getHeight();
            runOnMainSync(primary::requestLayout);
            until(()->!primary.isLayoutRequested());
            check(cloudEntry.getHeight()==equalHeight&&scan.getHeight()==equalHeight&&primary.getHeight()==primaryHeight&&!primary.isLayoutRequested(),"equal button heights remain stable after a fresh measure");
            JSONObject connectionLayout=new JSONObject().put("cloud",connectionGeometry(cloudEntry)).put("scan",connectionGeometry(scan));
            try(FileWriter writer=new FileWriter(new File(output,"connection-layout.json"))) {
                writer.write(connectionLayout.toString(2));
            }
            check(((TextView)label(app.getWindow().getDecorView(),"输入网关地址")).getLineCount()<=2&&((TextView)label(app.getWindow().getDecorView(),"DSH Mobile")).getLineCount()<=2,"alternative connection labels stay within two lines");
            check(label(app.getWindow().getDecorView(),"电脑上的工作，\n带在身边。")!=null&&label(app.getWindow().getDecorView(),"继续聊天、查看结果，让电脑替你运行。")!=null,"paired home retains the original introduction");
            assertCardLayout(CloudNative.A,"管理云服务");
            assertCardLayout(direct,"管理这台电脑");
            check(label(card(CloudNative.A),"连接")==null&&label(card(CloudNative.A),"扫码配对")==null,"cloud card has no duplicate connection button");
            check(label(card(CloudNative.B),app.L("离线")+" · "+app.L("已配对"))!=null&&label(card(CloudNative.D),app.L("状态未知")+" · "+app.L("已配对"))!=null&&label(card(CloudNative.C),app.L("在线")+" · "+app.L("已配对 · 连接已关闭"))!=null,"online offline unknown disabled state labels");
            capture("home-top");
            reveal(card(CloudNative.A));
            capture("home-first-cards");
            HorizontalScrollView agents=(HorizontalScrollView)((LinearLayout)((LinearLayout)card(CloudNative.A)).getChildAt(0)).getChildAt(1);
            runOnMainSync(()->agents.scrollTo(agents.getChildAt(0).getWidth(),0));
            waitForIdleSync();
            View lastAgent=((LinearLayout)agents.getChildAt(0)).getChildAt(4);
            android.graphics.Rect visible=new android.graphics.Rect();
            check(lastAgent.getGlobalVisibleRect(visible)&&visible.width()>=app.dp(48),"horizontal Agent strip reveals the fifth complete touch target");
            capture("home-agents-end");
            reveal(card(direct));
            capture("home-direct-card");
            scroll(app.getWindow().getDecorView(),true);
            capture("home-lower");
            scroll(app.getWindow().getDecorView(),false);
            assertTextFits(app.getWindow().getDecorView());

            tap(cloudEntry);
            CloudComputers cloudEntryOwner=(CloudComputers)field(app,"cloud");
            until(()->field(cloudEntryOwner,"page")!=null);
            CloudServicePage cloudEntryPage=(CloudServicePage)field(cloudEntryOwner,"page");
            check(cloudEntryPage.isShowing()&&CloudNative.opens==0,"cloud entry opens account management without connecting a computer");
            runOnMainSync(cloudEntryPage::dismiss);

            // The visible action rows keep the existing native operations accessible.
            reveal(card(CloudNative.A));
            tap(label(card(CloudNative.A),"重命名"));
            waitForIdleSync();
            check(activeText(CloudNative.NAME)&&activeText("保存"),"visible cloud rename opens the existing editor");
            clickActive("取消");
            tap(label(card(CloudNative.A),"管理"));
            waitForIdleSync();
            check(activeText("重新配对")&&activeText("管理云服务"),"visible cloud management retains the pairing menu");
            clickActive("管理云服务");
            CloudComputers actionsCloud=(CloudComputers)field(app,"cloud");
            until(()->field(actionsCloud,"page")!=null);
            CloudServicePage actionsPage=(CloudServicePage)field(actionsCloud,"page");
            check(actionsPage!=null&&actionsPage.isShowing(),"visible cloud management opens the full service directory");
            runOnMainSync(actionsPage::dismiss);
            reveal(card(direct));
            tap(label(card(direct),"重命名"));
            waitForIdleSync();
            check(activeText("重命名电脑"),"visible direct rename opens the existing editor");
            clickActive("取消");
            tap(label(card(direct),"管理"));
            waitForIdleSync();
            check(activeText("移除此电脑")&&activeText("保存"),"visible direct management opens the existing channel controls");
            sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
            waitForIdleSync();
            check(CloudNative.opens==0,"card management controls do not start a connection");

            if("home".equals(options.getString("scope"))) {
                writePassed();
                return;
            }

            // Verify the complete cloud directory and its existing pairing flow.
            runOnMainSync(app::cloudAccount);
            waitForIdleSync();
            CloudComputers cloud=(CloudComputers)field(app,"cloud");
            final CloudServicePage page=(CloudServicePage)field(cloud,"page");
            check(label(page.getWindow().getDecorView(),"未配对电脑")!=null&&label(page.getWindow().getDecorView(),"待配对电脑")!=null&&label(page.getWindow().getDecorView(),"已撤销电脑")!=null,"cloud service directory retains every device while home hides unpaired");
            capture("cloud-directory-top");
            scroll(page.getWindow().getDecorView(),true);
            capture("cloud-directory-lower");
            View unpaired=label(page.getWindow().getDecorView(),"未配对电脑");
            runOnMainSync(()->((View)unpaired.getParent().getParent()).performClick());
            waitForIdleSync();
            android.view.accessibility.AccessibilityNodeInfo root=getUiAutomation().getRootInActiveWindow();
            List<android.view.accessibility.AccessibilityNodeInfo> buttons=root.findAccessibilityNodeInfosByText(app.L("继续"));
            check(!buttons.isEmpty(),"unpaired cloud directory card starts pairing");
            buttons.get(0).performAction(android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK);
            until(()->CloudNative.pairRequests==1);
            sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
            waitForIdleSync();
            scroll(page.getWindow().getDecorView(),false);
            View toggle=label(page.getWindow().getDecorView(),"隐藏未配对设备");
            View toggleRow=(View)toggle.getParent().getParent();
            runOnMainSync(toggleRow::performClick);
            waitForIdleSync();
            check(!cloud.hideUnpaired()&&card("cloud:fixture-profile:unpaired")!=null,"local hide toggle restores unpaired home cards");
            runOnMainSync(toggleRow::performClick);
            waitForIdleSync();
            check(cloud.hideUnpaired()&&card("cloud:fixture-profile:unpaired")==null&&CloudNative.destructiveCalls==0,"local hide toggle preserves all server devices and permissions");
            final int beforeRefresh=CloudNative.devicesRequests;
            View refresh=label(page.getWindow().getDecorView(),"刷新状态");
            runOnMainSync(()->((View)refresh.getParent().getParent()).performClick());
            until(()->CloudNative.devicesRequests>beforeRefresh&&!Boolean.TRUE.equals(field(cloud,"directoryPending")));
            check(label(page.getWindow().getDecorView(),"未配对电脑")!=null,"cloud directory refresh keeps unpaired pairing entries");

            // Refreshes preserve the active sign-in fields and their draft.
            View add=label(page.getWindow().getDecorView(),"添加云服务");
            runOnMainSync(()->((View)add.getParent().getParent()).performClick());
            waitForIdleSync();
            List<EditText> inputs=new ArrayList<>();
            for(View view:views(page.getWindow().getDecorView()))if(view instanceof EditText&&view.isShown())inputs.add((EditText)view);
            check(inputs.size()==2,"official sign-in shows account and password inputs");
            for(EditText input:inputs)check(input.getWidth()>0&&input.getHeight()/app.getResources().getDisplayMetrics().density>=48&&input.getBackground() instanceof android.graphics.drawable.StateListDrawable,"visible bounded input "+input.getContentDescription());
            EditText account=inputs.get(0);
            runOnMainSync(()->account.setText("draft@example.invalid"));
            final int beforeFormRefresh=CloudNative.devicesRequests;
            runOnMainSync(cloud::refreshDirectory);
            until(()->CloudNative.devicesRequests>beforeFormRefresh&&!Boolean.TRUE.equals(field(cloud,"directoryPending")));
            check(account.isAttachedToWindow()&&"draft@example.invalid".contentEquals(account.getText()),"cloud refresh preserves active sign-in form and draft");
            capture("sign-in");
            EditText password=inputs.get(inputs.size()-1);
            runOnMainSync(()-> {
                password.requestFocus();
                ((android.view.inputmethod.InputMethodManager)app.getSystemService(Context.INPUT_METHOD_SERVICE)).showSoftInput(password,android.view.inputmethod.InputMethodManager.SHOW_IMPLICIT);
            });
            waitForIdleSync();
            capture("password-focused");
            sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
            CloudServicePage activePage=page;
            runOnMainSync(activePage::dismiss);
            home();

            // The actual provider icon must open the exact cloud account with a native grant.
            View provider=null;
            for(View view:views(card(CloudNative.A)))if(view instanceof ImageButton&&view.getContentDescription()!=null&&view.getContentDescription().toString().startsWith("Codex ·")) {
                provider=view;
                break;
            }
            check(provider!=null,"production cloud provider icon exists");
            tap(provider);
            until(()->prefs.getLong("recent-connected:"+CloudNative.A,0)>300000);
            long cloudTime=prefs.getLong("recent-connected:"+CloudNative.A,0);
            check(CloudNative.opens==1&&"fixture-profile".equals(CloudNative.lastProfile)&&"binding-a".equals(CloudNative.lastBinding),"provider icon reopens exact cloud account and binding");
            check(!prefs.getStringSet("origins",Collections.emptySet()).contains(CloudNative.A)&&CloudNative.grantedAuth>0,"provider icon retains native loopback grant and direct storage isolation");
            runOnMainSync(app::rememberConnection);
            waitForIdleSync();
            check(prefs.getLong("recent-connected:"+CloudNative.A,0)==cloudTime,"passive cloud authentication does not update recency");
            until(()->CloudNative.requests.stream().anyMatch(request->request.startsWith("/?client=codex ")));
            check(CloudNative.opens==1,"Agent icon opens its provider once without a card connection");
            home();
            final int beforeCardOpen=CloudNative.opens;
            final long beforeCardTime=cloudTime;
            tap(((LinearLayout)((LinearLayout)card(CloudNative.A)).getChildAt(0)).getChildAt(0));
            until(()->CloudNative.opens==beforeCardOpen+1&&prefs.getLong("recent-connected:"+CloudNative.A,0)>beforeCardTime);
            cloudTime=prefs.getLong("recent-connected:"+CloudNative.A,0);
            check("fixture-profile".equals(CloudNative.lastProfile)&&"binding-a".equals(CloudNative.lastBinding),"whole cloud card opens the exact binding once");

            // Successful user connections reorder the same list.
            home();
            runOnMainSync(()->CookieManager.getInstance().setCookie(direct+"/","codex_mobile_session="+CloudNative.repeat('e',43)+"; Path=/; HttpOnly"));
            waitForIdleSync();
            View directCard=card(direct);
            runOnMainSync(directCard::performClick);
            until(()->prefs.getLong("recent-connected:"+direct,0)>200000);
            long directTime=prefs.getLong("recent-connected:"+direct,0);
            result.put("directSuccessTime",directTime);
            check(directTime>=cloudTime,"successful user direct connection moves above cloud");
            home();
            check(keys().get(0).equals(direct),"successful direct card precedes cloud in the shared list");

            // A main-frame HTTP failure may precede the started callback.
            CloudNative.documentStatus=503;
            int failures=CloudNative.failedDocuments;
            runOnMainSync(()-> {
                card(direct).performClick();
                traceWebCallbacks();
            });
            until(()->CloudNative.failedDocuments>failures&&field(app,"connectionError")!=null);
            SystemClock.sleep(300);
            waitForIdleSync();
            result.put("httpFailureCallbacks",new JSONArray(CloudNative.requests));
            result.put("directFailureTime",prefs.getLong("recent-connected:"+direct,0)).put("failurePageReady",field(app,"pageReady")).put("failureNavigationFailed",field(app,"navigationFailed")).put("failureRecentDocumentFailed",field(app,"recentDocumentFailed"));
            check(prefs.getLong("recent-connected:"+direct,0)==directTime,"failed user connection does not update recency");

            // Authentication failures and automatic restoration must preserve recency.
            CloudNative.documentStatus=200;
            CloudNative.authenticated=false;
            home();
            final int beforeUnauthenticated=CloudNative.authRequests;
            runOnMainSync(card(direct)::performClick);
            until(()->CloudNative.authRequests>beforeUnauthenticated);
            SystemClock.sleep(300);
            waitForIdleSync();
            check(prefs.getLong("recent-connected:"+direct,0)==directTime,"unauthenticated connection does not update recency");
            CloudNative.authenticated=true;
            home();
            prefs.edit().putString("last-cloud-view",new JSONObject().put("profile","fixture-profile").put("binding","binding-a").put("name","研究工作站").toString()).apply();
            CloudComputers restoreCloud=(CloudComputers)field(app,"cloud");
            runOnMainSync(restoreCloud::restore);
            until(()->!restoreCloud.isOpening()&&Boolean.TRUE.equals(field(app,"pageReady")));
            SystemClock.sleep(300);
            waitForIdleSync();
            check(prefs.getLong("recent-connected:"+CloudNative.A,0)==cloudTime,"automatic cloud restoration does not update recency");
            runOnMainSync(()-> {
                CloudNotificationSources.retry();
                CloudNotificationSources.configure(app,true,()-> {
                });
            });
            waitForIdleSync();
            check(prefs.getLong("recent-connected:"+CloudNative.A,0)==cloudTime&&prefs.getLong("recent-connected:"+direct,0)==directTime,"notification source refresh preserves connection recency");
            home();
            CloudComputers directRestoreCloud=(CloudComputers)field(app,"cloud");
            runOnMainSync(()-> {
                directRestoreCloud.selectDirect();
                app.finish();
            });
            app=(MainActivity)startActivitySync(new Intent(getTargetContext(),MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            waitForIdleSync();
            until(()->Boolean.TRUE.equals(field(app,"pageReady")));
            SystemClock.sleep(300);
            check(prefs.getLong("recent-connected:"+direct,0)==directTime,"automatic direct restoration does not update recency");

            // DSH reports success back from its separate WebView process.
            String dshUrl=direct+"/?auth=synthetic-fixture";
            String dshId=DshMobileStore.save(app,dshUrl);
            CloudNative.documentStatus=503;
            final int beforeDshFailure=CloudNative.failedDocuments;
            runOnMainSync(()->app.openDsh(dshId,dshUrl));
            until(()->CloudNative.failedDocuments>beforeDshFailure);
            SystemClock.sleep(500);
            sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
            until(()->label(app.getWindow().getDecorView(),"我的电脑")!=null);
            check(prefs.getLong("recent-connected:dsh:"+dshId,0)==0,"failed DSH document does not update recency");
            CloudNative.documentStatus=200;
            final int beforeDshSuccess=CloudNative.successfulDocuments;
            runOnMainSync(()->app.openDsh(dshId,dshUrl));
            until(()->CloudNative.successfulDocuments>beforeDshSuccess);
            SystemClock.sleep(500);
            sendKeyDownUpSync(KeyEvent.KEYCODE_BACK);
            until(()->prefs.getLong("recent-connected:dsh:"+dshId,0)>0);
            check(prefs.getLong("recent-connected:dsh:"+dshId,0)>0,"successful DSH retry records its connection time");
            writePassed();
        }
        catch(Throwable error) {
            try {
                result.put("status","failed").put("failure",error.toString()).put("requests",new JSONArray(CloudNative.requests)).put("recentAtFailure",app.prefs.getAll().toString()).put("pageReady",field(app,"pageReady")).put("navigationFailed",field(app,"navigationFailed")).put("recentDocumentFailed",field(app,"recentDocumentFailed"));
                if(output!=null)capture("failure");
                if(output!=null)try(FileWriter writer=new FileWriter(new File(output,"result.json"))) {
                    writer.write(result.toString(2));
                }
            }
            catch(Exception ignored) {
            }
            Bundle report=new Bundle();
            report.putString("failure",error.toString());
            finish(1,report);
        }
    }
    private void writePassed()throws Exception {
        result.put("status","passed");
        try(FileWriter writer=new FileWriter(new File(output,"result.json"))) {
            writer.write(result.toString(2));
        }
        runOnMainSync(app::home);
        Bundle report=new Bundle();
        report.putString("result","PASS");
        report.putString("output",output.toString());
        finish(0,report);
    }
}
/** The only replacement is the cloud account boundary. All UI and routing code is production. */
final class CloudNative {
    static final String A=archive('a'),B=archive('b'),C=archive('c'),D=archive('d'),E=archive('e');
    static final String NAME="研究工作站 · 上海办公室 Mac Studio";
    static volatile int opens,pairRequests,devicesRequests,destructiveCalls,authRequests,grantedAuth,failedDocuments,successfulDocuments,documentStatus=200;
    static volatile boolean authenticated=true;
    static boolean extraProfile,failForget;
    static int forgetAttempts;
    static final Set<String> forgotten=new HashSet<>();
    static String lastProfile,lastBinding;
    static final java.util.concurrent.ConcurrentLinkedQueue<String> requests=new java.util.concurrent.ConcurrentLinkedQueue<>();
    private static ServerSocket server;
    static AndroidCloudDownloadFixture downloadFixture;
    static String displayGateway="";
    CloudNative(Context context) {
    }
    static void networkChanged() {}
    static String diagnostics() { return "[]"; }
    static String repeat(char value,int count) {
        char[] chars=new char[count];
        Arrays.fill(chars,value);
        return new String(chars);
    }
    static String archive(char value) {
        return "https://"+repeat(value,64)+".cloud.codexbridge.invalid";
    }
    static String base() {
        return "http://127.0.0.1:"+server.getLocalPort();
    }
    static void start()throws Exception {
        server=new ServerSocket(0,20,InetAddress.getByName("127.0.0.1"));
        Thread listener=new Thread(()-> {
            while(!server.isClosed())try {
                Socket socket=server.accept();
                Thread client=new Thread(()->serve(socket));
                client.setDaemon(true);
                client.start();
            }
            catch(Exception ignored) {
            }
        });
        listener.setDaemon(true);
        listener.start();
    }
    private static void serve(Socket socket) {
        try(Socket client=socket) {
            client.setSoTimeout(3000);
            BufferedReader input=new BufferedReader(new InputStreamReader(client.getInputStream(),"UTF-8"));
            String request=input.readLine();
            if(request==null)return;
            String path=request.split(" ")[1],line;
            boolean grant=false;
            String cookie="none";
            String range="";
            while((line=input.readLine())!=null&&!line.isEmpty()){
                if(line.equalsIgnoreCase("X-CMB-Cloud-View: "+repeat('9',32)))grant=true;
                if(line.regionMatches(true,0,"Cookie:",0,7)){if(line.contains("bridge_dev_web_client=fixture"))cookie="web";else if(line.contains("codex_mobile_session=fixture"))cookie="paired";}
                if(line.regionMatches(true,0,"Range:",0,6))range=line.substring(6).trim();
            }
            if(downloadFixture!=null&&downloadFixture.serve(path,grant,cookie,range,client.getOutputStream()))return;
            boolean auth=path.equals("/api/auth"),api=path.startsWith("/api/");
            int status=api?200:documentStatus;
            requests.add(path+" "+status+" grant="+grant);
            if(auth) {
                authRequests++;
                if(grant)grantedAuth++;
            }
            if(!api&&status>=400)failedDocuments++;
            if(!api&&status==200)successfulDocuments++;
            String body=auth?"{\"authenticated\":"+authenticated+",\"cookieName\":\"codex_mobile_session\",\"csrf\":\"fixture\"}":api?"{\"enabled\":true,\"events\":[],\"clients\":[],\"streamId\":\"fixture\",\"cursor\":0}":"<!doctype html><meta name='viewport' content='width=device-width'><title>Fixture</title><main id='app'>Connected fixture</main>";
            if(auth&&!displayGateway.isEmpty())body=new JSONObject(body).put("displayPreferences",new JSONObject().put("version",1).put("gatewayId",displayGateway)).toString();
            byte[] bytes=body.getBytes("UTF-8");
            OutputStream out=client.getOutputStream();
            out.write(("HTTP/1.1 "+status+" "+(status==200?"OK":"Unavailable")+"\r\nContent-Type: "+(api?"application/json":"text/html")+"; charset=utf-8\r\nContent-Length: "+bytes.length+"\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n").getBytes("UTF-8"));
            out.write(bytes);
            out.flush();
        }
        catch(Exception ignored) {
        }
    }
    static JSONObject device(String id,String name,String status,Object online,String archive)throws Exception {
        JSONObject gateway=new JSONObject().put("id",id).put("online",online),row=new JSONObject().put("profile","fixture-profile").put("binding_id","binding-"+id).put("name",name).put("status",status).put("sourceKind","official").put("sourceLogin","research@example.invalid").put("gateway",gateway);
        if(archive!=null)row.put("archiveOrigin",archive);
        return row;
    }
    static JSONObject directory()throws Exception {
        JSONArray devices=new JSONArray().put(device("a",NAME,"active",true,A)).put(device("b","离线云电脑","active",false,B)).put(device("c","连接关闭的电脑","disabled",true,C)).put(device("d","状态待确认的电脑","active",JSONObject.NULL,D)).put(device("unpaired","未配对电脑","unpaired",true,null)).put(device("pending","待配对电脑","pending",true,null)).put(device("revoked","已撤销电脑","revoked",true,null));
        JSONArray profiles=new JSONArray().put(new JSONObject().put("id","fixture-profile").put("serverType","official").put("login","research@example.invalid"));
        if(extraProfile){profiles.put(new JSONObject().put("id","other-profile").put("serverType","custom").put("customOrigin","https://other.invalid").put("login","other@example.invalid"));devices.put(device("a","Other account computer","active",true,E).put("profile","other-profile"));}
        for(int i=0;i<devices.length();i++){JSONObject row=devices.getJSONObject(i);if(forgotten.contains(row.getString("profile")+"\n"+row.getString("binding_id")))row.remove("archiveOrigin");}
        return new JSONObject().put("profiles",profiles).put("devices",devices).put("errors",new JSONArray());
    }
    static String sources()throws Exception {
        if(forgotten.contains("fixture-profile\nbinding-a"))return "{\"sources\":[]}";
        return new JSONObject().put("sources",new JSONArray().put(new JSONObject().put("profile","fixture-profile").put("binding","binding-a").put("name",NAME).put("archiveOrigin",A).put("entry",base()+"/#cmb-cloud="+repeat('9',32)).put("authority",repeat('9',32)))).toString();
    }
    static void call(Context context,JSONObject command,java.util.function.Consumer<JSONObject> done,java.util.function.Consumer<String> failed) {
        new Handler(Looper.getMainLooper()).post(()-> {
            try {
                done.accept(new CloudNative(context).run(command));
            }
            catch(Exception error) {
                failed.accept(error.toString());
            }
        });
    }
    JSONObject run(JSONObject command)throws Exception {
        String op=command.optString("op");
        if(op.equals("forgetBinding")){
            forgetAttempts++;if(failForget)throw new IOException("Fixture local write failed");
            String profile=command.getString("profile"),binding=command.getString("binding");
            JSONArray devices=directory().getJSONArray("devices");
            for(int i=0;i<devices.length();i++){
                JSONObject row=devices.getJSONObject(i);
                if(profile.equals(row.getString("profile"))&&binding.equals(row.getString("binding_id"))&&command.getString("gateway").equals(row.getJSONObject("gateway").getString("id"))){forgotten.add(profile+"\n"+binding);return new JSONObject().put("profile",profile).put("binding",binding).put("archiveOrigin",row.getString("archiveOrigin"));}
            }
            throw new IOException("Fixture target mismatch");
        }
        if(Arrays.asList("remove","logout","pair").contains(op))destructiveCalls++;
        if(op.equals("open")) {
            opens++;
            lastProfile=command.optString("profile");
            lastBinding=command.optString("binding");
            return new JSONObject().put("entry",base()+"/#cmb-cloud="+repeat('9',32)).put("authority",repeat('9',32)).put("archiveOrigin",A).put("name",NAME);
        }
        if(op.equals("requestPairing")) {
            pairRequests++;
            return new JSONObject().put("binding","new-binding");
        }
        if(op.equals("notificationSources"))return new JSONObject(sources());
        if(op.equals("profiles")||op.equals("devices")) {
            if(op.equals("devices"))devicesRequests++;
            return directory();
        }
        return new JSONObject();
    }
}
