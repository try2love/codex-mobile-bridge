'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),crypto=require('node:crypto');
const {stripTypeScriptTypes}=require('node:module');
function fixture(){
 const assets=new Map(),installed=[],cookieReads=[];let cookie='',proof={authenticated:true,cookieName:'codex_mobile_session'},requests=0;
 const context=vm.createContext({Uint8Array,Map,url:{URL:{parseURL:value=>new URL(value)}},
  util:{TextEncoder:class{encodeInto(value){return Buffer.from(value);}},TextDecoder:{create:()=>({decodeToString:bytes=>Buffer.from(bytes).toString()})}},
  cryptoFramework:{createMd(){const hash=crypto.createHash('sha256');return {update:async({data})=>hash.update(data),digest:async()=>({data:hash.digest()})};}},
  asset:{Tag:{ALIAS:1,SECRET:2,ACCESSIBILITY:3,CONFLICT_RESOLUTION:4,RETURN_TYPE:5},Accessibility:{DEVICE_UNLOCKED:2},ConflictResolution:{OVERWRITE:0},ReturnType:{ALL:0},
   add:async value=>assets.set(Buffer.from(value.get(1)).toString(),new Map(value)),query:async query=>{const row=assets.get(Buffer.from(query.get(1)).toString());return row?[row]:[];},remove:async query=>assets.delete(Buffer.from(query.get(1)).toString())},
  webview:{WebCookieManager:{fetchCookieSync:(...args)=>{
   assert(args.length>=1&&args.length<=2,'API 21 fetchCookieSync accepts only URL and incognito');
   cookieReads.push(args);
   if(!/^https?:\/\//.test(args[0]))throw Object.assign(new Error('Invalid cookie URL'),{code:17100002});
   if(cookie instanceof Error)throw cookie;
   return cookie;
  },configCookieSync:(...args)=>installed.push(args),saveCookieAsync:async()=>{}}},
  GatewayHttp:class{async json(){requests++;if(proof instanceof Error)throw proof;return proof;}}
 });
 for(const name of ['GatewayUrl','Digest','CloudScope','DirectTransport','DeviceBinding']){
  const text=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/'+name+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replaceAll('export class','class');
  vm.runInContext(stripTypeScriptTypes(text)+'\nglobalThis.'+name+'='+name+';',context);
 }
 return {Binding:context.DeviceBinding,cloud:context.CloudScope,assets,installed,cookieReads,proof:value=>proof=value,cookie:value=>cookie=value,requests:()=>requests};
}
const base='https://gateway.example/d/'+'a'.repeat(32),token='x'.repeat(43),cookie='codex_mobile_session='+token;
test('Harmony reads no Cookie for an empty address and handles native missing-cookie errors',()=>{
 const f=fixture();
 assert.equal(f.Binding.cookies(''),'');
 assert.deepEqual(f.cookieReads,[]);

 f.cookie(Object.assign(new Error('No valid cookie found for the specified URL'),{code:17100002}));
 assert.equal(f.Binding.cookies(base),'');
 assert.deepEqual(f.cookieReads,[[base+'/',false]]);

 const failure=Object.assign(new Error('Unexpected ArkWeb failure'),{code:401});
 f.cookie(failure);
 assert.throws(()=>f.Binding.cookies(base),error=>error===failure);
 const source={origin:'http://127.0.0.1:32123',authority:'a'.repeat(32)};
 f.cloud.add(source);assert.equal(f.Binding.cookies(source.origin),'cloud:'+source.authority);
 assert.equal(f.cookieReads.length,2,'Cloud capabilities never use WebView cookies');
});
test('Harmony missing WebView cookies can restore a saved binding without deleting it on a read error',async()=>{
 const f=fixture();await f.Binding.capture(base,cookie,'codex_mobile_session');
 f.cookie(Object.assign(Error('No valid cookie'),{code:17100002}));
 assert.equal(await f.Binding.restore(base,()=>true),true);assert.equal(f.assets.size,1);assert.equal(f.installed.length,1);
 f.cookie(Object.assign(Error('Web engine unavailable'),{code:17100001}));
 await assert.rejects(f.Binding.restore(base,()=>true),{code:17100001});
 assert.equal(f.assets.size,1);assert.equal(f.requests(),1);
});
test('Harmony binding tokens stay in unlocked-device assets and restore only after same-gateway verification',async()=>{
 const f=fixture();await f.Binding.capture(base,cookie,'codex_mobile_session');assert.equal(f.assets.size,1);
 const stored=[...f.assets.values()][0];assert.equal(stored.get(3),2);
 assert.equal(await f.Binding.restore(base,()=>true),true);assert.equal(f.requests(),1);assert.equal(f.installed.length,1);
 assert.equal(f.installed[0][0],base+'/');assert.match(f.installed[0][1],/HttpOnly; SameSite=Strict; Secure/);assert(f.installed[0][1].includes('Path=/d/'+'a'.repeat(32)));
 assert(f.cookieReads.every(args=>args.length===2&&args[1]===false));
 assert.equal(f.installed[0][2],false);assert.equal(f.installed[0][3],true);
 assert.equal(await f.Binding.restore('https://other.example',()=>true),false);
 f.cookie(cookie);assert.equal(await f.Binding.restore(base,()=>true),false);assert.equal(f.requests(),1);
});
test('Harmony network failure retains a binding while authoritative rejection clears only that route',async()=>{
 const f=fixture();await f.Binding.capture(base,cookie,'codex_mobile_session');f.proof(Error('network unavailable'));
 assert.equal(await f.Binding.restore(base,()=>true),false);assert.equal(f.assets.size,1);
 f.proof({authenticated:false});assert.equal(await f.Binding.restore(base,()=>true),false);assert.equal(f.assets.size,0);assert.equal(f.installed.length,0);
});
test('Harmony rejects malformed cookie copies and a stale restoration operation',async()=>{
 const f=fixture();for(const input of ['other=abc',cookie+'; '+cookie,'codex_mobile_session=short'])assert.equal(f.Binding.credential(input,'codex_mobile_session'),null);
 await f.Binding.capture(base,cookie,'codex_mobile_session');assert.equal(await f.Binding.restore(base,()=>false),false);assert.equal(f.installed.length,0);
});
