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
 const context=vm.createContext({queueMicrotask,AbortController,window:{},document:{hidden:false},navigator:{onLine:true},timelineText:text=>text,chatTurnStopped:status=>['interrupted','failed'].includes(status)});
 vm.runInContext(fs.readFileSync('web/features/chat/sync-transport.js','utf8'),context);
 vm.runInContext(fs.readFileSync('web/features/chat/timeline-sync.js','utf8'),context);
 return vm.runInContext('({mergeChatSyncRows,carryChatSyncContext,ChatTimelineSync,window,document,navigator})',context);
}

test('a newer folded summary can end a wait before an already open page catches up',()=>{
 const {ChatTimelineSync}=syncProjection();
 const sleep={durationMs:90000,startedAt:1798000000000,running:true};
 const row={key:'g',kind:'processPage',turnId:'turn',sleep};
 const step={key:'s',turnId:'turn',kind:'sleep',sleep,text:'details'};
 const group={loadedVersion:'1',version:'2',rows:[step]};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{host:{},turns:new Map(),rows:[row],processes:new Map([['g',group]])});
 assert.equal(sync.project()[1].sleep.running,true);
 delete row.sleep;
 assert.equal(sync.project()[1].sleep.running,false);
 assert.equal(sync.project()[1].text,'details');
 assert.equal(step.sleep.running,true);
});

test('a manual receipt check needs an actual fresh authorized head',async()=>{
 const {ChatTimelineSync}=syncProjection();
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{
  watching:()=>true,host:{},value:{meta:{connected:true}},readChange:async()=>{}
 });
 assert.equal(await sync.recheckRequests(),false);
 sync.readChange=async()=>{sync.value={meta:{loadingHistory:true}};};
 assert.equal(await sync.recheckRequests(),false);
 sync.readChange=async()=>{sync.value={meta:{connected:true}};};
 assert.equal(await sync.recheckRequests(),true);
 sync.needsRefill=true;
 assert.equal(await sync.recheckRequests(),false);
});

test('only background checks inside a loaded process hide the earlier pager',()=>{
 const {ChatTimelineSync}=syncProjection();
 const row={key:'g',kind:'processPage',turnId:'turn'};
 const group={open:true,loading:{},previous:'first',rows:[{key:'first'},{key:'last'}]};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{host:{},turns:new Map(),rows:[row],processes:new Map([['g',group]])});
 const pager=()=>sync.project()[0];
 assert.ok(pager().pageVisible&&pager().pageLoading);
 group.previous='last';
 assert.equal(pager().pageVisible,false);
 group.loading=null;
 assert.ok(pager().pageVisible&&!pager().pageLoading);
 group.error='earlier';
 assert.ok(pager().pageVisible&&pager().pageError);
});

test('a recovered original input precedes its running process before and after hydration',()=>{
 const {ChatTimelineSync}=syncProjection(),frames=[];
 const host={renderSync(page){this.cached=page.cached;frames.push(page.rows.map(row=>row.key));}};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},host,rows:[],turns:new Map(),processes:new Map(),files:new Map(),ranges:new Map(),refreshRunning(){}});
 const question={key:'question',role:'user',originalQuestion:true,turnId:'running',order:20,text:'Original input'};
 const step={key:'step',role:'assistant',phase:'commentary',turnId:'running',order:1,text:'Working'};
 sync.accept({recordPage:1,index:[question,step],rows:[question,step],turns:[{id:'running',status:'inProgress'}]},{cached:true});
 assert.deepEqual(Array.from(sync.rows,row=>row.key),['question','step']);
 sync.accept({rows:[step,{...step,key:'next-step',order:2}]});
 assert.deepEqual(Array.from(sync.rows,row=>row.key),['question','step','next-step']);
 sync.accept({rows:[{...question,order:0},step,{...step,key:'next-step',order:2}]});
 assert(frames.every(rows=>rows[0]==='question'),'no intermediate paint may place the original input at the bottom');
});

test('ordering never promotes steering or approval replies as original inputs',()=>{
 const {mergeChatSyncRows:merge}=syncProjection();
 const rows=[{key:'process',turnId:'turn',role:'activity'},
  {key:'steer',turnId:'turn',role:'user',originalQuestion:false},
  {key:'approval',turnId:'turn',role:'user',originalQuestion:true,interaction:'response'}];
 assert.deepEqual(Array.from(merge([],rows),row=>row.key),rows.map(row=>row.key));
});

function bodyReads(){
 const {ChatTimelineSync,window}=syncProjection(),calls=[];
 window.BridgeChatSync.read=(_target,mode,params,source,active,signal)=>new Promise((resolve,reject)=>calls.push({mode,params,source,active,signal,resolve,reject}));
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},clearRevision:0,bodyReads:new Map(),rows:[],processes:new Map(),active:()=>true});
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
test('a late body response cannot trigger another recent refresh after the row advanced',async()=>{
 const {sync,calls}=bodyReads(),query={key:'reply',version:'v1',offset:0};
 let refreshes=0;
 sync.rows=[query];sync.resume=()=>refreshes++;
 const first=sync.read('body',query),next=sync.read('body',{...query,offset:5});
 sync.rows=[{...query,version:'v2'}];
 calls[0].resolve({...query,version:'v2',text:'new',next:null});
 calls[1].reject(Object.assign(Error('replaced'),{code:'sync_cursor_changed'}));
 const results=await Promise.allSettled([first,next]);
 assert.deepEqual(results.map(result=>result.reason.code),['sync_cursor_changed','sync_cursor_changed']);
 assert.equal(refreshes,0);
});
test('a newer body shared by copy and display requests only one silent catch-up',async()=>{
 const {sync,calls}=bodyReads(),query={key:'reply',version:'v1',offset:0};
 let refreshes=0;
 sync.rows=[query];sync.loop=true;sync.resume=()=>refreshes++;
 const reads=[sync.read('body',query),sync.read('body',query)];
 calls[0].resolve({...query,version:'v2',text:'new',next:null});
 const results=await Promise.allSettled(reads);
 assert.equal(refreshes,1);assert.equal(calls.length,1);
 assert.ok(results.every(result=>result.reason.refreshing&&result.reason.code==='sync_cursor_changed'));
});
test('a cursor change refreshes an open process but cannot resurrect a deleted reply',async()=>{
 const {sync,calls}=bodyReads(),query={key:'step',version:'v1',offset:0};
 let refreshes=0;
 sync.processes.set('group',{rows:[query]});sync.resume=()=>refreshes++;
 const step=sync.read('body',query),deleted=sync.read('body',{...query,key:'gone'});
 for(const call of calls)call.reject(Object.assign(Error('removed'),{code:'sync_cursor_changed'}));
 const results=await Promise.allSettled([step,deleted]);
 assert.equal(refreshes,1);
 assert.ok(results.every(result=>result.reason.code==='sync_cursor_changed'&&!result.reason.refreshing));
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

test('a folded process stays idle until reopened, including across live updates',async()=>{
 const {ChatTimelineSync}=syncProjection(),calls=[];
 const group={cursor:'process',version:'v1',rows:[],turnId:'turn'};
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},host:{},rows:[],processes:new Map([['process',group]]),
  turns:new Map([['turn',{status:'inProgress'}]]),active:()=>true,readProcess:async key=>{calls.push(key);group.loadedVersion=group.version;}});
 sync.disclosure('turn',false);sync.refreshRunning();
 group.version='v2';sync.refreshRunning();assert.deepEqual(calls,[]);
 sync.disclosure('turn',true);await new Promise(setImmediate);
 assert.deepEqual(calls,['process']);assert.equal(group.loadedVersion,'v2');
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
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},host:{},active:()=>true,processes:new Map([['process',group]]),turns:new Map(),loop:true,readChange(){reads++;}});
 sync.resume();
 assert.equal(sync.needsRefresh,true);assert.equal(group.error,null);assert.equal(group.loadedVersion,null);
 assert.equal(group.rows[0].key,'saved');assert.equal(reads,1);
});

test('only a current recovered subscription can skip the immediate extra chat read',()=>{
 const {ChatTimelineSync}=syncProjection();
 for(const mode of ['current','older','legacy','refresh','retry','cached','deferred','loading']){
  let reads=0,restores=0;
  const group={open:true,error:mode==='retry'?'retry':null};
  const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{
   loop:true,enabled:true,host:{cached:mode==='cached'},value:{updateCursor:'now',meta:{loadingHistory:mode==='loading'}},
   needsRefresh:mode==='refresh',deferred:mode==='deferred',processes:new Map([['open',group]]),
   restoreProcesses(){restores++;},readChange(){reads++;}
  });
  sync.resume(mode==='legacy'?undefined:mode==='older'?'old':'now');
  assert.equal(restores,1);assert.equal(reads,mode==='current'?0:1,mode);
  assert.equal(!!sync.needsRefresh,mode!=='current',mode);
 }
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

test('a foreground head suppresses only the exact confirmed first revision, never a write or approval',async()=>{
 const {ChatTimelineSync}=syncProjection(),pages=[];
 let ready;
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{
   host:{},enabled:true,watching:()=>true,recoverConnection:async()=>true,
   starting:new Promise(resolve=>ready=resolve),ranges:new Map(),
   read:async()=>({meta:{requests:['approve']}}),mergeRecent:page=>pages.push(page)
 });
 const first=sync.readChange({cursor:'stream.1'});
 sync.value={updateCursor:'stream.1',meta:{requests:[]}};
 ready();await first;assert.equal(pages.length,0);
 await sync.readChange({cursor:'stream.2'});
 assert.deepEqual(pages[0].meta.requests,['approve']);
 await sync.afterWrite();assert.equal(pages.length,2);
 await sync.readChange({cursor:'reconnected.1'});assert.equal(pages.length,3);
 sync.value.meta.loadingHistory=true;
 await sync.readChange({cursor:'stream.1'});assert.equal(pages.length,4);
 await sync.readChange();assert.equal(pages.length,5);
});

test('a confirmed answer supersedes a slow head without waiting for the older read or replaying a write',async()=>{
 for(const ignoresAbort of [false,true]){
  const {sync}=processScreen(),seen=[],calls=[];let finish;
  sync.enabled=true;sync.recoverConnection=async()=>true;
  sync.mergeRecent=async page=>seen.push(page.meta.requests.length);
  sync.read=async(mode,params,source,signal)=>{
   calls.push({mode,source,signal});
   if(calls.length===1)return new Promise((resolve,reject)=>{
    finish=()=>resolve({meta:{requests:['answered']}});
    if(!ignoresAbort)signal?.addEventListener('abort',()=>reject(signal.reason));
   });
   return {meta:{requests:[]}};
  };
  const old=sync.readChange();
  await sync.afterWrite();await new Promise(setImmediate);
  assert.deepEqual(seen,[0]);assert.equal(calls[0].signal.aborted,true);
  finish();await old;
  assert.deepEqual(seen,[0]);assert.deepEqual(calls.map(x=>[x.mode,x.source]),[['recent','live'],['recent','live']]);
  assert.equal(calls[1].signal.aborted,false);sync.dispose();
 }
});

test('a slow older range cannot delay either edge of an approval or replace a newer page',async()=>{
 const {ChatTimelineSync}=syncProjection(),requests=[],states=[];
 let release,checks=0;
 const older=new Promise(resolve=>{release=resolve;});
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{
   host:{},enabled:true,watching:()=>true,recoverConnection:async()=>true,
   ranges:new Map([['a',{start:'a',end:'b'}]]),
   async read(mode){requests.push(mode);return mode==='range'?(++checks===1?older:{revision:'fresh'}):{requests:states.length?[]:['approval']};},
   mergeRecent(page){states.push(page.requests);this.recent=[];},
   accept(page){states.push(page.revision);}
 });
 const first=sync.readChange();
 await new Promise(setImmediate);
 const second=sync.readChange();
 await new Promise(setImmediate);
 assert.deepEqual(states,[['approval'],[]]);assert.equal(checks,1);
 release({revision:'stale'});
 await Promise.all([first,second]);
 await new Promise(setImmediate);
 assert.deepEqual(states,[['approval'],[],'fresh']);
 assert.deepEqual(requests,['recent','range','recent','range']);
});

test('process pages paint together without delaying or replaying a request update',async()=>{
 const {ChatTimelineSync,window}=syncProjection(),frames=[],renders=[];
 window.requestAnimationFrame=callback=>frames.push(callback);
 let active=true;
 const groups=new Map(['one','two','three'].map(key=>[key,{cursor:key,turnId:'turn',rows:[],version:'1'}]));
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{target:{},files:new Map(),turns:new Map(),processes:groups,
  active:()=>active,read:async(_mode,{key})=>({rows:[{key}]}),project:()=>[...groups.values()].flatMap(group=>group.rows),
  host:{renderSync:page=>renders.push([page.process,page.rows.length])}});
 await Promise.all(['one','two'].map(key=>sync.readProcess(key,'recent')));
 assert.equal(frames.length,1);assert.equal(renders.length,0);
 frames.shift()();assert.deepEqual(renders,[[true,2]]);
 await sync.readProcess('three','recent');
 sync.paint({history:false});assert.deepEqual(renders.at(-1),[undefined,3]);
 frames.shift()();assert.equal(renders.length,2);
 await sync.readProcess('two','recent');active=false;
 frames.shift()();assert.equal(renders.length,2);
});

test('outer reading anchors skip rows clipped by a short scrolled process window',()=>{
 const context=vm.createContext({window:{},document:{}});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
 const viewport={getBoundingClientRect:()=>({top:90,bottom:580})};
 const group=(top,bottom)=>({__body:{getBoundingClientRect:()=>({top,bottom})}});
 const row=(key,top,bottom,owner)=>({dataset:{key},__chatProcessGroup:owner,getBoundingClientRect:()=>({top,bottom})});
 const offscreen=group(-100,30),partial=group(105,260);
 const rows=[row('hidden-below',90,130,offscreen),row('hidden-above',65,103,partial),row('visible',105,125,partial),row('answer',291,352)];
 const container={__chatGroups:new Map(),querySelectorAll:()=>rows};
 const anchor=context.captureChatScrollAnchor(viewport,container);
 assert.equal(anchor.key,'visible');assert.equal(anchor.offset,15);
});

test('a step under the pinned clock cannot drag the visible reply away during backfill',()=>{
 const context=vm.createContext({window:{},document:{}});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
 const viewport={scrollTop:620,getBoundingClientRect:()=>({top:90,bottom:580})};
 const clock={getBoundingClientRect:()=>({top:98,bottom:132})};
 const row=(key,top,bottom)=>({dataset:{key},getBoundingClientRect:()=>({top,bottom})});
 const steps=[row('prior-process',86,108),row('reading',145,192)];
 const container={__chatGroups:new Map(),querySelector:()=>clock,querySelectorAll:()=>steps};
 const anchor=context.captureChatScrollAnchor(viewport,container);
 const next={...steps[1],getBoundingClientRect:()=>({top:565,bottom:612})};
 context.restoreChatScrollAnchor(viewport,anchor.key==='reading'?next:steps[0],anchor);
 assert.equal(viewport.scrollTop,1040);
});

test('wide background groups share two slots, manual disclosure bypasses the queue and closed groups stay closed',async()=>{
 const {ChatTimelineSync}=syncProjection(),pending=[],started=[];
 const groups=new Map(Array.from({length:32},(_,i)=>[i,{version:1,turnId:i}]));
 const sync=Object.assign(Object.create(ChatTimelineSync.prototype),{host:{compact:false},active:()=>true,processes:groups,turns:new Map(),
   fillProcess:async key=>started.push(key),readProcess:key=>new Promise(done=>{started.push(key);pending.push(done);})});
 sync.refreshRunning();
 assert.deepEqual(started,[0,1]);
 sync.disclosure(2,true,false);sync.disclosure(3,false);sync.disclosure(4,true);
 assert.deepEqual(started,[0,1,4]);
 pending.shift()();await new Promise(setImmediate);
 assert.deepEqual(started,[0,1,4,2,5]);
 sync.clearWindow=ChatTimelineSync.prototype.clearWindow;
 Object.assign(sync,{files:new Map(),ranges:new Map()});sync.clearWindow();
 for(const done of pending)done();await new Promise(setImmediate);
 assert.equal(started.length,5);
});

function processScreen(){
 const {ChatTimelineSync,window,document}=syncProjection(),viewport=new EventTarget(),frames=[],renders=[];
 for(const target of [window,document]){
  const events=new EventTarget();
  for(const name of ['addEventListener','removeEventListener','dispatchEvent'])target[name]=events[name].bind(events);
 }
 viewport.clientWidth=320;
 window.requestAnimationFrame=fn=>frames.push(fn);
 const host={abort:new AbortController(),active:()=>true,viewport,renderSync(page){renders.push(page);if(page.cached!==undefined)this.cached=page.cached;}};
 const sync=new ChatTimelineSync({host,target:{}});
 const fire=(target,type,fields)=>target.dispatchEvent(Object.assign(new Event(type),fields));
 return {sync,host,viewport,window,document,renders,fire,flush:()=>frames.splice(0).forEach(callback=>callback())};
}

test('Codex revert replaces the tail and rejects outstanding pages from the prior rollout',async()=>{
 const {sync,window,renders}=processScreen();
 const page=(historyGeneration,keys)=>{
   const rows=keys.map(key=>({key,turnId:key,role:'user',text:key}));
   return {rows,index:rows,meta:{historyGeneration},sourceVersion:keys.at(-1)};
 };
 await sync.mergeRecent(page('first',['prefix','removed']),'manual');
 sync.accept(page('first',['older']),{history:true});
 await sync.mergeRecent(page('first',['removed','answer']),'live');
 assert.deepEqual(Array.from(sync.rows,row=>row.key),['older','prefix','removed','answer']);
 let release;
 window.BridgeChatSync.read=()=>new Promise(resolve=>{release=resolve;});
 const pending=sync.readOlder('prefix',10);
 sync.deferred=page('first',['removed']);
 await sync.mergeRecent(page('second',['prefix','replacement']),'live');
 assert.equal(renders.at(-1).reset,true);
 release(page('first',['discarded']));
 await pending;
 sync.latest();
 assert.deepEqual(Array.from(sync.rows,row=>row.key),['prefix','replacement']);
 await sync.mergeRecent(page('third',[]),'live');
 assert.equal(sync.rows.length,0);
});

test('only an explicit expansion survives cached hydration with priority and a new live cursor',async()=>{
 const {sync}=processScreen(),started=[];
 const turns=['a','b','c','d'].map(id=>({id,status:'completed',processes:[{key:id,processCursor:'live-'+id,version:2}]}));
 const rows=turns.map(({id})=>({key:id,turnId:id,kind:'processPage',role:'activity'}));
 sync.accept({index:rows,rows,turns},{cached:true});
 for(const {id} of turns)sync.disclosure(id,true,id==='d');
 await new Promise(setImmediate);
 sync.read=(_mode,query)=>new Promise(()=>started.push(query.key));
 await sync.mergeRecent({index:rows,rows,turns},'manual');
 assert.deepEqual(started,['live-a','live-b','live-d']);
 assert.equal(sync.processes.get('d').manualOpen,true);
 assert.ok(!sync.processes.get('c').manualOpen);
 sync.dispose();
});

test('a hidden process queue and a suspended frame resume once, and never after disposal',async()=>{
 const {sync,document,fire,flush,renders}=processScreen(),started=[];
 sync.fillProcess=async key=>{started.push(key);sync.processes.get(key).loadedVersion=1;};
 sync.paintProcess();
 document.hidden=true;fire(document,'visibilitychange');
 const group={turnId:'t',version:1,cursor:'p',open:true};
 sync.processes.set('p',group);sync.queueProcess('p',group);
 flush();assert.deepEqual(started,[]);assert.equal(renders.length,0);
 document.hidden=false;fire(document,'visibilitychange');flush();
 assert.deepEqual(started,['p']);assert.equal(renders.length,1);
 sync.paintProcess();sync.dispose();fire(document,'visibilitychange');flush();
 assert.equal(renders.length,1);
});

test('only a primary scrollbar drag holds process paints and a normal page always wins',()=>{
 const {sync,window,viewport,fire,flush,renders}=processScreen();
 const start=button=>fire(viewport,'pointerdown',{button,offsetX:323});
 start(2);sync.paintProcess();flush();assert.equal(renders.length,1);
 start(0);sync.paintProcess();flush();assert.equal(renders.length,1);
 fire(window,'pointermove',{buttons:0});flush();assert.equal(renders.length,2);
 start(0);sync.paintProcess();fire(window,'blur');flush();assert.equal(renders.length,3);
 start(0);sync.paintProcess();sync.paint({history:true});fire(window,'pointerup');flush();
 assert.equal(renders.length,4);assert.equal(renders.at(-1).history,true);
 sync.dispose();
});

test('an unfinished matching body preserves a reading position only until scroll, edit or completion',()=>{
 const ctx=vm.createContext({window:{},document:{},requestAnimationFrame:callback=>callback()});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),ctx);
 vm.runInContext(source,ctx);
 const viewport={clientHeight:500,scrollTop:0,getBoundingClientRect:()=>({top:0,bottom:500})};
 const runs=[],row={version:'v1',truncated:true},node={dataset:{key:'reply'},__chatMessage:row,__replyDisplay:{},
  querySelectorAll:()=>runs,getBoundingClientRect:()=>({top:-viewport.scrollTop,bottom:20000-viewport.scrollTop,height:20000})};
 const view=Object.assign(vm.runInContext('Object.create(ChatTimeline.prototype)',ctx),{
  abort:new AbortController(),viewport,container:{children:[node]},findNode:()=>node});
 const anchor={key:'reply',version:'v1',offset:-9000,run:1,runOffset:-5};
 view.restore(anchor);assert.equal(view.capture(),anchor);assert.equal(viewport.scrollTop,0);
 viewport.scrollTop=100;assert.equal(view.capture().run,undefined);
 view.restore(anchor);row.version='v2';view.restore(anchor);assert.equal(view.pendingRun,null);
 row.version='v1';node.__replyDisplay.complete=true;view.restore(anchor);assert.equal(view.pendingRun,null);
 runs.push(...[0,7000].map(top=>({getBoundingClientRect:()=>({top:top-viewport.scrollTop,bottom:top+7000-viewport.scrollTop})})));
 view.restore(anchor);assert.equal(viewport.scrollTop,7005);assert.equal(view.capture().run,1);
});

function livePage(n,meta={},status='inProgress'){
 const row={key:'reply',turnId:'t',role:'assistant',turnStatus:status,version:String(n)};
 return {version:'v'+n,sourceVersion:'s'+n,rows:[{...row,text:'part '+n}],index:[row],turns:[{id:'t',status}],
   meta:{sequence:n,requests:[],...meta}};
}

test('assistant output paints once per frame together with tools and reads the current scroll position',async()=>{
 const {sync,renders,host,flush}=processScreen();
 await sync.mergeRecent(livePage(1),'manual');
 for(let n=2;n<=25;n++)await sync.mergeRecent(livePage(n),'live');
 sync.paintProcess();
 assert.equal(renders.length,1);
 let following;host.following=false;
 const paint=host.renderSync.bind(host);
 host.renderSync=page=>{following=host.following;paint(page);};
 flush();assert.equal(following,false);
 assert.equal(renders.length,2);assert.equal(renders.at(-1).rows[0].text,'part 25');
 assert.equal(renders.at(-1).value.meta.sequence,25);assert.ok(!renders.at(-1).process);
 await sync.mergeRecent(livePage(26),'live');sync.dispose();flush();assert.equal(renders.length,2);
});

test('approvals, permission changes, completion and writes overtake streaming text during a drag',async()=>{
 for(const type of ['approval','access','completed','write']){
  const {sync,renders,window,viewport,fire,flush}=processScreen();
  await sync.mergeRecent(livePage(1),'manual');
  fire(viewport,'pointerdown',{button:0,offsetX:320});
  await sync.mergeRecent(livePage(2),'live');flush();assert.equal(renders.length,1);
  if(type==='write')sync.writeRevision=1;
  const meta=type==='approval'?{requests:[{id:'approval'}]}:type==='access'?{access:{canSend:false}}:{};
  await sync.mergeRecent(livePage(3,meta,type==='completed'?'completed':'inProgress'),'live');
  assert.equal(renders.length,2,type);assert.equal(renders.at(-1).rows[0].text,'part 3');
  fire(window,'pointerup');flush();assert.equal(renders.length,2,type);
  sync.dispose();
 }
});

async function retainedHistory(){
 const ui=processScreen(),{sync,host,window}=ui,requests=[],timers=new Map();
 let now=0,id=0,latest;
 window.performance={now:()=>now};
 window.setTimeout=(call,ms)=>{timers.set(++id,{call,at:now+ms});return id;};
 window.clearTimeout=token=>timers.delete(token);
 const tick=async ms=>{
  now+=ms;
  for(const [token,job] of timers)if(job.at<=now){timers.delete(token);job.call();}
  await new Promise(setImmediate);
 };
 const old={key:'old',turnId:'old-turn',role:'assistant',turnStatus:'completed',version:'a',text:'history'};
 const question={key:'q',turnId:'t',role:'user',turnStatus:'inProgress',version:'q1',text:'current'};
 const page=(n,status='inProgress')=>{
  const value=livePage(n,{},status);
  value.rows.unshift({...question,turnStatus:status});
  return {...value,index:value.rows,before:'q',hasMore:true,range:{start:'q',end:'reply'}};
 };
 const original=page(1);original.rows.unshift(old);original.range.start='old';
 host.following=true;sync.enabled=true;
 await sync.mergeRecent(original,'manual');
 sync.read=async mode=>{
  requests.push(mode);
  return mode==='recent'?latest:{rows:[{...old,version:'b',text:'repaired history'}]};
 };
 const change=async (n,adjust=value=>value)=>{
  latest=adjust(page(n));await sync.readChange();await new Promise(setImmediate);
 };
 return {...ui,timers,requests,change,tick,page};
}

test('shrinking to a running turn queues one bounded history check without delaying the latest text',async()=>{
 const {sync,requests,change,tick,timers}=await retainedHistory();
 await change(2);
 assert.deepEqual(requests,['recent']);assert.equal(sync.rows.at(-1).text,'part 2');assert.equal(sync.hasMore,true);
 for(let n=3;n<12;n++){await tick(500);await change(n);assert.equal(timers.size,1);}
 assert.equal(requests.includes('range'),false);
 await tick(500);
 assert.equal(requests.filter(m=>m==='range').length,1);
 assert.equal(sync.rows[0].text,'repaired history');assert.equal(sync.rows.at(-1).text,'part 11');
 await tick(10000);assert.equal(timers.size,0);assert.equal(requests.at(-1),'range');
 sync.dispose();
});

test('a layout clamp while reopening a following viewport does not flush the history queue',async()=>{
 const {sync,host,requests,change,fire,viewport,flush}=await retainedHistory();
 await change(2);
 host.atBottom=()=>false;fire(viewport,'scroll');host.atBottom=()=>true;flush();
 assert.deepEqual(requests,['recent']);sync.dispose();
});

test('a history range started before a write cannot overwrite its result',async()=>{
 const {sync,change}=await retainedHistory();await change(2);
 let release;
 sync.read=()=>new Promise(resolve=>release=resolve);
 const old=sync.reconcile();
 sync.writeRevision=1;
 release({rows:[{key:'old',text:'late response',turnId:'old-turn'}]});
 await old;assert.equal(sync.rows[0].text,'history');sync.dispose();
});

test('scrolling back, completion, edits and writes flush a deferred history check immediately',async()=>{
 for(const reason of ['scroll','complete','delete','reset','edit','approval','write','reconnect','no-progress']){
  const {sync,requests,change,tick,timers,host,fire,viewport,flush,page}=await retainedHistory();
  await change(2);assert.equal(requests.includes('range'),false,reason);
  if(reason==='scroll'){host.following=false;fire(viewport,'scroll');flush();}
  else if(reason==='write')await sync.afterWrite();
  else if(reason==='reconnect'){sync.loop=true;sync.value.updateCursor='a.1';sync.resume('a.1');}
  else await change(3,next=>{
   if(reason==='complete')return page(3,'completed');
   if(reason==='delete')next.deleted=['deleted-key'];
   if(reason==='reset')next.reset=true;
   if(reason==='edit')next.index[0].version='q2';
   if(reason==='approval')next.meta.requests=['approve'];
   if(reason==='no-progress')return page(2);
   return next;
  });
  await new Promise(setImmediate);
  assert.equal(requests.filter(m=>m==='range').length,1,reason);
  assert.equal(timers.size,0,reason);await tick(10000);
  assert.equal(requests.filter(m=>m==='range').length,1,reason);sync.dispose();
 }
});

test('queued checks never borrow a new authorization, a cleared cache or a hidden reader',async()=>{
 for(const reason of ['dispose','clear','revoked','hidden']){
  const {sync,requests,change,tick,document}=await retainedHistory();
  await change(2);
  if(reason==='dispose')sync.dispose();
  if(reason==='clear')sync.invalidate(['old-turn']);
  if(reason==='revoked')sync.target.authorized=()=>false;
  if(reason==='hidden')document.hidden=true;
  await tick(10000);
  assert.deepEqual(requests,['recent'],reason);sync.dispose();
 }
});

test('the latest running process is read before automatic backfill even on wide layouts',async()=>{
 const {sync,host}=processScreen(),calls=[];let release;
 host.compact=false;
 const turns=['older','current'].map((id,i)=>({id,status:i?'active':'completed',processes:[{key:id,version:'v1',processCursor:id}]}));
 const rows=turns.map(({id})=>({key:id,turnId:id,kind:'processPage',role:'activity'}));
 sync.read=async(mode,params)=>{calls.push(params.key);if(params.key==='current')await new Promise(resolve=>{release=resolve;});return {rows:[]};};
 sync.accept({turns,rows,index:rows});
 assert.deepEqual(calls,['current']);release();await new Promise(setImmediate);
 assert.deepEqual(calls,['current','older']);sync.dispose();
});

test('automatic backfill batches older live steps without widening the first screen or losing capped rows',async()=>{
 for(const cap of [80,13]){
  const {sync}=processScreen(),calls=[],rows=Array.from({length:93},(_,order)=>({key:String(order),order}));
  const group={turnId:'turn',cursor:'group',version:'v1',rows:[]};
  sync.turns.set('turn',{status:'inProgress'});sync.processes.set('group',group);
  sync.read=async(_,query,source)=>{
   calls.push([source,query.after,query.limit]);
   const end=Number(query.before??rows.length),start=Math.max(0,end-Math.min(query.limit??20,cap));
   return {rows:rows.slice(start,end),previous:start?String(start):null,next:null};
  };
  sync.refreshRunning();await new Promise(setImmediate);
  assert.deepEqual(calls[0],['live','latest',undefined]);
  assert.deepEqual(calls.slice(1),Array(cap===80?1:7).fill(['live',undefined,80]));
  assert.deepEqual(Array.from(group.rows,r=>r.key),rows.map(r=>r.key));
  sync.dispose();
 }
});
test('a returned process remains visible while its fresh page loads and cannot cross a version change',async()=>{
 for(const change of [false,true]){
  const {sync,host,renders}=processScreen(),step={key:'step',text:'last output',role:'assistant',phase:'commentary',turnId:'turn'};
  const marker={key:'group',turnId:'turn',kind:'processPage',role:'activity',version:'base'};
  const page=version=>({index:[{...marker,version}],rows:[{...marker,version}],
    turns:[{id:'turn',status:'inProgress',processes:[{key:'group',processCursor:'group',version}]}]});
  let release;
  sync.read=async()=>new Promise(resolve=>{release=resolve;});
  sync.accept({...page('base'),previewProcesses:new Map([['group',[step]]])},{cached:true});
  assert.ok(host.cached&&renders.at(-1).rows.some(row=>row.text==='last output'));
  await sync.mergeRecent(page(change?'new':'base'),'manual');
  assert.equal(renders.at(-1).rows.some(row=>row.text==='last output'),!change);
  release({rows:[{...step,text:'fresh'}]});await new Promise(setImmediate);
  assert.equal(sync.processes.get('group').rows[0].text,'fresh');sync.dispose();
 }
});
test('hidden process and reasoning rows stay idle until either category is visible',async()=>{
 const {sync,document,fire}=processScreen(),calls=[];
 document.documentElement={dataset:{showProcess:'false',showReasoning:'false'}};
 const group={turnId:'turn',cursor:'group',version:'v1',rows:[]};
 sync.turns.set('turn',{status:'inProgress'});sync.processes.set('group',group);
 sync.read=async(_,query)=>{calls.push(query);return {rows:[]};};
 sync.refreshRunning();sync.queueProcess('group',group);assert.equal(calls.length,0);
 document.documentElement.dataset.showReasoning='true';fire(document,'bridge-appearance-change',{});
 await new Promise(setImmediate);assert.equal(calls.length,1);assert.equal(calls[0].after,'latest');sync.dispose();
});

test('a long live process keeps a bounded automatic window and a usable cursor as it advances',async()=>{
 const {sync}=processScreen(),calls=[],rows=Array.from({length:2600},(_,order)=>({key:String(order),order}));
 const group={turnId:'turn',cursor:'group',version:'v1',rows:[]};
 sync.rows=[{kind:'processPage',key:'group',turnId:'turn'}];
 sync.turns.set('turn',{status:'inProgress'});sync.processes.set('group',group);
 sync.read=async(_,query)=>{
  calls.push(query);
  const end=Number(query.before??rows.length),start=Math.max(0,end-(query.limit??20));
  return {rows:rows.slice(start,end),previous:start?String(start):null,next:null};
 };
 sync.refreshRunning();await new Promise(setImmediate);
 assert.equal(group.rows.length,100);assert.equal(calls.length,2);
 assert.equal(group.previous,'2500');assert.ok(sync.project()[0].pageVisible);
 rows.push({key:'2600',order:2600});group.version='v2';
 sync.refreshRunning();await new Promise(setImmediate);
 assert.equal(calls.length,3);assert.equal(group.rows.at(-1).key,'2600');
 assert.equal(group.previous,'2500');
 sync.processAction('group','earlier');await new Promise(setImmediate);
 assert.equal(calls[3].before,'2500');assert.equal(calls.length,4);
 assert.equal(group.rows[0].key,group.previous);assert.equal(group.rows.at(-1).key,'2600');
 sync.dispose();
});

test('a cancelled process read can resume once on the same foreground session, never after a close',async()=>{
 for(const close of [false,true]){
  const {sync,window}=processScreen();let calls=0;
  window.BridgePageLifecycle={canRead:()=>true,cancelled:e=>e.code==='page_read_cancelled'};
  window.BridgeChatSync.read=async()=>{
   if(++calls===1){
    if(close)sync.dispose();
    throw Object.assign(Error('cancelled'),{code:'page_read_cancelled'});
   }
   return {rows:[{key:'latest'}]};
  };
  const group={turnId:'turn',cursor:'group',version:'v1',rows:[]};
  sync.turns.set('turn',{status:'inProgress'});sync.processes.set('group',group);
  sync.refreshRunning();await new Promise(setImmediate);
  assert.equal(calls,close?1:2);assert.ok(!group.error);
  if(!close)assert.equal(group.rows[0].key,'latest');
  sync.dispose();
 }
});

test('repeated route cancellations wait for recovery instead of looping or showing a failed step',async()=>{
 const {sync,window}=processScreen();let calls=0;
 window.BridgePageLifecycle={canRead:()=>true,cancelled:e=>e.code==='page_read_cancelled'};
 window.BridgeChatSync.read=async()=>{if(++calls<5)throw Object.assign(Error('cancelled'),{code:'page_read_cancelled'});};
 const group={turnId:'turn',cursor:'group',version:'v1',rows:[]};
 sync.turns.set('turn',{status:'inProgress'});sync.processes.set('group',group);
 sync.refreshRunning();await new Promise(setImmediate);
 assert.equal(calls,2);assert.ok(!group.error);assert.ok(!group.loading);
 sync.dispose();
});
test('obsolete automatic reads cannot finish after leaving, clearing, removing or folding the group',async()=>{
 for(const action of ['abort','dispose','clearWindow','invalidate','remove','fold','hidden']){
  const {sync,host,document,fire}=processScreen();let release,oldSignal;
  const group={turnId:'turn',cursor:'g',version:'v1',loadedVersion:'v1',runningWindow:true,open:true,rows:[],previous:'before'};
  sync.turns.set('turn',{status:'inProgress'});sync.processes.set('g',group);
  sync.read=async(_mode,_query,_source,signal)=>{
   oldSignal=signal;await new Promise(resolve=>{release=resolve;});return {rows:[{key:'stale'}]};
  };
  const pending=sync.fillProcess('g');
  if(action==='abort')host.abort.abort();
  if(action==='dispose')sync.dispose();
  if(action==='clearWindow')sync.clearWindow();
  if(action==='invalidate')sync.invalidate(['turn']);
  if(action==='remove')sync.accept({rows:[],index:[]});
  if(action==='fold')sync.disclosure('turn',false);
  if(action==='hidden'){document.hidden=true;fire(document,'visibilitychange');}
  assert.equal(oldSignal.aborted,true,action);
  release();await pending;
  assert.equal(group.rows.length,0,action);assert.ok(!group.error);assert.equal(group.previous,'before');
  sync.dispose();
 }
});
test('an inline live step and its summary are displayed together in one paint',async()=>{
 const {sync,renders,flush}=processScreen();
 const row={key:'p',kind:'processPage',turnStatus:'inProgress',turnId:'turn',version:'v2',order:1};
 const page={rows:[row],index:[row],turns:[{id:'turn',status:'inProgress',processes:[{key:'p',processCursor:'p',version:'v2'}]}]};
 const group={turnId:'turn',cursor:'p',version:'v1',loadedVersion:'v1',open:true,rows:[{key:'first',order:0}]};
 sync.processes.set('p',group);
 sync.tips=new Map([[page,{current:()=>true,group,base:'v1',version:'v2',read:()=>({rows:[{key:'latest',order:1}]})}]]);
 sync.accept(page);
 assert.ok(renders[0].rows.some(r=>r.key==='latest'));
 await new Promise(setImmediate);flush();assert.equal(renders.length,1);sync.dispose();
});
test('a running process that advances during earlier paging catches up without another event',async()=>{
 const {sync}=processScreen(),calls=[];let release;
 const group={turnId:'turn',cursor:'group',version:'v1',loadedVersion:'v1',runningWindow:true,open:true,rows:[],previous:'before'};
 sync.turns.set('turn',{status:'inProgress'});sync.processes.set('group',group);
 let oldSignal;
 sync.read=async(mode,query,source,signal)=>{
  calls.push(query.before||query.after);
  if(query.before){oldSignal=signal;await new Promise(resolve=>{release=resolve;});}
  return {rows:[{key:'latest',text:query.before?'stale':'current'}]};
 };
 const pending=sync.fillProcess('group');
 group.version='v2';sync.refreshRunning();await new Promise(setImmediate);
 assert.equal(group.loadedVersion,'v2');assert.equal(oldSignal.aborted,true);
 release();await pending;
 assert.deepEqual(calls,['before','latest']);assert.equal(group.loadedVersion,'v2');
 assert.equal(group.rows[0].text,'current');sync.dispose();
});

async function separateTurn({cold=false,following=true,height=400,setup}={}){
 const ui=processScreen(),{sync,host,viewport,flush}=ui,reads=[],notes=[];
 Object.assign(viewport,{clientHeight:400,scrollHeight:height,style:{alignContent:''}});
 Object.assign(host,{following,syncNotice:()=>notes.push('gap')});
 const page=(id,more=true)=>{
  const rows=[{key:id,turnId:id,role:'user',version:'1',text:id}];
  return {rows,index:rows,draftAccountIdentity:'a',before:id,range:{start:id,end:id},hasMore:more};
 };
 if(!cold){
  const previous=page('previous');previous.hasMore=false;
  await sync.mergeRecent(previous,'manual');flush();
  setup?.(sync);
 }
 let release;
 const pending=new Promise(resolve=>release=resolve);
 sync.read=async(mode,params)=>{reads.push([mode,params.before]);return pending;};
 const latest=page('latest');
 const opening=sync.mergeRecent(latest,'live');
 await new Promise(setImmediate);
 return {...ui,reads,notes,opening,release,page,latest};
}

test('a disjoint recent turn paints immediately, shares one older read and stays current during backfill',async()=>{
 const {sync,renders,flush,opening,reads,release,page,viewport}=await separateTurn();
 assert.equal(renders.at(-1).rows.at(-1).key,'latest');
 assert.equal(sync.rows.length,1);
 flush();
 assert.deepEqual(reads,[['older','latest']]);
 const manual=sync.readOlder('latest',100);
 const live=page('latest');live.rows.push({key:'tail',role:'assistant',turnId:'latest',version:'1'});
 await sync.mergeRecent(live,'live');flush();
 viewport.scrollHeight=600;release(page('previous'));
 await Promise.all([opening,manual]);await new Promise(setImmediate);
 assert.equal(reads.length,1);assert.equal(sync.before,'previous');
 assert.deepEqual(Array.from(sync.rows,row=>row.key),['previous','latest','tail']);
 assert.equal(viewport.style.alignContent,'');sync.dispose();
});

test('history cannot be spliced across a write, account switch, revocation, reset or disposal',async()=>{
 for(const action of ['write','account','revoke','clear','reset','dispose','background']){
  const {sync,flush,host,opening,release,page,reads,viewport}=await separateTurn();
  flush();assert.equal(reads.length,1);
  if(action==='write')sync.writeRevision=1;
  if(action==='account')await sync.mergeRecent({...page('latest'),draftAccountIdentity:'b'},'live');
  if(action==='revoke')sync.target.authorized=()=>false;
  if(action==='clear')sync.invalidate(['previous']);
  if(action==='reset')await sync.mergeRecent({...page('latest'),reset:true},'live');
  if(action==='dispose')sync.dispose();
  if(action==='background')host.active=()=>false;
  release(page('previous'));await opening;await new Promise(setImmediate);
  assert.equal(sync.rows.some(row=>row.key==='previous'),false,action);
  assert.equal(viewport.style.alignContent,'',action);
  sync.dispose();
 }
});

test('a reader away from the bottom keeps the original window until a gap is confirmed',async()=>{
 for(const linked of [false,true]){
  const {sync,host,flush,opening,reads,release,page,notes}=await separateTurn({following:false});
  flush();assert.equal(reads.length,1);assert.equal(sync.rows.at(-1).key,'previous');
  release(page(linked?'previous':'intermediate'));await opening;await new Promise(setImmediate);flush();
  assert.equal(host.following,false);assert.equal(sync.rows[0].key,'previous');
  assert.equal(sync.rows.at(-1).key,linked?'latest':'previous');
  assert.equal(!!sync.deferred,!linked);assert.equal(notes.length,linked?0:1);
  sync.dispose();
 }
});

test('rollback to an already loaded older turn immediately replaces controls and rechecks the removed turn',async()=>{
 for(const field of ['session','meta'])for(const pending of [false,true]){
  const {sync,host,renders}=processScreen(),reads=[];
  host.following=false;
  const page=(id,request)=>{
   const rows=[{key:id,turnId:id,version:'1',role:'user'}];
   return {rows,index:rows,before:id,range:{start:id,end:id},hasMore:true,[field]:{requests:request?[{id:'approve'}]:[]}};
  };
  await sync.mergeRecent(page('t3',!pending),'manual');
  sync.accept(page('t2',false),{history:true});
  sync.read=async mode=>{reads.push(mode);return {deleted:['t3'],reset:true,rows:[]};};
  await sync.mergeRecent(page('t2',pending),'live');
  assert.equal(renders.at(-1).value[field].requests.length,Number(pending));
  assert.equal(!!sync.deferred,false);assert.equal(reads.length,0);
  await sync.reconcile();
  assert.deepEqual(Array.from(sync.rows,row=>row.key),['t2']);assert.deepEqual(reads,['range']);
  assert.equal(host.following,false);sync.dispose();
 }
});

test('while a disjoint history bridge is pending, approvals can appear and disappear without moving the reader',async()=>{
 const {sync,host,opening,reads,release,renders,notes,page}=await separateTurn({following:false});
 const turn=requests=>({...page('latest'),meta:{requests}});
 const active=sync.mergeRecent(turn([{id:'new'}]),'live');
 await new Promise(setImmediate);
 assert.equal(renders.at(-1).value.meta.requests[0].id,'new');assert.equal(sync.rows.at(-1).key,'previous');
 host.pendingRequests=true;
 const closed=sync.mergeRecent(turn([]),'live');
 await new Promise(setImmediate);
 assert.equal(renders.at(-1).value.meta.requests.length,0);assert.equal(reads.length,1);assert.equal(notes.length,1);
 release(page('unrelated'));await Promise.all([opening,active,closed]);await new Promise(setImmediate);
 assert.equal(host.following,false);assert.equal(sync.rows.at(-1).key,'previous');
 host.following=true;sync.latest();
 assert.equal(sync.rows.at(-1).key,'latest');assert.equal(renders.at(-1).value.meta.requests.length,0);sync.dispose();
});

test('a history bridge cannot reinstate a deferred approval after a write or revocation',async()=>{
 for(const action of ['write','revoked','other-account']){
  const {sync,host,opening,reads,release,page}=await separateTurn({following:false});await opening;
  await sync.mergeRecent({...page('latest'),meta:{requests:[{id:'approve'}]}},'live');
  assert.equal(reads.length,1);
  if(action==='revoked')sync.target.authorized=()=>false;
  if(action==='write'){host.active=()=>false;sync.afterWrite();host.active=()=>true;}
  const bridge=page('previous');if(action==='other-account')bridge.draftAccountIdentity='other';
  release(bridge);await new Promise(setImmediate);
  if(action!=='other-account')sync.latest();
  assert.equal(sync.rows.at(-1).key,'previous',action);sync.dispose();
 }
});

test('only a visible underfilled online first screen requests history, sharing manual reads',async()=>{
 for(const mode of ['short','overflow','hidden','offline','revoked','scroll','manual']){
  const {sync,host,viewport,opening,reads,flush,release,page}=await separateTurn({cold:true,height:mode==='overflow'?900:400});
  await opening;assert.equal(reads.length,0,mode);
  if(mode==='hidden')viewport.clientHeight=0;
  if(mode==='offline')sync.target.offline=true;
  if(mode==='revoked')sync.target.authorized=()=>false;
  if(mode==='scroll')host.following=false;
  if(mode==='manual')void sync.readOlder('latest',100);
  flush();assert.equal(reads.length,['short','manual'].includes(mode)?1:0,mode);
  viewport.scrollHeight=600;release(page('older'));await new Promise(setImmediate);flush();flush();
  assert.equal(sync.rows.length,reads.length+1,mode);
  assert.equal(sync.hasMore,true);sync.dispose();
 }
});

test('short bubbles fill just the visible area, with no loop on hidden rows or an unchanged cursor',async()=>{
 for(const [mode,count] of [['short',2],['stuck',1],['hidden-rows',3],['finished',1]]){
  const {sync,opening,viewport,flush,page}=await separateTurn({cold:true});await opening;
  const cursors=[];
  sync.read=async(modeName,params)=>{
   assert.equal(modeName,'older');cursors.push(params.before);
   if(mode==='short'&&cursors.length===2)viewport.scrollHeight=520;
   return page(mode==='stuck'?params.before:'previous-'+cursors.length,mode!=='finished');
  };
  flush();await new Promise(setImmediate);flush();
  assert.equal(cursors.length,count,mode);assert.equal(new Set(cursors).size,count,mode);
  assert.equal(viewport.style.alignContent,'');sync.dispose();
 }
});

test('a live process returned before the next frame gets to fill the screen before history is measured',async()=>{
 const {sync,host,viewport,flush}=processScreen(),reads=[];
 Object.assign(viewport,{clientHeight:400,scrollHeight:400});host.following=true;
 host.renderSync=({process})=>{if(process)viewport.scrollHeight=1500;};
 const rows=[{key:'q',role:'user',turnId:'t'},{key:'p',role:'activity',kind:'processPage',turnId:'t'}];
 const turns=[{id:'t',status:'inProgress',processes:[{key:'p',version:'v1',processCursor:'p'}]}];
 sync.read=async mode=>{reads.push(mode);return {rows:[{key:'step',role:'assistant',turnId:'t',text:'long'}]};};
 await sync.mergeRecent({rows,index:rows,turns,before:'q',hasMore:true},'manual');
 await new Promise(setImmediate);flush();flush();
 assert.equal(viewport.scrollHeight,1500);
 assert.deepEqual(reads,['process']);sync.dispose();
});

test('only a matching, complete text process can follow an authorized history page without another read',async()=>{
 for(const mode of ['unchanged','changed','attachment','partial','interaction','tool','other-turn']){
  const row={key:'step',role:'assistant',text:'previous commentary'};
  if(mode==='attachment')row.attachments=[{id:'file'}];
  if(mode==='interaction')row.interaction='response';
  if(mode==='tool')row.role='activity';
  const {sync,opening,viewport,flush,release,page}=await separateTurn({setup:s=>{
   s.files.set('other',{id:'other'});
   s.processes.set('group',{turnId:mode==='other-turn'?'other':'previous',rows:[row],version:'p1',loadedVersion:'p1',
     cursor:'group',open:true,previous:mode==='partial'?'older':null});
  }});
  await opening;flush();viewport.scrollHeight=600;
  const older=page('previous');
  older.rows.push({key:'group',kind:'processPage',turnId:'previous',role:'activity'});
  older.turns=[{id:'previous',status:'completed',processes:[{key:'group',version:mode==='changed'?'p2':'p1',processCursor:'group'}]}];
  const reads=[];
  sync.read=async op=>{reads.push(op);return {rows:[]};};
  release(older);await new Promise(setImmediate);
  assert.deepEqual(reads,mode==='unchanged'?[]:['process'],mode);
  assert.equal(sync.files.size,0,mode);assert.equal(sync.processes.get('group').rows.length,mode==='unchanged'?1:0,mode);
  sync.dispose();
 }
});
