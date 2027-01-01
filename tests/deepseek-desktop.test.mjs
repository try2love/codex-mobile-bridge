// Adapted from coding-mobile (MIT); see bridge/clients/LICENSE.coding-mobile.
import assert from 'node:assert/strict';
import {mkdir,mkdtemp,writeFile,readFile,rm} from 'node:fs/promises';
import {join} from 'node:path';
import {apply} from '../bridge/clients/deepseek/host.mjs';

await mkdir('.tmp',{recursive:true});
const folder=await mkdtemp(join('.tmp','mobile-harness-test-')),endpoint=join(folder,'endpoint.json'),configPath=join(folder,'config.json');
await writeFile(configPath,JSON.stringify({token:'fixture-secret',endpoint}));
const handlers=new Map(),calls=[],disposers=[];let pluginReads=0,modelReads=0,promptAccepted=true;
const defaultSelection={provider:'deepseek',model:'chat',reasoningEffort:'high'};
const row={sessionId:'session-one',cwd:folder,running:true,updatedAt:1,projections:{asOfSeq:3,values:{title:'Fixture',todos:[{content:'check',status:'in_progress'}],modelSelection:{next:{provider:'deepseek',model:'chat',reasoningEffort:'high'}}}}};
const ctx={profileContext:{runtimeVersion:'0.4.0-rc.2'},sessionController:{list:async()=>({items:[row]}),projections:async()=>({kind:'sequenced',asOfSeq:3}),events:async()=>({cursor:3,records:[{event:{seq:1,type:'request/header',data:{token:'PRIVATE'}}},{event:{seq:2,type:'user/message',data:{content:[{type:'text',text:'hello'}]}}}],hasMore:false}),
  prompt:async value=>{calls.push(value);return {accepted:promptAccepted};},cancel:async value=>calls.push(value),selectModel:async value=>{calls.push(value);return {selected:{...value,reasoningEffort:'high'}};},create:async value=>{calls.push(value);return value;}},
  modelController:{catalog:async()=>{modelReads++;return {default:defaultSelection,groups:[{id:'deepseek',name:'DeepSeek API',models:[{id:'chat',name:'Chat',reasoning:{efforts:[{id:'high'}],defaultEffort:'high'}}]},{id:'deepseek-account',name:'DeepSeek Account',models:[{id:'chat',name:'Chat'}]}]};}},
  pluginInventory:{list:async()=>{pluginReads++;return {entries:[{moduleName:'@deepseek-ai/dsh-skill-office',enabled:true,fiberPhase:'active',meta:{title:{'zh-CN':'Office 文档'}}}],agentPresets:[{id:'default',rows:[{moduleName:'@deepseek-ai/dsh-skill-office',enabled:true,fiberPhase:'active'},{moduleName:'@deepseek-ai/dsh-tool-browser',enabled:false,fiberPhase:null}]}]};}},
  sessionSkillCatalog:{list:async()=>({skills:[{name:'review',description:'Review'}]})},permissionPresets:{catalog:()=>({options:[{value:'default',name:'Default'},{value:'full-access',name:'Full access'}]})},workspaceRegistry:{list:()=>[]},agents:{list:()=>[],get:()=>({session:{id:'native-session'}})},on:(name,fn)=>handlers.set(name,fn),effect:setup=>{const dispose=setup();disposers.push(dispose);return dispose;}};
await apply(ctx,{configPath});const {port}=JSON.parse(await readFile(endpoint,'utf8'));
const request=(action,body={},token='fixture-secret',sid='session-one')=>fetch(`http://127.0.0.1:${port}/mobile`,{
  method:'POST',headers:{Authorization:'Bearer '+token,'Content-Type':'application/json'},
  body:JSON.stringify({action,sid,body:{revision:15,...body}}),
});
try{
  let runtime=await(await request('lifecycle')).json();assert.equal(runtime.complete,true);assert.equal(runtime.sessions.length,0);
  ctx.agents.list=()=>[{id:'hidden-child',status:'running'}];runtime=await(await request('lifecycle')).json();assert.equal(runtime.sessions[0].status,'active');assert.equal(runtime.sessions[0].runtimeKnown,true);
  ctx.agents.list=()=>[{id:'unknown-child'}];runtime=await(await request('lifecycle')).json();assert.equal(runtime.sessions[0].status,'unknown');assert.equal(runtime.sessions[0].runtimeKnown,false);
  delete ctx.agents.list;assert.equal((await(await request('lifecycle')).json()).complete,false);ctx.agents.list=()=>[];
  row.projections.values.permissions={currentValue:'full-access'};
  row.projections.values.contextPressure={projectedTokens:120,pressureTokens:100,contextWindow:1000};
  const session=(await(await request('detail')).json()).session;
  assert.equal(session.permissionMode,'full-access');assert.equal(session.permissionLabel,'Full access');
  assert.deepEqual(session.contextUsage,{usedTokens:120,contextWindow:1000,pressureTokens:100,estimated:true});
  delete row.projections.values.contextPressure;delete row.projections.values.permissions;
  const readsBeforeIdentity=modelReads;
  assert.deepEqual(await(await request('identity')).json(),{connected:true,bridgeRevision:15});
  assert.equal(modelReads,readsBeforeIdentity);
  const initialStatus=await(await request('status')).json();assert.equal(initialStatus.configured,false);assert.equal(initialStatus.bridgeRevision,15);
  assert.equal(initialStatus.sessionEvents,true);
  const watch=async(cursor,waitMs=0)=>{
    const response=await request('watch-session',{cursor,waitMs});
    assert.equal(response.status,200);
    const value=await response.json();
    assert.deepEqual(Object.keys(value),['cursor']);
    return value.cursor;
  };
  const startCursor=await watch();
  assert.equal((await request('watch-session',{cursor:startCursor,revision:12})).status,400);
  handlers.get('agent/status')({agent:{id:'other'},status:'idle'});
  assert.equal(await watch(startCursor,5),startCursor);
  const onChange=watch(startCursor,2200);
  handlers.get('agent/status')({agent:{id:row.sessionId},status:'idle'});
  const nextCursor=await onChange;
  assert.notEqual(nextCursor,startCursor);
  handlers.get('session/event')({id:row.sessionId},{type:'turn/end',data:{private:'redacted'}});
  assert.notEqual(await watch(nextCursor),nextCursor);
  const current=await watch(),getAgent=ctx.agents.get;
  ctx.agents.get=()=>({status:'running'});
  const missed=await watch(current,10);
  assert.notEqual(missed,current);
  ctx.agents.get=()=>{throw Error('disposed');};
  assert.notEqual(await watch(missed,10),missed);
  handlers.get('agent/status')({agent:{id:row.sessionId},status:'idle'});
  ctx.agents.get=getAgent;
  assert.equal((await request('watch-session',{},'wrong')).status,403);
  assert.equal(calls.length,0);
  const services={settings:{describe:options=>{assert.deepEqual(options,{redactSecrets:true});return [{ns:'provider',value:{apiKeyEnv:'FIXTURE_KEY',private:'DO-NOT-EXPOSE'}}];}},credentials:{describe:async ref=>{assert.equal(ref,'FIXTURE_KEY');return {configured:true};},resolve:()=>{throw Error('Must not resolve credentials');}},llm:{listConfigurableProviders:()=>[{provider:'deepseek',settingsNs:'provider',settingsPath:[]}]}};
  ctx.get=name=>services[name];
  assert.equal((await(await request('status')).json()).configured,true);
  const account=await(await request('account',{},'fixture-secret',null)).json();assert.equal(account.current.kind,'api');assert.equal(account.current.label,'DeepSeek API');assert.equal(account.readOnly,true);assert.equal(account.canManage,false);assert.equal(account.current.credentialRef,'FIXTURE_KEY');assert.equal(account.current.credentialSource,'unknown');assert.ok(!JSON.stringify(account).includes('DO-NOT-EXPOSE'));assert.equal(calls.length,0);
  assert.deepEqual(account.groups.map(g=>g.id),['deepseek']);assert.deepEqual(account.models,[{id:'deepseek/chat',name:'Chat',efforts:['high'],defaultEffort:'high'}]);
  const currentCatalog=ctx.modelController.catalog;
  ctx.sessionController.modelCatalog=()=>assert.fail('must not retry another controller on a native error');
  ctx.modelController.catalog=()=>{throw new TypeError('sensitive native error');};
  const failure=await request('status');assert.equal(failure.status,500);
  assert.ok(!(await failure.text()).includes('sensitive'));
  ctx.modelController.catalog=currentCatalog;
  delete ctx.sessionController.modelCatalog;
  services.deepseekAccount={getState:async()=>({status:'credential-stored',attempt:{private:'DO-NOT-EXPOSE'}})};
  const official=await(await request('account')).json();assert.equal(official.sources.find(s=>s.kind==='account').label,'DeepSeek Account');assert.ok(!JSON.stringify(official).includes('DO-NOT-EXPOSE'));
  assert.ok(official.models.some(m=>m.id==='deepseek-account/chat'));assert.equal(calls.length,0);
  assert.equal((await request('list',{},'wrong')).status,403);
  let listed=(await(await request('list')).json()).sessions[0];assert.equal(listed.runtimeKnown,true);assert.equal(listed.status,'active');
  delete row.running;listed=(await(await request('list')).json()).sessions[0];assert.equal(listed.runtimeKnown,false);assert.equal(listed.status,'unknown');row.running=true;
  const detail=await(await request('detail')).json();assert.equal(detail.session.title,'Fixture');assert.ok(!JSON.stringify(detail).includes('PRIVATE'));
  assert.equal(detail.capabilities.fork,false);
  const originalList=ctx.sessionController.list;
  ctx.sessionController.list=async()=>({items:[row,{...row,sessionId:'forked',parentSessionId:row.sessionId},{...row,sessionId:'subagent',parentSessionId:row.sessionId,origin:'subagent'}]});
  assert.deepEqual((await(await request('list')).json()).sessions.map(s=>s.id),['session-one','forked']);
  ctx.sessionController.list=originalList;
  const originalPage=ctx.sessionController.events,branchCalls=[];
  ctx.sessionController.fork=async value=>{branchCalls.push(value);return {sessionId:'native-child'};};
  assert.equal((await(await request('detail')).json()).capabilities.fork,true);
  assert.equal((await request('fork',{messageId:'3:0'})).status,400);
  ctx.sessionController.events=async()=>({cursor:3,records:[{event:{seq:3,type:'turn/end',data:{reason:{kind:'aborted'}}}}],hasMore:false});
  assert.equal((await request('fork',{messageId:'3'})).status,400);assert.equal(branchCalls.length,0);
  ctx.sessionController.events=async args=>{assert.equal(args.throughSeq,3);return {cursor:3,records:[{event:{seq:3,type:'turn/end',data:{reason:{kind:'completed'}}}}],hasMore:false};};
  assert.deepEqual(await(await request('fork',{messageId:'3'})).json(),{status:'ready',result:{id:'native-child'}});
  assert.deepEqual(branchCalls,[{sessionId:'session-one',atSeq:3,allowMigration:false}]);
  ctx.sessionController.events=originalPage;delete ctx.sessionController.fork;
  const models=await(await request('catalog')).json();assert.equal(models.models[0].id,'deepseek/chat');
  assert.equal(models.capabilities.models,true);assert.equal(models.capabilities.attachments,true);assert.equal(detail.capabilities.permissions,false);assert.equal(detail.session.backend,'deepseek');
  const originalProjection=row.projections.values.modelSelection;delete row.projections.values.modelSelection;
  const fresh=await(await request('catalog',{section:'models'})).json();assert.equal(fresh.currentModel,'deepseek/chat');assert.equal(fresh.currentEffort,'high');
  services.agentDefaultModel={currentSelection:()=>defaultSelection};
  assert.equal((await(await request('detail')).json()).session.model,'deepseek/chat');
  row.projections.values.modelSelection=originalProjection;
  assert.equal(models.skills.filter(p=>p.id==='installed:@deepseek-ai/dsh-skill-office').length,1);assert.equal(models.skills.find(p=>p.name==='Office 文档').selectable,false);
  const before=pluginReads;await request('catalog',{section:'models'});assert.equal(pluginReads,before);
  const modelBefore=modelReads;const plugins=await(await request('catalog',{section:'plugins'})).json();assert.equal(modelReads,modelBefore);assert.equal(plugins.models,undefined);
  assert.equal((await request('send',{id:'invalid',text:'no',plugins:['installed:@deepseek-ai/dsh-skill-office']})).status,400);assert.equal(calls.length,0);
  ctx.sessionSkillCatalog.list=async()=>({skills:[{name:'review'},{name:'test-api'},{name:'disabled',enabled:false},
    {name:'hidden',invocation:{userInvocable:false}},{name:'invalid/path'}]});
  const priorPlugins=pluginReads;
  const skills=await(await request('catalog',{section:'skills'})).json();
  assert.equal(skills.nativeSkillCommands,true);
  assert.equal(models.nativeSkillCommands,true);
  assert.deepEqual(skills.skills.filter(s=>s.selectable).map(s=>s.id),['review','test-api']);
  for(const plugins of [['invalid/path'],['disabled'],['hidden'],['unknown'],['review',null],'review']){
    assert.equal((await request('send',{id:'invalid',text:'no',plugins})).status,400);
  }
  assert.equal(calls.length,0);
  assert.equal((await(await request('send',{id:'r',text:'follow-up',plugins:['review','test-api','review']})).json()).status,'queued');
  assert.equal(calls[0].mode,'queue');assert.equal(calls[0].content[0].text,'/review /test-api\n\nfollow-up');
  assert.equal(modelReads,modelBefore);assert.equal(pluginReads,priorPlugins);
  const selected=await(await request('settings',{model:'deepseek/chat',effort:''})).json();assert.equal(selected.effort,'high');assert.equal(calls.at(-1).provider,'deepseek');assert.equal(calls.at(-1).model,'chat');assert.equal(calls.at(-1).reasoningEffort,undefined);
  assert.equal((await request('settings',{model:'deepseek/chat',effort:'unsupported'})).status,400);
  assert.equal(models.capabilities.manualModels,true);assert.equal(models.capabilities.manualEffort,true);
  const nativeSelect=ctx.sessionController.selectModel;
  ctx.sessionController.selectModel=async value=>{assert.equal(value.model,'not-in-bridge-cache');assert.equal(value.reasoningEffort,'high');throw Error('session/model-unavailable');};
  const rejected=await request('settings',{model:'deepseek/not-in-bridge-cache',effort:'high',manualEffort:true});assert.equal(rejected.status,400);assert.match(JSON.stringify(await rejected.json()),/model-unavailable/);
  ctx.sessionController.selectModel=nativeSelect;
  const nativeCatalog=ctx.modelController.catalog;ctx.modelController.catalog=async()=>{throw Error('catalog unavailable');};
  const manual=await(await request('settings',{model:'deepseek/manual',effort:'high',manualModel:true,manualEffort:true})).json();assert.equal(manual.status,'accepted');assert.equal(manual.model,'deepseek/manual');ctx.modelController.catalog=nativeCatalog;
  const beforeAccess=calls.length;
  const permissionAgent={id:row.sessionId,status:'idle',session:{id:row.sessionId}};
  ctx.agents.get=()=>permissionAgent;
  row.projections.values.permissions={currentValue:'default'};
  const presets=ctx.permissionPresets;
  let presetApproval='never';
  presets.resolve=value=>value==='default'?{sandbox:'workspace-write',approval:'ask'}:{sandbox:'danger-full-access',approval:presetApproval};
  presets.current=session=>{assert.equal(session,permissionAgent.session);return row.projections.values.permissions.currentValue;};
  presets.setPreset=value=>{
    calls.push(value);
    return row.projections.values.permissions={currentValue:value.preset};
  };
  assert.equal((await request('access')).status,400);
  row.running=false;
  const permissions=await(await request('access')).json();
  assert.equal(permissions.options.length,2);
  assert.equal(permissions.options[1].requiresConfirmation,true);
  const switchAccess={mode:'full-access',accessRevision:permissions.accessRevision};
  assert.equal((await request('access',switchAccess)).status,400);
  switchAccess.confirmed=true;
  assert.equal((await request('access',{...switchAccess,mode:'invalid'})).status,400);
  presetApproval='ask';
  assert.equal((await request('access',switchAccess)).status,400);
  presetApproval='never';
  assert.equal(calls.length,beforeAccess);
  assert.equal((await request('access',switchAccess)).status,200);
  assert.deepEqual(calls.at(-1),{sessionId:row.sessionId,preset:'full-access'});
  assert.equal((await request('access',switchAccess)).status,400);
  row.running=true;
  // The gateway's validated upload may exceed the previous 5 MiB host JSON limit.
  const pixels=Buffer.alloc(4*1024*1024,1).toString('base64');
  assert.equal((await(await request('send',{id:'image',text:'',mode:'steer',resolvedImages:[{url:'data:image/png;base64,'+pixels,name:'example.png'}]})).json()).status,'accepted');
  assert.deepEqual(calls.at(-1).content,[{type:'image',mediaType:'image/png',data:pixels,name:'example.png'}]);assert.equal(calls.at(-1).mode,'steer');
  const beforeInvalid=calls.length;assert.equal((await request('send',{id:'invalid-image',text:'',resolvedImages:[{url:'data:image/svg+xml;base64,AAAA'}]})).status,400);assert.equal(calls.length,beforeInvalid);
  assert.equal((await request('send',{id:'file',text:'hello',resolvedFiles:[{path:'/tmp/secret'}]})).status,400);assert.equal(calls.length,beforeInvalid);
  promptAccepted=false;assert.equal((await request('send',{id:'unconfirmed',text:'hello'})).status,400);promptAccepted=true;
  let desktopAborted=false;
  const req={agent:{id:'session-one'},questions:[{id:'q',question:'Choose',options:[{label:'A'}]}],signal:new AbortController().signal};
  const waiting=handlers.get('user-questions/request')(req,()=>new Promise((resolve,reject)=>req.signal.addEventListener('abort',()=>{desktopAborted=true;reject(Error('cancelled'));})));
  const question=(await(await request('list')).json()).sessions[0].requests[0];assert.equal(question.input.questions[0].id,'q');
  await request('respond',{requestId:question.id,answers:{q:{answers:['A','custom']}}});
  const answer=await waiting;assert.deepEqual(answer.answers[0],{id:'q',selected:['A'],custom:'custom'});assert.ok(desktopAborted);
  // A native tool approval is distinct from a structured user question.
  let desktopCancelled=false;
  const approvalReq={agent:{id:'session-one'},toolName:'shell',reason:'Run command',signal:new AbortController().signal};
  const approval=handlers.get('approval/request')(approvalReq,()=>new Promise((resolve,reject)=>approvalReq.signal.addEventListener('abort',()=>{desktopCancelled=true;reject(Error('cancelled'));})));
  const pending=(await(await request('list')).json()).sessions[0].requests[0];
  assert.equal(pending.needsInput,false);assert.equal(pending.tool,'shell');
  assert.equal((await request('respond',{requestId:pending.id,decision:'always'})).status,400);
  await request('respond',{requestId:pending.id,decision:'accept'});
  assert.equal(await approval,'allowed-once');assert.ok(desktopCancelled);
  assert.equal((await request('respond',{requestId:pending.id,decision:'accept'})).status,400);
  let answerDesktop;
  const second=handlers.get('approval/request')({...approvalReq,signal:new AbortController().signal},()=>new Promise(resolve=>{answerDesktop=resolve;}));
  await new Promise(resolve=>setTimeout(resolve,0));answerDesktop('rejected');
  assert.equal(await second,'rejected');assert.equal((await(await request('list')).json()).sessions[0].requests.length,0);
  // Plan commands are scoped native commands, never model prompts. The plan
  // service is isolated below the agent preset, so direct ctx.planMode is absent.
  row.running=false;let goal=null;const nativeAgent={id:'session-one',status:'idle',session:{id:'session-one'}};
  ctx.agents.get=()=>nativeAgent;
  ctx.sessionController.resolveAgent=async id=>{calls.push({resumeSession:id});ctx.agents.get=()=>nativeAgent;return {agent:nativeAgent};};
  services.commands={list:()=>[{definitionId:'@deepseek-ai/dsh-plan-mode',name:'plan'}],execute:async(agent,line,attachments)=>{
    assert.equal(agent,nativeAgent);assert.deepEqual(attachments,[]);calls.push({nativeCommand:line});
    row.projections.values.plan={active:line==='/plan'};return {commandId:'native-command',result:{kind:'success'}};
  }};
  services.goals={get:()=>goal,create:(agent,{objective})=>{goal={id:'goal',revision:1,phase:'active',activation:'armed',objective};},
    pause:(agent,ref)=>{assert.equal(ref.revision,goal.revision);goal={...goal,revision:goal.revision+1,activation:'disarmed'};},
    resume:()=>{goal={...goal,revision:goal.revision+1,activation:'armed'};},clear:()=>{goal=null;}};
  assert.equal((await(await request('detail')).json()).capabilities.plan,true);
  assert.equal((await request('work-mode',{mode:'plan'})).status,200);
  assert.equal((await(await request('detail')).json()).session.collaborationMode,'plan');
  assert.equal((await request('goal',{operation:'set',objective:'one'})).status,400);
  assert.equal((await request('work-mode',{mode:'default'})).status,200);
  assert.equal((await request('goal',{operation:'set',objective:'one'})).status,200);
  ctx.agents.list=()=>[nativeAgent];assert.equal((await(await request('lifecycle')).json()).sessions[0].status,'active','armed native goals protect idle gaps between rounds');
  assert.equal((await request('goal',{operation:'pause',expected:{goalId:'goal',revision:0}})).status,400);
  assert.equal((await request('goal',{operation:'pause',expected:{goalId:'goal',revision:1}})).status,200);
  assert.equal((await(await request('detail')).json()).session.goal.status,'paused');
  assert.equal((await request('goal',{operation:'resume',expected:{goalId:'goal',revision:2}})).status,200);
  assert.equal((await request('goal',{operation:'clear',expected:{goalId:'goal',revision:3}})).status,200);
  const liveGet=ctx.agents.get;ctx.agents.get=()=>null;
  const cold=(await(await request('detail')).json()).session;assert.equal(cold.connectionState,'detached');assert.equal(cold.capabilities.resume,true);
  const beforeResume=calls.length;assert.equal((await request('resume')).status,200);assert.deepEqual(calls.at(-1),{resumeSession:'session-one'});assert.equal(calls.length,beforeResume+1);ctx.agents.get=liveGet;
  delete services.commands;delete services.goals;ctx.agents.list=()=>[];
  assert.equal((await(await request('detail')).json()).capabilities.plan,false);
  const sampled=[], countBeforeSample=calls.length;
  services.llm.stream=async function*(input){
    sampled.push(input);
    yield {type:'reasoning-delta',text:'private'};
    yield {type:'text-delta',text:JSON.stringify({suggestion:'go'})};
    yield {type:'finish',reason:{kind:'stop'}};
  };
  const snap=await(await request('detail')).json();
  assert.equal(snap.capabilities.standaloneSuggestions,true);
  assert.equal(snap.session.suggestionSeq,3);
  const draft={seq:3,parent:'deepseek/chat',model:'deepseek/chat',prompt:'fixture',input:'[{}]',effort:'high'};
  for(const revision of [undefined,12,13,14,'15',16]){
    assert.equal((await request('prediction',{...draft,revision})).status,400);
  }
  assert.equal(sampled.length,0);
  assert.deepEqual(await(await request('prediction',draft)).json(),{text:JSON.stringify({suggestion:'go'})});
  assert.equal(sampled[0].system,'fixture');assert.equal(sampled[0].reasoningEffort,'high');
  assert.equal(sampled[0].tools,undefined);assert.equal(sampled[0].sessionId,undefined);
  for(const changes of [{seq:2},{model:'deepseek-account/chat'},{effort:'extreme'}])
    assert.equal((await request('prediction',{...draft,...changes})).status,400);
  row.running=true;assert.equal((await request('prediction',draft)).status,400);row.running=false;
  assert.equal(sampled.length,1);assert.equal(calls.length,countBeforeSample);
  const origin=await fetch(`http://127.0.0.1:${port}/mobile`,{method:'POST',headers:{Authorization:'Bearer fixture-secret',Origin:'https://evil.invalid'},body:'{}'});
  assert.equal(origin.status,403);
  assert.equal((await request('unsupported')).status,400);
  assert.equal(disposers.length,1,'native fiber disposal must own the HTTP server');
  await disposers.shift()();
  await assert.rejects(readFile(endpoint),{code:'ENOENT'});
  await assert.rejects(request('status'));
  // Disposing an older connector must not erase a newer host generation's endpoint.
  await apply(ctx,{configPath});const first=JSON.parse(await readFile(endpoint,'utf8'));
  await apply(ctx,{configPath});const secondHost=JSON.parse(await readFile(endpoint,'utf8'));
  assert.notEqual(first.generation,secondHost.generation);
  await disposers.shift()();assert.deepEqual(JSON.parse(await readFile(endpoint,'utf8')),secondHost);
  await disposers.shift()();await assert.rejects(readFile(endpoint),{code:'ENOENT'});
  await assert.rejects(fetch(`http://127.0.0.1:${secondHost.port}/mobile`,{method:'POST'}));
  console.log('PASS: Harness authenticated session adapter, code-free reads, model catalog, queued prompt, synchronized question and stale-dialog cancellation.');
}finally{for(const dispose of disposers.reverse())await dispose();if(handlers.has('dispose'))await handlers.get('dispose')();await rm(folder,{recursive:true,force:true});}
