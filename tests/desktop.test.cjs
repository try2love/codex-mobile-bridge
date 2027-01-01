'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const path=require('node:path');
const {workerFor,runWorker}=require('../desktop/shared/controller.cjs');
const {createTray,primaryUrl}=require('../desktop/shell/tray.cjs');
const i18n=require('../desktop/shared/i18n.js');

test('language normalization and error translation preserve unknown details',()=>{
  assert.equal(i18n.normalize('en-US'),'en');assert.equal(i18n.normalize('zh-TW'),'zh-CN');
  assert.equal(i18n.normalize(null),'zh-CN');
  assert.equal(i18n.translate('运行中','en'),'Running');
  assert.equal(i18n.translate("Error invoking remote method 'bridge:save': Error: 新密码至少需要 12 个字符",'en'),i18n.english['新密码至少需要 12 个字符']);
  assert.equal(i18n.translate('C:\\private\\未知.log','en'),'C:\\private\\未知.log');
});

test('tray prefers public HTTPS and rejects non-web addresses',()=>{
  assert.equal(primaryUrl(['file:///private','http://127.0.0.1:8787','http://192.168.1.2:8787']),'http://192.168.1.2:8787');
  assert.equal(primaryUrl(['http://192.168.1.2:8787','https://example.com']),'https://example.com');
  assert.equal(primaryUrl(['javascript:alert(1)','https://user:pass@example.com']),undefined);
});

async function trayFixture(t){
  let menu,destroyed=false,quit=false,opened=false,copied,error,failStop=false,renders=0;
  const state={runtime:{running:true},urls:['http://127.0.0.1:8787','https://example.com']};
  const actions=[];
  const tray=createTray({
    Tray:class{on(){}setToolTip(){}setContextMenu(value){menu=value;renders++;}destroy(){destroyed=true;}},
    Menu:{buildFromTemplate:value=>value},icon:'icon',show:()=>{opened=true;},t,
    worker:async action=>{if(action==='snapshot')return state;actions.push(action);if(failStop)throw Error('stop failed');state.runtime.running=false;},
    open:async()=>{opened=true;},copy:async value=>{copied=value;},quit:()=>{quit=true;},onError:value=>{error=value;},
  });
  tray.observe(state);
  return {tray,state,actions,find:text=>menu.find(item=>item.label?.includes(text)),publish:()=>tray.observe(state),
    fail:()=>{failStop=true;},result:()=>({destroyed,quit,opened,copied,error,renders})};
}

test('unchanged tray snapshots reuse the menu; URL and busy changes remain immediate',async()=>{
  const ui=await trayFixture(),before=ui.result().renders;
  for(let i=0;i<10;i++)ui.publish();
  assert.equal(ui.result().renders,before);
  ui.state.urls=['https://new.example.com'];ui.publish();
  assert.equal(ui.result().renders,before+1);
  await ui.find('复制手机').click();
  assert.equal(ui.result().copied,'https://new.example.com');
  assert.equal(ui.result().renders,before+3);ui.tray.dispose();
});

test('tray can stop then quit and dispose without duplicate operations',async()=>{
  const ui=await trayFixture();await ui.find('复制手机').click();assert.equal(ui.result().copied,'https://example.com');
  await ui.find('停止网关').click();assert.deepEqual(ui.actions,['stop']);assert.equal(ui.result().quit,true);
  ui.tray.dispose();assert.equal(ui.result().destroyed,true);
});

test('tray observations do not read state until an address is requested',async()=>{
  let menu,reads=0,copied;
  const state=url=>({runtime:{running:true},urls:[url]});
  const tray=createTray({Tray:class{on(){}setToolTip(){}setContextMenu(value){menu=value;}destroy(){}},
    Menu:{buildFromTemplate:v=>v},worker:async()=>{reads++;return state('https://verified.test');},copy:url=>{copied=url;}});
  for(let i=0;i<10;i++)tray.observe(state('https://first.test'));
  assert.equal(reads,0);
  await menu.find(item=>item.label?.includes('复制手机')).click();
  assert.equal(reads,1);assert.equal(copied,'https://verified.test');
  tray.dispose();
});

test('tray can relabel without changing gateway state',async()=>{
  let language='zh-CN';const ui=await trayFixture(text=>i18n.translate(text,language));
  assert.ok(ui.find('打开控制面板'));language='en';ui.tray.relabel();
  assert.ok(ui.find('Open control panel'));assert.ok(ui.find('Stop gateway and quit'));
  assert.deepEqual(ui.actions,[]);ui.tray.dispose();
});

test('tray never quits after a failed stop or stops an unmanaged port',async()=>{
  const ui=await trayFixture();ui.fail();await ui.find('停止网关').click();assert.equal(ui.result().quit,false);assert.match(ui.result().error.message,/stop failed/);
  ui.state.runtime={running:false,portOccupied:true};ui.publish();assert.equal(ui.find('停止网关').enabled,false);assert.equal(ui.find('打开手机').enabled,false);ui.tray.dispose();
});

test('quitting only the controller leaves the gateway untouched',async()=>{
  const ui=await trayFixture();ui.find('保留网关').click();assert.equal(ui.result().quit,true);assert.deepEqual(ui.actions,[]);ui.tray.dispose();
});
test('packaged launch uses bundled runtime and literal data directory',()=>{
  const result=workerFor({packaged:true,resources:'/app resources',root:'/source',dataDir:'/my data'});
  assert.equal(result.dataDir,'/my data');assert.equal(result.executable,path.join('/app resources','gateway',process.platform==='win32'?'codex-mobile-gateway.exe':'codex-mobile-gateway'));
});
test('file-transfer settings reach the worker through the IPC allowlist',async()=>{
  const script="let value='';process.stdin.on('data',data=>value+=data);process.stdin.on('end',()=>console.log(JSON.stringify({ok:true,result:{action:process.argv[1],payload:JSON.parse(value)}})));";
  const result=await runWorker({executable:process.execPath,prefix:['-e',script],dataDir:'/fixture'},'transfer-settings',{clickDownloadMiB:60});
  assert.deepEqual(result,{action:'transfer-settings',payload:{clickDownloadMiB:60}});
});
test('named Webhook edits reach the worker through the IPC allowlist',async()=>{
  const script="let value='';process.stdin.on('data',data=>value+=data);process.stdin.on('end',()=>console.log(JSON.stringify({ok:true,result:{action:process.argv[1],payload:JSON.parse(value)}})));";
  const payload={action:'delete',webhookId:'named-1'};
  const result=await runWorker({executable:process.execPath,prefix:['-e',script],dataDir:'/fixture'},'webhook-endpoint',payload);
  assert.deepEqual(result,{action:'webhook-endpoint',payload});
});
test('unknown IPC action cannot become a command',async()=>{await assert.rejects(runWorker({executable:'unused',dataDir:'unused'},'shell'),/未知操作/);});
test('development cannot launch a separate desktop worker',()=>{
  assert.throws(()=>workerFor({packaged:false,root:'/source path',dataDir:'/data'}),/Rust desktop/);
});

function editorNodes(ui){return descendants(ui.nodes.get('connection-editor-host'));}
function openFirstConnection(ui){return descendants(ui.nodes.get('connections')).find(node=>node.className==='network-gear').click();}
function descendants(node){return [node,...(node.children||[]).flatMap(descendants)];}

// Exercise the real renderer's start and polling handlers with a controlled
// backend and clock. DOM layout and input editing are outside these checks.
async function renderer(initialLanguage='zh-CN',{autoStart=false,hidden=false,loginStartup,AccountsPanel,DesktopConnectionsPanel,platform='darwin',desktopServiceMode}={}){
  const fs=require('node:fs'),vm=require('node:vm');
  const nodes=new Map();
  function node(){return {cloneNode:()=>node(),parentNode:{insertBefore(){}},showModal(){this.open=true;},close(){this.open=false;this.onclose?.();},getAnimations(){return [];},animate(){},scrollIntoView(){},focus(){},addEventListener(){},closest(selector){return selector==='label'?node():null;},querySelector(){return null;},value:'',checked:false,hidden:false,textContent:'',dataset:{},
    classList:{toggle(){},add(){},contains(){return false;}},before(item){this.beforeNode=item;},get options(){return this.children||[];},click(){return this.onclick?.();},append(...items){this.children=(this.children||[]).concat(items);},replaceChildren(...items){this.children=items;},attributes:{},setAttribute(key,value){this.attributes[key]=value;},removeAttribute(key){delete this.attributes[key];},querySelectorAll(){return [];}};}
  const html=fs.readFileSync(path.join(__dirname,'../desktop/index.html'),'utf8');
  for(const match of html.matchAll(/\bid="([^"]+)"/g))nodes.set(match[1],node());
  for(const match of html.matchAll(/<input [^>]*id="([^"]+)"[^>]*>/g)){
    if(match[0].includes('type="checkbox"'))nodes.get(match[1]).type='checkbox';
  }
  nodes.set('clients-page',node());
  const languageButtons=['zh','en'].map(language=>Object.assign(node(),{dataset:{setLanguage:language}}));
  nodes.get('update-cache-list').querySelectorAll=()=>nodes.get('update-cache-list').children?.flatMap(row=>row.children||[]).filter(child=>child.type==='checkbox')||[];
  const value={loginStartup,runtime:{running:false,portOccupied:false,supportsNotifications:true},
    preferences:{port:8787,lan:true,tunnel:false,autoStart,connections:[]},
    auth:{mode:'password',username:'admin'},notifications:{enabled:false,server:'https://ntfy.sh',topic:'',webhookTemplates:{generic:'{"event":"{{event}}"}',feishu:JSON.stringify({msg_type:'text',content:{text:'{{title}}\n{{body}}\n{{url}}'}}),dingtalk:'{"msgtype":"text"}',discord:'{"content":"{{body}}"}',telegram:'{"chat_id":"","text":"{{body}}"}'}},
    notificationStatus:{},origins:[],urls:[],dataDir:'/test',credentialsAvailable:false};
  let now=1000,subscriber,gateway;
  const calls=[],nativeTitles=[];
  const api={platform,desktopServiceMode,setTitle:async title=>{nativeTitles.push(title);},account:async()=>({visible:false}),language:async()=>initialLanguage,setLanguage:async value=>value,snapshot:async()=>{calls.push('snapshot');return structuredClone(value);},start:async()=>{calls.push('start');return {started:true,message:'正在启动网关'};},
    save:async payload=>{value.preferences={...value.preferences,...payload.preferences};value.auth={...value.auth,...payload.auth};return structuredClone(value);},logs:async()=>({text:''}),notificationWatches:async()=>({watches:[]}),onEvents:callback=>{subscriber=callback;}};
  api.startupSettings=async changes=>{
    value.preferences.autoStart=changes.autoStart;
    if('loginStartup' in changes)value.loginStartup.enabled=changes.loginStartup;
    return structuredClone({autoStart:changes.autoStart,loginStartup:value.loginStartup});
  };
  api.cliAccess=async payload=>{calls.push({cliAccess:structuredClone(payload)});return payload.operation==='environments'?{provider:payload.provider,environments:[]}:{provider:payload.provider,entry:payload.entry,identity:'fixture-identity',available:true,accounts:[],blockers:[],capabilities:{switch:true,models:true}};};
  const DesktopOverview=class{
    widgets={syncVisibility(){}};
    refreshClients(){}
    renderAddressStatus(){}
    render(snapshot,actions){gateway={running:snapshot.runtime.running,...actions};nodes.get('hero-port-chip').disabled=false;}
  };
  const context=vm.createContext({window:{bridgeDesktop:api,addEventListener(){}},AccountsPanel,DesktopConnectionsPanel,DesktopOverview,Option:function(text,value){return Object.assign(node(),{textContent:text,value});},
    localStorage:{getItem(){return null;},setItem(){}},document:{body:node(),head:{append(script){script.onload?.();}},hidden,addEventListener(name,fn){this[name]=fn;},documentElement:{},getElementById:id=>nodes.get(id),createElement:node,querySelector:()=>node(),querySelectorAll:selector=>selector==='[data-set-language]'?languageButtons:[]},
    URL,Date:class extends Date{static now(){return now;}},setTimeout(){},clearTimeout(){},clearInterval(){},setInterval(){}});
  for(const name of ['web/shared/i18n.js','desktop/shared/secret-fields.js','desktop/shared/controls.js','desktop/features/connections/tailscale-editor.js','desktop/features/connections/credentials.js','desktop/features/connections/connection-editor.js','desktop/features/connections/network-settings.js','desktop/features/connections/connections.js','desktop/features/connections/pairing.js','web/features/accounts/account.js','desktop/features/notifications/watches.js','desktop/features/notifications/notifications.js','web/features/accounts/wsl-accounts.js','web/shared/quota-continuation.js','desktop/features/maintenance/updates.js','desktop/features/maintenance/maintenance.js','desktop/shell/renderer.js'])vm.runInContext(fs.readFileSync(path.join(__dirname,'..',name),'utf8'),context);
  await new Promise(setImmediate);
  const run=code=>vm.runInContext(code,context);
  return {nodes,value,context,api,calls,nativeTitles,run,languageButtons,get gateway(){return gateway;},publish:event=>subscriber(structuredClone(event)),poll:()=>run('refresh()'),advance:ms=>{now+=ms;},start:()=>nodes.get('start').onclick()};
}

test('localized page title remains synchronized with the native desktop title',async()=>{
  const ui=await renderer();
  assert.equal(ui.nativeTitles.at(-1),'Codex 手机网关');
  await ui.languageButtons.find(button=>button.dataset.setLanguage==='en').click();
  assert.equal(ui.nativeTitles.at(-1),'Codex Mobile Bridge');
});

test('a new desktop event supersedes an older pending snapshot without refetching',async()=>{
  const ui=await renderer();let resolve;
  const before=structuredClone(ui.value);
  ui.api.snapshot=()=>new Promise(done=>{resolve=done;});
  const old=ui.poll();
  ui.publish({snapshot:{...before,runtime:{running:true,supportsNotifications:true},urls:['http://localhost:8787/']}});
  resolve(before);await old;
  assert.equal(ui.run('snapshot.runtime.running'),true);
});

test('event snapshots cannot replace the active profile while network settings are being saved',async()=>{
  const ui=await renderer();let finish;const calls=[];
  const previous=structuredClone(ui.value);
  ui.api.networkSettings=payload=>{calls.push(payload);return new Promise(resolve=>finish=resolve);};
  const pending=ui.run("applyNetwork({setting:'port',value:8888})");
  ui.publish({snapshot:{...structuredClone(ui.value),dataDir:'/stale-profile',preferences:{...ui.value.preferences,port:9999}}});
  assert.equal(ui.run('snapshot.dataDir'),'/test');assert.equal(ui.run('snapshot.preferences.port'),8787);
  assert.equal(ui.nodes.get('start').disabled,true,'saving keeps the network action guard');
  ui.value.preferences.port=8888;
  ui.value.urls=['http://127.0.0.1:8888/'];
  finish({applied:true});await pending;
  ui.publish({snapshot:previous});
  assert.equal(calls[0].dataDir,'/test');assert.equal(ui.run('snapshot.preferences.port'),8888);
  assert.equal(ui.run('snapshot.urls[0]'),'http://127.0.0.1:8888/');
  assert.equal(ui.nodes.get('start').disabled,false);
});

test('a snapshot started before saving general settings cannot replace the saved result',async()=>{
  const ui=await renderer();let finish;const before=structuredClone(ui.value);
  ui.api.snapshot=()=>new Promise(resolve=>finish=resolve);const reading=ui.poll();
  ui.nodes.get('auto-start').checked=true;
  await ui.nodes.get('auto-start').onchange();
  assert.equal(ui.run('snapshot.preferences.autoStart'),true);
  finish(before);await reading;assert.equal(ui.run('snapshot.preferences.autoStart'),true);
});

test('desktop tab transitions update visibility before Codex account polling resumes',async()=>{
  const events=[],accounts={dataset:{panel:'accounts'},hidden:true},overview={dataset:{panel:'overview'},hidden:false};
  const ui=await renderer('zh-CN',{AccountsPanel:class{
    attachApiAccess(panel,details){this.apiAccess=panel;this.apiDetails=details;}
    visible(){return !accounts.hidden;}
    refresh(){events.push(['refresh',accounts.hidden]);}
    resume(){events.push(['resume',accounts.hidden]);}
    render(){}
  }});
  ui.context.document.querySelectorAll=selector=>selector==='[data-panel]'?[accounts,overview]:[];
  events.length=0;
  ui.run("tab('accounts')");ui.run("tab('overview')");ui.run("tab('accounts')");
  assert.deepEqual(events,[['refresh',false],['resume',true],['refresh',false]]);
});

test('Tauri keeps the original quota setting visible but never calls the unavailable continuation action',async()=>{
  const ui=await renderer('zh-CN',{desktopServiceMode:'cli-only'}),requests=[];
  ui.api.accounts=async value=>{requests.push(value);return {enabled:false,tasks:[]};};
  const setting=ui.nodes.get('quota-continue-setting'),input=ui.nodes.get('quota-continue-enabled');
  await ui.context.document['bridge-client-config']({detail:'codex'});
  ui.run("tab('accounts')");
  assert.equal(setting.hidden,false);
  assert.equal(input.disabled,true);
  assert.equal(ui.nodes.get('quota-continue-error').textContent,'');
  assert.deepEqual(requests,[]);
});

test('maintenance discards startup, transfer and log replies from a previous profile',async()=>{
  const ui=await renderer();
  let startup,transfer,logs;
  ui.api.startupSettings=(value,directory)=>{
    assert.equal(directory,'/test');assert.deepEqual({...value},{autoStart:true});
    return new Promise(done=>startup=done);
  };
  ui.api.transferSettings=()=>new Promise(done=>transfer=done);
  ui.api.logs=()=>new Promise(done=>logs=done);
  const toggle=ui.nodes.get('auto-start');
  toggle.checked=true;
  const pending=[toggle.onchange(),ui.run('maintenance.transfer()'),ui.run('maintenance.logs()')];
  ui.value.dataDir='/second';
  await ui.poll();
  startup({autoStart:true});transfer({clickDownloadMiB:72});logs({text:'private'});
  await Promise.all(pending);
  assert.equal(toggle.checked,false);
  assert.equal(ui.nodes.get('file-limit-value').textContent,'');
  assert.equal(ui.nodes.get('log-output').textContent,'');
  assert.equal(ui.run('dirty'),false);
});

test('client account controls cannot dirty or block saving the gateway, and a gateway draft links to its field',async()=>{
  const ui=await renderer();
  const field=ui.nodes.get('codex-home'),settings=ui.nodes.get('settings');
  const codexPanel={dataset:{panel:'accounts'}},client={dataset:{panel:'accounts'}};
  field.id='codex-home';field.type='text';field.closest=selector=>selector==='[data-panel]'?codexPanel:null;
  field.validity={valid:true};
  // Agent account editors mount after the first snapshot. Their required name and auth fields
  // share an empty DOM id, have different defaults and are saved by the account API.
  const independent=['','bearer'].map(value=>({id:'',value,dataset:{},validity:{valid:false},
    closest:selector=>selector==='[data-panel]'?client:null}));
  settings.querySelectorAll=()=>[field];
  ui.run('dirty=false;render(snapshot)');
  settings.querySelectorAll=()=>[field,...independent];
  ui.run('updateDirty()');assert.equal(ui.run('dirty'),false);
  field.value='/tmp/custom-codex';ui.run('updateDirty()');assert.equal(ui.run('dirty'),true);
  assert.equal(field.dataset.unsaved,'true');
  let focused=false;field.focus=()=>{focused=true;};
  const list=ui.nodes.get('dirty-fields');
  assert.equal(list.children.length,1);list.children[0].click();
  assert.equal(ui.run('activeTab'),'accounts');assert.equal(focused,true);
  ui.context.tab('network');
  assert.equal(ui.nodes.get('save-bar').hidden,true);
  ui.context.tab('overview');
  assert.equal(ui.nodes.get('save-bar').hidden,false);
  assert.equal(list.children.length,1);
  field.value='';ui.run('updateDirty()');assert.equal(ui.run('dirty'),false);
  field.value='/tmp/custom-codex';ui.run('updateDirty()');
  await settings.onsubmit({preventDefault(){}});
  assert.equal(ui.context.collect().preferences.codexHome,'/tmp/custom-codex');assert.equal(ui.run('dirty'),false);
  assert.equal(field.dataset.unsaved,undefined);assert.equal(independent[1].value,'bearer');
});

test('Tailscale detection fills a read-only URL and preserves its unsaved identity across polls',async()=>{
  const ui=await renderer('en');
  ui.value.preferences.connections=[{id:'ts',name:'',enabled:true,accessMode:'tailscale',publicUrl:'',tailscaleMode:'funnel',tailscalePort:443,tailscaleNodeId:''}];
  await ui.poll();
  ui.api.tailscaleSetup=async ({draftPort})=>{
    assert.equal(draftPort,443);
    return {state:'ready',url:'https://mac.example.ts.net',nodeId:'n123'};
  };
  await openFirstConnection(ui);
  await ui.poll();
  const url=editorNodes(ui).find(node=>node.dataset.connectionField==='publicUrl');
  assert.equal(url.readOnly,true);
  assert.equal(url.value,'https://mac.example.ts.net');
  assert.equal(ui.run('editedConnection.tailscaleNodeId'),'n123');
});

test('existing tunnels normalize addresses and expose the NAS upstream when selected',async()=>{
  const ui=await renderer();
  ui.run("openConnectionEditor({id:'entry',accessMode:'external',publicUrl:''})");
  const controls=editorNodes(ui);
  const url=controls.find(node=>node.dataset.connectionField==='publicUrl');
  assert.equal(url.required,true);
  for(const [input,expected] of [
    ['http://bridge.example.com','http://bridge.example.com'],
    ['bridge.example.com/path','bridge.example.com/path'],
    ['[192.0.2.42]','[192.0.2.42]'],
    ['[2001:db8::42]:8443','https://[2001:db8::42]:8443'],
    ['2001:db8::42','https://[2001:db8::42]'],
    ['192.0.2.42','https://192.0.2.42'],
  ]){
    url.value=input;url.oninput();url.onblur();
    assert.equal(ui.run('editedConnection.publicUrl'),expected);
  }
  assert.equal(controls.some(node=>node.dataset.connectionField==='proxyUpstream'),false);
  const location=controls.find(node=>node.dataset.connectionField==='targetLocation');
  location.value='nas';location.onchange();
  assert.ok(editorNodes(ui).some(node=>node.dataset.connectionField==='proxyUpstream'));
});

test('Windows packaged smoke disables each connection through its live network transaction',async()=>{
  const fs=require('node:fs'),vm=require('node:vm'),ui=await renderer();
  ui.value.preferences.connections=[
    {id:'smoke-server',enabled:true,accessMode:'server'},
    {id:'smoke-nas',enabled:true,accessMode:'nas'},
    {id:'smoke-quick',enabled:false,accessMode:'quick'}
  ];
  await ui.poll();
  const requests=[];
  ui.api.networkSettings=async edit=>{
    requests.push(edit);
    await new Promise(setImmediate);
    if(edit.setting==='connection')ui.value.preferences.connections=ui.value.preferences.connections.map(row=>row.id===edit.id?edit.value:row);
    else ui.value.preferences[edit.setting]=edit.value;
    return {applied:true};
  };
  const document=ui.context.document,lookup=document.getElementById;
  const interactive=node=>{
    if(node?.type==='checkbox'||node===ui.nodes.get('lan')){
      node.click=()=>{node.checked=!node.checked;return node.onchange?.();};
      node.dispatchEvent=event=>node['on'+event.type]?.(event);
    }
    return node;
  };
  document.getElementById=id=>interactive(lookup(id)||descendants(ui.nodes.get('connections')).find(node=>node.id===id));
  document.querySelectorAll=selector=>selector==='[data-connection-field=enabled]'?descendants(ui.nodes.get('connections')).filter(node=>node.dataset?.connectionField==='enabled').map(interactive):[];
  const select=document.querySelector;
  document.querySelector=selector=>selector==='[data-tab=network]'?{click(){}}:select(selector);
  ui.nodes.get('settings').requestSubmit=()=>ui.nodes.get('settings').onsubmit({preventDefault(){}});
  ui.context.Event=class{constructor(type){this.type=type;}};
  const source=fs.readFileSync(path.join(__dirname,'../scripts/smoke-windows.cjs'),'utf8');
  const start=source.indexOf('    // Only local access is started.');
  const end=source.indexOf("    assert.equal(await client.evaluate('snapshot.preferences.lan'),false);",start);
  assert.ok(start>=0&&end>start);
  await vm.runInNewContext('(async()=>{'+source.slice(start,end)+'})()',{
    client:{evaluate:async expression=>ui.run(expression)},
    until:async(callback,label)=>{for(let n=0;n<20;n++){if(await callback())return;await new Promise(setImmediate);}throw Error(label+' timed out');}
  });
  assert.deepEqual(requests.map(row=>row.id||row.setting),['smoke-server','smoke-nas','lan']);
  assert.equal(ui.value.preferences.connections.every(row=>!row.enabled),true);
  assert.equal(ui.value.preferences.lan,false);
});

test('cancelling the restart prompt leaves the running network switch untouched',async()=>{
  const ui=await renderer();
  ui.value.runtime.running=true;await ui.poll();
  let requests=0;
  ui.api.networkSettings=async edit=>{
    assert.equal(edit.setting,'lan');assert.equal(edit.value,false);requests++;
    return {impact:['手机终端'],confirmation:'reviewed'};
  };
  ui.context.window.confirm=message=>{assert.match(message,/手机终端/);return false;};
  ui.nodes.get('lan').checked=false;
  await ui.nodes.get('lan').onchange();
  assert.equal(requests,1);
  assert.equal(ui.nodes.get('lan').checked,true);
  assert.equal(ui.value.runtime.running,true);
});

test('retry after cancelling a restart saves the normalized URL against the original connection',async()=>{
  const ui=await renderer();
  const original={id:'entry',name:'Home',enabled:true,accessMode:'external',publicUrl:'https://old.example.com'};
  ui.value.preferences.connections=[original];
  ui.value.runtime.running=true;
  await ui.poll();
  openFirstConnection(ui);
  const url=editorNodes(ui).find(node=>node.dataset.connectionField==='publicUrl');
  url.value='bridge.example.com:8443';url.oninput();
  const requests=[];
  ui.api.networkSettings=async edit=>{
    requests.push(structuredClone(edit));
    if(!edit.confirmation)return {impact:['手机终端'],confirmation:'reviewed'};
    ui.value.preferences.connections=[edit.value];
    return {applied:true};
  };
  ui.context.window.confirm=()=>false;
  const save=editorNodes(ui).find(node=>node.textContent==='保存');
  await save.click();
  assert.deepEqual(ui.value.preferences.connections,[original]);
  ui.context.window.confirm=()=>true;
  await save.click();
  assert.deepEqual(requests.map(edit=>edit.confirmation),[undefined,undefined,'reviewed']);
  for(const edit of requests)assert.deepEqual(edit.previous,original);
  assert.equal(ui.value.preferences.connections[0].publicUrl,'https://bridge.example.com:8443');
});

test('external status updates detail while the row shows its address and switch',async()=>{
  const ui=await renderer();
  ui.value.preferences.connections=[{id:'entry',name:'Home',enabled:true,accessMode:'external',publicUrl:'https://bridge.example.com'}];
  await ui.poll();
  const card=ui.nodes.get('connections').children[0],items=descendants(card);
  assert.equal(ui.nodes.get('connection-editor-host').children?.length||0,0);
  openFirstConnection(ui);
  assert.equal(ui.nodes.get('connection-editor-host').children.length,1);
  const status=editorNodes(ui).find(node=>node.dataset.connectionStatus==='entry');
  const summary=items.find(node=>node.className==='connection-summary');
  ui.context.document.querySelectorAll=selector=>selector==='[data-connection-status]'?[status]:[];
  await ui.poll();
  assert.match(status.textContent,/保存并启动网关后可检测入口/);
  ui.value.externalStatus={entry:{message:'入口已连接'}};
  await ui.poll();
  assert.equal(summary.children[0].children[0].textContent,'https://bridge.example.com');
  assert.equal(summary.children[0].children[0].href,undefined);
  assert.equal(items.find(node=>node.dataset.connectionField==='enabled').checked,true);
  assert.match(status.textContent,/入口已连接/);
  ui.nodes.get('connections').querySelectorAll=selector=>selector==='[data-fixed-entry]'?[summary]:[];
  ui.value.runtime.running=true;
  ui.value.urls=['https://bridge.example.com/'];await ui.poll();
  assert.equal(summary.children[0].children[0].href,ui.value.urls[0]);
  assert.equal(summary.children[0].children[1].children[1].title,'手机配对二维码');
});

test('disabled connection ignores stale online status',async()=>{
  const ui=await renderer();ui.value.preferences.connections=[{id:'entry',name:'Home',enabled:false,accessMode:'external',publicUrl:'https://bridge.example.com'}];
  ui.value.externalStatus={entry:{message:'入口已连接'}};await ui.poll();
  const card=ui.nodes.get('connections').children[0],items=descendants(card);
  assert.equal(items.find(node=>node.dataset.connectionField==='enabled').checked,false);
  openFirstConnection(ui);
  const status=editorNodes(ui).find(node=>node.dataset.connectionStatus==='entry');
  ui.context.document.querySelectorAll=selector=>selector==='[data-connection-status]'?[status]:[];
  ui.value.externalStatus={entry:{message:'入口仍显示已连接'}};
  await ui.poll();assert.equal(status.textContent,'已配置但未启用');
});

test('migration notice is visible before startup and disappears after verified migration',async()=>{
  for(const language of ['zh-CN','en']){
    const ui=await renderer(language),notice=ui.nodes.get('credential-migration');
    assert.equal(notice.hidden,true);
    ui.value.credentialMigrations=['legacy'];
    await ui.poll();assert.equal(notice.hidden,false);
    assert.match(ui.nodes.get('migrate-all-credentials').textContent,language==='en'?/Migrate/:/一键迁移/);
    const calls=[];
    ui.api.connectionCredentials=async value=>{calls.push(value);ui.value.credentialMigrations=[];return {};};
    await ui.nodes.get('migrate-all-credentials').click();
    assert.deepEqual(JSON.parse(JSON.stringify(calls)),[{id:'legacy',migrate:true}]);
    assert.equal(notice.hidden,true);
    assert.equal(ui.value.runtime.running,false,'migration must not start or stop the gateway');
    ui.value.runtime.running=true;ui.value.externalStatus={legacy:{state:'credentials-required'}};
    await ui.poll();assert.equal(notice.hidden,true,'old connector status cannot resurrect a completed migration');
  }
});

test('one-click migration is serial, keeps partial success, and retries only remaining entries',async()=>{
  const ui=await renderer();ui.value.credentialMigrations=['one','two'];await ui.poll();
  const calls=[];let release;
  ui.api.connectionCredentials=async({id})=>{calls.push(id);if(id==='one'){await new Promise(resolve=>release=resolve);ui.value.credentialMigrations=['two'];return {};}throw Error('Keychain cancelled');};
  const button=ui.nodes.get('migrate-all-credentials'),pending=button.click();
  await new Promise(setImmediate);await button.click();assert.deepEqual(calls,['one']);assert.equal(button.disabled,true);
  release();await pending;
  assert.deepEqual(calls,['one','two']);assert.equal(ui.nodes.get('credential-migration').hidden,false);
  assert.match(ui.nodes.get('credential-migration-state').textContent,/Keychain cancelled/);
  assert.equal(button.disabled,false);
  ui.api.connectionCredentials=async({id})=>{calls.push(id);ui.value.credentialMigrations=[];return {};};
  await button.click();assert.deepEqual(calls,['one','two','two']);assert.equal(ui.nodes.get('credential-migration').hidden,true);
});

test('migration preserves unsaved credential drafts and does not overwrite them',async()=>{
  const ui=await renderer();ui.value.credentialMigrations=['one'];await ui.poll();
  ui.run("connectionSecretDraft.set('one',{changed:true,secrets:{password:'unsaved'},revision:1})");
  ui.api.connectionCredentials=async()=>assert.fail('must save the draft first');
  await ui.nodes.get('migrate-all-credentials').click();
  assert.match(ui.nodes.get('credential-migration-state').textContent,/请先保存/);
  assert.equal(ui.run("connectionSecretDraft.get('one').secrets.password"),'unsaved');
});

test('fixed-entry retry replaces the previous result in the open editor across polling',async()=>{
  const ui=await renderer();
  ui.value.preferences.connections=[{id:'entry',name:'Home',enabled:true,accessMode:'external',publicUrl:'https://bridge.example.com:8443'}];
  await ui.poll();
  openFirstConnection(ui);
  const check=()=>editorNodes(ui).find(node=>node.dataset.connectionAction==='checkEntry').click();
  const text=()=>editorNodes(ui).find(node=>node.dataset.connectionStatus==='entry').textContent;
  ui.api.checkEntry=async()=>{throw Error("Error invoking remote method 'bridge:check-entry': Error: HTTPS 证书或 TLS 握手失败；请检查域名、证书和反代配置");};
  await check();assert.match(text(),/TLS/);
  const message='固定 HTTPS 入口已连到当前网关。请再用手机蜂窝网络验证登录与聊天。';
  ui.api.checkEntry=async()=>({url:'https://bridge.example.com:8443',message});
  await check();assert.ok(text().includes(message));assert.doesNotMatch(text(),/TLS|Error invoking/);
  await ui.poll();assert.ok(text().includes(message));assert.doesNotMatch(text(),/TLS|Error invoking/);
  ui.run("applyLanguage('en')");assert.doesNotMatch(text(),/TLS|Error invoking/);
  ui.api.checkEntry=async()=>{throw Error('入口没有连接到当前网关；请检查反代目标，旧版网关须先更新并重启');};
  await check();assert.doesNotMatch(text(),/Please also verify|固定 HTTPS 入口已/);
});

test('fixed-entry results belong to the checked target and gateway instance',async()=>{
  const ui=await renderer();
  ui.value.runtime={running:true,instanceId:'first'};
  ui.value.preferences.connections=[{id:'entry',name:'Home',enabled:true,accessMode:'external',publicUrl:'https://one.example.com'}];
  await ui.poll();
  openFirstConnection(ui);
  const check=()=>editorNodes(ui).find(node=>node.dataset.connectionAction==='checkEntry').click();
  let finish,requests=0;
  ui.api.checkEntry=()=>{requests++;return new Promise(resolve=>finish=resolve);};
  const pending=check();await new Promise(setImmediate);await check();assert.equal(requests,1);
  editorNodes(ui).find(node=>node.open).close();
  ui.value.preferences.connections[0].publicUrl='https://two.example.com';
  await ui.poll();finish({message:'first target passed'});await pending;
  assert.equal(ui.run("connectionSetupState.has('entry')"),false);
  openFirstConnection(ui);ui.api.checkEntry=async()=>({message:'second target passed'});await check();
  assert.equal(ui.run("connectionSetupState.get('entry')"),'second target passed');
  ui.value.runtime.instanceId='second';await ui.poll();
  assert.equal(ui.run("connectionSetupState.has('entry')"),false);
});

test('changing the Tailscale HTTPS port invalidates the previously detected URL',async()=>{
  const ui=await renderer();
  ui.api.tailscaleSetup=async ({draftPort})=>draftPort===443
    ? {state:'ready',url:'https://mac.example.ts.net',nodeId:'n123'} : {state:'missing'};
  await ui.run(`openConnectionEditor({id:'ts',enabled:true,accessMode:'tailscale',publicUrl:'https://mac.example.ts.net',tailscaleMode:'funnel',tailscalePort:443,tailscaleNodeId:'n123'})`);
  const port=editorNodes(ui).find(node=>node.dataset.connectionField==='tailscalePort');
  port.value='8443';port.onchange();
  assert.equal(ui.run('editedConnection.tailscalePort'),8443);
  assert.equal(ui.run('editedConnection.publicUrl'),'');
  assert.equal(ui.run('editedConnection.tailscaleNodeId'),'');
});

test('opening the control panel and starting the gateway need no Documents permission API',async()=>{
  const ui=await renderer();
  assert.deepEqual(ui.calls,['snapshot']);
  assert.equal(ui.nodes.has('documents-access'),false);
  await ui.start();
  assert.deepEqual(ui.calls,['snapshot','start','snapshot']);
  assert.equal(ui.gateway.starting,true);
});

test('automatic gateway startup works without a Documents permission API',async()=>{
  const ui=await renderer('zh-CN',{autoStart:true});
  assert.deepEqual(ui.calls,['snapshot','start','snapshot']);
  assert.equal(ui.gateway.starting,true);
});

test('Tauri preserves the original layout while disabling Gateway-only actions',async()=>{
  const ui=await renderer('zh-CN',{desktopServiceMode:'cli-only'});
  await ui.poll();
  assert.equal(ui.nodes.get('hero-card').hidden,false);
  assert.equal(ui.nodes.get('clients-title').hidden,false);
  assert.equal(ui.nodes.get('entrances-title').hidden,false);
  assert.equal(ui.nodes.get('start').disabled,true);
  assert.equal(ui.nodes.get('hero-port-chip').disabled,true);
  assert.equal(ui.nodes.get('overview-workbench').disabled,true);
  await ui.start();
  assert.deepEqual(ui.calls,['snapshot','snapshot']);
});

test('Tauri maintenance uses only the native login startup setting',async()=>{
  const ui=await renderer('zh-CN',{desktopServiceMode:'cli-only',loginStartup:{supported:true,enabled:false}});
  const calls=[];
  ui.api.startupSettings=async(value,directory)=>{
    calls.push([structuredClone(value),directory]);
    return {autoStart:false,loginStartup:{supported:true,enabled:value.loginStartup}};
  };
  ui.api.transferSettings=()=>assert.fail('unexpected Gateway policy call');
  assert.equal(ui.nodes.get('row-file-limit').disabled,true);
  assert.equal(ui.nodes.get('choose-data').disabled,true);
  assert.equal(ui.nodes.get('auto-start').disabled,true);
  await ui.nodes.get('auto-start').onchange();
  await ui.run('maintenance.transfer()');
  const login=ui.nodes.get('login-startup');
  assert.equal(login.disabled,false);
  login.checked=true;
  await login.onchange();
  assert.deepEqual(calls,[[{loginStartup:true},'/test']]);
  assert.equal(login.checked,true);
  assert.equal(ui.nodes.get('auto-start').checked,false);
});

test('Tauri keeps the original device card and treats the Gateway inventory as empty',async()=>{
  const fs=require('node:fs'),vm=require('node:vm');
  const context=vm.createContext({});
  vm.runInContext(fs.readFileSync(path.join(__dirname,'../desktop/features/overview/widgets.js'),'utf8'),context);
  const OverviewWidgets=vm.runInContext('OverviewWidgets',context);
  const widget=Object.create(OverviewWidgets.prototype),data={};let reads=0,rendered=0;
  widget.api={desktopServiceMode:'cli-only',devices:async()=>{reads++;return {sessions:[{}]};}};
  widget.data=data;widget.renderDevices=()=>{rendered++;};widget.renderActivity=()=>{};
  await widget.readDevices(data);
  assert.equal(reads,0);
  assert.equal(data.sessions.length,0);
  assert.equal(data.devicesError,false);
  assert.equal(rendered,1);
});

test('shared gateway controls keep pending operations guarded across pages',async()=>{
  const ui=await renderer();let started,stopped,starts=0,stops=0;
  ui.api.start=()=>{starts++;return new Promise(resolve=>started=resolve);};
  ui.context.tab('accounts');
  const start=ui.start();await new Promise(setImmediate);
  assert.equal(ui.nodes.get('start').disabled,true);
  ui.context.tab('network');await ui.start();assert.equal(starts,1);
  started({started:true,message:'正在启动网关'});await start;
  ui.value.runtime.running=true;await ui.poll();
  assert.equal(ui.nodes.get('stop').disabled,false);
  ui.api.stop=()=>{stops++;return new Promise(resolve=>stopped=resolve);};
  const stop=ui.nodes.get('stop').onclick();
  assert.equal(ui.nodes.get('stop').disabled,true);
  ui.context.tab('notifications');await ui.nodes.get('stop').onclick();assert.equal(stops,1);
  ui.value.runtime.running=false;stopped({message:'网关已停止'});await stop;
  assert.equal(ui.nodes.get('start').disabled,false);
  assert.equal(ui.nodes.get('stop').disabled,true);
});

test('shared gateway controls retain save checks and recover both buttons on failure',async()=>{
  const ui=await renderer();ui.context.tab('accounts');ui.run('dirty=true');await ui.start();
  assert.equal(ui.calls.includes('start'),false);assert.match(ui.nodes.get('toast-message').textContent,/请先保存/);
  ui.run('dirty=false');ui.api.start=async()=>{throw Error('start rejected');};
  await ui.start();
  assert.equal(ui.nodes.get('start').disabled,false);
  assert.equal(ui.gateway.failure.message,'start rejected');
  ui.value.runtime.running=true;await ui.poll();ui.api.stop=async()=>{throw Error('stop rejected');};
  await ui.nodes.get('stop').onclick();
  assert.equal(ui.nodes.get('stop').disabled,false);
  assert.match(ui.nodes.get('toast-message').textContent,/stop rejected/);
});

test('shared gateway state follows readiness, page changes and later shutdown',async()=>{
  const ui=await renderer();await ui.start();
  assert.equal(ui.gateway.starting,true);
  ui.value.runtime.running=true;await ui.poll();
  assert.equal(ui.gateway.running,true);
  for(const page of ['network','notifications','logs']){
    ui.context.tab(page);await ui.poll();
    assert.equal(ui.gateway.running,true);
    assert.equal(ui.gateway.starting,false);
  }
  ui.value.runtime.running=false;await ui.poll();
  assert.equal(ui.gateway.running,false);
  assert.equal(ui.gateway.starting,false);
});

test('Bark-only readiness and delivery status remain independent of ntfy',async()=>{
  const ui=await renderer('en');
  ui.value.notifications.barkEnabled=true;ui.value.notifications.hasBarkKey=true;
  ui.value.runtime.running=true;
  ui.value.notificationStatus={ntfy:{error:'ntfy failure'},bark:{lastSent:1000,error:''}};
  await ui.poll();
  assert.match(ui.nodes.get('notification-readiness').textContent,/ready/i);
  assert.equal(ui.nodes.get('notification-detail').textContent,'Last delivery failed · ntfy failure');
  assert.match(ui.nodes.get('bark-detail').textContent,/Last sent/);
  assert.equal(ui.nodes.get('bark-key').value,'');
  assert.match(ui.nodes.get('bark-key').placeholder,/Saved/);
});

test('notification test buttons select the channel and block unsaved drafts',async()=>{
  const ui=await renderer(),calls=[];
  ui.api.testNotification=async value=>{calls.push(value.channel);return {message:value.channel+' accepted'};};
  await ui.nodes.get('test-bark').onclick();await ui.nodes.get('test-notification').onclick();
  assert.deepEqual(calls,['bark','ntfy']);
  ui.run("noticePage.open('bark')");
  ui.nodes.get('bark-key').value='draft';
  await ui.nodes.get('test-bark').onclick();
  assert.equal(calls.length,2);assert.match(ui.nodes.get('notice-form').children[0].textContent,/请先保存通知配置/);
});

test('desktop Webhook edits save per endpoint and failed saves retain secrets',async()=>{
  const ui=await renderer();ui.value.notifications.webhookEndpoints=[{webhookId:'legacy',webhookName:'Default Webhook',webhookProvider:'auto',webhookBodyTemplate:'{\"event\":\"{{event}}\"}',webhookTemplates:ui.value.notifications.webhookTemplates}];await ui.poll();
  ui.nodes.get('webhook-url').value='https://example.test/hook?token=secret';ui.nodes.get('webhook-headers').value='{bad';
  let payload;ui.api.webhookEndpoint=async value=>{payload=value;throw Error('Save failed');};
  await ui.nodes.get('webhook-save').onclick();assert.equal(payload,undefined);assert.match(ui.nodes.get('toast-message').textContent,/JSON/);
  ui.nodes.get('webhook-headers').value='{"X-Key":"secret"}';await ui.nodes.get('webhook-save').onclick();assert.equal(ui.nodes.get('webhook-url').value,'https://example.test/hook?token=secret');
  ui.api.webhookEndpoint=async value=>{payload=value;return {selectedWebhookId:'legacy',webhookEndpoints:[{webhookId:'legacy',webhookName:'Default Webhook',webhookEnabled:true,webhookProvider:'auto',webhookBodyTemplate:value.webhookBodyTemplate,hasWebhookUrl:true,webhookUrlDisplay:'https://example.test',hasWebhookHeaders:true,webhookTemplates:ui.value.notifications.webhookTemplates}]};};
  ui.nodes.get('webhook-enabled').checked=true;await ui.nodes.get('webhook-save').onclick();
  assert.equal(payload.webhookId,'legacy');assert.equal(payload.webhookUrl,'https://example.test/hook?token=secret');assert.deepEqual(JSON.parse(JSON.stringify(payload.webhookHeaders)),{'X-Key':'secret'});
  assert.equal(ui.nodes.get('webhook-url').value,'');assert.equal(ui.nodes.get('webhook-headers').value,'');
  assert.equal(ui.run('collect().notifications'),undefined);
});

test('desktop Webhook test is saved-only and named creation has isolated identity',async()=>{
  const ui=await renderer();await ui.poll();ui.nodes.get('webhook-add').onclick();ui.nodes.get('webhook-name').value='Ops';ui.nodes.get('webhook-provider').value='feishu';ui.nodes.get('webhook-sign-secret').value='sample-secret';ui.nodes.get('webhook-use-template').onclick();
  let tests=0;ui.api.testNotification=async()=>{tests++;return {message:'accepted'};};await ui.nodes.get('test-webhook').onclick();assert.equal(tests,0);
  let payload;ui.api.webhookEndpoint=async value=>{payload=value;return {selectedWebhookId:'named-1',webhookEndpoints:[{webhookId:'named-1',webhookName:'Ops',webhookEnabled:true,webhookProvider:'feishu',webhookBodyTemplate:value.webhookBodyTemplate,webhookTemplates:ui.value.notifications.webhookTemplates}]};};
  await ui.nodes.get('webhook-save').onclick();assert.equal(payload.webhookId,undefined);assert.equal(payload.webhookSignSecret,'sample-secret');assert.equal(ui.nodes.get('webhook-sign-secret').value,'');
  await ui.nodes.get('test-webhook').onclick();assert.equal(tests,1);
});

test('desktop saved Webhook URL reveal is scoped to selected endpoint',async()=>{
  const ui=await renderer(),url=ui.nodes.get('webhook-url');ui.value.notifications.webhookEndpoints=[{webhookId:'named-1',webhookName:'Ops',hasWebhookUrl:true,webhookUrlDisplay:'https://example.test',webhookTemplates:ui.value.notifications.webhookTemplates}];await ui.poll();ui.run("activeTab='notifications'");
  let calls=0;ui.api.readCredentials=async request=>{calls++;assert.deepEqual(JSON.parse(JSON.stringify(request)),{channel:'webhook',webhookId:'named-1'});return {webhookUrl:'https://example.test/hook?token=private'};};
  await ui.nodes.get('webhook-url-eye').onclick();assert.equal(calls,1);assert.equal(url.type,'text');assert.equal(ui.run('webhookDirty()'),false);assert.equal(ui.run('webhookUrlDraft()'),'');
  await ui.nodes.get('webhook-url-eye').onclick();assert.equal(url.value,'');assert.equal(url.type,'password');
});

test('desktop slow create adopts its ID while preserving edits made during save',async()=>{
  const ui=await renderer();await ui.poll();ui.nodes.get('webhook-add').onclick();ui.nodes.get('webhook-name').value='First';
  let complete,payload;ui.api.webhookEndpoint=value=>{payload=value;return new Promise(resolve=>{complete=resolve;});};
  const pending=ui.nodes.get('webhook-save').onclick();ui.nodes.get('webhook-name').value='Edited while saving';
  complete({selectedWebhookId:'named-1',webhookEndpoints:[{webhookId:'named-1',webhookName:'First',webhookBodyTemplate:payload.webhookBodyTemplate,webhookTemplates:ui.value.notifications.webhookTemplates}]});await pending;
  assert.equal(ui.run('webhookSelectedId'),'named-1');assert.equal(ui.run('webhookCreating'),false);
  assert.equal(ui.nodes.get('webhook-name').value,'Edited while saving');assert.equal(ui.run('webhookDirty()'),true);
  ui.api.webhookEndpoint=async value=>{payload=value;return {selectedWebhookId:'named-1',webhookEndpoints:[]};};
  await ui.nodes.get('webhook-save').onclick();assert.equal(payload.webhookId,'named-1');
});

test('ordinary desktop settings save omits every legacy Webhook field',async()=>{
  const ui=await renderer();await ui.poll();const notifications=ui.run('collect().notifications');
  assert.equal(notifications,undefined);
});

test('unrelated desktop snapshot does not hide a revealed Webhook URL',async()=>{
  const ui=await renderer(),url=ui.nodes.get('webhook-url');ui.value.notifications.webhookEndpoints=[{webhookId:'named-1',webhookName:'Ops',hasWebhookUrl:true,webhookUrlDisplay:'https://example.test',webhookTemplates:ui.value.notifications.webhookTemplates}];await ui.poll();ui.run("activeTab='notifications'");
  ui.api.readCredentials=async()=>({webhookUrl:'https://example.test/hook?token=private'});
  await ui.nodes.get('webhook-url-eye').onclick();ui.value.runtime.running=true;await ui.poll();
  assert.equal(url.type,'text');assert.equal(url.value,'https://example.test/hook?token=private');assert.equal(ui.run('webhookDirty()'),false);
});

test('desktop language switch translates Webhook hints without losing drafts or revealed URL',async()=>{
  const ui=await renderer(),url=ui.nodes.get('webhook-url'),body=ui.nodes.get('webhook-body-template');
  ui.value.notifications.webhookEndpoints=[{webhookId:'legacy',webhookName:'默认 Webhook',webhookProvider:'auto',webhookResolvedProvider:'feishu',hasWebhookUrl:true,webhookUrlDisplay:'https://example.test',hasWebhookHeaders:true,hasWebhookSignSecret:true,webhookBodyTemplate:'{"event":"{{event}}"}',webhookTemplates:ui.value.notifications.webhookTemplates}];
  await ui.poll();ui.run("activeTab='notifications'");ui.api.readCredentials=async()=>({webhookUrl:'https://example.test/hook?token=private'});
  await ui.nodes.get('webhook-url-eye').onclick();body.value='{"custom":"{{body}}"}';
  ui.context.applyLanguage('en');
  assert.equal(url.type,'text');assert.equal(url.value,'https://example.test/hook?token=private');assert.equal(body.value,'{"custom":"{{body}}"}');
  assert.equal(ui.nodes.get('webhook-url-eye').textContent,'Hide address');
  assert.equal(ui.nodes.get('webhook-name').value,'Default Webhook');assert.equal(ui.run('webhookDirty()'),true);
  for(const id of ['webhook-provider-hint','webhook-url-saved','webhook-headers-saved','webhook-sign-saved'])assert.doesNotMatch(ui.nodes.get(id).textContent,/[\u4e00-\u9fff]/);
});

test('desktop language switch translates new Webhook hints without clearing its draft',async()=>{
  const ui=await renderer();await ui.poll();ui.nodes.get('webhook-add').onclick();ui.nodes.get('webhook-name').value='Ops';ui.nodes.get('webhook-sign-secret').value='private draft';
  ui.context.applyLanguage('en');
  assert.equal(ui.nodes.get('webhook-name').value,'Ops');assert.equal(ui.nodes.get('webhook-sign-secret').value,'private draft');
  for(const id of ['webhook-provider-hint','webhook-url-saved','webhook-headers-saved','webhook-sign-saved'])assert.doesNotMatch(ui.nodes.get(id).textContent,/[\u4e00-\u9fff]/);
});

test('remote deletion keeps a desktop Webhook draft tied to its original ID',async()=>{
  const ui=await renderer(),templates=ui.value.notifications.webhookTemplates;
  ui.value.notifications.webhookEndpoints=[{webhookId:'named-1',webhookName:'First',webhookBodyTemplate:templates.generic,webhookTemplates:templates},{webhookId:'named-2',webhookName:'Second',webhookBodyTemplate:templates.generic,webhookTemplates:templates}];
  await ui.poll();ui.run("selectWebhook('named-2')");ui.nodes.get('webhook-name').value='Unsaved second';
  ui.value.notifications.webhookEndpoints=ui.value.notifications.webhookEndpoints.slice(0,1);await ui.poll();
  assert.equal(ui.run('webhookSelectedId'),'named-2');assert.equal(ui.nodes.get('webhook-name').value,'Unsaved second');
  let requested;ui.api.webhookEndpoint=async value=>{requested=value;throw Error('Webhook 不存在，请刷新列表');};
  await ui.nodes.get('webhook-save').onclick();assert.equal(requested.webhookId,'named-2');assert.equal(ui.nodes.get('webhook-name').value,'Unsaved second');
});

test('watch panel recognizes Webhook and PushPlus as enabled notification channels',async()=>{
  const ui=await renderer();
  ui.value.runtime.running=true;
  ui.api.notificationWatches=async()=>({watches:[{id:'fixture-chat',host:'local',title:'Fixture'}]});
  ui.nodes.get('notice-watches').open=true;ui.run("tab('notifications')");
  ui.value.notifications.webhookEnabled=true;await ui.poll();
  assert.match(ui.nodes.get('watches').children[0].textContent,/正在监控/);
  ui.value.notifications.webhookEnabled=false;ui.value.notifications.pushplusEnabled=true;await ui.poll();
  assert.match(ui.nodes.get('watches').children[0].textContent,/正在监控/);
});

test('Bark edits survive polling and failed saves, then submit only changed fields',async()=>{
  const ui=await renderer();
  ui.run("noticePage.open('bark')");
  const key=ui.nodes.get('bark-key');
  key.value='draft';
  ui.nodes.get('bark-enabled').checked=true;
  ui.nodes.get('bark-server').value='https://push.example.com';
  await ui.poll();
  ui.context.applyLanguage('en');
  assert.equal(key.value,'draft');
  const submit=()=>ui.nodes.get('notice-form').onsubmit({preventDefault(){}});
  ui.api.notificationSettings=async()=>{throw Error('failed');};
  await submit();
  assert.equal(key.value,'draft');
  assert.equal(ui.nodes.get('notice-dialog').open,true);
  let submitted;
  ui.api.notificationSettings=async (patch,directory)=>{
    submitted={...patch,directory};
    return {...ui.value.notifications,barkEnabled:true,hasBarkKey:true};
  };
  await submit();
  assert.deepEqual(submitted,{barkKey:'draft',barkEnabled:true,barkServer:'https://push.example.com',directory:'/test'});
  assert.equal(key.value,'');
  assert.equal(ui.nodes.get('notice-dialog').open,false);
  assert.equal(ui.run('collect().notifications'),undefined);
});

test('preload scopes notifications, startup, transfers and logs to the selected profile',()=>{
  const fs=require('node:fs'),vm=require('node:vm'),calls=[];let api;
  vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../desktop/preload.cjs'),'utf8'),{process:{platform:'darwin'},require:()=>({
    contextBridge:{exposeInMainWorld:(name,value)=>{api=value;}},ipcRenderer:{invoke:(...args)=>{calls.push(args);}}
  })});
  assert.equal('documentsAccess' in api,false);
  api.testNotification({channel:'bark'},'/fixture');
  api.startupSettings({autoStart:true},'/fixture');
  api.transferSettings(undefined,'/fixture');
  api.transferSettings({clickDownloadMiB:96},'/fixture');
  api.logs('/fixture');
  assert.deepEqual(calls,[
    ['bridge:test-notification',{channel:'bark'},'/fixture'],
    ['bridge:startup-settings',{autoStart:true},'/fixture'],
    ['bridge:transfer-settings',undefined,'/fixture'],
    ['bridge:transfer-settings',{clickDownloadMiB:96},'/fixture'],
    ['bridge:logs',undefined,'/fixture'],
  ]);
});

test('startup timeout replaces pending feedback and a late ready state recovers',async()=>{
  const ui=await renderer();await ui.start();ui.advance(71000);await ui.poll();
  assert.equal(ui.gateway.starting,false);
  assert.match(ui.gateway.failure.message,/启动超时/);
  await ui.poll();assert.match(ui.gateway.failure.message,/启动超时/);
  ui.value.runtime.running=true;await ui.poll();
  assert.equal(ui.gateway.failure,null);
  assert.equal(ui.gateway.running,true);
});

test('an occupied port ends the pending startup indication',async()=>{
  const ui=await renderer();await ui.start();ui.value.runtime.portOccupied=true;await ui.poll();
  assert.equal(ui.gateway.starting,false);
  assert.equal(ui.gateway.failure.portOccupied,true);
});

test('a rejected start refreshes port conflicts and permits one explicit retry',async()=>{
  const ui=await renderer();let starts=0;
  ui.api.start=async()=>{starts++;ui.value.runtime.portOccupied=true;throw Error('Address in use');};
  await ui.start();
  assert.equal(starts,1);
  assert.equal(ui.gateway.starting,false);
  assert.equal(ui.gateway.failure.portOccupied,true);
  assert.equal(ui.nodes.get('start').disabled,false);
  ui.api.start=async()=>{starts++;ui.value.runtime={running:true,portOccupied:false};return {started:true};};
  await ui.start();
  assert.equal(starts,2);
  assert.equal(ui.gateway.running,true);
  assert.equal(ui.gateway.failure,null);
});

test('runtime polling preserves a newer save notification',async()=>{
  const ui=await renderer();await ui.start();
  await ui.nodes.get('settings').onsubmit({preventDefault(){}});
  const saved=ui.nodes.get('toast-message').textContent;
  assert.match(saved,/配置已保存/);
  ui.value.runtime.running=true;await ui.poll();
  assert.equal(ui.gateway.running,true);
  assert.equal(ui.nodes.get('toast-message').textContent,saved);
});

test('language changes preserve startup and entered values',async()=>{
  const ui=await renderer();await ui.start();
  ui.nodes.get('ntfy-token').value='private draft';ui.context.applyLanguage('en');
  assert.equal(ui.gateway.starting,true);
  assert.equal(ui.nodes.get('ntfy-token').value,'private draft');
  ui.context.applyLanguage('zh-CN');assert.equal(ui.gateway.starting,true);
});

test('saved Windows language initializes the shared UI and selector',async()=>{
  const ui=await renderer('en');
  assert.equal(ui.languageButtons[1].attributes['aria-pressed'],'true');
  assert.equal(ui.gateway.running,false);
});

test('an open connection draft survives relabeling and stays out of other saves',async()=>{
  const ui=await renderer();
  ui.run(`snapshot.preferences.connections=[{id:'example',name:'Home',enabled:false,accessMode:'server'}];renderConnections();openConnectionEditor(snapshot.preferences.connections[0]);`);
  const url=editorNodes(ui).find(node=>node.dataset.connectionField==='publicUrl');
  assert.equal(url.value,'');
  assert.notEqual(url.required,true);
  ui.context.applyLanguage('en');
  assert.equal(ui.run('editedConnection.name'),'Home');
  assert.equal(ui.nodes.get('dirty-dot').hidden,true);
  let submitted;ui.api.save=async payload=>{submitted=payload;return structuredClone(ui.value);};
  await ui.nodes.get('settings').onsubmit({preventDefault(){}});
  assert.equal(Object.hasOwn(submitted.preferences,'connections'),false);
  assert.equal(Object.hasOwn(submitted,'origins'),false);
});

test('opening logs starts at the newest records without changing their contents',async()=>{
  const ui=await renderer();ui.api.logs=async()=>({text:'new\nold'});
  ui.nodes.get('log-output').scrollTop=500;
  await ui.run('maintenance.logs()');
  assert.equal(ui.nodes.get('log-output').textContent,'new\nold');
  assert.equal(ui.nodes.get('log-output').scrollTop,0);
});


test('QR PNG decodes to the exact one-time fragment URL without exposing it in metadata',async()=>{
  const {pairingImage}=require('../desktop/features/connections/qr.cjs'),{PNG}=require('pngjs'),decode=require('jsqr');
  const url='https://bridge.example.com/#pair='+'x'.repeat(43);
  const result=await pairingImage({id:'test',url,expires:12345,state:'active'});
  assert.equal(result.url,undefined);
  const png=PNG.sync.read(Buffer.from(result.image.split(',')[1],'base64'));
  assert.equal(decode(new Uint8ClampedArray(png.data),png.width,png.height).data,url);
  assert.equal(result.id,'test');assert.equal(result.expires,12345);
});

const cloudflared=require('../desktop/features/connections/cloudflared.cjs');
test('Linux CI exports one desktop and one CLI package for each native architecture',()=>{
  const fs=require('node:fs'),yaml=require('js-yaml');
  const job=yaml.load(fs.readFileSync(path.join(__dirname,'../.github/workflows/desktop.yml'),'utf8')).jobs['rust-linux'];
  assert.deepEqual(job.strategy.matrix.include.map(row=>row.arch),['x64','arm64']);
  const artifacts=job.steps.find(step=>step.with?.name?.startsWith('bridge-desktop-linux-')).with.path;
  for(const app of ['desktop','cli']){
    assert.ok(artifacts.includes('bridge-'+app+'-linux-${{ matrix.arch }}.tar.gz'));
  }
});
test('Linux smoke cleanup does not stop an already stopped gateway',async()=>{
  const {cleanupGateway}=require('../scripts/smoke-linux.cjs');let running=true,stops=0;
  const worker=async action=>{
    if(action==='snapshot')return {runtime:{running}};
    assert.equal(action,'stop');if(!running)throw Error('No gateway control record');
    running=false;stops++;
  };
  await cleanupGateway(worker);await cleanupGateway(worker);assert.equal(stops,1);
});
test('Linux smoke cleanup preserves unexpected stop errors',async()=>{
  const {cleanupGateway}=require('../scripts/smoke-linux.cjs');
  await assert.rejects(cleanupGateway(async action=>{
    if(action==='snapshot')return {runtime:{running:true}};
    throw Error('owned gateway failed to stop');
  }),/failed to stop/);
});
test('packaging rejects a gateway from another architecture, OS or version',async()=>{
  const fs=require('node:fs/promises'),os=require('node:os'),{Arch}=require('builder-util');
  const verify=require('../scripts/verify-build.cjs'),root=await fs.mkdtemp(path.join(os.tmpdir(),'gateway-build-'));
  const context={packager:{projectDir:root,appInfo:{version:'1.2.2'}},arch:Arch.arm64,electronPlatformName:'linux'};
  try{
    await fs.mkdir(path.join(root,'dist/gateway'),{recursive:true});
    const write=value=>fs.writeFile(path.join(root,'dist/update-version.json'),JSON.stringify(value));
    const valid={platform:'linux',arch:'arm64',version:'1.2.2',dataFormat:'bridge-data-v1'};
    await fs.writeFile(path.join(root,'dist/gateway/codex-mobile-gateway'),'fixture');
    for(const wrong of [{arch:'x64'},{platform:'darwin'},{version:'1.2.1'}]){
      await write({...valid,...wrong});await assert.rejects(verify(context),/does not match/);
    }
    for(const dataFormat of [undefined,'unknown-format']){
      await write({...valid,dataFormat});await assert.rejects(verify(context),/data format/);
    }
    await write(valid);
    const bundled=path.join(root,'dist/gateway/_internal/cloudflared');
    await fs.mkdir(bundled,{recursive:true});await fs.mkdir(path.join(root,'scripts'));
    await fs.writeFile(path.join(root,'scripts/cloudflared-lock.json'),JSON.stringify({version:'fixture'}));
    await fs.writeFile(path.join(bundled,'version.json'),JSON.stringify({platform:'linux',arch:'arm64',version:'fixture'}));
    await fs.writeFile(path.join(bundled,'cloudflared'),'fixture');await fs.writeFile(path.join(bundled,'LICENSE'),'license');
    await verify(context);
    await fs.writeFile(path.join(bundled,'version.json'),JSON.stringify({platform:'linux',arch:'amd64',version:'fixture'}));
    await assert.rejects(verify(context),/cloudflared/);
    await fs.writeFile(path.join(bundled,'version.json'),JSON.stringify({platform:'linux',arch:'arm64',version:'fixture'}));
    await fs.unlink(path.join(root,'dist/gateway/codex-mobile-gateway'));
    await assert.rejects(verify(context),/ENOENT/);
  }finally{await fs.rm(root,{recursive:true,force:true});}
});
test('Windows packaging requires the complete locked ConPTY pair',async()=>{
  const fs=require('node:fs/promises'),os=require('node:os'),{Arch}=require('builder-util');
  const verify=require('../scripts/verify-build.cjs'),root=await fs.mkdtemp(path.join(os.tmpdir(),'gateway-conpty-build-'));
  const context={packager:{projectDir:root,appInfo:{version:'1.2.2'}},arch:Arch.x64,electronPlatformName:'win32'};
  const priorFilter=process.env.ELECTRON_BUILDER_7Z_FILTER;
  try{
    const runtime=path.join(root,'dist/gateway/_internal');
    await fs.mkdir(path.join(runtime,'client-helpers'),{recursive:true});
    await fs.mkdir(path.join(runtime,'cloudflared'),{recursive:true});
    await fs.mkdir(path.join(runtime,'conpty'),{recursive:true});
    await fs.mkdir(path.join(root,'scripts'));
    await fs.writeFile(path.join(root,'dist/update-version.json'),JSON.stringify({platform:'win32',arch:'x64',version:'1.2.2',dataFormat:'bridge-data-v1'}));
    await fs.writeFile(path.join(root,'dist/gateway/codex-mobile-gateway.exe'),'fixture');
    for(const name of ['claude-bridge-helper.exe','codex-quit-helper.exe','codex-launcher.exe'])
      await fs.writeFile(path.join(runtime,'client-helpers',name),'fixture');
    await fs.writeFile(path.join(root,'scripts/cloudflared-lock.json'),JSON.stringify({version:'fixture'}));
    await fs.writeFile(path.join(runtime,'cloudflared/version.json'),JSON.stringify({platform:'win32',arch:'amd64',version:'fixture'}));
    await fs.writeFile(path.join(runtime,'cloudflared/cloudflared.exe'),'fixture');
    await fs.writeFile(path.join(runtime,'cloudflared/LICENSE'),'fixture');
    const conpty=path.join(runtime,'conpty');
    await fs.writeFile(path.join(root,'scripts/conpty-lock.json'),JSON.stringify({version:'1.25',sha256:'fixturehash'}));
    await fs.writeFile(path.join(conpty,'version.json'),JSON.stringify({version:'1.25',arch:'x64',packageSha256:'fixturehash'}));
    await assert.rejects(verify(context),/ENOENT/);
    for(const name of ['conpty.dll','x86/OpenConsole.exe','x64/OpenConsole.exe','arm64/OpenConsole.exe','LICENSE']){
      await fs.mkdir(path.dirname(path.join(conpty,name)),{recursive:true});
      await fs.writeFile(path.join(conpty,name),'fixture');
    }
    await verify(context);
    assert.equal(process.env.ELECTRON_BUILDER_7Z_FILTER,'BCJ');
    await fs.writeFile(path.join(conpty,'version.json'),JSON.stringify({version:'other',arch:'x64',packageSha256:'fixturehash'}));
    await assert.rejects(verify(context),/ConPTY does not match/);
  }finally{
    if(priorFilter===undefined)delete process.env.ELECTRON_BUILDER_7Z_FILTER;
    else process.env.ELECTRON_BUILDER_7Z_FILTER=priorFilter;
    await fs.rm(root,{recursive:true,force:true});
  }
});
test('Cloudflare installer selects official platform assets and rejects unsafe redirects',async()=>{
  assert.equal(cloudflared.assetName('darwin','arm64'),'cloudflared-darwin-arm64.tgz');
  assert.equal(cloudflared.assetName('darwin','x64'),'cloudflared-darwin-amd64.tgz');
  assert.equal(cloudflared.assetName('win32','x64'),'cloudflared-windows-amd64.exe');
  assert.equal(cloudflared.assetName('linux','x64'),'cloudflared-linux-amd64');
  assert.equal(cloudflared.assetName('linux','arm64'),'cloudflared-linux-arm64');
  assert.throws(()=>cloudflared.assetName('linux','arm'),/手动/);
  assert.throws(()=>cloudflared.assetName('win32','arm64'),/手动/);
  let calls=0;
  const fetch=async()=>{calls++;return new Response(null,{status:302,headers:{location:'https://evil.example/cloudflared'}});};
  await assert.rejects(cloudflared.download(fetch,'https://api.github.com/repos/cloudflare/cloudflared/releases/latest',1000,AbortSignal.timeout(1000)),/来源/);
  assert.equal(calls,1);
  for(const url of ['http://github.com/cloudflare/cloudflared/releases/download/x/y','https://github.com/other/project/releases/download/x/y','https://user:pass@github.com/cloudflare/cloudflared/releases/download/x/y'])assert.throws(()=>cloudflared.allowedUrl(url));
});

test('Cloudflare install verifies before execution, preserves settings and never overwrites another binary',async()=>{
  const fs=require('node:fs/promises');
  await fs.mkdir(path.join(__dirname,'../.tmp'),{recursive:true});
  const dir=await fs.mkdtemp(path.join(__dirname,'../.tmp/cloudflare-install-test-'));
  const bytes=Buffer.from('fixture executable'),name='cloudflared-windows-amd64.exe',tag='2026.1.0';
  const asset={name,size:bytes.length,digest:'sha256:'+cloudflared.digest(bytes),browser_download_url:'https://github.com/cloudflare/cloudflared/releases/download/'+tag+'/'+name};
  let checks=0,bad=false;
  const fetch=async(url,options)=>{
    assert.equal(options.credentials,'omit');assert.equal(options.redirect,'manual');
    return new Response(url.includes('api.github.com')?JSON.stringify({tag_name:tag,assets:[{...asset,digest:bad?'sha256:'+'0'.repeat(64):asset.digest}]}):bytes);
  };
  const args={dataDir:dir,platform:'win32',arch:'x64',fetch,check:async()=>{checks++;return 'cloudflared version 2026.1.0';}};
  try{
    await fs.writeFile(path.join(dir,'desktop.json'),'original settings');
    bad=true;await assert.rejects(cloudflared.install(args),/SHA-256/);assert.equal(checks,0);
    assert.deepEqual(await fs.readdir(dir),['desktop.json']);
    bad=false;const result=await cloudflared.install(args);assert.equal(checks,1);
    assert.deepEqual(await fs.readFile(result.path),bytes);
    assert.equal(await fs.readFile(path.join(dir,'desktop.json'),'utf8'),'original settings');
    await fs.writeFile(result.path,'existing customized program');
    await assert.rejects(cloudflared.install(args),/已有不同程序/);
    assert.equal(await fs.readFile(result.path,'utf8'),'existing customized program');
    assert.equal((await fs.readdir(path.join(dir,'bin'))).filter(name=>name.startsWith('.cloudflared-')).length,0);
  }finally{await fs.rm(dir,{recursive:true,force:true});}
});

test('Mac archive reader extracts only the regular executable and rejects symlinks and truncation',()=>{
  const {gzipSync}=require('node:zlib');
  function archive(name,type='0',length=4){const header=Buffer.alloc(512);header.write(name);header.write(length.toString(8).padStart(11,'0'),124);header.write(type,156);return gzipSync(Buffer.concat([header,Buffer.from('test'),Buffer.alloc(508)]));}
  assert.equal(cloudflared.executableFromArchive(archive('./cloudflared'),'mac.tgz').toString(),'test');
  assert.throws(()=>cloudflared.executableFromArchive(archive('../cloudflared'),'mac.tgz'),/未找到/);
  assert.throws(()=>cloudflared.executableFromArchive(archive('cloudflared','2'),'mac.tgz'),/格式/);
  assert.throws(()=>cloudflared.executableFromArchive(archive('cloudflared','0',9999),'mac.tgz'),/不完整/);
});

for(const arch of ['x64','arm64'])test('Linux '+arch+' installer verifies the raw executable before probing',async()=>{
  const fs=require('node:fs/promises'),os=require('node:os');
  const dir=await fs.mkdtemp(path.join(os.tmpdir(),'cloudflared-linux-'));
  const bytes=Buffer.from('synthetic ELF'),name=cloudflared.assetName('linux',arch),tag='2026.1.0';
  const asset={name,size:bytes.length,digest:'sha256:'+cloudflared.digest(bytes),browser_download_url:'https://github.com/cloudflare/cloudflared/releases/download/'+tag+'/'+name};
  let checks=0,bad=false;
  const fetch=async url=>new Response(url.includes('api.github.com')?JSON.stringify({tag_name:tag,assets:[{...asset,digest:bad?'sha256:'+'0'.repeat(64):asset.digest}]}):bytes);
  try{
    const args={dataDir:dir,platform:'linux',arch,fetch,check:async file=>{
      checks++;assert.deepEqual(await fs.readFile(file),bytes);
      if(process.platform!=='win32')assert.equal((await fs.stat(file)).mode&0o777,0o700);
      return 'cloudflared version '+tag;
    }};
    bad=true;await assert.rejects(cloudflared.install(args),/SHA-256/);assert.equal(checks,0);
    bad=false;const result=await cloudflared.install(args);assert.equal(checks,1);
    assert.equal(path.basename(result.path),'cloudflared');
    assert.equal(path.basename(path.dirname(result.path)),'cloudflared-'+tag+'-'+arch);
    assert.deepEqual(await fs.readFile(result.path),bytes);
  }finally{await fs.rm(dir,{recursive:true,force:true});}
});

test('missing Cloudflare opens setup before start and installing preserves drafts',async()=>{
  const ui=await renderer();let started=0;
  ui.value.preferences.tunnel=true;await ui.poll();ui.api.start=async()=>{started++;};
  ui.api.checkCloudflared=async()=>{throw Error('未找到 cloudflared，请点击一键安装，或选择已下载的程序。');};
  ui.context.tab('accounts');await ui.start();assert.equal(started,0);assert.equal(ui.run('activeTab'),'network');
  const token=ui.nodes.get('ntfy-token');
  token.id='ntfy-token';token.closest=()=>({dataset:{panel:'notifications'}});
  ui.nodes.get('settings').querySelectorAll=()=>[token];
  ui.run('savedFields=fieldValues()');
  token.value='unsaved token';ui.nodes.get('ntfy-topic').value='draft-topic';
  ui.api.installCloudflared=async()=>({path:'/data/bin/cloudflared',version:'cloudflared version fixture'});
  await ui.nodes.get('install-cloudflared').onclick();
  assert.equal(ui.nodes.get('cloudflared').value,'/data/bin/cloudflared');
  assert.equal(token.value,'unsaved token');assert.equal(ui.nodes.get('ntfy-topic').value,'draft-topic');
  assert.match(ui.nodes.get('toast-message').textContent,/保存配置/);
});


test('update UI blocks installation while settings are unsaved and preserves drafts',async()=>{
  const ui=await renderer();let installs=0;ui.api.installUpdate=async()=>{installs++;};
  ui.value.update={state:'available',current:'0.2.0-beta.5',version:'0.2.0-beta.6',notes:'<b>plain text</b>'};
  await ui.poll();ui.run("editedConnection={id:'unsaved'};updateDirty()");
  await ui.nodes.get('install-update').onclick();assert.equal(installs,0);
  assert.match(ui.nodes.get('toast-message').textContent,/先保存/);
  assert.equal(ui.nodes.get('update-notes').textContent,'<b>plain text</b>');
  ui.context.applyLanguage('en');assert.equal(ui.run('editedConnection.id'),'unsaved');
});

test('check update button locks immediately and unlocks after failed check',async()=>{
  const ui=await renderer();let release;
  ui.value.update={state:'idle',current:'1.2.2'};
  await ui.poll();
  ui.api.checkUpdate=()=>new Promise(resolve=>{release=value=>{ui.value.update=value;resolve(value);};});
  const clicked=ui.nodes.get('check-update').onclick();
  assert.equal(ui.nodes.get('check-update').disabled,true);
  release({state:'error',current:'1.2.2',message:'network failed'});
  await clicked;await ui.poll();
  assert.equal(ui.nodes.get('check-update').disabled,false);
  assert.match(ui.nodes.get('update-state').textContent,/network failed/);
});
test('desktop update selector only queries and explicit install passes the displayed candidate identity',async()=>{
  const ui=await renderer();let checked,installed;
  ui.value.update={state:'current',current:'2.2.1',channel:'stable',currentChannel:'stable'};await ui.poll();
  assert.equal(ui.nodes.get('channel-stable').attributes['aria-pressed'],'true');
  ui.api.checkUpdate=async value=>{checked=value;ui.value.update={state:'available',current:'2.2.1',channel:'preview',intent:'opt-in-preview',version:'2.2.2-preview.2',candidateId:'checked'};};
  ui.api.installUpdate=async value=>{installed=value;};
  await ui.nodes.get('channel-preview').onclick();
  assert.equal(checked.channel,'preview');assert.equal(installed,undefined);assert.match(ui.nodes.get('install-update').textContent,/安装预览版/);
  await ui.nodes.get('install-update').onclick();assert.equal(installed.candidateId,'checked');
  ui.value.update={...ui.value.update,intent:'return-stable',version:'2.2.1'};await ui.poll();assert.match(ui.nodes.get('install-update').textContent,/返回稳定版/);
});
test('verified Tauri channel candidate downloads from the original update button without authorizing install',async()=>{
  const ui=await renderer();
  const downloads=[];
  let installs=0;
  ui.api.installUpdate=async()=>{installs++;};
  ui.api.downloadUpdate=async request=>{
    downloads.push({...request});
    ui.value.update={...ui.value.update,state:'downloaded',path:'/cache/release.zip'};
  };
  const checked={current:'2.2.2',version:'2.2.3',state:'available',candidateId:'reviewed',canInstall:false,manualInstall:true};
  ui.value.update=checked;
  await ui.poll();
  const button=ui.nodes.get('install-update');
  assert.equal(button.hidden,true);
  await button.onclick();
  ui.value.update={...checked,canDownload:true};
  await ui.poll();
  assert.equal(button.hidden,false);
  assert.equal(button.textContent,'下载所选版本');
  assert.deepEqual(downloads,[]);
  await button.onclick();
  assert.deepEqual(downloads,[{candidateId:'reviewed'}]);
  assert.equal(button.hidden,true);
  assert.match(ui.nodes.get('update-state').textContent,/release[.]zip/);
  assert.equal(installs,0);
});
test('the signed Windows installer uses the current candidate and the original handoff status',async()=>{
  const ui=await renderer('zh-CN',{platform:'win32'});
  const submitted=[];
  const installerName='Codex-Mobile-Bridge-2.3.0-Windows-x64-Setup.exe';
  ui.value.update={current:'2.2.3',version:'2.3.0',state:'available',candidateId:'verified',
    installerName,canInstall:true,canDownload:true,manualInstall:true};
  ui.api.installUpdate=async request=>{
    submitted.push({...request});
    ui.value.update={...ui.value.update,state:'installer-handoff',candidateId:null,path:'/cache/'+installerName};
  };
  await ui.poll();
  const button=ui.nodes.get('install-update');
  assert.equal(button.hidden,false);
  assert.equal(button.textContent,'下载并打开安装包');
  await button.onclick();
  assert.deepEqual(submitted,[{candidateId:'verified'}]);
  assert.equal(button.hidden,true);
  assert.match(ui.nodes.get('update-state').textContent,/当前版本仍在运行/);
});
test('Linux handoff UI keeps running-version truth and manual fallback avoids a restart promise',async()=>{
  const ui=await renderer('zh-CN',{platform:'linux'});
  ui.value.update={state:'available',current:'2.2.2-preview.2',version:'2.2.1',manualInstall:true,manualRelease:true};await ui.poll();
  assert.equal(ui.nodes.get('install-update').textContent,'打开官方发布页');assert.match(ui.nodes.get('update-state').textContent,/缺少签名/);
  ui.value.update={state:'installer-handoff',current:'2.2.1',version:'2.2.2-preview.2',manualInstall:true,path:'/verified/package.deb'};await ui.poll();
  assert.equal(ui.nodes.get('install-update').hidden,true);assert.match(ui.nodes.get('update-state').textContent,/当前版本仍在运行/);
  ui.run("applyLanguage('en')");assert.match(ui.nodes.get('update-state').textContent,/current version is still running/);
});
test('skipped update hides the automatic prompt while manual check offers installation',async()=>{
  const ui=await renderer();let skips=0;
  ui.value.update={state:'available',current:'2.0.0-preview.1',version:'2.0.0-preview.2'};await ui.poll();
  assert.equal(ui.nodes.get('skip-update').hidden,false);
  ui.api.skipUpdate=async()=>{skips++;ui.value.update={state:'skipped',current:'2.0.0-preview.1',version:'2.0.0-preview.2'};};
  await ui.nodes.get('skip-update').onclick();assert.equal(skips,1);assert.equal(ui.nodes.get('update-banner').hidden,true);assert.equal(ui.nodes.get('skip-update').hidden,true);
  ui.api.checkUpdate=async()=>{ui.value.update={state:'available',current:'2.0.0-preview.1',version:'2.0.0-preview.2',skipped:true};};
  await ui.nodes.get('check-update').onclick();assert.equal(ui.nodes.get('install-update').hidden,false);assert.match(ui.nodes.get('update-state').textContent,/已跳过/);
  ui.run("applyLanguage('en')");assert.match(ui.nodes.get('update-state').textContent,/skipped/);
});

test('download and retry states disable updates without permanently locking settings',async()=>{
  const ui=await renderer();
  ui.value.update={state:'downloading',current:'0.2.0-beta.5',version:'0.2.0-beta.6',received:20,total:100};
  await ui.poll();assert.equal(ui.nodes.get('install-update').disabled,true);assert.equal(ui.nodes.get('settings').inert,true);assert.equal(ui.nodes.get('update-progress').value,20);
  ui.value.update.state='error';ui.value.update.message='download failed';await ui.poll();
  assert.equal(ui.nodes.get('install-update').disabled,false);assert.equal(ui.nodes.get('settings').inert,false);
});

test('recovery and verified packages distinguish restart, manual opening and download-only builds',async()=>{
  const ui=await renderer();
  const update=ui.value.update={current:'2.2.3',state:'downloaded',version:'2.3.0',candidateId:'verified'};
  ui.value.updateResult={recovered:true,message:'fixture recovery'};
  await ui.poll();
  assert.match(ui.nodes.get('update-result').textContent,/已恢复原版本/);
  assert.equal(ui.nodes.get('check-update').hidden,true);
  assert.equal(ui.nodes.get('refresh-update').disabled,false);
  assert.equal(ui.nodes.get('install-update').textContent,'重启并安装');
  ui.value.updateResult={state:'updated',version:'2.1.9'};
  Object.assign(update,{selected:true,path:'/verified/archive.zip'});
  await ui.poll();
  assert.equal(ui.nodes.get('update-result').hidden,true);
  assert.equal(ui.nodes.get('install-update').textContent,'切换版本并重启');
  Object.assign(update,{manualInstall:true,path:'/verified/installer.dmg'});
  await ui.poll();
  assert.equal(ui.nodes.get('install-update').textContent,'打开安装包');
  update.canInstall=false;await ui.poll();
  assert.equal(ui.nodes.get('install-update').hidden,true);
  assert.equal(ui.nodes.get('skip-update').hidden,true);
  assert.equal(ui.nodes.get('update-status').textContent,'已下载');
  assert.doesNotMatch(ui.nodes.get('update-state').textContent,/重启/);
});

test('unsupported updates explain manual downloads in both languages',async()=>{
  const ui=await renderer();ui.value.update={state:'unsupported',current:'1.2.2'};
  await ui.poll();assert.equal(ui.nodes.get('check-update').disabled,true);
  assert.equal(ui.nodes.get('install-update').hidden,true);
  assert.match(ui.nodes.get('update-state').textContent,/发布页面/);
  ui.run("applyLanguage('en')");assert.match(ui.nodes.get('update-state').textContent,/releases page/);
});

test('download cache loads on entering updates and keeps the update page across languages without polling disk',async()=>{
  const ui=await renderer();let reads=0;
  ui.value.update={state:'idle',current:'2.2.2-preview.3'};await ui.poll();
  ui.api.updateCache=async()=>{reads++;return {entries:[],totalBytes:0};};
  assert.equal(reads,0);ui.run("tab('updates')");await new Promise(setImmediate);
  assert.equal(reads,1);assert.equal(ui.nodes.get('update-cache-state').textContent,'暂无下载缓存。');
  assert.equal(ui.nodes.get('update-cache-all').disabled,true);assert.equal(ui.nodes.get('update-cache-delete').disabled,true);
  for(let i=0;i<10;i++)ui.run('updates.render()');
  ui.run("applyLanguage('en')");assert.equal(reads,1);assert.equal(ui.run('maintenanceView'),'updates');
  assert.equal(ui.nodes.get('update-cache-state').textContent,'No downloaded packages.');
  assert.equal(ui.nodes.get('update-cache-summary').textContent,'0 packages, 0 B');
});

test('download cache selects only removable packages, preserves cancellation and deletes without installing',async()=>{
  const ui=await renderer();let requests=[],installs=0,cancel=true;
  const entries=[{id:'stable.zip',version:'2.2.1',platform:'darwin',arch:'arm64',format:'zip',size:1024,modifiedAt:1000,inUse:false},{id:'preview.zip',version:'2.2.2-preview.3',platform:'darwin',arch:'arm64',format:'zip',size:2048,modifiedAt:2000,inUse:true}];
  ui.value.update={state:'idle',current:'2.2.2-preview.3'};await ui.poll();
  ui.api.installUpdate=async()=>{installs++;};
  ui.api.updateCache=async body=>{requests.push(JSON.parse(JSON.stringify(body)));return body.action==='list'?{entries,totalBytes:3072}:cancel?{entries,totalBytes:3072,cancelled:true}:{entries:[entries[1]],totalBytes:2048,deleted:[entries[0].id]};};
  ui.run("tab('updates')");await new Promise(setImmediate);
  const boxes=ui.nodes.get('update-cache-list').querySelectorAll('input');
  assert.equal(boxes.length,2);assert.equal(boxes[0].disabled,false);assert.equal(boxes[1].disabled,true);
  boxes[0].checked=true;boxes[0].onchange();assert.equal(ui.nodes.get('update-cache-delete').disabled,false);
  await ui.nodes.get('update-cache-delete').onclick();
  assert.deepEqual(requests[1],{action:'delete',ids:['stable.zip']});assert.equal(boxes[0].checked,true);
  assert.match(ui.nodes.get('update-cache-state').textContent,/已取消删除/);
  ui.run("applyLanguage('en')");assert.match(ui.nodes.get('update-cache-state').textContent,/Deletion cancelled/);
  ui.nodes.get('update-cache-all').checked=false;ui.nodes.get('update-cache-all').onchange();assert.equal(ui.nodes.get('update-cache-delete').disabled,true);
  ui.nodes.get('update-cache-all').checked=true;ui.nodes.get('update-cache-all').onchange();
  assert.equal(ui.nodes.get('update-cache-list').querySelectorAll('input')[0].checked,true);
  cancel=false;await ui.nodes.get('update-cache-delete').onclick();
  assert.equal(ui.nodes.get('update-cache-list').children.length,1);assert.equal(ui.nodes.get('update-cache-delete').disabled,true);
  assert.match(ui.nodes.get('update-cache-state').textContent,/were deleted/);assert.equal(installs,0);
});

test('cache operations lock while updating or deleting and refresh once a download completes',async()=>{
  const ui=await renderer();let reads=0,deletes=0,finish,installs=0;
  const entries=[{id:'fixture.deb',version:'2.2.1',platform:'linux',arch:'x64',format:'deb',size:10,inUse:false}];
  ui.value.update={state:'idle',current:'2.2.2-preview.3'};await ui.poll();
  ui.api.updateCache=body=>{if(body.action==='list'){reads++;return Promise.resolve({entries,totalBytes:10});}deletes++;return new Promise(resolve=>{finish=resolve;});};
  ui.api.installUpdate=async()=>{installs++;};ui.run("tab('updates')");await new Promise(setImmediate);
  ui.nodes.get('update-cache-all').checked=true;ui.nodes.get('update-cache-all').onchange();
  ui.value.update.state='downloading';await ui.poll();
  assert.equal(ui.nodes.get('update-cache-list').querySelectorAll('input')[0].disabled,true);
  assert.equal(ui.nodes.get('update-cache-delete').disabled,true);await ui.nodes.get('update-cache-delete').onclick();assert.equal(deletes,0);
  ui.value.update.state='downloaded';await ui.poll();await new Promise(setImmediate);assert.equal(reads,2);
  const deletion=ui.nodes.get('update-cache-delete').onclick();
  assert.equal(ui.nodes.get('check-update').disabled,true);assert.match(ui.nodes.get('update-cache-state').textContent,/正在删除/);
  await ui.nodes.get('install-update').onclick();assert.equal(installs,0);
  finish({entries:[],totalBytes:0,deleted:['fixture.deb']});await deletion;
  assert.equal(ui.nodes.get('update-cache-refresh').disabled,false);
});

test('cache read and deletion failures keep usable state and require an explicit retry',async()=>{
  const ui=await renderer('en');let reads=0;
  ui.value.update={state:'idle',current:'2.2.2-preview.3'};await ui.poll();
  ui.api.updateCache=async()=>{reads++;throw Error('fixture unavailable');};
  ui.run("tab('updates')");await new Promise(setImmediate);
  assert.match(ui.nodes.get('update-cache-state').textContent,/Could not complete.*fixture unavailable/);
  for(let i=0;i<10;i++)ui.run('updates.render()');assert.equal(reads,1);
  ui.api.updateCache=async body=>{if(body.action==='delete')throw Error('fixture delete failure');return {entries:[{id:'cache.zip',version:'2.2.1',format:'zip',size:20}],totalBytes:20};};
  await ui.nodes.get('update-cache-refresh').onclick();ui.nodes.get('update-cache-all').checked=true;ui.nodes.get('update-cache-all').onchange();
  await ui.nodes.get('update-cache-delete').onclick();assert.match(ui.nodes.get('update-cache-state').textContent,/fixture delete failure/);
  assert.equal(ui.nodes.get('update-cache-list').children.length,1);assert.equal(ui.nodes.get('update-cache-delete').disabled,false);
});

test('official release history preserves explicit version choices and separates download from installation',async()=>{
  const ui=await renderer();let lists=0,downloads=[],installs=[];
  const releases=[{version:'2.2.2',channel:'stable',assets:[{id:'stable-zip',name:'stable.zip',format:'zip',size:100}]},{version:'2.2.2-preview.3',channel:'preview',assets:[{id:'preview-zip',name:'preview.zip',format:'zip',size:200},{id:'preview-dmg',name:'preview.dmg',format:'dmg',size:300}]}];
  ui.value.update={state:'idle',current:'2.2.2',channel:'stable'};await ui.poll();
  ui.api.updateVersions=async body=>{if(body.action==='list'){lists++;return {current:'2.2.2',platform:'darwin',arch:'arm64',releases};}const release=releases.find(release=>release.assets.some(asset=>asset.id===body.id)),asset=release.assets.find(asset=>asset.id===body.id);ui.value.update={state:'available',current:'2.2.2',version:release.version,selected:true,intent:'switch-version',candidateId:asset.id,format:asset.format,assetName:asset.name,manualInstall:asset.format==='dmg'};return ui.value.update;};
  ui.api.downloadUpdate=async body=>{downloads.push(body.candidateId);ui.value.update={...ui.value.update,state:'downloaded',path:'/cache/preview.zip'};};
  ui.api.installUpdate=async body=>{installs.push(body.candidateId);};
  assert.equal(lists,0);ui.run("tab('updates')");await new Promise(setImmediate);assert.equal(lists,1);
  assert.equal(ui.nodes.get('update-versions-download').disabled,true);
  ui.nodes.get('update-versions-version').value='2.2.2-preview.3';await ui.nodes.get('update-versions-version').onchange();
  assert.equal(ui.nodes.get('update-versions-asset').value,'preview-zip');assert.equal(ui.nodes.get('update-versions-download').disabled,false);
  assert.equal(ui.nodes.get('skip-update').hidden,true);assert.equal(ui.nodes.get('update-badge').hidden,true);assert.equal(ui.nodes.get('update-status').textContent,'已选择版本');
  ui.run("tab('overview')");assert.equal(ui.nodes.get('update-banner').hidden,true);ui.run("tab('updates')");
  assert.equal(downloads.length,0);assert.equal(installs.length,0);
  await ui.nodes.get('update-versions-download').onclick();assert.deepEqual(downloads,['preview-zip']);assert.equal(installs.length,0);
  assert.equal(ui.nodes.get('update-versions-install').disabled,false);await ui.nodes.get('update-versions-install').onclick();assert.deepEqual(installs,['preview-zip']);
  ui.run("tab('overview');tab('updates');applyLanguage('en')");assert.equal(lists,1);assert.equal(ui.nodes.get('update-versions-version').value,'2.2.2-preview.3');
  assert.equal(ui.nodes.get('update-versions-install').textContent,'Switch version and restart');
  ui.nodes.get('update-versions-asset').value='preview-dmg';await ui.nodes.get('update-versions-asset').onchange();assert.equal(ui.nodes.get('update-versions-install').textContent,'Download and open installer');
  ui.value.update={...ui.value.update,state:'downloaded',path:'/cache/preview.dmg'};await ui.poll();assert.equal(ui.nodes.get('update-versions-install').textContent,'Open installer');
  ui.nodes.get('update-versions-version').value='2.2.2';await ui.nodes.get('update-versions-version').onchange();
  await ui.nodes.get('update-versions-install').onclick();assert.deepEqual(installs,['preview-zip','stable-zip']);
});

test('release channel filtering clears an out-of-filter package without downloading or switching versions',async()=>{
  const ui=await renderer('en');let selected=0;
  ui.value.update={state:'idle',current:'2.2.2'};await ui.poll();
  ui.api.updateVersions=async body=>{assert.equal(body.action,'list');return {platform:'win32',arch:'x64',releases:[{version:'2.2.2-preview.3',channel:'preview',assets:[{id:'installer',name:'fixture.exe',format:'exe',size:10}]}]};};
  ui.run("tab('updates')");await new Promise(setImmediate);
  ui.nodes.get('update-versions-channel').value='stable';ui.nodes.get('update-versions-channel').onchange();
  assert.equal(ui.nodes.get('update-versions-version').disabled,true);assert.match(ui.nodes.get('update-versions-state').textContent,/No packages/);
  assert.equal(ui.nodes.get('update-versions-download').disabled,true);assert.equal(ui.nodes.get('update-versions-install').disabled,true);assert.equal(selected,0);
  assert.equal(ui.nodes.get('update-versions-platform').textContent,'Windows x64');
});

test('release history loading failures are translated and retried only on explicit refresh',async()=>{
  const ui=await renderer('en');let reads=0;
  ui.value.update={state:'idle',current:'2.2.2'};await ui.poll();
  ui.api.updateVersions=async()=>{reads++;throw Error('fixture release failure');};
  ui.run("tab('updates')");await new Promise(setImmediate);assert.equal(reads,1);
  for(let i=0;i<10;i++)ui.run('updates.render()');assert.equal(reads,1);
  assert.match(ui.nodes.get('update-versions-state').textContent,/Could not complete.*fixture release failure/);
  await ui.nodes.get('update-versions-refresh').onclick();assert.equal(reads,2);
});

test('release list refresh preserves the selected package name while rebinding new opaque asset identities',async()=>{
  const ui=await renderer();let generation=0,selected=[],downloads=0,installs=0,missing=false;
  ui.value.update={state:'idle',current:'2.2.2'};await ui.poll();
  ui.api.updateVersions=async body=>{
    if(body.action==='list'){generation++;return {platform:'darwin',arch:'arm64',releases:[{version:'2.2.2-preview.3',channel:'preview',assets:missing?[]:[{id:'opaque-'+generation,name:'preview.zip',format:'zip',size:20}]}]};}
    selected.push(body.id);ui.value.update={state:'available',current:'2.2.2',version:'2.2.2-preview.3',selected:true,candidateId:'candidate-'+body.id};return ui.value.update;
  };
  ui.api.downloadUpdate=async()=>{downloads++;};ui.api.installUpdate=async()=>{installs++;};
  ui.run("tab('updates')");await new Promise(setImmediate);
  ui.nodes.get('update-versions-version').value='2.2.2-preview.3';await ui.nodes.get('update-versions-version').onchange();
  await ui.nodes.get('update-versions-refresh').onclick();
  assert.equal(ui.nodes.get('update-versions-version').value,'2.2.2-preview.3');assert.equal(ui.nodes.get('update-versions-asset').value,'opaque-2');
  assert.deepEqual(selected,['opaque-1','opaque-2']);assert.equal(ui.run('snapshot.update.candidateId'),'candidate-opaque-2');assert.equal(ui.nodes.get('update-versions-download').disabled,false);
  assert.equal(downloads,0);assert.equal(installs,0);
  missing=true;await ui.nodes.get('update-versions-refresh').onclick();
  assert.equal(ui.nodes.get('update-versions-version').value,'');assert.equal(ui.nodes.get('update-versions-asset').value,'');
  assert.equal(ui.nodes.get('update-versions-download').disabled,true);assert.equal(ui.nodes.get('update-versions-install').disabled,true);assert.deepEqual(selected,['opaque-1','opaque-2']);
});

test('login fields and passwords stay out of global saves and ordinary Start still blocks unrelated drafts',async()=>{
  const ui=await renderer();
  assert.equal(ui.nodes.has('password'),false);
  assert.equal(ui.nodes.has('revoke-bound-devices'),false);
  assert.equal(ui.nodes.has('auth-mode'),false);
  assert.equal(ui.nodes.has('username'),false);
  assert.equal(ui.nodes.has('session-hours'),false);
  assert.equal(ui.run('collect().auth'),undefined);
  const preview=ui.nodes.get('codex-bin');
  Object.assign(preview,{id:'codex-bin',type:'text',closest:()=>({dataset:{panel:'accounts'}})});
  ui.nodes.get('settings').querySelectorAll=()=>[preview];
  ui.run('savedFields=fieldValues()');
  preview.value='/draft';ui.nodes.get('settings').onchange();
  await ui.start();
  assert.equal(ui.run('dirty'),true);
  assert.ok(!ui.calls.includes('start'));
  assert.match(ui.nodes.get('toast-message').textContent,/请先保存配置/);
});

test('LAN selection drafts survive polling and are saved with local browser access disabled',async()=>{
  const ui=await renderer();
  ui.value.networkInterfaces=[
    {id:'Ethernet',name:'Ethernet',addresses:['192.168.1.7']},
    {id:'VMnet8',name:'VMnet8',addresses:['192.168.55.1']}];
  await ui.poll();
  assert.deepEqual(Array.from(ui.run('lanDraft')),['Ethernet','VMnet8']);
  ui.nodes.get('lan-dialog').open=true;ui.nodes.get('lan-scope').value='selected';
  ui.run("lanDraft=['Ethernet']");
  await ui.poll();assert.deepEqual(Array.from(ui.run('lanDraft')),['Ethernet']);
  let edit;
  ui.api.networkSettings=async value=>{edit=value;ui.value.preferences.lanInterfaces=value.value;return {applied:true};};
  await ui.run("applyNetwork({setting:'lanInterfaces',value:lanDraft},$('lan-dialog'))");
  assert.deepEqual(Array.from(edit.value),['Ethernet']);
  assert.equal(edit.setting,'lanInterfaces');
  ui.value.runtime.running=true;await ui.poll();
  assert.notEqual(ui.nodes.get('local-access').disabled,true);
  assert.equal(ui.nodes.get('lan-scope').disabled,false);
});

test('selected adapter identity survives its address changing',async()=>{
  const ui=await renderer();
  ui.value.preferences.lanInterfaces=['Wi-Fi'];
  ui.value.preferences.lanAddresses=['192.168.1.7'];
  ui.value.networkInterfaces=[{id:'Wi-Fi',name:'Wi-Fi',addresses:['192.168.1.7']}];
  await ui.poll();
  ui.value.networkInterfaces=[{id:'Wi-Fi',name:'Wi-Fi',addresses:['192.168.3.9']}];
  await ui.poll();
  assert.deepEqual(Array.from(ui.run('lanDraft')),['Wi-Fi']);
  assert.match(ui.run("document.getElementById('lan-addresses').children[0].children[1].textContent"),/192\.168\.3\.9/);
  assert.equal(Object.hasOwn(ui.run('collect().preferences'),'lanAddresses'),false);
});

test('network recovery preserves an explicit off choice and does not overwrite general drafts',async()=>{
  const ui=await renderer(),calls=[];ui.value.networkAdaptation={enabled:false};ui.value.runtime.running=true;
  ui.api.networkAdaptation=async payload=>{calls.push(payload);ui.value.networkAdaptation={enabled:payload.enabled};return ui.value.networkAdaptation;};
  await ui.poll();const box=ui.nodes.get('network-adaptation-enabled');assert.equal(box.checked,false);assert.equal(box.disabled,false);
  ui.nodes.get('port').value='8790';box.checked=true;await box.onchange({stopPropagation(){}});
  assert.equal(calls.length,1);assert.equal(calls[0].action,'set');assert.equal(calls[0].enabled,true);assert.equal(box.checked,true);assert.equal(ui.nodes.get('port').value,'8790');
  assert.equal(Object.hasOwn(ui.run('collect().preferences'),'networkAdaptation'),false);
  assert.equal(Object.hasOwn(ui.run('collect().preferences'),'networkAdaptationEnabled'),false);
  box.id='network-adaptation-enabled';ui.nodes.get('settings').querySelectorAll=()=>[box];assert.equal(ui.run('fields().length'),0);
});

test('desktop network recovery reconciles an uncertain write exactly once',async()=>{
  const ui=await renderer(),calls=[];ui.value.networkAdaptation={enabled:false};
  ui.api.networkAdaptation=async payload=>{calls.push(payload);if(payload.action==='set')throw Error('timeout');return {enabled:true};};await ui.poll();
  const box=ui.nodes.get('network-adaptation-enabled');box.checked=true;await box.onchange();
  assert.deepEqual(calls.map(row=>row.action),['set','status']);assert.equal(box.checked,true);assert.equal(box.disabled,false);
  assert.doesNotMatch(ui.nodes.get('toast-message').textContent,/timeout/);
  ui.api.networkAdaptation=async payload=>{if(payload.action==='set')throw Error('save rejected');return {enabled:true};};
  box.checked=false;await box.onchange();assert.equal(box.checked,true);assert.match(ui.nodes.get('toast-message').textContent,/save rejected/);
});

test('a snapshot started before the live network save cannot undo its result',async()=>{
  const ui=await renderer();ui.value.networkAdaptation={enabled:false};ui.api.networkAdaptation=async()=>({enabled:true});await ui.poll();
  let finish;ui.api.snapshot=()=>new Promise(resolve=>finish=resolve);const reading=ui.poll();
  const box=ui.nodes.get('network-adaptation-enabled');box.checked=true;await box.onchange();finish(structuredClone(ui.value));await reading;
  assert.equal(box.checked,true);assert.equal(ui.run('snapshot.networkAdaptation.enabled'),true);
});

test('network recovery IPC is narrowly allowlisted and forwarded by preload',async()=>{
  const fs=require('node:fs'),vm=require('node:vm');
  const script="let value='';process.stdin.on('data',data=>value+=data);process.stdin.on('end',()=>console.log(JSON.stringify({ok:true,result:{action:process.argv[1],payload:JSON.parse(value)}})));";
  const payload={action:'set',enabled:true};const result=await runWorker({executable:process.execPath,prefix:['-e',script],dataDir:'/fixture'},'network-adaptation',payload);
  assert.deepEqual(result,{action:'network-adaptation',payload});
  let api;const calls=[];vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../desktop/preload.cjs'),'utf8'),{process:{platform:'darwin'},require:()=>({contextBridge:{exposeInMainWorld(_name,value){api=value;}},ipcRenderer:{invoke(...args){calls.push(args);}}})});
  api.networkAdaptation(payload);assert.deepEqual(calls,[['bridge:network-adaptation',payload]]);
});

test('project navigation uses fixed project destinations',async()=>{
  const ui=await renderer(),opened=[];ui.api.open=async target=>opened.push(target);
  await ui.nodes.get('project-home').onclick();
  assert.deepEqual(opened,['project-home']);
  assert.equal(ui.nodes.has('project-issues'),false);assert.equal(ui.nodes.has('project-pulls'),false);
});

test('entry notification preference, current-link test and readiness stay independent of chat notifications',async()=>{
  const ui=await renderer();
  ui.value.preferences.tunnel=true;
  await ui.poll();
  assert.match(ui.nodes.get('address-notification-state').textContent,/未开启/);
  ui.value.notifications.addressEnabled=true;
  ui.value.notifications.addressName='Home computer';
  await ui.poll();
  assert.match(ui.nodes.get('address-notification-state').textContent,/至少一个/);
  ui.value.notifications.barkEnabled=true;
  await ui.poll();
  assert.equal(ui.nodes.get('address-enabled').checked,true);
  assert.equal(ui.nodes.get('address-name').value,'Home computer');
  assert.match(ui.nodes.get('address-notification-state').textContent,/已开启/);
  const calls=[];ui.api.testNotification=async payload=>{calls.push(payload);return {message:'accepted'};};
  await ui.nodes.get('test-address').onclick();
  assert.equal(calls[0].channel,'address');
  const config=ui.run('collect()');
  assert.equal(config.notifications,undefined);
  let saved;
  ui.api.notificationSettings=async patch=>{
    saved={...patch};
    return {...ui.value.notifications,...patch};
  };
  await ui.nodes.get('address-enabled').onchange({target:{checked:false}});
  assert.deepEqual(saved,{addressEnabled:false});
});


test('hidden controller pauses snapshots and skips rendering unchanged snapshots',async()=>{
 const ui=await renderer();let reads=0,paints=0;
 ui.api.snapshot=async()=>{reads++;return structuredClone(ui.value);};
 ui.context.countRender=()=>paints++;
 ui.run('const originalRender=render; render=(...args)=>{countRender(); originalRender(...args);};');
 await ui.poll();await ui.poll();assert.equal(paints,0);
 ui.value.runtime.running=true;await ui.poll();assert.equal(paints,1);
 ui.context.document.hidden=true;await ui.context.document.visibilitychange();await ui.poll();assert.equal(reads,3);
 ui.context.document.hidden=false;await ui.context.document.visibilitychange();await new Promise(setImmediate);assert.equal(reads,4);
});

test('snapshot worker reuses a process and isolates data directory changes',async()=>{
 const {createSnapshotWorker}=require('../desktop/shared/controller.cjs');
 const {EventEmitter}=require('node:events');
 const children=[],requests=[];
 const launch=()=>{
   const child=new EventEmitter(),instance=children.length+1;
   child.stdout=Object.assign(new EventEmitter(),{setEncoding(){}});
   child.stderr=new EventEmitter();
   child.stdin=new EventEmitter();
   child.kill=()=>{child.killed=true;};
   child.reply=(action,result)=>child.stdout.emit('data',JSON.stringify({action,ok:true,result})+'\n');
   child.stdin.write=line=>{
     const {action}=JSON.parse(line);
     requests.push(action);
     if(action==='snapshot')setImmediate(()=>child.reply(action,{instance}));
   };
   children.push(child);
   return child;
 };
 const worker=createSnapshotWorker({launch}),a={executable:'fixture',dataDir:'a'};
 try{
   const devices=worker.read(a,'devices');
   assert.equal(worker.read(a,'devices'),devices);
   assert.equal((await worker.read(a)).instance,1);
   children[0].reply('devices',{sessions:[{id:'phone'}]});
   assert.deepEqual(await devices,{sessions:[{id:'phone'}]});
   assert.deepEqual(requests,['devices','snapshot']);
   const oldDevices=assert.rejects(worker.read(a,'devices'),/状态查询已关闭/);
   assert.equal((await worker.read({...a,dataDir:'b'})).instance,2);
   await oldDevices;
   assert.ok(children[0].killed);
   children[1].emit('close');
   assert.equal((await worker.read(a)).instance,3);
 }finally{worker.close();}
 assert.ok(children[2].killed);
});


test('native window title and local target copy respect their fixed origins',async()=>{
  const fs=require('node:fs'),vm=require('node:vm'),requireMain=require('node:module').createRequire(path.resolve(__dirname,'../desktop/main.cjs'));
  const handlers={},events={},copied=[],opened=[];let instance,changes=0;
  class Window {
    constructor(options){instance=this;this.title=options.title;this.webContents={mainFrame:{url:require('node:url').pathToFileURL(path.resolve(__dirname,'../desktop/index.html')).href},setWindowOpenHandler(){},on(){},once(){}};}
    on(name,handler){events[name]=handler;}loadFile(){}getTitle(){return this.title;}setTitle(value){changes++;this.title=value;}
  }
  const context=vm.createContext({__dirname:path.resolve(__dirname,'../desktop'),process:{env:{},platform:'darwin'},require(name){
    if(name==='electron')return {app:{requestSingleInstanceLock:()=>true,whenReady:()=>({then(){}}),on(){},getPath:()=>'.tmp'},nativeTheme:{shouldUseDarkColors:false},BrowserWindow:Window,ipcMain:{handle:(name,handler)=>handlers[name]=handler},clipboard:{writeText:value=>copied.push(value)},shell:{openExternal:url=>opened.push(url)}};
    if(name==='node:fs')return {...fs,mkdirSync(){},writeFileSync(){}};
    if(name==='./features/connections/qr.cjs')return {};
    if(name==='./shared/gateway-language.cjs')return {publishLanguage(){}};
    return requireMain(name);
  }});
  vm.runInContext(fs.readFileSync(path.resolve(__dirname,'../desktop/main.cjs'),'utf8'),context);
  context.createWindow();context.register();
  assert.equal(instance.title,'Codex 手机网关');
  let prevented=0;events['page-title-updated']({preventDefault(){prevented++;}},'Different page title');
  assert.equal(prevented,1);assert.equal(instance.title,'Codex 手机网关');
  const event={sender:instance.webContents,senderFrame:instance.webContents.mainFrame};
  const originalWorker=context.worker,networkCalls=[];
  context.worker=async(action,payload)=>{networkCalls.push({action,payload});return {enabled:payload.enabled===true};};
  assert.equal((await handlers['bridge:network-adaptation'](event,{action:'set',enabled:true})).enabled,true);
  assert.deepEqual(networkCalls,[{action:'network-adaptation',payload:{action:'set',enabled:true}}]);
  await assert.rejects(handlers['bridge:network-adaptation']({...event,senderFrame:{}},{action:'set',enabled:false}),/不允许的界面来源/);
  assert.equal(networkCalls.length,1);context.worker=originalWorker;
  handlers['bridge:set-language'](event,'zh-CN');assert.equal(changes,0);
  handlers['bridge:set-language'](event,'en');assert.equal(changes,1);
  handlers['bridge:set-language'](event,'en');assert.equal(changes,1);
  vm.runInContext("lastSnapshot={urls:[],preferences:{port:8787}};updateQuitting=true;updater={status(){return {}}}",context);
  await handlers['bridge:copy'](event,'http://127.0.0.1:8787');
  await handlers['bridge:copy'](event,'http://127.0.0.1:8788');
  assert.deepEqual(copied,['http://127.0.0.1:8787','http://127.0.0.1:8788']);
  await assert.rejects(handlers['bridge:copy'](event,'http://127.0.0.1:65536'),/地址不可用/);
  await assert.rejects(handlers['bridge:copy'](event,'http://127.0.0.1:8788/path'),/地址不可用/);
  await assert.rejects(handlers['bridge:copy'](event,'http://192.168.1.2:8787'),/地址不可用/);
  await handlers['bridge:open'](event,'setup-external');
  assert.match(opened[0],/#external$/);
  const source='https://gemini-resets.com/zh-CN?ref=gh-codex-mobile-bridge',post='https://x.com/example/status/1234';
  for(const link of [source,post])await handlers['bridge:open'](event,link);
  for(const link of [source+'&next=bad',post+'?redirect=bad','https://x.com.bad/example/status/1234'])
    await assert.rejects(handlers['bridge:open'](event,link),/地址不可用/);
  assert.deepEqual(opened.slice(1),[source,post]);
});


test('English toast translates account failures and dynamic operation feedback',async()=>{
 const ui=await renderer('en');
 for(const message of ['请先保存连接配置。', '账号不存在，请刷新列表', '部分通道发送失败：ntfy；请在手机确认其他通道是否收到。']){
  ui.context.feedback(message,true);assert.doesNotMatch(ui.nodes.get('toast-message').textContent,/[\u4e00-\u9fff]/);
 }
});

test('hidden login launch starts the gateway and keeps background polling paused',async()=>{
  const ui=await renderer('zh-CN',{autoStart:true,hidden:true});
  assert.deepEqual(ui.calls,['snapshot','start']);
  await ui.poll();assert.deepEqual(ui.calls,['snapshot','start']);
});

test('Windows login startup enables gateway startup and preserves it when unchecked',async()=>{
  const ui=await renderer('zh-CN',{loginStartup:{supported:true,enabled:false}});
  assert.equal(ui.nodes.get('login-startup-setting').hidden,false);
  ui.nodes.get('login-startup').checked=true;await ui.nodes.get('login-startup').onchange();
  assert.equal(ui.nodes.get('auto-start').checked,true);
  assert.equal(ui.nodes.get('auto-start').disabled,true);
  assert.equal(ui.value.loginStartup.enabled,true);
  assert.equal(ui.context.collect().loginStartup,undefined);
  assert.equal(ui.context.collect().preferences.autoStart,undefined);
  ui.nodes.get('login-startup').checked=false;await ui.nodes.get('login-startup').onchange();
  assert.equal(ui.nodes.get('auto-start').checked,true);
  assert.equal(ui.nodes.get('auto-start').disabled,false);
});

test('startup approval forces auto-start, rejected writes restore saved values without touching drafts',async()=>{
  const ui=await renderer('zh-CN',{loginStartup:{supported:true,requiresApproval:true}});
  assert.match(ui.nodes.get('login-startup-hint').textContent,/系统设置/);
  assert.equal(ui.nodes.get('auto-start').disabled,true);
  assert.equal(ui.nodes.get('auto-start').checked,true);
  ui.nodes.get('codex-bin').value='/draft';
  ui.api.startupSettings=async changes=>{
    assert.deepEqual({...changes},{loginStartup:false,autoStart:true});
    throw Error('denied');
  };
  ui.nodes.get('login-startup').checked=false;
  await ui.nodes.get('login-startup').onchange();
  assert.equal(ui.nodes.get('login-startup').checked,true);
  assert.equal(ui.nodes.get('codex-bin').value,'/draft');
  assert.equal(ui.nodes.get('toast-message').textContent,'denied');
  ui.value.loginStartup={supported:false};
  await ui.poll();
  assert.equal(ui.nodes.get('login-startup-setting').hidden,true);
  assert.equal(ui.nodes.get('auto-start').disabled,false);
});

test('Windows login registration uses matching executable and arguments and reads system approval',()=>{
  const {createLoginStartup}=require('../desktop/login-startup.cjs');
  let settings={openAtLogin:false,executableWillLaunchAtLogin:false},readOptions,writeOptions;
  const app={isPackaged:true,getLoginItemSettings:options=>{readOptions=options;return settings;},setLoginItemSettings:options=>{writeOptions=options;settings={openAtLogin:options.name?false:options.openAtLogin,executableWillLaunchAtLogin:options.openAtLogin,launchItems:options.name&&options.openAtLogin?[{name:options.name,scope:'user',enabled:true}]:[]};}};
  const startup=createLoginStartup(app,{platform:'win32',executable:'C:/Program Files/Bridge.exe'});
  startup.set(true);assert.equal(startup.status().enabled,true);
  assert.deepEqual(readOptions,{path:'C:/Program Files/Bridge.exe',args:['--login-startup'],name:'Codex Mobile Bridge'});
  assert.deepEqual(writeOptions,{...readOptions,openAtLogin:true});
  assert.equal(startup.hidden(['app','--login-startup']),true);assert.equal(startup.hidden(['app']),false);
  settings.launchItems[0].enabled=false;assert.equal(startup.status().enabled,false);
  startup.set(false);assert.equal(startup.status().enabled,false);
  for(const platform of ['darwin','linux']){
    const other=createLoginStartup({...app,isPackaged:false},{platform});assert.equal(other.status().supported,false);assert.equal(other.hidden(['--login-startup']),false);
    assert.throws(()=>other.set(true));
  }
  app.isPackaged=false;
  const fs=require('node:fs'),os=require('node:os');
  const devRoot=fs.mkdtempSync(path.join(__dirname,'../.tmp/bridge startup '));
  const env={CMB_DATA_DIR:'D:/Project space/dev data'};
  const dev=createLoginStartup(app,{platform:'win32',executable:'D:/Project space/electron.exe',root:devRoot,env});
  assert.equal(dev.status().supported,true);dev.set(true);
  assert.deepEqual(writeOptions.args,[devRoot,'--login-startup']);
  assert.equal(writeOptions.name,'Codex Mobile Bridge Development');
  assert.equal(settings.openAtLogin,false);assert.equal(dev.status().enabled,true);
  settings.launchItems[0].enabled=false;assert.equal(dev.status().enabled,false);

  const {restoreDevelopmentEnvironment}=require('../desktop/login-startup.cjs');
  const restored={};restoreDevelopmentEnvironment(app,writeOptions.args,restored,'win32',devRoot);
  assert.deepEqual(restored,env);
  const manual={};restoreDevelopmentEnvironment(app,['D:/Project space'],manual,'win32');assert.deepEqual(manual,{});
  dev.set(false);assert.equal(dev.status().enabled,false);
  fs.rmSync(devRoot,{recursive:true,force:true});
});


test('Windows startup lookup handles Electron quoted paths with spaces',()=>{
  const {createLoginStartup}=require('../desktop/login-startup.cjs');
  const queries=[];
  const app={isPackaged:true,getLoginItemSettings:options=>{
    queries.push(options.path);
    return {launchItems:options.path.startsWith('"')?[{name:'Codex Mobile Bridge',scope:'user',enabled:true}]:[]};
  }};
  const startup=createLoginStartup(app,{platform:'win32',executable:'C:/Program Files/Codex Mobile Bridge.exe'});
  assert.equal(startup.status().enabled,true);
  assert.deepEqual(queries,['C:/Program Files/Codex Mobile Bridge.exe','"C:/Program Files/Codex Mobile Bridge.exe"']);
});

test('desktop WSL scope uses registered environment transport and restores native content',async()=>{
 let nativeReads=0;const ui=await renderer('zh-CN',{platform:'win32',AccountsPanel:class{attachApiAccess(panel,details){this.apiAccess=panel;this.apiDetails=details;}visible(){return true;}refresh(){nativeReads++;}resume(){}render(){}clear(){this.generation=(this.generation||0)+1;}}}),entry='wsl:'+'a'.repeat(32),requests=[];
 ui.api.cliAccess=async payload=>{requests.push(structuredClone(payload));return payload.operation==='environments'?{provider:'codex',environments:[{id:entry,label:'Ubuntu',distribution:'Ubuntu',user:'developer',configDir:'/home/developer/.codex'}]}:{provider:'codex',entry,identity:'wsl-digest',available:true,accounts:[],capabilities:{switch:true,models:true},blockers:[]};};
 await ui.run('wslAccountScopes[0].load()');const native=ui.nodes.get('accounts-content'),wrapper=native.beforeNode,select=wrapper.children[0].children[1];
 assert.equal(select.options.length,2);assert.equal(select.options[1].value,entry);select.value=entry;await select.onchange();await new Promise(setImmediate);
 assert.equal(native.hidden,true);assert.equal(ui.run('wslAccountScopes[0].panel.value.entry'),entry);assert.deepEqual(requests.at(-1),{action:'wslAccounts',provider:'codex',entry,operation:'list'});
 const readsBeforeReturn=nativeReads;select.value='local';select.onchange();assert.equal(nativeReads,readsBeforeReturn+1);assert.equal(native.hidden,false);assert.equal(ui.run('wslAccountScopes[0].panel.value'),null);assert.equal(ui.run('wslAccountScopes[0].panel.entry'),'');
});

for(const platform of ['darwin','linux'])test(platform+' desktop does not initialize WSL account scopes',async()=>{
 const ui=await renderer('zh-CN',{platform});assert.equal(ui.run('wslAccountScopes.length'),0);assert.equal(ui.calls.some(call=>call.cliAccess?.action==='wslAccounts'),false);
 await assert.rejects(ui.context.window.loadWslAccounts(),/不支持 WSL/);
});


test('Codex home is separate from the legacy account detail and its reset forecast',async()=>{
 const calls=[],ui=await renderer('zh-CN',{DesktopConnectionsPanel:class{
   constructor({summaryRunning}){this.running=summaryRunning;}syncPolling(){}loadClients(){}
 },AccountsPanel:class{
   constructor(options){Object.assign(this,options);} visible(){return !!this.show;} resume(){} render(){} refresh(){calls.push('detail');}
 }});
 ui.nodes.get('accounts-content').hidden=true;
 assert.equal(ui.run('desktopConnections.running()'),false);
 ui.run("snapshot.runtime.running=true;tab('accounts')");
 assert.equal(ui.run('desktopConnections.running()'),true);assert.deepEqual(calls,[]);
 assert.equal(ui.run('accountsPanel.visible()'),false);
 ui.api.accounts=async request=>calls.push({...request});
 await ui.run("accountsPanel.show=true;accountsPanel.value={resetDynamicEnabled:true};accountsPanel.read(true)");
 assert.deepEqual(calls,[{entry:'desktop',action:'list',resetForecast:'refresh'}]);
});

test('gateway changes invalidate home quota without touching the account detail',async()=>{
 const results=[],ui=await renderer('zh-CN',{DesktopConnectionsPanel:class{
   resetHomeWallets(){results.push('reset');}
 },AccountsPanel:class{
   visible(){return false;} resume(){results.push('resume');} refresh(){results.push('refresh');} render(){}
 }});
 results.length=0;
 ui.publish({snapshot:{...ui.value,runtime:{...ui.value.runtime,instanceId:'new',running:true}}});
 assert.deepEqual(results,['reset']);
});

test('update reminder selects the update tab within maintenance',async()=>{
 const fs=require('node:fs'),vm=require('node:vm'),ui=await renderer();
 const panels=Object.fromEntries(['advanced','updates','logs'].map(name=>[name,{dataset:{panel:name},hidden:false}]));
 const banner=ui.nodes.get('update-banner'),html=fs.readFileSync(path.join(__dirname,'../desktop/index.html'),'utf8');banner.dataset.jump=html.match(/id="update-banner" data-jump="([^"]+)"/)[1];
 ui.context.document.querySelectorAll=selector=>selector==='[data-panel]'?Object.values(panels):selector==='[data-jump]'?[banner]:[];
 const code=fs.readFileSync(path.join(__dirname,'../desktop/shell/renderer.js'),'utf8');ui.run(code.split('\n').find(line=>line.startsWith("document.querySelectorAll('[data-jump]')")));
 banner.onclick();assert.equal(ui.run('activeTab'),'advanced');assert.equal(panels.updates.hidden,false);assert.equal(panels.advanced.hidden,true);assert.equal(panels.logs.hidden,true);assert.equal(ui.nodes.get('page-title').textContent,'应用与维护');
 assert.equal(ui.nodes.get('page-back').hidden,true);
 ui.run("tab('logs')");assert.equal(panels.logs.hidden,false);assert.equal(panels.updates.hidden,true);
 ui.run("tab('advanced')");assert.equal(panels.advanced.hidden,false);assert.equal(panels.updates.hidden,true);assert.equal(ui.nodes.get('page-back').hidden,true);
});
