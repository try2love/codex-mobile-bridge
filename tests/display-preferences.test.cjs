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
const listsProof=id=>({authenticated:true,displayPreferences:{...proof(id).displayPreferences,sessionLists:true}});
test('client filters and grouping are separate changes and only allow listed values',async()=>{
  const c=client(),g=gateway(),profile='codex:'+'f'.repeat(32);
  await c.api.bind(listsProof('a'),g.request);
  c.api.saveList('codex','source','desktop');c.api.saveList('claude','source','code');
  c.api.saveList('antigravity','source','app');c.api.saveList(profile,'source','ide');
  c.api.saveList('codex','mode','project');c.api.saveList(profile,'mode','recent');
  c.api.saveList('deepseek','mode','project');c.api.saveList('zcode','source','desktop');
  c.api.saveList('claude','source','ide');c.api.saveList('claude','query','private');
  await tick();
  assert.equal(g.calls.filter(Boolean).length,7);
  const next=client();await next.api.bind(listsProof('a'),g.request);
  assert.equal(next.api.getList('codex','source'),'desktop');
  assert.equal(next.api.getList('codex','mode'),'project');
  assert.equal(next.api.getList(profile,'source'),'ide');
  assert.equal(next.api.getList('claude','source'),'code');
  assert.equal(next.api.getList('deepseek','mode'),'project');
  assert.equal(next.api.getList('antigravity','source'),'app');
  assert.equal(next.api.getList('zcode','source'),undefined);
  await next.api.bind(listsProof('b'),gateway('b').request);
  assert.equal(next.api.getList(profile,'source'),undefined);
  assert.equal(next.api.getList('codex','mode'),undefined);
});
test('old gateway stays local, migration never replaces a newer source or blocks other preferences',async()=>{
  const c=client(new Map([['codex-source-filter','cli'],['list-mode','project']])),g=gateway();
  await c.api.bind(proof('a'),g.request);
  c.api.saveList('claude','source','cowork');c.edit({fontSize:24});await tick();
  assert.equal(g.calls.filter(Boolean).length,1);assert.equal(g.values.appearance.fontSize,24);
  const next=client(c.storage);await next.api.bind(proof('a'),g.request);
  assert.equal(next.api.getList('claude','source'),'cowork');
  await g.request('',{key:'list-source:codex',value:{value:'desktop'}});
  await next.api.bind(listsProof('a'),g.request);
  assert.equal(next.api.getList('codex','source'),'desktop');
  assert.equal(g.values['list-mode:codex'].value,'project');
  assert.equal(g.values['list-source:claude'].value,'cowork');
  assert.ok(g.calls.filter(body=>body?.key.startsWith('list-')&&body.value.value!=='desktop').every(body=>body.ifAbsent));
});
test('a delayed first read and offline reload preserve explicit all and do not migrate other gateways',async()=>{
  const c=client(),g=gateway('a',{'list-source:claude':{value:'code'}});
  let finish;
  const loading=c.api.bind(listsProof('a'),(path,body)=>body?g.request(path,body):new Promise(done=>finish=done));
  c.api.saveList('claude','source','all');finish(g.snapshot());await loading;
  assert.equal(g.values['list-source:claude'].value,'all');
  c.navigator.onLine=false;c.api.saveList('antigravity','source','cli');
  const next=client(c.storage),other=gateway('b');await next.api.bind(listsProof('b'),other.request);
  assert.deepEqual(other.values,{});
  await next.api.bind(listsProof('a'),g.request);
  assert.equal(g.values['list-source:antigravity'].value,'cli');
});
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

test('an update during the initial read triggers one fresh read after it settles',async()=>{
  const c=client(),g=gateway('a',{appearance:{fontSize:18}});let notify,release,reads=0;
  c.window.BridgeUpdates={listen:(_,fn)=>{notify=fn;return ()=>{};}};
  const original=g.snapshot();
  const bound=c.api.bind(proof('a'),(path,body)=>{
    if(!body&&++reads===1)return new Promise(done=>release=()=>done(original));
    return g.request(path,body);
  });
  await g.request('/api/display-preferences',{key:'appearance',value:{fontSize:24}});
  await notify();release();await bound;await tick();
  assert.equal(reads,2);assert.equal(c.restored.at(-1).fontSize,24);
});

test('a newer remote read before an old save response never requeues the acknowledged edit',async()=>{
  const c=client(),g=gateway('a',{appearance:{fontSize:18}});let release;
  await c.api.bind(proof('a'),async(path,body)=>{
    const result=await g.request(path,body);
    return body?new Promise(done=>release=()=>done(result)):result;
  });
  c.edit({fontSize:20});await tick();
  await g.request('/api/display-preferences',{key:'appearance',value:{fontSize:24}});
  await c.api.refresh();release();await tick();
  const saved=JSON.parse(c.storage.get('bridge-display-preferences:a'));
  assert.deepEqual(saved.pending,{});assert.equal(c.restored.at(-1).fontSize,24);
  const writes=g.calls.filter(Boolean).length;
  const reloaded=client(c.storage);await reloaded.api.bind(proof('a'),g.request);
  assert.equal(g.calls.filter(Boolean).length,writes);assert.equal(g.values.appearance.fontSize,24);
});
