'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=fs.readFileSync('web/features/chat/timeline.js','utf8');
function fixture(pages){
 let change;
 const ctx=vm.createContext({window:{BridgeUpdates:{listen(_spec,callback){change=callback;return ()=>{};}}},BridgeI18n:{t:s=>s}});
 vm.runInContext(source,ctx);const Type=vm.runInContext('ChatTimeline',ctx),abort=new AbortController(),calls=[],received=[];
 const ui=Object.assign(Object.create(Type.prototype),{sequence:1,epoch:'same',before:'same.old',generation:0,windowRevision:0,abort,active:()=>true,updateSpec:{kind:'session'},
  read:async(action,params)=>{calls.push({...params});return pages.shift();},
  apply(page,reset){assert.equal(reset,false);received.push(...page.rows);this.sequence=page.sequence;if(!pages.length)abort.abort();},pause:async()=>{}});
 ui.updates();return {ui,calls,received,change};
}
test('bounded resync retains the loaded cursor and revisits edits made during catch-up',async()=>{
 const f=fixture([{sequence:30,rows:['a'],next:'same.a'}, {sequence:32,rows:['b'],next:null}, {sequence:34,rows:['a-edited'],next:null}]);
 await f.change();assert.deepEqual(f.received,['a','b']);assert.equal(f.calls.length,2);
 await f.change();assert.deepEqual(f.received,['a','b','a-edited']);assert.deepEqual(f.calls.map(c=>c.after),[1,1,30]);
 assert.deepEqual(f.calls.map(c=>c.through),['','same.a','']);assert.ok(f.calls.every(c=>c.start==='same.old'&&c.paged===1));
});
test('history expansion during catch-up restarts bounded resync without clearing rows',async()=>{
 const f=fixture([{sequence:20,rows:['discard'],next:'same.x'},{sequence:21,rows:['fresh'],next:null}]);
 const read=f.ui.read;let first=true;f.ui.read=async(...args)=>{const page=await read(...args);if(first){first=false;f.ui.windowRevision++;f.ui.before='same.older';}return page;};
 await f.change();assert.deepEqual(f.received,['fresh']);assert.equal(f.calls[1].after,-1);assert.equal(f.calls[1].through,'');assert.equal(f.calls[1].start,'same.older');
});

function syncProjection(){
 const context=vm.createContext({queueMicrotask,window:{},document:{hidden:false},navigator:{onLine:true},chatTurnStopped:status=>['interrupted','failed'].includes(status)});
 vm.runInContext(fs.readFileSync('web/features/chat/sync-transport.js','utf8'),context);
 vm.runInContext(fs.readFileSync('web/features/chat/timeline-sync.js','utf8'),context);
 return vm.runInContext('({mergeChatSyncRows,carryChatSyncContext,ChatTimelineSync,window,document,navigator})',context);
}

function bodyReads(){
 const {ChatTimelineSync,window}=syncProjection(),calls=[];
 window.BridgeChatSync.read=(_target,mode,params,source,active,signal)=>new Promise((resolve,reject)=>calls.push({mode,params,source,active,signal,resolve,reject}));
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},clearRevision:0,bodyReads:new Map(),active:()=>true});
 return {sync,calls};
}
test('concurrent readers of the same body chunk share one request and can retry a failure',async()=>{
 const {sync,calls}=bodyReads(),query={key:'reply',version:'v1',offset:0};
 const first=sync.read('body',query),second=sync.read('body',{offset:0,version:'v1',key:'reply'});
 assert.equal(calls.length,1);
 calls[0].reject(Error('connection interrupted'));
 assert.deepEqual((await Promise.allSettled([first,second])).map(result=>result.status),['rejected','rejected']);
 assert.equal(sync.bodyReads.size,0);
 const retry=sync.read('body',query);assert.equal(calls.length,2);
 calls[1].resolve({...query,text:'complete',next:null});assert.equal((await retry).text,'complete');
 assert.equal(sync.bodyReads.size,0);
});
test('body sharing never crosses offsets, versions, cache clearing, signals or file patches',async()=>{
 const {sync,calls}=bodyReads(),query={key:'reply',version:'v1',offset:0};
 const old=sync.read('body',query);sync.clearRevision++;
 const reads=[sync.read('body',query),sync.read('body',{...query,offset:10}),sync.read('body',{...query,version:'v2'}),
  sync.read('body',query,'live'),...Array.from({length:2},()=>sync.read('body',{...query,fileIndex:0})),
  ...Array.from({length:2},()=>sync.read('body',query,'manual',new AbortController().signal))];
 assert.equal(calls.length,9);assert.equal(calls[0].active(),false);
 for(const call of calls)call.resolve({...call.params,text:'current',next:null});
 assert.equal(await old,null);assert.equal((await Promise.all(reads)).length,8);assert.equal(sync.bodyReads.size,0);
});

test('opening process disclosure drains every page and closing cancels further reads',async()=>{
 const {ChatTimelineSync}=syncProjection(),calls=[];
 const group={cursor:'process',version:'v1',rows:[],turnId:'turn'};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{abort:new AbortController(),target:{},host:{},files:new Map(),turns:new Map([['turn',{status:'completed'}]]),processes:new Map([['process',group]]),active:()=>true,paint(){},
  read:async(_mode,query)=>{calls.push(query);return {rows:[{key:String(calls.length),order:calls.length}],next:calls.length<3?String(calls.length):null};}});
 sync.disclosure('turn',true);
 await new Promise(setImmediate);
 assert.equal(calls.length,3);
 assert.equal(group.rows.length,3);
 assert.equal(group.next,null);
 group.loadedVersion=null;group.rows=[];calls.length=0;
 sync.read=async()=>{calls.push({});sync.disclosure('turn',false);return {rows:[],next:'next'};};
 sync.disclosure('turn',true);await new Promise(setImmediate);
 assert.equal(calls.length,1);
});
test('a visible running process drains its older pages without waiting for a disclosure click',async()=>{
 const {ChatTimelineSync}=syncProjection(),calls=[];
 const group={cursor:'process',version:'v1',rows:[],turnId:'turn'};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{abort:new AbortController(),target:{},host:{},files:new Map(),turns:new Map([['turn',{status:'inProgress'}]]),processes:new Map([['process',group]]),active:()=>true,paint(){},
  read:async(_mode,query)=>{calls.push(query);return query.after==='latest'?{rows:[{key:'recent',order:2}],previous:'recent',next:null}:{rows:[{key:'earlier',order:1}],previous:null,next:'recent'};}});
 sync.refreshRunning();await new Promise(setImmediate);
 assert.equal(group.open,true);assert.equal(calls.length,2);assert.deepEqual(Array.from(group.rows,row=>row.key),['earlier','recent']);assert.equal(group.previous,null);
});

for(const choice of ['open','closed','other-turn'])test(`cached process disclosure survives fresh history only for the same process: ${choice}`,async()=>{
 const {ChatTimelineSync}=syncProjection(),calls=[];
 const host={cached:true,renderSync(page){this.cached=page.cached;}};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},host,rows:[],turns:new Map(),processes:new Map(),files:new Map(),ranges:new Map(),active:()=>true,refreshRunning(){},
  read:async(mode,query)=>{calls.push({mode,...query});return {rows:[{key:'fresh-step',turnId:'turn',role:'activity',order:1}],next:null,previous:null};}});
 const page=(turnId,cursor)=>({index:[{key:'process'}],rows:[{key:'process',kind:'processPage',turnId,order:0}],turns:[{id:turnId,status:'completed',processes:[{key:'process',processCursor:cursor,version:cursor}]}]});
 sync.accept(page('turn','cached-cursor'),{cached:true});
 sync.disclosure('turn',true);
 if(choice==='closed')sync.disclosure('turn',false);
 assert.equal(calls.length,0,'a cached screen must not read with stale cursors');
 await sync.mergeRecent(page(choice==='other-turn'?'different-turn':'turn','fresh-cursor'),'manual');
 await new Promise(setImmediate);
 assert.equal(calls.length,choice==='open'?1:0);
 if(choice==='open'){
  assert.equal(calls[0].key,'fresh-cursor');
  assert.equal(sync.processes.get('process').rows[0].key,'fresh-step');
 }
});

test('native range order updates older rows without crossing the current turn',()=>{
 const {mergeChatSyncRows:merge}=syncProjection();
 const row=(key,order)=>({key,order,role:'user'});
 let rows=merge([],[row('old-start',10),row('old-tail',20)]);
 rows=merge(rows,[row('old-tail',20),row('running-input',22),row('running-answer',23)]);
 rows=merge(rows,[row('old-start',4),row('old-backfill',19),row('old-tail',22)],{older:true,range:true});
 assert.deepEqual(Array.from(rows,row=>row.key),['old-start','old-backfill','old-tail','running-input','running-answer']);
 rows=merge(rows,[row('earlier-unseen',0)],{older:true});
 assert.deepEqual(Array.from(rows,row=>row.key),['earlier-unseen','old-start','old-backfill','old-tail','running-input','running-answer']);
});

test('a recent projection missing usage keeps only verified context and honors unsupported',()=>{
 const {carryChatSyncContext:carry}=syncProjection();
 const first={contextUsage:{usedTokens:500,contextWindow:2000},contextUsageStatus:'available',lastPromptContextUsage:{usedTokens:320}};
 const missing=carry({status:'active'},first);
 assert.equal(missing.contextUsage.cached,true);
 assert.equal(missing.contextUsage.usedTokens,500);
 assert.equal(missing.lastPromptContextUsage.usedTokens,320);
 assert.equal(carry({contextUsage:{usedTokens:0,contextWindow:2000}},missing).contextUsage.usedTokens,0);
 const unsupported=carry({contextUsageStatus:'unsupported'},missing);
 assert.equal(unsupported.contextUsage,null);
 assert.equal(carry({contextUsage:{usedTokens:25,contextWindow:2000}},unsupported).contextUsage.usedTokens,25);
});


test('an authorized first-screen preview only exposes readings and yields to live context',()=>{
 const {ChatTimelineSync}=syncProjection(),previews=[];
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},rows:[],turns:new Map(),
  files:new Map(),processes:new Map(),host:{renderCachedContext:meta=>previews.push(meta),renderSync(){}},refreshRunning(){}});
 sync.accept({rows:[],meta:{loadingHistory:true,contextUsage:null}});
 const contextUsage={usedTokens:20,contextWindow:100};
 sync.accept({rows:[],meta:{connected:true,contextUsage,capabilities:{compact:true},requests:[{id:'saved'}]}},{cached:true});
 assert.deepEqual(Object.keys(previews[0]),['contextUsage']);
 assert.equal(previews[0].contextUsage,contextUsage);
 assert.equal(sync.value.meta.contextUsage,null);
 sync.accept({rows:[],meta:{connected:true,contextUsageStatus:'unavailable'}});
 assert.equal(sync.value.meta.contextUsage.usedTokens,20);
 assert.equal(sync.value.meta.contextUsage.cached,true);
 assert.equal(sync.value.meta.capabilities,undefined);
 sync.accept({rows:[],meta:{connected:true,contextUsage:{usedTokens:35,contextWindow:100}}});
 assert.equal(sync.value.meta.contextUsage.usedTokens,35);
 assert.equal(sync.value.meta.contextUsage.cached,undefined);
 sync.accept({rows:[],meta:{contextUsageStatus:'unsupported'}});
 sync.accept({rows:[],meta:{contextUsage}},{cached:true});
 assert.equal(previews.length,1);
 assert.equal(sync.value.meta.contextUsage,null);
});

test('offline archive process descriptors keep their source position in the flat timeline',()=>{
 const {ChatTimelineSync}=syncProjection();
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{offline:true},rows:[],turns:new Map(),
  files:new Map(),processes:new Map(),host:{renderSync(){}},refreshRunning(){}});
 const turnId='saved';
 sync.accept({rows:[{key:'question',role:'user',order:0,turnId},{key:'answer',role:'assistant',order:2,turnId}],
  turns:[{id:turnId,status:'completed',processes:[{key:'group',processCursor:'offline-group',order:1}]}]});
 assert.deepEqual(Array.from(sync.project(),row=>row.key),['question','process-earlier:group','process-later:group','answer']);
 assert.equal(sync.processes.get('group').cursor,'offline-group');
});

test('offline process can expand from a cached screen without replacing newer live rows',async()=>{
 const {ChatTimelineSync}=syncProjection(),calls=[],group={cursor:'online.process',version:'live',rows:[{key:'current',version:'newer',text:'Live update',order:2}],turnId:'turn'};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{offline:true},host:{cached:true},files:new Map(),turns:new Map([['turn',{status:'completed'}]]),processes:new Map([['process',group]]),active:()=>true,paint(){},
  read:async()=>{calls.push('archive');return {rows:[{key:'earlier',version:'saved',text:'Earlier saved process',order:1},{key:'current',version:'older',text:'Old snapshot',order:2}]};}});
 group.open=true;await sync.fillProcess('process');
 assert.equal(calls.length,1);
 assert.deepEqual(Array.from(group.rows,row=>row.text),['Earlier saved process','Live update']);
});


test('a connecting empty response does not suppress a later local first screen',async()=>{
 const {ChatTimelineSync}=syncProjection();let release;
 const preview=new Promise(resolve=>{release=resolve;});
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{abort:new AbortController(),target:{scope:'s'},rows:[],clearRevision:0,
  initial:{preview,promise:Promise.resolve({page:{index:[],rows:[],meta:{loadingHistory:true},turns:[]}}),valid:()=>true,mayPreview:()=>true,close(){}},
  active:()=>true,accept(page,options){this.rows=page.rows;this.host.cached=!!options?.cached;},host:{active:()=>true},
  mergeRecent:async()=>{},});
 await sync.start();release({index:[{key:'saved'}],rows:[{key:'saved',text:'Saved first screen'}]});
 await new Promise(setImmediate);assert.equal(sync.rows[0]?.text,'Saved first screen');
});

test('a changed process cursor requests a fresh screen instead of leaving a permanent retry button',async()=>{
 const {ChatTimelineSync}=syncProjection(),group={cursor:'process',version:'v1',loadedVersion:'v1',rows:[{key:'old'}],turnId:'turn',next:'removed',open:true};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},host:{},files:new Map(),turns:new Map([['turn',{status:'completed'}]]),processes:new Map([['process',group]]),active:()=>true,paint(){},
  read:async()=>{throw Object.assign(Error('Process changed'),{status:409,code:'sync_cursor_changed'});}});
 await sync.readProcess('process','later');
 assert.equal(sync.needsRefresh,true);assert.equal(group.next,null);assert.equal(group.loadedVersion,null);
 assert.deepEqual(group.rows,[{key:'old'}],'keep previously visible content during refresh');
});

test('returning to a visible chat retries open failed processes without deleting its displayed rows',()=>{
 const {ChatTimelineSync}=syncProjection(),group={cursor:'process',version:'v1',loadedVersion:'v1',rows:[{key:'saved'}],turnId:'turn',error:'later',open:true};
 let reads=0;
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},host:{},processes:new Map([['process',group]]),turns:new Map(),loop:true,readChange(){reads++;}});
 sync.resume();
 assert.equal(sync.needsRefresh,true);assert.equal(group.error,null);assert.equal(group.loadedVersion,null);
 assert.equal(group.rows[0].key,'saved');assert.equal(reads,1);
});

test('late cached preview never replaces a newer live refresh after a pending first response',async()=>{
 const {ChatTimelineSync}=syncProjection();let release;
 const preview=new Promise(resolve=>{release=resolve;});
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{abort:new AbortController(),target:{scope:'s'},rows:[],clearRevision:0,
  initial:{preview,promise:Promise.resolve({page:{index:[],rows:[],meta:{loadingHistory:true}}}),valid:()=>true,mayPreview:()=>true,close(){}},
  active:()=>true,host:{active:()=>true},accept(page){this.rows=page.rows;},mergeRecent:async()=>{}});
 await sync.start();sync.value={meta:{loadingHistory:false}};sync.rows=[{key:'live',text:'Verified live reply'}];
 release({rows:[{key:'saved',text:'Stale cache'}]});await new Promise(setImmediate);
 assert.equal(sync.rows[0].key,'live');
});

test('pending live history retains cached rows and permissions until a complete authoritative page',async()=>{
 const {ChatTimelineSync}=syncProjection(),host={active:()=>true,renderSync(page){this.cached=page.cached;}};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},host,rows:[],turns:new Map(),processes:new Map(),files:new Map(),ranges:new Map(),active:()=>true,
  refreshRunning(){assert.equal(this.host.cached,false);}});
 sync.accept({index:[{key:'saved'}],rows:[{key:'saved',text:'Saved reply'}],hasMore:true,before:'local-cursor'},{cached:true});
 await sync.mergeRecent({index:[],rows:[],meta:{loadingHistory:true}},'manual');
 assert.equal(host.cached,true);assert.equal(sync.rows[0].text,'Saved reply');assert.equal(sync.before,'local-cursor');
 await sync.mergeRecent({index:[],rows:[],meta:{loadingHistory:false}},'live');
 assert.equal(host.cached,false);assert.equal(sync.rows.length,0);
});

test('a late preview respects native visibility independently of connectivity',async()=>{
 const f=syncProjection();let release;
 const preview=new Promise(resolve=>release=resolve),page={rows:[{key:'saved',text:'Saved first screen'}]};
 const sync=Object.assign(Object.create(f.ChatTimelineSync.prototype),{abort:new AbortController(),target:{scope:'s'},rows:[],clearRevision:0,
  initial:{preview,promise:Promise.resolve({page:{index:[],rows:[],meta:{loadingHistory:true}}}),valid:()=>true,mayPreview:()=>true,close(){}},
  active:()=>true,host:{active:()=>true},accept(page){this.rows=page.rows;},mergeRecent:async()=>{}});
 await sync.start();f.window.BridgeChatForeground=false;release(page);await new Promise(setImmediate);
 assert.equal(sync.rows.length,0,'native background may not apply a delayed cache snapshot');
 f.window.BridgeChatForeground=true;f.navigator.onLine=false;assert.equal(sync.previewActive(),true);
 f.document.hidden=true;assert.equal(sync.previewActive(),false);
 f.document.hidden=false;sync.abort.abort();assert.equal(sync.previewActive(),false);
});

test('wide background refreshRunning caps concurrent process reads newest-first while disclosure stays immediate',async()=>{
 const {ChatTimelineSync}=syncProjection(),inflight=new Map();
 const processes=new Map(['old','mid','new','latest'].map(k=>[k,{cursor:k,version:'v1',rows:[],turnId:'t-'+k}]));
 const turns=new Map(['old','mid','new','latest'].map(k=>['t-'+k,{status:'completed'}]));
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{
  abort:new AbortController(),target:{},host:{compact:false},files:new Map(),turns,processes,rows:[],
  active:()=>true,paint(){},
  read:(_mode,query)=>new Promise(resolve=>inflight.set(query.key,()=>resolve({rows:[],next:null,previous:null}))),
 });
 sync.refreshRunning();
 assert.deepEqual([...inflight.keys()],['latest','new'],'at most 2 background process reads start, newest-first');
 // User opening an older process must start immediately without waiting behind the background queue.
 sync.disclosure('t-old',true);
 await Promise.resolve();
 assert.ok(inflight.has('old'),'disclosure starts immediately');
 inflight.get('latest')();inflight.delete('latest');
 await new Promise(setImmediate);
 assert.ok(inflight.has('mid'),'queued background work drains as slots free');
});

test('scheduleProcessPaint coalesces multiple process replies into one animation frame',()=>{
 const frames=[],painted=[];
 const context=vm.createContext({
  queueMicrotask,window:{},document:{hidden:false},navigator:{onLine:true},
  chatTurnStopped:()=>false,
  requestAnimationFrame:cb=>{frames.push(cb);return frames.length;},
  cancelAnimationFrame:()=>{},
 });
 vm.runInContext(fs.readFileSync('web/features/chat/sync-transport.js','utf8'),context);
 vm.runInContext(fs.readFileSync('web/features/chat/timeline-sync.js','utf8'),context);
 const Type=vm.runInContext('ChatTimelineSync',context);
 const sync=Object.assign(Object.create(Type.prototype),{abort:new AbortController(),active:()=>true,paint:opts=>painted.push(opts)});
 sync.scheduleProcessPaint();
 sync.scheduleProcessPaint();
 sync.scheduleProcessPaint();
 assert.equal(frames.length,1);
 assert.equal(painted.length,0);
 frames.shift()();
 assert.equal(painted.length,1);assert.equal(painted[0].process,true);
});

test('non-manual wide auto-disclosure queues through concurrency cap even across refreshRunning while manual click opens immediately',async()=>{
 const {ChatTimelineSync}=syncProjection(),inflight=new Map();
 const processes=new Map(['p1','p2','p3','p4'].map(k=>[k,{cursor:k,version:'v1',rows:[],turnId:'t-'+k}]));
 const turns=new Map(['p1','p2','p3','p4'].map(k=>['t-'+k,{status:'completed'}]));
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{
  abort:new AbortController(),target:{},host:{compact:false},files:new Map(),turns,processes,rows:[],
  active:()=>true,paint(){},
  read:(_mode,query)=>new Promise(resolve=>inflight.set(query.key,()=>resolve({rows:[],next:null,previous:null}))),
 });
 for(const k of ['p1','p2','p3','p4'])sync.disclosure('t-'+k,true,{manual:false});
 sync.refreshRunning();
 assert.equal(inflight.size,2,'auto-disclosure and refreshRunning obey background concurrency cap of 2');
 sync.disclosure('t-p4',true,{manual:true});
 assert.ok(inflight.has('p4'),'manual disclosure bypasses queue immediately');
});

test('accept with wide auto-disclosure inside paint caps concurrent process reads at 2',async()=>{
 const {ChatTimelineSync}=syncProjection(),inflight=new Map();
 let maxInflight=0;
 const turns=['t1','t2','t3','t4'].map(id=>({
  id,status:'completed',
  processes:[{key:'row-'+id,processCursor:'cur-'+id,version:'v1'}],
 }));
 const pageRows=turns.map((turn,i)=>({
  key:'row-'+turn.id,id:'row-'+turn.id,role:'activity',kind:'processPage',turnId:turn.id,order:i,version:'v1',
 }));
 let sync;
 sync=Object.assign(Object.create(ChatTimelineSync.prototype),{
  abort:new AbortController(),target:{},host:{compact:false,renderSync(){
   for(const turn of turns)sync.disclosure(turn.id,true,{manual:false});
  }},files:new Map(),turns:new Map(),processes:new Map(),rows:[],
  active:()=>true,
  read:(_mode,query)=>new Promise(resolve=>{
   inflight.set(query.key,()=>resolve({rows:[],next:null,previous:null}));
   maxInflight=Math.max(maxInflight,inflight.size);
  }),
 });
 sync.accept({index:pageRows,rows:pageRows,turns,hasMore:false});
 assert.equal(maxInflight,2,'accept paint auto-disclosure + refreshRunning + fill loop never exceed concurrency cap 2');
});

test('scheduleProcessPaint defers while host.scrolling is true and flushes once scrolling settles',()=>{
 const frames=[],painted=[];
 const context=vm.createContext({
  queueMicrotask,window:{},document:{hidden:false},navigator:{onLine:true},
  chatTurnStopped:()=>false,
  requestAnimationFrame:cb=>{frames.push(cb);return frames.length;},
  cancelAnimationFrame:()=>{},
 });
 vm.runInContext(fs.readFileSync('web/features/chat/sync-transport.js','utf8'),context);
 vm.runInContext(fs.readFileSync('web/features/chat/timeline-sync.js','utf8'),context);
 const Type=vm.runInContext('ChatTimelineSync',context);
 const host={scrolling:true};
 const sync=Object.assign(Object.create(Type.prototype),{abort:new AbortController(),host,active:()=>true,paint:opts=>painted.push(opts)});
 sync.scheduleProcessPaint();
 sync.scheduleProcessPaint({immediate:true});
 assert.equal(frames.length,0,'must not paint or queue rAF while user is actively scrolling');
 assert.equal(sync.processPaintDeferred,true);
 sync.flushDeferredProcessPaint();
 assert.equal(frames.length,0,'must remain deferred while host.scrolling is still true');
 host.scrolling=false;
 sync.flushDeferredProcessPaint();
 assert.equal(frames.length,1);
 frames.shift()();
 assert.equal(painted.length,1);assert.equal(painted[0].process,true);
 assert.equal(sync.processPaintDeferred,false);
});

test('paint after initial render defers live updates while host.scrolling is true and preserves process:false on flush',()=>{
 const frames=[],painted=[];
 const context=vm.createContext({
  queueMicrotask,window:{},document:{hidden:false},navigator:{onLine:true},
  chatTurnStopped:()=>false,
  requestAnimationFrame:cb=>{frames.push(cb);return frames.length;},
  cancelAnimationFrame:()=>{},
 });
 vm.runInContext(fs.readFileSync('web/features/chat/sync-transport.js','utf8'),context);
 vm.runInContext(fs.readFileSync('web/features/chat/timeline-sync.js','utf8'),context);
 const Type=vm.runInContext('ChatTimelineSync',context);
 const host={scrolling:false,renderSync:opts=>painted.push(opts)};
 const sync=Object.assign(Object.create(Type.prototype),{
  abort:new AbortController(),host,rows:[],turns:new Map(),processes:new Map(),files:new Map(),ranges:new Map(),
  active:()=>true,
 });
 sync.paint({cached:false,history:false});
 assert.equal(painted.length,1);assert.equal(sync.hasPainted,true);
 host.scrolling=true;
 sync.paint({cached:false,history:false,process:false});
 sync.scheduleProcessPaint();
 assert.equal(painted.length,1,'live paint after initial screen defers while scrolling');
 assert.equal(sync.processPaintDeferred,true);
 host.scrolling=false;
 sync.flushDeferredProcessPaint();
 assert.equal(painted.length,2);
 assert.equal(painted[1].process,false,'deferred full paint retains process:false instead of downgrading to process:true');
 assert.equal(sync.processPaintDeferred,false);
});
