'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),crypto=require('node:crypto');
const {stripTypeScriptTypes}=require('node:module');
const ROOT='mobile/harmony/entry/src/main/ets/services/';
function load(name,c){const s=fs.readFileSync(ROOT+name+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replace(/export (class|interface)/g,'$1');vm.runInContext(stripTypeScriptTypes(s)+';globalThis.'+name+'='+name,c);return c[name];}
function fixture(t){
 fs.mkdirSync('.tmp',{recursive:true});const dir=fs.mkdtempSync('.tmp/harmony-download-');t.after(()=>fs.rmSync(dir,{recursive:true,force:true}));
 const data=Buffer.alloc(1048576+219,7),requests=[],changed=[];let cookie='valid-cookie',identity='identity',hook=null,reply=null;
 const fileIo={OpenMode:{CREATE:1,READ_WRITE:2,TRUNC:4,APPEND:8,READ_ONLY:16},mkdirSync:fs.mkdirSync,listFileSync:fs.readdirSync,
  statSync:fs.statSync,readTextSync:p=>fs.readFileSync(p,'utf8'),unlinkSync:fs.unlinkSync,renameSync:fs.renameSync,fsyncSync:fs.fsyncSync,
  openSync(p,flags){return {fd:fs.openSync(p,flags&4?'w+':flags&8?'a+':flags&16?'r':'r+')};},closeSync:f=>fs.closeSync(typeof f==='number'?f:f.fd),
  writeSync:(fd,b)=>typeof b==='string'?fs.writeSync(fd,b):fs.writeSync(fd,Buffer.from(b)),readSync:(fd,b)=>fs.readSync(fd,Buffer.from(b),0,b.byteLength,null),copyFileSync:(p,fd)=>fs.writeSync(fd,fs.readFileSync(p))};
 const c=vm.createContext({Uint8Array,ArrayBuffer,Date,Map,Set,fileIo,url:{URL:{parseURL:v=>new URL(v)}},
  util:{TextEncoder:class{encodeInto(v){return Buffer.from(v);}},TextDecoder:{create:()=>({decodeToString:d=>Buffer.from(d).toString()})}},
  CloudScope:{get:()=>null,address:v=>v,resolve:v=>v},Digest:{sha256:async b=>crypto.createHash('sha256').update(b).digest('hex')},DeviceBinding:{cookies:()=>cookie},
  GatewayHttp:class{cancel(){} async json(){return {authenticated:!!cookie,sessionSync:{gatewayId:'gateway',identity}};} async request(base,path,credential,limit,consume,body,headers){
   requests.push({base,path,credential,headers});const offset=Number(headers.Range.match(/=(\d+)/)[1]),last=Math.min(offset+1048576,data.length);
   let result={status:206,headers:{etag:'"one"','content-range':`bytes ${offset}-${last-1}/${data.length}`,'content-length':String(last-offset)},data:data.subarray(offset,last)};
   if(reply)result=await reply(result,offset);if(hook)await hook(offset);
   if(consume){consume(Uint8Array.from(result.data).buffer);return {...result,data:new Uint8Array(0)};}return result;
  }}});
 load('GatewayUrl',c);const Download=load('AttachmentDownload',c),d=new Download(s=>changed.push({...s}));d.init({filesDir:dir});
 return {d,Download,dir,data,requests,changed,c,cookie:v=>cookie=v,identity:v=>identity=v,hook:v=>hook=v,reply:v=>reply=v,
 start:()=>d.start({filesDir:dir},'https://gateway.example/api/sessions/12345678-1234-4234-9234-123456789012/workspace/download?path=a','https://gateway.example','attachment; filename="a.bin"',data.length)};
}
test('ordinary attachment pause/restart resumes validated chunks with Range and If-Range, no persisted credential',async t=>{
 const f=fixture(t);f.hook(offset=>{if(offset)f.d.pause();});await f.start();assert.equal(f.d.state.phase,'paused');assert.equal(f.d.state.bytes,1048576);
 const checkpoint=fs.readFileSync(f.dir+'/bridge-download/attachment.json','utf8');assert.ok(!checkpoint.includes('valid-cookie'));assert.match(JSON.parse(checkpoint).identity,/^[a-f0-9]{64}$/);
 f.hook(null);const restored=new f.Download(()=>{});restored.init({filesDir:f.dir});assert.equal(restored.state.phase,'paused');await restored.resume();
 assert.equal(restored.state.phase,'complete');assert.deepEqual(fs.readFileSync(f.dir+'/bridge-download/attachment.part'),f.data);
 const request=f.requests.at(-1);assert.equal(request.headers.Range,'bytes=1048576-2097151');assert.equal(request.headers['If-Range'],'"one"');
});
test('changed file and invalid ranges never append a mismatching suffix',async t=>{
 const f=fixture(t);f.reply((r,offset)=>offset?{...r,headers:{...r.headers,etag:'"two"'}}:r);await f.start();
 assert.equal(f.d.state.phase,'paused');assert.equal(f.d.state.restart,true);assert.equal(fs.statSync(f.dir+'/bridge-download/attachment.part').size,1048576);
 f.reply((r,offset)=>offset?{...r,headers:{...r.headers,'content-range':`bytes 0-${r.data.length-1}/${f.data.length}`}}:r);await f.d.resume(true);
 assert.equal(f.d.state.phase,'paused');assert.equal(fs.statSync(f.dir+'/bridge-download/attachment.part').size,1048576);
});
test('late response after pause and account switch cannot append or resume another account',async t=>{
 const f=fixture(t);let release;f.hook(offset=>offset?new Promise(done=>release=done):null);
 const work=f.start();while(!release)await new Promise(setImmediate);f.d.pause();release();await work;assert.equal(f.d.state.bytes,1048576);
 f.identity('another-account');f.hook(null);const before=f.requests.length;await f.d.resume();assert.equal(f.requests.length,before);assert.match(f.d.state.error,/身份已变化/);
 f.d.cancel();assert.equal(fs.existsSync(f.dir+'/bridge-download/attachment.part'),false);
});
test('legacy full response can download larger than a chunk, but resumed 200 must restart',async t=>{
 const f=fixture(t);f.reply(()=>({status:200,headers:{'content-length':String(f.data.length)},data:f.data}));await f.start();
 assert.equal(f.d.state.phase,'complete');assert.deepEqual(fs.readFileSync(f.dir+'/bridge-download/attachment.part'),f.data);
 const restored=new f.Download(()=>{});restored.init({filesDir:f.dir});assert.equal(restored.state.phase,'complete');
});
test('401 retains progress and corrupted checkpoint cannot select an arbitrary file',async t=>{
 const f=fixture(t);f.reply((r,offset)=>offset?{status:401,headers:{},data:Buffer.from('unauthorized')}:r);await f.start();
 assert.equal(f.d.state.bytes,1048576);assert.match(f.d.state.error,/重新登录/);
 const manifest=f.dir+'/bridge-download/attachment.json',row=JSON.parse(fs.readFileSync(manifest));row.route='/api/auth';fs.writeFileSync(manifest,JSON.stringify(row));
 const restored=new f.Download(()=>{});restored.init({filesDir:f.dir});assert.equal(restored.state.phase,'cancelled');assert.equal(fs.existsSync(f.dir+'/bridge-download/attachment.part'),false);
});
test('preview is bound to the completed download and survives reopen without another copy',async t=>{
 const f=fixture(t),opened=[];f.c.fileUri={getUriFromPath:path=>path};f.c.util.generateRandomUUID=crypto.randomUUID;
 f.c.filePreview={openPreview:async (_,info)=>opened.push(info)};
 await assert.rejects(f.d.preview({}),/下载未完成/);
 await f.start();await assert.rejects(f.d.preview({}),/暂不支持/);
 f.d.state.name=f.Download.filename('attachment; filename="'+('n'.repeat(200))+'.PDF"');
 assert.equal(f.d.state.name.length,180);assert.ok(f.d.state.name.endsWith('.PDF'));
 f.identity('other');await assert.rejects(f.d.preview({}),/登录身份已变化/);assert.equal(opened.length,0);
 f.identity('identity');await f.d.preview({});const info=opened[0];
 assert.equal(info.mimeType,'application/pdf');assert.equal(info.title,f.d.state.name);
 assert.match(info.uri,/\/preview-[0-9a-f-]{36}\.pdf$/);assert.deepEqual(fs.readFileSync(info.uri),f.data);
 assert.equal(fs.existsSync(f.dir+'/bridge-download/attachment.part'),false);
 const restored=new f.Download(()=>{});restored.init({filesDir:f.dir});
 await restored.preview({});assert.equal(opened[1].uri,info.uri);
 restored.cancel();assert.equal(fs.existsSync(info.uri),false);
});
test('preview cannot reuse a cancelled authorization or show bytes from another session',async t=>{
 const f=fixture(t);await f.start();f.d.state.name='test.txt';
 const pending=f.d.preview({});f.d.cancel();await assert.rejects(pending,/登录身份已变化/);
 await f.start();f.d.state.name='test.txt';
 f.c.CloudScope.resolve=()=>'';f.cookie('');await assert.rejects(f.d.preview({}),/请先登录/);
});
