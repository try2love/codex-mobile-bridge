'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),crypto=require('node:crypto');
const {stripTypeScriptTypes}=require('node:module');
function fixture(){
 const saved=new Map(),calls=[];let resets=0,run=async()=>({});
 const context=vm.createContext({MobileIdentity:{model:()=>"Harmony test phone"},URL,Promise,Error,Uint8Array,Map,url:{URL:{parseURL:value=>new URL(value)}},
 util:{TextEncoder:class{encodeInto(value){return new TextEncoder().encode(value);}}},
 Digest:{sha256:async value=>crypto.createHash('sha256').update(value).digest('hex')},
 CloudDiagnostics:{initialize:()=>false,record:()=>{},text:value=>value},fileIo:{mkdirSync:()=>{}},
 preferences:{getPreferences:async()=>({getSync:(k,d)=>saved.get(k)??d,putSync:(k,v)=>saved.set(k,v),deleteSync:k=>saved.delete(k),flush:async()=>{}})},
 cloud:{run:async(input,path)=>{const value=JSON.parse(input);calls.push({value,path});return JSON.stringify({ok:true,result:await run(value)});},networkChanged:()=>resets++,diagnosticsEnable:()=>{}}});
 for(const file of ['GatewayUrl','CloudAccount','CloudScope']){
  const code=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/'+file+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replaceAll('export class','class').replaceAll('export interface','interface');
  vm.runInContext(stripTypeScriptTypes(code),context);
 }
 vm.runInContext('globalThis.Account=CloudAccount;globalThis.Connection=CloudConnection;globalThis.Scope=CloudScope',context);
 const entry='http://127.0.0.1:32123/#cmb-cloud='+'a'.repeat(32),archiveOrigin='https://'+'b'.repeat(64)+'.cloud.codexbridge.invalid';
 return {context,entry,archiveOrigin,calls,saved,resets:()=>resets,run:callback=>run=callback};
}
test('Harmony accepts only native loopback cloud grants and encodes the first chat route',()=>{
 const f=fixture(),make=(entry=f.entry,archiveOrigin=f.archiveOrigin)=>new f.context.Connection({entry,archiveOrigin},'profile','binding','computer');
 const value=make(),thread='a~b /中文?&=';
 assert.equal(new URL(value.target()).hash,'#cmb-cloud='+'a'.repeat(32));
 const chat=new URLSearchParams(new URL(value.target(thread,'desktop:claude')).hash.slice(1)).get('chat');
 assert.equal(chat,encodeURIComponent(thread).replace(/~/g,'%7E')+'~'+encodeURIComponent('desktop:claude'));
 assert.throws(()=>value.target('not-a-uuid','local'));assert.equal(new URL(value.target('','local','evil')).search,'');
 for(const entry of [f.entry.replace('127.0.0.1','192.168.1.2'),f.entry.replace('32123','65536'),f.entry.replace('/#','/api/#'),f.entry+'&x=1'])assert.throws(()=>make(entry));
 assert.throws(()=>make(f.entry,'https://untrusted.example'));
});
test('Harmony cloud commands serialize storage while network cancellation bypasses a pending login',async()=>{
 const f=fixture(),account=new f.context.Account();await account.init({filesDir:'/private/app'});
 let release;f.run(value=>value.op==='login'?new Promise(resolve=>release=resolve):{});
 const input={op:'login',stateRoot:'/untrusted'};const login=account.run(input),next=account.run({op:'devices'});await new Promise(setImmediate);
 assert.equal(f.calls.length,1);assert.equal(f.calls[0].value.stateRoot,'/private/app/cloud-v1');assert.equal(input.stateRoot,'/untrusted');
 account.networkChanged();assert.equal(f.resets(),1);assert.equal(f.calls.length,1);
 release({});await login;await next;assert.deepEqual(f.calls.map(row=>row.value.op),['login','devices']);
 f.run(()=>{throw Error('failed');});await assert.rejects(account.run({op:'login'}));
 f.run(()=>({devices:[],profiles:[]}));await account.run({op:'devices'});assert(f.saved.has('directory'));
 await account.run({op:'logout'});assert.equal(f.saved.has('directory'),false);
});
test('Harmony archives remain stable across ports and never export a grant to another connection',async()=>{
 const f=fixture(),a=new f.context.Connection({entry:f.entry,archiveOrigin:f.archiveOrigin},'p','b','name');
 f.context.Scope.add(a);const original=await f.context.Scope.gateway(a.origin,'c'.repeat(32));
 const b=new f.context.Connection({entry:f.entry.replace('32123','32124'),archiveOrigin:f.archiveOrigin},'p','b','name');f.context.Scope.add(b);
 assert.equal(await f.context.Scope.gateway(b.origin,'c'.repeat(32)),original);
 assert.equal(f.context.Scope.address(a.origin),f.archiveOrigin);assert.equal(f.context.Scope.header(a.origin,'cloud:'+a.authority),a.authority);
 f.context.Scope.remove(a.origin);assert.throws(()=>f.context.Scope.header(a.origin,'cloud:'+a.authority));
 const c=new f.context.Connection({entry:f.entry,archiveOrigin:f.archiveOrigin.replace('b'.repeat(64),'d'.repeat(64))},'other','b','name');f.context.Scope.add(c);
 assert.notEqual(await f.context.Scope.gateway(c.origin,'c'.repeat(32)),original);
});

test('Harmony hiding unpaired devices and removing one binding preserves other accounts, routes and settings',async()=>{
 const f=fixture(),account=new f.context.Account();await account.init({filesDir:'/private/app'});
 assert.equal(account.hideUnpaired(),true);await account.setHideUnpaired(false);assert.equal(account.hideUnpaired(),false);
 const a=new f.context.Connection({entry:f.entry,archiveOrigin:f.archiveOrigin},'p','one','first');
 const b=new f.context.Connection({entry:f.entry,archiveOrigin:f.archiveOrigin.replace('b'.repeat(64),'c'.repeat(64))},'p','two','second');
 await account.remember(a);await account.remember(b);
 f.saved.set('directory',JSON.stringify({profiles:[{id:'p'},{id:'other'}],devices:[{profile:'p',binding_id:'one'},{profile:'p',binding_id:'two'},{profile:'other',binding_id:'one'}]}));
 f.run(()=>{throw Error('storage failure');});await assert.rejects(account.run({op:'forgetBinding',profile:'p',binding:'one'}));assert(account.route(a.archiveOrigin));assert.equal(account.directory().devices.length,3);
 f.run(()=>({archiveOrigin:a.archiveOrigin}));await account.run({op:'forgetBinding',profile:'p',binding:'one'});
 assert.equal(account.route(a.archiveOrigin),null);assert.equal(account.route(b.archiveOrigin).name,'second');assert.equal(account.directory().devices.length,2);assert.equal(account.directory().profiles.length,2);assert.equal(account.hideUnpaired(),false);
});
