'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),vm=require('node:vm');
const {deriveComposerAction}=require('../web/features/chat/composer-state.js');

test('empty composer exposes explicit native continuation and preserves draft actions',()=>{
  const empty={running:false,hasDraft:false,resumeAvailable:true};
  const action=deriveComposerAction(empty);
  assert.equal(action.mode,'resume');assert.equal(action.label,'继续任务');assert.equal(action.sendDisabled,false);
  assert.equal(action.choices,false);assert.equal(action.stop,false);
  assert.equal(deriveComposerAction({...empty,hasDraft:true}).mode,'send');
  assert.equal(deriveComposerAction({...empty,pending:true}).sendDisabled,true);
  assert.equal(deriveComposerAction({...empty,sendEnabled:false}).sendDisabled,true);
  assert.equal(deriveComposerAction({...empty,running:true}).mode,'queue');
  assert.equal(deriveComposerAction({...empty,resumeAvailable:false}).sendDisabled,true);
});

function fixture({request,storage}={}){
  const values=storage||new Map(),calls=[],nodes={message:{value:''},'send-error':{textContent:''}};
  const context={sending:false,currentId:'chat',currentHost:'local',draftGateway:'gateway',
    state:{connected:true,status:'idle',provider:'original',draftAccountIdentity:'account',
      capabilities:{resumeTask:true},resumeTurnId:'stopped'},
    composerToolbar:{localCompose:false,requestSync(){}},currentAccess:()=>({canSend:true}),
    attachments:{rows:[]},codexQuotes:{quotes:[]},$:id=>nodes[id],t:text=>text,
    sessionStorage:{getItem:key=>values.get(key)||null,setItem:(key,value)=>values.set(key,value)},
    uuid:()=> 'operation-'+(values.size+1),sessionUrl:(target,action,host)=>`${host}/${target}/${action}`,
    api:async(url,body)=>{calls.push({url,body});return request?request(body):{status:'accepted'};},
    bumpRecency(){},toast(){},renderCodexWorkModes(){},window:{BridgePresentation:{showError(){}}}};
  const source=fs.readFileSync(require.resolve('../web/shell/app.js'),'utf8');
  const start=source.indexOf('async function resumeCodexTask('),end=source.indexOf("$('composer').onsubmit=",start);
  assert.ok(start>=0&&end>start,'Exercise the production explicit continuation action');
  vm.runInNewContext(source.slice(start,end),context);
  return {context,nodes,values,calls,resume:()=>context.resumeCodexTask()};
}

test('one explicit click sends only id and original turn and preserves edits made in flight',async()=>{
  let finish;
  const ui=fixture({request:()=>new Promise(resolve=>finish=resolve)});
  const pending=ui.resume();await ui.resume();assert.equal(ui.calls.length,1);
  assert.equal(ui.calls[0].url,'local/chat/continue-task');
  assert.deepEqual(Object.keys(ui.calls[0].body).sort(),['id','turnId']);
  assert.equal(ui.calls[0].body.turnId,'stopped');
  ui.nodes.message.value='new draft';ui.context.attachments.rows.push({id:'new-file'});
  finish({status:'accepted'});await pending;
  assert.equal(ui.nodes.message.value,'new draft');assert.equal(ui.context.attachments.rows.length,1);
});

test('only the explicit native continuation target authorizes the action',async()=>{
  const ui=fixture();
  delete ui.context.state.resumeTurnId;
  ui.context.state.turns=[{id:'original'}];
  await ui.resume();
  assert.equal(ui.calls.length,0);
  assert.match(ui.nodes['send-error'].textContent,/刷新/);
});

test('systemError continuation keeps normal send disabled and obeys read-only access',async()=>{
  const ui=fixture();
  ui.context.state.status='systemError';
  ui.context.currentAccess=()=>({canSend:false,canResumeTask:true,readOnly:true});
  await ui.resume();
  assert.equal(ui.calls.length,0);
  ui.context.currentAccess=()=>({canSend:false,canResumeTask:true,readOnly:false});
  await ui.resume();
  assert.equal(ui.calls[0].body.turnId,'stopped');
});

test('unknown acknowledgement retains one operation id across reload and explicit retry',async()=>{
  const ui=fixture({request:()=>{throw Error('network');}});await ui.resume();
  const reloaded=fixture({storage:ui.values,request:()=>({status:'unknown'})});await reloaded.resume();
  assert.equal(reloaded.calls[0].body.id,ui.calls[0].body.id);
  assert.match(reloaded.nodes['send-error'].textContent,/尚未确认/);
});

for(const reason of ['draft','attachment','quote','active','disconnected','unsupported','offline'])test(`continuation never dispatches for ${reason}`,async()=>{
  const ui=fixture();
  if(reason==='draft')ui.nodes.message.value='draft';
  if(reason==='attachment')ui.context.attachments.rows.push({id:'file'});
  if(reason==='quote')ui.context.codexQuotes.quotes.push({text:'quote'});
  if(reason==='active')ui.context.state.status='active';
  if(reason==='disconnected')ui.context.state.connected=false;
  if(reason==='unsupported')ui.context.state.capabilities.resumeTask=false;
  if(reason==='offline')ui.context.composerToolbar.localCompose=true;
  await ui.resume();assert.equal(ui.calls.length,0);
});
