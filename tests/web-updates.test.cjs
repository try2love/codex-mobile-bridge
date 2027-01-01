'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const {readFileSync}=require('node:fs');
const {runInNewContext}=require('node:vm');
const source=readFileSync('web/shared/updates.js','utf8');
const tick=()=>new Promise(setImmediate);
async function runTimer(f,ms){const entry=[...f.timers].find(([,value])=>value.ms===ms);assert.ok(entry,`missing ${ms}ms timer`);f.timers.delete(entry[0]);entry[1].fn();await tick();}

function fixture(extra={}){
  const window=new EventTarget(),document=new EventTarget(),timers=new Map();let serial=0;
  document.hidden=false;
  const context={window,document,location:new URL('https://gateway.test/'),URL,navigator:{onLine:true},AbortController,TextDecoder,
    setTimeout(fn,ms){timers.set(++serial,{fn,ms});return serial;},clearTimeout:id=>timers.delete(id),...extra};
  runInNewContext(source,context);
  return {window,document,context,updates:window.BridgeUpdates,timers,async open(){
    const next=[...timers].find(([,entry])=>entry.ms===80);assert.ok(next);timers.delete(next[0]);next[1].fn();await tick();
  }};
}

test('one WebSocket subscribes to multiple topics and reconciles after a hidden page returns',async()=>{
  const sockets=[];
  class WebSocket {
    constructor(url,protocols){sockets.push(this);this.url=url;this.protocols=protocols;}
    send(data){this.data=JSON.parse(data);}
    close(){this.closed=true;}
    push(value){this.onmessage({data:JSON.stringify(value)});}
  }
  const f=fixture({WebSocket,fetch(){assert.fail('direct socket should be used');}}),counts=[0,0];
  f.updates.listen({kind:'clients'},()=>counts[0]++);
  f.updates.listen({kind:'notifications'},()=>counts[1]++);
  f.updates.bind('fixture',()=>assert.fail('unexpected auth failure'));
  await f.open();assert.equal(sockets.length,1);assert.equal(sockets[0].url,'wss://gateway.test/api/updates');
  assert.deepEqual([...sockets[0].protocols],['bridge.updates.v1','fixture']);
  sockets[0].onopen();assert.deepEqual(sockets[0].data.specs.map(spec=>spec.kind),['clients','notifications']);
  sockets[0].push({changed:[0,1],unavailable:[]});sockets[0].push({heartbeat:true});await tick();
  assert.deepEqual(counts,[1,1]);
  f.document.hidden=true;f.document.dispatchEvent(new Event('visibilitychange'));
  assert.equal(sockets[0].closed,true);sockets[0].push({changed:[1],unavailable:[]});await tick();
  assert.deepEqual(counts,[1,1]);
  f.document.hidden=false;f.document.dispatchEvent(new Event('visibilitychange'));await f.open();
  sockets[1].onopen();sockets[1].push({changed:[0,1],unavailable:[]});await tick();
  assert.deepEqual(counts,[2,2]);f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('relayed event stream stays idle on heartbeats and coalesces changes during a read',async()=>{
  const calls=[];
  const f=fixture({WebSocket:class{constructor(){assert.fail('relay uses the HTTP stream');}},async fetch(path,options){
    const body=new ReadableStream({start(controller){
      calls.push({path,options,push:text=>controller.enqueue(new TextEncoder().encode(text))});
      options.signal.addEventListener('abort',()=>controller.close(),{once:true});
    }});
    return new Response(body,{headers:{'Content-Type':'text/event-stream'}});
  }});
  f.window.BridgeSharedRelay=true;f.window.BridgeRelayURL=path=>'/d/test'+path;
  let reads=0,release;
  f.updates.listen({kind:'clients'},()=>{if(++reads===1)return new Promise(done=>release=done);});
  f.updates.bind('fixture',()=>assert.fail('unexpected auth failure'));
  await f.open();assert.equal(calls.length,1);assert.equal(calls[0].path,'/d/test/api/updates');
  assert.equal(calls[0].options.headers['X-CSRF-Token'],'fixture');
  calls[0].push(': heartbeat\n\n');await tick();assert.equal(reads,0);
  for(let i=0;i<100;i++)calls[0].push('data: {"changed":[0],"unavailable":[]}\n\n');
  await tick();assert.equal(reads,1);release();await tick();assert.equal(reads,2);
  f.updates.suspend();await tick();assert(calls[0].options.signal.aborted);
});

test('a failed consumer retries its read while a healthy subscription only sends heartbeats',async()=>{
  let push,reads=0,errors=0;
  const f=fixture({async fetch(){return new Response(new ReadableStream({start(c){push=text=>c.enqueue(new TextEncoder().encode(text));}}),{headers:{'Content-Type':'text/event-stream'}});}});
  f.window.BridgeSharedRelay=true;
  f.updates.listen({kind:'session'},async()=>{if(++reads===1)throw Object.assign(Error('temporary failure'),{status:503});},{failed(){errors++;}});
  f.updates.bind('fixture',()=>{});await f.open();push('data: {"changed":[0],"unavailable":[]}\n\n');await tick();
  for(let i=0;i<10;i++){push(': heartbeat\n\n');await tick();}
  assert.equal(reads,1);assert.equal(errors,1);await runTimer(f,1000);assert.equal(reads,2);
  assert.deepEqual([...f.timers.values()].map(x=>x.ms),[40000]);f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('consumer retries and late failures cannot escape an authentication scope or unlisten',async()=>{
  let push,finish,reads=0;
  const f=fixture({async fetch(){return new Response(new ReadableStream({start(c){push=text=>c.enqueue(new TextEncoder().encode(text));}}),{headers:{'Content-Type':'text/event-stream'}});}});
  f.window.BridgeSharedRelay=true;
  const off=f.updates.listen({kind:'clients'},()=>{reads++;return new Promise((_,reject)=>finish=reject);});
  f.updates.bind('first',()=>{});await f.open();push('data: {"changed":[0],"unavailable":[]}\n\n');await tick();
  f.updates.bind('second',()=>{});finish(Error('old result'));await tick();
  assert.equal([...f.timers.values()].some(x=>x.ms===1000),false);off();f.updates.suspend();await tick();assert.equal(f.timers.size,0);assert.equal(reads,1);
});

for(const status of [404,405,501])test(`unsupported update endpoint ${status} falls back to scoped visible reads`,async()=>{
  let reads=0,calls=0;
  const f=fixture({async fetch(){calls++;return new Response('{}',{status,headers:{'Content-Type':'application/json'}});}});
  f.window.BridgeSharedRelay=true;f.updates.listen({kind:'clients'},()=>{reads++;});f.updates.bind('fixture',()=>{});await f.open();
  assert.equal(reads,1);await runTimer(f,3000);assert.equal(reads,2);assert.equal(calls,1);
  f.document.hidden=true;f.document.dispatchEvent(new Event('visibilitychange'));assert.equal(f.timers.size,0);
  f.document.hidden=false;f.document.dispatchEvent(new Event('visibilitychange'));await f.open();assert.equal(reads,3);assert.equal(calls,1);
  f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('authentication rejection never enables compatibility polling',async()=>{
  let reads=0,rejected=0;
  const f=fixture({async fetch(){return new Response('{"authStatus":"revoked"}',{status:401,headers:{'Content-Type':'application/json'}});}});
  f.window.BridgeSharedRelay=true;f.updates.listen({kind:'clients'},()=>{reads++;});f.updates.bind('fixture',()=>{rejected++;});await f.open();
  assert.equal(reads,0);assert.equal(rejected,1);assert.equal(f.timers.size,0);f.updates.suspend();
});

test('production chat timeline recovers the final update after a transient recent-page failure',async()=>{
  let push,reads=0,merged=0;const notices=[];
  const f=fixture({timelineText:value=>value,async fetch(){return new Response(new ReadableStream({start(c){push=text=>c.enqueue(new TextEncoder().encode(text));}}),{headers:{'Content-Type':'text/event-stream'}});}});
  f.window.BridgeSharedRelay=true;
  const Type=runInNewContext(readFileSync('web/features/chat/timeline-sync.js','utf8')+';ChatTimelineSync',f.context);
  const sync=Object.assign(Object.create(Type.prototype),{active:()=>true,target:{updates:{kind:'session'}},abort:new AbortController(),enabled:true,version:'old',host:{status:value=>notices.push(value)},refreshRunning(){},unavailable:()=>false,
    read:async()=>{if(++reads===1)throw Object.assign(Error('busy'),{status:503});return {sourceVersion:'new'};},mergeRecent:async()=>{merged++;},reconcile:async()=>{}});
  sync.updates();f.updates.bind('fixture',()=>{});await f.open();push('data: {"changed":[0],"unavailable":[]}\n\n');await tick();
  assert.equal(reads,1);assert.equal(notices.at(-1),'重新连接中');push(': heartbeat\n\n');await tick();await runTimer(f,1000);
  assert.equal(reads,2);assert.equal(merged,1);f.updates.suspend();await tick();
});

function observedChat(f,read){
  const notices=[],rendered=[],writes=[];
  f.window.BridgeChatSync={foreground:()=>true};
  const Type=runInNewContext(readFileSync('web/features/chat/timeline-sync.js','utf8')+';ChatTimelineSync',f.context);
  const host={abort:new AbortController(),active:()=>true,cached:false,following:false,
    status:value=>notices.push(value),renderSync(page){
      const meta=page.value?.meta||{};rendered.push(meta);notices.push(meta.connected?'已连接':'暂未连接');
    }};
  const sync=new Type({host,target:{updates:{kind:'session'},reconnectUrl:'/reconnect',request:async(...args)=>{writes.push(args);return {ok:true};}}});
  sync.enabled=true;sync.read=read;
  const page=connected=>({sourceVersion:'unchanged-transcript',index:[],rows:[],turns:[],meta:{connected,requests:[],access:{source:'desktop',canReconnect:true}}});
  sync.accept(page(true));sync.updates();
  return {sync,notices,rendered,writes,page};
}

test('a write supersedes a pending desktop snapshot without dropping the live subscription',async()=>{
 const f=fixture({timelineText:value=>value});
 let finish,reads=0;
 const chat=observedChat(f,async()=>++reads===1?new Promise(done=>finish=done):chat.page(true));
 const pending=chat.sync.readChange(),subscription=chat.sync.unlisten;
 chat.sync.afterWrite();chat.sync.afterWrite();
 finish(chat.page(false));await pending;
 assert.equal(chat.sync.unlisten,subscription);
 assert.equal(reads,2);assert.deepEqual(chat.notices,['已连接','已连接']);
 assert.deepEqual(chat.writes,[]);chat.sync.dispose();f.updates.suspend();
});

test('verified channel handoff replaces a silent old socket and immediately refreshes the visible chat',async()=>{
 const sockets=[];let streams=0,reads=0;
 const f=fixture({timelineText:value=>value,WebSocket:class{
  constructor(){sockets.push(this);}send(){}close(){this.closed=true;}
 },async fetch(){streams++;return new Response(new ReadableStream(),{headers:{'Content-Type':'text/event-stream'}});}});
 const chat=observedChat(f,async()=>{reads++;return chat.page(true);});
 f.updates.bind('fixture',()=>assert.fail('handoff must preserve authentication'));await f.open();
 assert.equal(sockets.length,1);
 // The native peer has already verified the replacement HTTPS route. The
 // document stays on its LAN origin and the old socket never emits close.
 f.window.BridgeChannelLink={alternate:true};
 f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
 assert.equal(sockets[0].closed,true,'do not wait for the old 40s watchdog');
 assert.equal(reads,1,'read current state immediately on the authenticated new route');
 await f.open();assert.equal(streams,1);assert.equal(sockets.length,1);
 assert.equal(chat.writes.length,0);assert.equal(chat.notices.at(-1),'已连接');
 chat.sync.dispose();f.updates.suspend();await tick();
});

test('verified return to the original route cancels the stream and ignores its late data',async()=>{
 const sockets=[],streams=[];let reads=0;
 const f=fixture({WebSocket:class{constructor(){sockets.push(this);}send(){}close(){}},async fetch(path,options){
  return new Response(new ReadableStream({start(controller){streams.push({options,push:()=>controller.enqueue(new TextEncoder().encode('data: {"changed":[0],"unavailable":[]}\n\n'))});}}),{headers:{'Content-Type':'text/event-stream'}});
 }});
 f.window.BridgeChannelLink={alternate:true};
 f.updates.listen({kind:'session'},()=>{reads++;});f.updates.bind('fixture',()=>assert.fail('same binding'));await f.open();
 f.window.BridgeChannelLink.alternate=false;f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
 assert.equal(streams[0].options.signal.aborted,true);assert.equal(reads,1);
 streams[0].push();await tick();assert.equal(reads,1,'old route cannot refresh the new connection');
 await f.open();assert.equal(sockets.length,1);f.updates.suspend();
});

test('handoff clears consumer retry delays and coalesces repeated changes behind an in-flight read',async()=>{
 let socket,reads=0,healthy=false,release;
 const f=fixture({WebSocket:class{constructor(){socket=this;}send(){}close(){}push(){this.onmessage({data:'{"changed":[0],"unavailable":[]}'});}}});
 f.updates.listen({kind:'session'},()=>{reads++;if(!healthy)return false;return new Promise(resolve=>release=resolve);});
 f.updates.bind('fixture',()=>{});await f.open();socket.push();await tick();
 assert.ok([...f.timers.values()].some(value=>value.ms===1000));
 healthy=true;f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
 assert.equal(reads,2);assert.equal([...f.timers.values()].some(value=>value.ms===1000),false);
 f.window.dispatchEvent(new Event('bridge-channel-changed'));f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
 assert.equal(reads,2);release();await tick();assert.equal(reads,3,'one pending refresh survives rapid changes');
 f.updates.suspend();release();await tick();assert.equal(f.timers.size,0);
});

for(const inactive of ['hidden','native-background','offline','suspended'])test(`handoff never resumes a ${inactive} page`,async()=>{
 let reads=0;
 const f=fixture({WebSocket:class{constructor(){}send(){}close(){}}});
 f.updates.listen({kind:'session'},()=>{reads++;});f.updates.bind('fixture',()=>{});await f.open();
 if(inactive==='hidden')f.document.hidden=true;
 if(inactive==='native-background')f.window.BridgeChatForeground=false;
 if(inactive==='offline')f.context.navigator.onLine=false;
 if(inactive==='suspended')f.updates.suspend();
 f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
 assert.equal(reads,0);assert.equal(f.timers.size,0);f.updates.suspend();
});

test('fresh native changes bypass a failed chat read backoff without waiting for its 30 second timer',async()=>{
 let socket,healthy=false,reads=0;
 const f=fixture({timelineText:value=>value,WebSocket:class{
  constructor(){socket=this;}send(){}close(){}
  push(value){this.onmessage({data:JSON.stringify(value)});}
 }});
 const chat=observedChat(f,async()=>{reads++;if(!healthy)throw Object.assign(Error('temporary outage'),{status:503});return {...chat.page(true),meta:{...chat.page(true).meta,status:'active'}};});
 f.updates.bind('fixture',()=>assert.fail('no authentication change'));await f.open();
 socket.push({changed:[0],unavailable:[]});await tick();
 for(const delay of [1000,2000,4000,8000,16000])await runTimer(f,delay);
 assert.equal(reads,6);assert.ok([...f.timers.values()].some(timer=>timer.ms===30000));
 healthy=true;socket.push({heartbeat:true});await tick();assert.equal(reads,6);
 socket.push({changed:[0],unavailable:[]});await tick();
 assert.equal(reads,7,'new content must be read immediately while the old retry timer is pending');
 assert.equal(chat.rendered.at(-1).status,'active');
 assert.equal([...f.timers.values()].some(timer=>timer.ms===30000),false);
 assert.equal(chat.writes.length,0,'read recovery must never replay a send');
 chat.sync.dispose();f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('a change arriving during a failed read is consumed before scheduling a retry',async()=>{
 let socket,finish,reads=0;
 const f=fixture({WebSocket:class{constructor(){socket=this;}send(){}close(){}push(value){this.onmessage({data:JSON.stringify(value)});}}});
 f.updates.listen({kind:'session'},()=>++reads===1?new Promise(resolve=>finish=resolve):true);
 f.updates.bind('fixture',()=>{});await f.open();socket.push({changed:[0],unavailable:[]});await tick();
 for(let i=0;i<10;i++)socket.push({changed:[0],unavailable:[]});
 finish(false);await tick();assert.equal(reads,2);assert.equal([...f.timers.values()].some(timer=>timer.ms===1000),false);
 f.updates.suspend();await tick();
});

test('a successful unchanged chat read clears a transient foreground connection notice',async()=>{
  let push,reads=0;
  const f=fixture({timelineText:value=>value,async fetch(){return new Response(new ReadableStream({start(c){push=text=>c.enqueue(new TextEncoder().encode(text));}}),{headers:{'Content-Type':'text/event-stream'}});}});
  f.window.BridgeSharedRelay=true;
  const chat=observedChat(f,async()=>{if(++reads===1)throw Object.assign(Error('brief network loss'),{status:503});return chat.page(true);});
  f.updates.bind('fixture',()=>assert.fail('network recovery must not change identity'));await f.open();
  push('data: {"changed":[0],"unavailable":[]}\n\n');await tick();
  assert.equal(chat.notices.at(-1),'重新连接中');
  for(let i=0;i<10;i++){push(': heartbeat\n\n');await tick();}
  assert.equal(reads,1);await runTimer(f,1000);
  assert.equal(reads,2);assert.equal(chat.notices.at(-1),'已连接');assert.equal(chat.writes.length,0);
  chat.sync.dispose();f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('foreground owner recovery accepts fresh metadata even with an unchanged transcript version',async()=>{
  let push,reads=0;
  const f=fixture({timelineText:value=>value,Date,async fetch(){return new Response(new ReadableStream({start(c){push=text=>c.enqueue(new TextEncoder().encode(text));}}),{headers:{'Content-Type':'text/event-stream'}});}});
  f.window.BridgeSharedRelay=true;
  const chat=observedChat(f,async()=>({...chat.page(++reads!==1),sourceVersion:'current-projection'}));
  f.updates.bind('fixture',()=>assert.fail('same owner recovery must not log out'));await f.open();
  push('data: {"changed":[0],"unavailable":[]}\n\n');await tick();
  assert.equal(chat.rendered.at(-1).connected,false);assert.equal(chat.writes.length,1);
  assert.equal(chat.writes[0][0],'/reconnect');assert.deepEqual({...chat.writes[0][1]},{progressive:true});
  assert.equal(chat.notices.at(-1),'暂未连接','a passive reconnect acknowledgement is not a connection proof');
  await runTimer(f,1000);
  assert.equal(reads,2);assert.equal(chat.rendered.at(-1).connected,true);assert.equal(chat.writes.length,1);
  chat.sync.dispose();f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('a foreground heartbeat timeout reconnects subscriptions without disconnecting the native owner',async()=>{
  const sockets=[];let reads=0;
  const f=fixture({timelineText:value=>value,Math:{random:()=>0,min:Math.min},WebSocket:class{
    constructor(){sockets.push(this);}send(){}close(){}
    push(event){this.onmessage({data:JSON.stringify(event)});}
  },fetch(){assert.fail('an established direct subscription must reconnect directly');}});
  const chat=observedChat(f,async()=>{reads++;return chat.page(true);});
  f.updates.bind('fixture',()=>assert.fail('heartbeat timeout is not revocation'));await f.open();
  sockets[0].push({changed:[0],unavailable:[]});await tick();
  const before=reads;await runTimer(f,40000);await runTimer(f,1000);await f.open();
  assert.equal(sockets.length,2);assert.equal(chat.rendered.at(-1).connected,true);
  sockets[1].push({changed:[0],unavailable:[]});await tick();
  assert.equal(reads,before+1);assert.equal(chat.notices.at(-1),'已连接');assert.equal(chat.writes.length,0);
  chat.sync.dispose();f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('quota read failures retry even when the subscription only sends heartbeats',async()=>{
  const {QuotaContinuationToggle}=require('../web/shared/quota-continuation.js');
  let socket,reads=0;
  const f=fixture({WebSocket:class {
    constructor(){socket=this;}send(){}close(){}
    push(value){this.onmessage({data:JSON.stringify(value)});}
  },fetch(){assert.fail('healthy direct subscription');}});
  const input={checked:true,disabled:false},error={textContent:''};
  const toggle=new QuotaContinuationToggle({input,error,read:async()=>{
    if(++reads===1)throw Object.assign(Error('temporary failure'),{status:503});
    return {enabled:false};
  },write:async()=>assert.fail('read retry must not write')});
  f.updates.listen({kind:'quota-continuation'},()=>toggle.refresh());
  f.updates.bind('fixture',()=>assert.fail('unexpected auth failure'),['quota-continuation']);await f.open();
  socket.push({changed:[0],unavailable:[]});await tick();
  for(let i=0;i<12;i++)socket.push({heartbeat:true});await tick();
  assert.equal(input.disabled,true);assert.equal(reads,1);
  await runTimer(f,1000);
  assert.equal(reads,2);assert.equal(input.checked,false);assert.equal(input.disabled,false);assert.equal(error.textContent,'');
  f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

for(const status of [503,401,403])test(`quota first subscription observes an overlapping manual read failure ${status}`,async()=>{
  const {QuotaContinuationToggle}=require('../web/shared/quota-continuation.js');
  let socket,reads=0,rejectRead;
  const f=fixture({WebSocket:class {
    constructor(){socket=this;}send(){}close(){}
    push(value){this.onmessage({data:JSON.stringify(value)});}
  },fetch(){assert.fail('healthy direct subscription');}});
  const input={checked:true,disabled:true},error={textContent:''};
  const toggle=new QuotaContinuationToggle({input,error,read:()=>{
    if(++reads===1)return new Promise((_,reject)=>rejectRead=reject);
    return Promise.resolve({enabled:false});
  },write:async()=>assert.fail('read retry must not write')});
  f.updates.listen({kind:'quota-continuation'},()=>toggle.refresh());
  f.updates.bind('fixture',()=>assert.fail('unexpected auth failure'),['quota-continuation']);
  const manual=toggle.refresh();
  await f.open();socket.push({changed:[0],unavailable:[]});await tick();assert.equal(reads,1);
  rejectRead(Object.assign(Error('quota read failed'),{status}));await manual;await tick();
  for(let i=0;i<12;i++)socket.push({heartbeat:true});await tick();
  assert.equal(input.disabled,true);assert.equal(error.textContent,'quota read failed');assert.equal(reads,1);
  if(status===503){
    await runTimer(f,1000);
    assert.equal(reads,2);assert.equal(input.checked,false);assert.equal(input.disabled,false);assert.equal(error.textContent,'');
  }else{
    assert.deepEqual([...f.timers.values()].map(value=>value.ms),[40000]);
  }
  f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('a cloud page keeps legacy topics subscribed and only polls an undeclared new topic',async()=>{
  const calls=[],reads=[0,0];
  let upgrades=0;
  const f=fixture({WebSocket:class{constructor(){upgrades++;throw Error('HTTP only');}},async fetch(_path,options){
    const specs=JSON.parse(options.body).specs;
    assert.deepEqual(specs,[{kind:'clients'}]);
    return new Response(new ReadableStream({start(controller){
      calls.push({specs,push:value=>controller.enqueue(new TextEncoder().encode('data: '+JSON.stringify(value)+'\n\n'))});
    }}),{headers:{'Content-Type':'text/event-stream'}});
  }});
  f.window.BridgeCloudWorkbench=true;
  f.updates.listen({kind:'clients'},()=>reads[0]++);
  let quotaVisible=true;
  f.updates.listen({kind:'quota-continuation'},()=>reads[1]++,{active:()=>quotaVisible});
  f.updates.bind('fixture',()=>assert.fail('unexpected auth failure'));await f.open();
  calls[0].push({changed:[0],unavailable:[]});await tick();assert.deepEqual(reads,[1,1]);
  calls[0].push({heartbeat:true});await tick();await runTimer(f,3000);assert.deepEqual(reads,[1,2]);assert.equal(calls.length,1);
  f.document.hidden=true;f.document.dispatchEvent(new Event('visibilitychange'));assert.equal(f.timers.size,0);
  f.document.hidden=false;f.document.dispatchEvent(new Event('visibilitychange'));await f.open();assert.deepEqual(reads,[1,3]);
  quotaVisible=false;f.updates.sync();await f.open();assert.equal([...f.timers.values()].some(value=>value.ms===3000),false);
  assert.equal(upgrades,0,'the cloud app can prove its view only over HTTP');
  f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('advertised topics share the event stream and a rebind discards legacy polling',async()=>{
  const calls=[],reads=[0,0];
  const f=fixture({async fetch(_path,options){return new Response(new ReadableStream({start(controller){
    calls.push({specs:JSON.parse(options.body).specs,push:value=>controller.enqueue(new TextEncoder().encode('data: '+JSON.stringify(value)+'\n\n'))});
  }}),{headers:{'Content-Type':'text/event-stream'}});}});
  f.updates.listen({kind:'clients'},()=>reads[0]++);
  f.updates.listen({kind:'quota-continuation'},()=>reads[1]++);
  f.updates.bind('old',()=>{});await f.open();assert.deepEqual(reads,[0,1]);
  f.updates.bind('new',()=>{},['clients','quota-continuation']);await f.open();
  assert.deepEqual(calls[1].specs,[{kind:'clients'},{kind:'quota-continuation'}]);
  calls[0].push({changed:[0],unavailable:[]});await tick();assert.deepEqual(reads,[0,1]);
  calls[1].push({changed:[0,1],unavailable:[]});await tick();assert.deepEqual(reads,[1,2]);
  assert.equal([...f.timers.values()].some(value=>value.ms===3000),false);f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

for(const status of [400,401,403])test(`stream rejection ${status} stops all reads without compatibility downgrade`,async()=>{
  let reads=0;
  const f=fixture({async fetch(){return new Response('{}',{status,headers:{'Content-Type':'application/json'}});}});
  f.updates.listen({kind:'clients'},()=>reads++);
  f.updates.listen({kind:'quota-continuation'},()=>reads++);
  f.updates.bind('fixture',()=>{});await f.open();
  assert.equal(reads,0);assert.equal([...f.timers.values()].some(value=>value.ms===3000),false);f.updates.suspend();
});

function terminalSpec(index){
  return {kind:'terminal',provider:'codex',entry:'',host:'host-'+Math.floor(index/4),
    id:'00000000-0000-4000-8000-'+String(index).padStart(12,'0'),
    terminal:'10000000-0000-4000-8000-'+String(index).padStart(12,'0'),mode:'pty'};
}

test('retained terminals beyond the stream limit keep updating and return to a single stream after closing',async()=>{
  const calls=[],counts=new Map(),offs=[];
  const f=fixture({async fetch(_path,options){
    const specs=JSON.parse(options.body).specs;
    if(specs.length>16)return new Response('{}',{status:400});
    return new Response(new ReadableStream({start(controller){
      calls.push({specs,options,push:value=>controller.enqueue(new TextEncoder().encode('data: '+JSON.stringify(value)+'\n\n'))});
    }}),{headers:{'Content-Type':'text/event-stream'}});
  }});
  f.window.BridgeSharedRelay=true;
  for(const spec of [{kind:'clients'},...Array.from({length:16},(_,i)=>terminalSpec(i))]){
    const key=JSON.stringify(spec);counts.set(key,0);
    offs.push(f.updates.listen(spec,()=>counts.set(key,counts.get(key)+1)));
  }
  f.updates.bind('fixture',()=>assert.fail('unexpected rejection'));await f.open();
  assert.equal(calls.length,1,'active subscriptions must not overflow the server request');
  assert.equal(calls[0].specs.length,16);
  calls[0].push({changed:calls[0].specs.map((_,i)=>i),unavailable:[]});await tick();
  assert.deepEqual([...counts.values()],Array(17).fill(1));
  const overflow=[...counts.keys()].find(key=>!calls[0].specs.some(spec=>JSON.stringify(spec)===key));
  await runTimer(f,3000);assert.equal(counts.get(overflow),2);
  assert.equal([...counts.values()].reduce((sum,value)=>sum+value,0),18);
  f.document.hidden=true;f.document.dispatchEvent(new Event('visibilitychange'));
  assert.equal(f.timers.size,0);assert.equal(calls[0].options.signal.aborted,true);
  f.document.hidden=false;f.document.dispatchEvent(new Event('visibilitychange'));await f.open();
  assert.equal(counts.get(overflow),3);
  offs[[...counts.keys()].indexOf(overflow)]();await f.open();
  assert.equal(calls.at(-1).specs.length,16);
  assert.equal([...f.timers.values()].some(value=>value.ms===3000),false);
  f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

for(const status of [401,403])test(`overflow topics remain stopped when the stream rejects authorization ${status}`,async()=>{
  let reads=0;
  const f=fixture({async fetch(_path,options){
    assert.equal(JSON.parse(options.body).specs.length,16);
    return new Response('{}',{status,headers:{'Content-Type':'application/json'}});
  }});
  f.window.BridgeSharedRelay=true;
  f.updates.listen({kind:'clients'},()=>reads++);
  for(let i=0;i<16;i++)f.updates.listen(terminalSpec(i),()=>reads++);
  f.updates.bind('fixture',()=>{});await f.open();
  assert.equal(reads,0);assert.equal(f.timers.size,0);f.updates.suspend();
});

test('HTTP 400 for one rejected topic isolates it without halting healthy subscriptions',async()=>{
  const streams=[],counts={clients:0,list:0,session:0,bad:0},failures={clients:0,list:0,session:0,bad:0};
  const f=fixture({async fetch(_path,options){
    const specs=JSON.parse(options.body).specs;
    if(specs.some(spec=>spec.kind==='terminal'&&spec.provider==='zcode'))return new Response('{}',{status:400,headers:{'Content-Type':'application/json'}});
    return new Response(new ReadableStream({start(controller){
      streams.push({specs,push:value=>controller.enqueue(new TextEncoder().encode('data: '+JSON.stringify(value)+'\n\n'))});
      options.signal.addEventListener('abort',()=>{try{controller.close();}catch{}},{once:true});
    }}),{headers:{'Content-Type':'text/event-stream'}});
  }});
  f.window.BridgeSharedRelay=true;
  f.updates.listen({kind:'clients'},()=>counts.clients++,{failed:()=>failures.clients++});
  f.updates.listen({kind:'list',provider:'antigravity',entry:''},()=>counts.list++,{failed:()=>failures.list++});
  f.updates.listen({kind:'session',provider:'antigravity',entry:'',host:'local',id:'chat-1'},()=>counts.session++,{failed:()=>failures.session++});
  f.updates.listen({kind:'terminal',provider:'zcode',entry:'',host:'local',id:'chat-1',terminal:'00000000-0000-4000-8000-000000000001',mode:'command'},()=>counts.bad++,{failed:()=>failures.bad++});
  f.updates.bind('fixture',()=>assert.fail('unexpected auth failure'));
  await f.open();
  for(let i=0;i<10;i++)await tick();
  const active=streams.at(-1);
  assert.ok(active,'healthy stream should reopen after isolating rejected topic');
  assert.deepEqual(active.specs.map(spec=>spec.kind).sort(),['clients','list','session']);
  assert.equal(failures.bad,1);assert.equal(failures.clients,0);assert.equal(failures.list,0);assert.equal(failures.session,0);
  active.push({changed:[0,1,2],unavailable:[]});await tick();
  assert.deepEqual(counts,{clients:1,list:1,session:1,bad:0});
  f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('WebSocket 1008 for one rejected topic isolates it and keeps healthy topics on WebSocket',async()=>{
  const sockets=[],counts={clients:0,list:0,bad:0},failures={clients:0,list:0,bad:0};
  class WebSocket {
    constructor(url,protocols){sockets.push(this);this.url=url;this.protocols=protocols;queueMicrotask(()=>this.onopen?.());}
    send(data){
      this.data=JSON.parse(data);
      const hasBad=this.data.specs.some(spec=>spec.kind==='terminal'&&spec.provider==='zcode');
      queueMicrotask(()=>{
        if(this.closed)return;
        if(hasBad)this.onclose?.({code:1008});
        else this.onmessage?.({data:JSON.stringify({changed:this.data.specs.map((_,i)=>i),unavailable:[]})});
      });
    }
    close(){this.closed=true;}
    push(value){if(!this.closed)this.onmessage?.({data:JSON.stringify(value)});}
  }
  const f=fixture({WebSocket,fetch(){assert.fail('should stay on WebSocket without falling back to HTTP');}});
  f.updates.listen({kind:'clients'},()=>counts.clients++,{failed:()=>failures.clients++});
  f.updates.listen({kind:'list',provider:'antigravity',entry:''},()=>counts.list++,{failed:()=>failures.list++});
  f.updates.listen({kind:'terminal',provider:'zcode',entry:'',host:'local',id:'chat-1',terminal:'00000000-0000-4000-8000-000000000001',mode:'command'},()=>counts.bad++,{failed:()=>failures.bad++});
  f.updates.bind('fixture',()=>assert.fail('unexpected auth failure'));
  await f.open();
  for(let i=0;i<15;i++)await tick();
  const active=sockets.at(-1);
  assert.equal(active.closed,undefined);
  assert.deepEqual(active.data.specs.map(spec=>spec.kind).sort(),['clients','list']);
  assert.equal(failures.bad,1);assert.equal(failures.clients,0);assert.equal(failures.list,0);
  assert.equal(counts.clients>=1&&counts.list>=1,true);assert.equal(counts.bad,0);
  active.push({changed:[0,1],unavailable:[]});await tick();
  assert.equal(counts.clients>=2&&counts.list>=2,true);
  f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

test('a selected session opens immediately, discards an outgoing reload and downgrades without losing its watch',async()=>{
 const sockets=[];
 class WebSocket {
  constructor(){sockets.push(this);}
  send(data){this.spec=JSON.parse(data).specs[0];}
  close(){}
  push(value){this.onmessage({data:JSON.stringify({changed:[0],unavailable:[],heads:{0:value}})});}
 }
 const f=fixture({WebSocket}),seen=[],spec={kind:'session',id:'one',follow:'a'.repeat(24)};
 f.updates.bind('csrf',assert.fail,['session']);
 const stop=f.updates.listen(spec,head=>seen.push(head?.cursor),{immediate:true,catchUp:true});
 await tick();
 let posted=false;
 assert.equal(f.updates.beforeRead('b'.repeat(24)),undefined);
 const gate=f.updates.beforeRead(spec.follow).then(()=>{posted=true;});
 await tick();assert.equal(posted,false);
 const first=sockets[0];first.onopen();await gate;assert.equal(posted,true);
 assert.equal(first.spec.follow,spec.follow);
 first.push({cursor:'0123456789abcdef.1'});await tick();
 assert.deepEqual(seen,['0123456789abcdef.1']);
 f.window.BridgePageLifecycle={phase:'leaving',canRead:()=>false};f.window.dispatchEvent(new Event('bridge-page-read-state'));
 f.window.BridgePageLifecycle={canRead:()=>true};f.window.dispatchEvent(new Event('bridge-page-read-state'));
 assert.ok([...f.timers.values()].some(timer=>timer.ms===300));
 f.window.dispatchEvent(new Event('pagehide'));await tick();assert.equal(seen.length,1);
 f.window.dispatchEvent(new Event('pageshow'));await f.open();
 assert.equal(seen.length,2);assert.equal(seen.at(-1),undefined);
 sockets[1].onclose({code:1008});await tick();
 assert.equal(f.updates.canFollow(),false);sockets[2].onopen();
 assert.deepEqual(sockets[2].spec,{kind:'session',id:'one'});
 sockets[2].push({cursor:'0123456789abcdef.1'});await tick();
 assert.equal(seen.at(-1),undefined);
 stop();
});

test('selecting a retained foreground chat starts one validation alongside its subscription',async()=>{
 const sockets=[];
 class WebSocket{
  constructor(){sockets.push(this);}
  send(){}
  close(){}
 }
 const f=fixture({WebSocket}),spec={kind:'session',id:'one',follow:'a'.repeat(24)};
 let active=false,reads=0;
 f.updates.bind('csrf',assert.fail,['session']);
 const stop=f.updates.listen(spec,async()=>{
  await f.updates.beforeRead(spec.follow);
  reads++;
 },{active:()=>active,catchUp:true});
 active=true;f.updates.sync();f.updates.sync();await tick();
 assert.equal(sockets.length,1);assert.equal(reads,0);
 sockets[0].onopen();await tick();assert.equal(reads,1);
 active=false;f.updates.sync();active=true;f.updates.sync();
 assert.equal(sockets.length,2);await runTimer(f,120);
 assert.equal(reads,2,'a stalled handshake must release the read');
 stop();
});

test('visible workspace hints share a stream, retain rapid Back and never treat a reconnect as an edit',async()=>{
  const sockets=[],seen=[];
  class WebSocket {
    constructor(){sockets.push(this);}
    close(){this.closed=true;}
    send(data){this.specs=JSON.parse(data).specs;}
    hint(){this.onmessage({data:JSON.stringify({changed:[0],unavailable:[]})});}
  }
  const f=fixture({WebSocket,fetch(){assert.fail('direct socket expected');}});
  f.updates.bind('csrf',assert.fail,['session']);
  assert.equal(f.updates.canObserveWorkspace(),false);
  f.updates.bind('csrf',assert.fail,['session','workspace']);
  assert.equal(f.updates.canObserveWorkspace(),true);
  f.window.BridgeSharedRelay=true;assert.equal(f.updates.canObserveWorkspace(),false);
  delete f.window.BridgeSharedRelay;
  let active='a';
  const add=target=>f.updates.listen({kind:'workspace',watch:target.repeat(32)},()=>{seen.push(target);},{active:()=>target===active});
  let release=add('a');await f.open();sockets[0].onopen();
  const show=target=>{active=target;const prior=release;release=add(target);prior();};
  show('b');show('a');
  assert.equal(sockets[0].closed,undefined);
  assert.equal([...f.timers.values()].some(v=>v.ms===80),false);
  sockets[0].hint();await tick();assert.deepEqual(seen,['a']);
  show('b');sockets[0].hint();show('a');
  await runTimer(f,240);assert.equal(sockets[0].closed,true);sockets[1].onopen();
  f.document.hidden=true;f.document.dispatchEvent(new Event('visibilitychange'));
  f.document.hidden=false;f.document.dispatchEvent(new Event('visibilitychange'));await f.open();
  f.window.dispatchEvent(new Event('bridge-channel-changed'));await f.open();
  assert.deepEqual(seen,['a']);release();
});

test('unsupported workspace streams never fall back to polling the project',async()=>{
  let calls=0;
  const f=fixture({fetch:async()=>({status:404})});
  f.updates.bind('csrf',assert.fail,['workspace']);
  f.updates.listen({kind:'workspace',watch:'a'.repeat(32)},()=>calls++);
  await f.open();
  assert.equal(f.updates.canObserveWorkspace(),false);
  assert.equal(calls,0);
  f.updates.suspend();
});

test('visiting and closing workspace panels preserves the running session stream and cursor',async()=>{
  const sockets=[],changes=[],cancelled=[];
  class WebSocket {
    constructor(){sockets.push(this);}
    close(){this.closed=true;}
    send(value){this.specs=JSON.parse(value).specs;}
    hint(heads){this.onmessage({data:JSON.stringify({changed:[0],unavailable:[],heads})});}
  }
  const f=fixture({WebSocket,fetch:assert.fail});
  f.window.BridgePageLifecycle={canRead:()=>true,cancelChatReads:()=>cancelled.push(true)};
  f.updates.bind('csrf',assert.fail,['session','workspace']);
  const follow='b'.repeat(24);
  f.updates.listen({kind:'session',id:'running',follow},head=>changes.push(head.cursor));
  await f.open();
  const chat=sockets[0];chat.onopen();
  const next=n=>chat.hint({0:{cursor:'0'.repeat(16)+'.'+n}});
  next(1);await tick();
  const observe=id=>f.updates.listen({kind:'workspace',watch:id.repeat(32)},()=>changes.push(id));
  const leave=observe('a');await f.open();
  const panel=sockets[1];panel.onopen();
  assert.deepEqual(panel.specs.map(s=>s.kind),['workspace']);
  assert.equal(chat.closed,undefined);
  const close=observe('c');leave();await runTimer(f,240);
  sockets[2].onopen();panel.hint();next(2);sockets[2].hint();await tick();
  assert.equal(panel.closed,true);close();
  assert.equal(sockets[2].closed,true);assert.equal(chat.closed,undefined);
  next(3);await tick();
  assert.deepEqual(changes,['0000000000000000.1','0000000000000000.2','c','0000000000000000.3']);
  assert.equal(chat.specs[0].follow,follow);assert.equal(cancelled.length,0);
  observe('d');await f.open();sockets[3].onopen();f.updates.suspend();
  assert.equal(cancelled.length,1);assert.ok(sockets.every(socket=>socket.closed));assert.equal(f.timers.size,0);
});

function recoveryFixture(supported=true,networkEpoch) {
  const streams=[],reads=[],f=fixture({async fetch(path,options){
    return new Response(new ReadableStream({start(controller){
      streams.push({signal:options.signal,close:()=>controller.close(),send:data=>controller.enqueue(new TextEncoder().encode('data: '+JSON.stringify(data)+'\n\n'))});
    }}),{headers:{'Content-Type':'text/event-stream'}});
  }});
  f.window.CodexBridgeNativeOffline={networkEpoch};
  const epoch=(networkEpoch,options={})=>f.window.dispatchEvent(Object.assign(new Event('codexbridge-native-offline-state'),
    {detail:{networkEpoch,foreground:true,networkAvailable:true,...options}}));
  f.updates.listen({kind:'clients'},()=>{reads.push('clients');});
  f.updates.listen({kind:'session',follow:'a'.repeat(24)},head=>{reads.push(head?.cursor||'recent');},{catchUp:true});
  f.updates.bind('fixture',()=>assert.fail('recovery cannot change the binding'),['session','clients'],supported?1:undefined);
  return {...f,streams,reads,epoch};
}

test('a verified route handoff uses the announced initial revisions once, including a new follow cursor',async()=>{
  const f=recoveryFixture();await f.open();
  f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
  assert.ok(f.streams[0].signal.aborted);
  assert.equal(f.streams.length,2);
  f.streams[1].send({changed:[0,1],unavailable:[],heads:{1:{cursor:'1234567890abcdef.7'}}});
  await tick();
  assert.deepEqual(f.reads,['clients','1234567890abcdef.7']);
  f.streams[1].send({changed:[1],unavailable:[],heads:{1:{cursor:'1234567890abcdef.8'}}});
  await tick();assert.equal(f.reads.at(-1),'1234567890abcdef.8');
  f.updates.suspend();assert.equal(f.timers.size,0);
});

test('a route that stalls while announcing initial revisions gets one catch-up only for missing topics',async()=>{
  const f=recoveryFixture();await f.open();
  f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
  f.streams[1].send({changed:[0],unavailable:[]});await tick();
  assert.deepEqual(f.reads,['clients']);
  await runTimer(f,1200);
  assert.deepEqual(f.reads,['clients','recent']);
  f.updates.suspend();assert.equal(f.timers.size,0);
});

test('a native path change recovers a silent stream even when the gateway address is unchanged',async()=>{
  for(const cloud of [true,false]){
    const f=recoveryFixture();f.window.BridgeCloudWorkbench=cloud;
    await f.open();f.epoch('wifi');f.epoch('wifi');await tick();
    assert.equal(f.streams.length,1);
    f.epoch('cell-1');f.epoch('cell-2');f.epoch('cell-2');
    await runTimer(f,450);
    assert.equal(f.streams.length,2);assert.ok(f.streams[0].signal.aborted);
    f.streams[1].send({changed:[0,1],unavailable:[]});await tick();
    assert.deepEqual(f.reads,['clients','recent']);
    f.epoch('wifi2');f.streams[1].send({heartbeat:true});await tick();
    assert.equal([...f.timers.values()].filter(t=>t.ms===450).length,0);
    f.epoch('wifi3');f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
    assert.equal(f.streams.length,3);
    assert.equal([...f.timers.values()].filter(t=>t.ms===450).length,0);
    f.epoch('wifi4');f.document.hidden=true;f.document.dispatchEvent(new Event('visibilitychange'));
    f.epoch('hidden',{foreground:false});await tick();
    assert.equal(f.streams.length,3);
    f.updates.suspend();assert.equal(f.timers.size,0);
  }
});

test('an automatic handoff taking longer than the path debounce opens only the new subscription',async()=>{
  const f=recoveryFixture(true,'wifi');await f.open();
  f.window.BridgeChannelLink={switching:false};
  f.epoch('cell');
  // The native host announces connectivity before its route race starts.
  f.window.BridgeChannelLink.switching=true;
  await runTimer(f,450);
  assert.equal(f.streams.length,1);
  assert.equal(f.streams[0].signal.aborted,false);
  f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
  assert.equal(f.streams.length,2);
  assert.equal([...f.timers.values()].some(t=>t.ms===750),false);
  f.streams[1].send({changed:[0,1],unavailable:[],heads:{1:{cursor:'1234567890abcdef.7'}}});
  await tick();assert.deepEqual(f.reads,['clients','1234567890abcdef.7']);
  f.updates.suspend();assert.equal(f.timers.size,0);
});

test('a stalled handoff has one bounded grace period even if the native path keeps changing',async()=>{
  const f=recoveryFixture(true,'cell');await f.open();
  let checks=0;
  f.window.BridgeChannelLink={get switching(){checks++;return true;}};
  f.epoch('wifi');await runTimer(f,450);
  f.epoch('wifi2');f.epoch('wifi3');
  await runTimer(f,750);
  assert.equal(checks,1);
  assert.equal(f.streams.length,2);
  assert.equal(f.streams[0].signal.aborted,true);
  assert.equal([...f.timers.values()].some(t=>t.ms===450||t.ms===750),false);
  f.updates.suspend();
});

test('rapid path hints while selecting a route keep the original deadline and latest read snapshot',async()=>{
  const f=recoveryFixture(true,'cell');await f.open();
  let id=0;const cancelled=[];
  f.window.BridgeChannelLink={switching:true};
  f.window.BridgePageLifecycle={canRead:()=>true,pendingChatReads:()=>[++id],cancelChatReads:reads=>cancelled.push(reads)};
  f.epoch('wifi');
  const first=[...f.timers].find(([,t])=>t.ms===450)[0];
  f.epoch('wifi2');f.epoch('wifi3');
  assert.ok(f.timers.has(first));
  await runTimer(f,450);
  f.epoch('wifi4');await runTimer(f,750);
  assert.deepEqual(cancelled,[[4]]);
  assert.equal(f.streams.length,2);
  f.updates.suspend();
});

for(const retryFirst of [false,true])test('a queued stream retry does not race a route '+(retryFirst?'before':'after')+' the path debounce',async()=>{
  const f=recoveryFixture(true,'wifi');await f.open();
  f.window.BridgeChannelLink={switching:true};
  f.streams[0].close();await tick();
  const retry=[...f.timers.values()].find(t=>t.ms>=1000&&t.ms<=1500);
  assert.ok(retry);
  f.epoch('cell');
  if(!retryFirst)await runTimer(f,450);
  await runTimer(f,retry.ms);
  assert.equal([...f.timers.values()].some(t=>t.ms===80),false);
  f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
  assert.equal(f.streams.length,2);
  f.updates.suspend();
});

test('legacy, manual, relay and cloud paths retain the normal 450ms recovery',async()=>{
  for(const mode of ['legacy','manual','relay','cloud']){
    const f=recoveryFixture(true,'wifi');await f.open();
    if(mode!=='legacy')f.window.BridgeChannelLink={switching:mode!=='manual'};
    if(mode==='cloud')f.window.BridgeCloudWorkbench=true;
    if(mode==='relay')f.window.BridgeSharedRelay=true;
    f.epoch('cell');await runTimer(f,450);
    assert.equal(f.streams.length,2,mode);
    assert.equal([...f.timers.values()].some(t=>t.ms===750),false,mode);
    f.updates.suspend();
  }
});

test('a healthy stream, hidden page, offline path or revoked session cancels the handoff wait',async()=>{
  for(const reason of ['heartbeat','hidden','offline','revoked']){
    const f=recoveryFixture(true,'wifi');await f.open();
    f.window.BridgeChannelLink={switching:true};
    f.epoch('cell');await runTimer(f,450);
    if(reason==='heartbeat')f.streams[0].send({heartbeat:true});
    if(reason==='hidden'){f.document.hidden=true;f.document.dispatchEvent(new Event('visibilitychange'));}
    if(reason==='offline')f.epoch('offline',{networkAvailable:false});
    if(reason==='revoked')f.updates.suspend();
    await tick();
    assert.equal(f.streams.length,1,reason);
    assert.equal([...f.timers.values()].some(t=>t.ms===750),false,reason);
    f.updates.suspend();
  }
});

test('a native path hint cannot start background, offline or unauthenticated network work',async()=>{
  const f=recoveryFixture(false);await f.open();
  f.epoch('a');f.epoch('b',{networkAvailable:false});f.epoch('c',{foreground:false});
  f.epoch('');f.epoch(200);await tick();
  assert.equal([...f.timers.values()].filter(t=>t.ms===450).length,0);
  f.updates.suspend();f.epoch('d');await tick();
  assert.equal(f.timers.size,0);assert.equal(f.streams.length,1);assert.deepEqual(f.reads,[]);
});

test('the first path change after a native state arrived before bind also recovers the interrupted topics',async()=>{
  const f=recoveryFixture(true,'wifi');await f.open();f.epoch('cell');
  await runTimer(f,450);assert.equal(f.streams.length,2);
  f.streams[1].send({changed:[0],unavailable:[]});
  f.streams[1].close();await tick();
  assert.deepEqual(f.reads,['clients','recent']);
  f.updates.suspend();assert.equal(f.timers.size,0);
});

test('a foreground desktop detail without a follow token reads its initial revision just once',async()=>{
  for(const negotiated of [true,false]){
    let reader,count=0;
    const f=fixture({async fetch(){
      return new Response(new ReadableStream({start(c){reader=c;}}),{headers:{'Content-Type':'text/event-stream'}});
    }});
    f.updates.listen({kind:'session'},()=>{count++;},{catchUp:true});
    f.updates.bind('fixture',()=>assert.fail('auth'),['session'],negotiated?1:undefined);await f.open();
    f.window.BridgeChatForeground=false;f.window.dispatchEvent(new Event('bridge-chat-foreground'));
    f.window.BridgeChatForeground=true;f.window.dispatchEvent(new Event('bridge-chat-foreground'));
    await f.open();
    assert.equal(count,negotiated?0:1);
    if(negotiated)reader.enqueue(new TextEncoder().encode('data: {"changed":[0],"unavailable":[]}\n\n'));
    await tick();assert.equal(count,1);f.updates.suspend();assert.equal(f.timers.size,0);
  }
});

test('a retryable HTTP 5xx on the new stream still catches up once without polling healthy reads',async()=>{
  for(const status of [502,503,504,401,403,429]){
    const f=recoveryFixture();
    let rejected=0,attempts=0;
    f.updates.bind('fixture',()=>{rejected++;},['session','clients'],1);
    await f.open();
    f.context.fetch=async()=>{
      attempts++;
      return new Response('{}',{status,headers:{'Content-Type':'application/json'}});
    };
    f.window.dispatchEvent(new Event('bridge-channel-changed'));await tick();
    const expected=status>=500?['clients','recent']:[];
    assert.deepEqual(f.reads,expected,'new stream status '+status);
    assert.equal(rejected,status===401?1:0);
    if(status>=500){
      const delay=[...f.timers.values()].find(t=>t.ms>=1000&&t.ms<1500).ms;
      await runTimer(f,delay);await f.open();
      assert.equal(attempts,2);assert.deepEqual(f.reads,expected,'retries cannot repeat the recovery read');
    }
    f.updates.suspend();assert.equal(f.timers.size,0);
  }
});

test('authenticated gateways without advertised topics never receive subscription bodies across rebinds',async()=>{
  let reads=0;const subscriptions=[];
  const f=fixture({async fetch(_url,options){
    subscriptions.push([options.headers['X-CSRF-Token'],JSON.parse(options.body).specs.length]);
    return new Response(new ReadableStream({start(){}}),{headers:{'Content-Type':'text/event-stream'}});
  }});
  f.updates.listen({kind:'clients'},()=>reads++);
  f.updates.listen({kind:'session'},()=>reads++);
  f.updates.bind('old',assert.fail,undefined,undefined);await f.open();
  assert.deepEqual(subscriptions,[]);
  assert.equal(reads,2);
  assert.equal(f.updates.canFollow(),false);
  await runTimer(f,3000);assert.equal(reads,4);
  f.updates.bind('modern',assert.fail,['clients','session'],1);await f.open();
  assert.deepEqual(subscriptions,[['modern',2]]);
  assert.equal(f.updates.canFollow(),true);
  assert.equal([...f.timers.values()].some(entry=>entry.ms===3000),false);
  f.updates.bind('old-again',assert.fail,undefined,undefined);await f.open();
  assert.deepEqual(subscriptions,[['modern',2]]);
  assert.equal(reads,6);
  f.updates.suspend();await tick();assert.equal(f.timers.size,0);
});

function mobileStream({panel=false,status=200,socket=false}={}){
  const streams=[],sockets=[];
  let hints=0;
  class WebSocket{
    constructor(){sockets.push(this);}
    send(){}
    close(){}
  }
  const f=fixture({WebSocket:socket?WebSocket:undefined,async fetch(path,options){
    if(status!==200)return new Response('{}',{status});
    return new Response(new ReadableStream({start(c){
      streams.push({send:text=>c.enqueue(new TextEncoder().encode(text)),close:()=>c.close(),fail:error=>c.error(error)});
      options.signal.addEventListener('abort',()=>c.close(),{once:true});
    }}),{headers:{'Content-Type':'text/event-stream'}});
  }});
  if(!socket)f.window.BridgeDirect={};
  f.window.CodexBridgeNativeOffline={networkEpoch:'wifi'};
  f.window.BridgeChannelLink={};
  f.window.BridgeMobileHandoff={unreachable(){hints++;}};
  const kind=panel?'workspace':'list';
  f.updates.listen({kind},()=>{});
  f.updates.bind('fixture',()=>{},[kind],1);
  return {...f,streams,sockets,hints:()=>hints};
}

test('an established mobile event stream reports EOF, read loss or a stalled heartbeat once without waiting for a network change',async()=>{
  for(const reason of ['end','network','watchdog']){
    const f=mobileStream();await f.open();
    const s=f.streams[0];
    s.send(reason==='network'?'data: {"changed":[0],"unavailable":[]}\n\n':': heartbeat\n\n');
    await tick();assert.equal(f.hints(),0);
    if(reason==='watchdog')await runTimer(f,40000);
    else if(reason==='network')s.fail(new TypeError('Failed to fetch'));
    else s.close();
    await tick();assert.equal(f.hints(),1,reason);
    const retry=[...f.timers.values()].find(x=>x.ms>=1000&&x.ms<=1500);
    assert.ok(retry,'keep the existing same-address fallback');
    await runTimer(f,retry.ms);await f.open();
    f.streams[1].close();await tick();assert.equal(f.hints(),1,'a failed reopen is not a second established transport');
    f.updates.suspend();
  }
});

test('mobile transport hints ignore cancellation, stale streams, inactive views, alternate access, and unrelated failures',async()=>{
  for(const reason of ['panel','old','replacement','suspend','background','inactive','offline','cloud','relay',
                        'legacy','switching','epoch','down','abort','rejected','malformed','empty','opening']){
    const f=mobileStream({panel:reason==='panel'});await f.open();
    const s=f.streams[0];
    if(!['empty','opening'].includes(reason)){s.send('data: {"heartbeat":true}\n\n');await tick();}
    if(reason==='old')f.updates.bind('another',()=>{},['list'],1);
    if(reason==='replacement')f.updates.listen({kind:'clients'},()=>{});
    if(reason==='suspend')f.updates.suspend();
    if(reason==='background')f.window.BridgeChatForeground=false;
    if(reason==='inactive')f.window.CodexBridgeNativeOffline.foreground=false;
    if(reason==='offline')f.window.CodexBridgeNativeOffline.networkAvailable=false;
    if(reason==='cloud')f.window.BridgeCloudWorkbench=true;
    if(reason==='relay')f.window.BridgeSharedRelay=true;
    if(reason==='legacy')delete f.window.BridgeChannelLink;
    if(reason==='switching')f.window.BridgeChannelLink.switching=true;
    if(reason==='epoch')f.window.dispatchEvent(Object.assign(new Event('codexbridge-native-offline-state'),
      {detail:{foreground:true,networkAvailable:true,networkEpoch:'cell'}}));
    if(reason==='down')f.window.BridgeChannelLink.down=true;
    if(reason==='abort')s.fail(new DOMException('Aborted','AbortError'));
    else if(reason==='rejected')s.fail(Object.assign(new TypeError('Rejected'),{status:403}));
    else if(reason==='opening')await runTimer(f,40000);
    else if(reason==='malformed')s.send('data: invalid\n\n');
    else if(!['old','suspend'].includes(reason))s.close();
    await tick();assert.equal(f.hints(),0,reason);f.updates.suspend();
  }
  for(const status of [400,401,403,404,502]){
    const f=mobileStream({status});await f.open();assert.equal(f.hints(),0,String(status));f.updates.suspend();
  }
});

test('mobile socket loss is distinct from a clean close, policy rejection or fallback to HTTP',async()=>{
  for(const reason of [1000,1001,1006,1008,4401,'upgrade','error']){
    const f=mobileStream({socket:true});await f.open();
    const s=f.sockets[0];s.onopen();
    if(reason!=='upgrade')s.onmessage({data:'{"heartbeat":true}'});
    if(reason==='error'||reason==='upgrade')s.onerror();
    else s.onclose({code:reason});
    await tick();
    if(reason===4401||reason==='upgrade'){f.streams[0].close();await tick();}
    assert.equal(f.hints(),Number(reason===1006||reason==='error'),String(reason));
    f.updates.suspend();
  }
});
