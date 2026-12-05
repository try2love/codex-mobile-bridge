'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync('web/shell/app.js','utf8');
const apiSource=source.slice(source.indexOf('async function api('),source.indexOf('const workbench='));
function fixture(){
 const window=new EventTarget(),state={invalidations:0,calls:0};let reject;
 window.BridgeChatSyncCache={requireValidation(){state.invalidations++;}};
 const context=vm.createContext({window,AbortController,Error,TypeError,csrf:'fixture',hostUrl:value=>value,t:value=>value,authLost(){},
  fetch:(_url,options)=>{state.calls++;state.signal=options.signal;return new Promise((_resolve,no)=>{reject=no;});}});
 vm.runInContext(apiSource+'\nwindow.fixtureApi=api;',context);
 return {window,state,api:window.fixtureApi,fail(){reject(new TypeError('navigation cancelled'));}};
}
for(const event of ['beforeunload','pagehide'])test(event+' cancels an owned read without invalidating saved preview',async()=>{
 const f=fixture(),pending=f.api('/api/sessions/fixture/sync');
 f.window.dispatchEvent(new Event(event));f.fail();await assert.rejects(pending);
 assert.equal(f.state.signal?.aborted,true);assert.equal(f.state.invalidations,0);assert.equal(f.state.calls,1);
});
test('a genuine read network failure still invalidates saved preview',async()=>{
 const f=fixture(),pending=f.api('/api/sessions/fixture/sync');f.fail();await assert.rejects(pending);
 assert.equal(f.state.invalidations,1);
});
test('navigation never cancels or replays a write',async()=>{
 const f=fixture(),pending=f.api('/api/sessions/fixture/send',{text:'fixture'});
 f.window.dispatchEvent(new Event('pagehide'));assert.equal(f.state.signal,undefined);
 f.fail();await assert.rejects(pending);assert.equal(f.state.calls,1);assert.equal(f.state.invalidations,1);
});

test('navigation also cancels a read with a caller signal without aborting that caller',async()=>{
 const f=fixture(),upstream=new AbortController(),pending=f.api('/api/sessions/fixture/sync',undefined,upstream.signal);
 f.window.dispatchEvent(new Event('pagehide'));f.fail();await assert.rejects(pending);
 assert.equal(f.state.signal.aborted,true);assert.equal(upstream.signal.aborted,false);assert.equal(f.state.invalidations,0);
});
test('caller cancellation is forwarded into the read controller',async()=>{
 const f=fixture(),upstream=new AbortController(),pending=f.api('/api/sessions/fixture/sync',undefined,upstream.signal);
 upstream.abort();f.fail();await assert.rejects(pending);
 assert.equal(f.state.signal.aborted,true);assert.equal(f.state.invalidations,0);
});

test('the read-only activity POST is cancelled during navigation without revoking preview',async()=>{
 const f=fixture(),pending=f.api('/api/activity',{hosts:{local:['fixture']}});
 f.window.dispatchEvent(new Event('pagehide'));f.fail();await assert.rejects(pending);
 assert.equal(f.state.signal.aborted,true);assert.equal(f.state.invalidations,0);assert.equal(f.state.calls,1);
});

for(const event of ['beforeunload','pagehide'])test(event+' prevents a late subscription read and pageshow restores reads',async()=>{
 const f=fixture();f.window.dispatchEvent(new Event(event));
 for(const [path,body] of [['/api/clients',undefined],['/api/activity',{hosts:{local:['fixture']}}]]){
  await assert.rejects(f.api(path,body),{name:'AbortError'});
 }
 assert.equal(f.state.calls,0);assert.equal(f.state.invalidations,0);
 f.window.dispatchEvent(new Event('pageshow'));
 const pending=f.api('/api/clients');assert.equal(f.state.calls,1);
 f.fail();await assert.rejects(pending);assert.equal(f.state.invalidations,1);
});

test('a write after beforeunload retains its result and is never replayed',async()=>{
 const f=fixture();f.window.dispatchEvent(new Event('beforeunload'));
 const pending=f.api('/api/sessions/fixture/send',{text:'fixture'});
 assert.equal(f.state.calls,1);assert.equal(f.state.signal,undefined);
 f.fail();await assert.rejects(pending);assert.equal(f.state.calls,1);
});
