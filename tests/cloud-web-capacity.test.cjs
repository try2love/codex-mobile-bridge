'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const base='/d/11111111-1111-4111-8111-111111111111';
function host(fetch,timers={setTimeout,clearTimeout}){
  class Storage{get length(){return 0;}key(){return null;}getItem(){return null;}setItem(){}removeItem(){}}
  const window={fetch,addEventListener(){}};
  const scope={window,Storage,URL,Request,DOMException,location:{href:'https://cloud.example.test'+base+'/',origin:'https://cloud.example.test'},
    document:{currentScript:{dataset:{base,account:'22222222-2222-4222-8222-222222222222'}},addEventListener(){}},...timers};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../web/hosts/cloud-web.js'),'utf8'),scope);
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
