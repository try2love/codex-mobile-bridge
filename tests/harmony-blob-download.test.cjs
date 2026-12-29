'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const {stripTypeScriptTypes}=require('node:module');
const downloadScript=fs.readFileSync('mobile/harmony/entry/src/main/resources/rawfile/mobile-download.js','utf8');
const readerSource=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/SystemReader.ets','utf8');
const guardSource=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/DocumentGuard.ets','utf8');
const bridgeSource=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/NativeBridge.ets','utf8');
const gatewayUrlSource=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/GatewayUrl.ets','utf8');
const indexSource=fs.readFileSync('mobile/harmony/entry/src/main/ets/pages/Index.ets','utf8');

function webFixture({token='tok-1',promptReply='saving',fetchImpl}={}){
 const prompts=[],errors=[],listeners=new Map();let nextBlob=0,nativeClicks=0;
 class FakeBlob{constructor(parts){this.parts=parts.map(p=>Buffer.isBuffer(p)?p:Buffer.from(String(p)));this.size=this.parts.reduce((a,b)=>a+b.length,0);}
  async arrayBuffer(){const buf=Buffer.concat(this.parts);return buf.buffer.slice(buf.byteOffset,buf.byteOffset+buf.byteLength);}}
 class FakeAnchor{click(){nativeClicks++;}}
 const document={
  addEventListener(type,fn){if(!listeners.has(type))listeners.set(type,[]);listeners.get(type).push(fn);},
  dispatchEvent(event){for(const fn of listeners.get(event.type)||[])fn(event);}
 };
 const window={};window.top=window;
 window.prompt=(msg,val)=>{prompts.push({msg,val});return promptReply;};
 const URL={
  createObjectURL(){return 'blob:https://gateway.example/'+(++nextBlob);},
  revokeObjectURL(){}
 };
 const context=vm.createContext({
  window,document,URL,Blob:FakeBlob,HTMLAnchorElement:FakeAnchor,Uint8Array,Map,CustomEvent:class{constructor(type,init){this.type=type;this.detail=init?.detail;}},
  btoa:s=>Buffer.from(s,'binary').toString('base64'),
  fetch:fetchImpl||(async()=>{throw Error('fetch blocked');}),
  XMLHttpRequest:class{open(){}send(){this.onerror?.();}},
 });
 document.addEventListener('bridge-message-error',e=>errors.push(e.detail));
 vm.runInContext(downloadScript.split('__BRIDGE_CLIPBOARD_TOKEN__').join(token),context);
 return {context,prompts,errors,FakeBlob,FakeAnchor,URL,document,nativeClicks:()=>nativeClicks};
}

function nativeFixture(){
 const stripImports=src=>stripTypeScriptTypes(src).replace(/^\s*import\s+[^;]+;\s*$/gm,'').replace(/\bexport\s+/g,'');
 const saved=[];let currentUrl='https://gateway.example/chat';
 const context=vm.createContext({
  Uint8Array,Record:Object,
  url:{URL:{parseURL:value=>new URL(value)}},
  webview:{},pasteboard:{},
  util:{Base64Helper:class{decodeSync(b64){const buf=Buffer.from(b64,'base64');return new Uint8Array(buf.buffer,buf.byteOffset,buf.byteLength);}}},
 });
 vm.runInContext(stripImports(gatewayUrlSource)+'\n'+stripImports(guardSource)+'\n'+stripImports(readerSource)+'\n'+stripImports(bridgeSource)+'\nglobalThis.DocumentGuard=DocumentGuard;globalThis.NativeBridge=NativeBridge;',context);
 const guard=new context.DocumentGuard();guard.foreground=true;guard.navigate('https://gateway.example');
 const controller={getUrl:()=>currentUrl,runJavaScript:async()=>{}};
 const bridge=new context.NativeBridge(controller,guard,{save:async()=>{},read:()=>''},'tok-1');
 bridge.saveFile=(name,bytes,current)=>saved.push({name,bytes:Buffer.from(bytes),current});
 return {guard,bridge,saved,setUrl:u=>{currentUrl=u;}};
}

test('mobile-download.js intercepts only download-marked Blob links and respects revocation',async()=>{
 const f=webFixture();
 const blob=new f.FakeBlob(['hello harmony']);
 const url=f.URL.createObjectURL(blob);
 const preview=new f.FakeAnchor();
 preview.getAttribute=k=>k==='href'?url:null;
 preview.hasAttribute=()=>false;
 preview.click();
 await new Promise(setImmediate);
 assert.equal(f.nativeClicks(),1);assert.equal(f.prompts.length,0);

 const anchor=new f.FakeAnchor();
 anchor.getAttribute=k=>k==='href'?url:k==='download'?'../../evil/report.txt':null;
 anchor.hasAttribute=k=>k==='download';
 anchor.click();
 await new Promise(setImmediate);
 assert.equal(f.prompts.length,1);
 assert.equal(f.prompts[0].msg,'codexbridge-save-file:tok-1');
 const payload=JSON.parse(f.prompts[0].val);
 assert.equal(payload.name,'../../evil/report.txt');
 assert.equal(Buffer.from(payload.dataBase64,'base64').toString('utf8'),'hello harmony');
 assert.equal(f.errors.length,0);
 f.URL.revokeObjectURL(url);
 const missing=new f.FakeAnchor();
 missing.getAttribute=k=>k==='href'?url:k==='download'?'a.txt':null;
 missing.hasAttribute=k=>k==='download';
 missing.click();
 await new Promise(setImmediate);
 assert.match(f.errors[0],/读取文件数据失败/);
});

test('mobile-download.js aborts oversized streams before buffering full 18 MB+ payloads and evicts cache',async()=>{
 let readCalls=0,cancelled=false;
 const chunk=new Uint8Array(6*1024*1024);
 const f=webFixture({fetchImpl:async()=>({
  headers:{get:()=>null},
  body:{getReader:()=>({
   async read(){readCalls++;return readCalls<=4?{done:false,value:chunk}:{done:true};},
   async cancel(){cancelled=true;},
   releaseLock(){}
  })}
 })});
 for(let i=0;i<5;i++){f.URL.createObjectURL(new f.FakeBlob([Buffer.alloc(10*1024*1024)]));}
 const anchor=new f.FakeAnchor();
 anchor.getAttribute=k=>k==='href'?'blob:https://gateway.example/999':k==='download'?'big.bin':null;
 anchor.hasAttribute=k=>k==='download';
 anchor.click();
 await new Promise(r=>setTimeout(r,20));
 assert.equal(cancelled,true);assert.equal(readCalls,4);assert.equal(f.prompts.length,0);
 assert.match(f.errors[0],/超过 18 MB/);
});

test('NativeBridge codexbridge-save-file enforces touch, origin, size bounds, filename sanitization and navigation guard',()=>{
 const n=nativeFixture();
 const payload=JSON.stringify({name:'..\\..\\sub/hello\x00.txt',dataBase64:Buffer.from('abc').toString('base64')});
 assert.equal(n.bridge.prompt('https://gateway.example/chat','codexbridge-save-file:tok-1',payload),null);
 n.guard.touch();
 assert.equal(n.bridge.prompt('https://evil.example/chat','codexbridge-save-file:tok-1',payload),null);
 n.guard.touch();
 assert.equal(n.bridge.prompt('https://gateway.example/chat','codexbridge-save-file:tok-1','{bad json'),null);
 n.guard.touch();
 const hugePayload=JSON.stringify({name:'huge.bin',dataBase64:Buffer.alloc(18*1024*1024+1).toString('base64')});
 assert.equal(n.bridge.prompt('https://gateway.example/chat','codexbridge-save-file:tok-1',hugePayload),null);
 n.guard.touch();
 assert.equal(n.bridge.prompt('https://gateway.example/chat','codexbridge-save-file:tok-1',payload),'saving');
 assert.equal(n.saved.length,1);
 assert.equal(n.saved[0].name,'hello_.txt');
 assert.equal(n.saved[0].bytes.toString('utf8'),'abc');
 assert.equal(n.saved[0].current(),true);
 n.guard.navigate('https://gateway.example');
 assert.equal(n.saved[0].current(),false);
 n.setUrl('https://other.example');
 assert.equal(n.saved[0].current(),false);
});

test('saveBytesWithPicker handles partial write loops, zero-progress errors and picker cancellation',async()=>{
 const method=indexSource.slice(indexSource.indexOf('  private async saveBytesWithPicker'),indexSource.indexOf('  private showWebDialog'));
 let written=Buffer.alloc(0),closed=0,toasts=[],uris=['file://docs/out.bin'],writeStep=2,active=true;
 const ctx=vm.createContext({
  Uint8Array,
  picker:{DocumentSaveOptions:class{},DocumentViewPicker:class{async save(){return uris;}}},
  fileIo:{OpenMode:{READ_WRITE:1,CREATE:2,TRUNC:4},
   openSync:()=>({fd:9}),
   writeSync:(_fd,buf)=>{if(writeStep<=0)return 0;const take=Math.min(writeStep,buf.byteLength);written=Buffer.concat([written,Buffer.from(buf).subarray(0,take)]);return take;},
   closeSync:()=>{closed++;}}
 });
 vm.runInContext(stripTypeScriptTypes('class Saver { toast(m){this.toasts.push(m);} '+method+' };globalThis.Saver=Saver;'),ctx);
 const saver=new ctx.Saver();saver.toasts=toasts;
 await saver.saveBytesWithPicker({},'out.bin',new Uint8Array(Buffer.from('abcdef')),()=>active);
 assert.equal(written.toString('utf8'),'abcdef');assert.equal(closed,1);assert.deepEqual(toasts,['已保存：out.bin']);
 written=Buffer.alloc(0);toasts.length=0;uris=[];
 await saver.saveBytesWithPicker({},'out.bin',new Uint8Array(Buffer.from('abcdef')),()=>active);
 assert.equal(written.length,0);assert.equal(toasts.length,0);
 toasts.length=0;uris=['file://docs/out.bin'];writeStep=0;
 await saver.saveBytesWithPicker({},'out.bin',new Uint8Array(Buffer.from('abcdef')),()=>active);
 assert.equal(closed,2);assert.deepEqual(toasts,['保存文件失败，请重试']);
});
