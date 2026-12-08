'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync('web/features/settings/display-preferences.js','utf8');
const tick=()=>new Promise(resolve=>setImmediate(resolve));
const proof=id=>({authenticated:true,displayPreferences:{version:1,gatewayId:id,sync:true}});
function client(storage=new Map()){
  const document=new EventTarget(),window=new EventTarget(),navigator={onLine:true};
  const localStorage={getItem:key=>storage.get(key)||null,setItem:(key,value)=>storage.set(key,value)};
  const restored=[];document.addEventListener('bridge-appearance-restored',e=>restored.push(e.detail));
  vm.runInNewContext(source,{window,document,navigator,localStorage,CustomEvent,structuredClone});
  return {window,document,navigator,storage,restored,api:window.BridgeDisplayPreferences,
    edit:value=>document.dispatchEvent(new CustomEvent('bridge-appearance-change',{detail:value}))};
}
function gateway(id='a',values={}){
  const calls=[];let revision=0;
  return {calls,values,snapshot:()=>structuredClone({gatewayId:id,revision,values}),async request(path,body){
    calls.push(body);if(body&&(!body.ifAbsent||!values[body.key])){values[body.key]=structuredClone(body.value);revision++;}
    return structuredClone({gatewayId:id,revision,values});
  }};
}
test('old origin imports only once; explicit changes survive queued writes',async()=>{
  const c=client(new Map([['bridge-appearance',JSON.stringify({fontSize:18})]])),g=gateway();
  await c.api.bind(proof('a'),g.request);assert.equal(g.values.appearance.fontSize,18);
  assert.equal(g.calls[1].ifAbsent,true);
  c.edit({fontSize:20});c.edit({fontSize:22});await tick();
  assert.equal(g.values.appearance.fontSize,22);
  const other=client(new Map([['bridge-appearance',JSON.stringify({fontSize:12})]]));
  await other.api.bind(proof('a'),g.request);assert.equal(other.restored.at(-1).fontSize,22);
  assert.equal(g.values.appearance.fontSize,22);
});
test('late reads cannot overwrite a saved edit or another gateway',async()=>{
  const c=client(),g=gateway('a',{appearance:{fontSize:18}});await c.api.bind(proof('a'),g.request);
  let release;const old=g.snapshot();
  const refresh=c.api.bind(proof('a'),(path,body)=>body?g.request(path,body):new Promise(done=>release=()=>done(old)));
  c.edit({fontSize:24});await tick();release();await refresh;
  assert.equal(c.restored.at(-1).fontSize,24);
  const h=gateway('b');await c.api.bind(proof('b'),h.request);
  assert.deepEqual(h.values,{});assert.equal(Object.keys(c.restored.at(-1)).length,0);
  await c.api.bind(proof('a'),g.request);assert.equal(c.restored.at(-1).fontSize,24);
});
test('pending offline changes survive reload without crossing a gateway',async()=>{
  const c=client(),g=gateway();await c.api.bind(proof('a'),g.request);
  c.navigator.onLine=false;c.edit({fontSize:26});await tick();assert.equal(g.values.appearance,undefined);
  const next=client(c.storage);await next.api.bind(proof('b'),gateway('b').request);
  assert.equal(Object.keys(next.restored.at(-1)).length,0);
  await next.api.bind(proof('a'),g.request);assert.equal(g.values.appearance.fontSize,26);
});
test('authentication loss discards late reads; old gateways remain local',async()=>{
  const c=client();let finish;
  const pending=c.api.bind(proof('a'),()=>new Promise(done=>finish=done));
  c.document.dispatchEvent(new Event('bridge-auth-lost'));
  finish({gatewayId:'a',revision:1,values:{appearance:{fontSize:25}}});await pending;
  assert.equal(c.restored.length,0);assert.equal(c.api.active(),false);
  await c.api.bind({authenticated:true,displayPreferences:{version:1,gatewayId:'a'}},()=>assert.fail('old API requested'));
  c.edit({fontSize:20});assert.equal(c.api.active(),false);
});
test('first authenticated empty server imports an existing native preference',async()=>{
  const c=client(),g=gateway();
  c.window.BridgeMobileStorage={request:async(op,key)=>op==='read'&&key==='appearance'?{fontSize:21}:undefined};
  await c.api.bind(proof('a'),g.request);assert.equal(g.values.appearance.fontSize,21);
});
