const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),vm=require('node:vm'),{createHash,webcrypto}=require('node:crypto');
const hash=text=>createHash('sha256').update(text).digest('hex').slice(0,24);
function gate(){
 let release;
 const wait=new Promise(resolve=>{release=resolve;});
 return {wait,release};
}

async function fixture(n=1){
 const window={addEventListener(){},dispatchEvent(){}},queries=[],digests=[];
 const context=vm.createContext({window,document:{hidden:false},navigator:{onLine:true},URLSearchParams,TextEncoder,
   setTimeout,clearTimeout,CustomEvent:class{},crypto:{subtle:{digest:(...args)=>{digests.push(args);return webcrypto.subtle.digest(...args);}}}});
 for(const file of ['sync-cache.js','sync-transport.js'])vm.runInContext(fs.readFileSync('web/features/chat/'+file,'utf8'),context);
 const cache=window.BridgeChatSyncCache;
 await cache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'fixture'});
 cache.write=async()=>null;
 const rows=Array.from({length:n},(_,i)=>{
   const text='行🪐'+i,key=hash('key'+i)+'-0';
   return {key,version:hash('version'+i),role:'assistant',turnId:'turn'+i,turnStatus:i?'completed':'inProgress',
     text,bodyHash:hash(text),bodyChars:3,order:i};
 });
 const seed=id=>{
   const scope=cache.scope('claude','local',id),validation=cache.onlineKnown(scope,'recent',{},'live');
   cache.onlinePage(scope,'recent',{},{version:'page',bodySync:1,rows,files:[],
     index:rows.map(({key,version,turnId,role})=>({key,version,turnId,role}))},validation);
   return scope;
 };
 const scope=seed('one'),target={scope,url:'/sync',follow:'c'.repeat(24),request:async path=>{
   queries.push(new URL(path,'https://fixture.invalid').searchParams);
   return {version:'page',bodySync:1,notModified:true,rows:[],files:[],meta:{access:{canSend:false}}};
 }};
 window.BridgeUpdates={canFollow:()=>true};
 return {window,context,cache,target,rows,seed,scope,queries,digests,read:()=>window.BridgeChatSync.read(target,'recent',{},'live')};
}

test('the subscribe frame and at most four Unicode hints start together and settle in wire order',async()=>{
 const f=await fixture(6),posted=gate(),pending=[];
 f.window.BridgeUpdates.beforeRead=()=>posted.wait;
 f.context.crypto.subtle.digest=(...args)=>{
   const item=gate();pending.push(item);
   return item.wait.then(()=>webcrypto.subtle.digest(...args));
 };
 const reading=f.read();
 await new Promise(setImmediate);
 assert.equal(pending.length,4);
 for(const item of pending.reverse())item.release();
 await new Promise(setImmediate);
 assert.equal(f.queries.length,0);
 posted.release();
 assert.equal((await reading).meta.access.canSend,false);
 assert.equal(f.queries.length,1);
 assert.deepEqual(f.queries[0].getAll('prefix'),[3,4,5,0].map(i=>{
   const row=f.rows[i];return [row.key,3,hash(row.text),3,row.bodyHash].join(':');
 }));
});

test('reuse only the same authorized row and recheck its content, scope, generation and clear revision',async()=>{
 const f=await fixture(),memory=f.cache.memory(f.scope),key=f.rows[0].key;
 await f.read();await f.read();
 assert.equal(f.digests.length,1);
 memory.rows.get(key).text='行🪐X';
 await f.read();
 assert.equal(f.queries.at(-1).get('prefix').split(':')[2],hash('行🪐X'));
 assert.equal(f.digests.length,2);
 f.cache.requireValidation();await f.read();
 f.cache.nativeState={clearRevision:2};await f.read();
 f.cache.generation++;await f.read();
 f.target.scope=f.seed('two');await f.read();
 assert.equal(f.digests.length,6);
});

test('no stale read leaves the page after the overlap, even if the resident map was reused',async()=>{
 for(const change of ['logout','account','archive','turn','route','scope','epoch']){
   const f=await fixture(),posted=gate();
   f.cache.nativeState={clearRevision:1};
   f.window.BridgeUpdates.beforeRead=()=>posted.wait;
   const reading=f.read();
   if(change==='logout')await f.cache.suspend('revoked');
   if(change==='account')await f.cache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'d'.repeat(64)},listCacheIdentity:'new'});
   if(change==='archive')f.cache.updateNativeState({clearRevision:2});
   if(change==='turn')f.cache.cleared({[f.scope]:['turn0']},false);
   if(change==='scope')f.target.scope=f.seed('two');
   if(change==='route')f.target.authorized=()=>false;
   if(change==='epoch')f.cache.requireValidation();
   posted.release();
   assert.equal(await reading,null,change);
   assert.equal(f.queries.length,0,change);
 }
});

test('an unavailable digest omits only that hint and the serialized URL still respects the original budget',async()=>{
 const f=await fixture(4),digest=f.context.crypto.subtle.digest;
 let calls=0;
 f.context.crypto.subtle.digest=(...args)=>++calls===1?Promise.reject(Error('unsupported')):digest(...args);
 const known=f.cache.onlineKnown.bind(f.cache);
 f.cache.onlineKnown=(...args)=>{
   const q=known(...args);q.set('padding','x'.repeat(6275-q.toString().length));return q;
 };
 await f.read();
 assert.equal(f.queries.length,1);
 assert.equal(f.queries[0].getAll('prefix').length,1);
 assert.equal(f.queries[0].get('prefix').split(':')[0],f.rows[2].key);
 assert.ok(f.queries[0].toString().length<6500);
});

test('a stalled optional digest cannot hold the other hints or trigger an extra fetch',{timeout:2000},async()=>{
 const f=await fixture(2),digest=f.context.crypto.subtle.digest,stalled=gate();
 let calls=0;
 f.context.crypto.subtle.digest=(...args)=>++calls===1?stalled.wait:digest(...args);
 const result=await f.read();
 assert.equal(result.rows.length,2);
 assert.equal(f.queries.length,1);
 assert.equal(f.queries[0].getAll('known').length,2);
 assert.equal(f.queries[0].getAll('prefix').length,1);
 assert.equal(f.queries[0].get('prefix').split(':')[0],f.rows[0].key);
});

test('a cancelled process page cannot populate memory or disk after transport or hydration returns',async()=>{
 for(const stage of ['response','hydrate']){
   const f=await fixture(),controller=new AbortController();
   const row={...f.rows[0],key:'late-step',version:'late-v'},params={key:'group',after:'latest'};
   let requests=0,writes=0;
   f.cache.write=async()=>{writes++;};
   f.target.request=async()=>{
     requests++;
     if(stage==='response')controller.abort();
     return {version:'late',index:[row],rows:stage==='response'?[row]:[],files:[]};
   };
   f.cache.hydrateOnline=async(scope,wire,known)=>{
     controller.abort();
     return {...known,resident:new Map([[row.key,row]])};
   };
   const result=await f.window.BridgeChatSync.read(f.target,'process',params,'live',()=>true,controller.signal);
   assert.equal(result,null,stage);
   assert.equal(requests,1);
   assert.equal(writes,0);
   assert.equal(f.cache.memory(f.scope).rows.has(row.key),false);
 }
});

test('only cold older live process pages consult the phone cache, never the current step',async()=>{
 const f=await fixture(),local=[],sent=[];
 f.window.CodexBridgeNativeOffline={};
 f.cache.localHints=async(scope,mode,params,known)=>{
   local.push([scope,mode,params.before]);
   known.append('known','saved:version');return known;
 };
 f.target.request=async path=>{
   sent.push(new URL(path,'https://fixture.invalid').searchParams.getAll('known'));
   return {version:'ok',index:[],rows:[],files:[]};
 };
 for(const q of [{after:'latest'},{before:'step',limit:80},{before:'step',limit:80}]){
   await f.window.BridgeChatSync.read(f.target,'process',{key:'group',...q},'live',()=>true);
 }
 assert.deepEqual(local,[[f.scope,'process','step']]);
 assert.deepEqual(sent,[[],['saved:version'],[]]);
});
