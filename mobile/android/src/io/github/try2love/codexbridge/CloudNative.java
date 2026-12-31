package io.github.try2love.codexbridge;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.AtomicFile;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.util.Arrays;
import javax.crypto.*;
import javax.crypto.spec.GCMParameterSpec;
import org.json.JSONObject;

/** Loaded only after explicit cloud enrollment or opening an enrolled account. */
final class CloudNative {
    private static final java.util.concurrent.ExecutorService queue=java.util.concurrent.Executors.newSingleThreadExecutor();
    private static volatile CloudNative client;
    static void networkChanged(){CloudDiagnostics.record("network.native","dispatch",0);CloudNative current=client;if(current!=null)current.networkChangedNative();}
    static String diagnostics(){CloudNative current=client;return current==null?"[]":current.diagnosticsNative();}
    static void call(Context context,JSONObject command,java.util.function.Consumer<JSONObject> done,java.util.function.Consumer<String> failed){
        long queued=System.nanoTime();String operation=command.optString("op");
        CloudDiagnostics.record("native."+operation,"queued",0);
        queue.execute(()->{
            CloudDiagnostics.record("native."+operation,"start",java.util.concurrent.TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-queued));
            try{
                if(client==null&&"close".equals(command.optString("op"))){new android.os.Handler(android.os.Looper.getMainLooper()).post(()->done.accept(new JSONObject()));return;}
                if(client==null)client=new CloudNative(context.getApplicationContext());
                JSONObject result=client.run(command);
                CloudDiagnostics.record("native."+operation,"done",java.util.concurrent.TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-queued));
                new android.os.Handler(android.os.Looper.getMainLooper()).post(()->done.accept(result));
            }catch(Exception|LinkageError error){
                CloudDiagnostics.record("native."+operation,"failed",java.util.concurrent.TimeUnit.NANOSECONDS.toMillis(System.nanoTime()-queued));
                String message=error.getMessage()==null?"云服务不可用":error.getMessage();
                new android.os.Handler(android.os.Looper.getMainLooper()).post(()->failed.accept(message));
            }
        });
    }
    // Use the same serializer as cloud-account mutations. Only worker threads
    // may wait here, and creating a route performs no network I/O.
    static JSONObject direct(Context context,JSONObject command)throws Exception{
        return queue.submit(()->{
            if(client==null)client=new CloudNative(context.getApplicationContext());
            return client.run(command);
        }).get(12,java.util.concurrent.TimeUnit.SECONDS);
    }
    private static final String ALIAS="cmb-cloud-account-v1";
    private final AtomicFile file;
    private final File stateRoot;
    private final SecretKey key;
    CloudNative(Context context) throws Exception {
        loadTransport(context);
        CloudDiagnostics.initialize(context);enableDiagnosticsNative(CloudDiagnostics.enabled);
        stateRoot=new File(context.getNoBackupFilesDir(),"cloud-state-v1");
        file=new AtomicFile(new File(context.getNoBackupFilesDir(),"cloud-account-v1"));
        KeyStore keys=KeyStore.getInstance("AndroidKeyStore");keys.load(null);
        SecretKey prior=(SecretKey)keys.getKey(ALIAS,null);
        if(prior==null){
            if(file.getBaseFile().exists())throw new IllegalStateException("云登录密钥不可用");
            KeyGenerator g=KeyGenerator.getInstance("AES","AndroidKeyStore");
            g.init(new KeyGenParameterSpec.Builder(ALIAS,KeyProperties.PURPOSE_ENCRYPT|KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes("GCM").setEncryptionPaddings("NoPadding").build());
            prior=g.generateKey();
        }
        key=prior;
    }
    private native void networkChangedNative();
    private native void enableDiagnosticsNative(boolean enabled);
    private native String diagnosticsNative();
    private static boolean ready;
    static synchronized void loadTransport(Context context) {
        if (ready) return;
        System.loadLibrary("cmb_cloud");
        System.loadLibrary("cmb_cloud_android");
        initializeTls(context.getApplicationContext());
        ready = true;
    }
    private static native void initializeTls(Context app);
    private native byte[] dispatch(byte[] request,byte[] saved);
    private boolean saveState(byte[] value){
        FileOutputStream out=null;
        try{
            Cipher c=Cipher.getInstance("AES/GCM/NoPadding");c.init(Cipher.ENCRYPT_MODE,key);
            byte[] iv=c.getIV();if(iv.length!=12)return false;
            out=file.startWrite();out.write(iv);out.write(c.doFinal(value));file.finishWrite(out);return true;
        }catch(Exception e){if(out!=null)file.failWrite(out);return false;}
        finally{Arrays.fill(value,(byte)0);}
    }
    JSONObject run(JSONObject cmd)throws Exception{
        byte[] state=new byte[0];
        if(file.getBaseFile().exists()){
            byte[] sealed=file.readFully();
            Cipher c=Cipher.getInstance("AES/GCM/NoPadding");c.init(Cipher.DECRYPT_MODE,key,new GCMParameterSpec(128,sealed,0,12));
            state=c.doFinal(sealed,12,sealed.length-12);
        }
        cmd.put("stateRoot",stateRoot.getAbsolutePath());
        cmd.put("deviceModel",MobileIdentity.model());
        byte[] input=cmd.toString().getBytes(StandardCharsets.UTF_8);
        try{
            byte[] result=dispatch(input,state);
            if(result==null)throw new IllegalStateException("云服务不可用");
            JSONObject response=new JSONObject(new String(result,StandardCharsets.UTF_8));
            if(!response.optBoolean("ok"))throw new IllegalStateException(response.optString("error","云操作未完成"));
            return response.getJSONObject("result");
        }finally{cmd.remove("password");Arrays.fill(input,(byte)0);Arrays.fill(state,(byte)0);}
    }
}
