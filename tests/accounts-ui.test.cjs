'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
function fixture(desktop=false){
  function node(tag){return {tag,textContent:'',value:'',hidden:false,disabled:false,scrollTop:0,children:[],attributes:{},classList:{add(){}},
    append(...children){for(const child of children){child.remove();child.parent=this;child.parentNode=this;this.children.push(child);}},insertBefore(child,before){child.remove();const index=before?this.children.indexOf(before):-1;child.parent=this;child.parentNode=this;this.children.splice(index<0?this.children.length:index,0,child);},replaceChildren(...children){for(const child of [...this.children])child.remove();this.append(...children);if(this.className==='accounts-models')this.scrollTop=0;},setAttribute(k,v){this.attributes[k]=v;},closest(){return null;},reset(){},get isConnected(){for(let parent=this;parent;parent=parent.parent)if(parent===root)return true;return false;},focus(){context.document.activeElement=this;},showModal(){this.open=true;},close(){this.open=false;this.onclose?.();},remove(){if(this.parent){this.parent.children=this.parent.children.filter(n=>n!==this);this.parent=null;this.parentNode=null;}}};}
  const root=node('div'),requests=[],prompts=[],listeners=new Map();let confirmed=true,value={accounts:[{id:'a',name:'API <script>',kind:'api',baseUrl:'https://example.test/v1',model:'model'}],activeId:null,switch:{phase:'idle'},canSwitch:true},configHidden=false,ancestorHidden=false;
  root.closest=selector=>selector==='[hidden],.client-config-hidden'&&(configHidden||ancestorHidden)?root:null;
  let request=async()=>structuredClone(value),read=async()=>structuredClone(value),readCalls=0,timers=[],now=Date.now();
  class Clock extends Date{static now(){return now;}}
  const context=vm.createContext({document:{createElement:node,body:node('body'),hidden:false,activeElement:null,addEventListener:(name,fn)=>listeners.set(name,[...(listeners.get(name)||[]),fn])},root,Date:Clock,crypto:{randomUUID:()=> '11111111-1111-4111-8111-111111111111'},
    setTimeout:(fn,ms)=>{timers.push({fn,ms});return timers.length;},clearTimeout:id=>{if(timers[id-1])timers[id-1].cancelled=true;},localStorage:{getItem(){return null;},setItem(){}},window:{confirm:message=>{prompts.push(message);return confirmed;},prompt:()=>null}});
  for(const f of ['web/shared/i18n.js','web/features/accounts/quota-display.js','web/features/accounts/account.js','web/features/accounts/api-editor.js','web/features/accounts/accounts.js'])vm.runInContext(fs.readFileSync(path.join(__dirname,'..',f),'utf8'),context);
  const Class=vm.runInContext('AccountsPanel',context),panel=new Class({root,desktop,read:force=>{readCalls++;return read(force);},request:v=>{requests.push(v);return request(v);}});
  const all=(n=root)=>[n,...n.children.flatMap(all)];
  return {panel,root,requests,prompts,all,timers,readCalls:()=>readCalls,focus:node=>context.document.activeElement=node,blur:()=>context.document.activeElement=context.document.body,active:()=>context.document.activeElement,now:()=>now,advance:ms=>now+=ms,hidden:value=>{context.document.hidden=value;for(const fn of listeners.get('visibilitychange')||[])fn();},configHidden:value=>{configHidden=value;for(const fn of listeners.get('bridge-client-config')||[])fn();},ancestorHidden:value=>{ancestorHidden=value;},fireTimer:async ms=>{const timer=timers.find(row=>!row.cancelled&&row.ms===ms);assert.ok(timer,`expected ${ms}ms timer`);timer.cancelled=true;await timer.fn();},noRandomUUID:()=>{context.crypto={getRandomValues:bytes=>require("node:crypto").randomFillSync(bytes)};},text:()=>all().map(n=>n.textContent).join('\n'),setValue:v=>value=v,value:()=>value,setRequest:v=>request=v,setRead:v=>read=v,confirm:v=>confirmed=v,
    language:()=>{vm.runInContext("BridgeI18n.setLanguage('en')",context);panel.render();}};
}
test('native login card survives an empty saved list without enrollment or switching actions',async()=>{
 const ui=fixture(),login={id:'current-login',kind:'chatgpt',name:'ChatGPT',email:'current@example.test',transient:true,details:{usage:{status:'ready',checkedAt:ui.now()/1000,limits:[],resetCredits:{availableCount:2}}}};
 ui.panel.onReset=()=>{};
 ui.setValue({...ui.value(),accounts:[],loginAccount:login,current:{status:'ready',kind:'api',name:'API · custom'}});
 await ui.panel.refresh();
 assert.match(ui.text(),/current@example.test/);assert.match(ui.text(),/已登录/);assert.match(ui.text(),/2 张可用/);
 assert.equal(ui.all().filter(n=>n.tag==='section'&&n.className==='account-bucket').length,1);
 assert.equal(ui.all().some(n=>['切换到此接入','删除','修改'].includes(n.textContent)),false);
 assert.ok(ui.all().find(n=>n.tag==='button'&&n.textContent==='使用重置卡'));
 const modelsButton=ui.all().find(n=>n.textContent==='查看可用模型');assert.equal(modelsButton.parent.className,'accounts-card-footer');
 ui.panel.accept({...ui.value(),accounts:[{...login,transient:false}],loginAccount:{...login,transient:false}});
 assert.equal(ui.all().filter(n=>n.tag==='section'&&n.className==='account-bucket').length,1);
});

test('web exposes saved account selection without enrollment or credential inputs',async()=>{
 const ui=fixture();await ui.panel.refresh();assert.equal(ui.all().some(n=>n.tag==='input'&&n.type!=='checkbox'),false);assert.match(ui.text(),/API <script>/);assert.equal(ui.all().some(n=>n.tag==='script'),false);
 ui.confirm(false);await ui.panel.choose(ui.value().accounts[0]);assert.equal(ui.requests.length,0);
 ui.confirm(true);await ui.panel.choose(ui.value().accounts[0]);assert.deepEqual(Object.keys(ui.requests[0]).sort(),['action','confirmed','id','requestId','sharedDaemonConfirmed','syncLocalCli','tasksConfirmed']);
 assert.equal(ui.requests[0].tasksConfirmed,true);assert.match(ui.prompts[0],/未在网页显示/);
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} retries the selected offline SSH host from accounts`,async()=>{
 const ui=fixture(desktop);ui.setValue({...ui.value(),sshHosts:[{host:'remote:one',label:'Offline server',state:'offline',nextRetryAt:ui.now()/1000+60}]});await ui.panel.refresh();
 assert.match(ui.text(),/SSH 连接/);assert.match(ui.text(),/下次自动重试/);
 await ui.all().find(n=>n.textContent==='重试 SSH 连接').onclick();
 assert.deepEqual({...ui.requests[0]},{action:'retrySsh',host:'remote:one'});
 ui.panel.accept({...ui.value(),sshHosts:[{host:'remote:one',label:'Offline server',state:'checking'}]});
 assert.equal(ui.all().find(n=>n.textContent==='重试 SSH 连接').disabled,true);
 ui.panel.clear();assert.equal(ui.panel.sshHosts.hidden,true);assert.equal(ui.panel.sshHosts.children.length,0);
});
test('Codex switch always requests CLI verification without an opt-in checkbox',async()=>{
 const ui=fixture();await ui.panel.refresh();
 assert.match(ui.text(),/Desktop 与 CLI 共用接入/);
 assert.equal(ui.all().some(n=>n.textContent==='同时应用到本机 CLI'),false);
 await ui.panel.choose(ui.value().accounts[0]);assert.equal(ui.requests[0].syncLocalCli,true);
 assert.equal(ui.requests[0].sharedDaemonConfirmed,true);assert.match(ui.prompts[0],/共享 CLI 服务/);
});

test('shared daemon shutdown is included in the existing account confirmation in English',async()=>{
 const ui=fixture(true);await ui.panel.refresh();ui.language();
 await ui.panel.choose(ui.value().accounts[0]);
 assert.match(ui.prompts[0],/shared CLI service/);assert.equal(ui.requests[0].sharedDaemonConfirmed,true);
});


for(const desktop of [false,true])test(`${desktop?'desktop':'web'} merges imported login and keeps other official accounts and API cards separate`,async()=>{
 const ui=fixture(desktop),usage={status:'ready',checkedAt:ui.now()/1000,limits:[{name:'Codex',windows:[{remainingPercent:75,windowDurationMins:300}]}],resetCredits:{availableCount:2}};
 const login={id:'one',kind:'chatgpt',name:'My login',email:'same@example.test',accountKey:'a'.repeat(64),details:{usage}};
 const other={id:'two',kind:'chatgpt',name:'Other workspace',email:login.email,details:{usage}};
 const api={id:'api',kind:'api',name:'Current API',baseUrl:'https://fixture.test/v1',model:'routed'};
 ui.panel.onReset=()=>{};
 ui.panel.accept({...ui.value(),accounts:[other,api,login],loginAccount:login,activeId:api.id,current:{kind:'api',id:api.id,status:'ready',name:api.name}});
 const cards=ui.panel.rows.children.filter(n=>n.className==='account-bucket');
 assert.equal(cards.length,3);assert.equal(ui.all(cards[0]).find(n=>n.tag==='h3').textContent,login.name);
 assert.equal(ui.all().filter(n=>n.textContent==='已登录').length,1);
 assert.equal(ui.all().filter(n=>n.textContent==='当前接入').length,1);
 assert.equal(ui.all().filter(n=>n.className?.includes('quota-pie-ring')).length,2);
 assert.equal(ui.all().filter(n=>n.tag==='button'&&n.textContent==='使用重置卡').length,2);
 const transient={...login,id:'current-login',transient:true};
 ui.panel.accept({...ui.value(),accounts:[],activeId:null,loginAccount:transient});
 assert.equal(ui.panel.rows.children.filter(n=>n.className==='account-bucket').length,1);
 assert.equal(ui.all().some(n=>['切换到此接入','当前接入'].includes(n.textContent)),false);
});
test('passwordless web disables switching and explains the desktop alternative',async()=>{
 const ui=fixture();ui.setValue({...ui.value(),canSwitch:false});await ui.panel.refresh();
 assert.equal(ui.all().find(n=>n.textContent==='切换到此接入').disabled,true);assert.match(ui.text(),/免密访问不能切换/);
});
for(const desktop of [false,true])test(`${desktop?'desktop':'web'} explicitly initializes the shared native connection`,async()=>{
 const ui=fixture(desktop);ui.setValue({...ui.value(),desktopRuntime:{supported:true,configured:false}});await ui.panel.refresh();
 assert.equal(ui.panel.desktopRuntime.hidden,false);assert.equal(ui.panel.initializeRuntime.disabled,false);
 ui.confirm(false);await ui.panel.initializeRuntime.onclick();assert.equal(ui.requests.length,0);
 ui.confirm(true);await ui.panel.initializeRuntime.onclick();assert.deepEqual({...ui.requests[0]},{action:'initializeDesktopRuntime',requestId:'11111111-1111-4111-8111-111111111111',confirmed:true,tasksConfirmed:true});
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,configured:true},switch:{phase:'verifying',operation:'desktopRuntime'}});
 assert.equal(ui.panel.initializeRuntime.disabled,true);assert.match(ui.panel.status.textContent,/核验原生连接/);
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,configured:true},switch:{phase:'failed',operation:'desktopRuntime',error:'test failure'}});
 assert.equal(ui.panel.initializeRuntime.disabled,false);assert.equal(ui.panel.initializeRuntime.textContent,'重新准备连接');assert.match(ui.panel.status.textContent,/原生连接初始化未完成/);
 ui.panel.accept({...ui.value(),scope:'profile'});assert.equal(ui.panel.desktopRuntime.hidden,true);
 ui.panel.clear();assert.equal(ui.panel.desktopRuntime.hidden,true);
});
test('native initialization remains unavailable for passwordless remote access',async()=>{
 const ui=fixture();ui.panel.accept({...ui.value(),canSwitch:false,canManageDesktop:false,desktopRuntime:{supported:true,configured:false}});assert.equal(ui.panel.initializeRuntime.disabled,true);
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:false}});assert.equal(ui.panel.desktopRuntime.hidden,true);
});
for(const desktop of [false,true])test(`${desktop?'desktop':'web'} releases takeover with confirmation and exposes explicit re-enable`,async()=>{
 const ui=fixture(desktop);ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,configured:true,releaseSupported:true}});
 assert.equal(ui.panel.releaseRuntime.hidden,false);
 ui.confirm(false);await ui.panel.releaseRuntime.onclick();assert.equal(ui.requests.length,0);
 ui.confirm(true);await ui.panel.releaseRuntime.onclick();assert.deepEqual({...ui.requests[0]},{action:'releaseDesktopRuntime',confirmed:true});
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,configured:true,releaseSupported:true,disabled:true,launchRegistration:{state:'ready'}}});
 assert.equal(ui.panel.releaseRuntime.hidden,true);assert.equal(ui.panel.initializeRuntime.textContent,'重新启用原生连接');
 assert.match(ui.panel.runtimeStatus.textContent,/不会自动重新准备/);
 assert.equal(ui.panel.runtimeRegistration.hidden,true);assert.equal(ui.panel.runtimeRegistration.textContent,'');
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,configured:true,disabled:true,liveRestore:true}});
 ui.confirm(false);await ui.panel.initializeRuntime.onclick();
 assert.match(ui.prompts.at(-1),/优先恢复当前连接.*空闲/);
 assert.equal(ui.requests.length,1);
});
for(const desktop of [false,true])test(`${desktop?'desktop':'web'} switches only the selected SSH host and restores a rejected change`,async()=>{
 const ui=fixture(desktop),host={label:'Server',host:'one',identity:'same',state:'offline',enabled:true};
 ui.setValue({...ui.value(),sshHosts:[host]});await ui.panel.refresh();
 const toggle=()=>ui.all().find(node=>node.attributes.role==='switch'&&node.className==='account-ssh-toggle');
 assert.equal(toggle().checked,true);
 ui.setRequest(async()=>{throw new Error('rejected');});
 toggle().checked=false;await toggle().onchange();
 assert.equal(toggle().checked,true);
 ui.setRequest(async()=>({...ui.value(),sshHosts:[{...host,state:'disabled',enabled:false}]}));
 toggle().checked=false;await toggle().onchange();
 assert.deepEqual({...ui.requests[1]},{action:'setSshEnabled',host:'one',identity:'same',enabled:false});
 assert.equal(toggle().checked,false);
 assert.equal(ui.all().some(n=>n.textContent==='重试 SSH 连接'),false);
 if(!desktop){
   ui.panel.accept({...ui.value(),canManageDesktop:false});
   ui.setRequest(async()=>({...ui.value(),canManageDesktop:true}));
   await ui.panel.perform({action:'retrySsh',host:'one'});
   assert.equal(toggle().disabled,true);
 }
});
test('desktop recovery only appears for an interrupted default account switch',()=>{
 const ui=fixture(true);ui.panel.accept(ui.value());assert.equal(ui.panel.recover.hidden,true);
 const interrupted={...ui.value(),switch:{phase:'interrupted'}};
 ui.panel.accept(interrupted);assert.equal(ui.panel.recover.hidden,false);assert.equal(ui.panel.recover.disabled,false);
 ui.panel.accept({...interrupted,scope:'profile'});assert.equal(ui.panel.recover.hidden,true);
 ui.panel.accept({...interrupted,management:{external:true}});assert.equal(ui.panel.recover.hidden,true);
});
test('automatic native preparation stays passive and offers unknown-task recovery',()=>{
 const ui=fixture();ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,preparation:{state:'checking'}}});
 assert.match(ui.panel.runtimeStatus.textContent,/自动检查/);assert.equal(ui.requests.length,0);
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,preparation:{state:'waiting',taskStateUnavailable:true}}});
 assert.match(ui.panel.runtimeStatus.textContent,/空闲后自动准备/);assert.equal(ui.panel.forceInitializeRuntime.hidden,false);
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,configured:true,preparation:{state:'waiting',taskStateUnavailable:true,launcherMissing:true,reason:'检查任务'}}});
 assert.match(ui.panel.runtimeStatus.textContent,/未加载接入组件.*检查任务/);
 assert.doesNotMatch(ui.panel.runtimeStatus.textContent,/现有聊天可继续使用/);assert.equal(ui.panel.forceInitializeRuntime.hidden,false);
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,configured:true,preparation:{state:'ready'}}});
 assert.match(ui.panel.runtimeStatus.textContent,/准备好/);assert.equal(ui.panel.forceInitializeRuntime.hidden,true);
 assert.equal(ui.panel.initializeRuntime.hidden,true);assert.equal(ui.panel.initializeRuntime.disabled,true);
 assert.equal(ui.panel.releaseRuntime.disabled,false);
 assert.equal(ui.requests.length,0);
 ui.language();assert.equal(ui.panel.runtimeStatus.textContent,'Native side chat is ready');
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,preparation:{state:'ready'}},
   switch:{operation:'desktopRuntime',phase:'failed',taskStateUnavailable:true}});
 assert.equal(ui.panel.forceInitializeRuntime.hidden,true);
 assert.equal(ui.panel.forceInitializeRuntime.disabled,true);
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true}});
 assert.match(ui.panel.runtimeStatus.textContent,/gateway sets up native side chat/);
 assert.equal(ui.panel.initializeRuntime.textContent,'Set up connection again');
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} separates current connection from persistent launch registration`,()=>{
 const ui=fixture(desktop),base={...ui.value(),desktopRuntime:{supported:true,configured:true,preparation:{state:'ready'},launchRegistration:{state:'failed',error:'fixture registration conflict'}},switch:{operation:'desktopRuntime',phase:'complete'}};
 ui.panel.accept(base);
 assert.match(ui.panel.runtimeStatus.textContent,/准备好/);
 assert.match(ui.panel.runtimeRegistration.textContent,/当前连接可用.*自动接入尚未就绪/);
 assert.match(ui.panel.runtimeRegistration.textContent,/fixture registration conflict/);
 assert.equal(ui.panel.initializeRuntime.textContent,'修复自动接入');assert.equal(ui.panel.initializeRuntime.disabled,false);
 assert.equal(ui.panel.runtimeRegistration.hidden,false);
 ui.language();assert.match(ui.panel.runtimeRegistration.textContent,/current connection works.*not ready/);
 ui.panel.accept({...base,desktopRuntime:{...base.desktopRuntime,preparation:{state:'waiting',taskStateUnavailable:true},launchRegistration:{state:'ready'}}});
 assert.match(ui.panel.runtimeRegistration.textContent,/next time Codex starts/);
 assert.equal(ui.panel.forceInitializeRuntime.hidden,false);
 ui.panel.accept({...base,desktopRuntime:{...base.desktopRuntime,launchRegistration:{state:'unchecked',lastError:'previous failure'}}});
 assert.match(ui.panel.runtimeRegistration.textContent,/previous failure/);
 assert.equal(ui.requests.length,0);
});

test('old runtime registration errors remain visible without the new status object',()=>{
 const ui=fixture();ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,preparation:{state:'ready',ordinaryLaunch:false,ordinaryLaunchError:'legacy registration failure'}}});
 assert.equal(ui.panel.runtimeRegistration.hidden,false);assert.match(ui.panel.runtimeRegistration.textContent,/legacy registration failure/);
 ui.panel.accept({...ui.value(),desktopRuntime:{supported:true,preparation:{state:'ready'}}});
 assert.equal(ui.panel.runtimeRegistration.hidden,true);
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} distinguishes registration from this Codex process loading`,()=>{
 const ui=fixture(desktop),base={...ui.value(),desktopRuntime:{supported:true,configured:true,preparation:{state:'waiting'},launchRegistration:{state:'ready'},currentLaunch:{state:'not-loaded'}}};
 ui.panel.accept(base);
 assert.match(ui.panel.runtimeRegistration.textContent,/组件尚未加载/);
 ui.panel.accept({...base,desktopRuntime:{...base.desktopRuntime,currentLaunch:{state:'loaded'}}});
 assert.match(ui.panel.runtimeRegistration.textContent,/本次 Codex 已加载/);
 assert.doesNotMatch(ui.panel.runtimeRegistration.textContent,/尚未加载/);
 ui.language();assert.match(ui.panel.runtimeRegistration.textContent,/process has loaded/);
 ui.panel.accept({...base,desktopRuntime:{...base.desktopRuntime,disabled:true,currentLaunch:{state:'loaded'}}});
 assert.equal(ui.panel.runtimeRegistration.hidden,true);
 assert.equal(ui.panel.runtimeRegistration.textContent,'');
 assert.equal(ui.requests.length,0);
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} offers a confirmed retry only for unavailable native task state`,async()=>{
 const ui=fixture(desktop),state={...ui.value(),desktopRuntime:{supported:true},switch:{phase:'failed',operation:'desktopRuntime',taskStateUnavailable:true}};
 ui.panel.accept(state);assert.equal(ui.panel.forceInitializeRuntime.hidden,false);assert.equal(ui.panel.forceInitializeRuntime.disabled,false);
 ui.confirm(false);await ui.panel.forceInitializeRuntime.onclick();assert.equal(ui.requests.length,0);
 ui.confirm(true);await ui.panel.forceInitializeRuntime.onclick();assert.equal(ui.requests[0].acknowledgeUnavailable,true);assert.match(ui.prompts[0],/正常重启.*可能中断/);
 ui.panel.accept({...state,switch:{phase:'failed',operation:'desktopRuntime',error:'known busy'}});assert.equal(ui.panel.forceInitializeRuntime.hidden,true);
 ui.panel.accept({...state,switch:{...state.switch,phase:'verifying'}});assert.equal(ui.panel.forceInitializeRuntime.hidden,true);
 if(!desktop){ui.panel.accept({...state,canManageDesktop:false});assert.equal(ui.panel.forceInitializeRuntime.disabled,true);}
 ui.panel.accept({...state,canSwitch:false,canManageDesktop:true,management:{external:true}});assert.equal(ui.panel.forceInitializeRuntime.disabled,false);
});

test('external Magpie management disables configuration replacement on both surfaces',async()=>{
 for(const desktop of [false,true]){
  const ui=fixture(desktop);ui.setValue({...ui.value(),management:{mode:'auto',external:true,reason:'由 Magpie 管理'}});await ui.panel.refresh();
  assert.equal(ui.all().find(n=>n.textContent==='切换到此接入').disabled,true);assert.match(ui.text(),/由 Magpie 管理/);
  if(desktop){assert.equal(ui.panel.recover.disabled,true);assert.equal(ui.panel.managementMode.value,'auto');}
 }
});
test('Tauri readonly account snapshots disable writes while retaining supported details reads',async()=>{
 const ui=fixture(true),saved={id:'codex-readonly-'+'a'.repeat(64),kind:'external',name:'API · Magpie',profile:'magpie',provider:'magpie',model:'routed',readOnly:true};
 const row={...saved,details:{models:{status:'ready',models:[{id:'routed'}]}}};
 ui.setValue({...ui.value(),readOnlySnapshot:true,readOnlyDetails:['models'],canSwitch:false,canManageDesktop:false,management:{mode:'auto',external:false},accounts:[row],activeId:row.id,current:{status:'ready',kind:'external',id:row.id,provider:'magpie'},managementRevision:row.id});
 await ui.panel.refresh();
 assert.equal(ui.panel.managementMode.disabled,true);
 for(const label of ['当前接入','修改','重命名','删除','扫描配置','保存配置','继续']){const button=ui.all().find(node=>node.textContent===label);if(button)assert.equal(button.disabled,true,label+' should be disabled');}
 assert.equal(ui.panel.scanSource.input.disabled,true);assert.equal(ui.panel.name.input.disabled,true);
 assert.equal(ui.all().find(node=>node.textContent==='查看可用模型').disabled,false);
 assert.equal(await ui.panel.perform({action:'management',mode:'external'}),false);
 assert.equal(await ui.panel.perform({action:'switch',id:saved.id}),false);
 assert.equal(await ui.panel.perform({action:'delete',id:saved.id}),false);
 assert.equal(ui.requests.length,0);
 assert.equal(await ui.panel.perform({action:'details',id:row.id,section:'models'}),true);
 assert.deepEqual(ui.requests,[{action:'details',id:row.id,section:'models'}]);
 assert.equal(ui.panel.supportsDetails('usage',row.id),false);
 assert.equal(ui.panel.supportsDetails('models','codex-readonly-'+'b'.repeat(64)),false);
 assert.equal(ui.panel.supportsDetails('models',undefined),false);
});
test('Tauri runtime release is separate from readonly account writes and unavailable initialization',async()=>{
 const data={readOnlySnapshot:true,accounts:[],current:{status:'unknown'},canManageDesktop:false,
   desktopRuntime:{supported:true,localDesktop:true,canManage:true,configured:true,disabled:false,
     initializationSupported:false,releaseSupported:true,statusText:'本次 Codex 已加载原生连接组件。',preparation:{state:'ready'}}};
 const ui=fixture(true);ui.setValue(data);await ui.panel.refresh();
 assert.equal(ui.panel.desktopRuntime.hidden,false);
 assert.equal(ui.panel.runtimeStatus.textContent,data.desktopRuntime.statusText);
 assert.equal(ui.panel.initializeRuntime.hidden,true);assert.equal(ui.panel.forceInitializeRuntime.hidden,true);
 assert.equal(ui.panel.releaseRuntime.hidden,false);assert.equal(ui.panel.releaseRuntime.disabled,false);
 assert.equal(await ui.panel.perform({action:'initializeDesktopRuntime',confirmed:true,tasksConfirmed:true,requestId:'11111111-1111-4111-8111-111111111111'}),false);
 assert.equal(await ui.panel.perform({action:'management',mode:'external'}),false);
 assert.equal(await ui.panel.perform({action:'releaseDesktopRuntime',confirmed:true,home:'C:/other'}),false);
 assert.equal(await ui.panel.perform({action:'releaseDesktopRuntime',confirmed:false}),false);
 assert.equal(ui.requests.length,0);
 assert.equal(await ui.panel.perform({action:'releaseDesktopRuntime',confirmed:true}),true);
 assert.deepEqual(ui.requests,[{action:'releaseDesktopRuntime',confirmed:true}]);
 for(const override of [{scope:'profile'},{desktopRuntime:{...data.desktopRuntime,canManage:false}},
   {desktopRuntime:{...data.desktopRuntime,disabled:true}},{desktopRuntime:{...data.desktopRuntime,localDesktop:false}}]){
   ui.setValue({...data,...override});await ui.panel.refresh();
   assert.equal(await ui.panel.perform({action:'releaseDesktopRuntime',confirmed:true}),false);
 }
 const web=fixture();web.setValue(data);await web.panel.refresh();
 assert.equal(web.panel.releaseRuntime.disabled,true);
 assert.equal(await web.panel.perform({action:'releaseDesktopRuntime',confirmed:true}),false);
});
test('Tauri cold initialization uses the existing confirmation without granting account or remote writes',async()=>{
 const data={readOnlySnapshot:true,accounts:[],current:{status:'unknown'},canManageDesktop:false,
   desktopRuntime:{supported:true,localDesktop:true,canManage:true,configured:false,
     initializationSupported:true,releaseSupported:false,preparation:{state:'idle'}}};
 const ui=fixture(true);ui.setValue(data);await ui.panel.refresh();
 assert.equal(ui.panel.initializeRuntime.hidden,false);assert.equal(ui.panel.initializeRuntime.disabled,false);
 const initialize={action:'initializeDesktopRuntime',requestId:'11111111-1111-4111-8111-111111111111',confirmed:true,tasksConfirmed:true};
 for(const override of [{home:'C:/other'},{entry:'remote'},{application:'C:/Codex.exe'},
   {expectedRevision:'foreign'},{acknowledgeUnavailable:true},{confirmed:false},{tasksConfirmed:false},
   {requestId:'00000000-0000-0000-0000-000000000000'},{requestId:'11111111-1111-4111-8111-11111111111A'}]){
   assert.equal(await ui.panel.perform({...initialize,...override}),false);
 }
 assert.equal(await ui.panel.perform({action:'management',mode:'external'}),false);
 assert.equal(ui.requests.length,0);
 ui.confirm(true);await ui.panel.initializeRuntime.onclick();
 assert.equal(ui.requests.length,1);assert.equal(ui.requests[0].action,initialize.action);
 assert.equal(ui.requests[0].confirmed,true);assert.equal(ui.requests[0].tasksConfirmed,true);
 assert.match(ui.requests[0].requestId,/^[0-9a-f-]{36}$/);
 for(const override of [{scope:'profile'}, {desktopRuntime:{...data.desktopRuntime,localDesktop:false}},
   {desktopRuntime:{...data.desktopRuntime,canManage:false}},{desktopRuntime:{...data.desktopRuntime,initializationSupported:false}}]){
   ui.setValue({...data,...override});await ui.panel.refresh();assert.equal(await ui.panel.perform(initialize),false);
 }
 const web=fixture();web.setValue(data);await web.panel.refresh();
 assert.equal(web.panel.initializeRuntime.disabled,true);assert.equal(await web.panel.perform(initialize),false);
});
test('Tauri initialization review binds both identifiers and cancellation only revokes the review',async()=>{
 const requestId='11111111-1111-4111-8111-111111111111',token='22222222-2222-4222-8222-222222222222';
 const data={readOnlySnapshot:true,accounts:[],current:{status:'unknown'},canManageDesktop:false,
   desktopRuntime:{supported:true,localDesktop:true,canManage:true,configured:false,initializationSupported:true,
     preparation:{state:'waiting',taskStateUnavailable:true},
     initializationConfirmation:{requestId,token,reason:'当前 App 全部任务无法核验，请检查并保存工作。'}}};
 const ui=fixture(true);ui.setValue(data);await ui.panel.refresh();
 assert.equal(ui.panel.forceInitializeRuntime.hidden,false);assert.equal(ui.panel.forceInitializeRuntime.disabled,false);
 const confirm={action:'initializeDesktopRuntime',requestId,confirmed:true,tasksConfirmed:true,acknowledgeUnavailable:true,quitConfirmation:token};
 for(const change of [{quitConfirmation:requestId},{requestId:token},{acknowledgeUnavailable:false},{home:'C:/other'},{endpoint:'foreign'}]){
   assert.equal(await ui.panel.perform({...confirm,...change}),false);
 }
 ui.confirm(false);await ui.panel.forceInitializeRuntime.onclick();
 assert.deepEqual(ui.requests.map(value=>({...value})),[{action:'cancelDesktopRuntimeInitialization',requestId,quitConfirmation:token}]);
 ui.requests.length=0;
 ui.confirm(true);await ui.panel.forceInitializeRuntime.onclick();assert.deepEqual(ui.requests.map(value=>({...value})),[confirm]);
 assert.match(ui.prompts.at(-1),/全部任务无法核验/);
 const web=fixture(false);web.setValue(data);await web.panel.refresh();assert.equal(await web.panel.perform(confirm),false);
 ui.setValue({...data,desktopRuntime:{...data.desktopRuntime,initializationConfirmation:null}});await ui.panel.refresh();
 assert.equal(ui.panel.forceInitializeRuntime.hidden,true);assert.equal(await ui.panel.perform(confirm),false);
});
test('Windows native account selection uses a current desktop ticket and rejects unreviewed legacy rows and web writes',async()=>{
 const legacy={id:'a'.repeat(32),name:'Legacy',kind:'api',readOnly:true};
 const api={id:'b'.repeat(32),name:'Private API',kind:'api',apiArchive:true,readOnly:false,model:'test'};
 const original={id:'c'.repeat(32),name:'Native',kind:'native',nativeAccount:true,readOnly:true};
 const ticket='22222222-2222-4222-8222-222222222222',revision='1'.repeat(64);
 const data={nativeCodexFiles:true,nativeRequestId:ticket,apiArchiveRevision:revision,readOnlySnapshot:true,
   canSwitch:false,current:{status:'unknown'},accounts:[legacy,api],activeId:null};
 const ui=fixture(true);
 ui.setValue(data);
 await ui.panel.refresh();
 const button=row=>ui.all(ui.panel.rows.children.find(card=>card.accountRowId===row.id)).find(n=>n.textContent==='切换到此接入');
 assert.equal(button(legacy).disabled,true);
 assert.equal(button(api).disabled,false);
 assert.equal(await ui.panel.perform({action:'switch',id:legacy.id}),false);
 ui.confirm(false);
 await button(api).onclick();
 assert.equal(ui.requests.length,0);
 ui.confirm(true);
 const active={...data,accounts:[legacy,api,original],activeId:api.id,nativeRequestId:'33333333-3333-4333-8333-333333333333'};
 ui.setRequest(async()=>active);
 await button(api).onclick();
 assert.deepEqual(structuredClone(ui.requests[0]),{action:'switch',id:api.id,requestId:ticket,expectedRevision:revision,
   confirmed:true,tasksConfirmed:true,syncLocalCli:true,sharedDaemonConfirmed:true});
 assert.match((ui.panel.currentLabel||ui.panel.current).textContent,/Private API/);
 assert.equal(button(original).disabled,false);
 assert.equal(await ui.panel.perform({action:'switch',id:api.id}),false);
 ui.panel.accept({...active,scope:'profile',switch:{phase:'interrupted',operation:'codexFiles'}});
 assert.equal(button(original).disabled,true);
 assert.ok(ui.panel.recover.isConnected&&!ui.panel.recover.hidden&&!ui.panel.recover.disabled);
 await ui.panel.recover.onclick();
 assert.deepEqual(structuredClone(ui.requests[1]),{action:'recover',confirmed:true,tasksConfirmed:true,requestId:active.nativeRequestId,expectedRevision:revision});
 ui.panel.accept({apiArchiveOnly:true,accounts:[api],apiArchiveRevision:'2'.repeat(64)});
 assert.equal(button(original).disabled,true);
 ui.panel.accept({...data,nativeSwitchBlocker:'Busy'});
 assert.equal(button(api).disabled,true);
 const web=fixture();
 web.panel.accept(data);
 assert.equal(await web.panel.perform({action:'switch',id:api.id}),false);
 assert.equal(web.requests.length,0);
});
test('only the desktop ticket can enable a reviewed saved login or API and neither becomes editable',async()=>{
 const ui=fixture(true),web=fixture();
 const accounts=['chatgpt','api'].map((kind,index)=>({id:String(index+1).repeat(32),kind,name:'Saved '+kind,
   saved:true,readOnly:true,savedSelectable:true,credentialState:'verified'}));
 const state={accounts,activeId:null,current:{status:'unknown'},readOnlySnapshot:true,nativeCodexFiles:true,
   nativeRequestId:'33333333-3333-4333-8333-333333333333',apiArchiveRevision:'1'.repeat(64)};
 ui.setValue(state);
 await ui.panel.refresh();
 const button=(row,label)=>ui.all(ui.panel.rows.children.find(card=>card.accountRowId===row.id)).find(n=>n.textContent===label);
 for(const row of accounts){
   assert.equal(button(row,'切换到此接入').disabled,false);
   assert.equal(button(row,'重命名').disabled,true);
   assert.equal(button(row,'删除').disabled,true);
   assert.equal(ui.panel.canSelectNative({...row,credentialState:'unavailable'}),false);
   assert.equal(await ui.panel.perform({action:'delete',id:row.id}),false);
 }
 ui.confirm(false);
 await button(accounts[0],'切换到此接入').onclick();
 assert.equal(ui.requests.length,0);
 ui.confirm(true);
 await button(accounts[1],'切换到此接入').onclick();
 assert.deepEqual({...ui.requests[0]},{action:'switch',id:accounts[1].id,requestId:state.nativeRequestId,
   expectedRevision:state.apiArchiveRevision,confirmed:true,tasksConfirmed:true,syncLocalCli:true,sharedDaemonConfirmed:true});
 for(const invalid of [{scope:'profile'},{management:{external:true}},{nativeRequestId:null},{nativeSwitchBlocker:'Busy'}]){
   ui.panel.accept({...state,...invalid});
   assert.equal(ui.panel.canSelectNative(accounts[0]),false);
 }
 web.panel.accept(state);
 assert.equal(await web.panel.perform({action:'switch',id:accounts[0].id}),false);
 assert.equal(web.requests.length,0);
});
test('same-route API changes require the original shared daemon shutdown confirmation',async()=>{
 const ui=fixture(true);
 const api={id:'a'.repeat(32),name:'Current',kind:'api',apiArchive:true,readOnly:false,nativeSelected:true};
 const other={...api,id:'b'.repeat(32),name:'Other',nativeSelected:false};
 const target={...other,id:'c'.repeat(32),name:'Same route',nativeDrainTarget:true};
 const data={nativeCodexFiles:true,nativeLiveApi:true,nativeRequestId:'44444444-4444-4444-8444-444444444444',
   apiArchiveRevision:'1'.repeat(64),readOnlySnapshot:true,canSwitch:false,current:{status:'ready',kind:'external'},accounts:[api,other,target]};
 ui.setValue(data);
 await ui.panel.refresh();
 assert.match((ui.panel.currentLabel||ui.panel.current).textContent,/Current/);
 assert.equal(ui.panel.canSelectNative(api),false);
 assert.equal(ui.panel.canSelectNative(other),false);
 assert.equal(ui.panel.canSelectNative({...target,nativeDrainTarget:false,nativeLiveTarget:true}),false);
 assert.equal(ui.panel.canSelectNative(target),true);
 ui.confirm(false);
 await ui.panel.choose(target);
 assert.equal(ui.requests.length,0);
 ui.confirm(true);
 await ui.panel.choose(target);
 assert.equal(ui.requests.length,1);
 assert.equal(ui.requests[0].id,target.id);
 assert.equal(ui.requests[0].sharedDaemonConfirmed,true);
 assert.equal(ui.requests[0].requestId,data.nativeRequestId);
 assert.match(ui.prompts[0],/正常退出.*共享 CLI 服务.*断开/);
 assert.equal(ui.requests[0].drainConfirmed,true);
});
test('changing the route requires the original desktop prompt to disclose and confirm shared CLI shutdown',async()=>{
 const ui=fixture(true);
 const row={id:'a'.repeat(32),name:'Saved official',kind:'chatgpt',savedSelectable:true,readOnly:true,credentialState:'verified',nativeDrainTarget:true};
 const data={nativeCodexFiles:true,nativeLiveApi:true,nativeRequestId:'44444444-4444-4444-8444-444444444444',
   apiArchiveRevision:'1'.repeat(64),readOnlySnapshot:true,canSwitch:false,current:{status:'ready',kind:'external'},accounts:[row]};
 ui.setValue(data);
 await ui.panel.refresh();
 assert.equal(ui.panel.canSelectNative(row),true);
 assert.equal(ui.panel.canSelectNative({...row,nativeSelected:true}),false);
 assert.equal(ui.panel.canSelectNative({...row,credentialState:'unavailable'}),false);
 ui.confirm(false);
 await ui.panel.choose(row);
 assert.equal(ui.requests.length,0);
 assert.match(ui.prompts[0],/正常退出.*共享 CLI 服务.*断开/);
 ui.confirm(true);
 await ui.panel.choose(row);
 assert.equal(ui.requests.length,1);
 assert.equal(ui.requests[0].drainConfirmed,true);
 assert.equal(ui.requests[0].requestId,data.nativeRequestId);
 const web=fixture(false);
 web.panel.accept(data);
 assert.equal(web.panel.canSelectNative(row),false);
 await web.panel.choose(row);
 assert.equal(web.requests.length,0);
});
test('Tauri private API archive allows offline CRUD and explicit model checks without enabling switch or legacy edits',async()=>{
 const rev0='0'.repeat(64),rev1='1'.repeat(64),rev2='2'.repeat(64),rev3='3'.repeat(64);
 const legacy={id:'a'.repeat(32),kind:'api',name:'Legacy API',model:'legacy-m',saved:true,readOnly:true,credentialState:'verified'};
 const archiveId='b'.repeat(32);
 const ui=fixture(true);
 ui.setValue({
  readOnlySnapshot:true,readOnlyDetails:[],apiArchiveRevision:rev0,
  current:{status:'unknown'},activeId:null,loginAccount:null,
  canSwitch:false,canManageDesktop:false,managementRevision:null,
  accounts:[legacy]
 });
 await ui.panel.refresh();
 assert.match((ui.panel.currentLabel||ui.panel.current).textContent,/暂未识别/);
 // Form is enabled for API archive while ChatGPT login option and legacy controls stay disabled.
 assert.equal(ui.panel.kind.value,'api');
 assert.equal(ui.panel.kind.disabled,true);
 assert.equal(ui.panel.name.input.disabled,false);
 assert.equal(ui.panel.url.input.disabled,false);
 assert.equal(ui.panel.key.input.disabled,false);
 assert.equal(ui.panel.model.input.disabled,false);
 assert.equal(ui.panel.modelsButton.disabled,false);
 assert.equal(ui.panel.submit.disabled,false);
 assert.equal(ui.panel.scanButton.disabled,true);
 assert.equal(ui.panel.managementMode.disabled,true);
 const legacyCard=ui.panel.rows.children[0];
 for(const label of ['切换到此接入','修改','重命名','删除','查看可用模型']){
  const btn=ui.all(legacyCard).find(node=>node.textContent===label);
  assert.ok(btn,label);assert.equal(btn.disabled,true,label+' on legacy row must stay disabled');
 }
 assert.equal(await ui.panel.perform({action:'delete',id:legacy.id}),false);
 assert.equal(ui.requests.length,0);

 // Draft model discovery binds expectedRevision and scrubs apiKey after settling.
 ui.panel.name.input.value='Private API';
 ui.panel.url.input.value='https://api.example.test/v1';
 ui.panel.key.input.value='draft-secret';
 ui.setRequest(async()=>({models:['route/m1','route/m2']}));
 await ui.panel.modelsButton.onclick();
 assert.deepEqual({...ui.requests[0]},{action:'models',baseUrl:'https://api.example.test/v1',apiKey:'',expectedRevision:rev0});
 assert.equal(ui.panel.model.input.value,'route/m1');

 // Save new API archive row via original form and merge apiArchiveOnly response without losing legacy row.
 const savedRow={id:archiveId,name:'Private API',kind:'api',baseUrl:'https://api.example.test/v1',model:'route/m1',apiArchive:true,saved:true,readOnly:false};
 ui.setRequest(async()=>({apiArchiveOnly:true,apiArchiveRevision:rev1,accounts:[savedRow]}));
 await ui.panel.form.onsubmit({preventDefault(){}});
 assert.deepEqual({...ui.requests[1]},{
  action:'addApi',name:'Private API',baseUrl:'https://api.example.test/v1',
  apiKey:'',model:'route/m1',expectedRevision:rev0
 });
 assert.equal(ui.panel.value.accounts.length,2);
 assert.equal(ui.panel.value.apiArchiveRevision,rev1);

 const archiveCard=ui.panel.rows.children[1];
 assert.equal(ui.all(archiveCard).find(n=>n.textContent==='切换到此接入').disabled,true);
 assert.equal(ui.all(archiveCard).find(n=>n.textContent==='修改').disabled,false);
 assert.equal(ui.all(archiveCard).find(n=>n.textContent==='重命名').disabled,false);
 assert.equal(ui.all(archiveCard).find(n=>n.textContent==='删除').disabled,false);
 assert.equal(ui.all(archiveCard).find(n=>n.textContent==='查看可用模型').disabled,false);

 // Explicit model details query on archive row binds expectedRevision and preserves legacy row.
 ui.setRequest(async()=>({
  apiArchiveOnly:true,apiArchiveRevision:rev1,
  accounts:[{...savedRow,details:{models:{status:'ready',models:[{id:'route/m1',name:'Route M1'}],cache:{updatedAt:1000}}}}]
 }));
 await ui.all(archiveCard).find(n=>n.textContent==='查看可用模型').onclick();
 assert.deepEqual({...ui.requests[2]},{action:'details',id:archiveId,section:'models',expectedRevision:rev1});
 assert.match(ui.text(),/Route M1 · route\/m1/);

 // Rename and delete bind advancing expectedRevision; stale draft model replies are ignored when revision changes.
 ui.all(archiveCard).find(n=>n.textContent==='修改').onclick();
 assert.equal(ui.panel.editId,archiveId);
 let finishStaleModels;
 ui.setRequest(()=>new Promise(r=>finishStaleModels=r));
 const staleDraft=ui.panel.modelsButton.onclick();
 ui.panel.accept({apiArchiveOnly:true,apiArchiveRevision:rev2,accounts:[{...savedRow,name:'Updated externally'}]});
 finishStaleModels({models:['stale-model']});
 await staleDraft;
 assert.equal(ui.panel.modelOptions.hidden,true);

 ui.all(ui.panel.rows.children[1]).find(n=>n.textContent==='重命名').onclick();
 ui.panel.renameName.input.value='Renamed Private API';
 ui.setRequest(async()=>({apiArchiveOnly:true,apiArchiveRevision:rev3,accounts:[{...savedRow,name:'Renamed Private API'}]}));
 await ui.panel.renameForm.onsubmit({preventDefault(){}});
 assert.deepEqual({...ui.requests.at(-1)},{action:'rename',id:archiveId,name:'Renamed Private API',expectedRevision:rev2});

 ui.setRequest(async()=>({apiArchiveOnly:true,apiArchiveRevision:'4'.repeat(64),accounts:[]}));
 await ui.all(ui.panel.rows.children[1]).find(n=>n.textContent==='删除').onclick();
 assert.deepEqual({...ui.requests.at(-1)},{action:'delete',id:archiveId,expectedRevision:rev3});
 assert.equal(ui.panel.value.accounts.length,1);
 assert.equal(ui.panel.value.accounts[0].id,legacy.id);
});
test('Gateway readonly account snapshots do not request unavailable quota or model details',async()=>{
 const ui=fixture(true),saved={id:'current',kind:'chatgpt',name:'ChatGPT',email:'person@example.test'};
 ui.setValue({...ui.value(),readOnlySnapshot:true,readOnlyDetails:['models','usage'],canSwitch:false,canManageDesktop:false,accounts:[saved],loginAccount:{...saved,accountKey:'c'.repeat(64),details:{}},activeId:saved.id,management:{mode:'auto',external:false}});
 await ui.panel.refresh();
 assert.equal(ui.requests.length,1);
 assert.equal(ui.requests[0].action,'details');assert.equal(ui.requests[0].id,saved.id);assert.equal(ui.requests[0].section,'usage');
 assert.equal(ui.all().find(node=>node.textContent==='查看可用模型').disabled,false);
 assert.equal(ui.all().find(node=>node.className==='accounts-usage-refresh').disabled,false);
 assert.equal(ui.panel.supportsDetails('usage',saved.id),true);
 assert.equal(ui.panel.supportsDetails('models',saved.id),true);
 assert.equal(ui.panel.supportsDetails('usage','archived'),false);
 assert.equal(ui.panel.supportsDetails('models','archived'),false);
 assert.equal(await ui.panel.perform({action:'details',id:'archived',section:'usage'}),false);
 assert.equal(await ui.panel.perform({action:'details',id:'archived',section:'models'}),false);
 assert.equal(ui.requests.length,1);
});
test('switch phases disable repeat actions and recovery only exists on desktop',async()=>{
 const ui=fixture(true);ui.setValue({...ui.value(),switch:{phase:'verifying'}});await ui.panel.refresh();
 assert.equal(ui.all().find(n=>n.textContent==='切换到此接入').disabled,true);assert.equal(ui.panel.submit.disabled,true);assert.equal(ui.panel.recover.disabled,true);
 ui.setValue({...ui.value(),switch:{phase:'interrupted'}});await ui.panel.refresh();assert.equal(ui.panel.recover.disabled,false);
});
test('desktop masks API keys and never prepopulates a saved key',async()=>{
 const ui=fixture(true);await ui.panel.refresh();assert.equal(ui.panel.key.input.type,'password');
 ui.all().find(n=>n.textContent==='修改').onclick();assert.equal(ui.panel.key.input.value,'');assert.equal(ui.panel.url.input.value,'https://example.test/v1');
});
test('official login is opened by trusted desktop IPC, not arbitrary browser navigation',async()=>{
 const ui=fixture(true);ui.setValue({...ui.value(),enrollment:{phase:'waiting',authUrl:'https://auth.openai.com/authorize?fixture=1'}});await ui.panel.refresh();
 assert.equal(ui.all().some(n=>n.tag==='a'),false);await ui.all().find(n=>n.textContent==='打开官方登录').onclick();assert.equal(ui.requests[0].action,'openLogin');
});
test('desktop renames through an inline form without unsupported native prompts',async()=>{
 const ui=fixture(true);await ui.panel.refresh();ui.all().find(n=>n.textContent==='重命名').onclick();
 assert.equal(ui.panel.renameForm.hidden,false);assert.equal(ui.panel.renameName.input.value,'API <script>');
 ui.panel.renameName.input.value='New name';await ui.panel.renameForm.onsubmit({preventDefault(){}});
 assert.equal(ui.requests[0].action,'rename');assert.equal(ui.requests[0].name,'New name');assert.equal(ui.panel.renameForm.hidden,true);
});
test('late response cannot refill the account selector after logout',async()=>{
 const ui=fixture();let finish;ui.setRead(()=>new Promise(r=>finish=r));const p=ui.panel.refresh();ui.panel.clear();finish(ui.value());await p;assert.equal(ui.panel.value,null);assert.equal(ui.panel.rows.children.length,0);
});
test('English dynamic states retain account names',async()=>{
 const ui=fixture();await ui.panel.refresh();ui.language();assert.match(ui.text(),/Choose a saved account/);assert.match(ui.text(),/API <script>/);
});
test('a read started before an account mutation cannot resurrect a deleted row',async()=>{
 const ui=fixture(true);await ui.panel.refresh();let finish;
 ui.setRead(()=>new Promise(r=>finish=r));const stale=ui.panel.refresh();
 ui.setRequest(async()=>({...ui.value(),accounts:[]}));await ui.panel.perform({action:'delete',id:'a'});
 finish(ui.value());await stale;assert.equal(ui.panel.value.accounts.length,0);
});
for(const kind of ['api','chatgpt'])test('save current '+kind+' is desktop only and bound to the displayed revision',async()=>{
 const ui=fixture(true),panel=ui.panel,current={status:'ready',kind,name:'Other',id:null};
 const value={...ui.value(),current,managementRevision:'shown',externalChange:false};
 const row={id:'candidate',kind,name:'Other',baseUrl:'https://test.invalid',model:'m',canImport:true};
 ui.setValue(value);await panel.refresh();
 assert.equal(panel.saveCurrent.hidden,false);assert.equal(ui.requests.length,0);
 const phone=fixture();phone.panel.accept(value);assert.equal(phone.panel.saveCurrent,undefined);
 for(const hidden of [{readOnly:true},{management:{external:true}},{current:{...current,id:'known'}},{current:{status:'checking'}}]){
   panel.accept({...value,...hidden});assert.equal(panel.saveCurrent.hidden,true);
 }
 panel.accept(value);
 ui.setRequest(async req=>req.action==='scanCurrent'?{...value,discovery:{candidates:[row]}}:
   {...value,current:{...current,id:'saved'},activeId:'saved'});
 await panel.saveCurrent.onclick();
 assert.deepEqual({...ui.requests[0]},{action:'scanCurrent',kind,revision:'shown'});
 if(kind==='api'){
   assert.equal(ui.requests.length,1);assert.equal(panel.key.input.value,'');assert.equal(panel.key.input.disabled,true);
   assert.equal(panel.model.input.value,'m');await panel.form.onsubmit({preventDefault(){}});
 }
 assert.equal(ui.requests[1].action,'import');assert.equal(ui.requests[1].candidateId,'candidate');
 assert.equal(panel.saveCurrent.hidden,true);
});
test('a separate official login can be saved without switching away from a saved API',async()=>{
 const ui=fixture(true),panel=ui.panel;
 const loginAccount={id:'current-login',kind:'chatgpt',transient:true,accountKey:'login',name:'Official'};
 const value={...ui.value(),current:{status:'ready',name:'Test API',kind:'api',id:'a'},activeId:'a',loginAccount,managementRevision:'shown'};
 ui.setValue(value);await panel.refresh();
 assert.equal(panel.saveCurrent.hidden,true);
 const save=ui.all(panel.rows).find(n=>n.textContent==='保存当前账号');
 assert.ok(save&&!save.hidden);
 assert.deepEqual(ui.requests.map(r=>r.action),['details']);
 const before=ui.requests.length;
 ui.setRequest(async request=>request.action==='scanCurrent'?
   {...value,discovery:{candidates:[{id:'official',kind:'chatgpt',canImport:true}]}}:
   {...value,loginAccount:{...loginAccount,id:'imported',transient:false}});
 await save.onclick();
 assert.deepEqual(ui.requests.slice(before).map(v=>({...v})),[{action:'scanCurrent',kind:'chatgpt',revision:'shown',accountKey:'login'},
   {action:'import',candidateId:'official'}]);
 assert.equal(panel.value.activeId,'a');assert.equal(panel.saveLogin.hidden,true);
});
test('leaving a profile before the current login preview returns prevents import',async()=>{
 const ui=fixture(true),current={status:'ready',kind:'chatgpt',name:'Personal'};
 ui.setValue({...ui.value(),current,managementRevision:'same'});await ui.panel.refresh();
 ui.setRequest(async()=>{ui.configHidden(true);return {...ui.value(),discovery:{candidates:[{...current,id:'c',canImport:true}]}};});
 await ui.panel.saveCurrent.onclick();
 assert.deepEqual(ui.requests.map(r=>r.action),['scanCurrent']);
});
test('desktop scanner imports official logins without displaying credentials',async()=>{
 const ui=fixture(true);ui.setValue({...ui.value(),discovery:{source:'/fixture/home',candidates:[{id:'official',kind:'chatgpt',name:'Local login',canImport:true}]}});await ui.panel.refresh();
 await ui.all().find(n=>n.textContent==='导入账号').onclick();assert.equal(ui.requests[0].action,'import');assert.equal(ui.requests[0].candidateId,'official');
 assert.equal(ui.requests[0].apiKey,undefined);
});
test('Tauri scan uses only the current candidate and archive revision for API discovery and import',async()=>{
 const ui=fixture(true),rev='a'.repeat(64),next='b'.repeat(64);
 const legacy={id:'old',name:'Legacy',kind:'api',saved:true,readOnly:true};
 const snapshot={readOnlySnapshot:true,apiArchiveRevision:rev,apiArchiveScan:true,canSwitch:false,accounts:[legacy]};
 ui.setValue(snapshot);
 await ui.panel.refresh();
 assert.equal(ui.panel.scanButton.disabled,false);
 assert.equal(ui.panel.scanDesktop.disabled,true);
 const row={id:'candidate',name:'Local API',kind:'api',baseUrl:'https://example.test/v1',model:'',canImport:true};
 const discovery={source:'/fixture',candidates:[row]};
 const scanned={apiArchiveOnly:true,apiArchiveRevision:rev,discovery,accounts:[]};
 ui.setRequest(async()=>scanned);
 await ui.panel.scanButton.onclick();
 assert.deepEqual({...ui.requests[0]},{action:'scan',source:'',expectedRevision:rev});
 assert.equal(ui.panel.saveScanButton.disabled,false);
 assert.equal(ui.panel.importCandidate({...row,id:'other'}),false);
 assert.equal(await ui.panel.perform({action:'import',candidateId:'old'}),false);
 await ui.panel.saveScanButton.onclick();
 assert.equal(ui.panel.key.input.disabled,true);
 assert.equal(ui.panel.url.input.disabled,true);
 ui.setRequest(async()=>({models:['model-one']}));
 await ui.panel.modelsButton.onclick();
 assert.deepEqual({...ui.requests[1]},{action:'models',candidateId:'candidate',expectedRevision:rev});
 const saved={...row,id:'archived',apiArchive:true,saved:true,readOnly:false,model:'model-one'};
 ui.setRequest(async()=>({...scanned,apiArchiveRevision:next,accounts:[saved],discovery:{candidates:[{...row,id:'new',imported:true}]}}));
 await ui.panel.form.onsubmit({preventDefault(){}});
 assert.deepEqual({...ui.requests[2]},{action:'import',candidateId:'candidate',expectedRevision:rev,name:'Local API',model:'model-one'});
 assert.equal(ui.panel.value.accounts[0].id,'old');
 assert.equal(ui.panel.value.accounts[1].id,'archived');
 assert.equal(ui.panel.value.canSwitch,false);
 assert.equal(ui.panel.saveScanButton.disabled,true);
 assert.equal(ui.panel.importId,null);
 ui.panel.accept({...snapshot,apiArchiveRevision:next,discovery});
 ui.panel.importCandidate(row);
 assert.equal(ui.panel.importId,'candidate');
 ui.panel.scanSource.input.value='/fixture/other';
 ui.panel.scanSource.input.oninput();
 assert.equal(ui.panel.importId,null);
 assert.equal(ui.panel.importCandidate(row),false);
 assert.equal(ui.panel.saveScanButton.disabled,true);
});
test('scanned APIs fetch models using opaque candidate IDs and import the selected model',async()=>{
 const ui=fixture(true);await ui.panel.refresh();ui.panel.importCandidate({id:'candidate',kind:'api',name:'Local API',baseUrl:'https://example.test/v1',model:''});
 assert.equal(ui.panel.key.input.disabled,true);assert.equal(ui.panel.key.input.value,'');
 ui.setRequest(async()=>({...ui.value(),models:['model-one','model-two']}));await ui.panel.modelsButton.onclick();
 assert.equal(ui.requests[0].candidateId,'candidate');assert.equal(ui.requests[0].apiKey,undefined);assert.equal(ui.panel.modelOptions.hidden,false);assert.equal(ui.panel.model.input.value,'model-one');
 ui.panel.modelOptions.value='model-two';ui.panel.modelOptions.onchange();await ui.panel.form.onsubmit({preventDefault(){}});
 assert.equal(ui.requests[1].action,'import');assert.equal(ui.requests[1].model,'model-two');assert.equal(ui.requests[1].candidateId,'candidate');
});
test('scan then save reuses candidate import and never changes the active configuration directory',async()=>{
 const ui=fixture(true);await ui.panel.refresh();ui.panel.scanSource.input.value='/fixture/.codex-custom';
 assert.equal(ui.panel.saveScanButton.disabled,true);
 ui.setRequest(async request=>({...ui.value(),discovery:{source:'/fixture/.codex-custom',candidates:[{id:'official',kind:'chatgpt',name:'Login',canImport:true,imported:request.action==='import'}]}}));
 await ui.panel.scanButton.onclick();assert.equal(ui.panel.saveScanButton.disabled,false);await ui.panel.saveScanButton.onclick();
 assert.deepEqual(JSON.parse(JSON.stringify(ui.requests)),[{action:'scan',source:'/fixture/.codex-custom'},{action:'import',candidateId:'official'}]);assert.equal(ui.panel.saveScanButton.disabled,true);
 ui.panel.scanSource.input.value='/fixture/other';ui.panel.scanSource.input.oninput();assert.equal(ui.panel.saveScanButton.disabled,true);
});
test('multiple scan results require selection and API save keeps existing model validation',async()=>{
 const ui=fixture(true);await ui.panel.refresh();ui.setRequest(async()=>({...ui.value(),discovery:{candidates:[{id:'one',kind:'chatgpt',name:'Login',canImport:true},{id:'two',kind:'api',name:'API',baseUrl:'https://fixture.test/v1',canImport:true}]}}));
 await ui.panel.scanButton.onclick();assert.equal(ui.panel.saveScanButton.disabled,true);assert.equal(ui.panel.scanChoice.hidden,false);
 ui.panel.scanChoice.value='two';ui.panel.scanChoice.onchange();assert.equal(ui.panel.saveScanButton.disabled,false);await ui.panel.saveScanButton.onclick();
 assert.equal(ui.requests.length,1);assert.equal(ui.panel.importId,'two');assert.equal(ui.panel.addDetails.open,true);assert.equal(ui.panel.key.input.disabled,true);assert.equal(ui.panel.model.input.value,'');
 ui.panel.clear();assert.equal(ui.panel.scanSelection,'');
});
test('a delayed model response does not refill a changed API form',async()=>{
 const ui=fixture(true);await ui.panel.refresh();ui.panel.kind.value='api';ui.panel.url.input.value='https://first.test/v1';ui.panel.key.input.value='fixture-key';
 let finish;ui.setRequest(()=>new Promise(r=>finish=r));const pending=ui.panel.modelsButton.onclick();ui.panel.url.input.value='https://second.test/v1';ui.panel.url.input.oninput();
 finish({...ui.value(),models:['old-provider-model']});await pending;assert.equal(ui.panel.modelOptions.hidden,true);
});
test('model-fetch errors remain visible after status refresh and manual entry stays available',async()=>{
 const ui=fixture(true);await ui.panel.refresh();ui.panel.kind.value='api';ui.panel.kind.onchange();ui.setRequest(async()=>{throw Error('上游拒绝访问，请检查 API Key 和模型列表权限');});
 await ui.panel.modelsButton.onclick();await ui.panel.refresh();assert.match(ui.panel.error.textContent,/上游拒绝/);assert.equal(ui.panel.model.wrap.hidden,false);
});
test('LAN HTTP switching works without crypto.randomUUID and reports failures',async()=>{
 const ui=fixture();await ui.panel.refresh();ui.noRandomUUID();
 ui.setRequest(async()=>{throw Error("Error invoking remote method 'bridge:accounts': Error: task blocked");});
 await ui.panel.choose(ui.value().accounts[0]);assert.equal(ui.requests.length,1);assert.match(ui.requests[0].requestId,/^[0-9a-f-]{36}$/);
 assert.equal(ui.panel.error.textContent,'task blocked');
});
test('actual current account is named and cannot be selected again',async()=>{
 const ui=fixture();ui.setValue({...ui.value(),activeId:'a',current:{status:'ready',id:'a',kind:'api',name:'Imported current'}});await ui.panel.refresh();
 assert.match((ui.panel.currentLabel||ui.panel.current).textContent,/Imported current/);assert.equal(ui.all().find(n=>n.textContent==='当前接入').disabled,true);
});
test('official rows show compact quota and reset count, while API rows only offer models',async()=>{
 const ui=fixture();ui.setValue({...ui.value(),accounts:[...ui.value().accounts,{id:'official',kind:'chatgpt',name:'Official',details:{usage:{status:'ready',checkedAt:Date.now()/1000,limits:[{name:'Codex',windows:[{remainingPercent:75,windowDurationMins:300}]}],resetCredits:{availableCount:2}},models:{status:'ready',models:[{id:'model-1',name:'Model one'}]}}}]});
 await ui.panel.refresh();assert.match(ui.text(),/剩余 75%/);assert.match(ui.text(),/重置卡 · 2/);assert.equal(ui.all().filter(n=>n.className?.includes('quota-pie-ring')).length,1);
 assert.equal(ui.all().filter(n=>n.textContent==='查看可用模型').length,2);
 ui.panel.expandedModels.add('official');ui.panel.render();assert.match(ui.text(),/Model one · model-1/);
});
test('blockers show the concrete running or pending chat instead of a generic warning',async()=>{
 const ui=fixture();ui.setValue({...ui.value(),blockers:[{reason:'approval',title:'Review fixture'}]});await ui.panel.refresh();assert.match(ui.text(),/Review fixture/);
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} automatically loads initial quota and restarts five minutes after a manual query`,async()=>{
 const ui=fixture(desktop),official={id:'official',kind:'chatgpt',name:'Official'};
 ui.setValue({...ui.value(),activeId:'official',accounts:[...ui.value().accounts,official]});
 ui.setRequest(async()=>{official.details={usage:{status:'ready',checkedAt:ui.now()/1000,limits:[]}};return structuredClone(ui.value());});
 ui.ancestorHidden(true);
 await ui.panel.refresh();assert.equal(ui.requests.length,0);
 ui.ancestorHidden(false);await ui.panel.refresh();assert.equal(ui.requests.length,1);
 assert.equal(ui.requests[0].section,'usage');assert.equal(ui.requests[0].id,'official');
 assert.equal(ui.all(ui.panel.rows.children[0]).find(n=>n.tag==='h3').textContent,'Official');
 assert.equal(ui.all(ui.panel.rows.children[0]).find(n=>n.textContent==='当前接入').disabled,true);
 ui.advance(120000);await ui.panel.refresh();assert.equal(ui.requests.length,1);
 await ui.all().find(n=>n.attributes['aria-label']==='查看剩余额度').onclick();assert.equal(ui.requests.length,2);assert.equal(ui.requests[1].refresh,true);
 ui.advance(180000);await ui.panel.refresh();assert.equal(ui.requests.length,2,'old five-minute deadline is cancelled');
 ui.advance(119000);await ui.panel.refresh();assert.equal(ui.requests.length,2);
 ui.advance(2000);ui.hidden(true);await ui.panel.refresh();assert.equal(ui.requests.length,2);
 ui.hidden(false);await ui.panel.refresh();assert.equal(ui.requests.length,3);
 await ui.panel.refresh();assert.equal(ui.requests.length,3,'status polling does not repeat the quota query');
});
test('quota and reset count precede account switching',async()=>{
 const ui=fixture();ui.setValue({...ui.value(),accounts:[{id:'official',kind:'chatgpt',name:'Official',details:{usage:{status:'ready',checkedAt:Date.now()/1000,limits:[],resetCredits:{availableCount:2}}}}]});
 await ui.panel.refresh();const nodes=ui.all(ui.panel.rows.children[0]);
 assert.ok(nodes.findIndex(n=>n.textContent==='重置卡 · 2 张可用')<nodes.findIndex(n=>n.textContent==='切换到此接入'));
 const refresh=nodes.find(n=>n.attributes['aria-label']==='查看剩余额度');assert.equal(refresh.textContent,'');assert.match(refresh.innerHTML,/<svg[^>]*viewBox="0 0 24 24"/);assert.equal(refresh.parent.className,'accounts-usage-controls');assert.equal(refresh.parent.parent,nodes.find(n=>n.className==='accounts-card-footer'));assert.ok(!nodes.some(n=>n.textContent==='刷新额度'));
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} groups reset count, next usable expiry and the selected account action`,()=>{
 const ui=fixture(desktop);ui.panel.onReset=()=>{};let chosen;ui.panel.openReset=row=>chosen=row.id;
 ui.advance(new Date(2026,11,31,12).getTime()-ui.now());
 const now=ui.now()/1000,expiry=now+86400,card=(id,expiresAt,extra={})=>({id,expiresAt,status:'available',resetType:'codexRateLimits',...extra});
 const official={id:'official',kind:'chatgpt',name:'Official',email:'official@test',details:{usage:{status:'ready',updatedAt:now,limits:[],subscription:{periodEndsAt:now+86400,source:'online'},resetCredits:{availableCount:2,credits:[card('later',expiry+86400),card('expired',now-1),card('other',now+10,{resetType:'other'}),card('used',now+20,{status:'used'}),card('next',expiry)]}}}};
 ui.panel.accept({...ui.value(),accounts:[...ui.value().accounts,official]});
 const nodes=ui.all(ui.panel.rows.children[1]),group=nodes.find(n=>n.className==='accounts-reset-summary'),grouped=ui.all(group);
 assert.match(grouped.map(n=>n.textContent).join('\n'),/重置卡 · 2 张可用/);
 const time=grouped.find(n=>n.tag==='time');assert.equal(time.dateTime,new Date(expiry*1000).toISOString());assert.equal(time.title,new Date(expiry*1000).toLocaleString('zh-CN'));
 const use=grouped.find(n=>n.tag==='button');assert.equal(use.parent,group);use.onclick();assert.equal(chosen,'official');assert.equal(ui.requests.length,0);
 assert.equal(ui.all(ui.panel.rows.children[0]).some(n=>n.className==='accounts-reset-summary'),false);
 const note=nodes.find(n=>n.className==='account-muted account-subscription-note'),info=nodes.find(n=>n.attributes['aria-label']==='订阅日期说明');assert.equal(note.hidden,true);info.onclick();assert.equal(note.hidden,false);assert.equal(info.attributes['aria-expanded'],'true');
 assert.equal(info.parent.parent.className,'accounts-name');
 assert.equal(info.textContent,'订阅周期至 2027年1月1日');
 assert.ok(info.title.includes(new Date(expiry*1000).toLocaleString('zh-CN')));
 assert.ok(!nodes.some(n=>n.textContent==='ⓘ'));
 official.details.usage.subscription.periodEndsAt=now+3600;
 ui.panel.render();assert.equal(ui.all().find(n=>n.className==='account-muted account-subscription-note').hidden,false);
 assert.equal(ui.all().find(n=>n.attributes['aria-label']==='订阅日期说明').textContent,'订阅周期至 12月31日');
 const updated=nodes.find(n=>n.className==='account-updated account-muted'),refresh=nodes.find(n=>n.attributes['aria-label']==='查看剩余额度');assert.equal(updated.textContent,new Date(now*1000).toLocaleString('zh-CN',{hour:'2-digit',minute:'2-digit'})+' 更新');assert.equal(updated.parent,refresh.parent);assert.equal(updated.parent.parent.className,'accounts-card-footer');assert.equal(updated.parent.children.at(-1),refresh);assert.equal(updated.title,new Date(now*1000).toLocaleString('zh-CN'));
 ui.language();assert.match(ui.text(),/Usage resets · 2 available/);assert.match(ui.text(),/Subscription period ends:/);
});

for(const desktop of [false,true])test((desktop?'desktop':'web')+' subscription date includes the year only across New Year',()=>{
 const ui=fixture(desktop);
 ui.advance(new Date(2026,11,31,12).getTime()-ui.now());
 const expiry=new Date(2027,0,1,12);
 const subscription={periodEndsAt:expiry.getTime()/1000,source:'online'};
 const usage={status:'ready',updatedAt:ui.now()/1000,limits:[],subscription};
 ui.panel.accept({...ui.value(),accounts:[{id:'official',kind:'chatgpt',name:'Official',details:{usage}}]});
 const info=()=>ui.all().find(node=>node.attributes['aria-label']==='订阅日期说明');
 assert.equal(info().textContent,'订阅周期至 2027年1月1日');
 assert.ok(info().title.includes(expiry.toLocaleString('zh-CN')));
 subscription.periodEndsAt=ui.now()/1000+3600;
 ui.panel.render();
 assert.equal(info().textContent,'订阅周期至 12月31日');
});

test('official credits retain zero and unlimited balances and omit missing values',()=>{
 const ui=fixture();ui.panel.accept({...ui.value(),accounts:[{id:'official',kind:'chatgpt',name:'Official',details:{usage:{status:'ready',limits:[{name:'Missing',credits:{balance:null}},{name:'Empty',credits:{balance:' '}},{name:'Zero',credits:{balance:0}},{name:'Paid',credits:{balance:'12.5'}},{name:'Unlimited',credits:{unlimited:true}}]}}}]});
 assert.doesNotMatch(ui.text(),/Missing · Credits:|Empty · Credits:/);assert.match(ui.text(),/Zero · Credits: 0/);assert.match(ui.text(),/Paid · Credits: 12.5/);assert.match(ui.text(),/Unlimited · Credits: 不限量/);
 const credits=ui.all().filter(node=>node.className==='accounts-credit');
 assert.equal(credits.length,3);
 for(const credit of credits)assert.equal(credit.parent.className,'accounts-name-heading');
});
test('viewed quotas refresh at five minutes only while the account page is visible',async()=>{
 const ui=fixture();const official={id:'official',kind:'chatgpt',name:'Official',details:{usage:{status:'ready',checkedAt:Date.now()/1000-299,limits:[]}}};
 ui.setValue({...ui.value(),accounts:[official]});await ui.panel.refresh();assert.equal(ui.requests.length,0);
 official.details.usage.checkedAt=Date.now()/1000-301;
 ui.root.closest=selector=>selector==='dialog'?{open:false}:null;await ui.panel.refresh();assert.equal(ui.requests.length,0);
 ui.root.closest=selector=>selector==='[hidden],.client-config-hidden'?{}:null;await ui.panel.refresh();assert.equal(ui.requests.length,0);
 ui.root.closest=()=>null;
 ui.setRequest(async()=>{official.details.usage.checkedAt=Date.now()/1000;return structuredClone(ui.value());});
 await ui.panel.refresh();assert.equal(ui.requests.length,1);assert.equal(ui.requests[0].section,'usage');assert.equal(ui.requests[0].refresh,undefined);
 await ui.all().find(n=>n.attributes['aria-label']==='查看剩余额度').onclick();assert.equal(ui.requests.length,2);assert.equal(ui.requests[1].refresh,true);
});

test('desktop Codex configuration reads on return and stays idle between visits',async()=>{
 const ui=fixture(true);await ui.panel.refresh();assert.equal(ui.timers.some(row=>!row.cancelled),false);
 ui.configHidden(true);assert.equal(ui.panel.visible(),false);assert.equal(ui.timers.some(row=>!row.cancelled),false);
 const before=ui.readCalls();ui.configHidden(false);await new Promise(setImmediate);
 assert.equal(ui.readCalls(),before+1);assert.equal(ui.timers.some(row=>!row.cancelled),false);
});

test('leaving during a quota batch drops its response and skips later accounts',async()=>{
 const ui=fixture(true),rows=['first','second'].map(id=>({id,kind:'chatgpt',name:id}));
 ui.setValue({...ui.value(),accounts:rows});let finish;
 ui.setRequest(()=>new Promise(resolve=>{finish=resolve;}));
 const pending=ui.panel.refresh();await new Promise(setImmediate);assert.equal(ui.requests.length,1);
 ui.configHidden(true);finish({...ui.value(),accounts:rows.map(row=>({...row,details:{usage:{status:'ready',checkedAt:ui.now()/1000,limits:[]}}}))});
 await pending;assert.equal(ui.requests.length,1);assert.equal(ui.panel.value.accounts[0].details,undefined);
 assert.equal(ui.timers.some(row=>!row.cancelled),false);
});

test('an old quota response is ignored across hide and return, then a new visit reloads',async()=>{
 const ui=fixture(true),row={id:'one',kind:'chatgpt',name:'one'};ui.setValue({...ui.value(),accounts:[row]});let finish;
 ui.setRequest(()=>new Promise(resolve=>{finish=resolve;}));
 const pending=ui.panel.refresh();await new Promise(setImmediate);ui.configHidden(true);ui.configHidden(false);
 ui.setRequest(async()=>({...ui.value(),accounts:[{...row,details:{usage:{status:'ready',checkedAt:ui.now()/1000,limits:[]}}}]}));
 finish({...ui.value(),accounts:[{...row,name:'stale'}]});await pending;await new Promise(setImmediate);
 assert.equal(ui.requests.length,2);assert.equal(ui.panel.value.accounts[0].name,'one');
});

test('a list read from a previous visit cannot replace the reopened account snapshot',async()=>{
 const ui=fixture(true);await ui.panel.refresh();let finish,changes=0;ui.panel.onChanged=()=>changes++;
 ui.setRead(()=>new Promise(resolve=>{finish=resolve;}));const old=ui.panel.refresh();
 ui.configHidden(true);ui.configHidden(false);
 ui.setRead(async()=>({...ui.value(),activeId:'fresh'}));
 finish({...ui.value(),activeId:'stale'});await old;await new Promise(setImmediate);
 assert.equal(ui.panel.value.activeId,'fresh');assert.equal(changes,1);
});

test('a hidden passive account read can update identity without querying quota',async()=>{
 const ui=fixture(true),official={id:'official',kind:'chatgpt',name:'Official'};
 ui.configHidden(true);ui.setValue({...ui.value(),activeId:'official',accounts:[official]});
 await ui.panel.refresh();assert.equal(ui.panel.value.activeId,'official');
 assert.equal(ui.requests.length,0);assert.equal(ui.timers.some(row=>!row.cancelled),false);
});

test('returning during an account write refreshes the panel after the write settles',async()=>{
 const ui=fixture(true);await ui.panel.refresh();let finish;
 ui.setRequest(()=>new Promise(resolve=>{finish=resolve;}));const pending=ui.panel.perform({action:'rename',id:'a',name:'new'});
 ui.configHidden(true);ui.configHidden(false);const before=ui.readCalls();
 const updated={...ui.value(),accounts:[{...ui.value().accounts[0],name:'new'}]};ui.setValue(updated);finish(updated);await pending;await new Promise(setImmediate);
 assert.equal(ui.readCalls(),before+1);assert.equal(ui.panel.value.accounts[0].name,'new');
});

test('first account read failure stays visible until explicit refresh',async()=>{
 const ui=fixture();ui.setRead(async()=>{throw Error('offline');});await ui.panel.refresh();
 assert.match(ui.panel.error.textContent,/offline/);assert.equal(ui.panel.value,null);
 assert.equal(ui.timers.some(row=>!row.cancelled),false);
 ui.setRead(async()=>structuredClone(ui.value()));await ui.panel.refresh();
 assert.equal(ui.readCalls(),2);assert.ok(ui.panel.value);assert.equal(ui.panel.error.textContent,'');
});


test('desktop and web can ignore only the selected unknown submission',async()=>{
 for(const desktop of [false,true]){
  const ui=fixture(desktop);ui.setValue({...ui.value(),blockers:[{reason:'unknown',title:'Chat',id:'thread',submissionId:'message',host:'local'},{reason:'running',title:'Busy',id:'busy'}]});
  await ui.panel.refresh();assert.equal(ui.all().filter(n=>n.textContent==='忽略').length,1);
  ui.confirm(false);await ui.all().find(n=>n.textContent==='忽略').onclick();assert.equal(ui.requests.length,0);
  ui.confirm(true);await ui.all().find(n=>n.textContent==='忽略').onclick();
  assert.deepEqual(JSON.parse(JSON.stringify(ui.requests[0])),{action:'ignoreSubmission',threadId:'thread',submissionId:'message',host:'local'});
 }
});

test('loading and failed refresh retain percentages, cards and the last successful time',()=>{
 const ui=fixture();const usage={status:'ready',updatedAt:1900000000,limits:[{name:'Codex',windows:[{remainingPercent:75,windowDurationMins:300,resetsAt:2000000000}]}],resetCredits:{availableCount:2}};
 for(const status of ['ready','loading','error']){ui.panel.accept({...ui.value(),accounts:[{id:'official',kind:'chatgpt',name:'Official',details:{usage:{...usage,status,error:status==='error'?'查询失败':undefined}}}]});
 assert.match(ui.text(),/剩余 75%/);assert.match(ui.text(),/重置卡 · 2/);assert.match(ui.all().find(n=>n.className==='account-updated account-muted').textContent,/更新/);assert.match(ui.text(),/后恢复|等待刷新/);
 if(status==='loading')assert.match(ui.text(),/查询中/);if(status==='error')assert.match(ui.text(),/保留上次结果/);}
 ui.panel.accept({...ui.value(),accounts:[{id:'other',kind:'chatgpt',name:'Different',details:{usage:{status:'loading'}}}]});assert.doesNotMatch(ui.text(),/剩余 75%|重置卡 · 2/);
});
test('saved official card has a direct reset entry and API cards have no subscription quota',()=>{
 const ui=fixture();let chosen;ui.panel.openReset=row=>chosen=row.id;
 ui.panel.accept({...ui.value(),activeId:'official',accounts:[{id:'official',kind:'chatgpt',name:'Official',details:{usage:{status:'ready',limits:[],resetCredits:{availableCount:2}}}}]});
 ui.all().find(n=>n.tag==='button'&&n.textContent==='使用重置卡'&&!n.hidden).onclick();assert.equal(chosen,'official');
});

test('active official account exposes reset entry before quota details load',()=>{
 const ui=fixture();let chosen;ui.panel.openReset=row=>chosen=row.id;
 ui.panel.accept({...ui.value(),activeId:'official',current:{kind:'chatgpt',status:'ready',id:'official'},accounts:[{id:'official',kind:'chatgpt',name:'Official'}]});
 const reset=ui.all().find(n=>n.tag==='button'&&n.textContent==='使用重置卡'&&!n.hidden);assert.ok(reset);reset.onclick();assert.equal(chosen,'official');
});


test('both saved-account views treat stale subscription claims as unknown',()=>{
 for(const desktop of [false,true]){
  const ui=fixture(desktop);
  const accounts=[1790147934,1788250708].map((periodEndsAt,i)=>({id:'official-'+i,kind:'chatgpt',name:'Account '+i,details:{usage:{status:'ready',checkedAt:ui.now()/1000,updatedAt:ui.now()/1000,limits:[],subscription:{periodEndsAt,source:'login'}}}}));
  ui.panel.accept({...ui.value(),accounts});
  assert.equal(ui.all().filter(n=>n.textContent==='订阅有效期暂未确认').length,2);
  assert.doesNotMatch(ui.text(),/当前订阅周期|已到记录日期|后结束/);
  accounts[0].details.usage.subscription.periodEndsAt=ui.now()/1000+86400;ui.panel.render();
  assert.match(ui.text(),/订阅日期 .+ · 来自登录记录/);assert.doesNotMatch(ui.text(),/续订与扣费/);
  ui.language();assert.match(ui.text(),/Subscription date .+ · From sign-in record/);
  ui.advance(86401000);ui.panel.render();assert.equal(ui.all().filter(n=>n.textContent==='Subscription end date is unconfirmed').length,2);
 }
});

test('every saved official account opens its own reset dialog without switching',async()=>{
 const ui=fixture();
 const saved={...ui.value(),activeId:'api',current:{kind:'api',status:'ready'},accounts:[...ui.value().accounts,{id:'one',kind:'chatgpt',name:'One'},{id:'two',kind:'chatgpt',name:'Two'}]};
 ui.panel.accept(saved);
 assert.equal(ui.all().filter(n=>n.textContent==='使用重置卡').length,2);
 ui.setRequest(async value=>value.action==='account'?{visible:true,email:value.id+'@test',accountKey:'a'.repeat(64),limits:[],canReset:true,resetCredits:{availableCount:0,credits:[]}}:saved);
 await ui.panel.openReset(saved.accounts[2]);
 assert.equal(ui.requests[0].action,'account');assert.equal(ui.requests[0].id,'two');assert.equal(ui.requests[0].operation,'read');
 assert.equal(ui.panel.resetPanel.value.email,'two@test');assert.ok(ui.panel.resetDialog.open);
 assert.equal(ui.panel.resetPanel.resetOnly,true);const dialogText=ui.all(ui.panel.resetDialog).map(n=>n.textContent).join('\n');assert.doesNotMatch(dialogText,/订阅|额度|更新于/);
 assert.equal(ui.requests.some(r=>r.action==='switch'),false);
 ui.panel.resetDialog.close();assert.equal(ui.panel.resetPanel,null);
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} reset inventory appears immediately and use waits for the account read`,async()=>{
 const ui=fixture(desktop);ui.panel.onReset=()=>{};
 const cards={availableCount:2,credits:[{id:'credit',title:'Cached reset',status:'available',resetType:'codexRateLimits',expiresAt:null}]};
 const row={id:'official',kind:'chatgpt',name:'Official',email:'saved@test',details:{usage:{status:'ready',resetCredits:cards}}};
 ui.panel.accept({...ui.value(),accounts:[row]});let resolveRead;
 ui.setRequest(()=>new Promise(resolve=>resolveRead=resolve));const opening=ui.panel.openReset(row),panel=ui.panel.resetPanel;
 const text=()=>ui.all(ui.panel.resetDialog).map(n=>n.textContent).join('\n');
 assert.match(text(),/Cached reset/);assert.match(text(),/可用数量：2/);assert.match(text(),/查询中/);assert.doesNotMatch(text(),/此账号暂不可使用/);
 assert.equal(panel.loading,true);assert.equal(panel.canRedeem('credit'),false);await panel.redeem('credit');assert.equal(ui.requests.length,1);assert.equal(ui.requests[0].refresh,false);
 resolveRead({visible:true,email:'saved@test',accountKey:'a'.repeat(64),limits:[],canReset:true,resetCredits:cards});await opening;
 assert.equal(panel.loading,false);assert.equal(panel.canRedeem('credit'),true);assert.doesNotMatch(text(),/查询中/);
 ui.panel.resetDialog.close();
});

test('first reset load shows progress and a closed dialog cannot be repopulated by a late read',async()=>{
 const ui=fixture(),row={id:'official',kind:'chatgpt',name:'Official'};ui.panel.onReset=()=>{};ui.panel.accept({...ui.value(),accounts:[row]});
 let resolveRead;ui.setRequest(()=>new Promise(resolve=>resolveRead=resolve));const opening=ui.panel.openReset(row),panel=ui.panel.resetPanel;
 const nodes=ui.all(ui.panel.resetDialog);assert.ok(nodes.some(n=>n.textContent==='查询中…'&&n.attributes.role==='status'));
 ui.panel.resetDialog.close();resolveRead({visible:true,email:'saved@test',accountKey:'a'.repeat(64),limits:[],canReset:true,resetCredits:{availableCount:0,credits:[]}});await opening;
 assert.equal(ui.panel.resetPanel,null);assert.equal(panel.value,null);assert.equal(panel.root.children.length,0);
});

test('desktop updates distinguish remote version checks from computer-side installation',async()=>{
 for(const desktop of [false,true]){
  const ui=fixture(desktop);ui.setValue({...ui.value(),desktopUpdate:{state:'available',canRequest:true,currentBuild:'1',currentVersion:'1',targetVersion:'2'}});await ui.panel.refresh();
  assert.match(ui.text(),/下载和安装仍需在电脑端确认/);
  await ui.all().find(n=>n.textContent==='查看 Codex 新版本').onclick();
  assert.deepEqual(JSON.parse(JSON.stringify(ui.requests)),[{action:'checkDesktopUpdate'}]);assert.equal(ui.prompts.length,0);
  ui.confirm(false);await ui.all().find(n=>n.textContent==='打开电脑端更新窗口').onclick();assert.equal(ui.requests.length,1);
  ui.confirm(true);await ui.all().find(n=>n.textContent==='打开电脑端更新窗口').onclick();assert.equal(ui.requests[1].action,'requestDesktopUpdate');assert.equal(ui.requests[1].tasksConfirmed,true);
  ui.language();assert.match(ui.text(),/installing still require confirmation on the computer/);
 }
});


test('native update completion is shown only after the installed build is verified',async()=>{
 const ui=fixture();ui.setValue({...ui.value(),desktopUpdate:{state:'needsDesktop',installation:{state:'pending',previousBuild:'100',currentBuild:'101'}}});await ui.panel.refresh();assert.doesNotMatch(ui.text(),/已核验电脑端安装版本已更新/);
 ui.setValue({...ui.value(),desktopUpdate:{state:'checked',installation:{state:'verified',previousBuild:'100',currentBuild:'101'}}});await ui.panel.refresh();assert.match(ui.text(),/已核验电脑端安装版本已更新 · 100 → 101/);
 ui.language();assert.match(ui.text(),/verified as updated · 100 → 101/);
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} hides successful switch status and preserves progress and errors`,async()=>{
 const ui=fixture(desktop);
 for(const phase of ['complete','restored']){
  ui.setValue({...ui.value(),switch:{phase}});await ui.panel.refresh();assert.equal(ui.panel.status.hidden,true);
  ui.setValue({...ui.value(),switch:{phase,error:'Review required'}});await ui.panel.refresh();assert.equal(ui.panel.status.hidden,false);assert.match(ui.panel.status.textContent,/Review required/);
 }
 for(const phase of ['preparing','verifying','failed','interrupted']){
  ui.setValue({...ui.value(),switch:{phase}});await ui.panel.refresh();assert.equal(ui.panel.status.hidden,false);
 }
});

test('account models retain cached names and efforts when explicit refresh fails',async()=>{
 const ui=fixture(),account={...ui.value().accounts[0],details:{models:{status:'error',error:'Refresh failed',cache:{updatedAt:1000},models:[{id:'route/model',name:'Concrete model',efforts:['low','high']}]}}};
 ui.setValue({...ui.value(),accounts:[account]});ui.panel.expandedModels.add(account.id);await ui.panel.refresh();assert.match(ui.text(),/Concrete model/);assert.match(ui.text(),/low.*high/);assert.match(ui.text(),/Refresh failed/);
 await ui.all().find(node=>node.tag==='button'&&node.textContent==='刷新模型').onclick();assert.equal(ui.requests.at(-1).refresh,true);assert.equal(ui.requests.at(-1).section,'models');
});

test('only pending account work schedules a follow-up read',async()=>{
 const ui=fixture(true),delay=()=>ui.timers[ui.panel.timer-1]?.ms;
 await ui.panel.refresh();assert.equal(delay(),undefined);assert.equal(ui.readCalls(),1);
 ui.advance(2000);assert.equal(ui.readCalls(),1);
 ui.setValue({...ui.value(),enrollment:{phase:'waiting'}});await ui.panel.refresh();assert.equal(ui.readCalls(),2);assert.equal(delay(),2000);
 const pending=ui.timers[ui.panel.timer-1];ui.setValue({...ui.value(),enrollment:{phase:'complete'}});await pending.fn();assert.equal(ui.readCalls(),3);assert.equal(delay(),undefined);
 ui.setValue({...ui.value(),enrollment:{phase:'complete'},switch:{phase:'verifying'}});await ui.panel.refresh();assert.equal(delay(),2000);
 ui.setValue({...ui.value(),switch:{phase:'idle'},accounts:[{...ui.value().accounts[0],details:{models:{status:'loading'}}}]});await ui.panel.refresh();assert.equal(delay(),2000);
 ui.setValue({...ui.value(),accounts:[{...ui.value().accounts[0],details:{models:{status:'ready',models:[]}}}]});await ui.panel.refresh();assert.notEqual(delay(),2000);
 ui.setValue({...ui.value(),switch:{phase:'interrupted'}});await ui.panel.refresh();assert.equal(delay(),undefined);
});

test('Codex model scroller survives status reads and model timestamp changes',async()=>{
 const ui=fixture(),row={...ui.value().accounts[0],details:{models:{status:'ready',cache:{updatedAt:1000},models:[{id:'model-a'},{id:'model-b'}]}}};
 ui.setValue({...ui.value(),accounts:[row]});ui.panel.expandedModels.add(row.id);await ui.panel.refresh();
 const box=ui.all().find(node=>node.className==='accounts-models'),card=box.parent;box.scrollTop=74;
 ui.setValue({...ui.value(),switch:{phase:'verifying'},accounts:[{...row,details:{models:{...row.details.models,cache:{updatedAt:2000}}}}]});await ui.panel.refresh();
 assert.equal(ui.all().find(node=>node.className==='accounts-models'),box);assert.equal(box.parent,card);assert.equal(box.scrollTop,74);assert.match(ui.text(),/model-b/);
 let finish;ui.setRequest(()=>new Promise(resolve=>finish=resolve));ui.focus(box.refresh);const pending=box.refresh.onclick();ui.blur();finish(ui.value());await pending;assert.equal(ui.active(),box.refresh);
 ui.setValue({...ui.value(),accounts:[{...row,accountKey:'new-profile'}],switch:{phase:'idle'}});await ui.panel.refresh();
 assert.notEqual(ui.all().find(node=>node.className==='accounts-models'),box);
});

test('one inventory delegates API edit and probes to the editor before reminders',async()=>{
 const ui=fixture(),details=ui.panel.node('details'),calls=[];
 ui.panel.attachApiAccess({edit:(...args)=>calls.push(args),probe:(...args)=>calls.push(args)},details);
 await ui.panel.refresh();assert.ok(ui.panel.management.children.indexOf(details)<ui.panel.management.children.indexOf(ui.panel.tools));
 ui.all().find(node=>node.textContent==='修改').onclick();assert.equal(details.open,true);assert.equal(calls[0][0],'codex');
 ui.all().find(node=>node.textContent==='测试模型接口').onclick();assert.equal(details.open,true);assert.equal(calls[1][1],'test');
 assert.equal(ui.all().filter(node=>node.className==='account-bucket').length,1);
});

test('desktop API edit opens the outer editor even with a nested article and respects switch locks',async()=>{
 const ui=fixture(true),details=ui.panel.node('details'),article=ui.panel.node('article'),root=ui.panel.node('div'),calls=[];article.append(root);details.append(article);
 ui.panel.attachApiAccess({root,edit:()=>calls.push('edit'),probe:()=>{}},details);await ui.panel.refresh();
 const edits=()=>ui.all().filter(node=>node.textContent==='修改'&&!node.hidden);assert.equal(edits().length,1);edits()[0].onclick();assert.equal(details.open,true);assert.deepEqual(calls,['edit']);
 ui.setValue({...ui.value(),switch:{phase:'applying'}});await ui.panel.refresh();assert.equal(edits()[0].disabled,true);assert.equal(ui.all().find(node=>node.textContent==='测试模型接口').disabled,true);
});

test('reset outlook follows the shared feature switch on web and desktop',()=>{
 for(const desktop of [false,true]){
  const ui=fixture(desktop),base=ui.value(),forecast={state:'ready',source:'https://codex-reset.com/',probabilities:{h24:25,h48:50},updatedAt:ui.now()/1000};
  ui.panel.accept({...base,resetDynamicEnabled:false,globalReset:null});assert.equal(ui.panel.globalReset.hidden,true);
  ui.panel.accept({...base,resetDynamicEnabled:true,globalReset:forecast});assert.equal(ui.panel.globalReset.hidden,false);assert.match(ui.text(),/24 小时内\n25%/);
  ui.panel.accept({...base,resetDynamicEnabled:false,globalReset:null});assert.equal(ui.panel.globalReset.hidden,true);
 }
});

test('a read-only identity permits only the enabled public reset card and its own reminder pair',async()=>{
 const ui=fixture(),base={...ui.value(),readOnlySnapshot:true,canSwitch:false,canManageDesktop:false};
 const reminder={action:'reminders',preferences:{globalReset:true,globalResetSignal:true}};
 ui.panel.accept({...base,resetDynamicEnabled:false});
 assert.equal(await ui.panel.perform(reminder),false);
 let forced=false;
 const state={...base,resetDynamicEnabled:true,globalReset:{state:'ready',probabilities:{},updatedAt:ui.now()/1000}};
 ui.setValue(state);ui.panel.accept(state);
 ui.setRead(async force=>{forced=force;return state;});
 await ui.panel.refreshGlobalReset();
 assert.equal(forced,true);
 assert.equal(await ui.panel.perform({...reminder,preferences:{...reminder.preferences,autoContinue:true}}),false);
 assert.equal(await ui.panel.perform({action:'switch',id:'other'}),false);
 assert.equal(await ui.panel.perform(reminder),true);
 assert.deepEqual(ui.requests,[reminder]);
});

test('manual reset refresh tracks async completion and cooldown',async()=>{
 const ui=fixture(),base=ui.value(),stamp=ui.now()/1000;
 const value=(refresh)=>({...base,resetDynamicEnabled:true,globalReset:{state:'ready',source:'https://codex-reset.com/',updatedAt:stamp,probabilities:{},refresh}});
 const initial={instanceId:'one',id:1,checking:false,cooldownUntil:0};ui.panel.accept(value(initial));
 let forceArg;ui.setRead(async force=>{forceArg=force;return value({...initial,id:2,checking:true});});
 await ui.panel.refreshGlobalReset();assert.equal(forceArg,true);assert.equal(ui.panel.globalResetRefreshIntent.id,2);
 assert.ok(ui.timers.some(t=>!t.cancelled&&t.ms===2000));
 ui.setRead(async()=>value({...initial,id:2,checking:false,changed:true}));await ui.fireTimer(2000);
 assert.equal(ui.panel.globalResetRefreshIntent,null);assert.match(ui.text(),/已更新/);
 ui.setRead(async()=>value({...initial,id:2,cooldownUntil:stamp+30}));await ui.panel.refreshGlobalReset();
 assert.match(ui.text(),/30 秒后可刷新/);
});

test('reset outlook switches at local midnight and prioritizes announcements',async()=>{
 const ui=fixture(),base=ui.value(),now=ui.now(),midnight=new Date(now);midnight.setHours(24,0,0,0);
 const forecast={state:'ready',source:'https://codex-reset.com/',lastResetAt:now/1000,updatedAt:now/1000,probabilities:{h24:49,h48:74}};
 ui.panel.accept({...base,resetDynamicEnabled:true,globalReset:forecast});
 assert.match(ui.text(),/今日已全局重置/);assert.doesNotMatch(ui.text(),/24 小时内|当前暂无官方预告/);assert.match(ui.text(),/来源 codex-reset.com ↗/);
 const delay=midnight.getTime()-now;ui.advance(delay);await ui.fireTimer(delay);
 assert.match(ui.text(),/上次全局重置 · 昨天 /);assert.match(ui.text(),/24 小时内\n49%/);
 ui.panel.accept({...base,resetDynamicEnabled:true,globalReset:{...forecast,officialSignal:{summary:'官方公告'}}});
 assert.match(ui.text(),/上次全局重置/);assert.match(ui.text(),/官方已预告/);assert.doesNotMatch(ui.text(),/24 小时内/);
 ui.panel.accept({...base,resetDynamicEnabled:true,globalReset:{...forecast,state:'error',stale:true}});
 assert.match(ui.text(),/上次全局重置/);assert.match(ui.text(),/数据延迟/);assert.doesNotMatch(ui.text(),/24 小时内/);
});

test('reset relative time omits duplicate date while account timestamps retain dates',()=>{
 const ui=fixture(),now=new Date(ui.now()),yesterday=new Date(now);yesterday.setDate(now.getDate()-1);const stamp=yesterday.getTime()/1000;
 const relative=ui.panel.globalTime(stamp),account=ui.panel.shortTime(stamp,true);
 assert.match(relative,/^昨天 /);assert.doesNotMatch(relative,/月|日/);assert.match(account,/月/);
});

test('reset outlook follows current connection and its status on both hosts',()=>{
 for(const desktop of [false,true]){
  const ui=fixture(desktop),nodes=ui.root.children;
  assert.ok(nodes.indexOf(ui.panel.managementNotice)<nodes.indexOf(ui.panel.current));
  assert.ok(nodes.indexOf(ui.panel.current)<nodes.indexOf(ui.panel.globalReset));
  assert.ok(nodes.indexOf(ui.panel.blocked)<nodes.indexOf(ui.panel.globalReset));
  assert.ok(nodes.indexOf(ui.panel.globalReset)<nodes.indexOf(ui.panel.rows));
 }
});

test('account actions and model control share one footer on both hosts',async()=>{
 for(const desktop of [false,true]){
  const ui=fixture(desktop);await ui.panel.refresh();
  const choose=ui.all().find(n=>n.textContent==='切换到此接入'),models=ui.all().find(n=>n.textContent==='查看可用模型');
  assert.equal(choose.parent,models.parent);assert.equal(models.parent.className,'accounts-card-footer');
 }
});


test('unknown API auth exposes only a same-request read-only verification on web and desktop',async()=>{
 for(const desktop of [false,true]){
  const ui=fixture(desktop),requestId='22222222-2222-4222-8222-222222222222';
  ui.setValue({...ui.value(),accounts:[...ui.value().accounts,{id:'other',kind:'api',name:'Other'}],
    switch:{phase:'authUnknown',operation:'cliAuth',targetId:'a',requestId,error:'账号同步结果待核验'}});
  await ui.panel.refresh();
  const verify=ui.all().find(n=>n.tag==='button'&&n.textContent==='核验账号同步');
  assert.ok(verify);assert.equal(verify.disabled,false);
  assert.equal(ui.all().find(n=>n.tag==='button'&&n.textContent==='切换到此接入').disabled,true);
  ui.confirm(false);await verify.onclick();
  assert.equal(ui.prompts.length,0);
  assert.deepEqual(JSON.parse(JSON.stringify(ui.requests[0])),{action:'switch',id:'a',requestId,confirmed:true,tasksConfirmed:true});
 }
});


test('shared account confirmation keeps other clients quiet until synchronization completes',async()=>{
 const ui=fixture();await ui.panel.refresh();await ui.panel.choose(ui.value().accounts[0]);
 assert.match(ui.prompts[0],/切换完成前请勿从其他客户端发起任务/);
 assert.match(ui.prompts[0],/仅在需要时/);
});

for(const desktop of [false,true])test(`${desktop?'desktop':'web'} native connection is visible outside reminder disclosure`,()=>{
 const ui=fixture(desktop);ui.panel.accept({...ui.value(),desktopRuntime:{supported:true},switch:{phase:'complete'}});
 assert.equal(ui.root.children[0],ui.panel.desktopRuntime);assert.equal(ui.panel.desktopRuntime.parentNode,ui.root);
 assert.equal(ui.panel.desktopRuntime.hidden,false);assert.equal(ui.panel.tools.children.includes(ui.panel.desktopRuntime),false);
 assert.equal(ui.panel.tools.open,undefined);assert.equal(ui.panel.initializeRuntime.disabled,false);
});
