'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const tick=()=>new Promise(setImmediate);
const app=fs.readFileSync('web/shell/app.js','utf8');
function fixture(){
  const window=new EventTarget(),document=new EventTarget(),timers=new Map(),frames=new Map(),sockets=[],requests=[],notices=[],painted=[];
  let serial=0,authorized=true;
  document.hidden=false;
  window.requestAnimationFrame=fn=>{frames.set(++serial,fn);return serial;};window.cancelAnimationFrame=id=>frames.delete(id);
  const context=vm.createContext({window,document,Event,URL,URLSearchParams,TextEncoder,TextDecoder,AbortController,Error,queueMicrotask,BridgeI18n:{t:x=>x},
    location:new URL('https://fixture.invalid/'),navigator:{onLine:true},csrf:'fixture',hostUrl:x=>x,t:x=>x,timelineText:x=>x,
    setTimeout(fn,ms){timers.set(++serial,{fn,ms});return serial;},clearTimeout:id=>timers.delete(id),
    authLost(){authorized=false;window.BridgeUpdates.suspend();},
    WebSocket:class{constructor(){sockets.push(this);}send(){}close(){this.closed=true;}push(){this.onmessage({data:'{"changed":[0],"unavailable":[]}'});}},
    fetch(url,options){return new Promise(resolve=>requests.push({url,options,resolve}));},
  });
  for(const path of ['web/shared/page-lifecycle.js','web/shared/read-diagnostics.js','web/shared/updates.js','web/features/chat/sync-transport.js'])vm.runInContext(fs.readFileSync(path,'utf8'),context);
  vm.runInContext(app.slice(app.indexOf('async function api('),app.indexOf('const workbench='))+'\nwindow.apiForTest=api;',context);
  const Type=vm.runInContext(fs.readFileSync('web/features/chat/timeline-sync.js','utf8')+';ChatTimelineSync',context);
  const host={abort:new AbortController(),active:()=>authorized,cached:false,following:false,status:value=>notices.push(value),renderSync:page=>painted.push(page.value?.meta?.revision)};
  const target={url:'/api/sessions/fixture/sync',updates:{kind:'session'},authorized:()=>authorized,request:window.apiForTest};
  const chat=new Type({host,target});chat.enabled=true;
  const page=revision=>({sourceVersion:String(revision),index:[],rows:[],turns:[],meta:{revision,connected:true,requests:[]}});
  chat.accept(page(0));chat.updates();window.BridgeUpdates.bind('fixture',()=>{authorized=false;});
  return {window,document,context,chat,notices,painted,requests,sockets,timers,page,
    async open(){const next=[...timers].find(([,x])=>x.ms===80);assert.ok(next);timers.delete(next[0]);next[1].fn();await tick();},
    async frame(){const next=[...frames.values()];frames.clear();for(const fn of next)fn();await tick();},
    respond(request,value,status=200){request.resolve({ok:status<400,status,json:()=>Promise.resolve(value)});},
    close(){chat.dispose();window.BridgeUpdates.suspend();},
  };
}

test('production subscription, sync transport and API resume after a cancelled navigation',async()=>{
  const f=fixture();await f.open();f.sockets[0].push();await tick();assert.equal(f.requests.length,1);
  let finishBody;f.respond(f.requests[0],new Promise(resolve=>finishBody=resolve));await tick();
  f.window.dispatchEvent(new Event('beforeunload'));
  assert.equal(f.requests[0].options.signal.aborted,true);assert.equal(f.sockets[0].closed,true);
  await f.frame();await tick();assert.equal(f.requests.length,2,'the obsolete body cannot hold a surviving reader');
  finishBody(f.page(1));await tick();
  assert.deepEqual(f.painted,[0],'the cancelled body cannot update the page after recovery');
  assert.equal(f.requests.length,2,'resume preserves a pending refresh while the old read settles');
  f.respond(f.requests[1],f.page(2));await tick();
  assert.deepEqual(f.painted,[0,2]);assert.deepEqual(f.notices,[]);f.close();
});

test('rapid route changes keep one read active and eventually render the newest revision',async()=>{
  const f=fixture();await f.open();f.sockets[0].push();await tick();
  for(let i=0;i<5;i++)f.window.dispatchEvent(new Event('bridge-channel-changed'));
  await tick();assert.equal(f.requests.length,2);
  assert.equal(f.requests[0].options.signal.aborted,true);
  f.respond(f.requests[0],f.page(1));await tick();assert.equal(f.requests.length,2);
  f.respond(f.requests[1],f.page(2));await tick();assert.deepEqual(f.painted,[0,2]);f.close();
});

test('an ignored abort after HTTP 200 cannot hold a fresh route or deliver stale authentication',async()=>{
  const f=fixture();await f.open();f.sockets[0].push();await tick();
  let finish;f.respond(f.requests[0],new Promise(resolve=>finish=resolve),401);await tick();
  const write=f.window.apiForTest('/api/sessions/fixture/respond',{requestId:'q'});
  for(let i=0;i<5;i++)f.window.dispatchEvent(new Event('bridge-channel-changed'));
  await tick();
  assert.equal(f.requests.length,3);
  assert.equal(f.requests[1].options.signal,undefined);
  f.respond(f.requests[2],f.page(2));await tick();assert.deepEqual(f.painted,[0,2]);
  finish({authStatus:'revoked'});await tick();assert.equal(f.chat.active(),true);
  f.respond(f.requests[1],{status:'accepted'});assert.equal((await write).status,'accepted');
  assert.equal(f.requests.length,3);f.close();
});

test('actual pagehide cannot be undone by native foreground or channel success',async()=>{
  const f=fixture();await f.open();
  f.window.dispatchEvent(new Event('pagehide'));
  f.window.dispatchEvent(new Event('bridge-chat-foreground'));f.window.dispatchEvent(new Event('bridge-channel-changed'));await f.frame();
  assert.equal(f.requests.length,0);assert.equal(f.timers.size,0);
  f.window.dispatchEvent(new Event('pageshow'));await f.open();f.sockets.at(-1).push();await tick();
  assert.equal(f.requests.length,1);f.respond(f.requests[0],f.page(1));await tick();f.close();
});

test('a resumed document may check auth but revoked authorization never restarts chat reads',async()=>{
  const f=fixture();await f.open();f.window.dispatchEvent(new Event('beforeunload'));await f.frame();
  const pending=f.window.apiForTest('/api/auth'),failure=assert.rejects(pending,{status:401});
  const auth=f.requests.find(request=>request.url==='/api/auth');assert.ok(auth);
  f.respond(auth,{error:'expired',authStatus:'expired'},401);await failure;await tick();
  const count=f.requests.length;
  f.window.dispatchEvent(new Event('bridge-channel-changed'));f.window.dispatchEvent(new Event('pageshow'));await f.frame();
  assert.equal(f.requests.length,count);assert.equal(f.timers.size,0);f.close();
});

test('background page restoration does not resume subscriptions until native foreground',async()=>{
  const f=fixture();await f.open();f.window.BridgeChatForeground=false;
  f.window.dispatchEvent(new Event('pagehide'));f.window.dispatchEvent(new Event('pageshow'));
  await f.frame();assert.equal(f.requests.length,0);assert.equal(f.timers.size,0);
  f.window.BridgeChatForeground=true;f.window.dispatchEvent(new Event('bridge-chat-foreground'));
  await f.open();f.sockets.at(-1).push();await tick();assert.equal(f.requests.length,1);
  f.respond(f.requests[0],f.page(1));await tick();f.close();
});

test('a restored chat catches up once without waiting for another socket event',async()=>{
  const f=fixture();await f.open();
  const report=value=>{f.window.BridgeChatForeground=value;f.window.dispatchEvent(new Event('bridge-chat-foreground'));};
  report(false);f.document.hidden=true;f.document.dispatchEvent(new Event('visibilitychange'));
  report(true);await tick();assert.equal(f.requests.length,0);
  f.document.hidden=false;f.document.dispatchEvent(new Event('visibilitychange'));report(true);report(true);await tick();
  assert.equal(f.requests.length,1);
  assert.match(f.requests[0].url,/\/sync\?mode=recent/);assert.equal(f.requests[0].options.body,undefined);
  f.respond(f.requests[0],f.page(1));await tick();
  assert.deepEqual(f.painted,[0,1]);assert.equal(f.requests.length,1);f.close();
});

test('a late foreground signal repairs an opening blocked by the host, even on a quiet stream',async()=>{
  const f=fixture();f.chat.cancelWatch();f.chat.enabled=false;
  f.window.BridgeChatForeground=false;f.window.dispatchEvent(new Event('bridge-chat-foreground'));
  await f.chat.start();f.chat.updates();assert.equal(f.requests.length,0);
  f.window.BridgeChatForeground=true;f.window.dispatchEvent(new Event('bridge-chat-foreground'));await tick();
  assert.equal(f.requests.length,1);f.respond(f.requests[0],f.page(2));await tick();
  assert.deepEqual(f.painted,[0,2]);f.close();
});

test('a missing foreground event is repaired even when the authorized native port replies immediately',async()=>{
  const f=fixture();f.chat.cancelWatch();f.chat.enabled=false;
  const w=f.window;let checks=0;
  w.OfflineChatReader={enabled:false};w.BridgeChatSyncCache={owner:{gatewayId:'g',identity:'u'}};
  w.CodexBridgeNativeOffline={request:async event=>{
    assert.equal(event.type,'state');checks++;return {foreground:true,networkAvailable:true};
  }};
  f.context.CustomEvent=class extends Event{constructor(type,init){super(type);this.detail=init?.detail;}};
  vm.runInContext(fs.readFileSync('web/features/chat/offline-reader/hot-offline.js','utf8'),f.context);
  w.BridgeChatForeground=false;w.dispatchEvent(new Event('bridge-chat-foreground'));
  await f.chat.start();f.chat.updates();await tick();
  assert.equal(checks,1);assert.equal(f.requests.length,1);
  assert.match(w.BridgeReadDiagnostics.summary(),/state-confirmed/);
  f.respond(f.requests[0],f.page(1));await tick();
  assert.deepEqual(f.painted,[0,1]);assert.equal(checks,1);f.close();
});

test('a discarded recent page leaves an actionable retry and never overwrites the preview',async()=>{
  const f=fixture();let failed=0;
  f.chat.host.readFeedback={begin(){},fail(){failed++;},contentChanged(){},finish(){}};
  f.chat.target.scope='test';
  f.window.BridgeChatSyncCache={onlineKnown:()=>new URLSearchParams(),onlinePage:()=>({discarded:true})};
  const read=f.chat.start();await tick();f.respond(f.requests[0],f.page(1));await read;
  assert.equal(failed,1);assert.deepEqual(f.painted,[0]);
  delete f.window.BridgeChatSyncCache;
  const next=f.chat.start();await tick();f.respond(f.requests[1],f.page(2));await next;
  assert.deepEqual(f.painted,[0,2]);f.close();
});

test('a quiet history discovery cannot keep retry disabled forever, and completion cancels the deadline',()=>{
  const f=fixture(),nodes=()=>({classList:{contains:()=>false,add(){},remove(){}},setAttribute(){},append(){},prepend(){},remove(){}});
  f.document.createElement=nodes;
  vm.runInContext(fs.readFileSync('web/features/chat/reading-state.js','utf8'),f.context);
  const feedback=f.chat.host.readFeedback=f.window.BridgeChatReading.feedback({viewport:nodes(),hasContent:()=>false,retry(){}});
  const pending={...f.page(1),meta:{loadingHistory:true}};
  feedback.begin();f.chat.accept(pending);f.chat.accept(pending);
  const timers=()=>[...f.timers.values()].filter(t=>t.ms===30000);
  assert.equal(timers().length,1);timers()[0].fn();assert.equal(feedback.button.disabled,false);
  assert.match(f.window.BridgeReadDiagnostics.summary(),/history-timeout/);
  feedback.begin();f.chat.accept(pending);f.chat.accept(f.page(2));
  assert.equal(timers().length,0);assert.equal(feedback.state,null);feedback.dispose();f.close();
});

test('a pending body times out, releases its reader and cannot replace the next page',async()=>{
  const f=fixture();let failed=0,finish;
  f.chat.host.readFeedback={begin(){},fail(){failed++;},contentChanged(){},finish(){}};
  const read=f.chat.start();await tick();
  f.respond(f.requests[0],new Promise(resolve=>finish=resolve));await tick();
  const log=f.window.BridgeReadDiagnostics;
  assert.match(log.summary(),/headers recent manual #1 HTTP 200/);
  assert.doesNotMatch(log.summary(),/decoded/);
  const deadline=[...f.timers.values()].find(x=>x.ms===30000);
  assert.ok(deadline);deadline.fn();assert.ok(f.requests[0].options.signal.aborted);
  let failure;
  const rejected=read.catch(error=>{failure=error;});
  await tick();assert.equal(failure?.code,'chat_read_timeout');
  finish(f.page(1));await rejected;
  assert.match(log.summary(),/timeout recent manual #1/);
  assert.equal(failed,1);assert.deepEqual(f.painted,[0]);
  const retry=f.chat.start();await tick();f.respond(f.requests[1],f.page(2));await retry;
  assert.deepEqual(f.painted,[0,2]);assert.equal([...f.timers.values()].some(x=>x.ms===30000),false);
  assert.match(log.summary(),/decoded recent manual #2/);f.close();
});

test('an early read cancelled before subscription is replaced only on a surviving document',async()=>{
  const f=fixture();f.chat.cancelWatch();f.chat.enabled=false;
  const first=f.window.BridgeChatSync.begin(f.chat.target,()=>true);await tick();
  f.window.dispatchEvent(new Event('beforeunload'));f.respond(f.requests[0],f.page(1));await f.frame();
  f.chat.initial=first;const opening=f.chat.start();await tick();
  assert.equal(f.requests.length,2);f.respond(f.requests[1],f.page(2));await opening;
  assert.deepEqual(f.painted,[0,2]);f.close();
});

test('read diagnostics distinguish lifecycle, native flags and failures without identifying a conversation',async()=>{
  const f=fixture(),log=f.window.BridgeReadDiagnostics;
  f.window.BridgeChatForeground=false;f.window.dispatchEvent(new Event('bridge-chat-foreground'));
  await f.chat.start();
  assert.match(log.summary(),/inactive recent manual .*fg=0/);
  f.window.BridgeChatForeground=true;
  f.chat.target.url='/api/sessions/private-session/sync?secret=token';
  const read=f.chat.start();await tick();
  f.respond(f.requests[0],{error:'private text with user@example.com',code:'private-key'},403);
  await assert.rejects(read,{status:403});
  log.record('private-event');log.record('read',{mode:'private-mode',source:'private-source',provider:'private-agent',status:'private'});
  assert.match(log.summary(),/http-error recent manual #1 HTTP 403/);
  assert.doesNotMatch(log.summary(),/private|@|fixture|token|secret|\/api|https:/);
  for(let i=0;i<80;i++)log.record('retry');
  assert.equal(log.summary().match(/ retry /g).length,64);
  log.clear();assert.doesNotMatch(log.summary(),/retry|HTTP/);f.close();
});

test('lifecycle cancellation is silent while genuine failures still reach the toast',()=>{
  const f=fixture(),node={hidden:true};
  f.document.querySelectorAll=()=>[];f.context.$=()=>node;
  vm.runInContext(app.slice(app.indexOf('function toast('),app.indexOf('function renderHostErrors(')),f.context);
  f.context.toast(Object.assign(Error('Page read cancelled'),{name:'AbortError',code:'page_read_cancelled'}));
  assert.equal(node.hidden,true);
  f.context.toast(Object.assign(Error('read timed out'),{name:'AbortError',code:'timeout'}));
  assert.equal(node.textContent,'read timed out');assert.equal(node.hidden,false);f.close();
});

for(const switching of [false,true])test('a path replacement releases only old selected reads, never a new read or a write (switching '+switching+')',async()=>{
  const f=fixture();f.window.CodexBridgeNativeOffline={};f.window.BridgeChannelLink={switching};
  const path=networkEpoch=>f.window.dispatchEvent(Object.assign(new Event('codexbridge-native-offline-state'),
    {detail:{networkEpoch,networkAvailable:true,foreground:true}}));
  path('a');await f.open();
  const api=f.window.apiForTest;
  const stalled=api('/api/sessions/stale/sync',undefined,undefined,undefined,false,'recent');
  const cancelled=assert.rejects(stalled,{code:'page_read_cancelled'});
  const write=api('/api/sessions/id/stop',{});path('b');
  const newer=api('/api/sessions/current/sync',undefined,undefined,undefined,false,'recent');
  const [old,action,fresh]=f.requests;
  const recovery=[...f.timers].find(([,x])=>x.ms===450);assert.ok(recovery);
  f.timers.delete(recovery[0]);recovery[1].fn();await tick();
  if(switching){
    assert.equal(old.options.signal.aborted,false);
    const fallback=[...f.timers].find(([,x])=>x.ms===750);assert.ok(fallback);
    f.timers.delete(fallback[0]);fallback[1].fn();await tick();
  }
  assert.equal(old.options.signal.aborted,true);
  assert.ok(!action.options.signal?.aborted);
  assert.equal(fresh.options.signal.aborted,false);
  f.respond(old,{});f.respond(fresh,{});f.respond(action,{});
  await cancelled;
  await Promise.all([newer,write]);
  assert.equal(f.requests.filter(r=>r.url.endsWith('/stop')).length,1);
  f.close();
});

test('file blocks wait for overlapping chat actions but not for a hung request, auth or an idle subscription',async()=>{
  const f=fixture();await f.open();
  const gate=f.window.BridgePageLifecycle;
  const post=(path)=>f.window.apiForTest(path,{});
  const first=post('/api/sessions/thread/stop'),second=post('/api/desktop-sessions/provider/respond?id=1');
  let ready=false;
  const waiting=gate.beforeTransfer().then(()=>{ready=true;});await tick();assert.equal(ready,false);
  f.respond(f.requests[0],{});await first;assert.equal(ready,false);
  f.respond(f.requests[1],{});await second;await waiting;assert.equal(ready,true);
  const read=f.window.apiForTest('/api/desktop-sessions/provider/sync',undefined,undefined,undefined,false,{kind:'session'});
  const timeout=gate.beforeTransfer();
  const [key,timer]=[...f.timers].find(([,t])=>t.ms>0&&t.ms<=200);
  f.timers.delete(key);timer.fn();await timeout;
  f.respond(f.requests[2],{});await read;
  const login=f.window.apiForTest('/api/auth');
  assert.equal(gate.beforeTransfer(),undefined);f.respond(f.requests[3],{});await login;
  const send=post('/api/desktop-sessions/any/send'),stop=new AbortController();
  const held=gate.beforeTransfer(stop.signal);stop.abort();await held;
  assert.ok(!f.requests[4].options.signal?.aborted);
  f.respond(f.requests[4],{},409);await assert.rejects(send);
  assert.equal(gate.beforeTransfer(),undefined);
  f.close();assert.equal(f.timers.size,0);
});

test('native task stops and side-chat sends have the same bounded priority as chat actions',async()=>{
  const f=fixture();await f.open();
  const gate=f.window.BridgePageLifecycle;
  for(const route of ['zcode/stop-task','antigravity/stop-task','antigravity/create-side-chat']){
    const sent=f.window.apiForTest('/api/desktop-sessions/'+route+'?host=local',{});
    const waiting=gate.beforeTransfer();
    assert.ok(waiting,route);
    f.respond(f.requests.at(-1),{});await sent;await waiting;
    assert.equal(gate.beforeTransfer(),undefined);
  }
  f.close();assert.equal(f.timers.size,0);
});
