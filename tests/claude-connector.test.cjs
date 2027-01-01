// Adapted from coding-mobile (MIT); see bridge/clients/LICENSE.coding-mobile.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const {webcrypto, createHmac} = require('node:crypto');
const config = {cwd:'D:/fixture', request:'request.json', response:'response.json', token:'test', generation:'run', reconnect:true,connectorRevision:21};
const pack = value => {
  const payload = JSON.stringify({connectorRevision:config.connectorRevision, generation:'run', ...value});
  return JSON.stringify({payload,signature:createHmac('sha256','test').update(payload).digest('hex')});
};
let request = pack({seq:0,type:'idle'}), response, calls = [];
let failWrites=0,catalogHung=false,usageCalls=[],realContextBudget=false;
let trusted=false,trustSaves=0;
const api = {
  async checkTrust(path){assert.equal(path,'D:/fixture');return {trusted,private:'SECRET'};},
  async saveTrust(path){assert.equal(path,'D:/fixture');trustSaves++;trusted=true;},
  async readFileAtCwd() { return {contents:request}; },
  async writeSessionFile(sid,path,text) { if(failWrites>0){failWrites--;throw Error('temporary write failure');}response=JSON.parse(JSON.parse(text).payload); return {hash:'ok'}; },
  async getAll() { if(catalogHung)return new Promise(()=>{});return [{sessionId:'local_test',cwd:'D:/fixture',title:'Codex Bridge Connector',oauthToken:'SECRET'}]; },
  async getSupportedCommands(options) {
    assert.deepEqual({...options},{sessionId:'local_test'});
    return [{name:'review',description:'Review',userInvocable:true}];
  },
  async getContextUsageSummary() {usageCalls.push('summary');return {totalTokens:42000,rawMaxTokens:200000,categories:[],private:'SECRET'};},
  async getContextUsage() {usageCalls.push('full');return null;},
  async getSession(id) { return {sessionId:id, oauthToken:'SECRET',promptSuggestion:'continue this task'}; },
  async sendMessage(...args) { calls.push(args); },
  async getTranscriptTail() {return {messages:await this.getTranscript(),hasMore:false}},
  async getTranscriptPage() {throw Error('unexpected history request')},
  async getTranscript() {return [
    {type:'user',isSynthetic:true,uuid:'retry',message:{role:'user',content:[{type:'text',text:'internal retry'}]}},
    {type:'assistant',uuid:'answer',message:{role:'assistant',model:'fixture-model',usage:{input_tokens:10,cache_creation_input_tokens:20,cache_read_input_tokens:30,output_tokens:999,secret:'PRIVATE_USAGE'},content:[{type:'thinking',thinking:'PRIVATE_THINKING'},{type:'text',text:'visible'}]}},
    {type:'result',uuid:'native-result',subtype:'success',is_error:false,num_turns:2,parent_tool_use_id:null,result:'PRIVATE_RESULT',usage:{secret:'PRIVATE_USAGE'},apiKey:'SECRET',modelUsage:{'fixture-model':{inputTokens:9999,contextWindow:200000,secret:'PRIVATE_MODEL_USAGE'},'other-model':{contextWindow:1000000},'bad-model':{contextWindow:-1}}},
    {type:'result',uuid:'nested-result',subtype:'success',is_error:false,parent_tool_use_id:'tool-id',isSidechain:true},
    {type:'result',uuid:'synthetic-result',subtype:'success',is_error:false,isSyntheticResult:true},
    {type:'result',uuid:'failure',subtype:'error_during_execution',is_error:true,num_turns:0},
  ];},
};
const window = {'claude.web':{LocalSessions:api,LocalAgentModeSessions:api}};
let budgetNow=0;
class FixtureDate extends Date {static now(){return realContextBudget?budgetNow:Date.now();}}
class FixtureEncoder extends TextEncoder {
  encode(value){
    // Simulate an oversized packed envelope without allocating 32 MiB in every test run.
    if(value.startsWith('{"payload":')&&value.includes('fixture-oversized-reply'))return {length:32*1024*1024+1};
    return super.encode(value);
  }
}
const context = {window,Date:FixtureDate,TextEncoder:FixtureEncoder,Uint8Array,crypto:webcrypto,console,
  clearTimeout,setTimeout:(fn,ms)=>realContextBudget&&ms>1000&&ms<2000
    // A native timer can fire just before the wall-clock deadline. Its timeout
    // still consumes the budget and must not start another desktop request.
    ? setTimeout(()=>{budgetNow+=ms-1;fn();},10)
    : setTimeout(fn,realContextBudget&&ms>1000?ms:ms>=9000?100:Math.min(ms,10))};
const source=fs.readFileSync(process.env.CONNECTOR_TEMPLATE || 'bridge/clients/claude/connector.js','utf8').replace('__BRIDGE_CONFIG__',JSON.stringify(config));
const waitFor = async predicate => {
  const deadline=Date.now()+3000;
  while(!predicate()) { if(Date.now()>deadline)throw Error('timeout'); await new Promise(r=>setTimeout(r,10)); }
};
(async()=>{
  let running=vm.runInNewContext(source,context,{codeGeneration:{strings:false,wasm:false}});
  await waitFor(()=>response?.connected);
  assert.equal(response.connectorRevision,config.connectorRevision);
  request=pack({type:'request',seq:1,surface:'code',method:'sendMessage',args:['local_test','hello'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===1 && response.done);
  assert.deepEqual(calls,[['local_test','hello']]);
  await new Promise(r=>setTimeout(r,100));
  assert.equal(calls.length,1,'same sequence must not execute again');
  window.__claudeMobileBridge.stop();await running;
  running=vm.runInNewContext(source,context,{codeGeneration:{strings:false,wasm:false}});
  await waitFor(()=>response?.connected);await new Promise(r=>setTimeout(r,100));
  assert.equal(calls.length,1,'same-generation reinjection must not replay the completed unexpired send');
  request=pack({type:'request',seq:2,surface:'code',method:'sendMessage',args:['local_test','expired'],expires:0});
  await waitFor(()=>response.seq===2 && response.done);
  assert.ok(response.error); assert.equal(calls.length,1);
  request=pack({type:'request',seq:3,surface:'code',method:'readFileAtCwd',args:[],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===3 && response.done); assert.ok(response.error);
  request=pack({type:'request',seq:4,surface:'code',method:'getAll',args:[],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===4 && response.done);
  assert.ok(!JSON.stringify(response).includes('SECRET'));
  request=pack({type:'request',seq:5,surface:'code',method:'getTranscript',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===5 && response.done);
  assert.equal(response.result[0].isSynthetic,true);
  assert.ok(!JSON.stringify(response).includes('PRIVATE_THINKING'));
  assert.equal(response.result[1].message.content[0].text,'visible');
  assert.deepEqual(response.result[1].message.usage,{input_tokens:10,cache_creation_input_tokens:20,cache_read_input_tokens:30});
  assert.deepEqual(response.result.slice(2),[
    {type:'result',uuid:'native-result',subtype:'success',is_error:false,num_turns:2,parent_tool_use_id:null,modelUsage:{'fixture-model':{contextWindow:200000},'other-model':{contextWindow:1000000}}},
    {type:'result',uuid:'nested-result',subtype:'success',is_error:false,parent_tool_use_id:'tool-id',isSidechain:true},
    {type:'result',uuid:'synthetic-result',subtype:'success',is_error:false,isSyntheticResult:true},
    {type:'result',uuid:'failure',subtype:'error_during_execution',is_error:true,num_turns:0},
  ]);
  assert.ok(!JSON.stringify(response).includes('PRIVATE_RESULT')&&!JSON.stringify(response).includes('PRIVATE_USAGE')&&!JSON.stringify(response).includes('PRIVATE_MODEL_USAGE')&&!JSON.stringify(response).includes('SECRET'));
  failWrites=1;catalogHung=true;
  request=pack({type:'request',seq:6,surface:'code',method:'mobileCatalog',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===6 && response.done);
  assert.ok(response.connected && Array.isArray(response.result.models),'slow catalog and transient write must not stop bridge');
  catalogHung=false;
  request=pack({type:'request',seq:7,surface:'code',method:'getSession',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===7 && response.done);assert.equal(response.result.sessionId,'local_test');
  request=pack({type:'stop',seq:8});
  await waitFor(()=>response.connected===false);
  request=pack({generation:'next',type:'request',seq:1,surface:'code',method:'sendMessage',args:['local_test','must not replay'],expires:Date.now()/1000+10});
  await new Promise(r=>setTimeout(r,80));assert.equal(calls.length,1);
  request=pack({generation:'next',type:'idle',seq:0});
  await waitFor(()=>response.generation==='next' && response.connected);
  assert.equal(response.connectorRevision,config.connectorRevision,'handoff must retain the actually loaded renderer revision');
  request=pack({generation:'next',type:'request',seq:1,surface:'code',method:'sendMessage',args:['local_test','after restart'],expires:Date.now()/1000+10});
  await waitFor(()=>response.generation==='next' && response.seq===1 && response.done);
  assert.equal(calls.length,2);
  request=pack({type:'idle',seq:0});
  await new Promise(r=>setTimeout(r,80));assert.equal(response.generation,'next','old generations cannot return');
  let seq=1;
  for(const surface of ['code','cowork'])for(const args of [[],['local_test'],[{}],[{sessionId:'local_test',cwd:'D:/fixture'}],[{sessionId:'local_test'}]]){
    const current=++seq;request=pack({generation:'next',type:'request',seq:current,surface,method:'getSupportedCommands',args,expires:Date.now()/1000+10});
    await waitFor(()=>response.seq===current && response.done);
    if(args[0]?.sessionId&&!args[0].cwd)assert.deepEqual(response.result,[{name:'review',description:'Review',userInvocable:true}]);
    else assert.match(response.error,/会话标识/);
  }
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'mobileDetail',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);
  assert.equal(response.result.session.promptSuggestion,'continue this task');
  assert.equal(response.result.session.oauthToken,undefined);
  assert.deepEqual(response.result.contextUsage,{usedTokens:42000,contextWindow:200000});
  assert.equal(response.result.contextUsageStatus,'available');
  assert.deepEqual(usageCalls,['summary'],'valid summary must not trigger the larger getter');
  assert.ok(!JSON.stringify(response).includes('SECRET'));
  api.getContextUsageSummary=async()=>({totalTokens:NaN,rawMaxTokens:200000});
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'mobileDetail',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);assert.equal(response.result.contextUsage,null);
  assert.equal(response.result.contextUsageStatus,'unavailable');
  for(const summary of [async()=>null,async()=>{throw Error('older CLI does not support summary');}]){
    usageCalls=[];
    api.getContextUsageSummary=async id=>{assert.equal(id,'local_test');usageCalls.push('summary');return summary();};
    api.getContextUsage=async id=>{assert.equal(id,'local_test');usageCalls.push('full');return {totalTokens:76543,rawMaxTokens:200000,categories:[{name:'PRIVATE'},{name:'Skills',tokens:1200,items:['PRIVATE']}],token:'SECRET'};};
    request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'mobileDetail',args:['local_test'],expires:Date.now()/1000+10});
    await waitFor(()=>response.seq===seq&&response.done);
    assert.equal(response.result.contextUsage,null);
    assert.equal(response.result.contextUsageStatus,'unavailable');
    assert.deepEqual(usageCalls,['summary']);
    assert.ok(!response.surfaces.code.includes('getContextUsage'));
  }
  for(const usage of [null,{totalTokens:12,rawMaxTokens:0},{totalTokens:-1,rawMaxTokens:200000},{totalTokens:12,rawMaxTokens:Infinity}]){
    api.getContextUsageSummary=async()=>usage;
    request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'mobileDetail',args:['local_test'],expires:Date.now()/1000+10});
    await waitFor(()=>response.seq===seq&&response.done);
    assert.equal(response.result.contextUsage,null);assert.equal(response.result.contextUsageStatus,'unavailable');
  }
  usageCalls=[];budgetNow=Date.now();realContextBudget=true;
  api.getContextUsageSummary=()=>{usageCalls.push('summary');return new Promise(()=>{});};
  api.getContextUsage=async()=>{usageCalls.push('full');return {totalTokens:12,rawMaxTokens:200000};};
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'mobileDetail',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);realContextBudget=false;
  assert.equal(response.result.contextUsage,null);assert.equal(response.result.contextUsageStatus,'unavailable');
  assert.deepEqual(usageCalls,['summary'],'a stalled summary exhausts the shared budget; do not start another native request');
  delete api.getContextUsageSummary;delete api.getContextUsage;
  request=pack({generation:'next',type:'request',seq:++seq,surface:'cowork',method:'mobileDetail',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);
  assert.equal(response.result.contextUsage,null);assert.equal(response.result.contextUsageStatus,'unsupported');
  const semanticsTranscript=api.getTranscript;
  api.getTranscript=async()=>[
    {type:'system',subtype:'compact_boundary',uuid:'native-compact',timestamp:'2026-12-09T10:00:00Z',private:'PRIVATE_COMPACT'},
    {type:'system',subtype:'compact_boundary'},
    {type:'user',uuid:'receipts',message:{role:'user',content:[
      {type:'tool_result',tool_use_id:'failed-tool',content:'permission denied',is_error:true,private:'PRIVATE_TOOL'},
      {type:'tool_result',tool_use_id:'success-tool',content:'🦊\n\nready',is_error:false},
      {type:'tool_result',tool_use_id:'unknown-tool',content:'unclassified result'},
      {type:'tool_result',tool_use_id:'malformed-tool',content:'unclassified result',is_error:'true'},
    ]}},
  ];
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'getTranscript',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);
  assert.deepEqual(response.result.slice(0,2),[
    {type:'system',subtype:'compact_boundary',uuid:'native-compact',timestamp:'2026-12-09T10:00:00Z'},
    {type:'system',subtype:'compact_boundary'},
  ]);
  assert.deepEqual(response.result[2].message.content,[
    {type:'tool_result',tool_use_id:'failed-tool',content:'permission denied',is_error:true},
    {type:'tool_result',tool_use_id:'success-tool',content:'🦊\n\nready',is_error:false},
    {type:'tool_result',tool_use_id:'unknown-tool',content:'unclassified result'},
    {type:'tool_result',tool_use_id:'malformed-tool',content:'unclassified result'},
  ]);
  assert.ok(!JSON.stringify(response).includes('PRIVATE_'));
  const editBlock = {type:'tool_result', tool_use_id:'tool-edit', is_error:false, content:'ok'};
  const hunk = {oldStart:1, oldLines:1, newStart:1, newLines:1, lines:['-before','+after']};
  const applied = {filePath:'a.py', originalFile:'PRIVATE_FILE', structuredPatch:[{...hunk, private:'PRIVATE_HUNK'}]};
  const edited = {type:'user', uuid:'tool-row', message:{role:'user', content:[editBlock]}};
  api.getTranscript=async()=>[
    {...edited, toolUseResult:applied},
    {...edited, tool_use_result:{type:'create',file_path:'b.py',private:'PRIVATE_TOOL'}},
    {...edited, toolUseResult:{...applied,truncated:true}},
    {...edited, toolUseResult:{...applied,structuredPatch:[{...hunk,lines:[{raw:'PRIVATE_LINE'}]}]}},
    {...edited, toolUseResult:applied,message:{role:'user',content:[editBlock,{...editBlock,tool_use_id:'other'}]}},
    {...edited, toolUseResult:applied, isSidechain:true},
    {...edited, toolUseResult:applied, isCompactSummary:true},
    {...edited, toolUseResult:applied, message:{role:'user',content:[{...editBlock,is_error:true}]}},
    {...edited, toolUseResult:applied, message:{role:'user',content:[{...editBlock,is_error:undefined}]}},
    {...edited, toolUseResult:applied, message:{role:'user',content:[{...editBlock,is_error:'false'}]}},
    {...edited, toolUseResult:applied, isVirtual:true},
    {...edited, toolUseResult:applied, cut_for_size:'throughout'},
    {...edited, toolUseResult:applied, error:'PRIVATE_ERROR'},
    {...edited, toolUseResult:applied, message:{...edited.message,success:false}},
    {...edited, toolUseResult:applied, message:{role:'user',content:[{...editBlock,truncated:true}]}},
    {...edited, toolUseResult:{...applied,structuredPatch:[{...hunk,isError:true}]}},
    {type:'assistant',message:{role:'assistant',content:[{type:'tool_use',name:'Edit',id:'edit',input:{},error:'PRIVATE_ERROR'}]}},
    {type:'assistant',cwd:'/original',message:{role:'assistant',content:[{type:'tool_use',name:'Edit',id:'edit',input:{file_path:'a.py'}}]}},
    {...edited,cwd:'PRIVATE_UNRELATED'},
  ];
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'getTranscript',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);
  assert.deepEqual(response.result.map(row=>row.toolUseResult),[
    {filePath:'a.py',structuredPatch:[hunk]}, {type:'create',filePath:'b.py'}, {error:true}, {error:true},
    undefined, undefined, undefined, undefined,
    {filePath:'a.py',structuredPatch:[hunk]},undefined,undefined,undefined,
    undefined,undefined,undefined,{error:true},undefined,undefined,undefined,
  ]);
  assert.equal(response.result[6].isCompactSummary,true);
  assert.equal(response.result[10].isVirtual,true);
  assert.equal(response.result[11].truncated,true);
  assert.equal(response.result[12].error,true);
  assert.equal(response.result[13].error,true);
  assert.equal(response.result[14].message.content[0].truncated,true);
  assert.equal(response.result[16].message.content[0].error,true);
  assert.equal(response.result[17].cwd,'/original');
  assert.equal(response.result[18].cwd,undefined);
  assert.ok(!JSON.stringify(response).includes('PRIVATE_'));
  api.getTranscript=async()=>[
    {type:'assistant',isApiErrorMessage:true,error:{message:'PRIVATE_TOKEN'},message:{role:'assistant',content:'failed'}},
    {type:'assistant',message:{role:'assistant',isApiErrorMessage:true,content:'failed'}},
    {type:'assistant',isApiErrorMessage:'true',message:{role:'assistant',content:'ordinary'}},
  ];
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'getTranscript',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);
  assert.deepEqual(response.result.map(row=>row.isApiErrorMessage),[true,true,undefined]);
  assert.ok(!JSON.stringify(response).includes('PRIVATE_TOKEN'));
  api.getTranscript=semanticsTranscript;
  const imageData='iVBORw0KGgo=',originalTranscript=api.getTranscript;
  api.getTranscript=async()=>[{type:'user',uuid:'native-image',message:{role:'user',content:[{type:'unknown',secret:'PRIVATE'},
    {type:'image',source:{type:'base64',media_type:'image/png',data:imageData}}]}}];
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'getTranscript',args:['local_test'],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);
  assert.deepEqual(response.result[0].message.content,[{type:'image',imageRef:{event:'native-image',part:1}}]);
  assert.ok(!JSON.stringify(response).includes(imageData));
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'mobileImage',args:['local_test',{event:'native-image',part:1}],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);assert.deepEqual(response.result,{mediaType:'image/png',data:imageData});
  request=pack({generation:'next',type:'request',seq:++seq,surface:'code',method:'mobileImage',args:['local_test',{event:'other-image',part:1}],expires:Date.now()/1000+10});
  await waitFor(()=>response.seq===seq&&response.done);assert.ok(response.error);
  for(const [surface,confirmed,wantError] of [['code',false,false],['cowork',true,true],['code','true',true],['code',true,false],['code',true,false]]){
    request=pack({generation:'next',type:'request',seq:++seq,surface,method:'mobileProjectTrust',args:['D:/fixture',confirmed],expires:Date.now()/1000+10});
    await waitFor(()=>response.seq===seq&&response.done);
    assert.equal(Boolean(response.error),wantError);
    if(!wantError)assert.deepEqual(response.result,{trusted:confirmed,path:'D:/fixture'});
  }
  assert.equal(trustSaves,1,'Explicit native trust is idempotent and never sent by a passive check');
  api.getTranscript=async()=>[{type:'assistant',uuid:'a',message:{content:'fixture-oversized-reply'}}];
  for(const options of [[{historyLimit:10}],[]]){
    request=pack({generation:'next',type:'request',seq:++seq,surface:'cowork',method:'mobileDetail',
      args:['local_test',...options],expires:Date.now()/1000+10});
    await waitFor(()=>response.seq===seq&&response.done);
    assert.match(response.error,/32 MiB/);
    assert.equal(response.historyPageTooLarge,options.length?true:undefined);
    assert.equal(response.result,undefined);
  }
  api.getTranscript=originalTranscript;
  window.__claudeMobileBridge.stop(); await running;
  assert.equal(window.__claudeMobileBridge.status().stopped,true);
  console.log('Desktop file connector: handshake, original session dispatch, deduplication, same-generation reinjection without replay, expiry, allowlist, redaction, restart, replay rejection, stop passed.');
})().catch(e=>{window.__claudeMobileBridge?.stop();console.error(e);process.exitCode=1;});
