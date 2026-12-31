'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),crypto=require('node:crypto');
const {stripTypeScriptTypes}=require('node:module');
function load(name,c){let s=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/'+name+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replace(/export (class|interface)/g,'$1');vm.runInContext(stripTypeScriptTypes(s)+';globalThis.'+name+'='+name,c);return c[name];}
const hash=s=>crypto.createHash('sha256').update(s).digest('hex'),sign=(key,s)=>crypto.createHmac('sha256',key).update(s).digest('hex');
function fixture(){
 const address='https://gateway.example',lan='https://192.168.1.2:8787',other='https://second.example',id='a'.repeat(32),name='codex_mobile_session_'+'b'.repeat(24),root='r'.repeat(43);
 const assets=new Map(),cookies=new Map([[address,name+'='+root]]),prefs=new Map(),calls=[],scripts=[],timers=new Map();let clock=0,valid=true,bad=false,cloud=false;
 const d={deviceId:id,endpoints:[address,lan,other],anchor:address,race:{parallel:2}};
 const cookieAt=base=>cookies.get(base)||'';
 const c=vm.createContext({URL,Map,Set,Uint8Array,Date,Promise,ArrayBuffer,
  setTimeout:f=>{timers.set(++clock,f);return clock;},clearTimeout:i=>timers.delete(i),
  util:{generateRandomUUID:()=>crypto.randomUUID(),TextEncoder:class{encodeInto(v){return Buffer.from(v);}},TextDecoder:{create:()=>({decodeToString:d=>Buffer.from(d).toString()})}},
  url:{URL:{parseURL:v=>new URL(v)}},CloudScope:{get:()=>cloud?{}:null},preferences:{getPreferences:async()=>({getSync:(k,f)=>prefs.get(k)??f,putSync:(k,v)=>prefs.set(k,v),flush:async()=>{}})},
  Digest:{sha256:async v=>hash(v),hmac:async(k,v)=>sign(k,v),equal:(a,b)=>a===b},
  DeviceBinding:{cookies:cookieAt,load:async base=>assets.get(base)||null,credential:(cookie,key)=>{
    const v=cookie.split(';').map(x=>x.trim()).filter(x=>x.startsWith(key+'='));return v.length===1?{name:key,token:v[0].slice(key.length+1)}:null;
   },capture:async(base,cookie,key)=>{assets.set(base,{name:key,token:cookie.slice(key.length+1)});}},
  webview:{WebviewController:class{},WebCookieManager:{configCookieSync:(base,value)=>{const u=new URL(base),secure=value.includes('; Secure');const cookie=value.split(';')[0];const target=(secure?'https:':'http:')+'//'+u.host;
    if(value.includes('Max-Age=0')){cookies.delete(target);cookies.delete('https://'+u.host);}else{cookies.set(target,cookie);if(!secure)cookies.set('https://'+u.host,cookie);}
  },saveCookieAsync:async()=>{}}},
  GatewayHttp:class{cancel(){} async json(base,path,cookie,body,verifier){calls.push({base,path,cookie});
    if(path==='/api/auth')return {authenticated:true,trustedDevice:true,cookieName:name,csrf:'csrf',mobileRoutes:{...d}};
    const q=new URL('https://x'+path).searchParams,secret=base===d.anchor?root:'cmbroute1_'+sign(root,'gateway-route-v1\n'+base),key=hash(secret);
    assert.equal(cookie,'');assert.equal(verifier,key);assert.equal(q.get('id'),hash(key));return {deviceId:id,proof:bad?'wrong':sign(key,id+'\n'+base+'\n'+q.get('challenge'))};
  }}});
 load('GatewayUrl',c);
 const Transport=load('DirectTransport',c);
 Transport.run=async command=>{
  assert.equal(command.op,'directStage');assert.equal(command.origin,lan);
  assert.equal(command.cookie,cookies.get(lan));assert.ok(command.nonce);
  return {};
 };
 const Channels=load('GatewayChannels',c),channels=new Channels();
 return {c,channels,d,address,lan,other,id,name,root,assets,cookies,prefs,calls,scripts,timers,current:()=>valid,invalidate:()=>valid=false,bad:v=>bad=v,cloud:v=>cloud=v};
}
test('Harmony keeps the old LAN selection and binds the saved HTTP address to the verified HTTPS catalog',async()=>{
 const f=fixture(),old=f.lan.replace('https:', 'http:');
 await f.channels.init({});
 f.prefs.set('disabled:'+f.id, JSON.stringify([old]));
 assert.equal(f.channels.enabled(f.d).includes(f.lan),false);
 assert.ok(f.channels.enabled(f.d).includes(f.other));
 f.channels.toggle(f.d,f.lan);
 assert.ok(f.channels.enabled(f.d).includes(f.lan));
 f.channels.bind(f.d,old);
 assert.equal(f.channels.record(old)?.deviceId,f.id);
 assert.equal(f.channels.record(f.other),null);
});
test('Harmony verifies a fresh root after a LAN HTTPS upgrade and keeps the fixed route',async()=>{
 const f=fixture();await f.channels.init({});
 const old=f.lan.replace('https:', 'http:'),vault='https://'+f.id+'.route.invalid';
 f.d.anchor=f.lan;
 f.prefs.set('anchor:'+f.id,old);
 f.prefs.set('route:'+old,JSON.stringify({deviceId:f.id,anchor:old,endpoints:[old,f.address]}));
 f.assets.set(vault,{name:f.name,token:'x'.repeat(43)});
 f.cookies.set(f.lan,f.name+'='+f.root);
 f.bad(true);
 assert.equal(await f.channels.enroll(f.lan,f.current),null);
 assert.equal(f.assets.get(vault).token,'x'.repeat(43));
 f.bad(false);
 const different=f.lan.replace(':8787',':8788');
 f.d.endpoints.push(different);f.cookies.set(different,f.name+'='+f.root);
 const count=f.calls.length;
 assert.equal(await f.channels.enroll(different,f.current),null);
 assert.equal(f.calls.length,count+1);
 const result=await f.channels.enroll(f.lan,f.current);
 assert.equal(result?.anchor,f.lan);
 assert.ok(result.endpoints.includes(f.address));
 assert.equal(f.assets.get(vault).token,f.root);
});
test('Harmony enroll proves the root before saving, derives endpoint tokens and excludes cloud',async()=>{
 const f=fixture();await f.channels.init({});const d=await f.channels.enroll(f.address,f.current);assert.equal(d.deviceId,f.id);
 assert.equal(f.assets.get('https://'+f.id+'.route.invalid').token,f.root);assert.ok([...f.prefs.values()].every(v=>!String(v).includes(f.root)));
 const samples=[];await f.channels.probe(d,[f.lan],f.current,(url,ms)=>samples.push([url,ms]));assert.equal(samples[0][0],f.lan);assert.ok(samples[0][1]>=0);
 const lease=await f.channels.stage(d,f.address,f.lan,f.current);assert.equal(lease.valid(),true);assert.equal(f.cookies.get(f.lan),f.name+'=cmbroute1_'+sign(f.root,'gateway-route-v1\n'+f.lan));
 f.cookies.set(f.lan,f.name+'=new-binding');lease.rollback();assert.equal(f.cookies.get(f.lan),f.name+'=new-binding');
 f.cloud(true);const count=f.calls.length;assert.equal(await f.channels.enroll(f.address,f.current),null);assert.equal(f.calls.length,count);assert.equal(f.channels.record(f.address),null);
});
test('failed challenge, foreign saved binding and stale probe cannot grant or switch a route',async()=>{
 const f=fixture();await f.channels.init({});f.bad(true);assert.equal(await f.channels.enroll(f.address,f.current),null);assert.equal(f.assets.size,0);
 f.bad(false);const d=await f.channels.enroll(f.address,f.current);f.cookies.set(f.other,f.name+'=foreign');assert.equal(await f.channels.stage(d,f.address,f.other,f.current),null);
 f.channels.toggle(d,f.lan);const samples=[];await f.channels.probe(d,[f.lan],f.current,(...args)=>samples.push(args));assert.equal(samples.length,0);
 f.invalidate();await f.channels.probe(d,[f.address],f.current,(...args)=>samples.push(args));assert.equal(samples.length,0);
});
test('channel session enforces LAN/public policy and leaves the main document intact on commit',async()=>{
 const f=fixture();await f.channels.init({});await f.channels.enroll(f.address,f.current);
 const Guard=load('DocumentGuard',f.c),guard=new Guard();guard.navigate(f.address);
 const page=vm.createContext({window:{fetch, prompt:(_,action)=>session.command(action)},document:{hidden:false},URL,location:new URL(f.address),performance});
 vm.runInContext(fs.readFileSync('mobile/shared/web/channel-link.js','utf8'),page);
 const Session=load('ChannelSession',f.c),changed=[],network={localNetwork:false};
 const controller={getUrl:()=>f.address+'/#chat~local',runJavaScript:async script=>{
   f.scripts.push(script);
   return script.startsWith('window.BridgeChannelLink?.sample(')?String(vm.runInContext(script,page)):'';
 }};
 const session=new Session(controller,guard,f.channels,network,a=>changed.push(a),()=>{});session.reset(f.address);await session.enroll();
 const before=f.calls.length;session.command('outage:'+JSON.stringify([f.other,f.lan]));await new Promise(setImmediate);assert.equal(f.calls.length,before);
 network.localNetwork=true;page.document.hidden=true;
 session.command('prefer:'+JSON.stringify([f.lan]));await new Promise(setImmediate);
 assert.equal(session.pending,null);
 page.document.hidden=false;session.command('prefer:'+JSON.stringify([f.other,f.lan]));await new Promise(setImmediate);await new Promise(setImmediate);
 const pending=session.pending;assert.ok(pending);assert.equal(pending.peer.target,f.lan);assert.ok(f.scripts.some(s=>s.includes('BridgeChannelLink?.prepare')));
 assert.equal(session.takePeer(f.other+'/mobile-channel#'+pending.peer.id),null);assert.equal(session.takePeer(f.lan+'/mobile-channel#'+pending.peer.id),pending.peer);assert.equal(session.takePeer(f.lan+'/mobile-channel#'+pending.peer.id),null);
 assert.equal(session.command('ready:'+pending.peer.id),'accepted');assert.equal(session.active,f.lan);assert.equal(session.document,f.address);assert.equal(guard.base,f.address);assert.ok(changed.includes(f.lan));
 session.command('mode:manual');const requests=f.calls.length;session.command('outage:'+JSON.stringify([f.address]));await new Promise(setImmediate);assert.equal(f.calls.length,requests);session.stop();
});
test('late peer readiness after navigation is rejected and first-entry picks only enabled proof winners',async()=>{
 const f=fixture();await f.channels.init({});await f.channels.enroll(f.address,f.current);
 const Guard=load('DocumentGuard',f.c),guard=new Guard();guard.navigate(f.address);
 const Session=load('ChannelSession',f.c),session=new Session({getUrl:()=>f.address+'/',runJavaScript:async()=>{}},guard,f.channels,{localNetwork:true},()=>{},()=>{});session.reset(f.address);
 session.command('pick:'+f.lan);await new Promise(setImmediate);await new Promise(setImmediate);const pending=session.pending;assert.ok(pending);
 guard.navigate(f.address);assert.equal(session.command('ready:'+pending.peer.id),'expired');assert.equal(session.active,f.address);
 const d=f.channels.record(f.address);f.channels.toggle(d,f.address);f.channels.toggle(d,f.other);assert.equal(await session.first(f.address,()=>true),f.lan);session.stop();
});
test('probe scheduling never exceeds the authenticated catalog concurrency',async()=>{
 const f=fixture();await f.channels.init({});const d=await f.channels.enroll(f.address,f.current);let concurrent=0,max=0;
 f.channels.proves=async()=>{max=Math.max(max,++concurrent);await new Promise(setImmediate);concurrent--;return true;};
 await f.channels.probe(d,[f.address,f.lan,f.other],()=>true,()=>{});assert.equal(max,2);
});

test('a newly published candidate cannot relabel a previously saved different computer',async()=>{
 const f=fixture();await f.channels.init({});f.prefs.set('route:'+f.other,JSON.stringify({deviceId:'f'.repeat(32),anchor:f.other,endpoints:[f.other]}));
 await f.channels.enroll(f.address,f.current);assert.equal(f.channels.record(f.other).deviceId,'f'.repeat(32));assert.equal(f.channels.record(f.lan),null);
});
test('entry recovery respects native network policy, manual routes and revocation during a probe',async()=>{
 const f=fixture();await f.channels.init({});await f.channels.enroll(f.address,f.current);
 const guard=new (load('DocumentGuard',f.c))();guard.navigate(f.address);
 const network={available:true,localNetwork:false,epoch:'one'},d=f.channels.record(f.address);
 const session=new (load('ChannelSession',f.c))({},guard,f.channels,network,()=>{},()=>{});
 let probes=0,stages=0;
 f.channels.probe=async(_d,list,_current,sample)=>{probes++;assert.deepEqual([...list],[f.lan]);sample(f.lan,4);};
 f.channels.stage=async(_d,_from,_to,current)=>{stages++;return {cookie:'k=v',valid:current,rollback(){}};};
 const first=()=>session.first(f.address,()=>true,true);
 assert.equal(await first(),f.address);
 network.localNetwork=true;f.channels.setMode(d,'manual');assert.equal(await first(),f.address);
 f.channels.setMode(d,'auto');f.channels.toggle(d,f.lan);assert.equal(await first(),f.address);
 assert.equal(probes,0);f.channels.toggle(d,f.lan);
 assert.equal(await first(),f.lan);assert.equal(stages,1);
 f.channels.probe=async(_d,_list,_current,sample)=>{network.epoch='two';sample(f.lan,4);};
 assert.equal(await first(),f.address);assert.equal(stages,1);
});

test('entry never falls back to a disabled origin on failed or revoked transfers',async()=>{
 const f=fixture();await f.channels.init({});await f.channels.enroll(f.address,f.current);
 const Guard=load('DocumentGuard',f.c),guard=new Guard();guard.navigate(f.address);
 const Session=load('ChannelSession',f.c),session=new Session({},guard,f.channels,{localNetwork:true},()=>{},()=>{});
 const d=f.channels.record(f.address);f.channels.toggle(d,f.address);
 f.channels.probe=async(_d,_candidates,_current,sample)=>sample(f.lan,10);
 f.channels.stage=async()=>null;
 await assert.rejects(session.first(f.address,()=>true),/暂不可达/);
 let rollbacks=0;
 f.channels.stage=async()=>({valid:()=>false,rollback:()=>rollbacks++});
 await assert.rejects(session.first(f.address,()=>true),/暂不可达/);assert.equal(rollbacks,1);
 f.channels.toggle(d,f.address);assert.equal(await session.first(f.address,()=>true),f.address);assert.equal(rollbacks,2);
});

test('a password login during first page discovery is replayed and a mode change cannot wedge enrollment',async()=>{
 const f=fixture();await f.channels.init({});
 const guard=new (load('DocumentGuard',f.c))();guard.navigate(f.address);
 const Session=load('ChannelSession',f.c),controller={getUrl:()=>f.address,runJavaScript:async s=>f.scripts.push(s)};
 const session=new Session(controller,guard,f.channels,{localNetwork:true},()=>{},()=>{});session.reset(f.address);
 const original=f.channels.enroll.bind(f.channels);let finish,calls=0;
 f.channels.enroll=(...args)=>++calls===1?new Promise(resolve=>{finish=resolve;}):original(...args);
 const initial=session.enroll();session.command('authenticated');finish(null);await initial;
 await new Promise(setImmediate);assert.equal(f.channels.record(f.address)?.endpoints.length,3);
 const pending=session.enroll();session.command('mode:manual');await pending;
 const before=calls;await session.enroll();assert.ok(calls>before);session.stop();
});

test('a failed route keeps the original device login HTTPS-only after address migration',async()=>{
 const f=fixture();await f.channels.init({});
 const d=await f.channels.enroll(f.address,f.current);
 // DeviceBinding.cookies reads the HTTPS cookie slot even for saved LAN HTTP addresses.
 f.c.DeviceBinding.cookies=address=>f.cookies.get(f.c.DirectTransport.secure(address))||'';
 const old=f.lan.replace('https:', 'http:'),login=f.name+'='+f.root;
 f.cookies.set(f.lan,login);
 const lease=await f.channels.stage(d,f.address,f.lan,f.current);
 assert.ok(lease.valid());assert.notEqual(f.cookies.get(f.lan),login);
 lease.rollback();
 assert.equal(f.cookies.get(f.lan),login);assert.equal(f.cookies.has(old),false);
});

test('Harmony does not force fresh proofs on every foreground catalog tick when activity is healthy',async()=>{
 const f=fixture();await f.channels.init({});
 const guard=new (load('DocumentGuard',f.c))();guard.navigate(f.address);
 const Session=load('ChannelSession',f.c);
 let now=0,networks=0;
 const window=new EventTarget(),document=new EventTarget();
 document.documentElement={classList:{toggle(){}}};window.fetch=async()=>{throw Error('Unexpected fetch');};
 const page=vm.createContext({window,document,URL,Event,location:new URL(f.address),performance:{now:()=>now},
    setTimeout:()=>0,clearTimeout:()=>{}});
 vm.runInContext(fs.readFileSync('mobile/shared/web/channel-link.js','utf8'),page);
 const controller={getUrl:()=>f.address,runJavaScript:async script=>{
   if(script.includes('check("network")'))networks++;
   return String(vm.runInContext(script,page));
 }};
 const network={available:true,localNetwork:false,epoch:'initial'};
 const session=new Session(controller,guard,f.channels,network,()=>{},()=>{});session.reset(f.address);
 window.prompt=(_,action)=>session.command(action);
 window.BridgeMobileChannels={bound:()=>window.BridgeChannelLink.check('bound')};
 await session.enroll();await new Promise(setImmediate);
 assert.equal(networks,0,'enrollment alone is not a network change');
 // Index forwards a settled NetworkPolicy epoch separately from enrollment.
 const before=f.calls.length;network.epoch='cellular';
 assert.equal(JSON.parse(session.menu()).settling,true);
 session.check('network');await new Promise(setImmediate);
 assert.equal(JSON.parse(session.menu()).settling,false);
 assert.equal(networks,1,'forward the real path event to the shared route checker');
 assert.deepEqual(f.calls.slice(before).map(c=>[c.base,c.path.split('?')[0]]),[[f.address,'/api/connection/prove']]);
 for(let i=1;i<=20;i++){
   now+=30000;window.BridgeChannelLink.activity();
   assert.equal(f.timers.size,1);const [timer,tick]=[...f.timers][0];f.timers.delete(timer);tick();
   await new Promise(setImmediate);
 }
 const counts={auth:f.calls.filter(c=>c.path==='/api/auth').length,proof:f.calls.filter(c=>c.path.startsWith('/api/connection/prove')).length,networks};
 session.stop();assert.equal(f.timers.size,0);
 assert.deepEqual(counts,{auth:7,proof:8,networks:1}); // Includes the first root check.
});

test('returning to a retained Harmony page restarts a missed route check exactly once',async()=>{
 const f=fixture();await f.channels.init({});
 const guard=new (load('DocumentGuard',f.c))();guard.navigate(f.address);
 const Session=load('ChannelSession',f.c),network={available:true,localNetwork:false};
 const controller={getUrl:()=>f.address,runJavaScript:async s=>f.scripts.push(s)};
 const session=new Session(controller,guard,f.channels,network,()=>{},()=>{});
 session.reset(f.address);await session.enroll();
 const tick=()=>{
   assert.equal(f.timers.size,1);
   const [id,fire]=[...f.timers][0];f.timers.delete(id);fire();
 };
 guard.foreground=false;tick();assert.equal(f.timers.size,0);
 guard.foreground=true;session.check('foreground');session.check('foreground');
 tick();
 assert.equal(f.scripts.filter(v=>v.includes('check("tick")')).length,1);
 assert.equal(f.timers.size,1);
 session.stop();assert.equal(f.timers.size,0);
});

test('a transient Harmony route outage does not replace a page error or move the chat viewport',async()=>{
 const f=fixture();await f.channels.init({});await f.channels.enroll(f.address,f.current);
 const guard=new (load('DocumentGuard',f.c))();guard.navigate(f.address);
 const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/pages/Index.ets','utf8');
 const field=source.slice(source.indexOf('  private channel: ChannelSession'),source.indexOf('  private channelChanged('));
 load('ChannelSession',f.c);
 vm.runInContext(stripTypeScriptTypes('class Page { '+field+' };globalThis.Page=Page;'),f.c);
 Object.assign(f.c.Page.prototype,{guard,channels:f.channels,network:{available:true}});
 const notices=[],page=new f.c.Page();
 Object.assign(page,{guard,webReady:true,errorText:'',recoveryOpen:false,animate:fn=>fn(),toast:s=>notices.push(s)});
 page.channel.reset(f.address);
 assert.equal(page.channel.command('unreachable'),'ok');
 assert.equal(page.errorText,'');assert.equal(notices.length,1);
 page.errorText='HTTPS 证书校验失败';page.recoveryOpen=true;
 page.channel.command('unreachable');page.channel.command('traffic:92');
 assert.equal(page.errorText,'HTTPS 证书校验失败');assert.equal(page.recoveryOpen,true);
 guard.foreground=false;page.channel.command('unreachable');
 assert.equal(notices.length,1);
});
