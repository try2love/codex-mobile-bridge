'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs'),crypto=require('node:crypto');
const source=fs.readFileSync('web/features/workspace/workbench.js','utf8');
const sha=value=>crypto.createHash('sha256').update(value).digest();
function fixture(limit=60){
 const calls=[],progress=[];let offset=0,chain=Buffer.alloc(32),failure=null;
 const context=vm.createContext({window:{},Blob,AbortController,Uint8Array,URLSearchParams,setTimeout,clearTimeout,
  crypto:crypto.webcrypto,BridgeI18n:{t:x=>x},fetch:async(url,options)=>{
   const query=new URL(url,'http://fixture').searchParams,action=query.get('uploadAction');calls.push({action,query,options});
   if(failure?.(action))throw new TypeError('connection lost');
   if(action==='start')return {ok:true,json:async()=>({offset:0})};
   if(action==='append'){
    const block=Buffer.from(options.body);assert.ok(block.length<=1024*1024);assert.equal(Number(query.get('offset')),offset);
    assert.equal(query.get('digest'),sha(block).toString('hex'));offset+=block.length;chain=sha(Buffer.concat([chain,sha(block)]));
    return {ok:true,json:async()=>({offset})};
   }
   if(action==='finish'){assert.equal(query.get('digest'),chain.toString('hex'));assert.equal(Number(query.get('total')),offset);}
   return {ok:true,json:async()=>({existing:false,sha256:'a'.repeat(64)})};
  }});
 vm.runInContext(source+';globalThis.WorkbenchType=Workbench;globalThis.hashBlock=uploadSha256;',context);
 const wb=Object.create(context.WorkbenchType.prototype);Object.assign(wb,{request:async()=>({clickDownloadMiB:limit}),csrf:()=> 'csrf',onUnauthorized(){}});
 return {wb,context,calls,progress,fail:callback=>failure=callback,limit:value=>limit=value,
  upload:file=>wb.upload('/api/sessions/thread/workspace/upload?path=target&host=remote:ssh',file,value=>progress.push(value))};
}
test('HTTP-compatible block SHA-256 matches independent standard vectors at padding boundaries',()=>{
 const f=fixture();for(const size of [0,3,55,56,63,64,65,1024*1024]){
  const bytes=Buffer.alloc(size,0x61);assert.equal(f.context.hashBlock(bytes),sha(bytes).toString('hex'));
 }
});
test('directory upload reads live policy, sends bounded blocks and finalizes only the complete digest',async()=>{
 const f=fixture(),file=new Blob([Buffer.alloc(2*1024*1024+17,23)]);
 file.arrayBuffer=()=>{throw Error('whole file allocation is forbidden');};
 await f.upload(file);
 assert.deepEqual(f.calls.map(call=>call.action),['start','append','append','append','finish']);
 assert.equal(new Set(f.calls.map(call=>call.query.get('uploadId'))).size,1);
 assert.deepEqual(f.progress,[49,99,100,100]);
 assert.ok(f.calls.every(call=>call.options.headers['X-CSRF-Token']==='csrf'&&call.options.redirect==='error'));
 f.calls.length=0;f.limit(1);await assert.rejects(f.upload(file),/上传大小设置/);assert.equal(f.calls.length,0);
});
test('cancel and lost connections never finalize or silently replay an upload',async()=>{
 for(const cancelled of [false,true]){
  const f=fixture(),file=new Blob([Buffer.alloc(2*1024*1024,7)]);
  if(cancelled)f.progress.push=value=>{Array.prototype.push.call(f.progress,value);f.wb.uploadController.abort();};
  else f.fail(action=>action==='append');
  await assert.rejects(f.upload(file),/结果未确认/);await new Promise(setImmediate);
  assert.equal(f.calls.filter(call=>call.action==='start').length,1);
  assert.equal(f.calls.filter(call=>call.action==='finish').length,0);
  assert.equal(f.calls.filter(call=>call.action==='cancel').length,1);
 }
});

test('an interactive action gets a turn before the next workspace block without replaying a write',async()=>{
 const f=fixture();let release,entered;
 const busy=new Promise(resolve=>{entered=resolve;});
 let n=0;
 f.context.window.BridgePageLifecycle={beforeTransfer(signal){
   assert.equal(signal.aborted,false);
   if(++n===2){entered();return new Promise(resolve=>{release=resolve;});}
 }};
 const uploading=f.upload(new Blob([Buffer.alloc(1024*1024+1)]));
 await Promise.race([busy,uploading]);
 assert.deepEqual(f.calls.map(c=>c.action),['start','append']);
 release();await uploading;
 assert.deepEqual(f.calls.map(c=>c.action),['start','append','append','finish']);
});

test('an upload waiting on chat may not continue under a replacement login',async()=>{
 const f=fixture();
 f.context.window.BridgePageLifecycle={beforeTransfer:async()=>{f.wb.csrf=()=> 'different';}};
 await assert.rejects(f.upload(new Blob(['data'])),/未确认/);
 assert.deepEqual(f.calls.map(c=>c.action),['start']);
});
