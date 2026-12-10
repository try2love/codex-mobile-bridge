'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync('web/shell/app.js','utf8');
const apiSource=source.slice(source.indexOf('async function api('),source.indexOf('const workbench='));
function fixture(){
 const window=new EventTarget(),document=new EventTarget(),frames=new Map(),state={invalidations:0,calls:0,authLost:0};let reject,resolve,serial=0;
 document.hidden=false;
 window.requestAnimationFrame=run=>{frames.set(++serial,run);return serial;};
 window.cancelAnimationFrame=id=>frames.delete(id);
 window.BridgeChatSyncCache={requireValidation(){state.invalidations++;}};
 const context=vm.createContext({window,document,Event,AbortController,Error,TypeError,csrf:'fixture',hostUrl:value=>value,t:value=>value,authLost(){state.authLost++;},
  fetch:(_url,options)=>{state.calls++;state.signal=options.signal;return new Promise((yes,no)=>{resolve=yes;reject=no;});}});
 vm.runInContext(fs.readFileSync('web/shared/page-lifecycle.js','utf8'),context);
 vm.runInContext(apiSource+'\nwindow.fixtureApi=api;',context);
 return {window,document,state,api:window.fixtureApi,fail(){reject(new TypeError('navigation cancelled'));},
  respond(value={},status=200){resolve({ok:status<400,status,json:()=>Promise.resolve(value)});},
  frame(){const pending=[...frames.values()];frames.clear();for(const run of pending)run();}};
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

test('a surviving visible document restores auth and chat reads without pageshow',async()=>{
 const f=fixture();f.window.dispatchEvent(new Event('beforeunload'));
 await assert.rejects(f.api('/api/auth'),{name:'AbortError'});
 f.frame();
 for(const path of ['/api/auth','/api/sessions/fixture/sync']){
  const read=f.api(path);f.respond({authenticated:true});assert.equal((await read).authenticated,true);
 }
 assert.equal(f.state.calls,2);assert.equal(f.state.invalidations,0);
});

test('a pending navigation only resumes while the native page is foreground',async()=>{
 const f=fixture();f.window.dispatchEvent(new Event('beforeunload'));
 f.window.BridgeChatForeground=false;f.frame();
 await assert.rejects(f.api('/api/auth'),{name:'AbortError'});
 f.window.BridgeChatForeground=true;f.window.dispatchEvent(new Event('bridge-chat-foreground'));f.frame();
 const read=f.api('/api/auth');f.respond({authenticated:true});await read;
 assert.equal(f.state.calls,1);
});

test('actual pagehide prevents a queued frame and late route events from reviving reads',async()=>{
 const f=fixture();f.window.dispatchEvent(new Event('beforeunload'));f.window.dispatchEvent(new Event('pagehide'));
 f.window.dispatchEvent(new Event('bridge-channel-changed'));f.window.dispatchEvent(new Event('bridge-chat-foreground'));f.frame();
 await assert.rejects(f.api('/api/auth'),{name:'AbortError'});assert.equal(f.state.calls,0);
 f.window.dispatchEvent(new Event('pageshow'));
 const read=f.api('/api/auth');f.respond({authenticated:true});await read;assert.equal(f.state.calls,1);
});

for(const status of [200,401])test(`navigation cancels pending response body ${status} and rejects its late result`,async()=>{
 const f=fixture(),upstream=new AbortController();let finish,started=false;
 const read=f.api('/api/sessions/fixture/sync',undefined,upstream.signal);
 const rejected=assert.rejects(read,{name:'AbortError',code:'page_read_cancelled'});
 f.respond(new Promise(resolve=>{started=true;finish=resolve;}),status);
 await new Promise(setImmediate);assert.equal(started,true);
 f.window.dispatchEvent(new Event('pagehide'));assert.equal(f.state.signal.aborted,true);assert.equal(upstream.signal.aborted,false);
 finish({error:'expired',authStatus:'revoked'});await rejected;
 assert.equal(f.state.authLost,0);assert.equal(f.state.invalidations,0);
});

test('caller timeout still reaches a pending body and is not a lifecycle cancellation',async()=>{
 const f=fixture(),upstream=new AbortController(),timeout=Object.assign(Error('read timeout'),{name:'TimeoutError'});let finish;
 const read=f.api('/api/clients',undefined,upstream.signal),rejected=assert.rejects(read,error=>error===timeout);
 f.respond(new Promise(resolve=>{finish=resolve;}));await new Promise(setImmediate);
 upstream.abort(timeout);assert.equal(f.state.signal.aborted,true);finish({});await rejected;
});

test('send acceptance survives pagehide while a later read is cancelled without replay',async()=>{
 const f=fixture(),send=f.api('/api/sessions/fixture/send',{id:'same-id',text:'fixture'});
 f.window.dispatchEvent(new Event('pagehide'));f.respond({status:'accepted'});
 assert.equal((await send).status,'accepted');
 await assert.rejects(f.api('/api/sessions/fixture/sync'),{name:'AbortError'});
 assert.equal(f.state.calls,1);assert.equal(f.state.invalidations,0);
});
