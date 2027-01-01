'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
function fixture({accounts=false}={}){
  function node(tag){const value={tag,textContent:'',value:'',hidden:false,disabled:false,children:[],dataset:{},attributes:{},className:'',append(...children){for(const child of children){child.parent=this;this.children.push(child);}},insertBefore(child,before){if(child===before)return child;child.remove();const index=before?this.children.indexOf(before):-1;this.children.splice(index<0?this.children.length:index,0,child);child.parent=this;return child;},replaceChildren(...children){this.children=[];this.append(...children);},after(...children){const at=this.parent.children.indexOf(this)+1;for(const child of children)child.parent=this.parent;this.parent.children.splice(at,0,...children);},setAttribute(k,v){this.attributes[k]=v;},matches(selector){if(selector.startsWith('.'))return this.className.split(' ').includes(selector.slice(1));const attribute=selector.match(/^\[([^=\]]+)(?:="([^"]+)")?\]$/);if(attribute){const actual=this.attributes[attribute[1]]??this.dataset[attribute[1].replace(/^data-/,'').replace(/-([a-z])/g,(_,letter)=>letter.toUpperCase())];return attribute[2]===undefined?actual!==undefined:actual===attribute[2];}return this.tag===selector;},querySelectorAll(selector){return this.children.flatMap(child=>[...(child.matches(selector)?[child]:[]),...child.querySelectorAll(selector)]);},querySelector(selector){return this.querySelectorAll(selector)[0]||null;},closest(){return null;}};const events={};Object.assign(value,{addEventListener(type,fn){events[type]=fn;},showModal(){this.open=true;},close(){this.open=false;events.close?.();},remove(){if(this.parent)this.parent.children=this.parent.children.filter(child=>child!==this);},focus(){}});value.classList={toggle(){},add(...names){value.className+=' '+names.join(' ');},contains:name=>value.className.split(' ').includes(name)};return value;}
  const nodes=Object.fromEntries(['client-overview','client-scan-status','refresh-clients','clients-page'].map(id=>[id,node('div')]));
  nodes['add-client']=node('button');
  const input=node('input'),workspace=node('pre'),claudeHome=node('pre'),claudeData=node('div'),statuses={deepseek:node('p'),claude:node('p')},choose=node('button'),scan=node('button');scan.dataset.desktopAction='scan';claudeData.hidden=true;for(const status of Object.values(statuses))status.dataset.i18n='正在检查接入…';
  const articles={};if(accounts)for(const provider of ['deepseek','claude']){const article=node('article'),automatic=node('div');automatic.className='client-auto-setup';article.append(automatic);if(provider==='deepseek'){const details=node('details'),label=node('label');label.append(input);details.append(label);article.append(details);}articles[provider]=article;}
  const root={hidden:false,querySelector(selector){const provider=selector.includes('deepseek')?'deepseek':'claude';if(selector.includes('.client-auto-setup'))return articles[provider]?.querySelector('.client-auto-setup')||null;if(selector.startsWith('[data-client-config='))return articles[provider]||null;if(selector==='input')return accounts?articles.deepseek.querySelector('input'):input;if(selector==='[data-deepseek-home]')return input;if(selector==='[data-desktop-choose]')return choose;if(selector==='[data-claude-workspace]')return workspace;if(selector==='[data-claude-home]')return claudeHome;if(selector==='[data-claude-data]')return claudeData;return statuses[provider];},querySelectorAll(selector){if(selector==='[data-desktop-status]')return Object.values(statuses);if(selector.includes('data-desktop-action'))return [scan];return Object.values(articles).flatMap(article=>article.querySelectorAll(selector));}};
  const calls=[],errors=[],prompts=[],choices=[],initializations=[];let closeChoice=true,finishChoice,initializeChoice=true,finishInitialize,chosen='',confirmed=true,handler=async body=>body.action==='status'?{backends:{},deepseekHome:'/fixture'}:body.action==='accounts'?{accounts:[]}:{clients:[]};
  const listeners={},timers=[],storage=new Map(),pages=new Map(),selected=[];
  const layout={hasClient:id=>['codex','claude','deepseek'].includes(id)||id.startsWith('codex:')||pages.has(id),clientPage(id){if(pages.has(id))return pages.get(id);const page=node('section');pages.set(id,page);return page;},forgetClient(id){pages.delete(id);this.selectClient(null);},selectClient(id){selected.push(id);listeners['bridge-client-config']?.({detail:id});}};
  const context=vm.createContext({crypto:require('node:crypto').webcrypto,ClientLifecycle:{...require('../web/features/clients/client-lifecycle.js'),chooseDisable(client){choices.push(client.id);return closeChoice==='pending'?new Promise(resolve=>finishChoice=resolve):closeChoice;}},CustomEvent:class{constructor(type){this.type=type;}},document:{body:node('body'),documentElement:{},getElementById:id=>nodes[id],createElement:node,querySelector:()=>null,querySelectorAll:selector=>selector==='[data-i18n]'?Object.values(statuses):[],hidden:false,addEventListener(type,fn){listeners[type]=fn;},removeEventListener(type,fn){if(listeners[type]===fn)delete listeners[type];},dispatchEvent(event){listeners[event.type]?.(event);}},setInterval(fn,ms){timers.push({fn,ms});return timers.length;},clearInterval(id){if(id)timers[id-1]=null;},setTimeout(){},clearTimeout(){},localStorage:{getItem:key=>storage.get(key)||null,setItem:(key,value)=>storage.set(key,value)},window:{confirm:message=>{prompts.push(message);return confirmed;},GatewayLayout:layout}});
  context.ClientLifecycle.chooseInitialize=client=>{initializations.push(client.id);return initializeChoice==='pending'?new Promise(resolve=>finishInitialize=resolve):initializeChoice;};
  for(const file of ['web/shared/i18n.js','web/features/accounts/quota-display.js','web/shared/creation-model-picker.js','web/features/accounts/wsl-accounts.js',...(accounts?['web/features/accounts/api-editor.js','web/features/accounts/client-accounts.js']:[]),'desktop/shared/controls.js','desktop/features/clients/desktop-sessions.js'])vm.runInContext(fs.readFileSync(path.join(__dirname,'..',file),'utf8'),context);
  context.ClientLifecycle.mountConnectionModes=vm.runInContext('(function(){'+fs.readFileSync('web/features/clients/client-lifecycle.js','utf8')+';return ClientLifecycle.mountConnectionModes;})()',context);context.ClientLifecycle.confirmConnectionMode=async()=>confirmed;
  const Class=vm.runInContext('DesktopConnectionsPanel',context),panel=new Class({root,api:{choose:async()=>chosen,cliAccess:body=>{calls.push(body);return handler(body);},desktopSessions:body=>{calls.push(body);return handler(body);}},feedback:message=>errors.push(message)});
  const all=n=>[n,...n.children.flatMap(all)];
  return {panel,nodes,context,timers,calls,errors,scan,pages,selected,storage,prompts,choices,initializations,setInitializeChoice:value=>initializeChoice=value,decideInitialize:value=>finishInitialize(value),setChoice:value=>closeChoice=value,decide:value=>finishChoice(value),statuses,workspace,claudeHome,claudeData,input,choose,root,document:context.document,setChosen:value=>chosen=value,poll:async()=>{panel.syncPolling();await timers.find(Boolean)?.fn();},apply:()=>vm.runInContext('BridgeI18n.apply()',context),confirm:value=>confirmed=value,setHandler:fn=>handler=fn,all:()=>all(nodes['client-overview']),text:()=>all(nodes['client-overview']).map(n=>n.textContent).join('\n'),english:()=>vm.runInContext("BridgeI18n.setLanguage('en')",context)};
}

test('Codex gateway initialization uses the same account transaction and has no separate toggle write',async()=>{
 for(const accepted of [false,true]){
  const ui=fixture(),panel=ui.panel,calls=[];
  panel.clients=[{id:'codex',name:'Codex',enabled:true,installed:true,configured:true,connected:false,canInitializeDesktop:true}];panel.gatewayRunning=true;
  panel.api.accounts=async body=>{calls.push(body);return {switch:{phase:'preparing'}};};panel.refreshClients=async()=>{};
  panel.renderClients();assert.match(ui.text(),/初始化连接/);
  ui.setInitializeChoice(accepted);await panel.toggleClient('codex',true,{initializeDesktop:true});
  assert.equal(calls.length,accepted?1:0);assert.equal(ui.calls.length,0);
  if(accepted){assert.equal(calls[0].action,'initializeDesktopRuntime');assert.match(calls[0].requestId,/^[0-9a-f-]{36}$/);}
 }
});
test('Antigravity saved history opens on demand without querying native controls',async()=>{
  const ui=fixture(),client={id:'antigravity',name:'Antigravity',kind:'desktop-profile',readOnly:true,enabled:false,installed:false,capabilities:{management:true}};
  ui.panel.clients=[client];
  ui.setHandler(async body=>{
    assert.equal(body.action,'antigravity-management');
    assert.equal(body.operation,'list');
    return {readOnly:true,enabled:false,surfaces:['app','ide','cli'].map(id=>({id,name:id,connected:false,historyAvailable:true,sessions:[{id:id+'-session',title:id}]}))};
  });
  ui.panel.renderClients();assert.equal(ui.calls.length,0);
  await ui.panel.manageClient(client);await new Promise(setImmediate);
  const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]');
  const [source,session]=root.querySelectorAll('select');
  assert.equal(session.value,'app-session');
  source.value='cli';await source.onchange();
  assert.equal(session.value,'cli-session');
  for(const label of ['应用模型','应用审批方式']){
    const button=root.querySelectorAll('button').find(b=>b.textContent===label);
    assert.equal(button.parent.hidden,true);assert.equal(button.disabled,true);
  }
  assert.equal(ui.calls.length,1);
});

test('Antigravity read-only management scopes the native catalog without enabling writes',async()=>{
  const ui=fixture(),client={id:'antigravity',name:'Antigravity',readOnly:true,enabled:false,capabilities:{management:true}};
  ui.panel.clients=[client];
  const surfaces=['app','cli'].map(id=>({id,name:id,connected:id==='app',historyAvailable:true,sessions:[{id:id+'-session',title:id}]}));
  ui.setHandler(async body=>{
    if(body.operation==='list')return {readOnly:true,enabled:false,surfaces};
    assert.equal(body.operation,'catalog');assert.equal(body.surface,'app');assert.equal(body.sessionId,'app-session');
    return {models:[{id:'app-only',name:'Native'}],cache:{identity:'account-a'},capabilities:{models:true}};
  });
  await ui.panel.manageClient(client);await new Promise(setImmediate);
  const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]');
  const model=root.querySelector('[aria-label="模型"]'),source=root.querySelector('[aria-label="会话来源"]');
  assert.ok(model.querySelectorAll('option').some(o=>o.value==='app-only'));
  model.value='app-only';model.onchange();
  for(const button of root.querySelectorAll('button').filter(b=>b.textContent.startsWith('应用'))){
    assert.equal(button.disabled,true);assert.equal(button.parent.hidden,true);await button.onclick();
  }
  source.value='cli';await source.onchange();
  assert.equal(model.querySelectorAll('option').some(o=>o.value==='app-only'),false);
  assert.deepEqual(ui.calls.map(call=>call.operation),['list','catalog']);
});

test('Tauri saves a verified local model without granting history or permission writes',async()=>{
  const ui=fixture(),client={id:'antigravity',name:'Antigravity',readOnly:true,enabled:false,capabilities:{management:true,localModelSettings:true}};
  ui.panel.clients=[client];
  let saved='',failed=false;
  ui.setHandler(async body=>{
    if(body.operation==='list')return {readOnly:true,enabled:false,surfaces:[{id:'app',name:'App',connected:true,historyAvailable:true,sessions:[{id:'app-session',title:'Fixture',archived:false}]}]};
    if(body.operation==='settings'){
      assert.equal(body.modelCatalogIdentity,'verified');assert.equal(body.surface,'app');assert.equal(body.sessionId,'app-session');
      saved=body.model;return {status:'accepted'};
    }
    assert.equal(body.operation,'catalog');
    if(failed)throw Error('offline');
    return {models:[{id:'a',name:'First'},{id:'b',name:'Second'}],currentModel:saved,cache:{identity:'verified'},capabilities:{models:true,localModelSettings:true}};
  });
  await ui.panel.manageClient(client);await new Promise(setImmediate);
  const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]');
  const model=root.querySelector('[aria-label="模型"]'),button=name=>root.querySelectorAll('button').find(b=>b.textContent===name);
  const save=button('应用模型');
  assert.equal(button('应用审批方式').hidden,true);assert.equal(save.parent.hidden,false);
  model.value='a';model.onchange();assert.equal(save.disabled,false);
  await save.onclick();assert.equal(saved,'a');assert.equal(model.value,'a');assert.equal(save.disabled,true);
  model.value='b';model.onchange();assert.equal(save.disabled,false);
  failed=true;await button('刷新模型').onclick();assert.equal(save.disabled,true);await save.onclick();
  assert.equal(ui.calls.filter(body=>body.operation==='settings').length,1);
});

test('Antigravity management edits only the selected source session without claiming accounts support',async()=>{
  const ui=fixture(),client={id:'antigravity',name:'Antigravity',enabled:true,installed:true,capabilities:{accounts:false,management:true}};ui.panel.clients=[client];
  const sources=['app','cli','ide'].map(id=>({id,name:id.toUpperCase(),historyAvailable:true,connected:id==='cli',sessions:[{id:id+'-session',title:id,model:'',permissionMode:'desktop'}]}));
  ui.setHandler(async body=>body.operation==='catalog'?{models:[{id:'cli-model',name:'CLI Model'}],cache:{identity:'cli-account'},capabilities:{models:true}}:{enabled:true,surfaces:sources,plugin:{active:true},permissionOptions:[{value:'desktop',label:'电脑端处理'},{value:'mobile-ask',label:'手机端审批'}]});
  await ui.panel.manageClient(client);await new Promise(setImmediate);const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]');assert.ok(root);
  const [source,session,model,effort,permission]=root.querySelectorAll('select'),buttons=root.querySelectorAll('button');
  assert.equal(source.value,'app');assert.equal(session.value,'app-session');assert.equal(model.disabled,true);
  const savePermission=buttons.find(b=>b.textContent==='应用审批方式');
  assert.equal(permission.parent.hidden,true);assert.equal(permission.disabled,true);assert.equal(savePermission.hidden,true);
  await savePermission.onclick();assert.equal(ui.calls.some(body=>body.operation==='access'),false);
  source.value='cli';await source.onchange();
  assert.equal(permission.parent.hidden,false);assert.equal(permission.disabled,false);assert.equal(savePermission.hidden,false);
  assert.equal(session.value,'cli-session');await buttons.find(b=>b.textContent==='刷新模型').onclick();
  assert.equal(ui.calls.at(-1).surface,'cli');assert.equal(ui.calls.at(-1).sessionId,'cli-session');model.value='cli-model';model.onchange();
  assert.equal(buttons.find(b=>b.textContent==='应用模型').disabled,false);
  source.value='ide';source.onchange();assert.equal(model.value,'');assert.equal(buttons.find(b=>b.textContent==='应用模型').disabled,true);
  assert.equal(ui.calls.some(body=>body.action==='accounts'),false);
});

test('Antigravity runtime actions follow the selected installation even without history',async()=>{
  const ui=fixture(),client={id:'antigravity',name:'Antigravity',enabled:true,installed:true,capabilities:{management:true}};
  ui.panel.clients=[client];let connected=false;
  ui.setHandler(async body=>{
    if(body.action==='antigravity-runtime'){connected=body.operation==='start';return {connected};}
    return {enabled:true,runtimes:[{id:'ide',connected}],surfaces:[{id:'ide',name:'IDE',connected,sessions:[]}]};
  });
  await ui.panel.manageClient(client);await new Promise(setImmediate);
  const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]');
  const start=root.querySelectorAll('button').find(n=>n.textContent==='启动 IDE');
  assert.equal(start.disabled,false);await start.onclick();
  assert.equal(start.textContent,'退出 IDE');
  assert.deepEqual(ui.calls.filter(v=>v.action==='antigravity-runtime'),[{action:'antigravity-runtime',surface:'ide',operation:'start'}]);
});
test('Antigravity management failures block stale configuration until an explicit reload',async()=>{
  const ui=fixture(),client={id:'antigravity',name:'Antigravity',capabilities:{management:true}};ui.panel.clients=[client];
  ui.setHandler(async()=>{throw Error('配置读取失败');});await ui.panel.manageClient(client);await new Promise(setImmediate);
  const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]');assert.equal(root.querySelector('[role="alert"]').textContent,'配置读取失败');
  assert.equal(root.querySelectorAll('button').find(b=>b.textContent==='应用模型').disabled,true);
  assert.equal(root.querySelectorAll('button').find(b=>b.textContent==='应用审批方式').disabled,true);
});

test('first Claude setup guides both permissions without launching, trusting or copying the connector',async()=>{
  const ui=fixture(),workspace='/Users/fixture/本地文稿/想法/claude';
  ui.panel.clients=[{id:'claude',installed:true,enabled:true,connected:false}];ui.panel.connectionValue={claudeWorkspace:workspace};
  let granted=false;
  ui.setHandler(async body=>body.action==='claude-prerequisites'?{supported:true,platform:'darwin',workspace,gatewayRunning:false,accessibility:{setupState:(granted||=body.requestPermission===true)?'ready':'needs-permission'}}:{copied:true});
  await ui.panel.showClaudeSetup(true);const dialog=ui.document.body.children[0],buttons=dialog.children.at(-1).children;
  assert.equal(dialog.open,true);assert.equal(dialog.children[5].textContent,workspace);assert.equal(buttons[3].disabled,true);
  assert.deepEqual(JSON.parse(JSON.stringify(ui.calls)),[{action:'claude-prerequisites'}]);
  await ui.panel.showClaudeSetup(true);assert.equal(ui.document.body.children.length,1);
  await buttons[0].onclick();assert.equal(ui.calls.at(-1).requestPermission,true);assert.match(dialog.children[2].textContent,/已授权/);assert.equal(buttons[3].disabled,true,'public gateway must still be started explicitly');
  await buttons[1].onclick();assert.equal(ui.calls.at(-1).action,'copy-claude-workspace');
  buttons[4].onclick();assert.equal(ui.document.body.children.length,0);assert.equal(ui.panel.choosingClient,null);
  await ui.panel.showClaudeSetup(true);assert.equal(ui.document.body.children.length,0);
  assert.equal(ui.storage.get('claude:setup-guide:'+workspace),'seen');
  await ui.panel.showClaudeSetup();assert.equal(ui.document.body.children.length,1,'manual entry remains available');
  assert.ok(ui.calls.every(call=>['claude-prerequisites','copy-claude-workspace'].includes(call.action)));
});

test('English Claude preparation stays translated and initialization keeps the foreground confirmation',async()=>{
  const ui=fixture();ui.english();ui.panel.clients=[{id:'claude',installed:true,enabled:true,connected:false}];ui.panel.connectionValue={claudeWorkspace:'/fixture'};
  ui.setHandler(async()=>({supported:true,platform:'win32',workspace:'/fixture',gatewayRunning:true,developerMode:true,accessibility:{setupState:'not-required'}}));
  await ui.panel.showClaudeSetup();const dialog=ui.document.body.children[0],buttons=dialog.children.at(-1).children;
  assert.equal(buttons[0].hidden,true);assert.equal(buttons[3].disabled,false);
  for(const child of [...dialog.children,...buttons])assert.doesNotMatch(child.textContent,/[\u4e00-\u9fff]/);
  ui.setInitializeChoice(false);buttons[3].onclick();await Promise.resolve();
  assert.deepEqual(ui.initializations,['claude']);assert.equal(ui.calls.some(call=>call.action==='connect-claude'),false);
});

test('local Claude initialization uses the original trust dialog and confirmation with the gateway off',async()=>{
  const ui=fixture(),client={id:'claude',installed:true,enabled:true,connected:false,localDesktop:true,setupStatus:'needs-initialization'};
  ui.panel.clients=[client];ui.panel.gatewayRunning=false;ui.panel.connectionValue={claudeWorkspace:'/fixture'};
  let developerMode=false;
  ui.setHandler(async()=>({supported:true,platform:'win32',workspace:'/fixture',gatewayRunning:false,localDesktop:true,developerMode}));
  const row=ui.panel.homeClientView(client);
  assert.equal(row.actions[0].id,'setup-claude');
  await row.actions[0].run();
  const buttons=ui.document.body.children[0].children.at(-1).children;
  assert.equal(buttons[3].disabled,true);
  developerMode=true;await buttons[2].onclick();assert.equal(buttons[3].disabled,false);
  ui.setInitializeChoice(false);buttons[3].onclick();await Promise.resolve();
  assert.deepEqual(ui.initializations,['claude']);
  assert.equal(ui.calls.some(call=>call.action==='connect-claude'),false);
  assert.equal(ui.panel.homeClientView({...client,localDesktop:false}).actions.length,0);
  assert.equal(ui.panel.homeClientView({...client,connected:true}).status,'已连接');
});

test('connected and unsupported Claude do not interrupt startup with a setup dialog',async()=>{
  for(const extra of [{connected:true},{installed:false},{setupStatus:'unsupported'}]){
    const ui=fixture();ui.panel.clients=[{id:'claude',installed:true,enabled:true,...extra}];ui.panel.connectionValue={claudeWorkspace:'/fixture'};
    await ui.panel.showClaudeSetup(true);assert.equal(ui.calls.length,0);assert.equal(ui.document.body.children.length,0);
  }
});

test('DSH directory refresh targets its field after real account forms are inserted',async()=>{
  assert.match(fs.readFileSync(path.join(__dirname,'../desktop/index.html'),'utf8'),/<input[^>]*data-deepseek-home/);
  const ui=fixture({accounts:true}),name=ui.panel.ensureAccountPanel('deepseek').nameInput;
  const apiName=ui.panel.accountPanels.deepseek.editName.input;assert.equal(ui.root.querySelector('input'),apiName,'an account editor still precedes the advanced directory');apiName.value='API draft';
  name.value='Saved access';await ui.panel.refresh();assert.equal(ui.input.value,'/fixture');assert.equal(name.value,'Saved access');assert.equal(apiName.value,'API draft');
  ui.input.value='/editing';ui.document.activeElement=ui.input;await ui.panel.refresh();assert.equal(ui.input.value,'/editing');
});

test('desktop progress overrides stale process and configuration snapshots and allows an explicit retry',async()=>{
 const ui=fixture(),client={id:'deepseek',name:'DSH',enabled:true,installed:true,selectable:true,configured:true,running:false,connected:false,connectionState:'connecting',reason:'Harness 已启动，正在等待桌面连接'};ui.panel.clients=[client];ui.panel.renderClients();
 assert.match(ui.text(),/正在连接，请稍候/);assert.doesNotMatch(ui.text(),/应用未运行/);assert.equal(ui.all().find(node=>node.attributes.role==='status').attributes['aria-busy'],'true');
 ui.english();assert.doesNotMatch(ui.text(),/[\u4e00-\u9fff]/);assert.match(ui.text(),/Connecting, please wait/);
 Object.assign(client,{connectionState:'timeout',retryable:true,reason:'Harness 连接超时，请检查桌面应用后重试接入'});ui.panel.renderClients();assert.match(ui.text(),/Connection timed out/);
 ui.setHandler(async()=>({clients:[{...client,connectionState:'connecting',retryable:false}]}));await ui.all().find(node=>node.textContent==='Retry connection').onclick();assert.equal(ui.calls[0].action,'toggle-client');assert.equal(ui.calls[0].enabled,true);assert.equal(ui.calls[0].provider,'deepseek');
});

test('desktop fast polling is limited to visible startup states and deduplicates active reads',async()=>{
 const ui=fixture();ui.panel.clients=[{id:'deepseek',enabled:true,connectionState:'connecting'}];let finish;ui.setHandler(()=>new Promise(resolve=>finish=resolve));const pending=ui.panel.pollClients(true);const duplicate=ui.panel.pollClients(true);assert.equal(ui.calls.length,1);
 finish({clients:[{id:'deepseek',enabled:true,connectionState:'connected',connected:true}]});await Promise.all([pending,duplicate]);await ui.panel.pollClients(true);assert.equal(ui.calls.length,1);
 ui.panel.clients[0].connectionState='starting';ui.panel.clients[0].connected=false;ui.document.hidden=true;await ui.panel.pollClients(true);assert.equal(ui.calls.length,1);ui.document.hidden=false;ui.nodes['clients-page'].hidden=true;await ui.panel.pollClients(true);assert.equal(ui.calls.length,1);
});

test('desktop steady client checks observe external starts and exits without profile writes',async()=>{
 const ui=fixture();let running=false;
 ui.setHandler(async()=>({clients:[{id:'codex',name:'Codex',installed:true,enabled:true,running,connected:running}]}));
 await ui.panel.refreshClients();assert.equal(ui.panel.clients[0].running,false);
 assert.equal(ui.panel.pollInterval,15000,'native processes can change without a profile-file event');
 running=true;await ui.poll();assert.equal(ui.panel.clients[0].running,true);
 running=false;await ui.poll();assert.equal(ui.panel.clients[0].running,false);
 assert.ok(ui.calls.every(body=>body.action==='clients'&&body.refresh===false));
 assert.equal(ui.timers.filter(Boolean).length,1,'steady checks share the existing client timer');
 ui.document.hidden=true;ui.panel.syncPolling();assert.equal(ui.timers.filter(Boolean).length,0);
 ui.document.hidden=false;ui.nodes['clients-page'].hidden=true;ui.panel.syncPolling();assert.equal(ui.timers.filter(Boolean).length,0);
});

test('hidden desktop client checks do not restart their shared timer after a late read',async()=>{
 const ui=fixture();ui.panel.clients=[{id:'codex',enabled:true,running:false}];ui.panel.renderClients();
 let finish;ui.setHandler(()=>new Promise(resolve=>finish=resolve));const first=ui.poll(),duplicate=ui.poll();
 assert.equal(ui.calls.length,1,'steady ticks share the pending status read');
 ui.document.hidden=true;ui.panel.syncPolling();assert.equal(ui.timers.filter(Boolean).length,0);
 finish({clients:[{id:'codex',enabled:true,running:true}]});await Promise.all([first,duplicate]);
 assert.equal(ui.timers.filter(Boolean).length,0,'a response received while hidden cannot resume probing');
});

test('desktop pending inventory preserves displayed rows and polls until a ready snapshot',async()=>{
 const ui=fixture(),cached=[{id:'codex',name:'Codex',enabled:true,connected:true}];ui.panel.clients=cached;ui.panel.renderClients();
 ui.setHandler(async()=>({clients:[],pending:true}));await ui.panel.refreshClients();
 assert.equal(ui.panel.clients,cached);assert.match(ui.text(),/Codex/);assert.equal(ui.panel.pollInterval,2000);
 await ui.panel.pollClients(true);assert.equal(ui.calls.length,2,'pending inventory permits the fast poll even without a waiting client');
 const ready=[{id:'deepseek',name:'DSH',enabled:true,connected:true}];ui.setHandler(async()=>({clients:ready,pending:false}));await ui.poll();
 assert.equal(ui.panel.clients,ready);assert.match(ui.text(),/DSH/);assert.doesNotMatch(ui.text(),/Codex/);assert.equal(ui.panel.pollInterval,15000);
});

test('desktop cold pending inventory starts fast polling without inventing client rows',async()=>{
 const ui=fixture();ui.setHandler(async()=>({clients:[],pending:true}));await ui.panel.refreshClients();
 assert.equal(ui.panel.clients.length,0);assert.equal(ui.panel.pollInterval,2000);
 ui.setHandler(async()=>({clients:[],pending:false}));await ui.poll();assert.equal(ui.panel.pollInterval,15000);
});

test('desktop inventory failures preserve cached rows and manual refresh can clear the error',async()=>{
 for(const reject of [false,true]){
  const ui=fixture(),cached=[{id:'codex',name:'Codex',enabled:true,connected:true}];ui.panel.clients=cached;
  ui.setHandler(async()=>{if(reject)throw Error('inventory unavailable');return {clients:[],pending:false,refreshError:'inventory unavailable'};});
  await ui.panel.refreshClients();assert.equal(ui.panel.clients,cached);assert.match(ui.text(),/Codex/);assert.match(ui.nodes['client-scan-status'].textContent,/inventory unavailable/);assert.equal(ui.panel.pollInterval,15000);
  ui.setHandler(async()=>({clients:cached,pending:true}));await ui.panel.refreshClients(true);assert.equal(ui.calls.at(-1).refresh,true);assert.equal(ui.panel.pollInterval,2000);assert.doesNotMatch(ui.nodes['client-scan-status'].textContent,/inventory unavailable/);
  ui.setHandler(async()=>({clients:cached,pending:false}));await ui.poll();assert.equal(ui.panel.pollInterval,15000);assert.doesNotMatch(ui.nodes['client-scan-status'].textContent,/inventory unavailable/);
 }
});

test('successful inventory refresh publishes the client list once after the read latch clears',async()=>{
  const ui=fixture(),renders=[],render=ui.panel.renderClients.bind(ui.panel);
  ui.panel.renderClients=()=>{renders.push(!!ui.panel.clientsLoading);render();};
  ui.setHandler(async()=>({clients:[{id:'codex',name:'Codex',installed:true,enabled:true}],inventoryAvailable:true}));
  await ui.panel.refreshClients();
  assert.deepEqual(renders,[false]);assert.match(ui.text(),/Codex/);
});

test('DeepSeek wallet follows an owner change even when the active public ID is reused',async()=>{
  const ui=fixture(),panel=ui.panel;
  let owner='old';
  ui.setHandler(async ({operation})=>{
    const changed=operation==='details'&&owner==='old';
    if(changed)owner='new';
    const usage=operation==='details'?{balance:{wallets:[{currency:changed?'USD':'JPY',remaining:changed?5:89}]}}:undefined;
    return {activeIds:['live'],modelCatalogIdentity:owner,capabilities:{quota:true},
      accounts:[{id:'live',kind:'official',usage},{id:'spare',kind:'official'}]};
  });
  panel.gatewayRunning=true;
  panel.clients=[{id:'deepseek',installed:true,enabled:true,connected:true}];
  panel.renderClients();await new Promise(setImmediate);
  assert.match(ui.text(),/JPY 89/);assert.doesNotMatch(ui.text(),/USD 5/);
  assert.deepEqual(ui.calls.map(({operation,id,refresh})=>[operation,id,refresh]),[
    ['list',undefined,undefined],['details','live',false],['list',undefined,undefined],['details','live',false],
  ]);
});

test('DeepSeek home queries active wallets per entry, ignores late replies and waits for fresh inventory',async()=>{
 const ui=fixture({accounts:true}),panel=ui.panel,entries=['b','c'].map(id=>'deepseek:'+id.repeat(32));
 const clients=['deepseek',...entries].map(id=>({id,family:'deepseek',kind:id==='deepseek'?undefined:'desktop-profile',
   installed:true,configured:true,enabled:id==='deepseek',connected:false,setupStatus:'restart-required',capabilities:{accounts:true}}));
 const tick=()=>new Promise(setImmediate),route=({entry,operation,id})=>[entry||'default',operation,id].filter(Boolean).join('/'),
   text=id=>panel.homeSlot(id).querySelectorAll('.is-balance').map(node=>node.textContent);
 let release,amounts=[0,42,7];
 ui.setHandler(async ({entry,id,refresh})=>{
   const i=entry?entries.indexOf(entry)+1:0,activeIds=entry?['live']:['live','other'];
   const result={activeIds,modelCatalogIdentity:entry,capabilities:{quota:true},accounts:[...activeIds,'saved'].map(key=>({
     id:key,kind:'official',...(key===id||id==='other'&&key==='live'?{usage:{status:'ready',checkedAt:Date.now()/1000,
       balance:{wallets:[key==='other'?{currency:'EUR',remaining:3.5}:{currency:'USD',remaining:amounts[i]}]}}}:{})
   }))};
   return refresh&&entry===entries[0]?new Promise(resolve=>release=()=>resolve(result)):result;
 });
 panel.gatewayRunning=true;panel.clients=clients;panel.renderClients();assert.deepEqual(ui.calls,[]);
 clients.forEach(row=>Object.assign(row,{enabled:true,connected:true,setupStatus:'ready',connectionState:'connected'}));
 panel.renderClients();await tick();
 assert.deepEqual(ui.calls.map(route).sort(),['default/details/other',...['default',...entries].flatMap(id=>[id+'/details/live',id+'/list'])].sort());
 assert.deepEqual(clients.map(row=>text(row.id)),[['USD 0','EUR 3.5'],['USD 42'],['USD 7']]);
 const button=panel.homeSlot(entries[0]).querySelector('button'),pending=button.onclick();await button.onclick();
 assert.ok(panel.homeSlot(entries[0]).querySelector('button')===button,'a pending wallet read keeps its button');
 assert.equal(panel.homeSlot(entries[0]).querySelector('button').disabled,true);
 ui.nodes['clients-page'].hidden=true;panel.resumeHomeWallets();
 amounts=[0,17,7];ui.nodes['clients-page'].hidden=false;panel.resumeHomeWallets();await tick();
 release();await pending;
 assert.deepEqual(entries.map(text),[['USD 17'],['USD 7']]);
 assert.deepEqual(ui.calls.filter(r=>r.refresh).map(route),[entries[0]+'/details/live']);

 const mark=ui.calls.length;panel.resetHomeWallets();panel.renderClients();
 assert.ok(clients.every(row=>!panel.homeSlot(row.id)));assert.equal(ui.calls.length,mark);
 panel.applyClientSnapshot({clients,pending:false});panel.renderClients();await tick();
 assert.deepEqual(entries.map(text),[['USD 17'],['USD 7']]);
 ui.nodes['clients-page'].className='configuration-open';ui.calls.length=0;
 await panel.manageClient(clients[1]);await tick();
 assert.deepEqual(ui.calls.map(route).sort(),['details/live','details/saved','list'].map(path=>entries[0]+'/'+path));
});

test('desktop pending cached inventory cannot confirm an uncertain write but continues its status refresh',async()=>{
 const ui=fixture(),cached=[{id:'codex',name:'Codex',installed:true,enabled:false,running:false}];ui.panel.clients=cached;
 ui.panel.operationFailures=new Map([['codex',{action:'disable',uncertain:true,message:'awaiting result'}]]);
 for(const state of [{pending:true},{pending:false,refreshError:'inventory unavailable'}]){
  ui.setHandler(async()=>({clients:cached,...state}));await ui.panel.refreshClients(true);assert.equal(ui.panel.hasUncertain(),true,'cached inventory is not fresh evidence of the write outcome');
 }
 ui.setHandler(async()=>({clients:cached,pending:true}));await ui.panel.refreshClients(true);const count=ui.calls.length;
 ui.setHandler(async()=>({clients:cached,pending:false}));await ui.poll();assert.equal(ui.calls.length,count+1);assert.equal(ui.calls.at(-1).action,'clients');assert.equal(ui.panel.hasUncertain(),false);assert.equal(ui.panel.pollInterval,15000);
});

test('DSH directory picker and plugin actions never use the account name field',async()=>{
  const ui=fixture({accounts:true}),name=ui.panel.ensureAccountPanel('deepseek').nameInput;name.value='Saved access';
  const selected='F:\\Harness 数据\\profile';ui.setChosen(selected);await ui.choose.onclick();
  assert.equal(ui.input.value,selected);assert.equal(name.value,'Saved access');
  for(const action of ['install-deepseek','remove-deepseek']){ui.input.value=' '+selected+' ';await ui.panel.action(action);assert.equal(ui.calls.find(call=>call.action===action).home,selected);assert.equal(name.value,'Saved access');}
});
test('scan discovers clients without connecting apps and ignores duplicate scans',async()=>{
  const ui=fixture();let finish;
  ui.setHandler(body=>body.action==='scan'?new Promise(resolve=>finish=resolve):Promise.resolve(body.action==='status'?{backends:{}}:{clients:[]}));
  const pending=ui.panel.scan();await ui.panel.scan();assert.equal(ui.calls.length,1);assert.equal(ui.calls[0].action,'scan');assert.equal(ui.calls[0].setup,false);assert.ok(ui.nodes['refresh-clients'].disabled);
  finish({clients:[]});await pending;assert.equal(ui.nodes['refresh-clients'].disabled,false);assert.deepEqual(ui.calls.map(c=>c.action),['scan','status']);
});
test('Claude unknown-state quit is a separate explicitly confirmed desktop action',async()=>{
  const ui=fixture(),client={id:'claude',name:'Claude',installed:true,configured:true,connected:false,enabled:true,running:true,canConfirmQuit:true,reason:'连接已断开'};
  ui.panel.clients=[client];ui.panel.renderClients();
  ui.setHandler(async body=>body.action==='claude-quit-preview'?{token:'fixture-preview',canQuit:true,requiresUnknownConfirmation:true}:body.action==='status'?{backends:{}}:{clients:[client]});
  ui.confirm(false);await ui.all().find(n=>n.textContent==='退出 Claude…').onclick();
  assert.ok(ui.prompts[0].includes('可能中断'));assert.match(ui.prompts[0],/重新启动 Claude Desktop 后，初始化连接需要电脑处于解锁状态/);assert.equal(ui.calls.some(c=>c.action==='claude-quit-confirm'),false);assert.equal(client.enabled,true);
  ui.confirm(true);await ui.all().find(n=>n.textContent==='退出 Claude…').onclick();
  const value=ui.calls.find(c=>c.action==='claude-quit-confirm');assert.equal(value.token,'fixture-preview');assert.equal(value.confirmed,true);assert.equal(value.acknowledgeUnknown,true);
  assert.equal(ui.calls.some(c=>['toggle-client','restart-claude','connect-claude'].includes(c.action)),false);
});
test('the separate desktop Claude quit confirmation includes the unlock warning in English',async()=>{
  for(const requiresUnknownConfirmation of [false,true]){
    const ui=fixture(),client={id:'claude',name:'Claude',installed:true,connected:false,enabled:true,running:true,canConfirmQuit:true};ui.english();ui.panel.clients=[client];ui.panel.renderClients();
    ui.setHandler(async body=>body.action==='claude-quit-preview'?{token:'fixture-preview',canQuit:true,requiresUnknownConfirmation}:body.action==='status'?{backends:{}}:{clients:[client]});ui.confirm(false);await ui.panel.quitClaude();
    assert.equal(ui.prompts.length,1);assert.match(ui.prompts[0],/After restarting Claude Desktop.*computer to be unlocked/);assert.doesNotMatch(ui.prompts[0],/[\u4e00-\u9fff]/);assert.equal(ui.calls.some(c=>c.action==='claude-quit-confirm'),false);
    if(requiresUnknownConfirmation)assert.match(ui.prompts[0],/interrupt/i);
  }
});
test('Claude known busy tasks never receive the unknown-state quit confirmation',async()=>{
  const ui=fixture();ui.panel.clients=[{id:'claude',name:'Claude',installed:true,connected:false,enabled:true,running:true,canConfirmQuit:true}];ui.panel.renderClients();
  ui.setHandler(async body=>body.action==='claude-quit-preview'?{token:'fixture-preview',canQuit:false,busy:true}:body.action==='status'?{backends:{}}:{clients:ui.panel.clients});
  await ui.all().find(n=>n.textContent==='退出 Claude…').onclick();assert.equal(ui.prompts.length,0);assert.equal(ui.calls.some(c=>c.action==='claude-quit-confirm'),false);assert.ok(ui.errors.some(x=>x.includes('任务运行')));
});
test('Claude desktop blockers retain their own labels and allow cancelling pending connection',async()=>{
  for(const [setupStatus,label] of [['needs-screen-saver','等待退出屏保'],['needs-unlock','等待解锁'],['needs-desktop','等待桌面恢复']])for(const running of [true,false]){
    const ui=fixture(),client={id:'claude',name:'Claude',installed:true,configured:true,connected:false,enabled:true,running,setupStatus,reason:'waiting reason'};ui.panel.clients=[client];ui.panel.renderClients();
    assert.match(ui.text(),new RegExp(label));ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[client]});await ui.all().find(n=>n.textContent==='取消连接').onclick();assert.equal(ui.calls[0].action,'cancel-claude');
  }
});
test('installed but unsupported Claude is never shown as connected or switchable; original icons remain',()=>{
  const ui=fixture();ui.english();ui.panel.clients=[{id:'claude',name:'Claude',installed:true,configured:false,connected:false,enabled:false,setupStatus:'unsupported',reason:'此版本 Claude Desktop 限制自动接入，暂时无法连接'}];ui.panel.renderClients();
  assert.match(ui.text(),/Automatic access unavailable/);assert.doesNotMatch(ui.text(),/[\u4e00-\u9fff]/);assert.match(ui.text(),/restricts automatic access/);assert.ok(ui.all().find(n=>n.tag==='input').disabled);assert.equal(ui.all().find(n=>n.tag==='img').src,'../web/client-icons/claude.png');
});
test('an offline read failure preserves established configuration instead of inventing unconfigured rows',async()=>{
  const ui=fixture(),clients=[{id:'codex',name:'Codex',configured:true,connected:false,enabled:true,reason:'接入配置已就绪'}];ui.panel.clients=clients;ui.panel.renderClients();ui.setHandler(async()=>{throw Error('read unavailable');});await ui.panel.refreshClients();
  assert.equal(ui.panel.clients,clients);assert.match(ui.text(),/Codex/);assert.match(ui.nodes['client-scan-status'].textContent,/read unavailable/);
});
test('failed automatic scan reports failure, then can recover through the same rescan control',async()=>{
  const ui=fixture();ui.setHandler(async body=>{if(body.action==='scan')throw Error('setup failed');return body.action==='status'?{backends:{}}:{clients:[]};});await ui.panel.scan(true);
  assert.deepEqual(ui.errors,['setup failed']);assert.equal(ui.nodes['refresh-clients'].disabled,false);assert.match(ui.nodes['client-scan-status'].textContent,/setup failed/);
  ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[]});await ui.nodes['refresh-clients'].onclick();assert.equal(ui.panel.scanError,false);
  assert.equal(ui.nodes['client-scan-status'].textContent,'');assert.match(ui.errors.at(-1),/扫描完成/);
});

test('DSH restart button requires explicit confirmation and never starts the public gateway',async()=>{
  const ui=fixture(),clients=[{id:'deepseek',name:'DSH',installed:true,configured:false,connected:false,enabled:true,selectable:true,setupStatus:'restart-required',reason:'请结束当前任务后重启 Harness 完成接入'}];
  ui.panel.clients=clients;ui.panel.renderClients();ui.confirm(false);await ui.all().find(n=>n.textContent==='重启并接入').onclick();assert.equal(ui.calls.length,0);assert.equal(ui.prompts.length,1);
  ui.confirm(true);ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients});await ui.all().find(n=>n.textContent==='重启并接入').onclick();assert.equal(ui.calls[0].action,'restart-deepseek');assert.equal(ui.calls.some(c=>c.action==='start'),false);assert.ok(ui.errors.includes('正在等待 Harness 连接'));
});
test('DSH first-open action triggers a follow-up scan and uses no manual directory',async()=>{
  const ui=fixture(),clients=[{id:'deepseek',name:'DSH',installed:true,configured:false,connected:false,enabled:true,selectable:true,setupStatus:'needs-first-launch',reason:'请先打开 Harness 完成首次设置，再重新扫描'}];
  ui.panel.clients=clients;ui.panel.renderClients();ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients});await ui.all().find(n=>n.textContent==='打开并接入').onclick();
  assert.equal(ui.calls[0].action,'connect-deepseek');assert.equal(ui.calls[0].home,undefined);assert.equal(ui.calls.some(c=>c.action==='scan'&&c.setup===false),true);
});

test('Claude setup exposes native permission and developer confirmation without enabling an unverified connection',async()=>{
  const ui=fixture();ui.english();const client={id:'claude',name:'Claude',installed:true,configured:false,connected:false,enabled:true,selectable:true,connectionState:'needs-initialization',setupStatus:'needs-permission',reason:'请在系统设置中允许 Claude 连接组件使用辅助功能，授权后会继续连接'};
  ui.panel.clients=[client];ui.panel.renderClients();
  assert.match(ui.text(),/Permission required/);assert.doesNotMatch(ui.text(),/[\u4e00-\u9fff]/);assert.equal(ui.all().find(n=>n.tag==='input').disabled,false);
  ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[client]});await ui.all().find(n=>n.textContent==='Authorize & connect').onclick();assert.equal(ui.calls[0].action,'connect-claude');
  client.setupStatus='needs-developer-mode';client.reason='请确认 Claude 的开发者模式提示，完成后会继续连接';ui.panel.renderClients();
  assert.match(ui.text(),/Developer mode confirmation required/);assert.doesNotMatch(ui.text(),/[\u4e00-\u9fff]/);
  await ui.all().find(n=>n.textContent==='Retry initialization').onclick();assert.ok(ui.calls.some(c=>c.action==='connect-claude'));
  client.connectionState=client.setupStatus='connecting';ui.panel.renderClients();await ui.all().find(n=>n.textContent==='Cancel connection').onclick();assert.ok(ui.calls.some(c=>c.action==='cancel-claude'));
});

test('disabled desktop clients do not offer setup, even when a sibling entry is enabled',async()=>{
  for(const id of ['codex','claude','zcode','deepseek']){
    const ui=fixture(),client={id,name:id,installed:true,configured:true,enabled:false,connected:false,canInitializeDesktop:true,
      pipeSupported:true,setupStatus:id==='deepseek'?'restart-required':'needs-initialization',reason:'请点击初始化连接'};
    if(id==='claude')Object.assign(client,{enabled:true,nativeEnabled:false,entries:[{id:'wsl:other',kind:'wsl-claude-cli',name:'Claude Code',enabled:true,connected:true}]});
    ui.panel.clients=[client];ui.panel.connectionValue={claudeWorkspace:'/fixture'};ui.panel.renderClients();
    const view=ui.panel.homeClientView(ui.panel.managementClients()[0]);
    assert.equal(view.status,'未启用',id);assert.equal(view.toggleDisabled,false,id);assert.equal(view.toggleTitle,'',id);
    assert.deepEqual(Array.from(view.actions,a=>a.id),[],id);
    if(id==='claude'){
      assert.equal(ui.statuses.claude.textContent,'未启用');
      client.connectionState='idle';client.setupStatus='needs-unlock';
      const dormant=ui.panel.homeClientView(ui.panel.managementClients()[0]);
      assert.equal(dormant.statusBusy,'false');assert.equal(dormant.actions.length,0);
      await ui.panel.showClaudeSetup();await ui.panel.action('connect-claude');
    }
    assert.deepEqual(ui.calls,[]);assert.deepEqual(ui.initializations,[]);
  }
});

test('Claude recovery uses a single initialization action and keeps foreground confirmation on click',async()=>{
  const ui=fixture();const client={id:'claude',name:'Claude',installed:true,configured:true,connected:false,running:false,enabled:true,setupStatus:'needs-initialization',reason:'Claude 未恢复已有连接；请点击“初始化连接”。初始化会使用电脑前台，请保持桌面可交互。'};
  ui.panel.clients=[client];ui.panel.renderClients();ui.panel.renderScan();
  assert.match(ui.text(),/尚未连接/);assert.doesNotMatch(ui.text(),/需要初始化连接|初始化会使用电脑前台|连接失败/);
  ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[client]});await ui.poll();
  assert.equal(ui.calls.some(call=>call.action==='connect-claude'),false);
  await ui.all().find(node=>node.tag==='button'&&node.textContent==='初始化连接').onclick();assert.ok(ui.calls.some(call=>call.action==='connect-claude'));assert.deepEqual(ui.initializations,['claude']);
  ui.english();assert.match(ui.text(),/Not connected/);assert.doesNotMatch(ui.text(),/Connection initialization required|Initialization uses the foreground window|[\u4e00-\u9fff]/);
});

test('desktop ZCode access switch stays separate from private-pipe initialization',async()=>{
 const ui=fixture(),client={id:'zcode',name:'ZCode',configured:true,installed:true,enabled:false,canInitializeDesktop:true,pipeSupported:true,initializationMode:'private-pipe'};
 ui.panel.clients=[client];ui.panel.renderClients();ui.setHandler(async()=>({clients:[{...client,enabled:true}]}));
 await ui.panel.toggleClient('zcode',true);
 const writes=()=>ui.calls.filter(call=>call.action==='toggle-client');
 assert.equal(writes().length,1);assert.equal(writes()[0].initializeDesktop,undefined);assert.deepEqual(ui.initializations,[]);
 ui.setInitializeChoice(false);await ui.all().find(node=>node.tag==='button'&&node.textContent==='初始化连接').onclick();
 assert.equal(writes().length,1);assert.deepEqual(ui.initializations,['zcode']);
 ui.panel.operationFailures=new Map([['zcode',{action:'initialize',uncertain:false}]]);ui.setInitializeChoice(true);
 await ui.panel.retryOperation('zcode');assert.equal(writes().at(-1).initializeDesktop,true);assert.equal(writes().at(-1).provider,'zcode');
});

test('failed ZCode enable keeps initialization reachable and retry requests consent',async()=>{
 for(const uncertain of [false,true]){
  const ui=fixture(),client={id:'zcode',name:'ZCode',configured:true,installed:true,enabled:true,canInitializeDesktop:true,pipeSupported:true,connectionMode:'private-pipe',setupStatus:'needs-initialization'};
  ui.panel.clients=[client];ui.panel.operationFailures=new Map([['zcode',{action:'enable',uncertain,message:'Initialize local connection first',connectionMode:'private-pipe'}]]);
  ui.setHandler(async()=>({clients:[client]}));ui.panel.renderClients();
  const initialize=ui.all().find(node=>node.tag==='button'&&node.textContent==='初始化连接');
  assert.equal(!!initialize,!uncertain);
  if(uncertain){await ui.panel.retryOperation('zcode');assert.equal(ui.initializations.length,0);assert.equal(ui.calls.length,0);continue;}
  ui.setInitializeChoice(false);await ui.panel.retryOperation('zcode');assert.deepEqual(ui.initializations,['zcode']);assert.equal(ui.calls.length,0);
  ui.setInitializeChoice({connectionMode:'private-pipe'});await initialize.onclick();
  const writes=ui.calls.filter(call=>call.action==='toggle-client');assert.equal(writes.length,1);assert.equal(writes[0].initializeDesktop,true);assert.equal(writes[0].connectionMode,'private-pipe');
 }
});

test('retrying an official ZCode connection preserves its transport without local initialization',async()=>{
 const ui=fixture(),client={id:'zcode',name:'ZCode',configured:true,installed:true,enabled:true,canInitializeDesktop:true,pipeSupported:true,connectionMode:'private-pipe'};
 ui.panel.clients=[client];ui.panel.operationFailures=new Map([['zcode',{action:'enable',uncertain:false,connectionMode:'official-remote'}]]);
 ui.setHandler(async()=>({clients:[client]}));await ui.panel.retryOperation('zcode');
 const writes=ui.calls.filter(call=>call.action==='toggle-client');assert.equal(writes.length,1);assert.equal(writes[0].connectionMode,'official-remote');assert.equal(writes[0].initializeDesktop,undefined);assert.equal(ui.initializations.length,0);
});

test('desktop enabling and retrying Claude never submit initialization intent',async()=>{
  const ui=fixture(),client={id:'claude',name:'Claude',enabled:false,installed:true,configured:true,initializationMode:'foreground',setupStatus:'needs-initialization',connected:false};ui.panel.clients=[client];
  ui.setHandler(async()=>({clients:[{...client,enabled:true}]}));await ui.panel.toggleClient('claude',true);
  ui.panel.operationFailures=new Map([['claude',{action:'enable',uncertain:false,message:'retry'}]]);await ui.panel.retryOperation('claude');
  const writes=ui.calls.filter(call=>call.action==='toggle-client');assert.equal(writes.length,2);assert.ok(writes.every(call=>call.enabled&&!Object.hasOwn(call,'initializeDesktop')));assert.equal(ui.calls.some(call=>call.action==='connect-claude'),false);assert.equal(ui.initializations.length,0);
});

test('desktop Claude initialization and restart require a confirmed initialization choice',async()=>{
  for(const action of ['connect-claude','restart-claude'])for(const accepted of [false,true]){
    const ui=fixture(),client={id:'claude',name:'Claude',enabled:true,installed:true,configured:true,initializationMode:'foreground',setupStatus:'needs-initialization'};ui.panel.clients=[client];ui.setInitializeChoice(accepted);
    ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[client]});await ui.panel.action(action);
    assert.deepEqual(ui.initializations,['claude']);assert.equal(ui.calls.filter(call=>call.action===action).length,accepted?1:0);if(!accepted)assert.equal(ui.calls.length,0);
  }
});

test('desktop pending initialization choice blocks duplicate actions and stale status reads',async()=>{
  const ui=fixture(),client={id:'claude',name:'Claude',enabled:true,installed:true,configured:true,initializationMode:'foreground',setupStatus:'needs-initialization'};ui.panel.clients=[client];ui.setInitializeChoice('pending');let finishRead;
  ui.setHandler(()=>new Promise(resolve=>finishRead=resolve));const reading=ui.panel.refreshClients(),initializing=ui.panel.action('connect-claude');
  await ui.panel.action('connect-claude');await ui.panel.toggleClient('claude',true);await ui.panel.scan();await ui.panel.refreshClients();assert.equal(ui.calls.length,1);assert.equal(ui.initializations.length,1);
  finishRead({clients:[]});await reading;assert.equal(ui.panel.clients.length,1);ui.decideInitialize(false);await initializing;assert.equal(ui.calls.length,1);assert.equal(ui.panel.choosingClient,null);
});

test('Claude restart requires confirmation and connected clients no longer offer setup actions',async()=>{
  const ui=fixture(),client={id:'claude',name:'Claude',installed:true,configured:false,connected:false,enabled:true,selectable:true,setupStatus:'restart-required',reason:'未找到 Claude Console，请在结束当前任务后重启 Claude 再连接'};
  ui.panel.clients=[client];ui.panel.renderClients();ui.confirm(false);await ui.all().find(n=>n.textContent==='重启并接入').onclick();assert.equal(ui.calls.length,0);
  ui.confirm(true);ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[client]});await ui.all().find(n=>n.textContent==='重启并接入').onclick();assert.equal(ui.calls[0].action,'restart-claude');
  Object.assign(client,{configured:true,connected:true,enabled:true,setupStatus:'connected',reason:'桌面连接可用'});ui.panel.renderClients();assert.equal(ui.all().find(n=>n.tag==='input').disabled,false);assert.ok(!ui.all().some(n=>n.tag==='button'&&/连接|接入/.test(n.textContent)));
});

const clientState=reason=>({id:'claude',name:'Claude',installed:true,configured:false,connected:false,enabled:true,selectable:true,setupStatus:'failed',reason});
test('status invalidation keeps list and open detail on the same snapshot',async()=>{
  const ui=fixture();ui.panel.clients=[clientState('正在等待 Claude 连接')];ui.panel.renderClients();await ui.panel.refresh();
  ui.setHandler(async()=>({clients:[clientState('未收到 Claude 连接确认，请检查登录和目录信任后重试')]}));await ui.panel.readVisibleClients();
  assert.match(ui.text(),/未收到 Claude 连接确认/);assert.equal(ui.statuses.claude.textContent,'未收到 Claude 连接确认，请检查登录和目录信任后重试');
});
test('client discovery completion refreshes after an in-flight pending reply',async()=>{
  const ui=fixture(),ready=clientState('扫描完成后的连接状态');
  let finish;
  ui.setHandler(()=>ui.calls.length===1?new Promise(resolve=>{finish=resolve;}):Promise.resolve({clients:[ready]}));
  const first=ui.panel.refreshClients();
  const completion=ui.panel.readVisibleClients(true);
  assert.equal(ui.calls.length,1);
  finish({clients:[],pending:true});
  await Promise.all([first,completion]);
  assert.equal(ui.calls.length,2);
  assert.equal(ui.panel.clientsPending,false);
  assert.match(ui.text(),/扫描完成后的连接状态/);
});
test('concurrent status and client reads converge regardless of completion order',async()=>{
  for(const statusFirst of [true,false]){
    const ui=fixture();ui.panel.clients=[clientState('旧连接状态')];ui.panel.renderClients();let status,clients;
    ui.setHandler(body=>new Promise(resolve=>{if(body.action==='status')status=resolve;else clients=resolve;}));
    const readingStatus=ui.panel.refresh(),readingClients=ui.panel.refreshClients();
    if(statusFirst){status({backends:{claude:{connected:false}},claudeWorkspace:'/bridge/claude'});await readingStatus;clients({clients:[clientState('新的连接结果')]});await readingClients;}
    else{clients({clients:[clientState('新的连接结果')]});await readingClients;status({backends:{claude:{connected:false}},claudeWorkspace:'/bridge/claude'});await readingStatus;}
    assert.match(ui.text(),/新的连接结果/);assert.equal(ui.statuses.claude.textContent,'新的连接结果');
  }
});
test('late pre-scan client read cannot replace the scan result',async()=>{
  const ui=fixture(),current=clientState('扫描后的连接结果');let finishOld,clientReads=0;
  ui.setHandler(body=>body.action==='clients'?++clientReads===1?new Promise(resolve=>finishOld=resolve):Promise.resolve({clients:[current]}):Promise.resolve(body.action==='status'?{backends:{}}:{clients:[current]}));
  const reading=ui.panel.refreshClients(),scanning=ui.panel.scan();await Promise.resolve();finishOld({clients:[clientState('扫描前的旧结果')]});await Promise.all([reading,scanning]);
  assert.match(ui.text(),/扫描后的连接结果/);assert.doesNotMatch(ui.text(),/扫描前的旧结果/);assert.equal(ui.statuses.claude.textContent,current.reason);
});
test('changing language preserves the latest detail state through the global translation pass',()=>{
  const ui=fixture();ui.panel.clients=[clientState('未收到 Claude 连接确认，请检查登录和目录信任后重试')];ui.panel.renderClients();ui.english();ui.apply();
  assert.match(ui.statuses.claude.textContent,/No connection confirmation/);assert.doesNotMatch(ui.statuses.claude.textContent,/Checking|[\u4e00-\u9fff]/);
});
test('Claude diagnostics distinguish gateway communication and detected client data directories',async()=>{
  const ui=fixture();ui.setHandler(async()=>({backends:{claude:{connected:false,dataHome:'/actual/Claude'}},claudeWorkspace:'/bridge/desktop-sessions/claude'}));await ui.panel.refresh();
  assert.equal(ui.workspace.textContent,'/bridge/desktop-sessions/claude');assert.equal(ui.claudeHome.textContent,'/actual/Claude');assert.equal(ui.claudeData.hidden,false);
  ui.setHandler(async()=>({backends:{claude:{connected:false}},claudeWorkspace:'/bridge/desktop-sessions/claude'}));await ui.panel.refresh();assert.equal(ui.claudeData.hidden,true);assert.equal(ui.claudeHome.textContent,'');
  const html=fs.readFileSync(path.join(__dirname,'../desktop/index.html'),'utf8');assert.match(html,/data-i18n="网关通信目录"/);assert.match(html,/data-i18n="Claude 数据目录"/);
});
test('older status response cannot restore a stale diagnostic directory',async()=>{
  const ui=fixture(),pending=[];ui.setHandler(()=>new Promise(resolve=>pending.push(resolve)));const old=ui.panel.refresh(),latest=ui.panel.refresh();
  pending[1]({backends:{},claudeWorkspace:'/new/claude'});await latest;pending[0]({backends:{},claudeWorkspace:'/old/claude'});await old;assert.equal(ui.workspace.textContent,'/new/claude');
});
test('process quit starts after a choice, excludes duplicates and rolls back a refused quit',async()=>{
  const ui=fixture(),client={id:'claude',name:'Claude',configured:true,enabled:true,connected:true,reason:'桌面连接可用'};let reject;
  ui.panel.clients=[client];ui.setHandler(body=>body.action==='toggle-client'?new Promise((_,failed)=>reject=failed):Promise.resolve({clients:[client]}));
  const pending=ui.panel.toggleClient('claude',false);await Promise.resolve();
  assert.equal(ui.panel.clients[0].enabled,false);assert.match(ui.text(),/正在退出应用/);assert.ok(ui.all().find(n=>n.tag==='input').disabled);
  await ui.panel.toggleClient('claude',true);await ui.panel.scan();assert.equal(ui.calls.length,1);
  reject(Error('有任务运行或等待确认'));await pending;
  assert.equal(ui.panel.clients[0].enabled,true);assert.equal(ui.panel.busy,false);assert.equal(ui.all().find(n=>n.tag==='input').disabled,false);assert.deepEqual(ui.errors,['有任务运行或等待确认']);
});

test('desktop uncertain quit remains blocked after a failed read, then permits a confirmed retry',async()=>{
 const ui=fixture(),client={id:'claude',name:'Claude',enabled:true,configured:true,installed:true,connected:true,running:true};ui.panel.clients=[client];ui.panel.lifecycleTimeout=5;let finish,readable=false;
 ui.setHandler(body=>body.action==='toggle-client'?new Promise(resolve=>finish=resolve):readable?Promise.resolve({clients:[client]}):Promise.reject(Error('status offline')));
 await ui.panel.toggleClient('claude',false);assert.equal(ui.panel.busy,false);assert.equal(ui.panel.hasUncertain(),true);assert.equal(ui.panel.clients[0].connected,true);assert.match(ui.text(),/尚未确认/);assert.ok(ui.all().some(node=>node.textContent==='刷新状态'));const count=ui.calls.length;
 await ui.panel.retryOperation('claude');await ui.panel.pollClients();assert.equal(ui.calls.length,count);await ui.panel.refreshClients(true);assert.equal(ui.panel.hasUncertain(),true);
 readable=true;await ui.panel.refreshClients(true);assert.equal(ui.panel.hasUncertain(),false);finish({clients:[{...client,enabled:false,connected:false,running:false}]});await Promise.resolve();await Promise.resolve();assert.equal(ui.panel.clients[0].connected,true);
 ui.setChoice(null);await ui.all().find(node=>node.textContent==='重试退出').onclick();assert.equal(ui.choices.length,2);assert.equal(ui.calls.filter(call=>call.action==='toggle-client').length,1);
});

test('desktop lock status provides an explicit initialization retry while keeping existing connections usable',()=>{
 const ui=fixture();ui.panel.windowsSession={state:'locked',interactive:false};ui.panel.clients=[{id:'claude',name:'Claude',enabled:true,installed:true,configured:true,connected:false,initializationMode:'background',setupStatus:'needs-unlock',connectionState:'needs-initialization'}];ui.panel.renderClients();ui.panel.renderScan();assert.match(ui.text(),/电脑已锁定/);assert.match(ui.nodes['client-scan-status'].textContent,/后台服务继续运行/);assert.ok(ui.all().some(node=>node.textContent==='重试初始化'));
 ui.panel.clients[0].connected=true;ui.panel.renderClients();assert.equal(ui.all().find(node=>node.attributes.role==='status').textContent,'已连接');ui.panel.windowsSession={state:'unlocked',interactive:true};ui.panel.renderClients();assert.equal(ui.calls.length,0);
});

test('desktop restart, cancel and plugin timeouts require reconciliation and retry the original action',async()=>{
 for(const action of ['restart-deepseek','cancel-claude','install-deepseek','remove-deepseek']){
  const ui=fixture(),id=action.endsWith('-claude')?'claude':'deepseek',client={id,name:id,enabled:true,installed:true,configured:true,running:true,connected:true};ui.panel.clients=[client];ui.panel.lifecycleTimeout=5;let finish,readable=false;
  ui.setHandler(body=>body.action===action?new Promise(resolve=>finish=resolve):readable?Promise.resolve(body.action==='status'?{backends:{}}:{clients:[client]}):Promise.reject(Error('status offline')));
  await ui.panel.action(action);assert.equal(ui.panel.hasUncertain(),true,action);assert.equal(ui.panel.operationFailures.get(id).desktopAction,action);const count=ui.calls.length;
  await ui.panel.action(action);await ui.panel.recoverDeepseek(true);await ui.panel.retryOperation(id);assert.equal(ui.calls.length,count);assert.equal(ui.panel.clients[0].connected,true);
  readable=true;await ui.panel.refreshClients(true);assert.equal(ui.panel.hasUncertain(),false);assert.ok(ui.panel.operationFailures.has(id),'an already-running client does not prove the operation succeeded');
  finish({clients:[{...client,connected:false}]});await Promise.resolve();await Promise.resolve();assert.equal(ui.panel.clients[0].connected,true);
  if(action==='restart-deepseek'){ui.confirm(false);await ui.panel.retryOperation(id);assert.equal(ui.calls.filter(row=>row.action===action).length,1);ui.confirm(true);}
  ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[client]});await ui.panel.retryOperation(id);assert.equal(ui.calls.filter(row=>row.action===action).length,2);assert.equal(ui.calls.filter(row=>row.action==='toggle-client').length,0);
 }
});

test('timed-out DSH recovery requires a fresh preview and confirmation before retry',async()=>{
 const ui=fixture(),client={id:'deepseek',name:'DSH',enabled:true,installed:true,configured:true,running:true,connected:true};ui.panel.clients=[client];ui.panel.lifecycleTimeout=5;let finish,readable=false,previews=0;
 ui.setHandler(body=>body.action==='deepseek-recovery-preview'?Promise.resolve({token:'preview-'+(++previews),canRecover:true}):body.action==='deepseek-recovery-confirm'?new Promise(resolve=>finish=resolve):readable?Promise.resolve(body.action==='status'?{backends:{}}:{clients:[client]}):Promise.reject(Error('status offline')));
 await ui.panel.recoverDeepseek(true);assert.equal(ui.panel.hasUncertain(),true);const count=ui.calls.length;await ui.panel.retryOperation('deepseek');assert.equal(ui.calls.length,count);
 readable=true;await ui.panel.refreshClients(true);assert.equal(ui.panel.hasUncertain(),false);finish({clients:[{...client,connected:false}]});await Promise.resolve();await Promise.resolve();assert.equal(ui.panel.clients[0].connected,true);
 ui.confirm(false);await ui.panel.retryOperation('deepseek');assert.equal(previews,2);assert.equal(ui.calls.filter(row=>row.action==='deepseek-recovery-confirm').length,1);
 ui.confirm(true);ui.setHandler(async body=>body.action==='deepseek-recovery-preview'?{token:'fresh-preview',canRecover:true}:body.action==='status'?{backends:{}}:{clients:[client]});await ui.panel.retryOperation('deepseek');const confirms=ui.calls.filter(row=>row.action==='deepseek-recovery-confirm');assert.equal(confirms.length,2);assert.equal(confirms[1].token,'fresh-preview');assert.equal(ui.prompts.length,3);
});

test('DSH recovery preview timeout never submits a mutation or marks its outcome unknown',async()=>{
 const ui=fixture();ui.panel.clients=[];ui.panel.statusTimeout=5;ui.setHandler(body=>body.action==='deepseek-recovery-preview'?new Promise(()=>{}):Promise.resolve(body.action==='status'?{backends:{}}:{clients:[]}));await ui.panel.recoverDeepseek(true);assert.equal(ui.panel.hasUncertain(),false);assert.equal(ui.panel.busy,false);assert.equal(ui.calls.filter(row=>row.action==='deepseek-recovery-confirm').length,0);assert.equal(ui.prompts.length,0);
});

test('DSH recovery uses a preview token and explicit acknowledgment for unknown background tasks',async()=>{
 const ui=fixture();ui.english();const clients=[{id:'deepseek',name:'DSH',enabled:true,configured:true,connected:false,running:true,mainRunning:false,backgroundRunning:true,reason:'客户端已配置，可开启桌面应用'}];ui.panel.clients=clients;
 ui.setHandler(async body=>body.action==='deepseek-recovery-preview'?{token:'review-token',canRecover:true,busy:false,requiresUnknownConfirmation:true,guiCount:0,backgroundCount:2}:body.action==='status'?{backends:{}}:{clients});
 await ui.panel.recoverDeepseek(true);const actions=ui.calls.filter(row=>row.action.startsWith('deepseek-recovery'));assert.equal(actions.length,2);assert.equal(actions[0].restart,true);assert.equal(actions[1].token,'review-token');assert.equal(actions[1].acknowledgeUnknown,true);assert.equal(actions[1].confirmed,true);assert.equal(actions[1].pid,undefined);assert.match(ui.prompts[0],/could not be verified/);assert.doesNotMatch(ui.prompts[0],/[\u4e00-\u9fff]/);assert.ok(!ui.errors.includes('DSH 已重新接入'));
});
test('busy DSH tasks prevent recovery and cancelling the preview never quits a client',async()=>{
 for(const busy of [true,false]){
  const ui=fixture();ui.panel.clients=[];ui.confirm(false);ui.setHandler(async body=>body.action==='deepseek-recovery-preview'?{token:'cancel',canRecover:!busy,busy,guiCount:1,backgroundCount:1}:body.action==='status'?{backends:{}}:{clients:[]});
  await ui.panel.recoverDeepseek(false);assert.equal(ui.calls.filter(row=>row.action==='deepseek-recovery-confirm').length,0);assert.equal(ui.prompts.length,busy?0:1);assert.equal(ui.panel.busy,false);
 }
});
test('background-only Harness exposes recovery instead of the legacy restart path',()=>{
 const ui=fixture();ui.panel.clients=[{id:'deepseek',name:'DSH',installed:true,configured:true,enabled:true,connected:true,running:true,mainRunning:false,backgroundRunning:true,setupStatus:'restart-required',reason:'接入配置已就绪'}];ui.panel.renderClients();assert.match(ui.text(),/后台运行，桌面未打开/);assert.ok(ui.all().some(row=>row.tag==='button'&&row.textContent==='恢复并重新接入'));assert.ok(!ui.all().some(row=>row.tag==='button'&&row.textContent==='重启并接入'));
});


test('desktop close choices pass explicit quit intent and distinguish pending status',async()=>{
 for(const choice of [false,true,'force']){
  const quitDesktop=choice!==false,forceDesktop=choice==='force';
  const ui=fixture();ui.setChoice(choice);const client={id:'claude',name:'Claude',enabled:true,configured:true,running:true,connected:true,canForceQuit:true};ui.panel.clients=[client];ui.panel.gatewayRunning=true;let finish;
  const result={...client,enabled:false,running:!quitDesktop,connected:false};
  ui.setHandler(body=>body.action==='toggle-client'?new Promise(resolve=>finish=resolve):Promise.resolve({clients:[result]}));
  const pending=ui.panel.toggleClient('claude',false);assert.equal(ui.panel.clients[0].enabled,true);await Promise.resolve();
  assert.equal(ui.calls[0].quitDesktop,quitDesktop);assert.equal(Object.hasOwn(ui.calls[0],'forceDesktop'),forceDesktop);if(forceDesktop)assert.equal(ui.calls[0].forceDesktop,true);
  assert.match(ui.text(),forceDesktop?/正在后台强制结束/:quitDesktop?/正在退出应用/:/正在停用接入/);
  finish({clients:[result]});await pending;assert.equal(ui.panel.clients[0].running,!quitDesktop);assert.equal(ui.panel.clients[0].enabled,false);
 }
});
test('a desktop force quit retry requires a new choice and can fall back to normal quit',async()=>{
 const ui=fixture(),client={id:'claude',name:'Claude',enabled:true,configured:true,running:true,canForceQuit:true};ui.panel.clients=[client];ui.setChoice('force');
 ui.setHandler(async body=>{if(body.action==='toggle-client')throw Error('rejected');return {clients:[client]};});await ui.panel.toggleClient('claude',false);
 assert.equal(ui.panel.operationFailures.get('claude').action,'force');assert.equal(ui.panel.clients[0].enabled,true);
 ui.setChoice(null);await ui.panel.retryOperation('claude');assert.equal(ui.choices.length,2);assert.equal(ui.calls.filter(call=>call.action==='toggle-client').length,1);
 ui.setChoice(true);ui.setHandler(async()=>({clients:[{...client,enabled:false,running:false}]}));await ui.panel.retryOperation('claude');
 const calls=ui.calls.filter(call=>call.action==='toggle-client');assert.equal(ui.choices.length,3);assert.equal(calls.length,2);assert.equal(calls[1].quitDesktop,true);assert.equal(Object.hasOwn(calls[1],'forceDesktop'),false);
});
test('cancelling the desktop close choice restores the checkbox without any API request',async()=>{
 const ui=fixture();ui.setChoice(null);ui.panel.clients=[{id:'claude',name:'Claude',enabled:true,configured:true}];ui.panel.renderClients();
 const checkbox=ui.all().find(node=>node.tag==='input');checkbox.checked=false;await checkbox.onchange();
 assert.equal(ui.calls.length,0);assert.equal(ui.panel.clients[0].enabled,true);assert.equal(ui.all().find(node=>node.tag==='input').checked,true);assert.equal(ui.panel.choosingClient,null);
});
test('desktop close choice blocks duplicate lifecycle actions and stale client reads',async()=>{
 const ui=fixture();ui.setChoice('pending');ui.panel.clients=[{id:'claude',name:'Claude',enabled:true,configured:true}];let finishRead;
 ui.setHandler(()=>new Promise(resolve=>finishRead=resolve));const read=ui.panel.refreshClients(),pending=ui.panel.toggleClient('claude',false);
 await ui.panel.toggleClient('claude',false);await ui.panel.scan();await ui.panel.action('connect-claude');assert.equal(ui.choices.length,1);assert.equal(ui.calls.length,1);
 finishRead({clients:[]});await read;assert.equal(ui.panel.clients.length,1);ui.decide(null);await pending;assert.equal(ui.panel.clients[0].enabled,true);assert.equal(ui.calls.length,1);
});
test('desktop can disable an enabled client after discovery becomes unavailable',async()=>{
 const ui=fixture();ui.setChoice(false);const client={id:'claude',name:'Claude',enabled:true,configured:false,selectable:false,installed:false};ui.panel.clients=[client];ui.panel.renderClients();
 assert.equal(!!ui.all().find(node=>node.tag==='input').disabled,false);
 ui.setHandler(async()=>({clients:[{...client,enabled:false}]}));await ui.panel.toggleClient('claude',false);assert.equal(ui.calls[0].quitDesktop,false);assert.equal(ui.panel.clients[0].enabled,false);
 const count=ui.calls.length;await ui.panel.toggleClient('claude',true);assert.equal(ui.calls.length,count);
});
test('desktop only-disable failure restores enabled state and the running app',async()=>{
 const ui=fixture();ui.setChoice(false);const client={id:'claude',name:'Claude',enabled:true,configured:true,running:true};ui.panel.clients=[client];
 ui.setHandler(async body=>{if(body.action==='toggle-client')throw Error('cannot save');return {clients:[client]};});await ui.panel.toggleClient('claude',false);
 assert.equal(ui.panel.clients[0].enabled,true);assert.equal(ui.panel.clients[0].running,true);assert.deepEqual(ui.errors,['cannot save']);
});
test('desktop stopped-gateway switches save preferences without a quit choice',async()=>{
 const ui=fixture(),client={id:'claude',name:'Claude',enabled:true,configured:true};ui.panel.clients=[client];ui.panel.gatewayRunning=false;
 ui.setHandler(async body=>({clients:body.action==='toggle-client'?[{...client,enabled:body.enabled}]:ui.panel.clients}));
 await ui.panel.toggleClient('claude',false);assert.equal(ui.choices.length,0);assert.equal(ui.calls[0].quitDesktop,false);
 await ui.panel.toggleClient('claude',true);const enable=ui.calls.find(call=>call.action==='toggle-client'&&call.enabled);assert.equal(Object.hasOwn(enable,'quitDesktop'),false);
 assert.equal(ui.calls.some(call=>Object.hasOwn(call,'forceDesktop')),false);
});

test('desktop offers force only inside close choices and retains a disabled running app exit',async()=>{
 for(const id of ['codex','claude','deepseek']){
  const ui=fixture(),client={id,name:id,enabled:true,configured:true,installed:true,running:true,connected:true,canForceQuit:true};ui.panel.clients=[client];ui.panel.gatewayRunning=true;ui.panel.renderClients();
  assert.equal(ui.all().some(node=>node.textContent==='强制关闭 App'),false);assert.equal(ui.all().some(node=>node.textContent==='关闭电脑 App…'),false);
  Object.assign(client,{enabled:false,configured:false,selectable:false,connected:false});ui.panel.renderClients();
  const close=ui.all().find(node=>node.textContent==='关闭电脑 App…');assert.ok(close);assert.equal(!!close.disabled,false);assert.equal(!!ui.all().find(node=>node.tag==='input').disabled,true);
  const expectedReads=id==='deepseek'?[{action:'accounts',provider:'deepseek',operation:'list'}]:[];
  assert.deepEqual(ui.calls.map(call=>({...call})),expectedReads,'only a visible DeepSeek wallet may have read its local account index');
  ui.setChoice(null);await close.onclick();assert.deepEqual(ui.choices,[id]);
  assert.deepEqual(ui.calls.map(call=>({...call})),expectedReads,'cancel must not issue any request');
  ui.english();assert.ok(ui.all().some(node=>node.textContent==='Close desktop app…'));assert.equal(ui.all().some(node=>node.textContent==='Force quit App'),false);
  ui.setChoice('force');ui.setHandler(async()=>({clients:[{...client,running:false}]}));await close.onclick();const body=ui.calls.find(call=>call.action==='toggle-client');
  assert.equal(body.enabled,false);assert.equal(body.quitDesktop,true);assert.equal(body.forceDesktop,true);assert.equal(body.forceConfirmed,true);assert.equal(ui.all().some(node=>node.textContent==='Close desktop app…'),false);
  ui.panel.clients=[{...client,running:true}];ui.panel.gatewayRunning=false;ui.panel.renderClients();assert.equal(ui.all().some(node=>node.textContent==='Close desktop app…'),false);
 }
});

function codexEntries({native=true,wsl=true,nativeSelectable=true}={}){
 const entry='wsl:'+'c'.repeat(32);
 return {id:'codex',name:'Codex',enabled:native||wsl,configured:true,selectable:true,installed:true,running:wsl,connected:wsl,desktopEnabled:native,entries:[
  {id:'desktop',kind:'desktop',name:'Codex',enabled:native,configured:nativeSelectable,selectable:nativeSelectable,installed:nativeSelectable,running:false,connected:false,canQuitDesktop:false},
  {id:entry,kind:'wsl-cli',icon:'codex',name:'WSL Codex · Ubuntu',enabled:wsl,configured:true,selectable:true,installed:true,running:wsl,connected:wsl,canQuitDesktop:false}
 ]};
}
test('desktop lists stopped distributions without treating them as applications or starting them on refresh',async()=>{
 const ui=fixture(),{panel}=ui,distribution='NVIDIA Ubuntu';
 panel.applyClientSnapshot({clients:[],gatewayRunning:true,wslDistributions:[{distribution,running:false}]});
 panel.renderClients();assert.match(ui.text(),/NVIDIA Ubuntu/);assert.equal(panel.managementClients().length,0);
 const start=()=>ui.all().find(row=>row.textContent==='启动并扫描');
 assert.ok(start());assert.equal(ui.calls.length,0);
 ui.setHandler(async body=>({clients:[],gatewayRunning:true,wslDistributions:[]}));
 const action=start().onclick();await panel.startWsl(distribution);await action;
 assert.deepEqual(ui.calls.map(row=>[row.action,row.distribution]),[['start-wsl',distribution]]);
 assert.equal(start(),undefined);
});
test('desktop client management keeps native and WSL rows without redundant provider headings',()=>{
 const ui=fixture();ui.panel.clients=[codexEntries()];ui.panel.renderClients();
 const rows=ui.all().filter(node=>node.tag==='li'&&node.dataset.clientId);
 assert.equal(ui.all().some(node=>['table','th'].includes(node.tag)),false);
 assert.deepEqual(rows.map(row=>row.querySelector('strong').textContent),['Codex','Codex：Ubuntu']);
 assert.equal(rows[1].querySelector('.ui-badge').textContent,'WSL');
 const entries=rows.filter(row=>row.dataset.clientParent==='codex');assert.deepEqual(entries.map(row=>row.dataset.clientId),['codex','wsl:'+'c'.repeat(32)]);
 assert.equal(entries[0].querySelector('.is-iris'),null);assert.equal(entries[1].querySelector('.is-iris').textContent,'WSL');
 assert.equal(ui.all().filter(node=>node.tag==='input'&&node.className==='ui-switch'&&node.attributes.role==='switch').length,2);
 assert.equal(ui.all().some(node=>node.textContent==='关闭电脑 App…'),false);
});
test('desktop native Codex disable preserves WSL-only availability while the write is pending',async()=>{
 const ui=fixture();ui.panel.clients=[codexEntries()];ui.panel.refreshClients=async()=>{};let finish;ui.setHandler(()=>new Promise(resolve=>finish=resolve));
 const disabling=ui.panel.toggleClient('codex',false);assert.equal(ui.choices.length,0);assert.equal(ui.panel.clients[0].desktopEnabled,false);assert.equal(ui.panel.clients[0].enabled,true);assert.equal(ui.panel.clients[0].entries[1].enabled,true);
 assert.equal(ui.calls[0].provider,'codex');assert.equal(ui.calls[0].enabled,false);finish({clients:ui.panel.clients});await disabling;
});
test('desktop WSL disable only changes its own environment and skips native quit choices',async()=>{
 const ui=fixture();ui.panel.clients=[codexEntries()];ui.panel.refreshClients=async()=>{};const id=ui.panel.clients[0].entries[1].id;
 ui.setHandler(async()=>({clients:ui.panel.clients}));await ui.panel.toggleClient(id,false);
 assert.equal(ui.choices.length,0);assert.equal(ui.calls[0].provider,id);assert.equal(ui.calls[0].quitDesktop,false);assert.equal(ui.panel.clients[0].entries[1].enabled,false);assert.equal(ui.panel.clients[0].desktopEnabled,true);assert.equal(ui.panel.clients[0].enabled,true);
});
test('desktop aggregate WSL readiness cannot enable an unavailable native Codex entry',async()=>{
 const ui=fixture();ui.panel.clients=[codexEntries({native:false,nativeSelectable:false})];ui.panel.renderClients();
 assert.equal(ui.all().some(row=>row.dataset.clientId==='codex'),false);assert.ok(ui.all().some(row=>row.dataset.clientId?.startsWith('wsl:')));await ui.panel.toggleClient('codex',true);assert.equal(ui.calls.length,0);
});
test('desktop reconciliation checks native quit against the native entry while WSL stays connected',async()=>{
 const ui=fixture(),client=codexEntries({native:false});ui.panel.clients=[client];ui.panel.operationFailures=new Map([['codex',{action:'quit',uncertain:true,message:'pending'}]]);
 ui.setHandler(async()=>({clients:[client]}));await ui.panel.refreshClients();assert.equal(ui.panel.operationFailures.has('codex'),false);assert.equal(ui.panel.clients[0].enabled,true);assert.equal(ui.panel.clients[0].connected,true);
});

test('desktop WSL Manage buttons mount the real account panel for the exact provider and entry',async()=>{
 for(const [provider,kind,prefix] of [['codex','wsl-cli','wsl:'],['claude','wsl-claude-cli','wsl-claude:']]){
  const ui=fixture(),entry=prefix+'a'.repeat(32),client={id:entry,kind,name:'Fixture WSL',configured:true,enabled:true,installed:true,canQuitDesktop:false};ui.panel.clients=[client];
  ui.setHandler(async value=>{assert.equal(value.action,'wslAccounts');assert.equal(value.provider,provider);assert.equal(value.entry,entry);return{provider,entry,identity:'fixture',available:true,target:{distribution:'Fixture',user:'tester',configDir:'/home/tester/.config'},accounts:[],blockers:['External CLI remains running'],capabilities:{save:true,import:true,capture:false,switch:false}};});
  ui.panel.renderClients();
  assert.equal(ui.all().find(node=>node.matches('.client-row-name')).children[0].textContent,client.name);
  assert.equal(ui.all().find(node=>node.matches('.is-iris')).textContent,'WSL');
  const button=ui.all().find(node=>node.tag==='button'&&node.dataset.manageClient===entry);
  assert.equal(button.attributes['aria-label'],'管理 Fixture WSL');assert.equal(button.attributes['aria-label'],button.title);
  await button.onclick();await new Promise(resolve=>setImmediate(resolve));
  const page=ui.pages.get(entry),account=ui.panel.managementPages.get(entry).panel;
  assert.ok(page);assert.equal(ui.selected.at(-1),entry);assert.equal(ui.document.body.children.length,0);assert.equal(page.children[0].children[0].textContent,'Fixture WSL');const labels=page.querySelectorAll('button').map(node=>node.textContent);assert.ok(labels.includes('保存 API 接入'));assert.ok(labels.includes('从本机导入 API 接入'));assert.equal(labels.includes('确认切换'),false);assert.equal(account.entry,entry);
  await button.onclick();assert.equal(ui.pages.size,1,'reuse the management page');
 }
});

test('desktop list starts only the selected enabled WSL through the existing account action',async(t)=>{
 for(const [provider,kind,prefix] of [['codex','wsl-cli','wsl:'],['claude','wsl-claude-cli','wsl-claude:']]){
  const ui=fixture(),client={id:prefix+'b'.repeat(32),kind,name:'WSL fixture',enabled:true,configured:true,installed:true,distributionRunning:false,connected:false};
  ui.panel.clients=[client];ui.panel.gatewayRunning=true;let finish,refreshes=0;t.after(()=>finish?.({}));
  ui.setHandler(()=>new Promise(resolve=>finish=resolve));ui.panel.refreshClients=async()=>{refreshes++;};ui.panel.renderClients();
  const button=ui.all().find(n=>n.tag==='button'&&n.textContent==='启动并连接 WSL');assert.ok(button);
  const pending=button.onclick();await ui.panel.connectWsl(client.id);
  assert.equal(ui.calls.length,1);assert.deepEqual(JSON.parse(JSON.stringify(ui.calls[0])),{action:'wslAccounts',provider,entry:client.id,operation:'connect'});
  assert.equal(ui.all().find(n=>n.tag==='button'&&n.textContent==='正在连接，请稍候…').disabled,true);
  finish({provider,entry:client.id,available:true});await pending;
  assert.equal(refreshes,1);assert.equal(client.connected,false,'starting WSL does not prove a CLI connection');assert.equal(client.enabled,true);
  for(const change of [{enabled:false},{distributionRunning:true},{connected:true}]){
   ui.panel.clients=[{...client,...change}];ui.panel.renderClients();assert.equal(ui.all().some(n=>n.tag==='button'&&n.textContent==='启动并连接 WSL'),false);
  }
  ui.panel.clients=[client];ui.panel.gatewayRunning=false;await ui.panel.connectWsl(client.id);assert.equal(ui.calls.length,1);
 }
});
test('desktop WSL resource is optional and remains in the package',()=>{
 const html=fs.readFileSync(path.join(__dirname,'../desktop/index.html'),'utf8');assert.ok(html.includes('../web/features/accounts/account.css'));assert.equal(html.includes('src="../web/features/accounts/wsl-accounts.js"'),false);assert.ok(fs.existsSync(path.join(__dirname,'../web/features/accounts/wsl-accounts.js')));
});

test('phone access supports CLI alone, keeps WSL separate and does not read wallets while disabled',async()=>{
 const ui=fixture({accounts:true}),codex={id:'codex',name:'Codex',installed:false,configured:true,enabled:false,cliAvailable:true,canQuitDesktop:false};
 const claude={id:'claude',name:'Claude',installed:false,nativeEnabled:false,enabled:true,configured:true,cliAvailable:true,localCliAvailable:null,entries:[
   {id:'wsl-claude:abc',kind:'wsl-claude-cli',enabled:true,configured:true,name:'Linux',distributionRunning:false}]};
 ui.panel.clients=[codex,claude];ui.panel.renderClients();
 assert.deepEqual([...ui.panel.clientAccess(codex).routes],['Codex CLI']);assert.match(ui.text(),/WSL/);
 assert.doesNotMatch(ui.text(),/账号与额度|Codex Desktop|初始化连接|关闭电脑 App/);
 assert.equal(ui.panel.connection(codex).label,'CLI 可用');
 assert.deepEqual(ui.all().filter(n=>n.dataset.clientId).map(n=>n.dataset.clientId),['codex','wsl-claude:abc']);
 assert.deepEqual(ui.calls,[]);
 const toggle=ui.all().find(n=>n.className==='ui-switch');assert.equal(!!toggle.disabled,false);
 assert.match(toggle.attributes['aria-label'],/Codex/);
 toggle.checked=true;await toggle.onchange();assert.equal(ui.calls[0].provider,'codex');assert.equal(ui.calls[0].enabled,true);
 assert.equal(ui.initializations.length,0);assert.equal(ui.choices.length,0);
});

function codexHome(){
 const ui=fixture(),{panel,context}=ui,calls=[],timers=[];
 panel.clients=[{id:'codex',name:'Codex',enabled:true,installed:true,configured:true,connected:true,canInitializeDesktop:true}];
 panel.gatewayRunning=true;
 panel.api.accounts=request=>{calls.push({...request});return ui.reply(request);};
 context.setTimeout=(fn,ms)=>{const timer={fn,ms};timers.push(timer);return timer;};
 context.clearTimeout=timer=>{if(timer)timer.cancelled=true;};
 return Object.assign(ui,{calls,timers,button:()=>panel.homeSlot('codex')?.querySelector('button'),
   show:async()=>{panel.renderClients();await new Promise(setImmediate);}});
}

test('Codex overview shows unsaved native login quota and refreshes that exact login',async()=>{
 const ui=codexHome(),{panel,calls}=ui;
 const windows=[{windowDurationMins:10080,remainingPercent:54},{windowDurationMins:300,remainingPercent:75}];
 const login={id:'native-login',kind:'chatgpt',name:'fixture@example.invalid',details:{usage:{status:'ready',checkedAt:Date.now()/1000,resetCredits:{availableCount:2},limits:[{id:'codex',windows}]}}};
 const value={activeId:null,accounts:[],loginAccount:login,current:{name:login.name}};
 const progress=()=>ui.all().filter(node=>node.tag==='progress').map(node=>node.value);
 ui.reply=()=>structuredClone(value);
 await ui.show();assert.match(ui.text(),/75%/);assert.doesNotMatch(ui.text(),/重置卡|重新初始化连接/);
 assert.deepEqual(progress(),[75,54],'5-hour allowance always precedes seven days');
 assert.deepEqual(calls.splice(0),[{entry:'desktop',action:'list',resetForecast:false}]);
 const summary=ui.button();assert.match(summary.attributes['aria-label'],/查看剩余额度/);
 Object.assign(login.details.usage,{status:'error',error:'额度暂不可用，请检查登录后重试'});
 await summary.onclick();assert.deepEqual(calls,[{action:'details',id:'native-login',section:'usage',refresh:true}]);
 const retry=ui.button();
 assert.deepEqual(progress(),[]);assert.equal(retry.textContent,login.details.usage.error);
 assert.match(retry.attributes['aria-label'],/额度暂不可用.*查看剩余额度/);assert.equal(retry.disabled,false);
 windows.pop();login.details.usage={status:'ready',limits:[{id:'codex',windows}]};await retry.onclick();assert.deepEqual(progress(),[54]);
 panel.operationFailures=new Map([['codex',{action:'enable',uncertain:true,message:'Fixture request outcome unknown'}]]);
 panel.renderClients();assert.deepEqual(progress(),[]);assert.match(ui.text(),/刷新状态/);
 panel.operationFailures.clear();panel.gatewayRunning=false;panel.renderClients();assert.deepEqual(progress(),[]);assert.match(ui.text(),/随网关启动/);
 assert.equal(calls.length,2,'no reads while an action replaces the slot or the gateway is down');
 panel.gatewayRunning=true;ui.reply=()=>({accounts:[{...login,id:'another'}],activeId:null,current:{name:'Unknown'}});
 await ui.show();assert.deepEqual(progress(),[]);
});

test('Codex home refresh only forces the known login and rejects displaced or old-scope results',async()=>{
 const ui=codexHome(),{panel,calls,button}=ui;
 const value=(key,percent)=>({loginAccount:{id:'current-login',accountKey:key,kind:'chatgpt',details:{usage:{status:'ready',checkedAt:Date.now()/1000,
   limits:[{id:'codex',windows:[{windowDurationMins:10080,remainingPercent:percent}]}]}}}});
 const percent=()=>button().querySelector('progress').value;
 let release,listed=value('old',64);
 ui.reply=request=>request.refresh?new Promise(resolve=>release=resolve):listed;
 await ui.show();calls.length=0;
 const old=button(),switched=old.onclick();await button().onclick();assert.equal(calls.length,1);assert.equal(button().disabled,true);
 assert.ok(button()===old,'a pending quota read keeps its button until the login or contents change');
 listed=Promise.reject(Error('offline'));release(value('new',13));await switched;
 assert.deepEqual(calls.map(r=>r.action),['details','list']);
 await old.onclick();assert.equal(calls.length,2,'an old button cannot refresh the displaced account');
 const retry=button();assert.match(retry.textContent,/额度暂不可用/);assert.equal(retry.disabled,false);
 listed=value('new',13);await retry.onclick();assert.equal(percent(),13);
 assert.deepEqual(calls.map(r=>r.action),['details','list','list'],'retry only rereads the list');
 const pending=button().onclick();listed=value('other',8);await panel.readHomeQuota(panel.homeQuota);
 release(value('new',13));await pending;assert.equal(percent(),8,'a newer passive read wins over the late manual response');
 const late=button().onclick();panel.resetHomeWallets();panel.renderClients();assert.ok(!panel.homeSlot('codex'));
 listed=value('another',25);panel.applyClientSnapshot({clients:panel.clients,pending:false});await ui.show();
 release(value('old',76));await late;
 assert.equal(percent(),25);assert.equal(button().disabled,false);
});

test('Codex home quota follows the login identity, falls back to the active ID, and ignores saved-account polling',async()=>{
 const ui=codexHome(),login={id:'native',kind:'chatgpt'},saved={id:'saved',kind:'chatgpt'},
   spare={id:'spare',kind:'chatgpt',details:{usage:{status:'loading'}}};
 const show=async current=>{
   ui.reply=()=>({accounts:[saved,spare],activeId:'saved',loginAccount:current});
   ui.document.hidden=true;ui.panel.syncPolling();ui.document.hidden=false;await ui.show();
   return ui.calls.filter(r=>r.action==='details').map(r=>r.id);
 };
 assert.deepEqual(await show(login),['native']);
 assert.deepEqual(await show({...login,kind:'api'}),['native']);
 assert.deepEqual(await show(null),['native','saved']);
 assert.equal(ui.timers.some(timer=>!timer.cancelled),false,'a saved loading account must not start a home poll');
});

test('opening Codex details during a home quota read still loads saved accounts',async()=>{
 const ui=codexHome(),{panel,context,calls}=ui,root=ui.document.createElement('div');
 for(const file of ['account','api-editor','accounts'])vm.runInContext(fs.readFileSync(path.join(__dirname,'../web/features/accounts',file+'.js'),'utf8'),context);
 const rows=['login','saved-a','saved-b'].map(id=>({id,kind:'chatgpt',name:id}));
 let release,loginAccount=rows[0],hidden=true;
 root.closest=selector=>hidden&&selector.includes('hidden')?root:null;
 ui.reply=({id})=>id==='login'?new Promise(resolve=>release=resolve):{accounts:rows,loginAccount};
 const Detail=vm.runInContext('AccountsPanel',context),detail=new Detail({root,desktop:true,read:()=>panel.api.accounts({action:'list'}),request:panel.api.accounts});
 await ui.show();assert.deepEqual(calls.map(r=>r.id),[undefined,'login']);assert.equal(detail.value,null);
 ui.nodes['clients-page'].classList.add('configuration-open');panel.syncPolling();hidden=false;
 loginAccount={...loginAccount,details:{usage:{status:'ready',checkedAt:Date.now()/1000}}};
 await detail.resume();release({accounts:rows,loginAccount:rows[0]});await new Promise(setImmediate);
 assert.deepEqual(calls.filter(r=>r.id).map(r=>r.id),['login','saved-a','saved-b']);
 assert.equal(detail.rows.children.length,3);assert.equal(ui.button(),null);
});

test('Codex home quota polls a pending read and stops polling on exit',async()=>{
 const ui=codexHome(),{panel,calls,button,timers}=ui;
 let status='ready';ui.reply=request=>({loginAccount:{id:'login',kind:'chatgpt',details:{usage:{status:request.refresh?'loading':status,checkedAt:Date.now()/1000}}}});
 await ui.show();status='loading';await button().onclick();
 assert.equal(button().disabled,true);assert.equal(timers.length,1);assert.equal(timers[0].ms,2000);
 status='ready';await timers[0].fn();assert.equal(button().disabled,false);
 assert.deepEqual(calls.map(r=>r.refresh?'forced':r.action),['list','forced','list','list']);
 status='loading';await button().onclick();const before=calls.length;
 ui.nodes['clients-page'].hidden=true;panel.syncPolling();
 assert.ok(timers.at(-1).cancelled);await timers.at(-1).fn();assert.equal(calls.length,before);
});

test('absent unconfigured clients do not occupy the list, but offline configured bindings remain',async()=>{
 const ui=fixture();
 ui.panel.clients=[{id:'codex',name:'Codex',installed:true},{id:'claude',name:'Claude',installed:false,configured:false,enabled:false},{id:'deepseek',name:'DSH',bindingMode:'manual',connected:false}];
 ui.panel.renderClients();assert.match(ui.text(),/Codex/);assert.doesNotMatch(ui.text(),/Claude/);assert.match(ui.text(),/DSH/);
 ui.panel.clients=[{id:'claude',name:'Claude',configured:true,installed:false}];ui.panel.renderClients();assert.match(ui.text(),/Claude/);
 ui.panel.clients=[];ui.panel.renderClients();assert.match(ui.text(),/尚未发现客户端/);
 ui.setHandler(async()=>({capabilities:[{family:'codex',kind:'codex-local',supported:true},{family:'claude',kind:'desktop-profile',supported:true},{family:'deepseek',kind:'desktop-profile',supported:true},{family:'zcode',supported:false,reason:'仅使用默认接入'}]}));
 await ui.panel.addClient();const dialog=ui.document.body.children[0],buttons=dialog.querySelectorAll('[data-client-add-family]');
 assert.equal(dialog.open,true);
 assert.deepEqual(buttons.map(button=>button.dataset.clientAddFamily),['codex','claude','deepseek','antigravity','zcode']);
 assert.deepEqual(buttons.map(button=>button.querySelector('strong').textContent),['Codex','Claude','DSH','Antigravity','ZCode']);
 assert.equal(dialog.querySelectorAll('button').at(-1).textContent,'取消');
 assert.equal(buttons[3].disabled,true);assert.equal(buttons[4].disabled,true);assert.equal(buttons[4].querySelector('.client-add-type-summary').textContent,'仅使用默认接入');
 assert.equal(buttons[4].attributes['aria-describedby'],buttons[4].querySelector('.client-add-type-summary').id);
 buttons[4].onclick();assert.equal(dialog.open,true);assert.equal(dialog.querySelector('form'),null);
 await buttons[2].onclick();assert.equal(ui.document.body.children[0],dialog);assert.equal(dialog.querySelector('.client-add-picker').hidden,true);assert.ok(dialog.querySelector('form'));assert.match(dialog.querySelector('h2').textContent,/DSH/);assert.equal(ui.selected.length,0,'adding never opens the default account page');
});

test('ZCode uses its own logo and shared next-level management page',async()=>{
  const ui=fixture(),client={id:'zcode',name:'ZCode',installed:true,configured:true,connected:true,enabled:true,
    canQuitDesktop:false,description:'连接 ZCode 原生聊天',accountNotice:'在 ZCode 中管理模型与账号',configurationNotice:'仅接入原生测试聊天'};
  ui.panel.clients=[client];ui.panel.renderClients();
  assert.ok(ui.all().some(node=>node.tag==='img'&&node.src==='../web/client-icons/zcode.png'));
  assert.match(ui.text(),/已连接/);assert.doesNotMatch(ui.text(),/连接 ZCode 原生聊天|在 ZCode 中管理模型与账号|在 Harness 中管理/);
  await ui.all().find(node=>node.tag==='button'&&node.dataset.clientLeading==='zcode').onclick();
  assert.equal(ui.selected.at(-1),'zcode');assert.match(ui.pages.get('zcode').querySelector('p').textContent,/连接 ZCode 原生聊天/);assert.equal(ui.document.body.children.length,0);assert.deepEqual(ui.calls.map(value=>value.action),['zcode-official-state']);
});

test('ZCode management removes the compatibility port even from legacy descriptors',async()=>{
 for(const capability of [{},{compatibilitySupported:false},{compatibilitySupported:true,compatibilityLaunch:true}]){
  const ui=fixture(),client={id:'zcode',name:'ZCode',installed:true,configured:true,...capability};
  ui.panel.clients=[client];await ui.panel.manageClient(client);
  assert.equal(ui.pages.get('zcode').querySelector('[data-zcode-compatibility]'),null);
  assert.deepEqual(ui.calls.map(value=>value.action),['zcode-official-state']);
 }
});

const connectionModes=[{id:'private-pipe',label:'本机连接',description:'由网关启动原 App。',configured:true,available:true},{id:'official-remote',label:'官方远控',description:'使用原 App 的同一官方账号。',configured:true,available:true}];
test('ZCode management shares its mode picker and refreshes official state only on opening or explicit actions',async()=>{
 const ui=fixture(),client={id:'zcode',name:'ZCode',installed:true,configured:true,connectionMode:'private-pipe',connectionModes};ui.panel.clients=[client];
 const state={configured:true,connected:false,selected:false,accountName:'Fixture account',provider:'z.ai',link:'https://zcode.z.ai/pair?fixture=one'};
 ui.setHandler(async request=>request.action==='clients'?{clients:[client]}:{...state});await ui.panel.manageClient(client);
 const page=ui.pages.get('zcode'),section=page.querySelector('[data-zcode-official]'),text=()=>section.querySelectorAll('p').map(node=>node.textContent).join('\n'),modes=page.querySelector('[data-client-connection-modes]');
 const guide=section.querySelector('[data-zcode-official-guide]');assert.equal(guide.open,false);assert.equal(guide.querySelectorAll('li').length,7);guide.open=true;
 assert.equal(section.className,'accounts-panel');assert.equal(modes.querySelector('[data-connection-mode="private-pipe"]').attributes['aria-pressed'],'true');assert.match(text(),/同.*官方账号/);assert.match(text(),/官方中继/);assert.match(text(),/Fixture account/);
 assert.equal(page.querySelector('[data-zcode-compatibility]'),null);assert.deepEqual(ui.calls.map(value=>value.action),['zcode-official-state']);
 await ui.poll();assert.equal(ui.calls.filter(value=>value.action==='zcode-official-state').length,1);
 await ui.panel.manageClient(client);assert.equal(ui.pages.size,1);assert.equal(ui.calls.filter(value=>value.action==='zcode-official-state').length,2);
 const input=section.querySelector('input');input.value='https://zcode.z.ai/pair?fixture=edited';input.oninput();
 client.connectionMode='official-remote';ui.panel.renderClients();assert.equal(modes.querySelector('[data-connection-mode="official-remote"]').attributes['aria-pressed'],'true');
 await section.querySelectorAll('button').find(button=>button.textContent==='刷新状态').onclick();
 assert.equal(guide.open,true,'A status refresh preserves the user-opened instructions');
 assert.equal(input.value,'https://zcode.z.ai/pair?fixture=edited');assert.match(text(),/已修改，尚未保存/);assert.equal(section.querySelector('[data-official-action="connect"]').disabled,true);
});

test('Tauri opens only the selected ZCode history, pins older messages and discards late replies',async()=>{
  const ui=fixture(),client={id:'zcode',name:'ZCode',installed:true,configured:true,connectionMode:'official-remote',connectionModes};
  ui.panel.api.desktopServiceMode='cli-only';
  ui.panel.clients=[client];
  let connected=false,generation='one',late;
  const state=()=>({configured:true,connected,relayGeneration:connected?generation:null,link:'https://zcode.z.ai/remote/v4?sid=s&mid=m'});
  const page=(text,hasMore)=>({
    sessionId:'session',projectId:'project',readOnly:true,messages:[{role:'assistant',text}],
    history:{relayGeneration:generation,hasMore,beforeRowId:hasMore?6:undefined,revision:4,logEpoch:'log'}
  });
  ui.setHandler(async request=>{
    switch(request.action){
      case 'clients':return {clients:[client]};
      case 'zcode-official-state':return state();
      case 'zcode-official-connect':connected=true;return state();
      case 'zcode-official-disconnect':connected=false;return state();
      case 'zcode-official-browse':return {connected,readOnly:true,relayGeneration:generation,
        projects:[{id:'project',name:'Project'}],sessions:[{id:'session',projectId:'project',title:'<chat>'}]};
      case 'zcode-official-history':
        if(late)return new Promise(resolve=>{late=resolve;});
        return request.beforeRowId?page('older',false):page('newest',true);
      default:throw Error('unexpected write');
    }
  });
  await ui.panel.manageClient(client);
  const section=ui.pages.get('zcode').querySelector('[data-zcode-official]');
  const button=action=>section.querySelector('[data-official-action="'+action+'"]');
  assert.deepEqual(ui.calls.map(request=>request.action),['zcode-official-state']);
  await button('connect').onclick();
  assert.deepEqual(ui.calls.slice(-3).map(request=>request.action),['zcode-official-connect','zcode-official-state','zcode-official-browse']);
  const row=section.querySelector('.account-compact');
  assert.equal(row.querySelector('summary').textContent,'Project · <chat>');
  row.open=true;
  await row.ontoggle();
  assert.deepEqual({...ui.calls.at(-1)},{action:'zcode-official-history',relayGeneration:'one',sessionId:'session',projectId:'project'});
  const older=row.querySelector('button');
  await older.onclick();
  assert.equal(older.hidden,true);
  assert.deepEqual(row.querySelectorAll('.mono').map(node=>node.textContent),['older','newest']);
  assert.deepEqual({...ui.calls.at(-1)},{action:'zcode-official-history',relayGeneration:'one',sessionId:'session',projectId:'project',beforeRowId:6,revision:4,logEpoch:'log'});
  row.open=false;
  await row.ontoggle();
  late=true;
  row.open=true;
  const pending=row.ontoggle(),old=page('late',false);
  await button('disconnect').onclick();
  assert.equal(section.querySelector('.account-compact'),null);
  generation='two';
  await button('connect').onclick();
  late(old);
  await pending;
  assert.equal(row.querySelector('.mono'),null);
  assert.equal(section.querySelector('.mono'),null);
  const requestsBeforeKick=ui.calls.length;
  ui.panel.zcodeOfficial.disconnected('one');
  assert.ok(section.querySelector('.account-compact'));
  assert.equal(button('connect').disabled,true);
  ui.panel.zcodeOfficial.disconnected('two');
  assert.equal(section.querySelector('.account-compact'),null);
  assert.equal(button('connect').disabled,false);
  assert.equal(button('disconnect').disabled,true);
  assert.equal(ui.calls.length,requestsBeforeKick);
  const refreshing=ui.panel.zcodeOfficial.refresh();
  ui.panel.zcodeOfficial.disconnected('two');
  await refreshing;
  assert.equal(section.querySelector('.account-compact'),null);
  assert.equal(ui.calls.at(-1).action,'zcode-official-state');
  assert.ok(!ui.calls.some(request=>request.action==='toggle-client'));
});

test('official settings save independently and connect through the shared client mode action',async()=>{
 const ui=fixture(),client={id:'zcode',name:'ZCode',installed:true,configured:true,connectionMode:'private-pipe',connectionModes};ui.panel.clients=[client];
 const state={configured:false,connected:false,selected:false,link:''};
 ui.setHandler(async request=>{if(request.action==='clients')return {clients:[client]};if(request.action==='zcode-official-save')state.link=request.link;if(request.action==='zcode-official-login')Object.assign(state,{configured:true,accountName:'Signed in'});if(request.action==='toggle-client'){Object.assign(state,{connected:true,selected:true});client.connectionMode=request.connectionMode;return {clients:[client]};}if(request.action==='zcode-official-disconnect')state.connected=false;if(request.action==='zcode-official-forget')Object.assign(state,{configured:false,connected:false,selected:false});return {...state};});
 await ui.panel.manageClient(client);const section=ui.pages.get('zcode').querySelector('[data-zcode-official]'),input=section.querySelector('input'),button=action=>section.querySelector('[data-official-action="'+action+'"]');
 const guide=section.querySelector('[data-zcode-official-guide]');assert.equal(guide.open,true);guide.open=false;
 assert.equal(button('login').disabled,true);assert.equal(button('connect').disabled,true);assert.equal(button('local'),null);
 input.value='https://zcode.z.ai/pair?fixture=selected';input.oninput();assert.equal(button('login').disabled,true);
 await button('save').onclick();assert.equal(state.configured,false);assert.equal(button('login').disabled,false);assert.equal(button('save').disabled,true);
 assert.equal(guide.open,false,'Saving does not reopen instructions the user collapsed');
 await button('login').onclick();assert.equal(button('connect').disabled,false);await button('connect').onclick();assert.equal(button('disconnect').disabled,false);
 assert.deepEqual(JSON.parse(JSON.stringify(ui.calls.filter(value=>['zcode-official-save','zcode-official-login','toggle-client'].includes(value.action)))),[{action:'zcode-official-save',link:input.value},{action:'zcode-official-login',link:input.value},{action:'toggle-client',provider:'zcode',enabled:true,connectionMode:'official-remote'}]);
 await button('disconnect').onclick();assert.equal(state.selected,true);assert.equal(state.configured,true);
 const count=ui.calls.length;ui.confirm(false);await button('forget').onclick();assert.equal(ui.calls.length,count);assert.match(ui.prompts.at(-1),/原 App.*账号和任务会保留/);
 ui.confirm(true);await button('forget').onclick();assert.equal(state.configured,false);assert.equal(input.value,state.link);assert.ok(state.link);
});

test('system browser login and receipt preserve drafts and refresh status only once',async()=>{
 const ui=fixture(),client={id:'zcode',name:'ZCode',installed:true,configured:true,connectionMode:'private-pipe',connectionModes};ui.panel.clients=[client];
 const state={configured:false,connected:false,link:'https://zcode.z.ai/remote/v4?sid=fixture&mid=fixture',browserLoginPending:false,canSubmitLoginReceipt:false};
 ui.setHandler(async request=>{if(request.action==='clients')return {clients:[client]};if(request.action==='zcode-official-browser-login')state.browserLoginPending=true;return {...state};});
 await ui.panel.manageClient(client);const section=ui.pages.get('zcode').querySelector('[data-zcode-official]'),[linkInput,receipt]=section.querySelectorAll('input'),button=action=>section.querySelector('[data-official-action="'+action+'"]');
 await button('browser-login').onclick();assert.deepEqual(JSON.parse(JSON.stringify(ui.calls.at(-1))),{action:'zcode-official-browser-login',link:state.link});
 const callback='https://zcode.z.ai/remote/v4?state=fixture&code=fixture';receipt.value=' '+callback+' ';receipt.oninput();assert.equal(button('login-receipt').disabled,false,'pending browser login accepts a receipt despite the initial stale canSubmit value');
 linkInput.value=state.link+'&name=draft';linkInput.oninput();assert.equal(button('login-receipt').disabled,true);
 const reads=ui.calls.filter(request=>request.action==='zcode-official-state').length;await ui.panel.zcodeOfficial.refresh();await new Promise(setImmediate);
 assert.equal(ui.calls.filter(request=>request.action==='zcode-official-state').length,reads+1);assert.equal(linkInput.value,state.link+'&name=draft');assert.equal(receipt.value,' '+callback+' ');
 linkInput.value=state.link;linkInput.oninput();await button('login-receipt').onclick();assert.deepEqual(JSON.parse(JSON.stringify(ui.calls.at(-1))),{action:'zcode-official-login-receipt',receipt:callback});assert.equal(receipt.value,'');
 receipt.value=callback;receipt.oninput();state.browserLoginPending=false;await ui.panel.zcodeOfficial.refresh();assert.equal(receipt.value,'');assert.equal(receipt.parent.parent.hidden,true);assert.equal(button('login-receipt').disabled,true);
});

test('official actions block overlap and reread state after a failed save without losing the draft',async()=>{
 const ui=fixture(),client={id:'zcode',name:'ZCode',installed:true,configured:true,connectionMode:'private-pipe',connectionModes};ui.panel.clients=[client];let finish;
 const state={configured:true,connected:false,selected:false,link:'https://zcode.z.ai/pair?fixture=one'};
 ui.setHandler(request=>request.action==='clients'?Promise.resolve({clients:[client]}):request.action==='zcode-official-save'?new Promise((resolve,reject)=>finish=reject):Promise.resolve({...state}));
 await ui.panel.manageClient(client);const page=ui.pages.get('zcode'),section=page.querySelector('[data-zcode-official]'),input=section.querySelector('input'),save=section.querySelector('[data-official-action="save"]'),connect=section.querySelector('[data-official-action="connect"]');
 input.value='https://zcode.z.ai/pair?fixture=edited';input.oninput();const pending=save.onclick();await save.onclick();assert.equal(save.disabled,true);assert.equal(connect.disabled,true);assert.equal(ui.calls.filter(value=>value.action==='zcode-official-save').length,1);
 finish(Error('settings temporarily unavailable'));await pending;assert.equal(input.value,'https://zcode.z.ai/pair?fixture=edited');assert.ok(ui.errors.includes('settings temporarily unavailable'));assert.equal(ui.panel.busy,false);assert.equal(connect.disabled,true);assert.equal(save.disabled,false);
 ui.setHandler(async()=>{throw Error('state unavailable');});await ui.panel.zcodeOfficial.refresh();assert.equal(connect.disabled,true);assert.equal(save.disabled,true);assert.match(section.querySelectorAll('p').map(node=>node.textContent).join('\n'),/state unavailable/);
});

test('shared independent profile form scans, picks and manually saves the selected family without starting it',async()=>{
 for(const [family,label,kind,prefix] of [['codex','Codex','codex-local','codex:'],['claude','Claude','desktop-profile','claude-profile:'],['deepseek','DSH','desktop-profile','deepseek-profile:']]){
  const ui=fixture(),profile={id:prefix+'a'.repeat(32),family,kind,home:'/fixture/profile',label:'Independent',name:'Independent',configured:true};
  ui.setHandler(async body=>body.action==='client-profiles'?body.operation==='save'?{instance:{...profile,home:body.home,label:body.label,name:body.label},instances:[profile]}:{capabilities:[{family,kind,supported:true}],candidates:[profile,{family:'other',kind,home:'/wrong',label:'Wrong'}]}:{clients:[profile]});
  await ui.nodes['add-client'].onclick();ui.document.body.querySelector('[data-client-add-family="'+family+'"]').onclick();
  const dialog=ui.document.body.children[0],form=dialog.querySelector('form'),inputs=form.querySelectorAll('input'),button=text=>form.querySelectorAll('button').find(b=>b.textContent===text);
  assert.equal(ui.calls.length,1);assert.equal(ui.calls[0].operation,'list');assert.equal(form.querySelector('.error').textContent,'');
  assert.ok(button('保存配置'));assert.equal(form.querySelectorAll('label')[1].textContent,label+' 配置目录');
  await button('扫描配置').onclick();assert.deepEqual(JSON.parse(JSON.stringify(ui.calls.at(-1))),{action:'client-profiles',operation:'scan',family,kind});assert.equal(button('/wrong'),undefined);
  button(profile.home).onclick();assert.equal(inputs[1].value,profile.home);
  ui.setChosen('/fixture/chosen');await button('选择文件夹').onclick();assert.equal(inputs[1].value,'/fixture/chosen');
  inputs[1].value='/fixture/manual';inputs[0].value='Manual profile';await form.onsubmit({preventDefault(){}});
  assert.deepEqual(JSON.parse(JSON.stringify(ui.calls.find(c=>c.operation==='save'))),{action:'client-profiles',operation:'save',family,kind,home:'/fixture/manual',label:'Manual profile'});
  assert.ok(!ui.calls.some(c=>['initialize','resume','start','toggle-client'].includes(c.action)));
  assert.equal(dialog.open,false);assert.ok(ui.errors.includes(label+' 客户端已保存'));assert.equal(ui.selected.at(-1),profile.id);
 }
});

test('independent native management reuses account controls and scopes every account request to the entry',async()=>{
 for(const family of ['claude','deepseek']){
  const ui=fixture({accounts:true}),entry=family+'-profile:'+'b'.repeat(32),client={id:entry,family,kind:'desktop-profile',name:'Independent '+family,configured:true,capabilities:{accounts:true}};
  ui.setHandler(async()=>({accounts:[],activeIds:[],capabilities:{},models:[]}));
  await ui.panel.manageClient(client);const account=ui.panel.accountPanels[entry];assert.ok(account);assert.equal(account.provider,family);assert.equal(ui.selected.at(-1),entry);assert.ok(ui.pages.get(entry));
  ui.calls.length=0;await account.read();await account.request({action:'models-draft',entry:'other',provider:'other',baseUrl:'https://fixture.invalid'});await account.readModels(true);
  assert.deepEqual(JSON.parse(JSON.stringify(ui.calls)),[{action:'accounts',provider:family,entry,operation:'list'},{action:'accounts',provider:family,entry,operation:'models-draft',baseUrl:'https://fixture.invalid'},{action:'account',provider:family,entry,refresh:true}]);
  await ui.panel.manageClient(client);assert.equal(ui.pages.size,1);assert.equal(ui.panel.accountPanels[entry],account);
 }
});

test('independent client removal confirms scope and does not quit or erase native data',async()=>{
 for(const family of ['codex','claude','deepseek']){
  const ui=fixture(),id=family+':'+'b'.repeat(32),client={id,family,kind:family==='codex'?'codex-local':'desktop-profile',name:'Independent',enabled:true,configured:true};ui.panel.clients=[client];
  ui.setHandler(async body=>body.action==='clients'?{clients:[]}:{removed:id});
  await ui.panel.manageClient(client);const control=ui.panel.removalControls.get(id);assert.ok(control);const remove=control.querySelector('button');
  await remove.onclick();assert.equal(ui.calls.length,0);assert.match(ui.errors.at(-1),/先停用/);
  client.enabled=false;ui.confirm(false);await remove.onclick();assert.equal(ui.calls.length,0);assert.match(ui.prompts.at(-1),/原应用、账号、聊天和配置文件都会保留/);
  ui.confirm(true);await remove.onclick();assert.deepEqual(JSON.parse(JSON.stringify(ui.calls[0])),{action:'client-profiles',operation:'remove',family,entry:id,confirmed:true});
  assert.equal(ui.panel.removalControls.has(id),false);assert.equal(ui.selected.at(-1),null);assert.ok(!ui.calls.some(row=>['stop','quit','initialize'].includes(row.action)));
 }
 const ui=fixture();await ui.panel.manageClient({id:'codex',name:'Codex'});assert.equal(ui.panel.removalControls.size,0);
});

test('Tauri exposes removal only for explicit registrations and keeps it scoped to the selected client',async()=>{
  const ui=fixture();
  ui.panel.api.desktopServiceMode='cli-only';
  const defaults={id:'codex',kind:'codex-local',capabilities:{accounts:false}};
  const registered={...defaults,id:'codex:'+'c'.repeat(32),family:'codex',name:'Work',capabilities:{remove:true}};
  ui.panel.clients=[defaults,registered];
  await ui.panel.manageClient(defaults);
  assert.equal(ui.panel.removalControls.size,0);
  await ui.panel.manageClient(registered);
  const control=ui.panel.removalControls.get(registered.id);
  assert.equal(control.hidden,false);
  await ui.panel.manageClient(defaults);
  assert.equal(control.hidden,true);
  await ui.panel.manageClient(registered);
  ui.setHandler(async body=>body.action==='clients'?{clients:[defaults]}:{removed:registered.id});
  await control.querySelector('button').onclick();
  assert.deepEqual(JSON.parse(JSON.stringify(ui.calls[0])),{action:'client-profiles',operation:'remove',family:'codex',entry:registered.id,confirmed:true});
  assert.equal(ui.panel.removalControls.size,0);
});

test('failed removal preserves the independent management page for retry',async()=>{
 const ui=fixture(),id='deepseek:'+'d'.repeat(32),client={id,family:'deepseek',kind:'desktop-profile',name:'Independent',enabled:false};ui.panel.clients=[client];
 ui.setHandler(async()=>{throw Error('Pending operation');});await ui.panel.manageClient(client);const control=ui.panel.removalControls.get(id);
 await control.querySelector('button').onclick();assert.equal(ui.panel.removalControls.get(id),control);assert.equal(control.querySelector('button').disabled,false);assert.equal(ui.selected.at(-1),id);
});

test('profile errors retain the form and unsupported capabilities never open a default page',async()=>{
 const ui=fixture();ui.setHandler(async()=>({capabilities:[{family:'claude',kind:'desktop-profile',supported:false,reason:'Unsupported on this host'}]}));
 await ui.nodes['add-client'].onclick();const unavailable=ui.document.body.querySelector('[data-client-add-family="claude"]');
 assert.equal(unavailable.disabled,true);assert.equal(unavailable.querySelector('.client-add-type-summary').textContent,'Unsupported on this host');
 unavailable.onclick();assert.equal(ui.document.body.querySelector('form'),null);assert.equal(ui.selected.length,0);assert.equal(ui.calls.length,1);
 ui.document.body.querySelectorAll('button').find(button=>button.textContent==='取消').onclick();assert.equal(ui.document.body.children.length,0);
 ui.setHandler(async body=>{if(body.operation==='save')throw Error('Configuration directory is already used');return {capabilities:[{family:'claude',kind:'desktop-profile',supported:true}]};});
 await ui.nodes['add-client'].onclick();ui.document.body.querySelector('[data-client-add-family="claude"]').onclick();
 const dialog=ui.document.body.children[0],form=dialog.querySelector('form');form.querySelectorAll('input')[1].value='/duplicate';await form.onsubmit({preventDefault(){}});
 assert.equal(dialog.open,true);assert.match(form.querySelector('.error').textContent,/already used/);assert.equal(ui.selected.length,0);
});


test('saved installation inventory loads first and only missing inventory or manual rescan discovers clients',async()=>{
 const ui=fixture();let inventory=true;
 ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[],inventoryAvailable:inventory});
 await ui.panel.loadClients();await ui.panel.loadClients();
 assert.equal(ui.calls.filter(body=>body.action==='scan').length,0);
 inventory=false;await ui.panel.loadClients();
 assert.equal(ui.calls.filter(body=>body.action==='scan').length,1);
 assert.equal(ui.calls.find(body=>body.action==='scan').inventoryOnly,true);
 inventory=true;await ui.panel.loadClients();await ui.panel.scan(true);
 assert.equal(ui.calls.filter(body=>body.action==='scan').at(-1).inventoryOnly,false);
});

test('partial WSL inventory keeps discovered clients and its error until an explicit successful rescan',async()=>{
 const ui=fixture(),client={id:'wsl:'+'a'.repeat(32),kind:'wsl-cli',name:'WSL Codex',installed:true,configured:true,enabled:false};let errors=[{distribution:'Ubuntu',error:'Claude Code inventory unavailable'}];
 ui.setHandler(async body=>body.action==='status'?{backends:{}}:{clients:[client],inventoryAvailable:true,errors});
 await ui.panel.scan();assert.equal(ui.panel.scanError,true);assert.match(ui.nodes['client-scan-status'].textContent,/Ubuntu.*Claude Code inventory unavailable/);assert.equal(ui.panel.clients[0].id,client.id);assert.equal(ui.panel.clients[0].enabled,false);
 await ui.panel.refreshClients();assert.equal(ui.panel.scanError,true);assert.match(ui.nodes['client-scan-status'].textContent,/inventory unavailable/);
 errors=[];await ui.panel.scan(true);assert.equal(ui.panel.scanError,false);assert.doesNotMatch(ui.nodes['client-scan-status'].textContent,/inventory unavailable/);assert.equal(ui.panel.clients[0].id,client.id);
});

test('Antigravity App IDE and CLI paths use the shared default-application form',async()=>{
 for(const english of [false,true]){
  const ui=fixture();if(english)ui.english();const capability={family:'antigravity',kind:'default-application',supported:true};
  const client={id:'antigravity',name:'Antigravity',installed:true,enabled:false};let selected;
  ui.panel.manageClient=async value=>{selected=value.id;};
  ui.setHandler(async body=>body.action==='client-profiles'?body.operation==='save'?{entry:'antigravity',instance:client}:{capabilities:[capability]}:{clients:[client]});
  await ui.panel.addClient();await ui.document.body.children[0].querySelector('[data-client-add-family="antigravity"]').onclick();
  const dialog=ui.document.body.children[0],form=dialog.querySelector('form');
  assert.equal(form.querySelectorAll('input').length,1);
  assert.match(dialog.querySelector('h2').textContent,/Antigravity/);
  assert.match(form.querySelector('.hint').textContent,/app.*IDE.*agy/i);
  assert.match(form.querySelector('.hint').textContent,english?/accounts and chats are preserved/i:/账号和会话不变/);
  if(english)assert.doesNotMatch(form.querySelector('.hint').textContent,/[\u4e00-\u9fff]/);
  form.querySelector('input').value='/user/.gemini/bin/agy';await form.onsubmit({preventDefault(){}});
  assert.deepEqual(JSON.parse(JSON.stringify(ui.calls.find(body=>body.operation==='save'))),{action:'client-profiles',operation:'save',family:'antigravity',kind:'default-application',application:'/user/.gemini/bin/agy'});
  assert.equal(selected,'antigravity');
 }
});

test('missing ZCode can be added through the shared client form without creating an independent profile',async()=>{
 for(const english of [false,true]){
  const ui=fixture();if(english)ui.english();const chosen=[];
  const capability={family:'zcode',kind:'default-application',supported:true};
  const client={id:'zcode',name:'ZCode',installed:true,configured:false,enabled:false};
  ui.setHandler(async body=>body.action==='client-profiles'?body.operation==='save'?{entry:'zcode',instance:client}:{capabilities:[capability]}:body.action==='clients'?{clients:[client]}:{});
  ui.panel.api.choose=async kind=>{chosen.push(kind);return 'F:\\Portable Apps\\ZCode\\ZCode.exe';};
  await ui.panel.addClient();let dialog=ui.document.body.children[0];
  assert.equal(dialog.querySelector('h2').textContent,english?'Add client':'添加客户端');
  const zcode=dialog.querySelector('[data-client-add-family="zcode"]');assert.equal(zcode.querySelector('strong').textContent,'ZCode');assert.equal(zcode.disabled,false);await zcode.onclick();
  dialog=ui.document.body.children[0];const form=dialog.querySelector('form'),inputs=form.querySelectorAll('input');
  assert.equal(inputs.length,1,'Default ZCode has an installation path, not a second home or account');
  await form.querySelectorAll('button').find(button=>button.textContent===(english?'Choose application':'选择应用程序')).onclick();
  assert.deepEqual(chosen,['file']);assert.match(inputs[0].value,/Portable Apps/);
  inputs[0].value='/custom/ZCode.AppImage';await form.onsubmit({preventDefault(){}});
  const saved=JSON.parse(JSON.stringify(ui.calls.find(call=>call.operation==='save')));
  assert.deepEqual(saved,{action:'client-profiles',operation:'save',family:'zcode',kind:'default-application',application:'/custom/ZCode.AppImage'});
  assert.equal(ui.selected.at(-1),'zcode');assert.equal(dialog.open,false);
  assert.ok(!ui.calls.some(call=>['toggle-client','connect-claude','zcode-official-login'].includes(call.action)));
 }
});

test('already present ZCode is not offered as a duplicate client',async()=>{
 const ui=fixture();ui.setHandler(async()=>({capabilities:[{family:'zcode',kind:'default-application',supported:false,reason:'ZCode 客户端已存在，请使用已有管理入口'}]}));
 await ui.panel.addClient();const button=ui.document.body.children[0].querySelector('[data-client-add-family="zcode"]');
 assert.equal(button.querySelector('strong').textContent,'ZCode');assert.equal(button.querySelector('.client-add-type-value'),null);
 assert.equal(button.querySelector('.client-add-type-summary').textContent,'ZCode 客户端已存在，请使用已有管理入口');assert.equal(button.disabled,true);
 assert.equal(button.attributes['aria-describedby'],button.querySelector('.client-add-type-summary').id);
 button.onclick();assert.equal(ui.document.body.children[0].querySelector('form'),null);assert.equal(ui.calls.length,1);
});

test('Add client keeps separate local/WSL path drafts and submits only the chosen environment once',async()=>{
 const ui=fixture();ui.panel.api.platform='win32';let finishList, finishSave;
 ui.setHandler(request=>request.operation==='list'?new Promise(resolve=>finishList=resolve):
   request.operation==='save'?new Promise((_,reject)=>finishSave=reject):Promise.resolve({clients:[]}));
 const first=ui.panel.addClient();await ui.panel.addClient();assert.equal(ui.calls.length,1);
 finishList({capabilities:[{family:'codex',kind:'codex-local',supported:true,wslSupported:true}]});await first;
 const dialog=ui.document.body.children[0];await dialog.querySelector('[data-client-add-family="codex"]').onclick();
 const form=dialog.querySelector('form'),[name,distribution,user,home]=form.querySelectorAll('input');
 const local=form.querySelector('[data-env-btn="local"]'),wsl=form.querySelector('[data-env-btn="wsl"]');
 assert.equal(local.attributes['aria-pressed'],'true');assert.equal(distribution.disabled,true);
 name.value='Local profile';home.value='C:/fixture/.codex';wsl.onclick();assert.equal(wsl.attributes['aria-pressed'],'true');
 assert.equal(distribution.disabled,false);assert.equal(home.value,'');
 name.value='Fixture profile';distribution.value='Ubuntu-24.04';home.value='/home/tester/.codex';
 user.value='other';user.oninput();assert.equal(home.placeholder,'/home/other/.codex');assert.equal(home.value,'/home/tester/.codex');
 user.value='tester';user.oninput();
 local.onclick();assert.equal(home.value,'C:/fixture/.codex');assert.equal(name.value,'Local profile');assert.equal(user.disabled,true);
 name.value='Scanned local profile';
 wsl.onclick();assert.equal(home.value,'/home/tester/.codex');assert.equal(name.value,'Fixture profile');assert.equal(distribution.value,'Ubuntu-24.04');assert.equal(user.value,'tester');
 const pending=form.onsubmit({preventDefault(){}});await form.onsubmit({preventDefault(){}});
 assert.equal(form.attributes['aria-busy'],'true');assert.equal(wsl.disabled,true);
 const requests=ui.calls.filter(call=>call.operation==='save');
 assert.deepEqual(JSON.parse(JSON.stringify(requests)),[{action:'client-profiles',operation:'save',family:'codex',kind:'wsl-cli',distribution:'Ubuntu-24.04',user:'tester',home:'/home/tester/.codex',label:'Fixture profile'}]);
 finishSave(Error('Fixture save failed'));await pending;
 assert.equal(form.querySelector('[role="alert"]').textContent,'Fixture save failed');assert.equal(home.value,'/home/tester/.codex');assert.equal(wsl.disabled,false);
});

test('official login can explicitly retry unavailable storage without status polling probing it',async()=>{
 const ui=fixture(),client={id:'zcode',name:'ZCode',installed:true,configured:true,connectionModes};ui.panel.clients=[client];
 const state={configured:false,available:true,secureStorageAvailable:false,link:'https://zcode.z.ai/pair?fixture=storage'};let attempts=0;
 ui.setHandler(async request=>{
  if(request.action==='clients')return {clients:[client]};
  if(request.action==='zcode-official-login'){attempts++;if(attempts===1)throw Error('Keyring locked');state.secureStorageAvailable=true;state.configured=true;}
  return {...state};
 });
 await ui.panel.manageClient(client);const login=ui.pages.get('zcode').querySelector('[data-official-action="login"]');
 assert.equal(login.disabled,false);await login.onclick();assert.equal(attempts,1);assert.equal(login.disabled,false);
 await ui.poll();assert.equal(attempts,1,'Background status never starts another login/storage operation');
 await login.onclick();assert.equal(attempts,2);assert.equal(state.configured,true);
});

test('Codex alone creates no other account editors or account reads; invisible lists stop their timer',async()=>{
  const ui=fixture({accounts:true});
  ui.panel.clients=[{id:'codex',enabled:true},{id:'claude',enabled:true,nativeEnabled:false},{id:'deepseek',enabled:false}];
  ui.panel.renderClients();
  assert.deepEqual(Object.keys(ui.panel.accountPanels),[]);assert.equal(ui.calls.length,0);
  assert.equal(ui.panel.pollInterval,15000);assert.equal(ui.timers.filter(Boolean).length,1);
  ui.nodes['clients-page'].hidden=true;ui.panel.syncPolling();
  assert.equal(ui.timers.filter(Boolean).length,0);
  ui.nodes['clients-page'].hidden=false;ui.panel.clients[2].enabled=true;ui.panel.renderClients();
  assert.deepEqual(ui.calls,[],'the gateway is not known to be running, so there is no wallet slot');
  ui.panel.gatewayRunning=true;ui.panel.renderClients();await new Promise(setImmediate);
  assert.ok(ui.all().some(node=>node.dataset.clientAccount==='deepseek'));
  assert.deepEqual(Object.keys(ui.panel.accountPanels),[],'a home wallet does not mount a hidden detail editor');
  assert.deepEqual(ui.calls.map(call=>[call.provider,call.operation]),[['deepseek','list']]);
  await ui.panel.manageClient(ui.panel.clients[2]);await new Promise(setImmediate);
  assert.deepEqual(Object.keys(ui.panel.accountPanels),['deepseek'],'the actual detail view still creates its editor');
  assert.ok(!ui.calls.some(call=>call.provider==='claude'));
});

test('DSH missing connector repair previews paths and requires the explicit repair acknowledgement',async()=>{
 const ui=fixture();ui.english();ui.panel.clients=[];
 ui.setHandler(async body=>body.action==='deepseek-recovery-preview'?{token:'repair-token',canRecover:true,configurationRepair:true,oldDirectory:'F:/old/desktop-sessions/deepseek',newDirectory:'F:/gateway/desktop-sessions/deepseek'}:body.action==='status'?{backends:{}}:{clients:[]});
 await ui.panel.recoverDeepseek(true);
 const confirmation=ui.calls.find(row=>row.action==='deepseek-recovery-confirm');
 assert.equal(confirmation.confirmConfigurationRepair,true);assert.equal(confirmation.token,'repair-token');assert.equal(confirmation.acknowledgeUnknown,undefined);
 assert.match(ui.prompts[0],/backed up/);assert.match(ui.prompts[0],/F:\/old/);assert.match(ui.prompts[0],/F:\/gateway/);assert.doesNotMatch(ui.prompts[0],/[\u4e00-\u9fff]/);
 const cancelled=fixture();cancelled.panel.clients=[];cancelled.confirm(false);cancelled.setHandler(async body=>body.action==='deepseek-recovery-preview'?{token:'cancel',canRecover:true,configurationRepair:true,oldDirectory:'old',newDirectory:'new'}:body.action==='status'?{backends:{}}:{clients:[]});
 await cancelled.panel.recoverDeepseek(true);assert.equal(cancelled.calls.some(row=>row.action==='deepseek-recovery-confirm'),false);
});

test('DSH legacy source repair explains in-place preservation before the existing confirmation',async()=>{
 const ui=fixture();ui.english();ui.panel.clients=[];
 ui.setHandler(async body=>body.action==='deepseek-recovery-preview'?{token:'source-repair',canRecover:true,configurationRepair:true,sourceRepair:true,oldDirectory:'F:/original/deepseek',newDirectory:'F:/original/deepseek'}:body.action==='status'?{backends:{}}:{clients:[]});
 await ui.panel.recoverDeepseek(true);
 assert.match(ui.prompts[0],/original directory/);assert.match(ui.prompts[0],/Credentials and bindings will be preserved/);
 assert.doesNotMatch(ui.prompts[0],/directory is missing|[\u4e00-\u9fff]/);
 const confirmed=ui.calls.find(row=>row.action==='deepseek-recovery-confirm');
 assert.equal(confirmed.confirmConfigurationRepair,true);assert.equal(confirmed.token,'source-repair');
});


test('Antigravity management keeps exact manual model after catalog refresh failure',async()=>{
 const ui=fixture(),client={id:'antigravity',name:'Antigravity',enabled:true,capabilities:{management:true}};ui.panel.clients=[client];let fail=false;
 const state={enabled:true,surfaces:[{id:'app',name:'APP',connected:true,historyAvailable:true,sessions:[{id:'chat',model:'original'}]}],permissionOptions:[]};
 ui.setHandler(async body=>{if(body.operation==='settings')return {status:'accepted'};if(body.operation!=='catalog')return state;if(fail)throw Error('temporary directory failure');return {models:[{id:'original'}],cache:{identity:'verified-account',updatedAt:100},capabilities:{models:true,effort:false,manualModels:true}};});
 await ui.panel.manageClient(client);await new Promise(setImmediate);const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]'),model=root.querySelector('[aria-label="模型"]'),manual=root.querySelector('[aria-label="手动输入模型"]');
 model.value='__manual__';model.onchange();manual.value='MODEL_EXPLICIT_525';manual.oninput();fail=true;await root.querySelectorAll('button').find(b=>b.textContent==='刷新模型').onclick();
 await root.querySelectorAll('button').find(b=>b.textContent==='重新加载').onclick();assert.equal(manual.value,'MODEL_EXPLICIT_525');assert.equal(manual.disabled,false);assert.equal(root.querySelector('.project-picker-models').querySelector('.error').textContent,'');
 await root.querySelectorAll('button').find(b=>b.textContent==='应用模型').onclick();const write=ui.calls.find(body=>body.operation==='settings');assert.equal(write.model,'MODEL_EXPLICIT_525');assert.equal(write.manualModel,true);assert.equal(write.modelCatalogIdentity,'verified-account');
});

test('Antigravity cached source keeps manual entry when its next directory read fails',async()=>{
 const ui=fixture(),client={id:'antigravity',name:'Antigravity',enabled:true,capabilities:{management:true}};ui.panel.clients=[client];let fail=false;
 const state={enabled:true,surfaces:['app','ide'].map(id=>({id,name:id,connected:true,historyAvailable:true,sessions:[{id:id+'-chat',model:'original'}]})),permissionOptions:[]};
 ui.setHandler(async body=>{if(body.operation!=='catalog')return state;if(fail)throw Error('offline');return {models:[{id:'original'}],cache:{identity:body.surface,updatedAt:100},capabilities:{models:true,manualModels:true,effort:false}};});
 await ui.panel.manageClient(client);await new Promise(setImmediate);const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]'),source=root.querySelector('[aria-label="会话来源"]'),model=root.querySelector('[aria-label="模型"]');
 source.value='ide';await source.onchange();fail=true;source.value='app';await source.onchange();assert.ok(model.children.some(row=>row.value==='__manual__'));model.value='__manual__';model.onchange();const manual=root.querySelector('[aria-label="手动输入模型"]');assert.equal(manual.disabled,false);assert.equal(manual.hidden,false);assert.equal(root.querySelector('[aria-label="思考强度"]').parent.hidden,true);
});

test('Antigravity management preserves currentEffort and enables saving effort-only changes',async()=>{
 const ui=fixture(),client={id:'antigravity',name:'Antigravity',enabled:true,capabilities:{management:true}};ui.panel.clients=[client];
 const state={enabled:true,surfaces:[{id:'app',name:'APP',connected:true,historyAvailable:true,sessions:[{id:'chat',model:'gemini-pro',effort:'low'}]}],permissionOptions:[]};
 ui.setHandler(async body=>{
  if(body.operation==='settings'){state.surfaces[0].sessions[0].effort=body.effort;return {status:'accepted'};}
  if(body.operation!=='catalog')return state;
  return {models:[{id:'gemini-pro',name:'Gemini Pro',efforts:['low','medium','high'],defaultEffort:'medium'}],cache:{identity:'verified-account',updatedAt:100},capabilities:{models:true,effort:true,manualModels:true,manualEffort:false}};
 });
 await ui.panel.manageClient(client);await new Promise(setImmediate);
 const root=ui.pages.get('antigravity').querySelector('[data-antigravity-management]');
 const effort=root.querySelector('[aria-label="思考强度"]'),save=root.querySelectorAll('button').find(b=>b.textContent==='应用模型');
 assert.equal(effort.value,'low');assert.equal(save.disabled,true);
 effort.value='high';effort.onchange();assert.equal(save.disabled,false);
 await save.onclick();
 const write=ui.calls.find(body=>body.operation==='settings');
 assert.equal(write.model,'gemini-pro');assert.equal(write.effort,'high');
});
