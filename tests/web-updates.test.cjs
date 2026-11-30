'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const {readFileSync}=require('node:fs');
const {runInNewContext}=require('node:vm');
const source=readFileSync('web/shared/updates.js','utf8');
const tick=()=>new Promise(setImmediate);

function fixture(extra={}){
  const window=new EventTarget(),document=new EventTarget(),timers=new Map();let serial=0;
  document.hidden=false;
  runInNewContext(source,{window,document,location:new URL('https://gateway.test/'),URL,navigator:{onLine:true},AbortController,TextDecoder,
    setTimeout(fn,ms){timers.set(++serial,{fn,ms});return serial;},clearTimeout:id=>timers.delete(id),...extra});
  return {window,document,updates:window.BridgeUpdates,timers,async open(){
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
