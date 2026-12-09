'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const base='/d/11111111-1111-4111-8111-111111111111';
function host(fetch,timers={setTimeout,clearTimeout}){
  class Storage{get length(){return 0;}key(){return null;}getItem(){return null;}setItem(){}removeItem(){}}
  const window=new EventTarget();window.fetch=fetch;
  const scope={window,Storage,URL,Request,Response,AbortController,DOMException,location:{href:'https://cloud.example.test'+base+'/',origin:'https://cloud.example.test'},
    fetch:(...args)=>window.fetch(...args),csrf:'fixture',hostUrl:value=>base+value,t:value=>value,authLost(){throw Error('Unexpected auth loss');},
    document:{currentScript:{dataset:{base,account:'22222222-2222-4222-8222-222222222222'}},addEventListener(){}},...timers};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../web/hosts/cloud-web.js'),'utf8'),scope);
  const app=fs.readFileSync(path.join(__dirname,'../web/shell/app.js'),'utf8');
  vm.runInNewContext(app.slice(app.indexOf('async function api('),app.indexOf('const workbench='))+'\nwindow.api=api;',scope);
  return window;
}
const capacity=()=>Response.json({code:'web_capacity',error:'web_capacity'},{status:429});
const fast={setTimeout:fn=>setTimeout(fn,0),clearTimeout};
test('cloud reads recover from a rejected capacity slot and retain the response body',async()=>{
  let calls=0;const options={credentials:'same-origin',signal:new AbortController().signal};
  const window=host(async(input,init)=>{assert.equal(input,base+'/api/notifications/channels/ntfy');assert.equal(init,options);return ++calls<3?capacity():Response.json({topic:'fixture'});},fast);
  const response=await window.fetch(base+'/api/notifications/channels/ntfy',options);
  assert.equal(calls,3);assert.deepEqual(await response.json(),{topic:'fixture'});
});
test('capacity recovery is bounded and leaves the final rejection readable',async()=>{
  let calls=0;const window=host(async()=>{calls++;return capacity();},fast);
  const response=await window.fetch(base+'/api/accounts');
  assert.equal(calls,4);assert.equal(response.status,429);assert.equal((await response.json()).code,'web_capacity');
});
test('writes, foreign scopes and other failures are never retried',async()=>{
  for(const [input,init,response] of [
    [base+'/api/messages',{method:'POST',body:'{}'},capacity()],
    [new Request('https://cloud.example.test'+base+'/api/approval',{method:'POST'}),undefined,capacity()],
    ['/api/accounts',undefined,capacity()],['https://other.example.test'+base+'/api/accounts',undefined,capacity()],
    [base+'/app.js',undefined,capacity()],
    [base+'/api/accounts',undefined,Response.json({code:'rate_limited'},{status:429})],
    [base+'/api/accounts',undefined,Response.json({code:'web_capacity'},{status:503})],
  ]){let calls=0;const window=host(async()=>{calls++;return response;},fast);assert.equal(await window.fetch(input,init),response);assert.equal(calls,1);}
  let calls=0;const failure=Error('connection lost'),window=host(async()=>{calls++;throw failure;},fast);
  await assert.rejects(window.fetch(base+'/api/accounts'),error=>error===failure);assert.equal(calls,1);
});
test('leaving or cancelling a cloud read aborts the pending retry',async()=>{
  const controller=new AbortController();let wake,calls=0,cleared=false;
  const window=host(async()=>{calls++;return capacity();},{setTimeout:fn=>{wake=fn;return 1;},clearTimeout:id=>{assert.equal(id,1);cleared=true;}});
  const pending=window.fetch(base+'/api/accounts',{signal:controller.signal});
  const deadline=Date.now()+300;while(!wake&&Date.now()<deadline)await new Promise(resolve=>setImmediate(resolve));
  assert.ok(wake,'a capacity retry must wait before issuing another request');
  controller.abort();await assert.rejects(pending,error=>error.name==='AbortError');assert.equal(calls,1);assert.equal(cleared,true);
});

function deferredHost(){
  const pending=[],calls=[];
  const window=host(async(input,options)=>{
    calls.push({input,method:options?.method||'GET'});
    if(options?.method==='POST')return Response.json({sent:true});
    return new Response(new ReadableStream({start(controller){
      pending.push(controller);
      options.signal.addEventListener('abort',()=>controller.error(options.signal.reason),{once:true});
    }}),{headers:{'Content-Type':'application/json'}});
  });
  return {window,pending,calls};
}
const tick=()=>new Promise(resolve=>setImmediate(resolve));
test('cloud JSON admission lasts through bodies and leaves writes a free lane',async()=>{
  const {window,pending,calls}=deferredHost();
  const reads=Array.from({length:7},(_,i)=>window.api('/api/fixture/'+i));await tick();
  assert.equal(calls.length,4,'headers alone must not release the four read slots');
  assert.deepEqual(await window.api('/api/send',{text:'fixture'}),{sent:true});
  assert.equal(calls.length,5,'writes must not wait behind display reads');
  for(let i=0;i<7;i++){pending[i].enqueue(new TextEncoder().encode('{"ok":true}'));pending[i].close();await tick();}
  assert.deepEqual(await Promise.all(reads),Array(7).fill({ok:true}));
});
test('queued cancellation never dispatches and active body cancellation frees a slot',async()=>{
  const {window,pending,calls}=deferredHost(),active=new AbortController();
  const first=window.api('/api/first',undefined,active.signal);
  const others=Array.from({length:3},()=>window.api('/api/other'));await tick();
  const queued=new AbortController(),skipped=window.api('/api/never',undefined,queued.signal);
  const next=window.api('/api/next');queued.abort();await assert.rejects(skipped,{name:'AbortError'});
  assert.equal(calls.length,4);active.abort();await assert.rejects(first,{name:'AbortError'});await tick();
  assert.equal(calls.length,5);assert.ok(!calls.some(c=>c.input.endsWith('/never')));
  for(const controller of pending.slice(1)){controller.enqueue(new TextEncoder().encode('{"ok":true}'));controller.close();}
  await Promise.all([...others,next]);
});
test('leaving aborts in-flight bodies and prevents queued reads from dispatching',async()=>{
  const {window,calls}=deferredHost();
  const reads=Array.from({length:7},()=>window.api('/api/fixture').catch(error=>error.name));await tick();
  window.dispatchEvent(new Event('pagehide'));
  assert.deepEqual(await Promise.all(reads),Array(7).fill('AbortError'));assert.equal(calls.length,4);
});
test('failed JSON reads free admission and raw streaming fetch retains native responses',async()=>{
  const window=host(async()=>new Response('invalid JSON',{headers:{'Content-Type':'application/json'}}));
  const reads=await Promise.allSettled(Array.from({length:7},()=>window.api('/api/fixture')));
  assert.ok(reads.every(r=>r.status==='rejected'));
  const responses=[],streaming=host(async()=>{const response=new Response(new ReadableStream(),{status:206});responses.push(response);return response;});
  const downloads=await Promise.all(Array.from({length:7},()=>streaming.fetch(base+'/api/download')));
  for(let i=0;i<7;i++){assert.equal(downloads[i],responses[i]);await downloads[i].body.cancel();}
});
test('offline recovery health probes cannot wait behind the reads they are checking',async()=>{
  let probes=0;
  const window=host(async input=>{
    if(input.endsWith('/api/auth')){probes++;return Response.json({authenticated:true});}
    return Response.json({error:'temporarily unavailable'},{status:503});
  });
  window.BridgeHotOffline={async fallback(){
    const auth=await window.api('/api/auth',undefined,undefined,undefined,true);
    assert.equal(auth.authenticated,true);throw Error('gateway is reachable');
  }};
  let timer;
  try{
    const results=await Promise.race([
      Promise.allSettled(Array.from({length:4},()=>window.api('/api/fixture'))),
      new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error('health probes blocked by their own reads')),300);})
    ]);
    assert.equal(probes,4);assert.ok(results.every(r=>r.status==='rejected'&&r.reason.message==='gateway is reachable'));
  }finally{clearTimeout(timer);}
});
