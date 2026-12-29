const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const {webcrypto}=require('node:crypto');

test('Code pages use native tail and UUID anchor while Cowork stays on its own transcript',async()=>{
  const calls=[];
  const code={
    getAll:async()=>[],getSession:async id=>({sessionId:id}),
    getTranscript:async()=>{throw Error('Code full transcript should not be read');},
    getTranscriptTail:async(id,limit)=>{calls.push(['tail',id,limit]);return {messages:[{type:'assistant',uuid:'new',message:{role:'assistant',content:'new'}}],hasMore:true};},
    getTranscriptPage:async(id,before,limit)=>{calls.push(['page',id,before,limit]);return {messages:[{type:'user',uuid:'old',entrypoint:'cli',promptId:'prompt',parentUuid:'parent',sourceToolAssistantUUID:'tool-owner',sessionId:id,cwd:'/private/unrelated',message:{role:'user',content:'old'}}],hasMore:false,found:true,source:'full'};}
  };
  const cowork={getAll:async()=>[],getSession:async id=>({sessionId:id}),getTranscript:async id=>{calls.push(['cowork',id]);return [{type:'user',uuid:'cowork',message:{role:'user',content:'cowork'}}];}};
  const window={'claude.web':{LocalSessions:code,LocalAgentModeSessions:cowork}};
  const source=fs.readFileSync('bridge/clients/claude/connector.js','utf8').replace('__BRIDGE_CONFIG__',JSON.stringify({transport:'cdp',connectorRevision:20,token:'fixture',generation:'fixture'}));
  await vm.runInNewContext(source,{window,crypto:webcrypto,TextEncoder,Uint8Array,console,setTimeout,clearTimeout});
  let seq=0;
  const invoke=(surface,method,args)=>window.__claudeMobileBridge.invoke({token:'fixture',generation:'fixture',seq:++seq,expires:Date.now()/1000+10,surface,method,args});
  const recent=await invoke('code','mobileDetail',['session',{historyLimit:20}]);
  assert.equal(recent.result.history.before,'new');
  assert.equal(recent.result.history.hasMore,true);
  const older=await invoke('code','mobileDetail',['session',{historyLimit:20,historyBefore:'new'}]);
  assert.equal(older.result.history.hasMore,false);
  for(const [key,value] of Object.entries({entrypoint:'cli',promptId:'prompt',parentUuid:'parent',sourceToolAssistantUUID:'tool-owner',sessionId:'session'}))assert.equal(older.result.transcript[0][key],value);
  assert.equal(older.result.transcript[0].cwd,undefined);
  assert.deepEqual(calls.slice(0,2),[['tail','session',20],['page','session','new',20]]);
  const clock={type:'system',subtype:'turn_duration',uuid:'clock',parentUuid:'answer',sessionId:'session',
    durationMs:120555,timestamp:'2026-01-01T00:02:05Z'};
  code.getTranscriptTail=async()=>({messages:[
    {type:'assistant',uuid:'answer',message:{role:'assistant',content:'OK'}},
    {...clock,cwd:'/private',content:'private',message:{role:'assistant',content:'hidden'},env:{token:'private'}},
    {...clock,isSidechain:true},{...clock,parent_tool_use_id:'other'},{...clock,durationMs:-1},
  ],hasMore:false});
  const clockPage=await invoke('code','mobileDetail',['session',{historyLimit:20}]);
  assert.deepEqual(JSON.parse(JSON.stringify(clockPage.result.transcript.slice(1))),[clock]);
  code.getTranscriptTail=async()=>({messages:[
    {type:'assistant',uuid:'tool',message:{role:'assistant',content:[
      {type:'tool_use',name:'Bash',id:'one',input:{command:'sleep 2'},status:'running',startedAtMs:1000,token:'private'},
      {type:'tool_use',name:'Bash',id:'two',input:{command:'sleep 2'},status:'running',startedAtMs:1000,completedAtMs:'bad'},
    ]}},
    {type:'user',uuid:'done',message:{role:'user',content:[
      {type:'tool_result',tool_use_id:'one',content:'OK',completedAtMs:3005,privateData:'private'},
    ]}},
  ],hasMore:false});
  const timing=(await invoke('code','mobileDetail',['session',{historyLimit:20}])).result.transcript;
  assert.equal(timing[0].message.content[0].startedAtMs,1000);
  assert.equal(timing[0].message.content[0].status,'running');
  assert.equal(timing[0].message.content[1].status,undefined);
  assert.equal(timing[1].message.content[0].completedAtMs,3005);
  assert.ok(!JSON.stringify(timing).includes('private'));
  const coworkPage=await invoke('cowork','mobileDetail',['cowork-session']);
  assert.equal(coworkPage.result.history.hasMore,false);
  assert.ok(calls.some(call=>call[0]==='cowork'));
  const records=['old','q','a'].map(uuid=>({uuid,type:'assistant',message:{content:uuid},secret:'PRIVATE'}));
  cowork.getTranscript=async()=>({messages:[records[0],{type:'api-request-blob',payload:'PRIVATE'},...records.slice(1)],secret:'PRIVATE'});
  const windowPage=async before=>invoke('cowork','mobileDetail',['cowork-session',{historyLimit:2,historyBefore:before}]);
  const first=await windowPage(null);
  assert.equal(first.result.history.before,'q');
  assert.deepEqual(Array.from(first.result.transcript,row=>row.uuid),['q','a']);
  assert.ok(!JSON.stringify(first.result).includes('PRIVATE'));
  const previous=await windowPage('q');
  assert.equal(previous.result.history.hasMore,false);
  assert.deepEqual(Array.from(previous.result.transcript,row=>row.uuid),['old']);
  assert.match((await windowPage('missing')).error,/游标/);
  for(const invalid of [undefined,'q']){
    records[0].uuid=invalid;
    const unpaged=await windowPage(null);
    assert.equal(unpaged.result.history.hasMore,false);
    assert.equal(unpaged.result.transcript.length,3);
    assert.match((await windowPage('q')).error,/游标/);
  }
});

test('Code with only a full transcript cannot advertise or serve detail or progress',async()=>{
  let reads=0;
  const code={getAll:async()=>[],getSession:async id=>({sessionId:id}),getTranscript:async()=>{reads++;return []}};
  const window={'claude.web':{LocalSessions:code}};
  const config={transport:'cdp',connectorRevision:20,token:'fixture',generation:'fixture'};
  const source=fs.readFileSync('bridge/clients/claude/connector.js','utf8').replace('__BRIDGE_CONFIG__',JSON.stringify(config));
  await vm.runInNewContext(source,{window,crypto:webcrypto,TextEncoder,Uint8Array,console,setTimeout,clearTimeout});
  const bridge=window.__claudeMobileBridge;
  let seq=0;
  for(const method of ['mobileDetail','mobileProgress','mobileTranscriptWindow']){
    assert.ok(!bridge.status().surfaces.code.includes(method));
    assert.ok((await bridge.invoke({...config,surface:'code',method,args:['sid'],seq:++seq,expires:Date.now()/1000+10})).error);
  }
  assert.equal(reads,0);
});

test('an oversize desktop record is read once and pieces stay on that connection and session', async()=>{
  let reads=0;
  const content='z'.repeat(65535)+'🙂\n末尾'+'甲'.repeat(270000);
  const code={getAll:async()=>[],getSession:async id=>({sessionId:id}),getTranscriptPage:async()=>{},getTranscriptTail:async()=>{
    reads++;return {messages:[{type:'assistant',uuid:'one',message:{content},secret:'private-field'}],hasMore:false};
  }};
  const window={'claude.web':{LocalSessions:code,LocalAgentModeSessions:{...code,getTranscript:async()=>[]}}};
  const source=fs.readFileSync('bridge/clients/claude/connector.js','utf8')
    .replace('__BRIDGE_CONFIG__',JSON.stringify({transport:'cdp',connectorRevision:20,token:'fixture',generation:'fixture'}))
    .replace('31*1024*1024','128*1024').replace('3*1024*1024','64*1024');
  await vm.runInNewContext(source,{window,crypto:webcrypto,TextEncoder,Uint8Array,console,setTimeout,clearTimeout});
  let seq=0;
  const call=(method,args,surface='code')=>window.__claudeMobileBridge.invoke({
    token:'fixture',generation:'fixture',surface,method,args,seq:++seq,expires:Date.now()/1000+10});
  let part=(await call('mobileDetail',['sid',{historyLimit:1}])).result.historyPart;
  const id=part.transfer;
  for(const [sid,index,surface] of [['other',1,'code'],['sid',2,'code'],['sid',1,'cowork']])
    assert.ok((await call('mobileHistoryPart',[sid,id,index],surface)).error);
  let text=part.text;
  while(!part.done){
    const next=(await call('mobileHistoryPart',['sid',id,part.number+1])).result.historyPart;
    assert.equal(next.transfer,id);assert.equal(next.number,part.number+1);
    part=next;text+=part.text;
  }
  assert.equal(reads,1);
  assert.equal(JSON.parse(text).transcript[0].message.content,content);
  assert.ok(!text.includes('private-field'));
  assert.ok((await call('mobileHistoryPart',['sid',id,part.number])).error);
});
