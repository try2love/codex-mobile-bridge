package io.github.try2love.codexbridge;

import org.json.*;

/** A release is public metadata, never a task event or an arbitrary download URL. */
final class AppUpdateNotice {
 static MobileRelease select(JSONObject snapshot,String current){
  if(snapshot==null||snapshot.optInt("schema")!=1)return null;
  JSONArray rows=snapshot.optJSONArray("releases");if(rows==null||rows.length()>2)return null;
  MobileRelease latest=null;
  for(int i=0;i<rows.length();i++){
   JSONObject row=rows.optJSONObject(i);if(row==null)continue;
   MobileRelease candidate=decode(row);
   if(candidate==null||!MobileRelease.eligible(current,"v"+candidate.version,false,row.optBoolean("prerelease",true),MobileRelease.asset(candidate.version),candidate.download))continue;
   if(latest==null||MobileRelease.compare(candidate.version,latest.version)>0)latest=candidate;
  }
  return latest;
 }
 static MobileRelease decode(JSONObject value){
  if(value==null)return null;
  try{
   if(!(value.get("version") instanceof String)||!(value.get("notes") instanceof String)||!(value.get("sha256") instanceof String))return null;
   String version=value.getString("version"),notes=value.getString("notes"),digest=value.getString("sha256");
   Object size=value.get("size");
   if(version.length()>80||notes.length()>12000||!(size instanceof Number)||((Number)size).doubleValue()!=((Number)size).longValue())return null;
   MobileRelease.channel(version);
   MobileRelease release=new MobileRelease(version,notes,((Number)size).longValue(),digest);
   return release.size>0&&release.size<=MobileRelease.MAX_SIZE&&release.sha256!=null?release:null;
  }catch(Exception invalid){return null;}
 }
 static JSONObject encode(MobileRelease release)throws JSONException{
  return new JSONObject().put("version",release.version).put("notes",release.notes).put("size",release.size).put("sha256",release.sha256);
 }
 static boolean pending(MobileRelease release,String current,String shown,String skipped){
  return release!=null&&MobileRelease.compare(release.version,current)>0&&!release.version.equals(shown)&&!release.version.equals(skipped);
 }
}
