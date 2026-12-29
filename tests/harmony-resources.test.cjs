'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const {execFileSync}=require('node:child_process'),{stripTypeScriptTypes}=require('node:module');
test('Harmony prepares the shared phone scripts and serves the complete offline shell from an exact allowlist',()=>{
 fs.mkdirSync('.tmp',{recursive:true});const temporary=fs.mkdtempSync('.tmp/harmony-resource-test-');
 try{
  execFileSync('python3',['-X','utf8','-B','scripts/prepare-harmony.py','--destination',temporary],{env:{...process.env,PYTHONDONTWRITEBYTECODE:'1'},stdio:'pipe'});
  for(const name of ['channel-link.js','mobile-ui.js','mobile-clipboard.js','mobile-system-bars.js','mobile-offline.js'])
   assert.deepEqual(fs.readFileSync(path.join(temporary,name)),fs.readFileSync('mobile/shared/web/'+name));
  assert.equal(fs.existsSync(path.join(temporary,'mobile-session.js')),false);
  for(const [source,name] of [['LICENSE','LICENSE'],['NOTICE','NOTICE'],['mobile/NOTICE.md','Mobile-NOTICE.md'],['mobile/shared/cloud/LICENSE.upstream','LICENSE.upstream'],['native/bridge-vnt/vendor/vnt-core/LICENSE','VNT-Apache-2.0.txt']])
   assert.deepEqual(fs.readFileSync(path.join(temporary,'licenses',name)),fs.readFileSync(source));
  for(const [mode,folder] of [['light','values'],['dark','values-night']]){
   const palette=JSON.parse(fs.readFileSync(path.join(temporary,'ui',mode+'.json'))),source=fs.readFileSync('mobile/android/res/'+folder+'/colors.xml','utf8');
   for(const key of ['page','surface','text','muted','accent'])assert.equal(palette[key],source.match(new RegExp('<color name="settings_'+key+'">([^<]+)</color>'))[1]);
   for(const [name,android] of [['computer','ic_computer'],['cloud','ic_cloud'],['settings','ic_settings'],['bell','ic_bell'],['eye','ic_menu_eye'],['eye-off','ic_menu_eye_off']]){
    const vector=fs.readFileSync('mobile/android/res/drawable/'+android+'.xml','utf8'),svg=fs.readFileSync(path.join(temporary,'ui',mode,name+'.svg'),'utf8');
    for(const row of vector.matchAll(/android:pathData="([^"]+)"/g))assert(svg.includes(row[1]));
   }
   assert.deepEqual(fs.readFileSync(path.join(temporary,'ui',mode,'brand.png')),fs.readFileSync('web/icon-ui'+(mode==='dark'?'-dark':'')+'.png'));
  }
  const english=JSON.parse(fs.readFileSync(path.join(temporary,'ui/en.json')));assert.equal(english['云服务'],'Cloud service');assert.equal(english['网关地址'],'Gateway address');
  const manifest=JSON.parse(fs.readFileSync(path.join(temporary,'offline-shell/manifest.json')));
  assert(Object.keys(manifest).length>100);for(const value of Object.values(manifest))assert(fs.statSync(path.join(temporary,'offline-shell',value)).size>0);
  const resources={resourceManager:{getRawFileContentSync:key=>new Uint8Array(fs.readFileSync(key.startsWith('generated/')?path.join(temporary,key.slice('generated/'.length)):path.join('mobile/harmony/entry/src/main/resources/rawfile',key)))}};
  const context=vm.createContext({Uint8Array,util:{TextDecoder:{create:()=>({decodeToString:bytes=>new TextDecoder().decode(bytes)})}},WebResourceResponse:class{
   setResponseCode(value){this.status=value;}setReasonMessage(){}setResponseEncoding(){}setResponseMimeType(value){this.mime=value;}
   setResponseHeader(value){this.headers=value;}setResponseData(value){this.bytes=value;}
  }});
  for(const name of ['OfflineShell','WebScriptLoader']){
   const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/'+name+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replaceAll('export class','class');
   vm.runInContext(stripTypeScriptTypes(source)+';globalThis.'+name+'='+name+';',context);
  }
  const shell=new context.OfflineShell(resources),origin=context.OfflineShell.ORIGIN;
  const response=shell.response(origin+'/offline-reader.html','GET');assert.equal(response.status,200);assert.equal(response.mime,'text/html');assert(response.bytes.byteLength>100);
  assert.match(response.headers.find(row=>row.headerKey==='Content-Security-Policy').headerValue,/connect-src 'none'/);
  const html=Buffer.from(response.bytes).toString('utf8'),assets=Array.from(html.matchAll(/\b(?:src|href|data-bridge-src|data-bridge-href)="(\/[^\"]+)"/g),match=>match[1]);
  assert(assets.some(asset=>asset.includes('?v=')));
  for(const asset of assets){const served=shell.response(origin+asset,'GET');assert.equal(served.status,200,asset);assert(served.bytes.byteLength>0);}
  for(const value of ['https://other.example/offline-reader.html',origin+'/missing.js',origin+'/../manifest.json',origin+'/%2e%2e/manifest.json',origin+'/offline-reader.html?url=remote',
   origin+'/bootstrap.js?v=remote',origin+'/bootstrap.js?v='+'a'.repeat(64)+'&url=remote',origin+'/missing.js?v='+'a'.repeat(64)])
   assert.equal(shell.response(value,'GET').status,403);
  assert.equal(shell.response(origin+'/offline-reader.html','POST').status,403);
  const alias='My "computer"\n家里的电脑';
  const online=context.WebScriptLoader.load(resources,'private-token','en','https://gateway.example',true,alias,true),offline=context.WebScriptLoader.load(resources,'private-token','en',origin,false,alias);
  assert.match(online,/window\.CodexBridgeNativeOffline/);assert.doesNotMatch(offline,/window\.CodexBridgeNativeOffline/);
  for(const script of [online,offline]){assert.doesNotMatch(script,/__BRIDGE_CLIPBOARD_TOKEN__|__BRIDGE_NATIVE_LANGUAGE__|__BRIDGE_CONNECTION_NAME__|__BRIDGE_ROUTE_BOUND__/);assert(script.includes(JSON.stringify(alias)));assert.match(script,/window!==window\.top/);new vm.Script(script);}
  assert.match(online,/let bound = 'yes' === 'yes'/);assert.match(offline,/let bound = 'no' === 'yes'/);
 }finally{fs.rmSync(temporary,{recursive:true,force:true});}
});
