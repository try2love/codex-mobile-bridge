'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const {stripTypeScriptTypes}=require('node:module');
function fixture(){
 let cookie='session=one',reply=async(_base,path)=>path==='/api/auth'?{instanceId:'gateway',authenticated:true,computer:{name:'My Mac'}}:{clients:[{id:'codex',enabled:true,unread:3}]};
 const calls=[],cancelled=[];
 const context=vm.createContext({DeviceBinding:{cookies:()=>cookie},GatewayHttp:class{
  constructor(timeout){assert.equal(timeout,4000);}cancel(){cancelled.push(this);}
  async json(base,path,value){calls.push({base,path,cookie:value});return reply(base,path,value);}
 }});
 const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/HomeDirectory.ets','utf8').replace(/^import .*;\r?\n/gm,'').replaceAll('export class','class').replaceAll('export interface','interface');
 vm.runInContext(stripTypeScriptTypes(source)+';globalThis.Directory=HomeDirectory;',context);
 return {Directory:context.Directory,directory:new context.Directory(),calls,cancelled,cookie:value=>cookie=value,reply:value=>reply=value};
}
const flush=()=>new Promise(setImmediate);
test('Home uses authenticated summary counts, real computer name and no notification side effects',async()=>{
 const f=fixture(),rows=[];await f.directory.refresh(['https://gateway.test'],()=>true,row=>rows.push(row));
 assert.equal(rows[0].online,true);assert.equal(rows[0].name,'My Mac');assert.equal(rows[0].clients[0].unread,3);
 assert.deepEqual(f.calls.map(row=>row.path),['/api/auth','/api/mobile/events?after=0']);
 assert(f.calls.every(row=>row.cookie==='session=one'));assert.equal(f.cancelled.length,1);
});
test('Home exposes no clients or computer name before authentication and no synthetic cloud addresses as unpaired devices',async()=>{
 const f=fixture(),rows=[];f.cookie('');f.reply(async()=>({instanceId:'gateway',authenticated:false,computer:{name:'must not leak'}}));
 await f.directory.refresh(['https://gateway.test'],()=>true,row=>rows.push(row));
 assert.equal(rows[0].online,true);assert.equal(rows[0].clients.length,0);assert.equal(rows[0].name,undefined);assert.equal(f.calls.length,1);
 const device={status:'active',archiveOrigin:'https://'+'a'.repeat(64)+'.cloud.codexbridge.invalid'};
 assert(f.Directory.paired(device));assert(f.Directory.paired({...device,status:'disabled'}));
 for(const value of [{...device,status:'pending'},{...device,archiveOrigin:'https://example.test'}, {...device,archiveOrigin:''}])assert.equal(f.Directory.paired(value),false);
});
test('Home bounds concurrent probes and does not keep requests alive after leaving the page',async()=>{
 const f=fixture(),pending=[],rows=[];f.reply(()=>new Promise(resolve=>pending.push(resolve)));
 const reading=f.directory.refresh(Array.from({length:10},(_,i)=>'https://gateway'+i+'.test'),()=>true,row=>rows.push(row));
 await flush();assert.equal(f.calls.length,3);f.directory.cancel();
 pending.forEach(resolve=>resolve({instanceId:'g',authenticated:true}));await reading;
 assert.equal(f.calls.length,3);assert.equal(rows.length,0);assert(f.cancelled.length>=3);
});
test('Home drops credentials changed during either auth or count responses',async()=>{
 for(const phase of ['/api/auth','/api/mobile/events?after=0']){
  const f=fixture(),rows=[];let release;
  f.reply(async(_base,path)=>path===phase?new Promise(resolve=>release=resolve):{instanceId:'g',authenticated:true});
  const reading=f.directory.refresh(['https://gateway.test'],()=>true,row=>rows.push(row));await flush();
  f.cookie('session=two');release({instanceId:'g',authenticated:true,clients:[{id:'claude',enabled:true,unread:97}]});await reading;
  assert.equal(rows.length,0);
 }
});
test('Home differentiates a failed summary from an unreachable relay without reusing counts',async()=>{
 const f=fixture(),rows=[];f.reply(async(_base,path)=>{if(path==='/api/auth')return {instanceId:'g',authenticated:true};throw Error('summary unavailable');});
 await f.directory.refresh(['https://gateway.test'],()=>true,row=>rows.push(row));assert.equal(rows[0].online,true);assert.equal(rows[0].clients.length,0);
 f.reply(async()=>({instanceId:'g',authenticated:true,relay:true,online:false}));await f.directory.refresh(['https://relay.test'],()=>true,row=>rows.push(row));assert.equal(rows[1].online,false);
 assert.equal(f.calls.filter(row=>row.path.includes('events')).length,1);
});
test('Home validates providers, counts and stable recent-use ordering',()=>{
 const f=fixture();const clients=f.Directory.clients({clients:[{id:'codex',enabled:true,unread:11},{id:'codex',enabled:true,unread:97},{id:'claude',enabled:true,unread:-2},{id:'deepseek',enabled:false,unread:4},{id:'zcode',enabled:true,unread:'97'},{id:'antigravity',enabled:true,connected:false,unread:Infinity},{id:'untrusted',enabled:true,unread:1}]});
 assert.equal(JSON.stringify(clients),JSON.stringify([{id:'codex',unread:11,connected:true},{id:'claude',unread:0,connected:true},{id:'zcode',unread:0,connected:true},{id:'antigravity',unread:0,connected:false}]));
 const rows=[{id:'b',recent:0},{id:'c',recent:99},{id:'a',recent:0}];assert.equal(f.Directory.order(rows).map(row=>row.id).join(','),'c,a,b');assert.equal(rows[0].id,'b');
});
