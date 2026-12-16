'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
function fixture(saved=new Map()){
  function node(){return {value:'',textContent:'',disabled:false,hidden:false,children:[],get firstElementChild(){return this.children[0];},append(...v){this.children.push(...v);},replaceChildren(...v){this.children=v;},setAttribute(key,value){this[key]=value;},querySelector(selector){return this.children.find(child=>'.'+child.className===selector);},focus(){this.focused=true;}};}
  const hint=node(),goalRoot=node(),goalOption=node(),goalToggle=node();goalOption.value='goal';
  const select={get value(){return goalOption.value;},set value(value){goalOption.value=value;},disabled:false,title:'',onchange:null,querySelector(){return goalOption;}};
  const storage={getItem:key=>saved.get(key)||null,setItem:(key,value)=>saved.set(key,value),removeItem:key=>saved.delete(key)};
  const ctx=vm.createContext({crypto:require('node:crypto').webcrypto,select,hint,goalRoot,goalToggle,storage,localStorage:storage,window:{},document:{createElement:node}});
  for(const name of ['shared/i18n.js','features/chat/modes.js'])vm.runInContext(fs.readFileSync(path.join(__dirname,'../web',name),'utf8'),ctx);
  const statusCalls=[];const panel=vm.runInContext('new WorkModes({select,hint,goalRoot,goalToggle,storage,onStatus:payload=>{if(payload.status===\'paused\')throw Error(\'offline\')}})',ctx);
  const all=n=>[n,...n.children.flatMap(all)];
  const text=()=>all(goalRoot).map(n=>n.textContent).join('\n');
  return {panel,select,goalOption,hint,goalRoot,goalToggle,text,saved,statusCalls,find:predicate=>all(goalRoot).find(predicate),language:()=>vm.runInContext("BridgeI18n.setLanguage('en')",ctx)};
}
const idle={status:'idle',collaborationMode:'default',connected:true,host:'local'};
test('mode follows desktop until explicitly chosen and is isolated by host/thread',()=>{
  const ui=fixture();ui.panel.open('local|a');ui.panel.render({...idle,collaborationMode:'plan'},'send',false);
  assert.equal(ui.select.value,'plan');ui.select.value='goal';ui.select.onchange();
  ui.panel.render(idle);assert.equal(ui.select.value,'goal');
  ui.panel.open('remote|a');ui.panel.render(idle);assert.equal(ui.select.value,'default');
  ui.panel.open('local|a');ui.panel.render(idle);assert.equal(ui.select.value,'goal');
});
test('steering cannot switch mode and unfinished goals prevent another goal',()=>{
  const ui=fixture();ui.panel.open('local|a');ui.panel.render({...idle,status:'active'},'steer',false);
  assert.equal(ui.select.disabled,true);assert.equal(ui.panel.value('steer'),null);assert.equal(ui.goalOption.disabled,true);
  ui.panel.render({...idle,goal:{objective:'Work',status:'paused'}},'send',false);assert.equal(ui.goalOption.disabled,true);
  ui.panel.render({...idle,goal:{objective:'Work',status:'complete'}});assert.equal(ui.goalOption.disabled,false);
});
test('submitted request stays pending until a real goal appears; failure is explicit',()=>{
  const ui=fixture();ui.panel.open('local|a');ui.panel.render({...idle,goalSubmission:{status:'pending'}},'send',false);
  assert.match(ui.text(),/正在开启原生目标/);assert.doesNotMatch(ui.text(),/目标进行中/);
  ui.panel.render({...idle,goalSubmission:{status:'unconfirmed'}});assert.match(ui.text(),/尚未确认/);
  ui.panel.render({...idle,goal:{objective:'Original goal',status:'active',tokensUsed:120,tokenBudget:500}});
  assert.match(ui.text(),/Original goal/);assert.match(ui.text(),/120 \/ 500/);assert.match(ui.text(),/目标进行中/);
  ui.goalRoot.firstElementChild.open=true;
  ui.language();ui.panel.render();assert.match(ui.text(),/Goal active|目标进行中/);assert.match(ui.text(),/Original goal/);
  assert.equal(ui.goalRoot.firstElementChild.open,true);
});
test('goal selection resets only after accepted submission and never alters another chat',()=>{
  const ui=fixture();ui.panel.open('local|a');ui.select.value='goal';ui.select.onchange();ui.panel.render(idle,'send',true);
  assert.equal(ui.select.disabled,true);assert.equal(ui.panel.value('send'),'goal');
  ui.panel.open('local|b');ui.select.value='plan';ui.select.onchange();
  ui.panel.submitted('local|a','goal');assert.equal(ui.select.value,'plan');
  ui.panel.open('local|a');ui.panel.render({...idle,collaborationMode:'plan'},'send',false);assert.equal(ui.select.value,'default');
});
test('reopening while state loads clears previous goal and keeps controls disabled',()=>{
  const ui=fixture();ui.panel.open('local|a');ui.panel.render({...idle,goal:{objective:'Private A',status:'active'}},'send',false);
  ui.panel.open('local|b');assert.equal(ui.select.disabled,true);assert.equal(ui.goalRoot.hidden,true);assert.doesNotMatch(ui.text(),/Private A/);
});
test('hiding persists for the same goal across refresh and status updates, and restoring keeps the goal intact',()=>{
  const goal={createdAt:100,objective:'Keep working',status:'active'},view={...idle,goal};
  const ui=fixture();ui.panel.open('local|a');ui.panel.render(view,'send',false);
  ui.goalRoot.querySelector('.goal-close').onclick();
  assert.equal(ui.goalRoot.hidden,true);assert.equal(ui.goalToggle.hidden,false);assert.equal(goal.status,'active');
  const refreshed=fixture(ui.saved);refreshed.panel.open('local|a');refreshed.panel.render({...view,goal:{...goal,status:'complete',tokensUsed:123}});
  assert.equal(refreshed.goalRoot.hidden,true);assert.equal(refreshed.goalToggle.hidden,false);
  refreshed.goalToggle.onclick();assert.equal(refreshed.goalRoot.hidden,false);
  assert.equal(refreshed.goalRoot.querySelector('.goal-close').focused,true);
});
test('a new goal is visible, and hidden preferences do not leak across hosts or chats',()=>{
  const ui=fixture(),goal={createdAt:100,objective:'Same objective',status:'active'};
  ui.panel.open('local|a');ui.panel.render({...idle,goal});ui.goalRoot.querySelector('.goal-close').onclick();
  for(const key of ['remote|a','local|b']){ui.panel.open(key);ui.panel.render({...idle,goal});assert.equal(ui.goalRoot.hidden,false);}
  ui.panel.open('local|a');ui.panel.render({...idle,goal:{...goal,createdAt:200}});assert.equal(ui.goalRoot.hidden,false);
  ui.panel.render({...idle,goal:null});assert.equal(ui.goalToggle.hidden,true);assert.equal(ui.goalRoot.hidden,true);
});

test('paused and active goals expose resume and pause actions',async()=>{
 const ui=fixture();
 ui.panel.render({status:'idle',connected:true,host:'local',goal:{objective:'Work',status:'paused'}},'send',false);
 const resume=ui.find(n=>(n.className||'').includes('goal-status'));
 assert.ok(resume);await ui.panel.setStatus('paused');
 assert.match(ui.text(),/offline/);
 ui.panel.render({status:'idle',connected:true,host:'local',goal:{objective:'Work',status:'active'}},'send',false);
 const pause=ui.find(n=>(n.className||'').includes('goal-status'));
 assert.ok(pause);await ui.panel.setStatus('active');
 assert.match(ui.text(),/Goal active|目标进行中/);
});

test('limited goals can pause and complete goals can be cleared',()=>{
 const ui=fixture();
 ui.panel.render({status:'idle',connected:true,host:'local',goal:{objective:'Work',status:'usageLimited'}},'send',false);
 assert.match(ui.text(),/目标已达到用量限制/);assert.match(ui.text(),/关闭目标/);
 assert.ok(ui.find(n=>(n.className||'').includes('goal-status')));
 ui.panel.render({status:'idle',connected:true,host:'local',goal:{objective:'Work',status:'complete'}},'send',false);
 assert.match(ui.text(),/目标已完成/);assert.ok(ui.find(n=>(n.className||'').includes('goal-cancel')));
});

test('Goal mode is disabled when the desktop runtime is unavailable',()=>{
 const ui=fixture();
 ui.panel.open('local|a');
 ui.panel.render({...idle,goalRuntimeAvailable:false},'send',false);
 assert.equal(ui.goalOption.disabled,true);
 ui.select.value='goal';ui.select.onchange();ui.panel.render({...idle,goalRuntimeAvailable:false},'send',false);
 assert.match(ui.goalOption.title,/未找到桌面 App 的 Codex 运行时/);
 ui.language();ui.panel.render({...idle,goalRuntimeAvailable:false},'send',false);
 assert.match(ui.goalOption.title,/desktop Codex runtime was not found/);
});

test('remote Goal requires explicit native CLI capability while local legacy views remain supported',()=>{
 const ui=fixture(),remote={...idle,host:'remote:test',goalRuntimeAvailable:true,
   access:{source:'cli',runtime:'cli',canUseGoal:true}};
 ui.panel.open('remote:test|a');ui.panel.render(remote,'send',false);
 assert.equal(ui.goalOption.disabled,false);
 ui.panel.render({...remote,goal:{objective:'Remote work',status:'paused'}},'send',false);
 assert.ok(ui.find(n=>(n.className||'').includes('goal-status')));
 for(const view of [{...remote,access:{source:'cli',canUseGoal:false}},
                    {...remote,goalRuntimeAvailable:false},
                    {...remote,goalRuntimeAvailable:undefined,access:undefined},
                    {...remote,access:{source:'desktop',canUseGoal:false}}]){
   ui.panel.render(view,'send',false);
   assert.equal(ui.goalOption.disabled,true);
   assert.equal(ui.find(n=>(n.className||'').includes('goal-status')),undefined);
 }
 ui.panel.render({...remote,access:{source:'cli',runtime:'cli',canUseGoal:false}},'send',false);
 assert.match(ui.goalOption.title,/当前 Codex 会话暂不支持目标模式/);
 ui.panel.render({...remote,access:{source:'cli',runtime:'desktop',canUseGoal:false}},'send',false);
 assert.match(ui.goalOption.title,/SSH 主机/);
 ui.panel.render(idle,'send',false);
 assert.equal(ui.goalOption.disabled,false);
});

test('a disconnected CLI cannot regain Goal actions on a later direct render',()=>{
 const ui=fixture(),goal={objective:'Work',status:'active'};
 ui.panel.open('local|a');ui.panel.render({...idle,goal,access:{source:'cli',canUseGoal:true}},'send',false);
 assert.ok(ui.find(n=>(n.className||'').includes('goal-status')));
 const disconnected={...idle,connected:false,goal,goalRuntimeAvailable:true,
   access:{source:'cli',canUseGoal:false}};
 ui.panel.render(disconnected,'send',false);
 ui.panel.render(undefined,'queue',false);
 assert.equal(ui.goalOption.disabled,true);
 assert.equal(ui.find(n=>(n.className||'').includes('goal-status')),undefined);
 assert.equal(ui.find(n=>(n.className||'').includes('goal-cancel')),undefined);
 ui.panel.render({...idle,goal},'send',false);
 assert.ok(ui.find(n=>(n.className||'').includes('goal-status')),'legacy views without access keep existing behavior');
});

test('goal controls work on first render without composer render and block double clicks',async()=>{
 const ui=fixture();ui.panel.open('local|a');ui.panel.render({...idle,goal:{objective:'Work',status:'active'}});
 let release,calls=0;ui.panel.onStatus=()=>{calls++;return new Promise(resolve=>release=resolve);};
 const pending=ui.panel.setStatus('paused');await ui.panel.setStatus('paused');assert.equal(calls,1);
 assert.equal(ui.panel.busy(),true);release();await pending;assert.equal(ui.panel.busy(),false);
});
test('unknown goal request keeps its id across language change and repeated clicks',async()=>{
 const ui=fixture();ui.panel.open('local|a');ui.panel.render({...idle,goal:{objective:'Work',status:'active'}});
 const payloads=[];ui.panel.onStatus=payload=>{payloads.push(payload);throw Error('offline');};
 await ui.panel.setStatus('paused');ui.language();await ui.panel.setStatus('paused');
 assert.equal(payloads.length,2);assert.equal(payloads[0].id,payloads[1].id);assert.equal(payloads[0].uiLocale,payloads[1].uiLocale);
});
test('late goal operation failure cannot contaminate the next chat',async()=>{
 const ui=fixture();ui.panel.open('local|a');ui.panel.render({...idle,goal:{objective:'Work A',status:'active'}});
 let reject;ui.panel.onStatus=()=>new Promise((_,r)=>reject=r);
 const pending=ui.panel.setStatus('paused');ui.panel.open('local|b');ui.panel.render(idle);reject(Error('Old failure'));await pending;
 assert.doesNotMatch(ui.text(),/Old failure|Work A/);assert.equal(ui.panel.busy(),false);
});
test('editing is only available paused and preserves draft across streamed renders',async()=>{
 const ui=fixture();ui.panel.open('local|a');ui.panel.render({...idle,goal:{objective:'Work',status:'active'}});
 assert.equal(ui.find(n=>(n.className||'').includes('goal-edit')),undefined);
 const view={...idle,goal:{objective:'Work',status:'paused'}};ui.panel.render(view);
 ui.find(n=>(n.className||'').includes('goal-edit')).onclick();
 const input=ui.find(n=>n.className==='goal-editor');input.value='Revised';input.oninput();ui.panel.render(view);
 assert.equal(ui.find(n=>n.className==='goal-editor').value,'Revised');
 let payload;ui.panel.onEdit=p=>{payload=p;};await ui.panel.saveEdit();
 assert.equal(payload.objective,'Revised');assert.equal(payload.expected.status,'paused');assert.equal(ui.panel.editing,false);
});

test('native agent capabilities reuse goal controls without claiming unsupported Claude goals',()=>{
 const ui=fixture();ui.panel.open('claude|chat');ui.panel.render({...idle,capabilities:{plan:true,goal:false}},'send',false);
 assert.equal(ui.goalOption.disabled,true);assert.match(ui.goalOption.title,/原生目标/);
 ui.panel.open('zcode|chat');const view={...idle,capabilities:{plan:true,goal:true,goalEdit:false},goal:{goalId:'native',objective:'target',status:'paused'}};
 ui.panel.render(view,'send',false);assert.match(ui.text(),/恢复目标/);assert.doesNotMatch(ui.text(),/修改目标/);
 const details=ui.goalRoot.firstElementChild;ui.panel.render(view,'send',false);assert.equal(ui.goalRoot.firstElementChild,details,'unchanged polling preserves reading position');
});

test('planExecute syncs Plan indicator without mutating send workMode, and goal action flags preserve DeepSeek resume',()=>{
 const ui=fixture();ui.panel.open('agy|chat');
 ui.panel.render({...idle,collaborationMode:'default',planExecute:true,capabilities:{plan:true,goal:true}},'send',false);
 assert.equal(ui.select.value,'plan');
 assert.match(ui.hint.textContent,/计划/);
 assert.equal(ui.panel.value('send'),'default');
 ui.select.value='default';ui.select.onchange();
 ui.panel.render({...idle,collaborationMode:'default',planExecute:true,capabilities:{plan:true,goal:true}},'send',false);
 assert.equal(ui.select.value,'default');
 assert.equal(ui.panel.value('send'),'default');
 ui.select.value='plan';ui.select.onchange();
 assert.equal(ui.panel.value('send'),'plan');

 ui.panel.open('agy|explicit-plan');
 ui.panel.render({...idle,collaborationMode:'plan',planExecute:true,capabilities:{plan:true,goal:true}},'send',false);
 assert.equal(ui.select.value,'plan');
 assert.equal(ui.panel.value('send'),'plan');

 ui.panel.open('agy|goal');
 ui.panel.render({...idle,capabilities:{plan:true,goal:true,goalPause:false,goalResume:false,goalEdit:false,goalCancel:false},goal:{createdAt:1,objective:'Keep shipping',status:'active'}},'send',false);
 assert.match(ui.text(),/Keep shipping/);
 assert.equal(ui.find(n=>(n.className||'').includes('goal-actions')),undefined);
 assert.doesNotMatch(ui.text(),/关闭目标|暂停目标|恢复目标|修改目标|停止/);
 ui.panel.render({...idle,capabilities:{plan:true,goal:true,goalPause:false,goalResume:false,goalEdit:false,goalCancel:false},goal:{createdAt:1,objective:'Keep shipping',status:'paused'}},'send',false);
 assert.equal(ui.find(n=>(n.className||'').includes('goal-actions')),undefined);
 assert.doesNotMatch(ui.text(),/恢复目标/);

 ui.panel.render({...idle,capabilities:{goal:true,goalResume:true},goal:{createdAt:1,objective:'Still running',status:'active'}},'send',false);
 assert.doesNotMatch(ui.text(),/恢复目标/);
 for(const status of ['paused','blocked']){
  ui.panel.open('deepseek|'+status);
  ui.panel.render({...idle,capabilities:{plan:true,goal:true,goalPause:false,goalResume:true,goalEdit:true,goalPauseStops:true},goal:{createdAt:2,objective:'Resume DeepSeek',status}},'send',false);
  assert.ok(ui.find(n=>n.type==='button'&&n.textContent==='恢复目标'));
  assert.equal(ui.find(n=>n.type==='button'&&n.textContent==='暂停目标'),undefined);
 }
});
