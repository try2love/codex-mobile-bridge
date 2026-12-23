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
 context.clientNavigation.provider='codex';
 assert.deepEqual({...offlineReader.capture()},{key:'codex-a',offset:5,turnId:'turn-c',questionKey:'codex-q'});
});
