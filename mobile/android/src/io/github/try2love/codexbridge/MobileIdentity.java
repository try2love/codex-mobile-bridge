package io.github.try2love.codexbridge;

import android.content.Context;

/** WebView and native notification requests describe the same installed App. */
final class MobileIdentity {
 static String model(){
  String brand=android.os.Build.MANUFACTURER.trim(), model=android.os.Build.MODEL.trim();
  return model.regionMatches(true,0,brand,0,brand.length())?model:(brand+" "+model).trim();
 }
 static String userAgent(Context context){
  try{
   android.content.pm.PackageInfo info=context.getPackageManager().getPackageInfo(context.getPackageName(),0);
   String model=model();
   return "BridgeMobile/"+info.versionName+"-Android BridgeModel/"+java.net.URLEncoder.encode(model,"UTF-8").replace("+","%20")+
       " BridgeOS/"+android.os.Build.VERSION.RELEASE+" BridgeBuild/"+(android.os.Build.VERSION.SDK_INT>=28?info.getLongVersionCode():info.versionCode);
  }catch(android.content.pm.PackageManager.NameNotFoundException|java.io.UnsupportedEncodingException unavailable){return "BridgeMobile/0.1-Android";}
 }
}
