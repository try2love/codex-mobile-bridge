'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const flush=()=>new Promise(setImmediate);
function fixture({native=false,network={}}={}){
 const calls=[],gates=[],events={},document={hidden:false,addEventListener(name,fn){events[name]=fn;}};
 const cache={owner:{},supported:()=>true,active:()=>true,event:async()=>({allowPrefetch:true})};
 const window={BridgeChatSyncCache:cache,addEventListener(name,fn){events[name]=fn;},
  BridgeChatSync:{prefetch:target=>{calls.push(target);return new Promise((resolve,reject)=>gates.push({resolve,reject}));}}};
 if(native)window.CodexBridgeNativeOffline={};
 const navigator={onLine:true,connection:network};
 vm.runInNewContext(fs.readFileSync('web/features/chat/session-transfer.js','utf8'),{window,document,navigator,AbortController});
 const prefetch=window.BridgeSyncPrefetch;
 const list=(provider='codex',count=100)=>prefetch.list(provider,Array.from({length:count},(_,i)=>i),i=>({scope:provider+':'+i}));
 return {prefetch,list,calls,gates,window,document,navigator,events};
}
test('browser and native prefetch share a 25-chat cap and one in-flight request across Agents',async()=>{
 for(const native of [false,true]){
  const f=fixture({native});f.list();f.list('claude');await flush();
  assert.equal(f.calls.length,1);
  for(let i=0;i<25;i++){
   assert.equal(f.calls.length,i+1);f.gates[i].resolve();await flush();
  }
  assert.equal(f.calls.length,25);
  f.list('deepseek');await flush();assert.equal(f.calls.length,25);
 }
});
test('foreground reading cancels prefetch and reset cannot overlap the old request',async()=>{
 const f=fixture();f.list();await flush();assert.equal(f.calls.length,1);
 const token=Symbol();f.prefetch.focus('selected',token);
 assert.equal(f.calls[0].active(),false);assert.equal(f.calls[0].signal.aborted,true);
 f.prefetch.settled('selected',Symbol());await flush();assert.equal(f.calls.length,1);
 f.prefetch.settled('selected',token);await flush();assert.equal(f.calls.length,1);
 f.prefetch.reset();f.list('claude');await flush();assert.equal(f.calls.length,1);
 f.gates[0].resolve();await flush();assert.equal(f.calls.length,2);assert.equal(f.calls[1].scope,'claude:0');
});
test('byte budget stops the round and saving data or background state prevents requests',async()=>{
 const f=fixture();f.list();await flush();
 f.calls[0].onTransfer(2*1024*1024);f.gates[0].resolve();await flush();assert.equal(f.calls.length,1);
 for(const network of [{saveData:true},{effectiveType:'2g'},{type:'cellular'}]){
  const blocked=fixture({network});blocked.list();await flush();assert.equal(blocked.calls.length,0);
 }
 const hidden=fixture();hidden.document.hidden=true;hidden.list();await flush();assert.equal(hidden.calls.length,0);
 hidden.document.hidden=false;hidden.events.visibilitychange();await flush();assert.equal(hidden.calls.length,1);
 hidden.window.BridgeChatForeground=false;assert.equal(hidden.calls[0].active(),false);
});
