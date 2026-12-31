'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
function fixture({withGeneratedImage=false,cold=false}={}){
  const window={},document={documentElement:{hasAttribute:name=>cold&&name==='data-bridge-offline',dataset:{}},dispatchEvent(){}};
  class CustomEvent{constructor(type,options){this.type=type;this.detail=options?.detail;}}
  const context=vm.createContext({window,document,CustomEvent,URL,URLSearchParams,setTimeout,clearTimeout});
  vm.runInContext(fs.readFileSync('web/features/chat/offline-reader/offline-reader.js','utf8'),context);
  const archiveId=JSON.stringify(['codex','local','saved']),calls=[],long='Full reasoning 🚀'.repeat(2000);
  const message=(key,role,order,fields={})=>({key,version:key+'-v',role,order,text:key,row:{key,version:key+'-v',role,order,turnId:'turn',turnStatus:'completed',turnCompletionKnown:true,turnStartedAt:1000,turnCompletedAt:2000,...fields}});
  const entries=[
    message('question','user',0),
    message('process-stable','activity',.5,{kind:'processPage',processCursor:'archive-epoch.process-stable'}),
    {...message('thought','reasoning',1,{kind:'reasoning',truncated:true}),bodyParts:{0:{offset:0,text:long,next:null}}},
    message('response','user',2,{interaction:'response'}),
    message('tool','activity',3,{kind:'commandExecution'}),
    message('answer','assistant',4,{forkable:true}),
  ];
  const image='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jR7kAAAAASUVORK5CYII=';
  if(withGeneratedImage)entries.push({...message('generated','activity',3.5,{kind:'imageGeneration'}),
    attachments:[{type:'toolImage',dataUrl:image}]});
  const reader=window.OfflineChatReader;
  if(!cold)reader.enableHot(async(action,fields)=>{
    calls.push({action,...fields});
    if(action==='list')return {sessions:[{id:archiveId,title:'Saved complete chat',syncedAt:2000}]};
    if(action==='session')return {id:archiveId,title:'Saved complete chat',turns:[{id:'turn',content:{messages:Object.fromEntries(entries.map(row=>[row.key,row]))}}],before:null};
    throw Error('Unexpected native request '+action);
  });
  const request=(mode,params={})=>reader.request('/api/sessions/saved/sync?'+new URLSearchParams({mode,...params}));
  return {window,reader,request,calls,long,archiveId};
}
function entryReader({resume=true,history=false}={}){
  const events=new Map(),pending=new Map(),calls=[],notices=[],window={};
  const document={hidden:false,documentElement:{hasAttribute:()=>true,setAttribute(){},dataset:{}},
    addEventListener:(name,fn)=>events.set(name,fn),dispatchEvent:event=>notices.push(event.type)};
  class CustomEvent{constructor(type){this.type=type;}}
  let serial=0;
  const context=vm.createContext({window,document,CustomEvent,URL,URLSearchParams,
    setTimeout:(task,ms)=>{pending.set(++serial,{task,ms});return serial;},clearTimeout:id=>pending.delete(id)});
  vm.runInContext(fs.readFileSync('web/features/chat/offline-reader/offline-reader.js','utf8'),context);
  const reader=window.OfflineChatReader,sessionId=JSON.stringify(['codex','local','saved']);
  window.OfflineChatHost={postMessage(raw){
    const msg=JSON.parse(raw);
    if(msg.action==='list')reader.receive(msg.id,{sessions:[{id:sessionId}],historyOnly:history,resumeOnline:resume});
    else if(msg.action==='session')reader.receive(msg.id,{id:sessionId,turns:[],before:null});
    else calls.push(msg);
  }};
  async function tick(){
    const [id,{task,ms}]=[...pending][0];pending.delete(id);task();await new Promise(setImmediate);return ms;
  }
  return {window,document,reader,calls,pending,notices,sessionId,tick,dispatch:name=>events.get(name)?.()};
}
test('offline playback waits for audio and routes native clocks only to their own phrase',async()=>{
  const f=entryReader({resume:false});await f.reader.openArchive();
  await f.reader.request('/api/sessions/saved/sync?mode=recent');
  const audio=f.window.BridgeOfflineReading,states=[];
  const clock=Object.assign((p,d)=>states.push([p,d]),{ready:()=>states.push('ready')});
  const play=()=>audio.play('测试','zh-CN',1,s=>states.push(s),clock,.2,'pack:chaowen');
  const first=play();
  const request=f.calls.at(-1);
  assert.equal(request.action,'reading');assert.equal(request.command.clock,true);
  assert.equal(request.command.offset,.2);assert.equal(first.waiting,true);
  f.reader.receive(request.id,{status:'timed'});await new Promise(setImmediate);
  assert.equal(first.control('pause'),true);
  const pause=f.calls.at(-1);
  assert.equal(pause.command.op,'pause');f.reader.receive(pause.id,{status:'queued'});
  audio.receive(request.command.id,'time',500,2500);
  audio.receive(request.command.id,'end');
  play();
  const next=f.calls.at(-1);
  f.reader.receive(next.id,{status:'queued'});await new Promise(setImmediate);
  audio.receive(request.command.id,'ready');
  assert.deepEqual(states,[[.5,2.5],'end']);
  audio.receive(next.command.id,'ready');audio.receive(next.command.id,'end');
  assert.deepEqual(states,[[.5,2.5],'end','ready','end']);
});
test('a stalled saved entry retries once at a time, silently, without network change events',async()=>{
  const f=entryReader();await f.reader.openArchive();
  assert.equal(f.pending.size,1);const first=await f.tick();
  assert.ok(first>0&&first<=4000);
  assert.equal(f.calls.length,1);assert.equal(f.calls[0].action,'reconnect');
  assert.equal(f.reader.resumeAllowed(f.calls[0].id),true);
  f.reader.recover();f.reader.recover();await new Promise(setImmediate);
  assert.equal(f.calls.length,1);
  f.reader.receive(f.calls[0].id,{error:'offline-unavailable'});await new Promise(setImmediate);
  assert.equal(f.reader.resumeAllowed(f.calls[0].id),false);
  assert.equal(f.notices.includes('bridge-offline-error'),false);
  assert.equal(f.pending.size,1);assert.ok(await f.tick()>first);assert.equal(f.calls.length,2);
  f.document.hidden=true;f.dispatch('visibilitychange');
  assert.equal(f.reader.resumeAllowed(f.calls[1].id),false);
  f.reader.receive(f.calls[1].id,{error:'offline-unavailable'});await new Promise(setImmediate);
  assert.equal(f.pending.size,0);f.document.hidden=false;f.dispatch('visibilitychange');
  assert.equal(f.pending.size,1);
});
test('an offline reconnect follows the selected session and refuses stale edits, navigation and replies',async()=>{
  const f=entryReader();await f.reader.openArchive();await f.tick();
  await f.reader.request('/api/sessions/saved/sync?mode=recent');
  assert.equal(f.reader.resumeAllowed(f.calls[0].id),false);
  f.reader.receive(f.calls[0].id,{error:'cancelled'});await new Promise(setImmediate);
  f.reader.capture=()=>({key:'message',offset:21});
  let resume;f.window.BridgeOfflineComposer={settleLocalWrites:()=>new Promise(resolve=>resume=resolve)};
  await f.tick();assert.equal(f.calls.length,1);
  resume();await new Promise(setImmediate);
  assert.equal(f.calls[1].sessionId,f.sessionId);assert.equal(f.calls[1].anchor.key,'message');
  f.dispatch('input');assert.equal(f.reader.resumeAllowed(f.calls[1].id),false);
  f.reader.receive(f.calls[1].id,{error:'cancelled'});await new Promise(setImmediate);
  f.window.BridgeOfflineComposer.settleLocalWrites=async()=>{throw Error('write failed');};
  await f.tick();assert.equal(f.calls.length,2);
  f.window.BridgeOfflineComposer.settleLocalWrites=async()=>{};
  await f.tick();assert.equal(f.reader.resumeAllowed(f.calls[2].id),true);
  f.reader.leaveSession();assert.equal(f.reader.resumeAllowed(f.calls[2].id),false);
});
test('offline reconnect clears abandoned probes, backs off and hands manual retries to the latest visit',async()=>{
  const f=entryReader();await f.reader.openArchive();await f.tick();
  const first=f.calls[0].id;
  f.dispatch('pointerdown');await f.reader.reconnect();assert.equal(f.calls.length,1);
  await f.tick();assert.equal(f.reader.resumeAllowed(first),false);
  assert.equal(f.calls.length,2);assert.equal(f.reader.resumeAllowed(f.calls[1].id),true);
  f.reader.receive(first,{error:'late'});assert.equal(f.reader.resumeAllowed(f.calls[1].id),true);
  for(const wait of [2000,4000,8000,16000,30000,30000]){
    f.reader.receive(f.calls.at(-1).id,{error:'offline'});await new Promise(setImmediate);
    assert.equal(await f.tick(),wait);assert.equal(f.pending.size,1);
  }
  assert.equal(f.notices.filter(item=>item==='bridge-offline-error').length,1);
});
test('retained history and old native hosts do not opt in to automatic offline reconnect',async()=>{
  for(const options of [{history:true},{resume:null},{resume:false}]){
    const f=entryReader(options);await f.reader.openArchive();
    f.reader.recover();f.dispatch('visibilitychange');await new Promise(setImmediate);
    assert.equal(f.pending.size,0);assert.equal(f.calls.length,0);
  }
});

test('old native process headers cannot override an explicit finished answer or sit beyond it',()=>{
  const {reader}=fixture();
  for(const status of ['completed','interrupted','failed']){
    const page=reader.projectPage({recordPage:1,rows:[
      {key:'q',role:'user',turnId:'t',order:0},
      {key:'a',role:'assistant',phase:'final_answer',turnId:'t',turnStatus:status,turnStartedAt:1000,turnCompletedAt:2579000,turnCompletionKnown:true,order:2,text:'Answer'}
    ],turns:[{id:'t',status:'inProgress',processes:[
      {key:'group',order:1},{key:'offline-process:t:a',order:3}
    ]}]});
    assert.equal(page.turns[0].status,status);
    assert.equal(page.turns[0].completedAt,2579000);
    assert(page.turns[0].processes.every(p=>p.order>0&&p.order<2));
  }
  const unknown=reader.projectPage({recordPage:1,rows:[{key:'a',turnId:'t',role:'assistant',phase:'final_answer',
    turnCompletionKnown:false,turnStatus:'completed',text:'Partial',order:1}],turns:[{id:'t',status:'inProgress'}]});
  assert.equal(unknown.turns[0].status,'inProgress');
});

test('transferred process can be read using an earlier online timeline epoch without network',async()=>{
  const f=fixture();const page=await f.request('recent');
  assert.equal(page.hasMore,false);
  const process=await f.request('process',{key:'online-epoch.process-stable'});
  assert.deepEqual(Array.from(process.rows,row=>row.key),['thought','response','tool']);
  assert.equal(process.rows[0].text,f.long);
  assert.equal(process.hasMore,false);
  assert(f.calls.every(call=>['list','session'].includes(call.action)));
});
test('offline long-body lookup preserves native version and offsets',async()=>{
  const f=fixture();await f.request('recent');
  const part=await f.request('body',{key:'online-epoch.thought',version:'thought-v',offset:0});
  assert.equal(part.text,f.long);assert.equal(part.next,null);
  await assert.rejects(f.request('body',{key:'online-epoch.thought',version:'changed',offset:0}));
});
test('offline final-answer presentation survives removing write capabilities',async()=>{
  const f=fixture();const page=await f.request('recent'),answer=page.rows.find(row=>row.key==='answer');
  assert.equal(answer.phase,'final_answer');assert.equal(answer.forkable,false);
});
test('offline generated image appears between the process and the answer',async()=>{
  const f=fixture({withGeneratedImage:true});const page=await f.request('recent');
  assert.deepEqual(Array.from(page.rows,row=>row.key),['question','generated','answer']);
  assert.match(page.rows[1].attachments[0].offlineImage,/^data:image\/png;base64,/);
});
test('missing offline process is reported rather than silently returned as complete',async()=>{
  const f=fixture();await f.request('recent');await assert.rejects(f.request('process',{key:'other-epoch.missing'}));
});


test('cold archive treats missing patch replies separately from access failures',async()=>{
  const {window,reader,archiveId,request}=fixture({cold:true});
  const row={key:'summary',version:'v',turnId:'turn',role:'fileChanges',order:1,fileSummary:{files:[{path:'a'}]}};
  const body={key:'summary',version:'v',fileIndex:0,offset:0};
  let reply;
  window.OfflineChatHost={postMessage(raw){
    const {id,action,mode}=JSON.parse(raw);
    reader.receive(id,action==='list'?{sessions:[{id:archiveId}]}:mode==='body'?reply:
      {recordPage:1,id:archiveId,rows:[row],turns:[{id:'turn'}]});
  }};
  assert.equal(reader.cold,true);
  await request('recent');
  for(reply of [null,'null',{}])
    await assert.rejects(()=>request('body',body),{code:'offline_patch_missing'});
  reply={error:'archive locked'};
  await assert.rejects(()=>request('body',body),/archive locked/);
  reply={...body,text:'+restored',available:true,next:null};
  assert.equal((await request('body',body)).text,'+restored');
});

test('offline file clicks stay on the requested summary, version, file and offset even with a legacy phone',async()=>{
 const f=fixture(),calls=[];
 const row={key:'summary',version:'v',turnId:'turn',role:'fileChanges',text:'',order:1,fileSummary:{files:[{path:'a'},{path:'b'}]}};
 const body={key:'summary',version:'v',fileIndex:1,offset:0};
 let part={...body,text:'+B',next:2,available:true};
 f.reader.enableHot(async(action,input)=>{
  if(action==='list')return {sessions:[{id:f.archiveId,title:'Diff'}]};
  if(input.mode==='body'){calls.push(input);return part;}
  return {recordPage:1,id:f.archiveId,rows:[row],turns:[{id:'turn'}]};
 });
 const page=await f.request('recent');assert.equal(page.rows[0].detailCursor,'summary');
 const found=await f.request('body',body);
 assert.equal(found.text,'+B');assert.equal(found.next,2);assert.equal(calls[0].fileIndex,1);
 const original=part;
 const context={...body,fileContext:1};
 await assert.rejects(()=>f.request('body',context),/这段上下文尚未保存在本机/);
 part={...context,offset:1e9,text:'kept\n',next:1,available:true};
 const lines=await f.request('body',context);
 assert.equal(lines.offset,0);assert.equal(lines.next,1);assert.equal(lines.text,'kept\n');
 assert.equal(calls.at(-1).offset,1e9);
 await assert.rejects(()=>f.request('body',{...body,offset:1e9}),/此补丁尚未/);
 await assert.rejects(()=>f.request('body',body),/此补丁尚未/);
 part=original;
 for(const invalid of [{fileIndex:0},{offset:2},{fileIndex:2},{fileIndex:-1},{version:'different'}])
  await assert.rejects(()=>f.request('body',{...body,...invalid}),/此补丁尚未保存在离线记录中/);
 for(const bad of [{...part,key:'other'},{...part,next:0},{key:'summary',version:'v',offset:0,text:'ordinary body'},null]){
  part=bad;await assert.rejects(()=>f.request('body',body),/此补丁尚未保存在离线记录中/);
 }
});

test('message pages keep first screen bounded and fetch process/body pages on demand',async()=>{
 const f=fixture(),reader=f.reader;
 const first={recordPage:1,id:f.archiveId,title:'Record pages',syncedAt:2000,rows:[
  {key:'question',version:'v',turnId:'turn',role:'user',order:0,text:'Question'},
  {key:'answer',version:'v',turnId:'turn',role:'assistant',phase:'final_answer',order:2,text:'Preview',truncated:true}
 ],turns:[{id:'turn',processes:[{key:'group',version:'v',order:1,processCursor:'group'}]}],before:'older',hasMore:true};
 const calls=[];reader.enableHot(async(action,input)=>{
  calls.push({action,...input});
  if(action==='list')return {sessions:[{id:f.archiveId,title:'Record pages'}]};
  if(input.mode==='process')return {...first,rows:[{key:'tool',version:'v',turnId:'turn',role:'activity',order:0,text:'Tool'}],next:input.after?null:'next',hasMore:!input.after};
  if(input.mode==='body')return {key:'answer',version:'v',offset:0,text:'Full answer',next:null};
  if(input.before)return {...first,rows:[{key:'older',version:'v',turnId:'old',role:'user',order:0,text:'Older'}],turns:[],before:null};
  return first;
 });
 const page=await f.request('recent');assert.equal(page.rows.length,2);assert.equal(calls.length,2);
 assert.equal(page.rows[1].truncated,true);assert.equal(page.rows[1].forkable,false);assert.equal(page.rows[1].detailCursor,'answer');
 const process=await f.request('process',{key:'online.group'});assert.equal(process.next,'next');
 assert.equal(process.rows[0].key,'tool');
 await f.request('process',{key:'online.group',after:process.next});
 assert.equal(calls.at(-1).after,'next');
 const body=await f.request('body',{key:'epoch.answer',version:'v',offset:0});assert.equal(body.text,'Full answer');
 const older=await f.request('older',{before:'stale-online-cursor'});assert(older.rows[0].order<page.rows[0].order);
 assert.equal(calls.at(-1).before,'older');assert.equal(older.hasMore,false);
 const count=calls.length;
 assert.equal((await f.request('older',{before:'stale-online-cursor'})).hasMore,false);
 assert.equal(calls.length,count,'no retries after the last archive page');
});

for(const eol of ['\n','\r\n'])test(`offlineReader.capture handles Codex and sync timelines with ${eol==='\n'?'LF':'CRLF'} checkout`,()=>{
 const app=fs.readFileSync('web/shell/app.js','utf8').replace(/\r?\n/g,eol).replace(/\r\n/g,'\n');
 assert.equal(app.includes('syncProcesses'),false,'removed hallucinated syncProcesses property');
 const start=app.indexOf('  offlineReader.capture=()=>{\n'),end=app.indexOf('\n  };\n}',start)+6;
 assert.ok(start>0&&end>start);
 const offlineReader={};
 const codexRow={key:'codex-a',turnId:'turn-c',role:'assistant'};
 const codexUser={key:'codex-q',turnId:'turn-c',role:'user'};
 const desktopUser={key:'agy-q',id:'agy-q',turnId:'turn-a',role:'user'};
 const desktopReply={key:'agy-a',id:'agy-a',turnId:'turn-a',role:'assistant'};
 const desktopStep={key:'agy-step',id:'agy-step',turnId:'turn-a',role:'activity'};
 let desktopAnchor={key:'agy-a',offset:12};
 const context=vm.createContext({
   offlineReader,
   isCodexClient:provider=>provider==='codex',
   clientNavigation:{provider:'antigravity'},
   chatTimeline:{capture:()=>({key:'codex-a',offset:5}),rows:new Map([['codex-q',{row:codexUser}],['codex-a',{row:codexRow}]])},
   desktopSessions:{syncTimeline:{capture:()=>desktopAnchor,sync:{rows:[desktopUser,desktopReply],processes:new Map([['proc-1',{rows:[desktopStep]}]])}}},
 });
 vm.runInContext(app.slice(start,end),context);
 assert.deepEqual({...offlineReader.capture()},{key:'agy-a',offset:12,turnId:'turn-a',questionKey:'agy-q'});
 desktopAnchor={key:'agy-step',offset:4};
 assert.deepEqual({...offlineReader.capture()},{key:'agy-step',offset:4,turnId:'turn-a',questionKey:'agy-q'});
 const desktop=context.desktopSessions.syncTimeline;
 Object.assign(desktop,{following:true,atBottom:()=>true});
 assert.equal(offlineReader.capture(),null,'the latest view should follow new replies on reconnect');
 desktop.following=false;
 assert.equal(offlineReader.capture().key,'agy-step','keep a deliberately opened step near the end');
 context.clientNavigation.provider='codex';
 assert.deepEqual({...offlineReader.capture()},{key:'codex-a',offset:5,turnId:'turn-c',questionKey:'codex-q'});
 Object.assign(context.chatTimeline,{following:true,atBottom:()=>false});
 assert.equal(offlineReader.capture().key,'codex-a','preserve a scrolled reader during layout changes');
 context.chatTimeline.atBottom=()=>true;
 assert.equal(offlineReader.capture(),null,'an expanded live timeline must not move the latest reply off screen');
});
