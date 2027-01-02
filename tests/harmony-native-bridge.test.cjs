'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs');
const {stripTypeScriptTypes}=require('node:module');
const root='mobile/harmony/entry/src/main/ets/services/';
function load(name,context){
 const source=fs.readFileSync(root+name+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replaceAll('export class','class');
 vm.runInContext(stripTypeScriptTypes(source)+'\nglobalThis.'+name+'='+name+';',context);
 return context[name];
}
function fixture(){
 const copied=[],saved=new Map(),scripts=[],base='https://gateway.example/d/'+'a'.repeat(32);let current=base+'/';
 let gateway='a'.repeat(32),authWait=null,cookie='fixture-cookie';
 const context=vm.createContext({DeviceBinding:{cookies:()=>cookie},GatewayHttp:class {async json(){if(authWait)await authWait;return {authenticated:true,displayPreferences:{version:1,gatewayId:gateway}};}},url:{URL:{parseURL:value=>new URL(value)}},pasteboard:{MIMETYPE_TEXT_PLAIN:'text/plain',createData:(_type,value)=>value,getSystemPasteboard:()=>({setDataSync:value=>copied.push(value)})}});
 load('GatewayUrl',context);const Guard=load('DocumentGuard',context),guard=new Guard();guard.navigate(base);
 load('SystemReader',context);load('NativePreferences',context);
 const Bridge=load('NativeBridge',context),prefs={read:(key,scope)=>saved.get(scope+':'+key)||'',save:async(key,value,scope)=>saved.set(scope+':'+key,value)};
 const bridge=new Bridge({getUrl:()=>current,runJavaScript:async value=>scripts.push(value)},guard,prefs,'fixture-secret');
 return {context,bridge,guard,base,copied,saved,scripts,current:value=>current=value,gateway:value=>gateway=value,delay:value=>authWait=value,cookie:value=>cookie=value};
}
test('Harmony native file links require a current main page and one fresh touch per download',()=>{
 const {bridge,guard,base,current}=fixture(),page=base+'/',target=base+'/api/sessions/'+'a'.repeat(36)+'/files/'+'b'.repeat(64);
 const command='codexbridge-download:fixture-secret',calls=[];
 bridge.download=href=>{calls.push(href);return true;};
 assert.equal(bridge.prompt(page,command,target),null);
 guard.touch();
 for(const [url,key,value] of [[page,command+'x',target],[page+'preview',command,target],[page,command,'https://other.example/file'],[page,command,target+'a'.repeat(16384)]]){
   assert.equal(bridge.prompt(url,key,value),null);
 }
 current(page+'preview');assert.equal(bridge.prompt(page,command,target),null);current(page);
 assert.equal(bridge.prompt(page,command,target),'queued');assert.equal(bridge.prompt(page,command,target),null);
 assert.deepEqual(calls,[target]);
});
test('Harmony preferences keep gateway styles isolated and preserve legacy bytes',async()=>{
 const stored=new Map([['appearance','{"fontSize":30}']]);let flushes=0;
 const context=vm.createContext({preferences:{getPreferences:async()=>({getSync:(key,fallback)=>stored.get(key)??fallback,putSync:(key,value)=>stored.set(key,value),flush:async()=>{flushes++;}})}});
 const Preferences=load('NativePreferences',context),prefs=new Preferences();await prefs.init({});
 assert.equal(prefs.read('appearance'),'');
 await assert.rejects(prefs.save('appearance','{"fontSize":12}'));
 await prefs.save('appearance','{"fontSize":18}','gateway:a');
 await prefs.save('composer-preferences','{"layout":"compact"}','gateway:a');
 assert.equal(prefs.read('appearance','gateway:a'),'{"fontSize":18}');
 assert.equal(prefs.read('appearance','gateway:b'),'');
 assert.equal(prefs.read('composer-preferences','gateway:b'),'');
 assert.equal(stored.get('appearance'),'{"fontSize":30}');
 await prefs.save('theme','dark');assert.equal(prefs.read('theme'),'dark');
 assert.equal(flushes,3);
});
test('Harmony native copy requires current origin, private token and one real touch',()=>{
 const f=fixture(),copy=(url=f.base,token='fixture-secret')=>f.bridge.prompt(url,'codexbridge-copy:'+token,'private text');
 assert.equal(copy(),null);f.guard.touch();assert.equal(copy('https://other.example'),null);
 assert.equal(copy(f.base,'wrong'),null);assert.equal(copy(),'copied');assert.deepEqual(f.copied,['private text']);assert.equal(copy(),null);
 f.guard.touch();f.current('https://other.example');assert.equal(copy(),null);
 f.current(f.base+'/');f.guard.foreground=false;assert.equal(copy(),null);
});
test('Harmony native preferences use shared display replies and discard old document results',async()=>{
 const f=fixture(),command={id:'1',op:'write',key:'appearance',value:{theme:'dark',fontSize:18,listFontSize:16,listDensity:'compact',listSessionGap:5,listHeaderGap:8}};
 assert.equal(f.bridge.prompt(f.base,'codexbridge-display:fixture-secret',JSON.stringify(command)),'queued');
 await new Promise(setImmediate);assert.deepEqual(JSON.parse(f.saved.get('gateway:'+ 'a'.repeat(32)+':appearance')),command.value);assert.match(f.scripts[0],/BridgeMobileStorage/);
 f.scripts.length=0;
 assert.equal(f.bridge.prompt(f.base,'codexbridge-display:fixture-secret',JSON.stringify({...command,id:'2'})),'queued');
 f.guard.navigate('https://another.example');await new Promise(setImmediate);assert.equal(f.scripts.length,0);
 assert.equal(f.bridge.prompt('https://another.example','codexbridge-display:fixture-secret',JSON.stringify({...command,key:'password'})),null);
});
test('Harmony shares direct/cloud display cache only after native gateway verification',async()=>{
 const f=fixture(),prompt=(op,value)=>f.bridge.prompt(f.guard.base,'codexbridge-display:fixture-secret',JSON.stringify({id:'1',op,key:'appearance',value}));
 prompt('write',{fontSize:18});await new Promise(setImmediate);
 const cloud='http://127.0.0.1:32123';f.guard.navigate(cloud);f.current(cloud+'/');prompt('read');await new Promise(setImmediate);
 assert.match(f.scripts.at(-1),/fontSize.*18/);
 f.gateway('b'.repeat(32));f.guard.navigate(cloud);prompt('read');await new Promise(setImmediate);assert.match(f.scripts.at(-1),/"value":null/);
 let resolve;f.delay(new Promise(r=>resolve=r));f.guard.navigate(cloud);prompt('write',{fontSize:30});f.cookie('replaced');resolve();await new Promise(setImmediate);
 assert.equal(f.saved.size,1,'An old authentication response cannot write either gateway cache');
});
test('Harmony touch expires and navigation invalidates every prior document generation',()=>{
 const f=fixture(),generation=f.guard.generation;
 f.guard.touch(100);assert.equal(f.guard.consumeTouch(10101),false);assert.equal(f.guard.consumeTouch(10102),false);
 f.guard.touch(100);f.guard.navigate(f.base);assert.equal(f.guard.accepts(f.base,f.base,generation),false);assert.equal(f.guard.consumeTouch(101),false);
});
test('Harmony native system colors accept only bounded colors and recheck the active document',()=>{
 const f=fixture(),calls=[];f.bridge.systemBars=(top,bottom,current)=>calls.push({top,bottom,current});
 assert.equal(f.bridge.prompt(f.base,'codexbridge-system-bars:fixture-secret',JSON.stringify({top:'#ffffff',bottom:'#111111'})),'saved');
 assert.equal(calls[0].current(),true);f.guard.navigate(f.base);assert.equal(calls[0].current(),false);
 assert.equal(f.bridge.prompt(f.base,'codexbridge-system-bars:fixture-secret',JSON.stringify({top:'red',bottom:'#111111'})),null);
});

function httpFixture({status=200,effectiveUrl,parts=[Buffer.from('{"ok":true}')]}={}){
 const requests=[],sessions=[];
 const context=vm.createContext({Uint8Array,MobileIdentity:{userAgent:()=> 'BridgeMobile/fixture-HarmonyOS'},url:{URL:{parseURL:value=>new URL(value)}},util:{TextDecoder:{create:()=>({decodeToString:data=>new TextDecoder().decode(data)})}},rcp:{
  Request:class {constructor(url,method,headers){Object.assign(this,{url,method,headers});}},
  createSession(options){
   const session={options,closed:0,close(){this.closed++;},async fetch(request){requests.push(request);for(const part of parts)options.requestConfiguration.tracing.httpEventsHandler.onDataReceive(part.buffer.slice(part.byteOffset,part.byteOffset+part.byteLength));return {statusCode:status,headers:{},effectiveUrl};}};
   sessions.push(session);return session;
  }
 }});
 load('GatewayUrl',context);load('CloudScope',context);
 const Transport=load('DirectTransport',context);
 Transport.run=async cmd=>{
  assert.equal(cmd.op,'directRoute');
  return {base:'http://127.0.0.1:31234/d/'+'b'.repeat(32)};
 };
 const Http=load('GatewayHttp',context);
 return {http:new Http(),requests,sessions,context};
}
test('Harmony credential requests are bounded, exact-origin and explicitly refuse automatic redirects',async()=>{
 const f=httpFixture(),base='https://gateway.example/d/'+'a'.repeat(32);
 assert.deepEqual(JSON.parse(JSON.stringify(await f.http.json(base,'/api/auth','session=fixture'))),{ok:true});
 assert.equal(f.sessions[0].options.requestConfiguration.transfer.autoRedirect,false);assert.equal(f.sessions[0].closed,1);
 assert.equal(f.requests[0].headers.Origin,'https://gateway.example');assert.equal(f.requests[0].url,base+'/api/auth');
 for(const path of ['https://other.example/api/auth','//other.example/api/auth','/api/../auth','/api/%2e%2e/auth'])await assert.rejects(f.http.json(base,path,'session=fixture'));
 const changed=httpFixture({effectiveUrl:'https://other.example/'});await assert.rejects(changed.http.json(base,'/api/auth','session=fixture'));
 const redirect=httpFixture({status:302});await assert.rejects(redirect.http.json(base,'/api/auth','session=fixture'));assert.equal(redirect.requests.length,1);
 const large=httpFixture({parts:[Buffer.alloc(8)]});await assert.rejects(large.http.request(base,'/api/auth','session=fixture',4));assert.equal(large.sessions[0].closed,1);
});
test('Harmony streaming errors cannot turn a partially written attachment into a success',async()=>{
 const f=httpFixture();await assert.rejects(f.http.request('https://gateway.example','/api/auth','session=fixture',1024,()=>{throw Error('disk full');}));
 assert.equal(f.sessions[0].closed,1);
 const Download=load('AttachmentDownload',f.context),base='https://gateway.example/d/'+'a'.repeat(32);
 const target=base+'/api/sessions/12345678-1234-4234-9234-123456789012/workspace/download?path=notes.txt';
 assert.equal(Download.accepts(target,base),true);assert.equal(Download.accepts(target.replace('gateway.example','other.example'),base),false);
 assert.equal(Download.accepts('https://gateway.example/api/auth',base),false);
 assert.equal(Download.accepts(base+'/api/desktop-sessions/claude/images/'+'a'.repeat(64)+'?download=1',base),true);
 assert.equal(Download.accepts(base+'/api/desktop-sessions/claude/images/'+'a'.repeat(64)+'?download=1&download=1',base),false);
 assert.equal(Download.accepts(base+'/api/sessions/diagnostics?thread=12345678-1234-4234-9234-123456789012',base),true);
 assert.equal(Download.accepts(base+'/api/sessions/diagnostics?thread=all',base),false);
 assert.equal(Download.filename('attachment; filename="../../notes.txt"'),'notes.txt');assert.equal(Download.filename("attachment; filename*=UTF-8''%ZZ"),'download');
});

test('Harmony cloud requests use only current native capabilities at their exact loopback origin',async()=>{
 const f=httpFixture(),origin='http://127.0.0.1:32123',grant='a'.repeat(32);
 f.context.CloudScope.add({origin,authority:grant,archiveOrigin:'https://'+'b'.repeat(64)+'.cloud.codexbridge.invalid'});
 await f.http.json(origin,'/api/auth','cloud:'+grant);
 assert.equal(f.requests[0].headers['X-CMB-Cloud-View'],grant);
 assert.equal(f.requests[0].headers.Cookie,undefined);
 await assert.rejects(f.http.json('http://127.0.0.1:32124','/api/auth','cloud:'+grant));
 f.context.CloudScope.remove(origin);
 await assert.rejects(f.http.json(origin,'/api/auth','cloud:'+grant));
 assert.equal(f.requests.length,1);
});

test('the current native language can be read only on the bound foreground page',()=>{
 const {bridge,guard,saved,base}=fixture();
 const prompt=value=>bridge.prompt(base+'/', 'codexbridge-language:fixture-secret',value);
 assert.equal(prompt(''),'zh');assert.equal(saved.size,0);
 assert.equal(prompt('en'),'saved');assert.equal(prompt(''),'en');
 guard.foreground=false;assert.equal(prompt(''),null);
});
test('Harmony upgrades a saved LAN address and sends credentials only through the scoped native route',async()=>{
 const f=httpFixture(),old='http://192.168.1.10:8787',cookie='codex_mobile_session_'+'a'.repeat(24)+'='+'b'.repeat(43);
 await f.http.json(old,'/api/auth',cookie);
 assert.equal(f.requests[0].url,'http://127.0.0.1:31234/d/'+'b'.repeat(32)+'/api/auth');
 assert.equal(f.requests[0].headers.Origin,'https://192.168.1.10:8787');
 assert.equal(f.requests[0].headers.Cookie,cookie);
 f.context.DirectTransport.run=async()=>({base:'https://foreign.example'});
 await assert.rejects(f.http.json(old,'/api/auth',cookie));
 assert.equal(f.requests.length,1);
});

test('Harmony scopes shared-host cookies to the exact saved origin before a native read',async()=>{
 const f=httpFixture(),Transport=f.context.DirectTransport,base='https://192.168.1.10:8788';
 const first='codex_mobile_session_'+'a'.repeat(24),second='codex_mobile_session_'+'b'.repeat(24);
 const left=first+'='+'x'.repeat(43),right=second+'='+'y'.repeat(43),routes=[],names=[];
 Transport.savedName=async origin=>{names.push(origin);return origin===base?second:'';};
 Transport.run=async cmd=>{routes.push(cmd.cookie);return {base:'http://127.0.0.1:31234/d/'+'b'.repeat(32)};};
 for(const value of [left+'; '+right,right+'; '+left])await f.http.json(base,'/api/auth',value);
 assert.deepEqual(routes,[right,right]);
 assert.deepEqual(f.requests.map(row=>row.headers.Cookie),routes);
 assert.deepEqual(names,[base,base]);
 for(const value of [right+'; '+right,left+'; '+left,left+'; codex_mobile_session='+'z'.repeat(43)])
  await assert.rejects(f.http.json(base,'/api/auth',value));
 await assert.rejects(f.http.json('https://192.168.1.10:8080','/api/auth',left+'; '+right));
 assert.equal(routes.length,2);assert.equal(f.requests.length,2);
 Transport.savedName=async()=>first;
 await f.http.json(base,'/api/auth',right+'; '+left);
 assert.equal(routes.at(-1),left);assert.equal(f.requests.at(-1).headers.Cookie,left);
});
test('Harmony single and legacy credentials do not need a second local identity lookup',async()=>{
 const f=httpFixture(),base='https://192.168.1.10:8788',legacy='codex_mobile_session='+'z'.repeat(43);
 f.context.DirectTransport.savedName=async()=>{throw new Error('unnecessary lookup');};
 for(const raw of [legacy,'theme=dark; '+legacy])await f.http.json(base,'/api/auth',raw);
 assert.deepEqual(f.requests.map(row=>row.headers.Cookie),[legacy,legacy]);
});

test('Harmony reads a pack from the requested sample and reports consumed frames instead of the write cursor',async()=>{
 const {context,bridge,base,scripts}=fixture();
 const commands=[];
 let write,tick,released=false;
 const raw=new ArrayBuffer(44+24000*2);
 new DataView(raw).setUint32(24,24000,true);
 new Int16Array(raw,44)[12000]=111;
 const output={on(name,fn){write=fn;},off(){},start:async()=>{},release:async()=>{released=true;},
   getAudioTimestampInfoSync:()=>({framePos:240})};
 Object.assign(context,{clearTimeout,setTimeout,clearInterval:()=>{},setInterval(fn){tick=fn;return 1;},
   audio:{AudioSamplingRate:{},AudioChannel:{},AudioSampleFormat:{},AudioEncodingType:{},StreamUsage:{},
     AudioDataCallbackResult:{VALID:1,INVALID:0},createAudioRenderer:async()=>output},
   cloud:{renderVoice:async()=>raw,runVoice:async msg=>{commands.push(JSON.parse(msg).text);return '{}';}}});
 load('VoiceLibrary',context);
 bridge.reader.context={filesDir:'/private'};
 const send=args=>bridge.prompt(base+'/','codexbridge-read-aloud:fixture-secret',JSON.stringify({id:'14',...args}));
 const play={op:'play',text:'这是第一句。',next:'这是第二句。',after:'这是第三句。',lang:'zh-CN',
   rate:1.5,clock:true,offset:0.5,voice:'pack:user:'+'b'.repeat(32)};
 assert.equal(send({...play,offset:2}),null);
 assert.equal(send(play),'queued');
 await new Promise(resolve=>setImmediate(resolve));
 const out=new Int16Array(1200);
 assert.equal(write(out.buffer),1);
 assert.equal(out[0],111);
 tick();
 assert.match(scripts.at(-1),/"14","time",765,1500\)/);
 assert.deepEqual(commands,[play.next,play.after]);
 assert.equal(send({op:'cancel'}),'queued');
 const count=scripts.length;
 tick();
 assert.equal(scripts.length,count);
 assert.equal(released,true);
});

test('Harmony only reads a foreground phrase with an installed offline voice',async()=>{
 const {context,bridge,guard,base,scripts}=fixture();
 const calls=[];
 Object.assign(context,{setTimeout,clearTimeout,textToSpeech:{
   listVoices:async opts=>{calls.push(opts.online);return [{language:'zh-CN',person:1,status:'INSTALLED'}];},
   createEngine:async opts=>{calls.push(opts.online);return {shutdown(){},setListener(listener){this.listener=listener;},
     speak(text,opts){calls.push(text);this.listener.onComplete(opts.requestId);}}},
 }});
 const send=(src,token)=>bridge.prompt(src,'codexbridge-read-aloud:'+token,JSON.stringify({
   op:'play',id:'1',text:'示例',lang:'zh-CN',rate:1.25,
 }));
 assert.equal(send(base+'/','foreign'),null);
 assert.equal(send(base+'/api/','fixture-secret'),null);
 guard.foreground=false;assert.equal(send(base+'/','fixture-secret'),null);
 guard.foreground=true;assert.equal(send(base+'/','fixture-secret'),'queued');
 await new Promise(resolve=>setImmediate(resolve));
 bridge.reader.close();
 assert.deepEqual(calls,[1,1,'示例']);
 assert.match(scripts.at(-1),/BridgeDeviceReading.*end/);
});
