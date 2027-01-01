const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),vm=require('node:vm');

async function fixture(timers={setTimeout,clearTimeout}){
 const stored=new Map(),context=vm.createContext({window:{addEventListener(){},removeEventListener(){},dispatchEvent(){}},document:{hidden:false},navigator:{onLine:true},
   sessionStorage:{getItem:key=>stored.get(key)||null,setItem:(key,value)=>stored.set(key,value),removeItem:key=>stored.delete(key)},
   ...timers,CustomEvent:class{constructor(type,options){this.type=type;this.detail=options?.detail;}},URLSearchParams,TextEncoder,crypto:require('node:crypto').webcrypto,BridgeI18n:{t:value=>value}});
 for(const file of ['sync-cache.js','sync-transport.js'])vm.runInContext(fs.readFileSync('web/features/chat/'+file,'utf8'),context);
 const cache=context.window.BridgeChatSyncCache;
 await cache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'fixture'});
 const scope=cache.scope('claude','local','chat');
 const row={key:'answer',version:'content',turnId:'turn',role:'assistant',text:'Open [report](/audit/report.md)',order:0};
 const files=[{id:'file',reference:'/audit/report.md',references:[],scope:'host',path:'/audit/report.md'}];
 const page={version:'page',rows:[row],index:[row],files,meta:{},turns:[]};
 await cache.write(scope,'recent',{},page);
 return {context,window:context.window,document:context.document,navigator:context.navigator,cache,scope,row,files,page,read:context.window.BridgeChatSync.read};
}

test('only negotiated recent and watch reads request adaptive windows, including a gateway downgrade',async()=>{
 const {context,cache,read,page}=await fixture(),queries=[];
 context.ChatTimelineSync={adaptiveSync:1};
 const target={url:'/sync',request:async path=>{
   const query=new URL(path,'https://test.invalid').searchParams;
   queries.push([query.get('mode'),query.get('adaptive')]);
   if(query.has('adaptive')&&queries.length===5)throw Object.assign(Error('old gateway'),{status:400});
   return query.get('mode')==='watch'?{version:'tail'}:page;
 }};
 await read(target,'recent');
 const auth={sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'fixture'};
 await cache.bind({...auth,adaptiveSync:1});
 for(const mode of ['recent','watch','older','recent','watch'])await read(target,mode);
 assert.deepEqual(queries,[['recent',null],['recent','1'],['watch','1'],['older',null],
   ['recent','1'],['recent',null],['watch',null]]);
 await cache.bind({...auth,adaptiveSync:1});
 await cache.bind(auth);
 await read(target,'recent');
 assert.deepEqual(queries.at(-1),['recent',null]);
});

test('a gateway downgrade for dense older pages keeps adaptive recent reads',async()=>{
 const {context,cache,read,page}=await fixture(),queries=[];
 context.ChatTimelineSync={adaptiveSync:1};
 await cache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},
   adaptiveSync:1,adaptiveHistory:1,listCacheIdentity:'fixture'});
 const target={url:'/sync',request:async path=>{
   const query=new URL(path,'https://test.invalid').searchParams;
   queries.push([query.get('mode'),query.get('adaptive')]);
   if(queries.length===1)throw Object.assign(Error('old gateway'),{status:400});
   return page;
 }};
 await read(target,'older',{before:'previous',limit:100});
 await read(target,'recent');
 assert.deepEqual(queries,[['older','1'],['older',null],['recent','1']]);
});

test('a new transport must also see the approval-aware timeline before negotiating a narrower page',async()=>{
 const {context,cache,read,page}=await fixture(),queries=[];
 await cache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},adaptiveSync:1,processTip:1});
 const target={url:'/sync',request:async path=>{
  const q=new URL(path,'https://test.invalid').searchParams;queries.push([q.get('adaptive'),q.get('tip')]);return page;
 }};
 await read(target,'recent');
 context.ChatTimelineSync=class {};
 await read(target,'watch');
 context.ChatTimelineSync.adaptiveSync=true;
 await read(target,'recent');
 context.ChatTimelineSync.adaptiveSync=1;
 await read(target,'recent');
 assert.deepEqual(queries,[[null,null],[null,null],[null,null],['1',null]]);
});

test('a cold selection negotiates after the shared renderer loads without delaying preview or reusing a stale login',async()=>{
 for(const state of ['new','legacy','cancel','change','clear','offline','error']){
  const {context,window,cache,scope,page}=await fixture(),queries=[];
  const auth={sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},adaptiveSync:1,listCacheIdentity:'fixture'};
  await cache.bind(auth);
  const target={scope,url:'/sync',request:async path=>{
   queries.push(new URL(path,'https://test.invalid').searchParams.get('adaptive'));return page;
  }};
  let preview=false,loads=0;
  cache.localPreview=async()=>{preview=true;return page;};
  window.BridgeFeatures={load:async name=>{
   loads++;assert.equal(name,'chat');assert.equal(preview,true);assert.deepEqual(queries,[]);
   await Promise.resolve();
   if(state==='cancel')selected.cancel();
   if(state==='change')await cache.bind({...auth,sessionSync:{...auth.sessionSync,identity:'c'.repeat(64)}});
   if(state==='clear')cache.memory(scope).revision++;
   if(state==='offline')window.OfflineChatReader={enabled:true};
   if(state==='error')throw Error('resource timeout');
   context.ChatTimelineSync=state==='legacy'?class {}:{adaptiveSync:1};
  }};
  const selected=window.BridgeChatSync.begin(target,()=>true);
  const result=await selected.promise;
  assert.equal(loads,1,state);
  assert.equal(result.error,undefined,state);
  assert.deepEqual(queries,state==='new'?['1']:['legacy','error'].includes(state)?[null]:[],state);
  selected.cancel();
 }
});

async function liveProcessFixture(count=1,{advance=1,multi=false}={}){
 const {context,window,cache,scope}=await fixture();
 const auth={sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'fixture',adaptiveSync:1,processTip:1,processTipTail:multi?1:undefined};
 await cache.bind(auth);
 Object.assign(context,{chatTurnStopped:()=>false,chatFinalAnswer:()=>false,queueMicrotask,AbortController});
 vm.runInContext(fs.readFileSync('web/features/chat/timeline-sync.js','utf8'),context);
 const Type=vm.runInContext('ChatTimelineSync',context);
 const hex=n=>n.toString(16).padStart(24,'0'),key='process-'+hex(70),base=hex(71),version=hex(72),turnId='turn';
 const step=order=>{
  const id=hex(order+100)+'-0',text='Step '+order;
  return {key:id,id,order,turnId,turnStatus:'inProgress',kind:'agentMessage',phase:'commentary',role:'assistant',
    version:hex(order+200),detailCursor:id,text,truncated:false,bodyHash:hex(order+300),bodyChars:text.length};
 };
 const rows=Array.from({length:count+advance},(_,i)=>step(i));
 const processPage=mode=>{
  const added=mode!=='old',inline=mode==='inline',selected=added?rows.slice(-20):rows.slice(0,count);
  const previous=selected[0].order?selected[0].key:null;
  return {version:hex(added?501:500),bodySync:1,previous,hasEarlier:!!previous,next:null,hasMore:false,files:[],deleted:[],
    index:selected.map(({text,bodyChars,bodyHash,...row})=>row),rows:inline?selected.slice(-advance):selected,
    notModified:false,unchanged:inline?selected.slice(0,-advance).map(row=>row.key):[]};
 };
 const recent=added=>{
  const descriptor={key,version:added?version:base,processCursor:key};
  const row={...descriptor,turnId,turnStatus:'inProgress',order:0,role:'activity',kind:'processPage'};
  return {version:hex(added?3:2),frame:hex(added?8:7),bodySync:1,rows:[row],index:[row],files:[],meta:{requests:[]},
    turns:[{id:turnId,status:'inProgress',processes:[descriptor]}]};
 };
 const calls=[],saved=[],renders=[];
 const persist=cache.write.bind(cache);
 cache.write=(scope,mode,params,page,options)=>{saved.push({mode,params,page});return persist(scope,mode,params,page,options);};
 let live=false,change;
 const target={scope,url:'/sync',follow:'session',request:async path=>{
  const q=new URL(path,'https://test.invalid').searchParams,mode=q.get('mode');
  calls.push({mode,tip:q.get('tip'),adaptive:q.get('adaptive'),after:q.get('after')});
  if(mode==='process')return processPage(live?'fallback':'old');
  assert.equal(mode,'recent');if(!live)return recent(false);
  const page=recent(true);
  page.processTip={key,base,version,page:structuredClone(processPage('inline'))};
  await change?.(page,q);return page;
 }};
 const host={active:()=>true,abort:new AbortController(),following:true,renderSync:page=>renders.push(page),status:message=>assert.fail(message)};
 const sync=new Type({host,target});
 const pending=[],process=sync.readProcess.bind(sync);
 sync.readProcess=(...args)=>{const task=process(...args);pending.push(task);return task;};
 const settle=async()=>{while(pending.length)await Promise.all(pending.splice(0));await cache.pending.get(scope);};
 await sync.start();await settle();
 const group=sync.processes.get(key);
 assert.equal(group.loadedVersion,base);assert.equal(group.rows.length,count);
 saved.length=0;calls.length=0;renders.length=0;live=true;
 const run=async mutate=>{
  change=mutate;await sync.readChange();await settle();
 };
 return {sync,host,group,target,window,cache,scope,key,base,version,auth,calls,saved,renders,run,settle,rows,newKey:rows.at(-1).key};
}

test('reopening a running chat immediately shows the last validated process, scoped to its version',async()=>{
 const f=await liveProcessFixture(25);
 await f.run();
 const preview=await f.cache.localPreview(f.scope);
 assert.equal(preview.previewProcesses.get(f.key).at(-1).text,'Step 25');
 assert.deepEqual(Array.from(preview.meta.requests),[]);
 const [tip]=preview.previewProcesses.get(f.key);
 assert.ok(!tip.attachments&&!tip.detailCursor&&!tip.forkable);
 const memory=f.cache.memory(f.scope),latest=memory.rows.get(f.key);
 const changed={...latest,version:'new'};
 f.cache.onlinePage(f.scope,'recent',{},{...preview,index:[changed],rows:[changed],turns:[{
   id:changed.turnId,status:'inProgress',processes:[{...changed,processCursor:f.key}]}]},
   f.cache.onlineKnown(f.scope,'recent',{},'live'));
 assert.ok(!(await f.cache.localPreview(f.scope)).previewProcesses?.has(f.key));
 f.cache.requireValidation();assert.equal(await f.cache.localPreview(f.scope),null);
 f.sync.dispose();
});

test('a confirmed inline append shares one request and preserves the old edge past twenty steps',async()=>{
 for(const count of [1,19,20,63]){
  const {sync,cache,scope,key,base,version,group,calls,saved,renders,run}=await liveProcessFixture(count);
  await run();
  assert.deepEqual(calls,[{mode:'recent',tip:key+':'+base,adaptive:'1',after:null}],String(count));
  assert.equal(group.rows.length,count+1);assert.equal(group.previous,null);assert.equal(group.loadedVersion,version);
  assert.equal(group.rows.at(-1).text,'Step '+count);
  assert.equal(renders.some(p=>p.rows.some(r=>r.text==='Step '+count)),true);
  assert.deepEqual(saved.map(entry=>entry.mode),['recent','process']);
  assert.equal(saved[1].params.after,'latest');assert.equal(saved[1].page.rows.length,1);
  assert.equal(saved[1].page.index.length,Math.min(count+1,20));
  assert.equal(!!saved[1].page.previous,count>=20);
  assert.equal('processTip' in sync.value,false);assert.equal(saved.some(e=>'processTip' in e.page),false);
  assert.equal(cache.memory(scope).rows.get(group.rows.at(-1).key).version,group.rows.at(-1).version);
  sync.dispose();
 }
});

test('an authenticated append can overlap an unchanged automatic earlier page in either order',async()=>{
 for(const order of ['recent-first','earlier-first','edited']){
  const {sync,target,key,base,version,group,calls,settle}=await liveProcessFixture(21);
  const first=group.rows[0],read=sync.read.bind(sync),request=target.request;
  group.rows=group.rows.slice(1);group.previous=group.rows[0].key;
  let release,signal,backfills=0;
  sync.read=(mode,q,source,abort)=>{
   if(mode!=='process'||!q.before)return read(mode,q,source,abort);
   signal=abort;backfills++;
   const page={previous:null,rows:[first]};
   return backfills===1?new Promise(resolve=>{release=()=>resolve(page);}):Promise.resolve(page);
  };
  const older=sync.fillProcess(key);
  target.request=async(...args)=>{
   const page=await request(...args);
   if(page.processTip&&order!=='recent-first'){
    release();await older;
    if(order==='edited')group.rows[2]={...group.rows[2],text:'modified earlier'};
   }
   return page;
  };
  await sync.readChange();
  if(order!=='recent-first')await settle();
  assert.equal(calls[0].tip,key+':'+base,order);
  assert.equal(calls.length,order==='edited'?2:1,order);
  assert.equal(group.loadedVersion,version);assert.equal(group.rows.at(-1).text,'Step 21');
  if(order==='recent-first'){assert.equal(signal.aborted,false);release();await older;}
  if(order!=='edited'){
   assert.equal(backfills,1);assert.equal(group.previous,null);
   assert.deepEqual(Array.from(group.rows,row=>row.order),Array.from({length:22},(_,i)=>i));
  }
  sync.dispose();
 }
});

test('an overlapping backfill can replace older cached records without invalidating a live append',async()=>{
 for(const kept of [12,25]){
  const {sync,target,key,version,group,calls,settle}=await liveProcessFixture(45);
  const full=group.rows,request=target.request,read=sync.read.bind(sync);
  group.rows=[...full.slice(0,kept),...full.slice(-20)];group.previous=full[25].key;
  let release;
  sync.read=(mode,q,source,abort)=>{
   if(mode!=='process'||!q.before)return read(mode,q,source,abort);
   const page={previous:null,rows:full.slice(0,25).map(row=>({...row}))};
   return release?Promise.resolve(page):new Promise(resolve=>{release=()=>resolve(page);});
  };
  const older=sync.fillProcess(key);
  target.request=async(...args)=>{
   const page=await request(...args);
   if(page.processTip){
    release();await older;
    assert.notEqual(group.rows[0],full[0]);
    assert.equal(group.rows.length,45);
   }
   return page;
  };
  await sync.readChange();await settle();
  assert.equal(calls.length,1,String(kept));
  assert.equal(group.loadedVersion,version);assert.equal(group.previous,null);
  assert.deepEqual(Array.from(group.rows,row=>row.order),Array.from({length:46},(_,i)=>i));
  sync.dispose();
 }
});

test('a negotiated latest window renders new comments before filling any earlier gap',async()=>{
 for(const [count,advance] of [[1,2],[5,15],[21,2],[92,1],[92,19],[92,20],[92,21],[92,93]]){
  const {sync,group,key,base,version,calls,renders,saved,settle,rows}=await liveProcessFixture(count,{advance,multi:true});
  const read=sync.read.bind(sync),gap=advance>20;
  let release;
  sync.read=(mode,q,source,signal)=>{
   if(mode!=='process'||!q.before)return read(mode,q,source,signal);
   const end=rows.findIndex(row=>row.key===q.before);
   const page={previous:null,rows:rows.slice(0,end)};
   return release?Promise.resolve(page):new Promise(resolve=>{release=()=>resolve(page);});
  };
  await sync.readChange();
  assert.deepEqual(calls,[{mode:'recent',tip:key+':'+base+':'+(count-1),adaptive:'1',after:null}],String(advance));
  assert.equal(group.loadedVersion,version);
  assert.equal(renders.some(p=>p.rows.some(row=>row.key===rows.at(-1).key)),true);
  assert.equal(group.previous,gap?rows.at(-20).key:null);
  assert.equal(!!release,gap);
  release?.();await settle();
  assert.equal(group.previous,null);
  assert.deepEqual(Array.from(group.rows,row=>row.key),rows.map(row=>row.key));
  assert.equal(saved[1].page.rows.length,Math.min(advance,20));
  sync.dispose();
 }
});

test('a disjoint tail starts at the server cursor even when only the previous 20 rows were retained',async()=>{
 const {sync,group,key,base,calls,rows,settle}=await liveProcessFixture(92,{advance:93,multi:true});
 group.rows=group.rows.slice(-20);
 group.previous=group.rows[0].key;
 const before=group.previous,read=sync.read.bind(sync),cursors=[];
 let release,aborted;
 sync.read=(mode,q,source,signal)=>{
  if(mode!=='process'||!q.before)return read(mode,q,source,signal);
  cursors.push(q.before);
  if(q.before===before){
   aborted=signal;
   return new Promise(resolve=>{release=()=>resolve({previous:null,rows:[{...rows[0],text:'obsolete'}]});});
  }
  const end=rows.findIndex(row=>row.key===q.before),start=Math.max(0,end-80);
  return Promise.resolve({previous:start?rows[start].key:null,rows:rows.slice(start,end)});
 };
 const older=sync.fillProcess(key);
 await sync.readChange();
 assert.equal(calls[0].tip,key+':'+base+':91');
 assert.equal(calls.length,1);
 assert.equal(aborted.aborted,true);
 release();await older;await settle();
 assert.deepEqual(cursors,[before,rows[165].key,rows[85].key,rows[5].key]);
 assert.equal(group.previous,null);
 assert.deepEqual(Array.from(group.rows,row=>row.text),rows.map(row=>row.text));
 sync.dispose();
});

test('a live rebind to a one-row gateway withdraws the latest-window hint',async()=>{
 const {sync,cache,auth,run,calls,key,base}=await liveProcessFixture(1,{advance:2,multi:true});
 await cache.bind({...auth,processTipTail:undefined});
 await run();
 assert.equal(calls[0].tip,key+':'+base);
 assert.equal(calls[1].after,'latest');
 sync.dispose();
});

test('an unnegotiated, malformed or privileged latest window never skips a normal read',async()=>{
 for(const fault of ['old','duplicate','order','previous','request','attachment','truncated','index','partial','tool','kind','oversize','budget']){
  const {sync,calls,group,run,key,base}=await liveProcessFixture(1,{advance:3,multi:fault!=='old'});
  await run(head=>{
   const page=head.processTip.page,row=page.rows[1];
   if(fault==='duplicate')page.rows[1]={...page.rows[0]};
   if(fault==='order')row.order++;
   if(fault==='previous')page.previous='other';
   if(fault==='request')head.meta.requests=[{id:'approval'}];
   if(fault==='attachment')row.attachments=[{id:'link'}];
   if(fault==='truncated')row.truncated=true;
   if(fault==='index')page.index[2].id='other';
   if(fault==='partial')page.rows.shift();
   if(fault==='tool')row.role='activity';
   if(fault==='kind')row.kind=page.index[2].kind='commandExecution';
   if(fault==='oversize'){row.text='a'.repeat(1201);row.bodyChars=1201;}
   if(fault==='budget')row.title='a'.repeat(32768);
  });
  assert.equal(calls[0].tip,key+':'+base+(fault==='old'?'':':0'),fault);
  assert.equal(calls.length,2,fault);assert.equal(calls[1].after,'latest',fault);
  assert.deepEqual(Array.from(group.rows,row=>row.text),['Step 0','Step 1','Step 2','Step 3']);
  sync.dispose();
 }
});

test('stale, malformed, privileged or oversized inline tails always fall back to an ordinary process read',async()=>{
 for(const fault of ['group','version','base','previous','order','repeat','missing','stale','turn','next','body','utf8','approval',
  'attachment','files','interaction','agentEvent','truncated','deleted','phase','controls','too-large','account','reopen','edit']){
  const {sync,run,calls,group,saved}=await liveProcessFixture(2);
  await run(head=>{
   const tip=head.processTip,part=tip.page,row=part.rows[0],index=part.index;
   if(fault==='group')tip.key+='0';
   if(fault==='version')tip.version=tip.base;
   if(fault==='base')tip.base=tip.version;
   if(fault==='previous')part.previous='unrelated';
   if(fault==='order')index.reverse();
   if(fault==='repeat')row.key=index.at(-1).key=index[0].key;
   if(fault==='missing')part.unchanged.pop();
   if(fault==='stale')index[0].version='old';
   if(fault==='turn')index.at(-1).turnId=row.turnId='other';
   if(fault==='next')part.next='later';
   if(fault==='body')row.bodyChars++;
   if(fault==='utf8'){row.text='中'.repeat(401);row.bodyChars=401;}
   if(fault==='approval')head.meta.requests=[{id:'approve'}];
   if(fault==='attachment')row.attachments=[{id:'grant'}];
   if(fault==='files')part.files.push({id:'grant'});
   if(fault==='interaction')row.interaction='response';
   if(fault==='agentEvent')row.agentEvent={};
   if(fault==='truncated')row.truncated=true;
   if(fault==='deleted')part.deleted.push(index[0].key);
   if(fault==='phase')index.at(-1).phase=row.phase='final_answer';
   if(fault==='controls')row.commandActions=['action'];
   if(fault==='too-large')part.padding='z'.repeat(16400);
   if(fault==='account')head.draftAccountIdentity='another';
   if(fault==='edit')index[0].interaction='response';
   if(fault==='reopen'){sync.disclosure('turn',false);sync.disclosure('turn',true);}
  });
  assert.deepEqual(calls.map(c=>c.mode),['recent','process'],fault);
  assert.equal(calls[1].after,'latest',fault);assert.equal(saved.some(e=>'processTip' in e.page),false);
  assert.equal(sync.rows.some(row=>row.text==='中'.repeat(401)),false);
  if(fault!=='account')assert.equal(group.rows.at(-1).text,'Step 2',fault);
  sync.dispose();
 }
});

test('a 400 retries without a tip, independently of the adaptive window, until capabilities are rebound',async()=>{
 const {sync,cache,calls,auth,run}=await liveProcessFixture();
 await run((_,q)=>{if(q.has('tip'))throw Object.assign(Error('old gateway'),{status:400});});
 assert.deepEqual(calls.map(c=>[c.mode,!!c.tip,c.adaptive]),[['recent',true,'1'],['recent',false,'1'],['process',false,null]]);
 assert.equal(cache.processTip,false);await cache.bind(auth);assert.equal(cache.processTip,true);sync.dispose();
});

test('a stale 400 never disables a newer login or replays a cleared request',async()=>{
 for(const action of ['tip','adaptive','clear']){
  const {sync,host,cache,scope,auth,run,calls}=await liveProcessFixture();
  if(action==='adaptive')host.following=false;
  await run(async(_,query)=>{
   assert.equal(query.has('tip'),action!=='adaptive');
   if(action==='clear')cache.memory(scope).revision++;
   else await cache.bind({...auth,listCacheIdentity:'another login'});
   throw Object.assign(Error('old gateway'),{status:400});
  });
  assert.equal(calls.length,1,action);
  assert.equal(cache.processTip,true,action);
  assert.equal(cache.adaptiveSync,true,action);
  sync.dispose();
 }
});

test('only the visible, current, fully loaded process advertises a live tail',async()=>{
 for(const state of ['manual','closed','cached','detached','approval','sleep','history','hidden','error','partial','busy',
  'stale','omitted','downgrade','oldAuth','beforeWrite']){
  const {run,sync,cache,host,group,scope,calls,auth}=await liveProcessFixture();
  if(state==='closed')group.open=false;
  if(state==='cached')host.cached=true;
  if(state==='detached')sync.value.connected=false;
  if(state==='approval')sync.value.meta.requests=[{id:'approval'}];
  if(state==='sleep')sync.value.index.at(-1).sleep={running:true};
  if(state==='history')host.following=false;
  if(state==='hidden')host.showProcess=false;
  if(state==='error')group.error='earlier';
  if(state==='partial')group.next='later';
  if(state==='busy')group.loading={};
  if(state==='stale')group.loadedVersion='old';
  if(state==='omitted')cache.memory(scope).bans.add('turn');
  if(state==='downgrade')await cache.bind({...auth,processTip:0});
  if(state==='oldAuth')await cache.bind({...auth,adaptiveSync:0});
  if(state==='beforeWrite')sync.writeRevision=1;
  if(state==='manual')await sync.read('recent',{},'manual');else await run();
  assert.equal(calls[0].tip,null,state);
  assert.equal('processTip' in sync.value,false,state);
  sync.dispose();
 }
});

test('a late append cannot cross collapse, logout, cache cleanup, user change, write or offline transition',async()=>{
 for(const action of ['collapse','revoke','offline','logout','switch','clear','write','dispose']){
  const {sync,cache,scope,calls,run,window,target,auth,group,saved,key,newKey}=await liveProcessFixture();
  await run(async(_,query)=>{
   assert.equal(query.has('tip'),true,action);
   if(action==='collapse')sync.disclosure('turn',false);
   if(action==='revoke')target.authorized=()=>false;
   if(action==='offline')window.OfflineChatReader={enabled:true};
   if(action==='logout')await cache.bind(null);
   if(action==='switch')await cache.bind({...auth,sessionSync:{...auth.sessionSync,identity:'c'.repeat(64)}});
   if(action==='clear')cache.memory(scope).revision++;
   if(action==='write')sync.writeRevision=1;
   if(action==='dispose')sync.dispose();
  });
  assert.equal(calls.length,1,action);assert.equal(group.rows.length,1,action);
  assert.equal(saved.some(s=>s.mode==='process'),false,action);
  assert.ok(!cache.resident.get(scope)?.rows.has(newKey),action);
  if(action==='collapse'){
   await sync.readProcess(key,'recent','manual');
   assert.equal(calls[1].mode,'process');
  }
  sync.dispose();
 }
});

test('a reused turn can finish without resending its text or keeping a stale wait',async()=>{
 const {cache,scope,row}=await fixture();
 const index={key:row.key,turnId:row.turnId,role:row.role,version:row.version,order:0};
 const inFlight={...index,turnStatus:'inProgress',turnCompletionKnown:false,turnStartedAt:10000};
 const start={index:[inFlight],rows:[{...inFlight,text:row.text}],version:'live',turns:[{id:'turn',status:'inProgress'}]};
 const finish={index:[{...index,turnStatus:'completed',turnStartedAt:10000,turnCompletedAt:15000}],
   version:'done',rows:[],turns:[{id:'turn',status:'completed',startedAt:10000,completedAt:15000}]};
 const read=page=>cache.onlinePage(scope,'recent',{},page,cache.onlineKnown(scope,'recent',{},'live'));
 read(start);
 const done=read(finish).rows[0];
 assert.equal(done.text,row.text);
 assert.equal(done.turnCompletedAt,15000);
 assert.notEqual(done.turnCompletionKnown,false);
 const resumed=read({...start,rows:[]}).rows[0];
 assert.equal(resumed.turnCompletedAt,undefined);
 assert.equal(resumed.turnCompletionKnown,false);
 await cache.write(scope,'recent',{},start);
 const saved=await cache.write(scope,'recent',{},finish);
 assert.equal(saved.rows[0].text,row.text);
 assert.notEqual(saved.rows[0].turnCompletionKnown,false);
});

test('only the identical completed reply can keep a native duration when a newer turn becomes the head',async()=>{
 const {cache,scope,row}=await fixture();
 const answer={key:row.key,role:'assistant',phase:'final_answer',timestamp:13500,turnId:row.turnId,version:row.version,order:0,turnStatus:'completed'};
 const timed={...answer,turnStartedAt:10000,turnCompletedAt:15000};
 const read=item=>cache.onlinePage(scope,'recent',{},
   {index:[item],version:'page',rows:item===timed?[{...timed,text:row.text}]:[]},
   cache.onlineKnown(scope,'recent',{},'live')).rows[0];
 read(timed);
 assert.equal(read(answer).turnCompletedAt,15000);
 for(const change of [{turnStatus:'inProgress'},{turnCompletionKnown:false},{timestamp:14000},{phase:'commentary'},{turnStartedAt:14000}]){
   read(timed);
   assert.equal(read({...answer,...change}).turnCompletedAt,undefined);
 }
});

test('an already displayed mobile page survives a network transition and a late native port',async()=>{
 const f=await fixture(),saved=[];let ready=false;
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(!ready)throw Error('not attached yet');
  if(event.type==='merge')saved.push(event);
  return {recordPages:1,clearRevision:'0',tombstones:{}};
 }};
 const target={scope:f.scope,url:'/fixture/sync',request:async()=>f.page,authorized:()=>true};
 assert.equal((await f.read(target,'recent',{},'manual',()=>true)).rows[0].text,f.row.text);
 f.cache.requireValidation();
 await Promise.allSettled(f.cache.pending.values());
 ready=true;await f.cache.nativeChanged();
 await Promise.allSettled(f.cache.pending.values());
 assert.equal(saved.length,1);
 assert.equal(saved[0].turns[0].messages[0].text,f.row.text);
});

test('only an already accepted reply can finish after disconnect, never after a native clear',async()=>{
 const f=await fixture(),saved=[];
 let revision='0';
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.type==='merge')saved.push(event);
  return {clearRevision:revision,tombstones:{}};
 }};
 await f.cache.nativeChanged();
 for(const cleared of [false,true]){
  let release;
  f.cache.pending.set(f.scope,new Promise(resolve=>{release=resolve;}));
  const target={scope:f.scope,url:'/fixture/sync',request:async()=>f.page,authorized:()=>true};
  await f.read(target,'recent',{},'manual',()=>true);
  f.cache.requireValidation();
  if(cleared)revision='1';
  release();await f.cache.pending.get(f.scope);
  assert.equal(saved.length,1);
 }
});

test('native history writes stay within the mobile message byte limit and retain every row',async()=>{
 const f=await fixture(),saved=[];
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.type==='merge')saved.push(event);
  return {recordPages:1,clearRevision:'0',tombstones:{}};
 }};
 await f.cache.nativeChanged();
 const rows=Array.from({length:100},(_,i)=>({...f.row,key:'r'+i,order:i,text:'字'.repeat(8500)}));
 const page={...f.page,rows,index:rows.map(({text,...row})=>row)};
 await f.cache.write(f.scope,'older',{},page);
 assert.ok(saved.length>1);
 assert.ok(saved.every(event=>Buffer.byteLength(JSON.stringify(event))<2000000));
 assert.deepEqual(saved.flatMap(event=>event.turns.flatMap(turn=>turn.messages.map(m=>m.key))),rows.map(row=>row.key));
});

test('the native catalog stores only titles and identities without fetching unread conversations',async()=>{
 const f=await fixture(),events=[];
 f.window.CodexBridgeNativeOffline={request:async event=>{
  events.push(event);return {sessionCatalog:1,clearRevision:'0',tombstones:{}};
 }};
 await f.cache.nativeChanged();
 const rows=[{id:'chat',host:'wsl:linux',title:'First',preview:'private text'},{id:'chat',host:'local',title:'Second'}];
 await f.cache.catalog('codex',rows);
 await f.cache.catalog('codex',rows);
 const commands=events.filter(e=>e.type==='catalog');
 assert.equal(commands.length,1);
 assert.equal(commands[0].sessions.length,2);
 assert.equal(commands[0].sessions[0].id,JSON.stringify(['codex','wsl:linux','chat']));
 assert.ok(!JSON.stringify(commands).includes('private text'));
 assert.ok(!events.some(e=>e.type==='read'));
});

test('a not-modified response repairs a failed native merge without refetching the body',async()=>{
 const f=await fixture(),saved=[];let reject=true,requests=0;
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.type==='merge'){
   if(reject)throw Error('interrupted');
   saved.push(event);
  }
  return {recordPages:1,clearRevision:'0',tombstones:{}};
 }};
 await f.cache.nativeChanged();
 const target={scope:f.scope,url:'/fixture/sync',request:async url=>{
  if(!requests++)return f.page;
  assert.match(url,/ifVersion=page/);
  return {notModified:true,version:'page'};
 }};
 await f.read(target,'recent',{},'manual',()=>true);await f.cache.pending.get(f.scope);
 reject=false;
 const page=await f.read(target,'recent',{},'live',()=>true);await f.cache.pending.get(f.scope);
 await f.cache.nativeChanged();await Promise.allSettled(f.cache.pending.values());
 assert.equal(page.rows[0].text,f.row.text);
 assert.equal(saved.length,1);
 assert.equal(saved[0].turns[0].messages[0].text,f.row.text);
 assert.equal(requests,2);
});

test('a native channel becoming ready repairs the failed first archive binding',async()=>{
 const f=await fixture();let ready=false,reads=0;
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(!ready)throw Error('Native archive unavailable');
  if(event.type==='read'){reads++;return {page:{recordPage:1,rows:[f.row],turns:[]}};}
  return {recordPages:1,clearRevision:'0',tombstones:{}};
 }};
 f.window.OfflineChatReader={projectPage:page=>page};
 await f.cache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'new-document'});
 const scope=f.cache.scope('claude','local','chat');
 assert.equal(await f.cache.nativeReady,null);
 ready=true;
 await f.cache.nativeChanged();
 assert.equal((await f.cache.localPreview(scope))?.rows[0].text,f.row.text);
 assert.equal(reads,1);
 const known=f.cache.onlineKnown(scope,'recent');
 assert.equal(known.clearRevision,'0','fresh writes must share the repaired native binding');
});

test('a pending cache persistence job does not block the next online validation',async()=>{
 const f=await fixture();let release;
 f.cache.pending.set(f.scope,new Promise(resolve=>{release=resolve;}));
 try{
  const result=await Promise.race([f.cache.known(f.scope,'recent',{}),new Promise(resolve=>setTimeout(()=>resolve(null),80))]);
  assert.ok(result,'online read must use committed cache state without waiting for persistence');
 }finally{release();}
});

test('phone paints verified fresh rows before a slow native cache write completes',async()=>{
 const f=await fixture();
 f.window.CodexBridgeNativeOffline={request:async()=>({turns:[]})};
 f.cache.state=async()=>({clearRevision:0,allowPrefetch:true});
 const known=await f.cache.known(f.scope,'recent',{});
 const change=f.cache.disk.change.bind(f.cache.disk);let release;
 const gate=new Promise(resolve=>{release=resolve;});
 f.cache.disk.change=async(...args)=>{await gate;return change(...args);};
 const pending=f.cache.write(f.scope,'recent',{},f.page,{source:'live',validation:known});
 try{
  const result=await Promise.race([pending,new Promise(resolve=>setTimeout(()=>resolve(null),80))]);
  assert.equal(result?.rows?.[0]?.text,f.row.text);
 }finally{release();await pending;await f.cache.pending.get(f.scope);}
});

test('authorized metadata refresh restores file actions without downloading the cached message again',async()=>{
 const f=await fixture(),known=await f.cache.known(f.scope,'recent',{});
 assert.equal((await f.cache.read(f.scope,'recent',{})).files.length,0);
 const result=await f.cache.write(f.scope,'recent',{}, {...f.page,rows:[],notModified:true},{validation:known});
 assert.equal(result.rows[0].text,f.row.text);
 assert.equal(result.files[0].path,'/audit/report.md');
});

test('body reuse retains file metadata and upgrades older cached chunks once',async()=>{
 const f=await fixture(),body={key:f.row.key,version:f.row.version,offset:0,text:f.row.text,next:null};
 await f.cache.write(f.scope,'body',{key:body.key,offset:0},body);
 let requests=0,authorized=true;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>authorized,request:async()=>{requests++;return {...body,files:f.files};}};
 const params={key:body.key,version:body.version,offset:0};
 const first=await f.read(target,'body',params,'manual',()=>true);
 const next=await f.read(target,'body',params,'manual',()=>true);
 assert.equal(requests,1);
 assert.equal(first.files[0].path,next.files[0].path);
 authorized=false;
 assert.equal(await f.read(target,'body',params,'manual',()=>true),null);
 assert.equal(requests,1);
});
test('a native online reply reuses a saved full body before fetching it again',async()=>{
 const f=await fixture(),params={key:f.row.key,version:f.row.version,offset:0};
 const body={...params,text:'已保存的完整正文\n'.repeat(2000),next:null,files:[]};
 await f.cache.write(f.scope,'body',params,body);
 f.window.CodexBridgeNativeOffline={request:async()=>({clearRevision:0})};
 let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async()=>{requests++;return body;}};
 assert.equal((await f.read(target,'body',params,'manual',()=>true)).text,body.text);
 assert.equal(requests,0);
});
test('an authorized saved body survives slow storage but never a version change or revalidation',async()=>{
 const f=await fixture(),params={key:f.row.key,version:f.row.version,offset:0};
 const body={...params,text:'full saved reply',next:null,files:[]};
 await f.cache.write(f.scope,'body',params,body);
 f.window.CodexBridgeNativeOffline={request:async()=>({clearRevision:0})};
 let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async url=>{
  requests++;return {...body,version:new URL(url,'https://fixture').searchParams.get('version'),text:'wire'};
 }};
 f.cache.disk.readRefs=()=>new Promise(()=>{});
 const read=version=>f.read(target,'body',{...params,version},'manual',()=>true);
 assert.equal((await read(params.version)).text,body.text);assert.equal(requests,0);
 assert.equal((await read('new')).text,'wire');assert.equal(requests,1);
 f.cache.requireValidation();
 assert.equal((await read('new')).text,'wire');assert.equal(requests,2);
});

test('cached body previews remain local and are invalidated by native account and cache changes',async()=>{
 const f=await fixture(),params={key:f.row.key,version:f.row.version,offset:0};
 const body={...params,text:'完整缓存正文',next:null,files:f.files};
 await f.cache.write(f.scope,'body',params,body);
 assert.equal((await f.cache.previewBody(f.scope,params)).text,body.text);
 f.cache.requireValidation();assert.equal(await f.cache.previewBody(f.scope,params),null);
 let release;
 f.window.CodexBridgeNativeOffline={request:()=>new Promise(resolve=>{release=resolve;})};
 f.cache.nativeReady=Promise.resolve({recordPages:1});
 const pending=f.cache.previewBody(f.scope,params);await new Promise(setImmediate);
 f.cache.cleared({[f.scope]:['turn']},false);release({body});assert.equal(await pending,null);
});
test('the original sync namespace supports a manual read without a bounded prefetch',async()=>{
 const f=await fixture(),calls=[];
 const target={scope:f.scope,url:'/sync',request:async url=>{calls.push(url);return f.page;}};
 await f.window.BridgeChatSync.prefetch(target);
 assert.equal(calls.length,0);
 assert.equal((await f.read(target,'recent')).rows[0].text,f.row.text);
 assert.equal(calls.length,1);
 assert.ok(!calls[0].includes('turnLimit'));
});

test('a selected chat can reuse delivered rows without waiting for archive writes or borrowing preview access',async()=>{
 for(const change of ['none','edited','clear','epoch','login','account','native']){
  const f=await fixture(),proof={sessionSync:{version:1,...f.cache.owner},listCacheIdentity:'fixture',updateTopics:['session']};
  await f.cache.bind(proof);
  const scope=f.cache.scope('gemini','local','pending'),rows=[f.row],index=[{key:f.row.key,version:f.row.version,turnId:f.row.turnId}];
  let release,started;
  const gate=new Promise(done=>{release=done;}),called=new Promise(done=>{started=done;});
  const commit=f.cache.commit.bind(f.cache);
  f.cache.commit=async(...args)=>{if(args[4].source==='prefetch'){started();await gate;}return commit(...args);};
  const controller=new AbortController();
  const incoming=f.window.BridgeChatSync.prefetch({scope,url:'/sync',signal:controller.signal,
    active:()=>!controller.signal.aborted,request:async()=>({...f.page,rows,index})});
  await called;controller.abort();
  try{
   assert.equal(f.cache.permitted(scope),false);
   assert.equal(await f.cache.localPreview(scope),null);
   assert.equal(f.cache.onlineKnown(f.scope,'recent').get('known'),null);
   if(change==='clear')f.cache.cleared({[scope]:['turn']},false);
   if(change==='epoch')f.cache.requireValidation();
   if(change==='login')await f.cache.bind({...proof,listCacheIdentity:'new'});
   if(change==='account')await f.cache.bind({...proof,sessionSync:{...proof.sessionSync,identity:'c'.repeat(64)}});
   if(change==='native')f.cache.updateNativeState({clearRevision:'new'});
   if(!['none','edited'].includes(change)){
    assert.equal(f.cache.onlineKnown(f.cache.scope('gemini','local','pending'),'recent').get('known'),null,change);
    continue;
   }
   let calls=0;
   const page=await f.read({scope,url:'/sync',request:async url=>{
    calls++;
    const query=new URL(url,'https://fixture').searchParams;
    assert.equal(query.get('known'),'answer:content');
    assert.equal(query.has('ifVersion'),false);
    if(change==='edited')return {index:[{...index[0],version:'new'}],rows:[{...f.row,version:'new',text:'fresh'}],files:[]};
    return {index,rows:[],unchanged:[f.row.key],files:[]};
   }},'recent');
   assert.equal(calls,1);assert.equal(page.rows[0].text,change==='edited'?'fresh':f.row.text);
   assert.equal(page.files.length,0);
  }finally{
   release();await incoming;await f.cache.pending.get(scope);
  }
 }
});

test('disconnect during a browser prefetch transaction cannot renew preview access',async()=>{
 const {cache,scope,page,row}=await fixture();
 await cache.bind({sessionSync:{version:1,...cache.owner},listCacheIdentity:'fixture',updateTopics:['session']});
 const validation=await cache.known(scope,'recent',{},'prefetch');
 assert.ok(!validation.skip);
 let entered,resume;
 const started=new Promise(done=>{entered=done;}),gate=new Promise(done=>{resume=done;});
 const change=cache.disk.change.bind(cache.disk);
 cache.disk.change=async(...args)=>{entered();await gate;return change(...args);};
 const saved=cache.write(scope,'recent',{},page,{source:'prefetch',validation});
 assert.equal(await Promise.race([started,saved]),undefined);cache.requireValidation();resume();
 assert.equal((await saved).discarded,true);
 assert.equal(cache.permitted(scope),false);
 assert.equal(await cache.localPreview(scope),null);
 const fresh=await cache.known(scope,'recent');
 assert.equal(fresh.get('known'),row.key+':'+row.version);
 const next=await cache.write(scope,'recent',{},page,{validation:fresh});
 assert.equal(next.rows[0].text,row.text);
 assert.equal((await cache.localPreview(scope)).rows[0].text,row.text);
});

test('a displayed phone page may finish archiving after disconnect without renewing access',async()=>{
 const {cache,scope,page,window}=await fixture();
 let entered,resume,merges=0;
 const started=new Promise(done=>{entered=done;}),gate=new Promise(done=>{resume=done;});
 window.CodexBridgeNativeOffline={request:async event=>{
  if(event.type==='merge'){merges++;entered();await gate;}
  return {recordPages:1,clearRevision:'0',tombstones:{}};
 }};
 await cache.nativeChanged();
 const validation=cache.onlineKnown(scope,'recent');
 const saved=cache.write(scope,'recent',{},page,{source:'live',validation,displayed:true});
 assert.equal(await Promise.race([started,saved]),undefined);cache.requireValidation();resume();
 await saved;
 assert.equal(merges,1);
 assert.equal(cache.permitted(scope),false);
 assert.equal(await cache.read(scope,'recent'),null);
});

test('pending prefetch validators do not displace unchanged rows held only on disk',async()=>{
 const f=await fixture(),{cache,scope}=f;
 await cache.bind({sessionSync:{version:1,...cache.owner},listCacheIdentity:'fixture',updateTopics:['session']});
 const added={...f.row,key:'new',version:'fresh',text:'added'},rows=[f.row,added],index=rows.map(({text,...entry})=>entry);
 const validation=await cache.known(scope,'recent',{turnLimit:2},'prefetch');
 assert.equal(validation.get('known'),'answer:content');
 let release;
 cache.pending.set(scope,new Promise(done=>{release=done;}));
 const job=cache.write(scope,'recent',{turnLimit:2},{rows:[added],index},{source:'prefetch',validation});
 try{
  const shown=await f.read({scope,url:'/sync',request:async url=>{
   const query=new URL(url,'https://fixture').searchParams;
   assert.deepEqual(query.getAll('known').sort(),['answer:content','new:fresh']);
   return {rows:[],index};
  }},'recent');
  assert.equal(shown.rows[0].text,f.row.text);assert.equal(shown.rows[1].text,added.text);
 }finally{release();await job;await cache.pending.get(scope);}
});

test('prefetch requests two turns and warms only ordinary full replies with sequential chunks',async()=>{
 const f=await fixture(),calls=[],sizes=[];
 await f.cache.bind({sessionSync:{version:1,...f.cache.owner},listCacheIdentity:'fixture',updateTopics:['session']});
 const answer={...f.row,text:'preview',truncated:true,detailCursor:f.row.key},tool={...f.row,key:'tool',role:'activity',truncated:true};
 const page={...f.page,rows:[answer,tool],index:[answer,tool]};
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,active:()=>true,onTransfer:size=>sizes.push(size),request:async url=>{
  const query=new URL(url,'https://fixture').searchParams;calls.push(Object.fromEntries(query));
  if(query.get('mode')==='recent')return page;
  assert.equal(query.get('key'),answer.key);
  const offset=Number(query.get('offset'));
  return {key:answer.key,version:answer.version,offset,text:offset?'尾部':'完整',next:offset?null:2,files:[]};
 }};
 await f.window.BridgeChatSync.prefetch(target);
 assert.equal(calls[0].turnLimit,'2');assert.deepEqual(calls.map(call=>call.mode),['recent','body','body']);
 assert.deepEqual(calls.slice(1).map(call=>call.offset),['0','2']);assert(sizes.every(size=>size>0));
 assert.equal((await f.cache.localPreview(f.scope)).rows[0].text,'preview');
 assert.equal((await f.cache.previewBody(f.scope,{key:answer.key,version:answer.version,offset:2})).text,'尾部');
});

test('lazy activity boundaries survive cached body reuse and offline row projection',async()=>{
 const f=await fixture(),params={key:f.row.key,offset:0,version:f.row.version};
 const body={key:f.row.key,version:f.row.version,offset:0,text:'🧭\n\noutput',next:null,activityInputLength:1,activityOutputOffset:3};
 await f.cache.write(f.scope,'body',params,body);
 const cached=await f.cache.read(f.scope,'body',params),recent=await f.cache.read(f.scope,'recent',{});
 assert.equal(cached.activityInputLength,1);assert.equal(cached.activityOutputOffset,3);
 assert.equal(recent.rows[0].activityInputLength,1);assert.equal(recent.rows[0].activityOutputOffset,3);
});

test('operation identity survives saved history and lazy body metadata without storing arbitrary fields',async()=>{
 const f=await fixture();
 const row={...f.row,role:'activity',kind:'commandExecution',toolName:'exec_command',activityType:'file-read',commandActions:[{type:'read'}],privateToolInput:'must not persist'};
 await f.cache.write(f.scope,'recent',{}, {...f.page,version:'icons',rows:[row],index:[row]});
 const first=(await f.cache.read(f.scope,'recent',{})).rows[0];
 assert.equal(first.activityType,'file-read');assert.deepEqual(Array.from(first.commandActions,action=>action.type),['read']);assert.equal(first.privateToolInput,undefined);
 const params={key:row.key,version:row.version,offset:0};
 await f.cache.write(f.scope,'body',params,{key:row.key,version:row.version,offset:0,text:'output',next:null,activityType:'file-read',commandActions:[{type:'read'}]});
 const body=await f.cache.read(f.scope,'body',params),recent=(await f.cache.read(f.scope,'recent',{})).rows[0];
 assert.equal(body.activityType,'file-read');assert.equal(recent.activityType,'file-read');assert.deepEqual(Array.from(recent.commandActions,action=>action.type),['read']);
});

test('sleep timing survives cached page validation and disappears when the step ends',async()=>{
 const f=await fixture(),sleep={durationMs:61000,startedAt:1780000000000,running:true};
 const row={...f.row,role:'activity',kind:'processPage',turnStatus:'inProgress',sleep};
 await f.cache.write(f.scope,'recent',{}, {...f.page,version:'waiting',rows:[row],index:[row]});
 const first=await f.cache.read(f.scope,'recent',{});
 assert.deepEqual({...first.rows[0].sleep},sleep);
 const finished={...row,version:'finished'};delete finished.sleep;
 await f.cache.write(f.scope,'recent',{}, {...f.page,version:'awake',rows:[finished],index:[finished]});
 assert.equal((await f.cache.read(f.scope,'recent',{})).rows[0].sleep,undefined);
});

test('a changed body version cannot persist new chunks with the old cached row preview',async()=>{
 const f=await fixture();let writes=0;
 f.cache.write=async()=>{writes++;};
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async()=>({key:f.row.key,version:'edited',offset:0,text:'Edited full text',next:null,files:[]})};
 const result=await f.read(target,'body',{key:f.row.key,version:f.row.version,offset:100},'manual',()=>true);
 assert.equal(result.version,'edited');assert.equal(writes,0);
 assert.equal(f.cache.resident.get(f.scope)?.pages.size||0,0);
});

test('a fresh online page can paint while an earlier cache commit is still pending',async()=>{
 const f=await fixture(),known=await f.cache.known(f.scope,'recent',{});let release;
 const gate=new Promise(resolve=>{release=resolve;});f.cache.pending.set(f.scope,gate);
 const pending=f.cache.write(f.scope,'recent',{},f.page,{source:'live',validation:known});
 try{
  const result=await Promise.race([pending,new Promise(resolve=>setTimeout(()=>resolve(null),80))]);
  assert.equal(result?.rows?.[0]?.text,f.row.text);
 }finally{release();await pending;await f.cache.pending.get(f.scope);}
});


test('native imports, state queries and writes cannot hold an authenticated online response',async()=>{
 const f=await fixture(),calls=[];
 f.window.CodexBridgeNativeOffline={request:command=>{calls.push(command.type);return new Promise(()=>{});}};
 f.cache.known=()=>{throw Error('foreground must not import the archive');};
 const target={scope:f.scope,url:'/fixture/sync',request:async()=>f.page,authorized:()=>true};
 const page=await Promise.race([f.read(target,'recent',{},'manual',()=>true),new Promise(resolve=>setTimeout(()=>resolve(null),100))]);
 assert.equal(page?.rows?.[0]?.text,f.row.text);
 assert(calls.every(type=>type==='state'));
});

test('native foreground keeps resident versions for incremental refresh while persistence is pending',async()=>{
 const f=await fixture();f.window.CodexBridgeNativeOffline={request:()=>new Promise(()=>{})};
 let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async url=>{
  if(requests++===0)return f.page;
  assert(new URL(url,'https://fixture').searchParams.getAll('known').includes('answer:content'));
  return {...f.page,rows:[],notModified:true};
 }};
 await f.read(target,'recent',{},'manual',()=>true);
 const page=await f.read(target,'recent',{},'live',()=>true);
 assert.equal(page.rows[0].text,f.row.text);assert.equal(page.files[0].path,'/audit/report.md');
});

test('clearing cached turns invalidates an in-flight native foreground response',async()=>{
 const f=await fixture();f.window.CodexBridgeNativeOffline={request:async()=>({})};
 let reply;const pending=new Promise(resolve=>{reply=resolve;});
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:()=>pending};
 const read=f.read(target,'recent',{},'live',()=>true);
 f.cache.cleared({[f.scope]:['turn']},false);reply(f.page);
 assert.equal(await read,null);
});


test('a prior native deletion revision does not invalidate a newly authorized manual first screen',async()=>{
 const f=await fixture(),events=[];
 f.window.dispatchEvent=event=>events.push(event.type);
 f.window.CodexBridgeNativeOffline={request:async()=>({clearRevision:'2',tombstones:{[f.cache.scopes.get(f.scope).sessionId]:['turn']}})};
 f.cache.nativeState={clearRevision:'2'};
 await f.cache.state(f.scope);
 assert(!events.includes('bridge-cache-cleared'));
 f.window.CodexBridgeNativeOffline.request=async()=>({clearRevision:'3',tombstones:{[f.cache.scopes.get(f.scope).sessionId]:['new-clear']}});
 await f.cache.state(f.scope);
 assert(events.includes('bridge-cache-cleared'));
});


test('a late native binding cannot persist a response after the account generation changes',async()=>{
 const f=await fixture();f.window.CodexBridgeNativeOffline={request:async()=>({})};
 let release;f.cache.nativeReady=new Promise(resolve=>{release=resolve;});
 const validation=f.cache.onlineKnown(f.scope,'recent');
 const writing=f.cache.commit(f.scope,'recent',{},f.page,{validation,source:'manual'});
 f.cache.generation++;release({clearRevision:'0'});
 assert.equal((await writing).discarded,true);
});

// Check the actual cache deadline and advance it after pending microtasks.
// Racing two real timers also measures scheduling delays in the test worker.
const cacheTimers={
 setTimeout(callback,delay){assert.equal(delay,50);return setImmediate(callback);},
 clearTimeout:clearImmediate,
};
for(const blocked of ['known','write'])test('browser foreground displays a fresh page while cache '+blocked+' is stalled',{timeout:2000},async()=>{
 const f=await fixture(cacheTimers);
 f.cache[blocked]=()=>new Promise(()=>{});
 let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async()=>{requests++;return f.page;}};
 const page=await f.read(target,'recent',{},'manual',()=>true);
 assert.equal(page?.rows?.[0]?.text,f.row.text);
 assert.equal(requests,1);
});

test('browser body reads bypass stalled disk and reuse the authorized resident chunk',{timeout:2000},async()=>{
 const f=await fixture(cacheTimers);f.cache.disk.get=()=>new Promise(()=>{});
 const body={key:f.row.key,version:f.row.version,offset:0,text:f.row.text,next:null,files:f.files};let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async()=>{requests++;return body;}};
 const params={key:body.key,version:body.version,offset:0};
 for(let i=0;i<2;i++){
  const page=await f.read(target,'body',params,'manual',()=>true);
  assert.equal(page?.text,body.text);assert.equal(page.files[0].path,f.files[0].path);
 }
 assert.equal(requests,1);
});

test('browser live refresh reuses resident versions and drops responses invalidated by clearing',async()=>{
 const f=await fixture();f.cache.write=()=>new Promise(()=>{});let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async url=>{
  if(requests++===0)return f.page;
  assert(new URL(url,'https://fixture').searchParams.getAll('known').includes('answer:content'));
  return {...f.page,rows:[],notModified:true};
 }};
 await f.read(target,'recent',{},'manual',()=>true);
 assert.equal((await f.read(target,'recent',{},'live',()=>true)).rows[0].text,f.row.text);
 let reply;target.request=()=>new Promise(resolve=>{reply=resolve;});
 const pending=f.read(target,'recent',{},'live',()=>true);
 f.cache.cleared({[f.scope]:['turn']},false);reply(f.page);
 assert.equal(await pending,null);
});

test('browser falls back to a full authenticated page when a cache index probe stalls',async()=>{
 const f=await fixture();
 f.cache.known=async()=>Object.assign(new URLSearchParams('indexOnly=1'),{probe:true,generation:f.cache.generation,epoch:f.cache.epoch});
 f.cache.afterProbe=()=>new Promise(()=>{});let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async()=>requests++===0?{...f.page,rows:[],indexOnly:true}:f.page};
 const page=await Promise.race([f.read(target,'recent',{},'manual',()=>true),new Promise(resolve=>setTimeout(()=>resolve(null),150))]);
 assert.equal(page?.rows[0]?.text,f.row.text);assert.equal(requests,2);
});

test('a resident browser body cannot return after a clear during the bounded disk lookup',async()=>{
 const f=await fixture(),body={key:f.row.key,version:f.row.version,offset:0,text:f.row.text,next:null,files:f.files};let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async()=>{requests++;return body;}};
 const params={key:body.key,version:body.version,offset:0};
 await f.read(target,'body',params,'manual',()=>true);
 f.cache.read=()=>new Promise(()=>{});
 const pending=f.read(target,'body',params,'manual',()=>true);
 f.cache.cleared({[f.scope]:['turn']},false);
 assert.equal(await pending,null);assert.equal(requests,1);
});

for(const stalled of [false,true])test('browser conditional page '+(stalled?'falls back when indexed rows stall':'rehydrates expanded indexed rows without retransmission'),async()=>{
 const f=await fixture();
 f.cache.known=async()=>Object.assign(new URLSearchParams('known=answer:content'),{generation:f.cache.generation,epoch:f.cache.epoch,revision:0,resident:new Map(),bans:new Set()});
 if(stalled)f.cache.disk.get=()=>new Promise(()=>{});
 let requests=0;
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async()=>requests++===0?{...f.page,rows:[],notModified:true}:f.page};
 const page=await Promise.race([f.read(target,'recent',{},'manual',()=>true),new Promise(resolve=>setTimeout(()=>resolve(null),150))]);
 assert.equal(page?.rows[0]?.text,f.row.text);assert.equal(requests,stalled?2:1);
});

test('native process steps and body updates retain the position of their own conversation group',async()=>{
 const f=await fixture(),saved=[];
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.type==='merge')saved.push(...event.turns.flatMap(t=>t.messages));
  return {recordPages:1,clearRevision:'0',tombstones:{}};
 }};
 await f.cache.nativeChanged();
 const row=(key,order,extra={})=>({key,order,role:'activity',version:'v',turnId:'t',text:key,...extra});
 const write=(mode,params,rows,turns=[])=>f.cache.write(f.scope,mode,params,{version:'v',rows,index:rows,turns});
 const headers=[row('q',-101,{role:'user'}),row('process-one',-100,{kind:'processPage'}),
  row('notice',-98,{role:'error'}),row('process-two',-97,{kind:'processPage'}),row('a',-96,{role:'assistant',phase:'final_answer'})];
 await write('recent',{},headers,[{id:'t',status:'completed',startedAt:1000,completedAt:2579000}]);
 const result=await write('process',{key:'epoch.process-one'},[row('step-0',0),row('step-1',1)]);
 await write('process',{key:'process-two'},[row('step-2',0,{truncated:true})]);
 await f.cache.write(f.scope,'body',{key:'step-2',offset:0},{key:'step-2',version:'v',offset:0,text:'body',next:null});
 assert.deepEqual(Array.from(result.rows,r=>r.order),[0,1]);
 const [first,second,third,body]=saved.slice(-4);
 assert(first.order>-100&&second.order>first.order&&second.order<-98);
 assert(third.order>-97&&third.order<-96);
 assert.equal(body.order,third.order);
 assert.equal(saved[4].row.turnStatus,'completed');
 assert.equal(saved[4].row.turnCompletedAt,2579000);
});

test('resident process hints exclude messages and other process groups',async()=>{
 const f=await fixture();
 f.cache.onlinePage(f.scope,'recent',{},f.page,f.cache.onlineKnown(f.scope,'recent'));
 for(const group of ['one','two']){
  const params={key:group,after:'latest'},row={key:'step-'+group,version:'v',turnId:'turn',order:0,text:group};
  f.cache.onlinePage(f.scope,'process',params,{version:group,index:[row],rows:[row]},f.cache.onlineKnown(f.scope,'process',params));
 }
 const known=f.cache.onlineKnown(f.scope,'process',{key:'one',after:'latest'},'live');
 assert.deepEqual(Array.from(known.getAll('known')),['step-one:v']);
});

test('process validators follow the requested edge across pages, limits and pending writes',async()=>{
 const {cache,scope}=await fixture(),key='group';
 const rows=Array.from({length:240},(_,order)=>({key:'k'+order,version:'v'+order,turnId:'turn',order,text:String(order)}));
 for(let i=0;i<240;i+=80){
  const params={key,limit:80,...(i?{after:rows[i-1].key}:{})},items=rows.slice(i,i+80);
  const page={version:'page'+i,rows:items,index:items};
  cache.onlinePage(scope,'process',params,page,cache.onlineKnown(scope,'process',params));
  await cache.write(scope,'process',params,page);
 }
 for(const [range,start,step,count] of [[{},0,1,20],[{before:'k173',limit:60},172,-1,60],
    [{after:'k108',limit:80},109,1,80],[{after:'latest'},239,-1,100],[{before:'k3'},2,-1,3]]){
  const params={key,...range},expected=Array.from({length:count},(_,i)=>{const n=start+i*step;return 'k'+n+':v'+n;});
  for(const hints of [cache.onlineKnown(scope,'process',params,'live'),await cache.known(scope,'process',params)]){
   assert.deepEqual(hints.getAll('known'),expected);assert(!hints.has('indexOnly'));
  }
 }
 const tail={key:'tail'},last=rows.slice(-20);
 cache.onlinePage(scope,'process',{...tail,after:'latest'},{index:last,rows:last},cache.onlineKnown(scope,'process',tail));
 assert.deepEqual(cache.onlineKnown(scope,'process',tail).getAll('known'),[]);
 const initial={key,limit:80};
 assert.equal(cache.onlineKnown(scope,'process',initial).get('ifVersion'),'page0');
 cache.memory(scope).rows.get('k15').version='edited';
 for(const hints of [cache.onlineKnown(scope,'process',initial),await cache.known(scope,'process',initial)]){
  assert(!hints.has('ifVersion'));assert(hints.getAll('known').includes('k15:edited'));
 }
 const other={key:'other'},step={...rows[150],key:'different'};
 cache.onlinePage(scope,'process',other,{index:[step],rows:[step]},cache.onlineKnown(scope,'process',other));
 const params={key,before:step.key};
 assert.deepEqual(cache.onlineKnown(scope,'process',params).getAll('known'),[]);
});

test('process hint budget retains the nearest resident versions instead of dropping a full window',async()=>{
 const {cache,scope}=await fixture(),params={key:'process-'+'d'.repeat(24),after:'latest'};
 const rows=Array.from({length:100},(_,order)=>({key:'a'.repeat(24)+'-'+(100000000+order),version:'b'.repeat(24),order,turnId:'turn',text:'held'}));
 const page={index:rows,rows,version:'c'.repeat(24)};
 cache.onlinePage(scope,'process',params,page,cache.onlineKnown(scope,'process',params));
 await cache.write(scope,'process',params,page);
 for(const hints of [cache.onlineKnown(scope,'process',params,'live'),await cache.known(scope,'process',params)]){
  const validators=hints.getAll('known');
  assert(validators.length>=90&&validators.length<100);
  assert.deepEqual(validators,rows.slice().reverse().slice(0,validators.length).map(row=>row.key+':'+row.version));
  assert.equal(hints.get('ifVersion'),page.version);assert(!hints.has('indexOnly'));
  const query=new URLSearchParams({mode:'process',...params});
  for(const [name,value]of hints)query.append(name,value);
  assert(query.toString().length<=6500);
 }
});

test('a wider process read follows only the previous saved cursor, up to four pages in this scope',async()=>{
 const {cache,scope}=await fixture(),key='active',params={key,before:'k100',limit:80};
 const rows=Array.from({length:100},(_,order)=>({key:'k'+order,version:'v'+order,turnId:'turn',order,text:String(order)}));
 for(let i=0;i<100;i+=20){
  const items=rows.slice(i,i+20),page={version:'p'+i,index:items,rows:items,previous:items[0].key};
  await cache.write(scope,'process',{key,before:'k'+(i+20)},page);
  await cache.write(scope,'process',{key:'other',before:'k'+(i+20)},{...page,index:[{...items[0],key:'different'}]});
 }
 cache.resident.clear();
 const get=cache.disk.get.bind(cache.disk),lookups=[];
 cache.disk.get=async (s,kind,keys)=>{assert.equal(s,scope);if(kind==='page')lookups.push(keys);return get(s,kind,keys);};
 const known=cache.onlineKnown(scope,'process',params,'live');
 const hints=await cache.localHints(scope,'process',params,known);
 assert.deepEqual(hints.getAll('known'),rows.slice(20).reverse().map(row=>row.key+':'+row.version));
 assert.equal(lookups.length,4);assert(!hints.has('ifVersion'));assert(!hints.has('omitTurn'));
 const partial=await cache.localHints(scope,'process',{...params,limit:60},known);
 assert.deepEqual(partial.getAll('known'),hints.getAll('known').slice(0,60));
 lookups.length=0;
 assert.equal(await cache.localHints(scope,'process',params,hints),null);
 assert.equal(lookups.length,0);
});

test('cold process hints stop on cancellation, revocation, clearing or a changed cache epoch',async()=>{
 for(const action of ['cancel','revoke','clear','epoch']){
  const {cache,scope}=await fixture(),params={key:'group',before:'k20',limit:80};
  const step={key:'k19',version:'v',turnId:'turn',order:19,text:'saved'};
  await cache.write(scope,'process',{key:'group',before:'k20'},{version:'held',previous:step.key,rows:[step],index:[step]});
  cache.resident.clear();
  const known=cache.onlineKnown(scope,'process',params,'live'),get=cache.disk.get.bind(cache.disk);
  let active=true,reads=0;
  cache.disk.get=async (...args)=>{
   const result=await get(...args);reads++;
   if(action==='cancel')active=false;
   if(action==='revoke')await cache.suspend('logout');
   if(action==='clear')cache.cleared({[scope]:['turn']},false);
   if(action==='epoch')cache.requireValidation();
   return result;
  };
  assert.equal(await cache.localHints(scope,'process',params,known,null,()=>active),null,action);
  assert.equal(reads,1,action);
 }
});

test('process tombstones stop native archive probes before a removed step can be read',async()=>{
 const {cache,scope,window}=await fixture(),params={key:'group',after:'latest'};
 const header={key:params.key,turnId:'gone',version:'v',role:'activity'};
 cache.onlinePage(scope,'recent',{}, {index:[header],rows:[header]},cache.onlineKnown(scope,'recent'));
 const calls=[],session=cache.scopes.get(scope).sessionId;
 const state=cache.nativeState={clearRevision:'4',tombstones:{[session]:['gone']}};
 window.CodexBridgeNativeOffline={request:async event=>{calls.push(event.type);return state;}};
 assert.equal(cache.onlineKnown(scope,'process',params,'live').skip,true);
 const known=Object.assign(new URLSearchParams({indexOnly:'1'}),{process:params,scope,bans:new Set(['gone']),
   source:'live',generation:cache.generation,epoch:cache.epoch,revision:0,clearRevision:state.clearRevision});
 const held=await cache.afterProbe(known,{index:[{key:'step',turnId:'gone',version:'v'}]});
 assert.equal(held?.skip,true);assert(!held.has('omitTurn'));assert.deepEqual(calls,[]);
});

test('cleared process groups stay hidden without sending unsupported turn filters for other groups',async()=>{
 const {cache,scope,read}=await fixture();
 const header={key:'active',version:'v',turnId:'current',kind:'processPage',order:1};
 const page={version:'page',index:[header],rows:[header]};
 cache.onlinePage(scope,'recent',{},page,cache.onlineKnown(scope,'recent'));
 await cache.write(scope,'recent',{},page);
 cache.cleared({[scope]:['other']},false);
 const params={key:'active',after:'latest'},queries=[];
 const step={key:'child',turnId:'current',version:'step',order:0,text:'live'};
 const target={scope,url:'/sync',request:async path=>{
  queries.push(new URL(path,'https://test.invalid').searchParams);
  return {index:[step],rows:[step],version:'current-page'};
 }};
 const value=await read(target,'process',params,'live');
 assert.equal(value.rows[0].text,'live');assert.equal(queries.length,1);
 assert(!queries[0].has('omitTurn'));
 assert(!cache.onlineKnown(scope,'process',params,'live').has('omitTurn'));
 assert.equal(cache.onlineKnown(scope,'recent',{},'live').get('omitTurn'),'other');
 cache.onlinePage(scope,'recent',{},page,cache.onlineKnown(scope,'recent',{},'live'));
 cache.memory(scope).rows.delete(header.key); // The 400-row resident cap can evict the group header.
 const valid=cache.onlineKnown(scope,'process',params,'live');
 assert(!valid.skip);
 cache.cleared({[scope]:['current']},false);
 assert.equal(cache.onlinePage(scope,'process',params,{index:[step],rows:[step]},valid).discarded,true);
 assert.equal(await read(target,'process',params,'live'),null);
 assert.equal(queries.length,1);assert(cache.memory(scope).bans.has('current'));
});

test('a browser index probe reuses displayed versions before their disk commit finishes',async()=>{
 const f=await fixture(),row={...f.row,version:'fresh',text:'fresh'};
 const page={...f.page,version:'fresh-page',rows:[row],index:[row]};
 f.cache.onlinePage(f.scope,'recent',{},page,f.cache.onlineKnown(f.scope,'recent'));
 const known=Object.assign(new URLSearchParams('indexOnly=1'),f.cache.onlineKnown(f.scope,'recent'),{lookup:f.scope,probe:true});
 const result=await f.cache.afterProbe(known,{...page,rows:[],indexOnly:true});
 assert.equal(result.get('ifVersion'),'fresh-page');
 assert.equal(result.resident.get(row.key).text,'fresh');
});

test('process lookup includes page manifests whose persistence is still pending',async()=>{
 const f=await fixture(),params={key:'group',after:'latest'};
 const rows=Array.from({length:100},(_,i)=>({key:'saved-'+i,version:'v',turnId:'turn',order:i,text:String(i)}));
 await f.cache.write(f.scope,'process',params,{version:'saved',rows,index:rows});
 const fresh=Array.from({length:20},(_,i)=>({key:'new-'+i,version:'v',turnId:'turn',order:100+i,text:String(i)}));
 f.cache.onlinePage(f.scope,'process',params,{version:'fresh',rows:fresh,index:fresh},f.cache.onlineKnown(f.scope,'process',params));
 const known=await f.cache.known(f.scope,'process',{key:'group',before:'new-0'},'manual');
 assert(!known.has('indexOnly'));
 assert.deepEqual(known.getAll('known'),rows.slice(-20).reverse().map(row=>row.key+':v'));
});

test('turn patch reads follow desktop history scans without changing the file or touching the body cache',async()=>{
 const f=await fixture(),requests=[];
 const target={scope:f.scope,url:'/api/sessions/chat/sync?host=fixture',request:async url=>{
   const query=new URL(url,'http://fixture').searchParams;
   requests.push(query);
   if(requests.length===1)return {pending:true,scan:'older'};
   if(requests.length===2)return {pending:true,scanReset:true};
   if(requests.length===3)return {pending:true,scan:'retry'};
   return {key:'native-summary',fileIndex:2,version:'v',offset:16000,text:'+turn patch',available:true,next:null};
 }};
 f.cache.read=()=>{throw Error('patch must not read ordinary body cache');};
 f.cache.write=()=>{throw Error('patch must not overwrite ordinary body cache');};
 const result=await f.read(target,'body',{key:'native-summary',version:'v',offset:16000,fileIndex:2},'manual',()=>true);
 assert.equal(result.text,'+turn patch');
 assert.deepEqual(requests.map(q=>q.get('scan')),[null,'older',null,'retry']);
 for(const q of requests){
  q.delete('scan');
  assert.deepEqual(Object.fromEntries(q),{host:'fixture',mode:'body',key:'native-summary',version:'v',offset:'16000',fileIndex:'2'});
 }
 f.window.OfflineChatReader={enabled:true};
 await assert.rejects(()=>f.read(target,'body',{fileIndex:2},'manual',()=>true),/离线/);
 assert.equal(requests.length,4);
});

test('only viewed file chunks with a current summary reach a capable phone, outside the ordinary body cache',async()=>{
 const f=await fixture(),saved=[];
 let revision='0',supported=true,hidden=false;
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.type==='merge')saved.push(event);
  return {recordPages:1,filePatches:supported?1:undefined,clearRevision:revision,
    tombstones:hidden?{[event.sessionId]:['turn']}:{}};
 }};
 await f.cache.nativeChanged();
 const row={key:'summary',version:'v',role:'fileChanges',turnId:'turn',order:1,text:'',
   fileSummary:{files:[{path:'a'},{path:'b'}]}};
 const page={...f.page,rows:[row],index:[row]};
 const params={key:row.key,version:row.version,fileIndex:1,offset:0};
 const wire={...params,available:true,text:'+B 🚀',next:4,other:'private'};
 const target={scope:f.scope,url:'/sync',request:async()=>page};
 await f.read(target,'recent',{},'manual',()=>true);
 target.request=async()=>wire;
 const read=async()=>{
  const value=await f.read(target,'body',params,'manual',()=>true);
  await Promise.all(f.cache.pending.values());return value;
 };
 assert.equal((await read()).text,wire.text);
 const patches=()=>saved.filter(x=>x.patch);
 assert.equal(patches().length,1);
 assert.deepEqual({...patches()[0].patch},{...params,turnId:'turn',text:wire.text,available:true,next:4});
 assert.equal(patches()[0].turns.length,0);
 target.request=async()=>({...wire,context:{gaps:[2,0],complete:true,extra:'private'}});
 await read();
 assert.deepEqual({...patches().at(-1).patch.context},{gaps:[2,0],complete:true});
 target.request=async()=>({...wire,text:'kept\n',next:1,fileContext:1});
 await read();
 assert.equal(patches().length,2);
 await f.read(target,'body',{...params,fileContext:1},'manual',()=>true);
 await Promise.all(f.cache.pending.values());
 assert.deepEqual({...patches().at(-1).patch},{...params,offset:1e9,turnId:'turn',text:'kept\n',fileContext:1,available:true,next:1});
 assert.equal(patches().length,3);
 assert.equal(await f.cache.read(f.scope,'body',{key:'summary',version:'v',offset:0}),null);
 for(const invalid of [{fileIndex:0},{key:'answer'},{version:'old'},{offset:4},{next:0},{available:false}]){
   target.request=async()=>({...wire,...invalid});await read();
 }
 target.request=async()=>wire;supported=false;await read();supported=true;
 target.request=async()=>{revision='1';return wire;};await read();
 hidden=true;await read();
 assert.equal(patches().length,3);
});

test('patch scans stop on cancellation, lost authorization, offline transition or repeated scan cursor',async()=>{
 for(const reason of ['aborted','unauthorized','inactive','offline','repeated','late']){
  const f=await fixture(),signal={aborted:false};
  let calls=0,authorized=true,active=true;
  const target={url:'/sync',authorized:()=>authorized,request:async()=>{
   calls++;
   if(reason==='aborted')signal.aborted=true;
   if(reason==='unauthorized')authorized=false;
   if(reason==='inactive')active=false;
   if(reason==='offline')f.window.OfflineChatReader={enabled:true};
   if(reason==='late'){authorized=false;return {text:'+stale'};}
   return {pending:true,scan:'same'};
  }};
  const read=()=>f.read(target,'body',{key:'file',version:'v',offset:0,fileIndex:0},'manual',()=>active,signal);
  if(reason==='repeated')await assert.rejects(read,/读取失败/);
  else if(reason==='offline')await assert.rejects(read,/离线/);
  else assert.equal(await read(),null);
  assert.equal(calls,reason==='repeated'?2:1);
 }
});

test('browser first screen prefers an authorized resident page over stalled persistence',async()=>{
 const f=await fixture(),known=f.cache.onlineKnown(f.scope,'recent');
 f.cache.onlinePage(f.scope,'recent',{},f.page,known);
 const read=f.cache.disk.readRefs;f.cache.disk.readRefs=()=>new Promise(()=>{});
 try{
  const page=await Promise.race([f.cache.localPreview(f.scope),new Promise(resolve=>setTimeout(()=>resolve(null),80))]);
  assert.equal(page?.rows[0].text,f.row.text);assert.deepEqual(Array.from(page.meta.requests),[]);assert.equal(page.files.length,0);
 }finally{f.cache.disk.readRefs=read;}
 f.cache.requireValidation();assert.equal(await f.cache.localPreview(f.scope),null,'resident previews must retain the existing authorization gate');
 await f.cache.suspend('signed-out');assert.equal(await f.cache.localPreview(f.scope),null);
});

test('older pages cannot evict the last visible head or roll it back after a live update',async()=>{
 const f=await fixture(),{cache,scope}=f;
 const save=(mode,rows,params={},known=cache.onlineKnown(scope,mode,params,'live'))=>
   cache.onlinePage(scope,mode,params,{index:rows,rows,version:'page'},known);
 const previous=cache.onlineKnown(scope,'range',{},'live');
 save('recent',[{...f.row,version:'newer',text:'current'}]);
 save('range',[f.row],{},previous);
 for(let i=0;i<6;i++)save('older',Array.from({length:80},(_,j)=>({...f.row,key:i+'-'+j,turnId:'old'})),{before:String(i)});
 assert.equal(cache.memory(scope).rows.size,400);
 assert.equal((await cache.localPreview(scope)).rows[0].text,'current');
 assert.ok(cache.onlineKnown(scope,'recent').has('ifVersion'));
});

test('pending owner history cannot replace either resident or persisted first screens',async()=>{
 const f=await fixture(),known=f.cache.onlineKnown(f.scope,'recent');
 f.cache.onlinePage(f.scope,'recent',{},f.page,known);
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,
  request:async()=>({index:[],rows:[],meta:{loadingHistory:true},version:'pending'})};
 const response=await f.read(target,'recent',{},'live',()=>true);
 assert.equal(response.meta.loadingHistory,true);
 assert.equal((await f.cache.localPreview(f.scope)).rows[0].text,f.row.text);
 await f.cache.pending.get(f.scope);
 f.cache.resident.clear();assert.equal((await f.cache.localPreview(f.scope)).rows[0].text,f.row.text);
});

test('native background blocks local preview while foreground offline can still read it',async()=>{
 const f=await fixture();let previews=0,requests=0;
 const preview=f.cache.localPreview.bind(f.cache);f.cache.localPreview=scope=>{previews++;return preview(scope);};
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async()=>{requests++;return f.page;}};
 f.window.BridgeChatForeground=false;
 let pending=f.window.BridgeChatSync.begin(target,()=>true);await pending.promise;
 assert.equal(previews,0);assert.equal(pending.preview,null);assert.equal(requests,0);pending.close();
 f.window.BridgeChatForeground=true;f.navigator.onLine=false;
 pending=f.window.BridgeChatSync.begin(target,()=>true);
 assert.equal((await pending.preview).rows[0].text,f.row.text);await pending.promise;
 assert.equal(previews,1);assert.equal(requests,0);assert.equal(pending.mayPreview(),true);
 f.window.BridgeChatForeground=false;assert.equal(pending.mayPreview(),false,'an in-flight preview cannot enter a background App');
 f.window.BridgeChatForeground=true;f.document.hidden=true;assert.equal(pending.mayPreview(),false);pending.close();
});

function bodyFixture(f){
 const requests=[],key='a'.repeat(24)+'-0';
 const stamp=text=>require('node:crypto').createHash('sha256').update(text).digest('hex').slice(0,24);
 const target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async url=>{
  const query=new URL(url,'https://fixture.invalid').searchParams;
  requests.push(query);
  if(query.get('mode')==='recent')return recent(query);
  return detail(query);
 }};
 let recent,detail;
 const show=async(text,delta={},source='live')=>{
  const version=stamp(text),row={key,version,role:'assistant',turnId:'turn',turnStatus:'inProgress',
   bodyChars:[...text].length,bodyHash:version,text:Array.from(text).slice(0,6000).join(''),truncated:true,...delta};
  recent=()=>({bodySync:1,rows:[{...row}],index:[{key,version,turnId:'turn',role:row.role}],version,files:[]});
  detail=q=>{
   const offset=+q.get('offset'),width=+(q.get('blocks')||1)*16000;
   const chars=Array.from(text).slice(offset,offset+width);
   const parts=[],kept=[];
   for(let i=0;i<chars.length;i+=16000){
    const chunk=chars.slice(i,i+16000);
    const hint=q.getAll('reuse').map(item=>item.split(':')).find(([index])=>+index===i/16000);
    const size=hint&&stamp(chunk.slice(0,+hint[1]).join(''))===hint[2]?+hint[1]:0;
    kept.push(size);parts.push(chunk.slice(size).join(''));
   }
   return {key,version,offset,next:offset+width<row.bodyChars?offset+width:null,text:parts.join(''),kept,files:[]};
  };
  return (await f.read(target,'recent',{},source,()=>true)).rows[0];
 };
 const read=(row,offset=0,source='manual')=>f.read(target,'body',{key,version:row.version,offset},source,()=>true);
 return {requests,key,target,show,read,stamp,settle:()=>Promise.all(f.cache.pending.values())};
}

test('a verified live suffix crosses a Unicode block boundary without a second request',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 let text='a😀'.repeat(15999)+'尾',row=await b.show(text);
 assert.equal((await b.read(row)).text,text);
 assert.equal(b.requests[1].get('blocks'),'2');
 assert.equal(b.requests[1].get('reuse'),'0:6000:'+b.stamp(row.text));
 for(const append of ['好🪐','a','\n','第二行']){
  const prior=row;text+=append;
  row=await b.show(text,{textOffset:6000,text:'',bodyBase:prior.version,bodyTail:append});
  const q=b.requests.at(-1);
  assert.equal(q.get('prefix'),[b.key,6000,b.stamp(prior.text),prior.bodyChars,prior.bodyHash,1].join(':'));
  assert.equal(row.text,prior.text);
  const part=await b.read(row);
  assert.equal(part.next,null);assert.equal(part.text,text);
 }
 assert.equal(b.requests.length,6);
 await b.settle();
 f.cache.resident.clear();
 const saved=await f.cache.read(f.scope,'body',{key:b.key,version:row.version,offset:32000});
 assert.equal(saved.text,Array.from(text).slice(32000).join(''));
});

test('network recovery sends preview hashes without carrying body access across validation',async()=>{
 const f=await fixture(),b=bodyFixture(f),text='文😀'.repeat(16000);
 const row=await b.show(text);assert.equal((await b.read(row)).text,text);
 await b.settle();f.cache.requireValidation();
 assert.equal(f.cache.residentBody(f.scope,b.key,16000),undefined);
 assert.equal(f.cache.permitted(f.scope),false);
 const next=await b.show(text+' Live-P3',{textOffset:6000,text:'',bodyBase:row.version},'manual');
 const q=b.requests.at(-1);
 assert.equal(q.get('prefix'),[b.key,6000,b.stamp(row.text),row.bodyChars,row.bodyHash].join(':'));
 assert.equal(q.has('frame'),false);
 assert.equal(next.text,row.text);
 let offset=0,body='';
 while(offset!==null){
  const part=await b.read(next,offset);
  assert.ok(part.next===null||part.next>offset);
  body+=part.text;offset=part.next;
 }
 assert.equal(body,text+' Live-P3');
});

test('a gateway that rejects recovery hints gets one plain read and stays on the older path',async()=>{
 const f=await fixture(),b=bodyFixture(f),text='reply'.repeat(1800);
 await b.show(text);await b.settle();f.cache.requireValidation();
 const original=b.target.request,attempts=[];
 b.target.request=async url=>{
  const hinted=new URL(url,'https://fixture.invalid').searchParams.has('prefix');
  attempts.push(hinted);
  if(hinted)throw Object.assign(Error('unknown parameter'),{status:400});
  const wire=await original(url);delete wire.bodySync;return wire;
 };
 assert.equal((await b.show(text+'x')).text,text.slice(0,6000));
 f.cache.requireValidation();await b.show(text+'xy');
 assert.deepEqual(attempts,[true,false,false]);
});

test('a growing reply larger than the page cache does not resend old windows when persistence stalls',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 let text='头😀'.repeat(319999)+'尾',row=await b.show(text);
 async function finish(){
  let offset=0,body='';
  while(offset!==null){
   const part=await b.read(row,offset);
   body+=part.text;offset=part.next;
  }
  assert.equal(body,text);
 }
 await finish();await b.settle();
 const calls=b.requests.length;
 const read=f.cache.disk.readRefs.bind(f.cache.disk);
 let release;
 const blocked=new Promise(resolve=>{release=resolve;});
 f.cache.disk.readRefs=async(...args)=>{await blocked;return read(...args);};
 try{
  for(const append of ['🤗👍','!', '下一行']){
   const prior=row;text+=append;
   row=await b.show(text,{textOffset:6000,text:'',bodyBase:prior.version,bodyTail:append});
   assert.ok(b.requests.at(-1).get('prefix')?.endsWith(':1'));
   await finish();
  }
  assert.equal(b.requests.length,calls+3,'only the three live page requests');
  assert.ok(f.cache.memory(f.scope).pages.size<=30);
  assert.equal(f.cache.residentBody(f.scope,b.key,0)?.version,row.version);
  f.cache.requireValidation();
  assert.equal(f.cache.residentBody(f.scope,b.key,0),undefined);
 }finally{
  release();f.cache.disk.readRefs=read;await b.settle();
 }
});

test('running blocks belong to one foreground session and leave with its authorization',async()=>{
 for(const action of ['switch','clear','logout','tombstone']){
  const f=await fixture(),b=bodyFixture(f),row=await b.show('a'.repeat(32001));
  await b.read(row);await b.settle();
  assert.equal(f.cache.residentBody(f.scope,b.key,0).version,row.version);
  const other=f.cache.scope('codex','local','chat');
  f.cache.onlineKnown(other,'recent',{},'prefetch');
  assert.equal(f.cache.residentBody(f.scope,b.key,0).version,row.version);
  assert.equal(f.cache.residentBody(other,b.key,0),undefined);
  if(action==='switch')f.cache.onlineKnown(other,'recent',{},'manual');
  if(action==='clear')f.cache.cleared({[f.scope]:['turn']});
  if(action==='logout')await f.cache.suspend('signed-out');
  if(action==='tombstone'){
   const session=f.cache.scopes.get(f.scope).sessionId;
   f.cache.nativeState={tombstones:{[session]:['turn']}};
   const known=f.cache.onlineKnown(f.scope,'body',{},'live');
   assert.equal(await f.cache.bodyWindow(f.scope,row,0,1,known),false);
   continue;
  }
  assert.equal(f.cache.residentBody(f.scope,b.key,0),undefined);
 }
});

test('an edit in the middle uses block checks, and an evicted block alone is fetched again',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 const first='😀'.repeat(16000),last='旧尾部',original=first+'a'.repeat(16000)+last;
 const old=await b.show(original);await b.read(old);await b.settle();
 const changed=first+'b'.repeat(16000)+last,row=await b.show(changed,{textOffset:6000,text:''});
 assert.equal((await b.read(row)).text,changed);
 assert.equal(b.requests.at(-1).getAll('reuse').length,3);
 await b.settle();
 const missing=(await f.cache.disk.list('chunk',f.scope)).find(item=>item.value.offset===16000);
 await f.cache.disk.change(f.scope,[{remove:missing.id}],0);
 f.cache.memory(f.scope).pages.clear();
 const calls=b.requests.length;
 for(const [offset,text] of [[0,first],[16000,'b'.repeat(16000)],[32000,last]])
  assert.equal((await b.read(row,offset)).text,text);
 assert.equal(b.requests.length,calls+1);
 assert.equal(b.requests.at(-1).get('offset'),'16000');
 assert.equal(b.requests.at(-1).get('blocks'),'1');
});

test('a late window after a clear, lost authorization or a connection change never commits',async()=>{
 for(const action of ['clear','auth','epoch']){
  const f=await fixture(),b=bodyFixture(f),row=await b.show('z'.repeat(40000));await b.settle();
  const fetch=b.target.request;
  b.target.request=async url=>{
   const page=await fetch(url);
   if(action==='clear')f.cache.cleared({[f.scope]:['turn']});
   if(action==='auth')b.target.authorized=()=>false;
   if(action==='epoch')f.cache.requireValidation();
   return page;
  };
  assert.equal(await b.read(row),null);
  await b.settle();
  assert.equal((await f.cache.disk.list('chunk',f.scope)).length,0);
 }
});

test('invalid acknowledgements never splice unoffered bytes into a reply, legacy reads remain available',async()=>{
 const f=await fixture(),b=bodyFixture(f),row=await b.show('🪐'.repeat(32001)),fetch=b.target.request;
 b.target.request=async url=>({...await fetch(url),kept:[5999,1,0]});
 await assert.rejects(b.read(row),/读取完整正文失败/);
 await b.settle();assert.equal((await f.cache.disk.list('chunk',f.scope)).length,0);
 b.target.request=async url=>{
  if(url.includes('blocks='))throw Object.assign(Error('unsupported'),{status:400});
  return fetch(url);
 };
 const part=await b.read(row);
 assert.equal(part.next,16000);assert.equal(part.text,'🪐'.repeat(16000));
 assert.equal(b.requests.at(-1).has('blocks'),false);
});

test('phone archive writes keep independent scalar offsets and prefetch never expands its budget',async()=>{
 const f=await fixture(),b=bodyFixture(f),saved=[];
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.type==='merge')saved.push(event);
  return {recordPages:1,allowPrefetch:true,clearRevision:'0',tombstones:{}};
 }};
 await f.cache.nativeChanged();
 const row=await b.show('x😀'.repeat(24001));await b.settle();
 assert.equal((await b.read(row,0,'prefetch')).next,16000);
 assert.equal(b.requests.at(-1).get('blocks'),'1');
 assert.equal((await b.read(row,16000)).next,null);
 await b.settle();
 const pieces=saved.filter(event=>event.turns[0]?.messages[0].bodyParts).flatMap(event=>Object.values(event.turns[0].messages[0].bodyParts));
 assert.deepEqual(pieces.map(p=>[p.offset,p.next,[...p.text].length]),[[0,16000,16000],[16000,32000,16000],[32000,48000,16000],[48000,null,2]]);
 f.cache.resident.clear();await b.show('x😀'.repeat(24001),{},'manual');
 assert.ok(b.requests.at(-1).getAll('known').includes(b.key+':'+row.version));
});

test('only native acknowledgements for this revision can omit unchanged full archive blocks',async()=>{
 for(const accepted of [true,false]){
  const f=await fixture(),b=bodyFixture(f),saved=[];
  f.window.CodexBridgeNativeOffline={request:async event=>{
   const state={recordPages:1,allowPrefetch:true,clearRevision:'0',tombstones:{}};
   if(event.type==='merge'){
    const message=event.turns[0]?.messages[0];
    saved.push(message);
    if(accepted&&message?.reuseBody)state.retained={[message.key]:message.reuseBody.before};
   }
   return state;
  }};
  await f.cache.nativeChanged();
  const text='a'.repeat(64003),old=await b.show(text);await b.read(old);await b.read(old,64000);
  await b.settle();saved.length=0;
  const row=await b.show(text+'!',{textOffset:6000,text:'',bodyBase:old.version,bodyTail:'!'});
  await b.read(row);await b.read(row,64000);await b.settle();
  assert.equal(saved[0].reuseBody.version,old.version);
  assert.equal(saved[0].reuseBody.before,64000);
  assert.deepEqual(saved.flatMap(item=>Object.keys(item.bodyParts||{}).map(Number)),accepted?[64000]:[0,16000,32000,48000,64000]);
  assert.equal(saved.at(-1).bodyParts[64000].text,'aaa!');
  assert.equal((await f.cache.disk.list('chunk',f.scope)).filter(item=>item.value.version===row.version).length,5);
 }
});

test('an in-memory page frame reuses its index and turns without carrying over approval or file authority',async()=>{
 const f=await fixture(),stamp='b'.repeat(24),token='d'.repeat(24);
 const recent=[{...f.page,index:[{key:f.row.key,version:f.row.version,role:'assistant',turnId:'turn'}],
  bodySync:1,frame:stamp,meta:{requests:[{id:'old'}]},turns:[{id:'turn',status:'inProgress'}]},
  {bodySync:1,frame:token,baseFrame:stamp,version:'v2',rows:[{...f.row,version:'edit',text:'changed'}],
   meta:{requests:[]},files:[]},f.page];
 const queries=[],target={scope:f.scope,url:'/fixture/sync',authorized:()=>true,request:async url=>{
  queries.push(new URL(url,'https://fixture.invalid').searchParams);return recent.shift();
 }};
 const read=()=>f.read(target,'recent',{},'live',()=>true);
 await read();const reply=await read();
 assert.equal(queries[1].get('frame'),stamp);assert.equal(reply.index[0].version,'edit');
 assert.equal(reply.turns[0].status,'inProgress');assert.equal(reply.rows[0].text,'changed');
 assert.deepEqual(reply.files,[]);assert.deepEqual(reply.meta.requests,[]);
 f.cache.requireValidation();await read();
 assert.equal(queries[2].has('frame'),false);
});

test('a new WebView reuses a native-only reply after a current authorized index, with no archived grants',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 const scope=f.cache.scope('codex','local','another'),text='🪐好'.repeat(9000),version=b.stamp(text);
 const row={key:b.key,version,role:'assistant',turnId:'turn',text:'🪐好'.repeat(800),truncated:true,bodyChars:18000,bodyHash:version};
 const page={recordPage:1,rows:[row],index:[row],turns:[]},seen=[];
 f.window.OfflineChatReader={projectPage:page=>page};
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.page)return {page};
  if(event.body){
   const {offset}=event.body;
   return {body:{...event.body,text:Array.from(text).slice(offset,offset+16000).join(''),next:offset===0?16000:null,noReferences:true,
    files:[{id:'old'}]}};
  }
  return {recordPages:1,clearRevision:'0',tombstones:{},hasCachedSession:true};
 }};
 await f.cache.nativeChanged();
 const target={scope,url:'/fixture/sync',authorized:()=>true,request:async url=>{
  const params=new URL(url,'https://fixture.invalid').searchParams;seen.push(params);
  return {bodySync:1,index:[{key:b.key,version,role:'assistant',turnId:'turn'}],rows:[],version,meta:{requests:[]},files:[]};
 }};
 const start=f.window.BridgeChatSync.begin(target,()=>true),reply=await start.promise;
 start.close();assert.equal(seen[0].get('known'),b.key+':'+version);
 assert.equal(reply.page.rows[0].text,row.text);
 const body=await f.read(target,'body',{key:b.key,version,offset:0},'manual',()=>true);
 assert.equal(body.text,text);assert.equal(body.files.length,0);assert.equal(seen.length,1);
});

test('slow connections use small windows and a denied reply is never tried as a legacy request',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 f.navigator.connection={effectiveType:'2g'};
 const row=await b.show('x'.repeat(75000));
 const first=await b.read(row);assert.equal(first.next,32000);
 assert.equal(b.requests.at(-1).get('blocks'),'2');
 let calls=0;b.target.request=async()=>{calls++;throw Object.assign(Error('denied'),{status:403});};
 await assert.rejects(b.read(row,32000),/denied/);
 assert.equal(calls,1);
});

async function coldBrowserReply(delay){
 const f=await fixture(),b=bodyFixture(f),text='a'.repeat(127999)+'尾';
 const row=await b.show(text,{},'manual');
 await b.read(row);await b.read(row,64000);await b.settle();
 f.cache.memory(f.scope).pages.clear();
 const disk=f.cache.disk,store={get(id){
  const result=disk.volatile.get(id),request={result};
  const wait=delay(result?.kind==='chunk'?result.value.offset/16000:-1);
  if(wait!==null)setTimeout(()=>request.onsuccess(),wait);
  return request;
 }};
 const open=disk.open;
 disk.open=async()=>({transaction:()=>({objectStore:()=>store})});
 return {f,b,text,row,restore:()=>{disk.open=open;}};
}

test('a browser restores a reply while disk blocks progress past a whole-window timeout',async()=>{
 const {b,text,row,restore}=await coldBrowserReply(i=>i<4?(i+1)*120:280);
 try{
  const before=b.requests.length,first=await b.read(row),last=await b.read(row,first.next);
  assert.equal(first.text+last.text,text);
  assert.equal(b.requests.length,before,'a delayed continuation also stays on disk');
 }finally{restore();}
});

test('no partial disk reply is offered before its deletion marker arrives',async()=>{
 const {f,row,restore}=await coldBrowserReply(i=>i<0?50:0);
 try{
  const disk=f.cache.disk;
  const id=JSON.stringify([f.scope,'local','removed']);
  disk.volatile.set(id,{value:['turn']});
  const known=f.cache.onlineKnown(f.scope,'body',{},'live'),seen=[];
  assert.equal(await f.cache.bodyWindow(f.scope,row,0,4,known,parts=>seen.push(parts)),false);
  assert.deepEqual(seen,[]);
 }finally{restore();}
});

test('a stalled browser block preserves its neighbours and cannot revive a cleared turn',async()=>{
 for(const clear of [false,true]){
  const {f,b,text,row,restore}=await coldBrowserReply(i=>i===1?null:0);
  try{
   const before=b.requests.length,read=b.read(row);
   if(clear){
    await new Promise(resolve=>setTimeout(resolve,50));
    f.cache.cleared({[f.scope]:['turn']});
    assert.equal(await read,null);assert.equal(b.requests.length,before);
   }else{
    const first=await read;
    assert.equal(first.next,16000);
    const request=b.target.request;
    b.target.request=async url=>{restore();return request(url);};
    const part=await b.read(row,first.next);
    assert.equal(first.text+part.text,text.slice(0,32000));
    assert.deepEqual(b.requests.slice(before).map(q=>[q.get('offset'),q.get('blocks')]),[['16000','1']]);
    await b.settle();
   }
  }finally{restore();}
 }
});

async function coldNativeReply(f,b,read,text='a'.repeat(63999)+'尾'){
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.body){
   const {offset}=event.body,index=offset/16000;
   const part={...event.body,text:text.slice(offset,offset+16000),noReferences:true,next:offset+16000>=text.length?null:offset+16000};
   return {body:await read(index,part)};
  }
  return {recordPages:1,clearRevision:'0',tombstones:{},hasCachedSession:true};
 }};
 await f.cache.nativeChanged();
 f.cache.scopes.get(f.scope).nativeHasHistory=true;
 const row=await b.show(text,{turnStatus:'completed'},'manual');
 await b.settle();
 return {text,row};
}

test('a progressing native archive keeps a slow window local across a cold WebView reopen',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 const {text,row}=await coldNativeReply(f,b,(i,part)=>new Promise(resolve=>setTimeout(()=>resolve(part),140*(i+1))));
 const result=await b.read(row);
 assert.equal(result.text,text);
 assert.equal(b.requests.length,1,'the validated recent page was the only network read');
});

test('a cold native continuation can wait one extra interval for a queued second window',async()=>{
 const f=await fixture(),b=bodyFixture(f),reads=[];
 const {text,row}=await coldNativeReply(f,b,async(i,part)=>{
  reads.push(i);
  if(i>=4)await new Promise(resolve=>setTimeout(resolve,500));
  return part;
 },'a'.repeat(131110)+'尾');
 const first=await b.read(row);
 assert.equal(first.next,64000);
 const last=await b.read(row,first.next);
 assert.equal(first.text+last.text,text);
 assert.equal(last.next,null);
 assert.deepEqual(reads,[0,1,2,3,4,5,6,7,8]);
 assert.equal(b.requests.length,1,'the validated recent page was the only network read');
});

test('a stalled native continuation still falls back, and an inactive one never reuses late data',async()=>{
 await Promise.all(['stalled','clear','revoke','switch','edit'].map(async action=>{
  const f=await fixture(),b=bodyFixture(f);
  let release,started,active=true;
  const hold=new Promise(resolve=>{release=resolve;}),ready=new Promise(resolve=>{started=resolve;});
  const {row,text}=await coldNativeReply(f,b,async(i,part)=>{
   if(i>=4){started();await hold;}
   return part;
  },'a'.repeat(131110)+'尾');
  const first=await b.read(row);
  const load=f.read(b.target,'body',{key:row.key,version:row.version,offset:first.next},'manual',()=>active);
  await ready;
  if(action==='stalled'){
   const last=await load;release();
   assert.equal(first.text+last.text,text);
   assert.deepEqual(b.requests.slice(1).map(q=>[q.get('offset'),q.get('blocks')]),[['64000','5']]);
   return;
  }
  await new Promise(resolve=>setTimeout(resolve,450));
  if(action==='clear')f.cache.cleared({[f.scope]:['turn']});
  if(action==='revoke')f.cache.requireValidation();
  if(action==='edit')f.cache.memory(f.scope).rows.get(row.key).version='changed';
  if(action==='switch'){
   active=false;
   f.cache.onlineKnown(f.cache.scope('zcode','local','other'),'recent');
  }
  release();
  assert.equal(b.requests.length,1);
  assert.equal(await load,null);
  assert.equal(f.cache.residentBody(f.scope,row.key,64000),undefined);
 }));
});

test('an active preview keeps its first window local while a fresh archive check catches up',async()=>{
 const f=await fixture(),b=bodyFixture(f),reads=[];
 const {text,row}=await coldNativeReply(f,b,(i,part)=>{reads.push(i);return part;});
 const state=f.cache.state.bind(f.cache);
 f.cache.state=async scope=>{
  await new Promise(resolve=>setTimeout(resolve,540));
  return state(scope);
 };
 const loading=b.read(row);
 for(let offset=0;offset<text.length;offset+=16000)
  await f.cache.previewBody(f.scope,{key:row.key,version:row.version,offset});
 assert.equal((await loading).text,text);
 assert.equal(b.requests.length,1);
 assert.deepEqual(reads,[0,1,2,3]);
});

test('a stalled archive check can only offer preview bytes for fresh server validation',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 const {text,row}=await coldNativeReply(f,b,(i,part)=>({...part,noReferences:false,files:[{id:'stale'}]}));
 for(let offset=0;offset<text.length;offset+=16000)
  await f.cache.previewBody(f.scope,{key:row.key,version:row.version,offset});
 f.cache.state=()=>new Promise(()=>{});
 const result=await b.read(row);
 assert.equal(result.text,text);
 assert.equal(result.files.length,0);
 assert.equal(b.requests.length,2);
 assert.deepEqual(b.requests[1].getAll('reuse'),Array.from({length:4},(_,i)=>
  i+':16000:'+b.stamp(text.slice(i*16000,(i+1)*16000))));
});

test('fallback hints expire on a different session, version, tombstone or clear revision',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 const {row}=await coldNativeReply(f,b,(i,part)=>part);
 await f.cache.previewBody(f.scope,{key:row.key,version:row.version,offset:0});
 const hints=(scope=f.scope,entry=row)=>f.cache.previewHints(scope,entry,0,4);
 assert.deepEqual(Object.keys(hints()[0]),['text']);
 assert.equal(hints(f.scope,{...row,version:'changed'}),null);
 assert.equal(hints(f.cache.scope('zcode','local','chat')),null);
 const state=f.cache.nativeState;
 state.tombstones[f.cache.scopes.get(f.scope).sessionId]=[row.turnId];
 assert.equal(hints(),null);
 f.cache.updateNativeState({...state,tombstones:{},clearRevision:'1'});
 assert.equal(hints(),null);
});

test('a phone waiting for an archive check sends no preview hints after revalidation starts',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 const {row}=await coldNativeReply(f,b,(i,part)=>part);
 await f.cache.previewBody(f.scope,{key:row.key,version:row.version,offset:0});
 f.cache.state=()=>new Promise(()=>{});
 const hints=f.cache.previewHints.bind(f.cache);
 let held;
 const pending=new Promise(resolve=>{held=resolve;});
 f.cache.previewHints=(...args)=>{const result=hints(...args);held(result);return result;};
 const loading=b.read(row);
 assert.ok(await pending);
 f.cache.requireValidation();
 assert.equal(await loading,null);
 assert.equal(b.requests.length,1);
});

test('a blocked native part does not make its readable neighbours cross the network',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 const {text,row}=await coldNativeReply(f,b,(i,part)=>i===1?new Promise(()=>{}):part);
 const loaded=[];
 let offset=0;
 do{
  const result=await b.read(row,offset);loaded.push(result.text);offset=result.next;
 }while(offset!==null);
 assert.equal(loaded.join(''),text);
 assert.deepEqual(b.requests.slice(1).map(q=>[q.get('offset'),q.get('blocks')]),[['16000','1']]);
});

test('the read-only preview and authorized window share only the same native block lookup',async()=>{
 const f=await fixture(),b=bodyFixture(f),reads=[];
 let release;
 const hold=new Promise(resolve=>{release=resolve;});
 const {text,row}=await coldNativeReply(f,b,async(i,part)=>{
  reads.push(i);await hold;return {...part,files:[{id:'stale'}]};
 });
 const preview=f.cache.previewBody(f.scope,{key:row.key,version:row.version,offset:0});
 const read=b.read(row);await new Promise(setImmediate);release();
 assert.equal((await preview).text,text.slice(0,16000));
 const result=await read;
 assert.equal(result.text,text);assert.equal(result.files.length,0);
 assert.equal(reads.filter(i=>!i).length,1);
});

test('a completed native preview cannot authorize links or actions on an online response',async()=>{
 const f=await fixture(),b=bodyFixture(f),reads=[];
 const {text,row}=await coldNativeReply(f,b,(i,part)=>{
  reads.push(i);
  return i?part:{...part,noReferences:false,files:[{id:'old'}],requests:[{id:'old'}]};
 });
 const first=await f.cache.previewBody(f.scope,{key:row.key,version:row.version,offset:0});
 assert.equal(first.files.length,0);
 const page=await b.read(row);
 assert.equal(page.requests,undefined);assert.equal(page.files.length,0);
 assert.equal(page.text,text.slice(0,16000));
 assert.equal(b.requests.length,2);
 assert.equal(b.requests[1].get('blocks'),'1');
 assert.ok(b.requests[1].get('reuse').startsWith('0:16000:'));
 assert.equal(reads.filter(i=>!i).length,1);
});

test('late native blocks are discarded on clearing or revalidation and cannot seed a different session',async()=>{
 for(const action of ['clear','validate','switch']){
  const f=await fixture(),b=bodyFixture(f);
  let release,started;
  const hold=new Promise(resolve=>{release=resolve;}),ready=new Promise(resolve=>{started=resolve;});
  const {row}=await coldNativeReply(f,b,async(i,part)=>{started();await hold;return part;});
  const params={key:row.key,version:row.version,offset:0};
  const local=f.cache.previewBody(f.scope,params);
  await ready;
  const other=f.cache.scope('zcode','local','chat');
  if(action==='switch')f.cache.onlineKnown(other,'recent');
  if(action==='clear')f.cache.cleared({[f.scope]:['turn']});
  if(action==='validate')f.cache.requireValidation();
  release();
  const result=await local;
  if(action!=='switch')assert.equal(result,null);
  assert.equal(f.cache.memory(other).nativeReply,undefined);
  assert.equal(f.cache.memory(f.scope).nativeReply,undefined);
 }
});

test('a cold native page cannot send old version hints after its login needs revalidation',async()=>{
 const f=await fixture(),scope=f.cache.scope('deepseek','local','other');
 const row={...f.row,key:'a'.repeat(24)+'-0',version:'b'.repeat(24)};
 let release,started,requests=0;
 const hold=new Promise(resolve=>{release=resolve;}),ready=new Promise(resolve=>{started=resolve;});
 f.window.OfflineChatReader={projectPage:x=>x};
 f.window.CodexBridgeNativeOffline={request:async event=>{
  if(event.page){started();await hold;return {page:{recordPage:1,rows:[row]}};}
  return {recordPages:1,clearRevision:'0',tombstones:{}};
 }};
 await f.cache.nativeChanged();
 const target={scope,url:'/fixture/sync',authorized:()=>true,request:async()=>{requests++;return f.page;}};
 const start=f.window.BridgeChatSync.begin(target,()=>true);
 await ready;f.cache.requireValidation();release();
 const result=await start.promise;
 start.close();assert.equal(result.error,undefined);
 assert.equal(requests,0);assert.equal(result.page,null);
});

test('warm validators belong to at most three selected chats and never extend the foreground body lease',async()=>{
 const {cache,row,page,scope}=await fixture();
 const others=['deepseek','antigravity','zcode'].map(p=>cache.scope(p,'local','chat'));
 const remember=(id,running=false)=>{
  const held=cache.onlineKnown(id,'recent',{},'manual');
  const index=[{...row,turnStatus:running?'inProgress':'completed'}];
  cache.onlinePage(id,'recent',{},{...page,index,frame:'f'.repeat(24),warm:true},held);
 };
 remember(scope,true);others.forEach(id=>remember(id));
 assert.equal(cache.isWarm(scope),true);
 assert.equal(cache.isWarm(others[0]),false);
 assert.equal(cache.warm.size,3);
 for(let i=0;i<31;i++)cache.onlineKnown(cache.scope('claude','local','other-'+i),'recent',{},'prefetch');
 assert.ok(cache.isWarm(scope));
 cache.warm.get(scope).until=Date.now()-1;
 assert.equal(cache.isWarm(scope),false);
 cache.cleared({[others[1]]:['turn']},false);
 assert.equal(cache.isWarm(others[1]),false);
 cache.requireValidation();assert.equal(cache.warm.size,0);
});

test('a discarded gateway window retries once with explicit versions and honors current permissions',async()=>{
 const f=await fixture(),calls=[],gates=[];
 f.window.BridgeUpdates={canFollow:()=>true,beforeRead:id=>gates.push(id)};
 f.cache.write=async()=>null;
 const target={scope:f.cache.scope('claude','local','new'),follow:'a'.repeat(24),url:'/fixture/sync',request:async url=>{
  const q=new URL(url,'https://fixture').searchParams;
  calls.push(q);
  if(calls.length===1)return {...f.page,frame:'f'.repeat(24),warm:true};
  if(q.get('resume'))return {needKnown:true};
  return {...f.page,notModified:true,meta:{access:{canSend:false}},rows:[]};
 }};
 await f.read(target,'recent',{},'manual',()=>true);
 assert.equal(gates.length,0);
 const next=await f.read(target,'recent',{},'manual',()=>true);
 assert.deepEqual(gates,[target.follow]);
 assert.equal(calls.length,3);
 assert.equal(calls[1].get('resume'),'1');
 assert.equal(calls[1].has('known'),false);
 assert.deepEqual(calls[2].getAll('known'),['answer:content']);
 assert.equal(next.rows[0].text,f.row.text);
 assert.equal(next.meta.access.canSend,false);
});

test('in-stream edits require an unbroken foreground receipt and cannot replace permissions or a different reply',async()=>{
 const f=await fixture(),tag=n=>String(n).repeat(24),cursor=n=>'0123456789abcdef.'+n;
 const target={scope:f.scope,follow:tag(1),authorized:()=>true};
 const row={...f.row,text:'读😀',bodyChars:2,bodyHash:tag(1),version:tag(2),truncated:false,turnStatus:'inProgress'};
 const page={version:tag(3),sourceVersion:tag(4),frame:tag(5),warm:true,updateCursor:cursor(1),bodySync:1,rows:[row],
   index:[{key:row.key,turnId:row.turnId,role:row.role,version:row.version,turnStatus:row.turnStatus}],
   meta:{sequence:1,access:{canSend:false}},files:[],turns:[]};
 f.cache.write=async()=>null;
 const recent=()=>f.cache.onlinePage(f.scope,'recent',{},page,f.cache.onlineKnown(f.scope,'recent',{},'manual'));
 const base=recent(),delta={from:cursor(1),baseFrame:tag(5),baseSource:tag(4),baseVersion:tag(3),
   frame:tag(6),sourceVersion:tag(7),version:tag(8),sequence:2,meta:{access:{canSend:true}},
   edit:{key:row.key,turnId:row.turnId,text:'完',bodyBase:row.version,textOffset:2,truncated:false,bodyChars:3,bodyHash:tag(9),
     version:tag(7),role:'user',attachments:[{path:'invalid'}]}};
 const apply=(changes={},at=cursor(2))=>f.window.BridgeChatSync.change(target,base,{cursor:at,delta:{...delta,...changes}});
 for(const k of ['from','baseFrame','baseVersion','baseSource','version','sourceVersion','frame'])assert.equal(apply({[k]:null}),undefined);
 for(const at of ['another.2',cursor(1),'1123456789abcdef.2'])assert.equal(apply({},at),undefined);
 for(const change of [{turnId:'other'},{key:'other'},{textOffset:3},{version:row.version},{truncated:true},{bodyTail:1},{bodyChars:4}])
  assert.equal(apply({edit:{...delta.edit,...change}}),undefined);
 target.authorized=()=>false;assert.equal(apply(),undefined);target.authorized=()=>true;
 const next=apply();
 assert.equal(next.rows[0].text,'读😀完');
 assert.equal(next.rows[0].role,'assistant');assert.equal(next.rows[0].attachments,undefined);
 assert.equal(next.meta.sequence,2);assert.equal(next.meta.access.canSend,false);
 assert.equal(next.updateCursor,cursor(2));assert.equal(apply(),undefined);
 recent();f.cache.cleared({[f.scope]:['turn']},false);assert.equal(apply(),undefined);
 recent();f.cache.requireValidation();assert.equal(apply(),undefined);
});

test('a slow manifest restores a trusted long preview from the verified index in one request',async()=>{
 for(const mode of ['same','changed','cleared']){
  const f=await fixture(),b=bodyFixture(f),text='A'.repeat(32000),row=await b.show(text);
  await b.settle();f.cache.resident.clear();
  assert.equal(f.cache.permitted(f.scope),true);
  const known=f.cache.known.bind(f.cache),calls=[];
  f.cache.known=()=>new Promise(()=>{});
  f.window.BridgeUpdates={canFollow:()=>true};
  const next=mode==='changed'?b.stamp(text+'!'):row.version;
  const index=[{key:row.key,turnId:row.turnId,role:row.role,version:next}];
  const target={scope:f.scope,url:'/fixture/sync',follow:'f'.repeat(24),request:async url=>{
   const q=new URL(url,'https://fixture').searchParams;calls.push(q);
   const page={index,frame:'a'.repeat(24),bodySync:1,version:'1'.repeat(24),sourceVersion:'9'.repeat(24),
    meta:{access:{canSend:false}},files:[],turns:[]};
   if(calls.length===1){
    assert.equal(q.get('indexOnly'),'1');
    if(mode==='cleared')f.cache.cleared({[f.scope]:[row.turnId]},false);
    return {...page,indexOnly:true,rows:[]};
   }
   assert.equal(mode,'changed');assert.equal(q.get('known'),row.key+':'+row.version);
   assert.ok(q.get('prefix').includes(':6000:'));
   return {...page,rows:[{...row,version:next,text:'',textOffset:6000,bodyBase:row.version,bodyChars:text.length+1,bodyHash:next}]};
  }};
  const result=await f.read(target,'recent',{},'manual',()=>true,undefined,f.cache.localPreview(f.scope));
  f.cache.known=known;
  if(mode==='cleared')assert.equal(result,null);
  else{
   assert.equal(result.rows[0].text,text.slice(0,6000));
   assert.equal(result.rows[0].version,next);
   assert.equal(result.meta.access.canSend,false);
  }
  assert.equal(calls.length,mode==='changed'?2:1);
  await b.settle();
 }
});

test('consecutive verified appends before paint share the last actually displayed body',async()=>{
 const f=await fixture(),b=bodyFixture(f);
 let text='a😀'.repeat(15999)+'尾',row=await b.show(text,{},'manual');
 assert.equal((await b.read(row)).text,text);
 const count=b.requests.length;
 for(const append of ['好🪐','!','下一行']){
  const prior=row;text+=append;
  row=await b.show(text,{textOffset:6000,text:'',bodyBase:prior.version,bodyTail:append});
 }
 assert.equal((await b.read(row)).text,text);
 assert.equal(b.requests.length,count+3,'no second body read for coalesced frames');
 await b.settle();
});
