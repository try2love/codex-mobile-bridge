'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');

async function fixture(){
 const stored=new Map(),context=vm.createContext({window:{addEventListener(){},removeEventListener(){},dispatchEvent(){}},document:{hidden:false},navigator:{onLine:true},
   sessionStorage:{getItem:key=>stored.get(key)||null,setItem:(key,value)=>stored.set(key,value),removeItem:key=>stored.delete(key)},
   setTimeout,clearTimeout,AbortController,timelineText:value=>value,CustomEvent:class{constructor(type,options){this.type=type;this.detail=options?.detail;}},URLSearchParams,TextEncoder,crypto:require('node:crypto').webcrypto,BridgeI18n:{t:value=>value}});
 for(const file of ['sync-cache.js','sync-transport.js','timeline-sync.js'])vm.runInContext(fs.readFileSync('web/features/chat/'+file,'utf8'),context);
 const cache=context.window.BridgeChatSyncCache;
 await cache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'fixture'});
 const scope=cache.scope('claude','local','chat');
 const row={key:'answer',version:'content',turnId:'turn',role:'assistant',text:'reply',order:0};
 const page={version:'page',rows:[row],index:[row],files:[],meta:{},turns:[]};
 await cache.write(scope,'recent',{},page);
 return {window:context.window,document:context.document,cache,scope,row,page,read:context.window.BridgeChatSync.read,
   ChatTimelineSync:vm.runInContext('ChatTimelineSync',context),metaSignature:vm.runInContext('chatSyncMetaSignature',context)};
}

async function longPollFixture(){
 const f=await fixture(),calls=[],merged=[],metas=[],reconciled=[];
  const state={stop:false};
 const sync=Object.assign(Object.create(f.ChatTimelineSync.prototype),{
  abort:new AbortController(),target:{},clearRevision:0,needsRefill:false,enabled:true,needsRefresh:false,starting:null,
  host:{readFeedback:{begin(){},fail(){}},status(){}},
  active:()=>!state.stop,watching:()=>!state.stop,refreshRunning(){},reconcile:async()=>{reconciled.push(1);},recoverConnection:async()=>true,
  async read(mode,params,source,signal){calls.push({mode,params:{...params},source,signal});return this.respond(calls.length);},
  async mergeRecent(page){merged.push(page);},applyMeta(page){metas.push(page);return true;},
 });
 return Object.assign(f,{sync,state,calls,merged,metas,reconciled});
}

test('recent long-poll compact reply passes through without touching the page cache',async()=>{
 const f=await fixture(),requests=[];
 const compact={version:'page',sourceVersion:'s2',notModified:true,waitSupported:true,waited:true,session:{id:'chat',title:'新标题'},meta:{status:'active'}};
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async url=>{requests.push(new URL(url,'http://fixture'));return compact;}};
 const page=await f.read(target,'recent',{waitMs:8000},'live',()=>true);
 assert.equal(page,compact);
 assert.equal(requests.length,1);
 assert.equal(requests[0].searchParams.get('mode'),'recent');
 assert.equal(requests[0].searchParams.get('waitMs'),'8000');
 const cached=await f.cache.read(f.scope,'recent',{});
 assert.equal(cached.rows[0].text,f.row.text);
 assert.equal(cached.version,'page');
});

test('waitMs does not split the resident recent page key',async()=>{
 const f=await fixture();
 const known=f.cache.onlineKnown(f.scope,'recent',{});
 f.cache.onlinePage(f.scope,'recent',{},f.page,known);
 const poll=f.cache.onlineKnown(f.scope,'recent',{waitMs:8000},'live');
 assert.equal(poll.cold,false);
 assert.equal(poll.get('ifVersion'),'page');
 assert.ok([...poll].some(([key])=>key==='known'));
});

test('readChange long-polls recent, merges waited pages, applies compact metadata and keeps waiting',async()=>{
 const f=await longPollFixture();
 f.sync.respond=step=>{
  if(step===1)return {version:'p2',notModified:false,waited:true,index:[{key:'b'}],rows:[]};
  if(step===2)return {version:'p2',notModified:true,waited:true,session:{id:'s',title:'新标题'},meta:{status:'active'}};
  f.state.stop=true;return null;
 };
 await f.sync.readChange();
 assert.deepEqual(f.calls.map(call=>[call.mode,call.params.waitMs,call.source]),
  [['recent',8000,'live'],['recent',8000,'live'],['recent',8000,'live']]);
 assert.equal(f.merged.length,1);
 assert.equal(f.merged[0].version,'p2');
 assert.equal(f.metas.length,1);
 assert.equal(f.metas[0].session.title,'新标题');
 // 紧凑响应的那一轮不重读已加载的历史区间。
 assert.equal(f.reconciled.length,1);
 assert.equal(f.sync.reading,false);
});

test('readChange falls back to plain recent reads when the gateway rejects waitMs',async()=>{
 const f=await longPollFixture();
 f.sync.respond=step=>{
  if(step===1)throw Object.assign(Error('无效同步参数'),{status:400});
  f.state.stop=true;return null;
 };
 await f.sync.readChange();
 assert.equal(f.calls.length,2);
 assert.equal(f.calls[0].params.waitMs,8000);
 assert.equal(f.calls[1].params.waitMs,undefined);
 assert.equal(f.sync.waitPoll,false);
});

test('readChange retries a transient history-change 400 without disabling long-poll',async()=>{
 const f=await longPollFixture();
 f.sync.respond=step=>{
  if(step===1)throw Object.assign(Error('Claude 历史已变化，请重新加载最近记录'),{status:400});
  f.state.stop=true;return null;
 };
 await f.sync.readChange();
 assert.equal(f.calls.length,2);
 assert.equal(f.calls[0].params.waitMs,8000);
 assert.equal(f.calls[1].params.waitMs,8000);
 assert.equal(f.sync.waitPoll,undefined);
});

test('compact metadata refresh updates the session without rebuilding rows',async()=>{
 const f=await fixture(),painted=[];
 const sync=Object.assign(Object.create(f.ChatTimelineSync.prototype),{rows:[{key:'a',version:'v1'}],turns:new Map(),processes:new Map(),files:new Map(),ranges:new Map(),
  value:{session:{id:'s',title:'旧标题',requests:[]},meta:{status:'idle'},version:'p1',sourceVersion:'s1'},host:{},
  paint(){painted.push(1);}});
 sync.metaSignature=f.metaSignature(sync.value);
 const compact={version:'p1',sourceVersion:'s2',notModified:true,waited:true,session:{id:'s',title:'新标题',requests:[{id:'r'}]},meta:{status:'active'}};
 assert.equal(sync.applyMeta(compact),true);
 assert.equal(sync.value.session.title,'新标题');
 assert.equal(sync.value.session.requests.length,1);
 assert.equal(sync.value.meta.status,'active');
 assert.equal(sync.value.notModified,undefined);
 assert.equal(sync.rows.length,1);
 assert.equal(sync.version,'s2');
 assert.equal(painted.length,1);
 assert.equal(sync.applyMeta({...compact}),false);
 assert.equal(painted.length,1);
});
