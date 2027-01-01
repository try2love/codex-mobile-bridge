'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict');
const {readFileSync}=require('node:fs'),{runInNewContext}=require('node:vm');
const tick=()=>new Promise(setImmediate);
class CustomEvent extends Event{constructor(type,options){super(type);this.detail=options?.detail;}}

function offlineFixture(){
  const window=new EventTarget(),document=new EventTarget(),timers=new Map(),calls=[];let serial=0;
  document.hidden=false;document.getElementById=id=>id==='app'?{hidden:false}:null;
  const owner={gatewayId:'gateway',identity:'user'};
  window.BridgeChatSyncCache={owner,requireValidation(){}};
  window.BridgeChatForeground=true;
  const reader=window.OfflineChatReader={enabled:false,enableHot(){this.enabled=true;},disableHot(){this.enabled=false;},request(){return {};}};
  const context={window,document,navigator:{onLine:true},CustomEvent,AbortController,URLSearchParams,
    browserNavigation:{read:()=>null},clientNavigation:{provider:'codex'},isCodexClient:()=>true,loadList:async()=>{},
    csrf:'old-csrf',authLost(){assert.fail('same identity should stay signed in');},
    api:async path=>{calls.push(path);return {authenticated:true,csrf:'fresh-csrf',sessionSync:{version:1,...owner}};},
    setTimeout(fn,ms){timers.set(++serial,{fn,ms});return serial;},clearTimeout:id=>timers.delete(id)};
  window.BridgeUpdates={bind:token=>calls.push('bind:'+token),sync(){}};
  runInNewContext(readFileSync('web/features/chat/offline-reader/hot-offline.js','utf8'),context);
  return {window,document,reader,context,calls,timers,async offline(){await window.BridgeHotOffline.fallback('/api/list',undefined,undefined,Error('network down'));}};
}

test('native foreground restores a hot offline page without a browser visibility event',async()=>{
  const f=offlineFixture();await f.offline();assert.equal(f.reader.enabled,true);
  f.window.BridgeChatForeground=false;f.window.dispatchEvent(new CustomEvent('bridge-chat-foreground',{detail:{foreground:false}}));
  assert.equal(f.timers.size,0,'background recovery must be suspended');
  f.window.BridgeChatForeground=true;f.window.dispatchEvent(new CustomEvent('bridge-chat-foreground',{detail:{foreground:true}}));
  await tick();assert.equal(f.reader.enabled,false);assert.deepEqual(f.calls,['/api/auth','bind:fresh-csrf']);
  assert.equal(f.context.csrf,'fresh-csrf');
});

test('a foreground network report retries even when the network flag did not change',async()=>{
  const f=offlineFixture();
  f.window.dispatchEvent(new CustomEvent('codexbridge-native-offline-state',{detail:{networkAvailable:true,foreground:true}}));
  await f.offline();f.window.dispatchEvent(new CustomEvent('codexbridge-native-offline-state',{detail:{networkAvailable:true,foreground:true}}));
  await tick();assert.equal(f.reader.enabled,false);assert.equal(f.calls.filter(x=>x==='/api/auth').length,1);
});

test('a stale WebView flag cannot cancel a native foreground read or its subscription',async()=>{
  const f=offlineFixture(),w=f.window;
  w.CodexBridgeNativeOffline={};f.context.navigator.onLine=false;
  const report=networkAvailable=>w.dispatchEvent(new CustomEvent('codexbridge-native-offline-state',{detail:{networkAvailable}}));
  const resume=()=>w.dispatchEvent(new Event('bridge-chat-foreground'));
  w.BridgeUpdates.sync=()=>f.calls.push('sync');
  assert.equal(w.BridgeHotOffline.canReadOnline(),false);
  report(true);resume();report(true);await tick();
  assert.equal(w.BridgeHotOffline.canReadOnline(),true);
  assert.equal(f.reader.enabled,false);
  assert.deepEqual(f.calls,['sync'],'the same state must not keep restarting reads');
  report(false);await tick();
  assert.equal(f.reader.enabled,true);assert.equal(f.timers.size,0);
  w.BridgeChatForeground=false;report(true);await tick();
  assert.equal(f.reader.enabled,true);assert.deepEqual(f.calls,['sync']);
  w.BridgeChatForeground=true;resume();await tick();
  assert.equal(f.reader.enabled,false);assert.deepEqual(f.calls,['sync','/api/auth','bind:fresh-csrf']);
});

test('native state received before the page loads survives a late browser offline event',async()=>{
  const f=offlineFixture(),w=f.window;
  w.CodexBridgeNativeOffline={};f.context.navigator.onLine=false;
  w.BridgeChatSyncCache.nativeState={networkAvailable:true};
  assert.equal(w.BridgeHotOffline.canReadOnline(),true);
  w.dispatchEvent(new Event('offline'));await tick();
  assert.equal(f.reader.enabled,false);assert.deepEqual(f.calls,['/api/auth']);
  f.context.api=async()=>{throw Error('gateway unavailable');};
  w.dispatchEvent(new Event('offline'));await tick();
  assert.equal(f.reader.enabled,true);
});

test('an obsolete failed browser probe cannot take a restored native route offline',async()=>{
  for(const restore of ['native','page']){
    const f=offlineFixture(),w=f.window;let reject;
    w.CodexBridgeNativeOffline={};f.context.navigator.onLine=false;
    const online=()=>w.dispatchEvent(new CustomEvent('codexbridge-native-offline-state',{detail:{networkAvailable:true}}));
    online();f.context.api=()=>new Promise((_,fail)=>{reject=fail;});
    w.dispatchEvent(new Event('offline'));await tick();
    if(restore==='native')online();
    else{w.dispatchEvent(new Event('pagehide'));w.dispatchEvent(new Event('pageshow'));}
    reject(Error('stale'));await tick();
    assert.equal(f.reader.enabled,false,restore);
  }
});

test('a browser online event alone cannot override explicit native loss of connectivity',async()=>{
  const f=offlineFixture(),w=f.window;
  w.CodexBridgeNativeOffline={};
  const report=networkAvailable=>w.dispatchEvent(new CustomEvent('codexbridge-native-offline-state',{detail:{networkAvailable}}));
  report(false);await tick();w.dispatchEvent(new Event('online'));await tick();
  assert.equal(w.BridgeHotOffline.canReadOnline(),false);
  assert.equal(f.reader.enabled,true);assert.deepEqual(f.calls,[]);
  report(true);await tick();assert.equal(f.reader.enabled,false);assert.equal(f.calls[0],'/api/auth');
});

test('a visible reader can recover a missed foreground event only from the current native owner',async()=>{
  for(const stale of ['none','hidden','owner','background','late-network','pagehide','unavailable']){
    const f=offlineFixture(),w=f.window;let finish,reads=0;
    w.BridgeChatForeground=false;
    w.CodexBridgeNativeOffline={request:event=>{
      assert.equal(event.type,'state');assert.equal(event.gatewayId,'gateway');assert.equal(event.identity,'user');
      reads++;return new Promise(resolve=>finish=resolve);
    }};
    const check=()=>w.BridgeHotOffline.refreshReadState();
    if(stale==='hidden')f.document.hidden=true;
    check();check();
    if(stale==='hidden'){assert.equal(reads,0);continue;}
    assert.equal(reads,1);
    if(stale==='owner')w.BridgeChatSyncCache.owner=null;
    if(stale==='background')w.dispatchEvent(new Event('bridge-chat-foreground'));
    if(stale==='pagehide')w.dispatchEvent(new Event('pagehide'));
    if(stale==='late-network')w.dispatchEvent(new CustomEvent('codexbridge-native-offline-state',{detail:{networkAvailable:false}}));
    finish({foreground:stale!=='unavailable',networkAvailable:true});await tick();
    assert.equal(w.BridgeChatForeground,stale==='none',stale);
  }
});

test('after online proof, a failed first page restores the current subscription and retry only',async()=>{
  for(const change of ['failed','discarded','new-chat','new-owner','offline']){
    const f=offlineFixture(),events=[],selected={id:'test',provider:'codex',host:'local'};
    const view=f.context.chatTimeline={syncTarget:{},abort:new AbortController(),cancelWatch(){events.push('pause');},
      syncUpdates(){events.push('watch');},readFeedback:{fail:()=>events.push('retry')},wakeSync(){events.push('wake');},
      async syncRead(){
        events.push('read');
        if(change==='new-chat')f.context.chatTimeline=null;
        if(change==='new-owner')f.window.BridgeChatSyncCache.owner=null;
        if(change==='offline')await f.offline();
        if(change==='discarded')return null;
        throw Error('body interrupted');
      }};
    f.context.browserNavigation.read=()=>selected;
    f.context.sessionUrl=()=>'/sync';
    const api=f.context.api;f.context.api=path=>path.startsWith('/sync')?{index:[]}:api(path);
    await f.offline();assert.equal(f.reader.enabled,true);assert.equal(f.context.chatTimeline,view);
    await f.window.BridgeHotOffline.reconnect();
    assert.deepEqual(events,['pause','read',...(['failed','discarded'].includes(change)?['retry','watch']:change==='offline'?['pause']:[])],change);
  }
});

test('only a freshly authorized subscription may reuse the recovered cursor',async()=>{
 for(const initial of [1,undefined]){
  const f=offlineFixture(),calls=[];
  f.context.browserNavigation.read=()=>({id:'test',provider:'codex',host:'local'});
  f.context.sessionUrl=()=>'/sync';
  const api=f.context.api;
  f.context.api=async path=>path.startsWith('/sync')?{index:[]}:{...await api(path),initialUpdates:initial};
  f.context.chatTimeline={syncTarget:{},abort:new AbortController(),cancelWatch(){},
   async syncRead(){return {updateCursor:'resumed'};},async mergeSyncRecent(){calls.push('merge');},
   syncUpdates(){calls.push('watch');},wakeSync(cursor){calls.push(cursor);}};
  await f.offline();assert.equal(await f.window.BridgeHotOffline.reconnect(),true);
  assert.deepEqual(calls,['merge','watch',initial?'resumed':undefined]);
 }
});

test('a suspended proof cannot block or overwrite the new foreground connection',async()=>{
  const f=offlineFixture();await f.offline();let finish;
  const old=f.context.api;f.context.api=()=>new Promise(resolve=>finish=resolve);
  const pending=f.window.BridgeHotOffline.reconnect();await tick();
  f.window.BridgeChatForeground=false;f.window.dispatchEvent(new Event('bridge-chat-foreground'));
  f.context.api=old;f.window.BridgeChatForeground=true;f.window.dispatchEvent(new Event('bridge-chat-foreground'));
  await tick();assert.equal(f.reader.enabled,false);assert.equal(f.context.csrf,'fresh-csrf');
  finish({authenticated:false});assert.equal(await pending,false);assert.equal(f.context.csrf,'fresh-csrf');
});

test('visible Codex recovery only reattaches the existing desktop owner',async()=>{
  const Type=runInNewContext(readFileSync('web/features/chat/timeline-sync.js','utf8')+';ChatTimelineSync',{window:{},Date,AbortController});
  const calls=[],sync=Object.assign(Object.create(Type.prototype),{target:{reconnectUrl:'/reconnect',request:async(...args)=>calls.push(args)},
    abort:new AbortController(),host:{cached:false},watching:()=>true,value:{meta:{connected:false,access:{source:'desktop',canReconnect:true}}}});
  sync.host.openingConnection=true;
  assert.equal(await sync.recoverConnection(),false);assert.equal(calls.length,0);
  sync.host.openingConnection=false;
  assert.equal(await sync.recoverConnection(),false);assert.equal(calls.length,1);assert.deepEqual({...calls[0][1]},{progressive:true});
  await sync.recoverConnection();assert.equal(calls.length,1,'retry cooldown prevents duplicate owner probes');
  sync.value.meta.connected=true;assert.equal(await sync.recoverConnection(),true);
  for(const meta of [{connected:false,access:{source:'cli',canReconnect:true}},{connected:false,access:{source:'desktop',canReconnect:false}}]){
    sync.value.meta=meta;await sync.recoverConnection();assert.equal(calls.length,1);
  }
  sync.value.meta={connected:false,access:{source:'desktop',canReconnect:true}};sync.watching=()=>false;
  await sync.recoverConnection();assert.equal(calls.length,1,'hidden/background chat cannot reattach');
});

test('explicit password fallback consumes only its flag and does not log out an existing device',async()=>{
  const source=readFileSync('web/shell/app.js','utf8'),begin=source.indexOf('async function start(pairingToken=null){'),end=source.indexOf('\nasync function refreshComputer',begin);
  const calls=[],location=new URL('https://gateway.test/?login=password#chat~local');
  const context={window:{BridgeBootstrap:{waitingForAuth(){}},BridgeHotOffline:{startCloud:async()=>{calls.push('cloud');return false;}}},
    location,history:{replaceState:(_a,_b,path)=>calls.push(String(path))},URL,URLSearchParams,csrf:'',
    api:async path=>{calls.push(path);return {authenticated:true,passwordless:false,csrf:'token'};},
    showLogin:()=>calls.push('login'),enter:async()=>calls.push('enter'),$(){throw Error('unexpected UI');}};
  await runInNewContext(source.slice(begin,end)+';start()',context);
  assert.deepEqual(calls,['/#chat~local','/api/auth','login']);assert.equal(context.csrf,'token');
});

test('a verified hot resume opens the listener before reading and retains a concurrent edit',async()=>{
 for(const changed of [false,true]){
  const f=offlineFixture(),w=f.window,order=[];
  f.context.crypto=require('node:crypto').webcrypto;
  const Type=runInNewContext(['sync-transport','timeline-sync'].map(name=>readFileSync('web/features/chat/'+name+'.js','utf8')).join('\n')+';ChatTimelineSync',f.context);
  w.BridgeChatSyncCache.sessionEvents=true;
  f.context.browserNavigation.read=()=>({id:'test',provider:'codex',host:'local'});
  f.context.sessionUrl=()=>'/sync';
  const api=f.context.api;
  f.context.api=async path=>{if(path.startsWith('/sync')){order.push('proof');return {index:[]};}return {...await api(path),initialUpdates:1};};
  const target={updates:{kind:'session'}},host=f.context.chatTimeline={syncTarget:target,abort:new AbortController(),active:()=>true};
  const sync=host.sync=new Type({host,target});
  sync.enabled=true;
  w.BridgeUpdates.canFollow=()=>true;
  w.BridgeUpdates.listen=(spec,callback,options)=>{
   assert.ok(spec.follow);assert.ok(options.immediate);order.push('watch');
   void callback({cursor:changed?'stream.2':'stream.1'});return ()=>{};
  };
  sync.read=async mode=>{order.push(mode);return {index:[],updateCursor:'stream.2'};};
  sync.mergeRecent=page=>{sync.value=page;};
  const range={start:'first',end:'last'};
  sync.ranges.set(range.start,range);sync.accept=()=>{};
  Object.assign(host,{cancelWatch:()=>sync.cancelWatch(),syncUpdates:()=>sync.updates(),wakeSync:c=>sync.resume(c),
   async syncRead(){order.push('manual');return {index:[],updateCursor:target.follow?'stream.1':undefined};},
   mergeSyncRecent:page=>sync.mergeRecent(page)});
  await f.offline();assert.equal(await w.BridgeHotOffline.reconnect(),true);
  await tick();
  assert.deepEqual(order.slice(0,3),['proof','watch','manual']);
  assert.equal(order.filter(x=>x==='recent').length,changed?1:0);
  assert.ok(order.includes('range'));
  assert.equal(sync.value.updateCursor,changed?'stream.2':'stream.1');
  sync.dispose();
 }
});
