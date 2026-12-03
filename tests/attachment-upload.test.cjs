'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
function fixture(kind='browser'){
 const calls=[],timers=new Map();let expired,unauthorized=0;
 const context=vm.createContext({Blob,AbortController,BridgeHost:{kind:()=>kind},BridgeI18n:{t:v=>v},csrf:'csrf-fixture',authLost:()=>{unauthorized++;},
  sessionUrl:(thread,action,host)=>'/session/'+thread+'/'+action+'?host='+host,
  setTimeout(fn,ms){assert.equal(ms,45000);expired=fn;timers.set(1,fn);return 1;},clearTimeout:id=>timers.delete(id),
  fetch:async(url,options)=>{calls.push({url,options});return {ok:true,json:async()=>({id:'saved'})};}});
 vm.runInContext(fs.readFileSync('web/features/chat/attachments.js','utf8'),context);
 const source=fs.readFileSync('web/shell/app.js','utf8').match(/^async function uploadAttachment\(.*$/m)[0];
 vm.runInContext(source,context);
 return {context,calls,timers,expire:()=>expired(),unauthorized:()=>unauthorized,
  upload:file=>{context.file=file;return vm.runInContext("uploadAttachment('local|thread','attachment-id',file)",context);}};
}
test('Codex uploads retain streaming bodies on other hosts and use the shared authorized route',async()=>{
 const f=fixture(),file=new Blob(['fixture']);file.name='my file.txt';file.arrayBuffer=()=>{throw Error('should stream');};
 const result=await f.upload(file);assert.equal(result.id,'saved');assert.equal(f.calls[0].options.body,file);
 assert.match(f.calls[0].url,/host=local&id=attachment-id&name=my%20file.txt$/);
 assert.equal(f.calls[0].options.headers['X-CSRF-Token'],'csrf-fixture');assert.equal(f.calls[0].options.credentials,'same-origin');assert.equal(f.timers.size,0);
});
test('Codex Harmony uploads share materialization and unauthorized response handling',async()=>{
 const f=fixture('harmony'),file=new Blob(['fixture']);file.name='report.txt';
 f.context.fetch=async(url,options)=>{f.calls.push({url,options});return {ok:false,status:401,json:async()=>({error:'登录已过期'})};};
 await assert.rejects(f.upload(file),error=>error.message==='登录已过期'&&error.retryable===false);
 assert.equal(f.calls[0].options.body.byteLength,7);assert.equal(f.unauthorized(),1);assert.equal(f.timers.size,0);
});
test('upload deadline also bounds stalled response decoding',async()=>{
 const f=fixture();f.context.fetch=async()=>({ok:true,json:()=>new Promise(()=>{})});
 const pending=f.upload(Object.assign(new Blob(['x']),{name:'x'}));f.expire();
 await assert.rejects(pending,error=>error.name==='AbortError'&&error.retryable===false);assert.equal(f.timers.size,0);
});
