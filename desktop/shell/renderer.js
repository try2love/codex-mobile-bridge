'use strict';
const $=id=>document.getElementById(id),api=window.bridgeDesktop,t=BridgeI18n.t;
const gatewayActionsAvailable=api.capabilities?.gateway??api.desktopServiceMode!=='cli-only';
const quotaContinuationAvailable=api.desktopServiceMode!=='cli-only';
// Tie all account operations to the profile actually displayed by the renderer.
const clientApi={
  ...api,
  accounts:value=>api.accounts(value,snapshot?.dataDir),
  cliAccess:value=>api.cliAccess(value,snapshot?.dataDir),
  desktopSessions:value=>api.desktopSessions(value,snapshot?.dataDir),
};
const quotaContinuationSetting=$('quota-continue-setting');
let activeClientConfig=null;
if(!quotaContinuationAvailable&&$('quota-continue-enabled'))$('quota-continue-enabled').disabled=true;
const quotaContinuationToggle=quotaContinuationSetting?new QuotaContinuationToggle({
  input:$('quota-continue-enabled'),error:$('quota-continue-error'),status:$('quota-continue-status'),
  tasks:$('quota-continue-tasks'),exclude:(threadId,excluded)=>clientApi.accounts({action:'quotaContinuation',threadId,excluded}),
  read:()=>clientApi.accounts({action:'quotaContinuation'}),write:enabled=>clientApi.accounts({action:'quotaContinuation',enabled}),
  visible:()=>!document.hidden&&activeTab==='accounts'&&activeClientConfig==='codex'
}):null;
if(quotaContinuationToggle){
  const refreshQuota=()=>quotaContinuationAvailable?quotaContinuationToggle.refresh():undefined;
  window.addEventListener('focus',refreshQuota);
  document.addEventListener('visibilitychange',refreshQuota);
  document.addEventListener('bridge-client-config',event=>{
    activeClientConfig=event.detail;
    quotaContinuationSetting.hidden=activeClientConfig!=='codex';
    refreshQuota();
  });
  if(quotaContinuationAvailable)setInterval(refreshQuota,10000);
}
let appearanceRevision=0,appearanceTheme='system';
const appearanceButtons=[...document.querySelectorAll('[data-set-theme]')];
const systemAppearance=window.matchMedia?.('(prefers-color-scheme: dark)');
function applyAppearance(){
  const theme=appearanceTheme==='system'?(systemAppearance?.matches?'dark':'light'):appearanceTheme;
  document.documentElement.dataset.theme=theme;
}
if(systemAppearance){
  applyAppearance();
  systemAppearance.addEventListener('change',()=>{if(appearanceTheme==='system')applyAppearance();});
}
async function updateAppearance(theme){
  if(typeof api.appearance!=='function')return;
  const revision=++appearanceRevision,directory=snapshot?.dataDir;
  try{
    const value=await api.appearance(theme);
    if(revision===appearanceRevision&&directory===snapshot?.dataDir){
      appearanceTheme=value.theme;
      applyAppearance();
    }
  }catch(error){
    if(revision===appearanceRevision)feedback(error.message,true);
  }finally{
    if(revision===appearanceRevision)for(const button of appearanceButtons){
      button.setAttribute('aria-pressed',String(button.dataset.setTheme===appearanceTheme));
    }
  }
}
for(const button of appearanceButtons)button.onclick=()=>updateAppearance(button.dataset.setTheme);
let snapshot,dirty=false,loading,startingUntil=0,startingTimer,activeTab='overview',maintenanceView='advanced',savedFields={},lastFeedback;
let gatewayStartFailure=null,startingFor=null,passwordRetry=null;
let networkAdaptationState,networkAdaptationBusy=false,networkAdaptationRevision=0,networkAdaptationError='';
const defaultWebhookBodyTemplate=JSON.stringify({event:'{{event}}',title:'{{title}}',body:'{{body}}',session_name:'{{session_name}}',url:'{{url}}'},null,2);
let webhookTemplates={},revealedWebhookUrl='',webhookRevealRequest=0;
let webhookSelectedId='legacy',webhookCreating=false,webhookSavedFields=null,webhookSaving=false,webhookRenderedRowSignature='';
function webhookRows(){const config=snapshot?.notifications||{};return config.webhookEndpoints||[{...config,webhookId:'legacy',webhookName:t('默认 Webhook')}];}
function webhookRow(){return webhookRows().find(row=>row.webhookId===webhookSelectedId)||{};}
function webhookFields(){return {webhookName:webhookSelectedId==='legacy'?'默认 Webhook':$('webhook-name').value.trim(),webhookEnabled:$('webhook-enabled').checked,webhookProvider:$('webhook-provider').value,webhookSignEnabled:$('webhook-sign-enabled').checked,webhookBodyTemplate:$('webhook-body-template').value,clearWebhookUrl:$('clear-webhook-url').checked,clearWebhookHeaders:$('clear-webhook-headers').checked,clearWebhookSignSecret:$('clear-webhook-sign-secret').checked};}
function webhookDirty(){return webhookCreating||!webhookSavedFields||JSON.stringify(webhookFields())!==JSON.stringify(webhookSavedFields)||!!(webhookUrlDraft()||$('webhook-headers').value||$('webhook-sign-secret').value);}
function webhookDisplayName(row){return row.webhookId==='legacy'&&(!row.webhookName||row.webhookName==='默认 Webhook')?t('默认 Webhook'):row.webhookName||'';}
function syncWebhookDelete(){
  $('webhook-delete').hidden=webhookCreating||!webhookRows().some(row=>row.webhookId===webhookSelectedId);
}
function renderWebhookCopy(row){
  if(webhookSelectedId==='legacy'&&!webhookCreating)$('webhook-name').value=webhookDisplayName({...row,webhookId:'legacy'});
  $('webhook-url-saved').textContent=row.hasWebhookUrl?t('地址已保存：')+(row.webhookUrlDisplay||''):t('尚未保存地址');
  $('webhook-url').placeholder=t(row.hasWebhookUrl?'已保存，留空保留':'输入 HTTPS 地址');
  $('webhook-headers-saved').textContent=t(row.hasWebhookHeaders?'已保存请求头；留空保留':'尚未保存请求头');
  $('webhook-sign-saved').textContent=t(row.hasWebhookSignSecret?'已保存签名密钥；留空保留':'尚未保存签名密钥');
  $('webhook-provider-hint').textContent=webhookProviderHint(row);
  const visible=$('webhook-url').type==='text';$('webhook-url-eye').textContent=t(visible?'隐藏地址':'显示地址');$('webhook-url-eye').setAttribute('aria-label',t(visible?'隐藏地址':'显示地址'));
}
function renderWebhookEditor(row){
  hideWebhookUrl();webhookTemplates=row.webhookTemplates||snapshot?.notifications?.webhookTemplates||webhookTemplates;
  input('webhook-name',webhookDisplayName({...row,webhookId:webhookSelectedId}));$('webhook-name').disabled=webhookSelectedId==='legacy'&&!webhookCreating;
  $('webhook-enabled').checked=!!row.webhookEnabled;input('webhook-provider',row.webhookProvider||'auto');$('webhook-sign-enabled').checked=!!row.webhookSignEnabled;
  input('webhook-body-template',row.webhookBodyTemplate||webhookTemplates.generic||defaultWebhookBodyTemplate);
  for(const id of ['webhook-url','webhook-headers','webhook-sign-secret'])input(id,'');
  for(const id of ['clear-webhook-url','clear-webhook-headers','clear-webhook-sign-secret'])$(id).checked=false;
  renderWebhookCopy(row);webhookSavedFields=webhookFields();webhookRenderedRowSignature=JSON.stringify(row);
}
function selectWebhook(id){if(webhookSaving)return;if(webhookDirty()){feedback(t('请先保存或取消当前修改。'),true);return;}webhookSelectedId=id;webhookCreating=false;renderWebhookEditor(webhookRow());syncWebhookDelete();}
function webhookUrlDraft(){return $('webhook-url').value===revealedWebhookUrl?'':$('webhook-url').value.trim();}
function selectedWebhookTemplate(config=webhookRow()){const provider=$('webhook-provider').value;return webhookTemplates[provider==='auto'?config.webhookResolvedProvider||'generic':provider]||webhookTemplates.generic||defaultWebhookBodyTemplate;}
function switchWebhookTemplate(){const current=$('webhook-body-template').value;if(!current.trim()||(current===defaultWebhookBodyTemplate||Object.values(webhookTemplates).includes(current)))input('webhook-body-template',selectedWebhookTemplate());}
function hideWebhookUrl(){webhookRevealRequest++;if(revealedWebhookUrl&&$('webhook-url').value===revealedWebhookUrl)$('webhook-url').value='';revealedWebhookUrl='';$('webhook-url').type='password';$('webhook-url-eye').textContent=t('显示地址');$('webhook-url-eye').setAttribute('aria-label',t('显示地址'));}
async function toggleWebhookUrl(){
  if($('webhook-url').type==='text'){hideWebhookUrl();updateDirty();return;}
  if($('webhook-url').value||!webhookRow().hasWebhookUrl){$('webhook-url').type='text';$('webhook-url-eye').textContent=t('隐藏地址');$('webhook-url-eye').setAttribute('aria-label',t('隐藏地址'));return;}
  const request=++webhookRevealRequest,directory=snapshot.dataDir,before=$('webhook-url').value,id=webhookSelectedId;
  try{const result=await api.readCredentials({channel:'webhook',webhookId:id});if(request!==webhookRevealRequest||webhookSelectedId!==id||snapshot?.dataDir!==directory||activeTab!=='notifications'||$('webhook-url').value!==before)return;revealedWebhookUrl=result.webhookUrl||'';$('webhook-url').value=revealedWebhookUrl;$('webhook-url').type='text';$('webhook-url-eye').textContent=t('隐藏地址');$('webhook-url-eye').setAttribute('aria-label',t('隐藏地址'));updateDirty();}catch(error){feedback(error.message,true);}
}
function webhookProviderHint(config){
  const provider=$('webhook-provider').value;
  return t(({auto:config.webhookResolvedProvider==='feishu'?'已识别飞书地址；默认模板自动使用飞书格式。':'按地址自动识别服务类型，并选择相应默认模板。',generic:'自定义 HTTPS Webhook，可编辑 JSON 正文。',feishu:'飞书群机器人地址形如 open.feishu.cn/open-apis/bot/v2/hook/…；签名可选。',dingtalk:'钉钉群机器人地址形如 oapi.dingtalk.com/robot/send?access_token=…；签名可选。',discord:'Discord 地址形如 discord.com/api/webhooks/…；content 最多 2000 字符。',telegram:'Telegram 地址形如 api.telegram.org/bot…/sendMessage；在 JSON 中填写 chat_id，text 最多 4096 字符。'})[provider]||'');
}
function webhookHeaders(){
  const raw=$('webhook-headers').value.trim();if(!raw)return {};
  let value;try{value=JSON.parse(raw);}catch{throw Object.assign(Error(t('请求头必须是有效的 JSON 对象。')),{validation:{field:'webhook-headers'}});}
  if(!value||Array.isArray(value)||typeof value!=='object'||Object.entries(value).some(([key,item])=>!key||typeof item!=='string'))throw Object.assign(Error(t('请求头必须是字符串键值组成的 JSON 对象。')),{validation:{field:'webhook-headers'}});
  return value;
}
const busyActions=new Set();
let saving=false,startPending=false,stopPending=false,cloudflaredBusy=false,cloudflaredResult=null,cloudflaredProgress=null;
const titles={'desktop-sessions':'桌面会话',harness:'Harness 官方 Web',overview:t('概览'),network:t('网络访问'),devices:t('登录与设备'),notifications:t('消息通知'),advanced:t('应用与维护'),accounts:t('客户端与接入'),account:t('账户与额度'),updates:t('软件更新'),logs:t('网关运行日志')};
const noticePage=createNotificationPage();
const watchPanel=new WatchPanel({root:$('watches'),read:dataDir=>api.notificationWatches({action:'list',dataDir}),change:value=>api.notificationWatches(value)});
$('notice-watches').ontoggle=()=>{if($('notice-watches').open&&snapshot)void watchPanel.refresh(snapshot);};
const updates=DesktopUpdates({
  $,api,t,feedback,refresh,read:()=>snapshot,
  visible:()=>activeTab==='advanced'&&maintenanceView==='updates',
  hideBanner:()=>activeTab==='advanced',
  installBlocker(){
    if(dirty||devicePage?.hasDraft()||networkApplying||editedConnection&&connectionEdited(editedConnection))return '请先保存配置，再更新应用。';
    if(cloudflaredBusy||startPending||$('save').disabled||busyActions.size)return '请等待当前操作完成后再更新。';
  },
  lock(locked){
    $('settings').inert=locked;
    if(locked)for(const id of ['start','stop','choose-data','install-cloudflared'])$(id).disabled=true;
    else renderCloudflared();
  }
});
const maintenance=DesktopMaintenance({
  $,api,t,feedback,read:()=>snapshot,
  startupSaved(result){
    snapshotEvent++;
    snapshot.preferences.autoStart=result.autoStart;
    if(result.loginStartup)snapshot.loginStartup=result.loginStartup;
    renderedSnapshot='';
  },
  async chooseDirectory(){
    try{
      const selected=await api.choose('data');
      if(!selected||selected===snapshot.dataDir)return;
      snapshotEvent++;
      maintenance.reset();
      if(loading)await loading;
      await refresh(true);
      if(snapshot.dataDir===selected)feedback('已切换网关目录，原来的网关进程继续运行。');
    }catch(error){feedback(error.message,true);}
  }
});
function pageHeader(title,parent,back){
  const up=$('page-back');
  $('page-title').textContent=title;
  $('hero-card').hidden=!!parent;
  up.hidden=!parent;
  up.onclick=parent?back:null;
  if(parent)up.setAttribute('aria-label',up.title=t('返回')+' '+parent);
}
document.addEventListener('keydown',event=>{
  if(event.key==='Escape'&&!event.defaultPrevented&&!$('page-back').hidden&&!document.querySelector('dialog[open]')){
    event.preventDefault();
    $('page-back').click();
  }
});
const harnessPanel=typeof HarnessPanel==='undefined'?null:new HarnessPanel({root:$('harness-panel'),api,t,feedback});
const accountSummaryScope=value=>JSON.stringify([value?.dataDir,value?.runtime?.instanceId,value?.runtime?.running]);
const desktopConnections=typeof DesktopConnectionsPanel==='undefined'?null:new DesktopConnectionsPanel({root:$('desktop-connections'),api:clientApi,feedback,
  summaryScope:()=>accountSummaryScope(snapshot),summaryRunning:()=>snapshot?.runtime?.running!==false});
const desktopOverview=new DesktopOverview({
  root:document.querySelector('[data-panel="overview"]'),hero:$('hero-card'),
  api:clientApi,connections:desktopConnections,selectTab:tab,reportError:showError,
});
const codexPathExample=desktopConnections?.configurationExample?.('codex')||'~/.codex';
$('codex-home').placeholder=codexPathExample;
// Only these scalar controls submit through collect(). Client editors and instant-save
// panels may mount inside the same form but own their values and validation.
const gatewayFieldIds=new Set([
  'codex-home','ipc-path','codex-bin'
]);
function fields(){return [...$('settings').querySelectorAll('input,textarea,select')].filter(node=>gatewayFieldIds.has(node.id));}
function fieldValue(node){return node.type==='checkbox'?node.checked:node.value;}
function fieldValues(){return Object.fromEntries(fields().map(node=>[node.id,fieldValue(node)]));}
function fieldName(node){
  const label=node?.closest('label')?.querySelector?.('span');
  return label?.textContent.trim()||node?.id||'';
}
let changedFields=[];
function renderChangedFields(changes){
  const previous=changedFields;
  changedFields=changes;
  for(const {node} of previous)if(node&&!changes.some(entry=>entry.node===node))delete node.dataset.unsaved;
  for(const entry of changes){
    if(entry.node)entry.node.dataset.unsaved='true';
    entry.caption=t(titles[entry.panel])+' › '+entry.label;
  }
  // Keep keyboard focus in the list across status refreshes and continued typing.
  if(previous.length===changes.length&&changes.every((entry,index)=>entry.caption===previous[index].caption))return;
  const buttons=changes.map((entry,index)=>{
    const button=document.createElement('button');button.type='button';
    button.textContent=entry.caption;
    button.onclick=()=>{$('dirty-details').open=false;revealField(changedFields[index].node);};
    return button;
  });
  $('dirty-fields').replaceChildren(...buttons);
  if(!buttons.length)$('dirty-details').open=false;
}
function updateDirty(){
  const changes=[];
  for(const node of fields()){
    if(fieldValue(node)===savedFields[node.id])continue;
    changes.push({panel:moduleName(node.closest('[data-panel]').dataset.panel),node,label:fieldName(node)});
  }
  const changed=new Set(changes.map(entry=>entry.panel));
  dirty=changes.length>0;
  renderChangedFields(changes);
  for(const button of document.querySelectorAll('[data-tab]')){
    const unsaved=changed.has(button.dataset.tab);
    button.dataset.dirty=String(unsaved);
    button.setAttribute('aria-label',t(titles[button.dataset.tab])+(unsaved?t('，有未保存的修改'):''));
  }
  $('save').disabled=saving||busyActions.size>0;
  $('dirty-dot').hidden=!dirty;
  $('dirty-label').textContent=dirty?t('有未保存的修改')+' ('+changes.length+')':t('配置已保存');
  renderSaveBar();
  devicePage?.sync();
  refreshConnectionControls();
  renderCredentialMigration();
  $('choose-data').disabled=!gatewayActionsAvailable||saving||cloudflaredBusy||credentialMigrationBusy;
}
function renderSaveBar(){
  const bar=$('save-bar'),hidden=!dirty||activeTab==='network';
  if(bar.hidden!==hidden)bar.hidden=hidden;
}
let toastTimer;
function dismissToast(){clearTimeout(toastTimer);$('toast').hidden=true;}
function feedback(text,error=false){
  lastFeedback=[text,error];text=t(text.replace(/^Error invoking remote method '[^']+': (?:Error: )?/,''));
  if(activeTab==='overview')text=text.replace(/\s*·\s*/g,' ');
  clearTimeout(toastTimer);$('toast').hidden=false;$('toast').classList.toggle('is-error',error);
  $('toast-message').textContent=text;$('toast-message').setAttribute('role',error?'alert':'status');
  $('toast-close').setAttribute('aria-label',t('关闭通知'));
  $('toast-progress').getAnimations().forEach(animation=>animation.cancel());
  $('toast-progress').animate([{transform:'scaleX(1)'},{transform:'scaleX(0)'}],{duration:5000,fill:'forwards'});
  toastTimer=setTimeout(dismissToast,5000);
}
$('toast-close').onclick=dismissToast;
function revealField(node,message){
  if(!node)return;
  const panel=node.closest('[data-panel]');if(panel)tab(panel.dataset.panel);
  const client=node.closest('[data-client-config]')?.dataset.clientConfig;
  if(client){
    window.GatewayLayout?.selectClient(client);
    window.GatewayLayout?.settings?.show(node.closest('[data-client-pane]')?.dataset.clientPane);
  }
  for(let parent=node.parentElement;parent;parent=parent.parentElement)if(parent.tagName==='DETAILS')parent.open=true;
  const dialog=node.closest('dialog');if(dialog&&!dialog.open)dialog.showModal();
  node.scrollIntoView({block:'center',behavior:'instant'});node.focus({preventScroll:true});
}
function focusField(node,message){
  if(!node)return;
  revealField(node,message);
  document.querySelectorAll('[aria-invalid="true"]').forEach(item=>item.removeAttribute('aria-invalid'));
  node.setAttribute('aria-invalid','true');
  node.addEventListener('input',()=>node.removeAttribute('aria-invalid'),{once:true});
}
function unwrapValidation(value){if(value?.validationError)throw Object.assign(Error(value.validationError.message),{validation:value.validationError});return value;}
function showError(error,report){
  const location=error.validation;
  if(location?.connectionId&&editedConnection?.id!==location.connectionId&&!$('connection-'+location.connectionId+'-'+location.field)){
    const row=snapshot?.preferences.connections.find(item=>item.id===location.connectionId);
    if(row)openConnectionEditor(row);
  }
  if(location)focusField($(location.connectionId?'connection-'+location.connectionId+'-'+location.field:location.field),error.message);
  if(!report?.(error.message,true))feedback(error.message,true);
}

function moduleName(name){return ({account:'accounts','desktop-sessions':'accounts',harness:'accounts',updates:'advanced',logs:'advanced'})[name]||name;}
let cloudPanelScript,cloudPairingPending=false;
function refreshCloudStatus(){
  if(!window.CloudPanel||!snapshot)return;
  const pairing=cloudPairingPending&&!document.hidden;
  if(pairing)cloudPairingPending=false;
  void window.CloudPanel.refreshStatus(snapshot,pairing);
}
function openCloudPanel(){
  if(window.CloudPanel||cloudPanelScript||!api.cloudStatus||document.hidden)return;
  const script=document.createElement('script');
  cloudPanelScript=script;
  const failed=()=>{
    cloudPanelScript=null;
    script.remove();
    if(activeTab==='network')feedback('云服务界面加载失败，请重新打开「网络访问」。',true);
  };
  script.src='features/connections/cloud.js';
  script.onerror=failed;
  script.onload=()=>{
    if(!window.CloudPanel){failed();return;}
    refreshCloudStatus();
  };
  document.head.append(script);
}
function tab(name,deviceId){const requested=name,previous=activeTab;name=moduleName(name);
  if(name!==previous)closeNetworkPairing();
  activeTab=name;
  document.body.dataset.activeTab=name;
  if(name==='advanced')maintenanceView=requested;
  if(previous==='notifications'&&name!==previous)noticePage.leave();
  if(name!=='accounts'&&typeof claudeCliAccessPanel!=='undefined')claudeCliAccessPanel?.clear();
  document.querySelectorAll('[data-panel]').forEach(node=>node.hidden=name==='advanced'?node.dataset.panel!==requested:moduleName(node.dataset.panel)!==name);
  desktopConnections?.syncPolling();
  if(name==='network')void window.CloudPanel?.refreshDirectory();
  if(name==='accounts'){
    if(!desktopConnections?.clients)desktopConnections?.loadClients();
    else {desktopConnections.refresh();desktopConnections.refreshClients();}
    if(!$('harness-panel').classList.contains('client-config-hidden'))harnessPanel?.refresh();
    if(activeClientConfig==='claude'&&previous!=='accounts'&&!$('cli-access-claude-content').hidden)claudeCliAccessPanel?.refresh();
    if(typeof wslAccountScopes!=='undefined')for(const scope of wslAccountScopes)scope.loadVisible();
  }
  if(name==='accounts'&&!$('accounts-content').hidden&&!$('accounts-content').closest('[data-client-config]')?.classList.contains('client-config-hidden'))accountsPanel?.refresh();else accountsPanel?.resume();
  document.querySelectorAll('[data-tab]').forEach(node=>{
    const current=node.dataset.tab===name;
    node.classList.toggle('active',current);
    if(current)node.setAttribute('aria-current','page');else node.removeAttribute('aria-current');
  });
  window.GatewayLayout?.tab(name);
  if(previous==='devices'&&name!=='devices')devicePage?.leave();
  pageHeader(t(titles[name]));
  $('maintenance-tabs').hidden=name!=='advanced';
  $('refresh-logs').hidden=requested!=='logs';
  if(name==='advanced')for(const button of document.querySelectorAll('#maintenance-tabs [data-jump]')){
    const selected=button.dataset.jump===requested;
    button.setAttribute('aria-pressed',String(selected));
    if(selected&&previous!=='advanced'&&requested!==name)button.focus({preventScroll:true});
  }
  if(snapshot){
    if(previous==='overview'||previous==='network')renderSaveBar();
    else updateDirty();
    if(name==='advanced')updates.render();
    else updates.banner(snapshot.update);
  }
  if(name==='devices')devicePage?.enter(deviceId);
  if(name==='advanced'){
    if(requested==='logs')void maintenance.logs();
    if(requested==='advanced'&&snapshot)void maintenance.transfer();
    window.scrollTo?.(0,0);
  }
  if(name==='accounts'&&quotaContinuationAvailable)quotaContinuationToggle?.refresh();
  if(name==='overview')desktopOverview.refreshClients();
  desktopOverview.widgets.syncVisibility();
  if(snapshot&&name==='notifications')renderNotificationStatus(snapshot);
  if(snapshot&&name==='network')renderTransferEntries(snapshot);
  refreshSnapshotDetails();
  if(['desktop-sessions','harness'].includes(requested))document.querySelectorAll('[data-panel="'+requested+'"] > details').forEach(node=>node.open=true);
}
document.querySelectorAll('[data-tab]').forEach(button=>button.onclick=()=>tab(button.dataset.tab));
document.querySelectorAll('[data-jump]').forEach(button=>button.onclick=()=>tab(button.dataset.jump));
$('settings').oninput=$('settings').onchange=()=>{if(snapshot)updateDirty();};
function renderNetworkAdaptation(value=networkAdaptationState){
  if(value!==undefined)networkAdaptationState=value;
  const box=$('network-adaptation-enabled'),known=typeof networkAdaptationState?.enabled==='boolean';
  box.checked=networkAdaptationState?.enabled===true;
  box.disabled=networkAdaptationBusy||!snapshot||!known||typeof api.networkAdaptation!=='function';
  box.setAttribute('aria-busy',String(networkAdaptationBusy));
  const status=$('network-adaptation-state');
  status.textContent=t(networkAdaptationBusy?'正在保存…':networkAdaptationError||(!known?'请更新网关以使用网络变化自动恢复。':''));
  status.hidden=!status.textContent;
}
$('network-adaptation-enabled').onchange=async event=>{
  event?.stopPropagation();
  if(networkAdaptationBusy)return;
  const enabled=$('network-adaptation-enabled').checked;
  networkAdaptationBusy=true;networkAdaptationRevision++;networkAdaptationError='';renderNetworkAdaptation();
  try{networkAdaptationState=unwrapValidation(await api.networkAdaptation({action:'set',enabled}));}
  catch(error){
    // A timeout may follow a successful save. Read the result; never replay it.
    try{networkAdaptationState=await api.networkAdaptation({action:'status'});}
    catch{networkAdaptationState=undefined;networkAdaptationError='网络恢复设置尚未确认，请刷新状态后重试。';}
    if(networkAdaptationState?.enabled!==enabled)feedback(error.message,true);
  }finally{
    networkAdaptationBusy=false;networkAdaptationRevision++;
    if(snapshot)snapshot.networkAdaptation=networkAdaptationState;
    renderNetworkAdaptation();
  }
};
function input(id,value){$(id).value=value??'';}
function renderGatewayActions(){
  if(startingFor&&snapshot&&(startingFor.dataDir!==snapshot.dataDir||startingFor.port!==snapshot.preferences.port)){
    startingFor=null;startingUntil=0;clearTimeout(startingTimer);
  }
  const running=!!snapshot?.runtime.running,starting=!running&&(startPending||Date.now()<startingUntil);
  const blocked=networkApplying||saving||cloudflaredBusy||stopPending;
  $('start').disabled=!gatewayActionsAvailable||blocked||!snapshot||running||starting;
  $('start').setAttribute('aria-busy',String(starting));
  $('stop').disabled=!gatewayActionsAvailable||saving||networkApplying||!running||startPending||stopPending;
  $('stop').setAttribute('aria-busy',String(stopPending));
  $('overview-workbench').disabled=!gatewayActionsAvailable||!running||!snapshot.urls?.length;
  if(!snapshot)return;
  if(gatewayStartFailure&&(running||gatewayStartFailure.dataDir!==snapshot.dataDir||gatewayStartFailure.port!==snapshot.preferences.port)){
    gatewayStartFailure=null;
  }
  const portFailure=snapshot.runtime.portOccupied?{portOccupied:true,message:'端口已被占用，请更换监听端口后重试'}:null;
  const failure=running||starting?null:(gatewayStartFailure?.portOccupied?gatewayStartFailure:portFailure||gatewayStartFailure)
    ||(startingUntil?{message:'网关启动超时，请查看运行日志。'}:null);
  desktopOverview.render(snapshot,{starting,stopping:stopPending,failure,blocked});
  if(!gatewayActionsAvailable){$('hero-port-chip').disabled=true;$('hero-fix-port').hidden=true;}
}
function renderNotificationStatus(value){
  const running=value.runtime.running;
  const notificationsEnabled=value.notifications.enabled||value.notifications.barkEnabled||value.notifications.pushplusEnabled||value.notifications.webhookEndpoints?.some(row=>row.webhookEnabled)||value.notifications.webhookEnabled;
  const addressReady=value.notifications.addressEnabled&&notificationsEnabled;
  const addressHint=!value.notifications.addressEnabled?t('入口通知未开启，网关启动或地址变化时不会自动通知你。'):!notificationsEnabled?t('请启用至少一个通知通道，并发送测试通知。'):t('入口通知已开启，每次启动网关都会发送地址，入口变化后补发更新。请先确认手机能收到测试通知。');
  const addressRecords=Object.values(value.addressNotificationStatus?.deliveries||{});
  const addressFailed=addressRecords.some(record=>record.error);
  const securityFailed=Object.values(value.securityNotificationStatus||{}).some(row=>Object.values(row).some(delivery=>delivery?.error));
  $('security-notification-state').textContent=securityFailed?t('封禁通知发送失败，将自动重试。'):'';
  $('address-notification-state').textContent=addressHint+(addressReady&&addressFailed?' '+t('部分入口通知发送失败，将自动重试。'):'');
  $('notice-address-error').textContent=addressReady&&addressFailed?t('部分入口通知发送失败，将自动重试。'):'';
  noticePage.render(value);
  for(const [channel,id] of [['ntfy','notification-detail'],['bark','bark-detail'],['pushplus','pushplus-detail'],['webhook','webhook-detail']]){
    const key=channel==='webhook'&&webhookSelectedId!=='legacy'?'webhook:'+webhookSelectedId:channel;
    $(id).textContent=noticePage.detail(value.notificationStatus,key).map(part=>part.text).join(' · ');
  }
  $('notification-readiness').textContent=!notificationsEnabled?t('尚未开启手机通知：填写并保存后，先发送测试通知。'):!running?t('网关尚未启动：可以先测试通知接收，聊天提醒需要启动网关。'):!value.runtime.supportsNotifications?t('当前网关版本不支持聊天提醒。请用上方的网关状态条停止并重新启动网关，再刷新手机网页。'):t('网关已就绪。可在手机的聊天菜单中打开“聊天通知设置”。');
}
function refreshSnapshotDetails(){
  if(!snapshot)return;
  if(cloudPairingPending||activeTab==='network'||activeTab==='overview')openCloudPanel();
  refreshCloudStatus();
  if(activeTab==='notifications'&&$('notice-watches').open)void watchPanel.refresh(snapshot);
}
function render(value){
  if(snapshot&&(snapshot.runtime.instanceId!==value.runtime.instanceId||snapshot.dataDir!==value.dataDir)){resetPairing();connectionSetupState.clear();}
  if(snapshot&&snapshot.dataDir!==value.dataDir){
    // Invalidate pending reads before a different local account store becomes current.
    if(activeClientConfig)window.GatewayLayout?.selectClient(null);
    accountsPanel?.clear();
    for(const panel of Object.values(desktopConnections?.accountPanels||{})){
      panel.generation++;panel.modelsRevision++;panel.checkedAt=0;
      panel.value=null;panel.loading=panel.busy=panel.modelsLoading=panel.modelsOpen=false;
      panel.models=null;panel.error='';panel.syncLocalCliIds?.clear();
      panel.closeEditor();panel.render();
    }
  }
  if(snapshot&&snapshot.dataDir!==value.dataDir){hideWebhookUrl();webhookSavedFields=null;webhookCreating=false;webhookSelectedId='legacy';resetSecretFields();harnessPanel?.clear();if(activeTab==='accounts'&&!$('harness-panel').classList.contains('client-config-hidden'))harnessPanel?.refresh();noticePage.reset();watchPanel.clear();$('notice-watches').open=false;devicePage?.reset();maintenance.reset();dirty=false;}
  const appearanceChanged=snapshot?.dataDir!==value.dataDir,accountScopeChanged=snapshot&&accountSummaryScope(snapshot)!==accountSummaryScope(value);
  snapshot=value;
  if(accountScopeChanged){
    desktopConnections?.resetHomeWallets?.();
    if(desktopConnections)desktopConnections.deepseekHomeEdited=false;
    if(activeTab==='accounts'&&!$('clients-page').classList.contains('configuration-open'))void desktopConnections?.readVisibleClients?.(true);
  }
  if(appearanceChanged)void updateAppearance();const running=value.runtime.running;
  if(appearanceChanged)credentialMigrationError='';
  renderCredentialMigration();
  if(!networkAdaptationBusy){if(typeof value.networkAdaptation?.enabled==='boolean')networkAdaptationError='';renderNetworkAdaptation(value.networkAdaptation??null);}
  if(running||value.runtime.portOccupied){startingUntil=0;clearTimeout(startingTimer);}

  renderNotificationStatus(value);
  maintenance.render();
  if(appearanceChanged&&activeTab==='advanced'){
    if(maintenanceView==='logs')void maintenance.logs();
    if(maintenanceView==='advanced')void maintenance.transfer();
  }
  if(!running||networkPairing?.transfer&&!value.preferences.lan)closeNetworkPairing();
  prunePairing(value.urls);
  if(activeTab==='network')renderTransferEntries(value);
  if(!dirty){
    const p=value.preferences;
    for(const [id,key] of [['codex-home','codexHome'],['ipc-path','ipcPath'],['codex-bin','codexBin']])input(id,p[key]);
    savedFields=fieldValues();
  }
  noticePage.sync(value.notifications);
  $('ntfy-token').placeholder=value.notifications.hasToken?t('已保存；留空保留，服务地址变化时清除'):t('如服务需要认证，在这里填写');
  $('bark-key').placeholder=value.notifications.hasBarkKey?t('已保存；留空保留，服务地址变化时清除'):t('填写 Bark App 中的 Device Key');
  $('pushplus-token').placeholder=value.notifications.hasPushplusToken?t('已保存，留空保留'):t('填写 PushPlus Token');
  if(!webhookCreating){if(!webhookRows().some(row=>row.webhookId===webhookSelectedId)&&(!webhookSavedFields||!webhookDirty()))webhookSelectedId=webhookRows()[0]?.webhookId||'legacy';const row=webhookRow();if(!webhookSavedFields||(JSON.stringify(row)!==webhookRenderedRowSignature&&!webhookDirty()))renderWebhookEditor(row);}
  renderWebhookCopy(webhookCreating?{}:webhookRow());
  syncWebhookDelete();
  syncNetwork(value);
  updateDirty();
  for(const id of ['codex-home','ipc-path','codex-bin'])$(id).disabled=running;
  document.querySelectorAll('[data-pick]').forEach(button=>button.disabled=running&&button.dataset.pick!=='cloudflared');
  renderCloudflared();
  updates.render();
  refreshSnapshotDetails();
  if(activeTab==='devices'&&accountScopeChanged)void devicePage?.refresh();
}
let renderedSnapshot='',renderedValue,renderedDirty=false,snapshotEvent=0,refreshAfterSave=false;
function snapshotSettingsSignature({notificationStatus,addressNotificationStatus,securityNotificationStatus,networkStatus,
  urls,notificationUrls,externalStatus,quickTunnel,...settings}){
  return JSON.stringify(settings);
}
function applySnapshot(value){
  // Only a fresh snapshot can retire a recovery. A read failure leaves the pre-restart snapshot visible.
  if(value.runtime.running||!canRetryPassword(value))passwordRetry=null;
  const signature=snapshotSettingsSignature(value);
  if(signature===renderedSnapshot&&renderedDirty===dirty&&!startingUntil){
    // Network saves can render their result directly while an older event is on its way.
    if(snapshot!==renderedValue&&snapshotSettingsSignature(snapshot)!==signature)return;
    renderedValue=snapshot;
    const {notificationStatus,addressNotificationStatus,securityNotificationStatus,networkStatus,
      urls,notificationUrls,externalStatus,quickTunnel}=value;
    const addressesChanged=JSON.stringify(urls)!==JSON.stringify(snapshot.urls);
    const notificationUrlsChanged=JSON.stringify(notificationUrls)!==JSON.stringify(snapshot.notificationUrls);
    const externalStatusChanged=JSON.stringify(externalStatus)!==JSON.stringify(snapshot.externalStatus);
    const tunnelChanged=JSON.stringify(quickTunnel)!==JSON.stringify(snapshot.quickTunnel);
    Object.assign(snapshot,{notificationStatus,addressNotificationStatus,securityNotificationStatus,
      networkStatus,urls,notificationUrls,externalStatus,quickTunnel});
    if(activeTab==='notifications')renderNotificationStatus(snapshot);
    if(addressesChanged){
      prunePairing(urls);
      if(activeTab==='network')renderTransferEntries(snapshot);
      $('overview-workbench').disabled=!snapshot.runtime.running||!urls.length;
    }
    if(addressesChanged||notificationUrlsChanged)desktopOverview.renderAddressStatus(snapshot);
    if(addressesChanged||tunnelChanged)renderNetworkAddresses(snapshot);
    if(externalStatusChanged){
      renderConnectionStatus(snapshot);
      for(const dialog of document.querySelectorAll('.tailscale-editor'))dialog.refreshControls();
    }
    if(tunnelChanged)renderQuickTunnelStatus();
    refreshSnapshotDetails();
  }else{
    render(value);renderedSnapshot=signature;renderedValue=value;renderedDirty=dirty;
  }
}
function refresh(force=false){
  if(saving||networkApplying){refreshAfterSave=true;return Promise.resolve();}
  if(loading)return loading;
  if(document.hidden&&force!==true)return Promise.resolve();
  const event=snapshotEvent,networkRevision=networkAdaptationRevision;
  loading=api.snapshot().then(value=>{
    if(event!==snapshotEvent||networkApplying)return;
    if(networkRevision!==networkAdaptationRevision)value.networkAdaptation=networkAdaptationState;
    applySnapshot(value);
  }).catch(error=>{if(event===snapshotEvent)feedback(error.message,true);}).finally(()=>{loading=null;});
  return loading;
}
function collect(){return {preferences:{codexHome:$('codex-home').value.trim(),ipcPath:$('ipc-path').value.trim(),codexBin:$('codex-bin').value.trim()}};}
$('settings').onsubmit=async event=>{
  event.preventDefault();if(!snapshot||activeTab==='network'||networkApplying||saving||busyActions.size||startPending||stopPending)return;const invalid=[...$('settings').querySelectorAll('input,textarea,select')].find(node=>gatewayFieldIds.has(node.id)&&!node.disabled&&!node.validity.valid);if(invalid){focusField(invalid,invalid.validationMessage);feedback(invalid.validationMessage,true);return;}saving=true;$('save').disabled=true;const submitted=fieldValues();
  snapshotEvent++;
  try{
    const directory=snapshot.dataDir;
    const value=await confirmRestart(payload=>api.save(payload,directory),collect());
    if(value===false)return;
    if(snapshot.dataDir!==directory)return;
    savedFields={...submitted};
    updateDirty();applySnapshot(value);
    feedback(dirty?t('已保存提交的配置，仍有新修改待保存。'):t('配置已保存，登录设置在下次启动生效。'));
  }catch(e){saving=false;refreshAfterSave=true;showError(e);}finally{
    saving=false;updateDirty();renderGatewayActions();
    if(refreshAfterSave){refreshAfterSave=false;void Promise.resolve(loading).then(()=>refresh());}
  }
};
async function confirmRestart(request, payload) {
  let result = unwrapValidation(await request(payload));
  while (result.confirmation) {
    if (!window.confirm(t('重启网关将中断以下任务。现在重启吗？') + '\n' + result.impact.map(t).join('、')))
      return false;
    result = unwrapValidation(await request({...payload, confirmation: result.confirmation}));
  }
  return result;
}
// The password dialog owns this write. Never submit or rebase the shared settings form.
async function changePassword({dataDir, passwordRevision, running, instanceId}, password, revokeBoundDevices) {
  if (
    snapshot.dataDir !== dataDir ||
    snapshot.passwordRevision !== passwordRevision ||
    running !== snapshot.runtime.running ||
    instanceId !== snapshot.runtime.instanceId ||
    snapshot.runtime.portOccupied
  )
    return t('网关状态已变化，请关闭后重新打开。');
  const payload = {dataDir, passwordRevision, instanceId: running ? instanceId : null, password, revokeBoundDevices};
  if (
    saving ||
    networkApplying ||
    busyActions.size ||
    startPending ||
    stopPending ||
    Date.now() < startingUntil ||
    (running && !instanceId)
  )
    return t('网关状态正在变化，请稍后重试');
  const port = snapshot.preferences.port;
  saving = true;
  snapshotEvent++;
  updateDirty();
  renderGatewayActions();
  let result;
  try {
    result = await confirmRestart(api.changePassword, payload);
    if (result === false) return false;
    if (!result.saved) return t('本机操作超时，请刷新状态确认结果');
  } catch (error) {
    return t(error.message.replace(/^Error invoking remote method '[^']+': (?:Error: )?/, ''));
  } finally {
    // Discard stale polls and read back only the persisted state. Dirty fields remain untouched.
    await loading;
    saving = false;
    refreshAfterSave = false;
    updateDirty();
    await refresh(true);
    renderGatewayActions();
  }
  if (snapshot.dataDir !== payload.dataDir) return;
  const warning = result.cleanupError ? ' ' + t(result.cleanupError) : '';
  if (result.restartError) {
    passwordRetry = {dataDir: payload.dataDir, port, passwordRevision: result.passwordRevision};
    gatewayStartFailure = {dataDir: payload.dataDir, port, message: result.restartError};
    devicePage?.home();
    tab('devices');
    renderGatewayActions();
    feedback(t('密码已保存，网关启动失败。请点击「启动」重试。') + ' ' + t(result.restartError) + warning, true);
  } else {
    if (activeTab === 'devices' && !payload.instanceId) void devicePage?.refresh();
    feedback(
      t(payload.instanceId ? '密码已保存，网关已重启。' : '密码已保存，网关仍处于停止状态。') + warning,
      !!warning,
    );
  }
}
function canRetryPassword(value) {
  return (
    passwordRetry?.passwordRevision &&
    passwordRetry.dataDir === value.dataDir &&
    passwordRetry.port === value.preferences.port &&
    passwordRetry.passwordRevision === value.passwordRevision &&
    !value.runtime.running && !value.runtime.portOccupied
  );
}

async function startGateway(){
  if(!gatewayActionsAvailable||!snapshot||networkApplying||saving||cloudflaredBusy||startPending||stopPending||snapshot.runtime.running||Date.now()<startingUntil)return;
  const dataDir=snapshot.dataDir,port=snapshot.preferences.port;
  const retry=canRetryPassword(snapshot)?passwordRetry:null;
  if(dirty&&!retry){feedback(t('请先保存配置，再启动网关。'),true);return;}
  gatewayStartFailure=null;
  startPending=true;
  renderGatewayActions();
  try{
    if(snapshot.preferences.tunnel){
      try{await api.checkCloudflared(snapshot.preferences.cloudflared);}
      catch(error){if(activeTab!=='overview')openCloudflareSetup();throw error;}
    }
    const result=unwrapValidation(await (retry?api.retryPasswordStart(retry):api.start()));
    if(retry){passwordRetry=null;feedback(t('网关已启动，正在运行。'));}
    startingFor={dataDir,port};
    startingUntil=result.started?Date.now()+70000:0;
    if(startingUntil)startingTimer=setTimeout(()=>refresh(true),70000);
    await refresh();
  }catch(error){
    startingUntil=0;
    clearTimeout(startingTimer);
    const message=error.message.replace(/^Error invoking remote method '[^']+': (?:Error: )?/,'');
    gatewayStartFailure={dataDir,port,message,portOccupied:error.validation?.field==='port'};
    await refresh(true);
  }finally{
    startPending=false;
    renderGatewayActions();
  }
}
async function stopGateway(){if(!gatewayActionsAvailable||saving||networkApplying||startPending||stopPending||!snapshot?.runtime.running)return;stopPending=true;renderGatewayActions();try{await api.stop();startingUntil=0;await refresh();}catch(e){feedback(e.message,true);}finally{stopPending=false;renderGatewayActions();}}
$('start').onclick=startGateway;
$('stop').onclick=stopGateway;
$('overview-workbench').onclick=()=>{
  if(!gatewayActionsAvailable||!snapshot?.runtime.running)return;
  const urls=snapshot.urls?.filter(url=>!snapshot.lanUrls?.includes(url));
  const url=urls?.find(url=>url.startsWith('https:'))||urls?.[0];
  if(!url&&snapshot.lanUrls?.length)return openNetworkPairing(snapshot.lanUrls[0]);
  if(url)api.open(url).catch(error=>feedback(error.message,true));
};
for(const [id,channel] of [['test-notification','ntfy'],['test-bark','bark'],['test-pushplus','pushplus'],['test-address','address']]){
  $(id).onclick=()=>noticePage.test(channel);
}
$('webhook-add').onclick=()=>{if(webhookSaving)return;if(webhookDirty()){feedback(t('请先保存或取消当前修改。'),true);return;}webhookCreating=true;webhookSelectedId='';renderWebhookEditor({webhookEnabled:true,webhookProvider:'auto',webhookBodyTemplate:webhookTemplates.generic,webhookTemplates});syncWebhookDelete();noticePage.open('webhook',true);$('webhook-name').focus();};
$('webhook-save').onclick=async()=>{
  if(webhookSaving)return;
  let headers;try{headers=webhookHeaders();}catch(error){showError(error,noticePage.message);return;}
  webhookSaving=true;
  const submitted=webhookFields(),url=$('webhook-url').value,rawHeaders=$('webhook-headers').value,secret=$('webhook-sign-secret').value,directory=snapshot?.dataDir;
  try{
    const body={action:'upsert',...(webhookCreating?{}:{webhookId:webhookSelectedId}),...submitted,webhookUrl:webhookUrlDraft(),webhookHeaders:headers,webhookSignSecret:secret};
    const result=unwrapValidation(await api.webhookEndpoint(body,directory));
    if(snapshot?.dataDir!==directory)return;
    const edited=JSON.stringify(webhookFields())!==JSON.stringify(submitted)||$('webhook-url').value!==url||$('webhook-headers').value!==rawHeaders||$('webhook-sign-secret').value!==secret;
    webhookSelectedId=result.selectedWebhookId||webhookSelectedId;webhookCreating=false;
    noticePage.webhookChanged(webhookSelectedId);
    if(edited){
      for(const [id,value] of [['webhook-url',url],['webhook-headers',rawHeaders],['webhook-sign-secret',secret]])if($(id).value===value)$(id).value='';
      for(const [id,key] of [['clear-webhook-url','clearWebhookUrl'],['clear-webhook-headers','clearWebhookHeaders'],['clear-webhook-sign-secret','clearWebhookSignSecret']])if($(id).checked===submitted[key])$(id).checked=false;
      webhookSavedFields={...submitted,clearWebhookUrl:false,clearWebhookHeaders:false,clearWebhookSignSecret:false};
      webhookRenderedRowSignature=JSON.stringify(result.webhookEndpoints?.find(row=>row.webhookId===webhookSelectedId)||{});
    }else webhookSavedFields=null;
    render({...snapshot,notifications:{...snapshot.notifications,...result}});
    if(!edited)noticePage.close();
    if(edited)noticePage.message('已保存提交的配置，仍有新修改待保存。');
    else feedback(t('Webhook 配置已保存'));
  }catch(error){if(snapshot.dataDir===directory)showError(error,noticePage.message);}finally{webhookSaving=false;}
};
$('test-webhook').onclick=()=>noticePage.test('webhook',webhookSelectedId);
$('webhook-delete').onclick=async()=>{
  if(webhookSaving||!window.confirm(t('确定删除此 Webhook 配置？')))return;
  const directory=snapshot.dataDir;
  webhookSaving=true;
  try{
    const result=unwrapValidation(await api.webhookEndpoint({action:'delete',webhookId:webhookSelectedId},directory));
    if(snapshot.dataDir!==directory)return;
    noticePage.webhookChanged(webhookSelectedId);
    webhookSelectedId=result.selectedWebhookId||'legacy';webhookCreating=false;webhookSavedFields=null;
    noticePage.close();
    render({...snapshot,notifications:{...snapshot.notifications,...result}});
    feedback(t('Webhook 配置已删除'));
  }catch(error){if(snapshot.dataDir===directory)showError(error,noticePage.message);}finally{webhookSaving=false;}
};
$('webhook-provider').addEventListener('change',()=>{$('webhook-provider-hint').textContent=webhookProviderHint(webhookRow());switchWebhookTemplate();});
$('webhook-use-template').onclick=()=>{input('webhook-body-template',selectedWebhookTemplate());};
$('webhook-url-eye').onclick=toggleWebhookUrl;
$('webhook-url').addEventListener('input',()=>{if(revealedWebhookUrl&&$('webhook-url').value!==revealedWebhookUrl)revealedWebhookUrl='';webhookRevealRequest++;});
$('ntfy-help').onclick=()=>api.open('ntfy-help').catch(e=>feedback(e.message,true));
$('bark-help').onclick=()=>api.open('bark-help').catch(e=>feedback(e.message,true));
for(const id of ['project-home'])$(id).onclick=()=>api.open(id).catch(e=>feedback(e.message,true));
for(const id of ['pushplus-home','pushplus-verify','pushplus-limits'])$(id).onclick=()=>api.open(id).catch(e=>feedback(e.message,true));
$('generate-topic').onclick=()=>{input('ntfy-topic','codex-'+crypto.randomUUID().replaceAll('-',''));};
$('migrate-all-credentials').onclick=migrateAllCredentials;
for(const button of document.querySelectorAll('[data-pick]'))button.onclick=async()=>{try{const selected=await api.choose(button.dataset.kind);if(selected){input(button.dataset.pick,selected);updateDirty();}}catch(e){feedback(e.message,true);}};
function quickTunnelMessage(){
  if(snapshot?.quickTunnel?.message&&snapshot.runtime.running){
    const {state,message,retryAt}=snapshot.quickTunnel;
    if(state==='retrying'&&Number.isFinite(retryAt)&&retryAt*1000>Date.now()){
      const time=new Date(retryAt*1000).toLocaleTimeString(BridgeI18n.locale(),{hour12:false});
      return t('Cloudflare 暂时限制新建网址，将于 {time} 自动重试。').replace('{time}',time);
    }
    return t(message);
  }
  return snapshot?.cloudflared?.available?t('程序已找到；保存配置并启动网关后建立临时 HTTPS。'):t('未找到 cloudflared，请先完成安装与配置。');
}
function renderQuickTunnelStatus(){
  document.querySelectorAll('[data-quick-status]').forEach(node=>node.textContent=quickTunnelMessage());
}
function renderCloudflared(){
  const current=$('cloudflared').value.trim(),verified=cloudflaredResult?.path===current?cloudflaredResult:null;
  const available=current===snapshot?.cloudflared?.path&&snapshot?.cloudflared?.available;
  $('cloudflared-state').textContent=verified?verified.version:t(available?'组件已就绪':'未找到组件');
  const progress=cloudflaredProgress||snapshot?.cloudflaredInstall;
  $('cloudflared-progress').hidden=!progress?.message;
  $('cloudflared-progress').textContent=progress?.message?t(progress.message)+(progress.total?' '+Math.floor(100*progress.received/progress.total)+'%':''):'';
  $('install-cloudflared').disabled=cloudflaredBusy||!!snapshot?.runtime.running;
  $('check-cloudflared').disabled=cloudflaredBusy;
  $('choose-data').disabled=!gatewayActionsAvailable||saving||cloudflaredBusy||credentialMigrationBusy;
  renderQuickTunnelStatus();
  renderGatewayActions();
}
async function setupCloudflared(install){
  if(cloudflaredBusy)return;
  cloudflaredBusy=true;cloudflaredProgress={message:install?'正在获取 Cloudflare 官方版本…':'正在检测 cloudflared…'};renderCloudflared();
  try{
    // Only fill this field. Other unsaved settings, passwords and tokens remain in the form.
    cloudflaredProgress=null;
    const result=install?await api.installCloudflared():await api.checkCloudflared($('cloudflared').value.trim());
    cloudflaredResult=result;input('cloudflared',result.path);updateDirty();
    cloudflaredProgress={message:install?'已安装并验证 cloudflared，请保存配置后启动网关。':'cloudflared 检测通过。路径有变更时请保存配置。'};
    feedback(cloudflaredProgress.message);
  }catch(error){cloudflaredProgress={message:error.message};feedback(error.message,true);}
  finally{cloudflaredBusy=false;renderCloudflared();await refresh();}
}
$('install-cloudflared').onclick=()=>setupCloudflared(true);
$('check-cloudflared').onclick=()=>setupCloudflared(false);
$('cloudflare-help').onclick=()=>api.open('cloudflare-help').catch(error=>feedback(error.message,true));
function openCloudflareSetup(){
  tab('network');
  const setup=$('cloudflared-repair');
  $('network-advanced').open=setup.open=true;
  setup.querySelector('summary')?.focus();
  setup.scrollIntoView({block:'nearest'});
}
$('cloudflared').oninput=()=>{renderCloudflared();updateDirty();};
for(const id of ['ntfy-token','bark-key','pushplus-token'])secretControl($(id));
const offEvents=api.onEvents?.(event=>{
  if(event.directory)window.CloudPanel?.directoryChanged();
  if(event.zcodeDisconnected)desktopConnections?.zcodeOfficial?.disconnected(event.zcodeDisconnected);
  if(event.pairing){
    cloudPairingPending=true;
    if(!document.hidden){openCloudPanel();refreshCloudStatus();}
  }
  if(document.hidden)return;
  if(event.snapshot){snapshotEvent++;if(saving)refreshAfterSave=true;else if(!networkApplying)applySnapshot(event.snapshot);}
  if(event.clients){
    void desktopConnections?.readVisibleClients(true);
    desktopOverview.refreshClients();
  }
  if(event.accounts)desktopOverview.widgets.accountStatusChanged();
  if(event.update&&snapshot){snapshot.update=event.update;updates.render();}
  if(event.cloudflaredInstall&&snapshot){snapshot.cloudflaredInstall=event.cloudflaredInstall;renderCloudflared();}
});
window.addEventListener('pagehide',()=>offEvents?.(),{once:true});
api.language().then(applyLanguage).catch(error=>feedback(error.message,true)).then(()=>refresh(true)).then(()=>{if(snapshot?.preferences.autoStart&&!snapshot.updateManaged&&!snapshot.runtime.running&&!snapshot.runtime.portOccupied)$('start').click();});
function refreshVisibleGateway(){
  desktopOverview.widgets.syncVisibility();
  if(document.hidden)return;
  if(cloudPairingPending){openCloudPanel();refreshCloudStatus();}
  void refresh();
  desktopOverview.refreshClients();
}
document.addEventListener('visibilitychange',refreshVisibleGateway);
window.addEventListener('focus',refreshVisibleGateway);

const languageButtons=[...document.querySelectorAll('[data-set-language]')];
function syncLanguageButtons(){
  for(const button of languageButtons)button.setAttribute('aria-pressed',String(button.dataset.setLanguage===BridgeI18n.language()));
}
function syncNativeTitle(){if(typeof api.setTitle==='function')void api.setTitle(document.title).catch(()=>{});}
function applyLanguage(value){
  BridgeI18n.setLanguage(value==='en'?'en':'zh');BridgeI18n.apply();if(typeof accountsPanel!=="undefined")accountsPanel?.render();
  syncLanguageButtons();
  document.title=t('Codex 手机网关');
  syncNativeTitle();
  if(snapshot){const pending=dirty;dirty=true;render(snapshot);dirty=pending;renderConnections();if(editedConnection)renderConnectionEditor(editedConnection);else updateDirty();}
  if(lastFeedback)feedback(...lastFeedback);
  tab(activeTab==='advanced'?maintenanceView:activeTab);
  renderPairing();
}
for(const button of languageButtons)button.onclick=async()=>{
  if(button.dataset.setLanguage===BridgeI18n.language())return;
  for(const option of languageButtons)option.disabled=true;
  try{applyLanguage(await api.setLanguage(button.dataset.setLanguage==='en'?'en':'zh-CN'));}
  catch(error){feedback(error.message,true);}
  finally{for(const option of languageButtons)option.disabled=false;}
};
syncLanguageButtons();
BridgeI18n.apply();
syncNativeTitle();
bindNetworkSettings();
bindNetworkPairing();

function savedLogin({dataDir, passwordRevision, runtime, auth, credentialsAvailable}) {
  return {
    dataDir,
    passwordRevision,
    running: runtime.running,
    instanceId: runtime.instanceId,
    auth,
    credentialsAvailable,
  };
}
const devicePage =
  typeof DesktopDevices === 'undefined'
    ? null
    : DesktopDevices({
        $,
        t,
        feedback,
        availableOnHost: gatewayActionsAvailable,
        formatSize: updates.formatSize,
        request: (payload) => api.devices(payload, snapshot?.dataDir),
        setWriting(writing) {
          if (writing) busyActions.add('devices');
          else busyActions.delete('devices');
          $('save').disabled = saving || busyActions.size > 0;
        },
        navigate: pageHeader,
        login: {
          read: () => ({
            saved: gatewayActionsAvailable && snapshot && savedLogin(snapshot),
            saving,
            funnel: snapshot?.preferences.connections?.some(
              (c) => c.enabled && c.accessMode === 'tailscale' && c.tailscaleMode === 'funnel',
            ),
          }),
          async saveAuth(saved, changes) {
            if (!snapshot || snapshot.dataDir !== saved.dataDir) return t('网关资料目录已变化，请重新打开管理页。');
            busyActions.add('auth');
            $('save').disabled = true;
            try {
              const result = unwrapValidation(await api.authSettings(changes, saved.dataDir));
              if (snapshot?.dataDir === saved.dataDir) {
                snapshot.auth = result.auth;
                if (result.passwordRevision) snapshot.passwordRevision = result.passwordRevision;
                devicePage?.sync();
              }
              feedback(
                snapshot?.runtime.running ? '已保存，下次启动网关时生效。' : '已保存',
              );
            } catch (error) {
              return t(error.message);
            } finally {
              busyActions.delete('auth');
              $('save').disabled = saving || busyActions.size > 0;
            }
          },
          credentials: ({dataDir, passwordRevision}) => api.readCredentials({channel: 'login', dataDir, passwordRevision}),
          changePassword,
        },
      });

const claudeCliAccessPanel=typeof CliAccessPanel==='undefined'?null:new CliAccessPanel({root:$('cli-access-claude-content'),provider:'claude',archiveOnly:!gatewayActionsAvailable,read:()=>clientApi.cliAccess({action:'list'}),request:value=>clientApi.cliAccess(value)});
document.addEventListener('bridge-client-config',event=>{if(event.detail==='deepseek')harnessPanel?.refresh();claudeCliAccessPanel?.clear();if(event.detail==='claude'&&!$('cli-access-claude-content').hidden)claudeCliAccessPanel?.refresh();});
let codexAccountEntry='desktop';
document.addEventListener('bridge-client-config',event=>{const next=event.detail?.startsWith('codex:')?event.detail:'desktop';if(codexAccountEntry!==next){codexAccountEntry=next;accountsPanel?.clear();accountsPanel?.resetForm();}if(event.detail==='codex'||next!=='desktop')accountsPanel?.refresh();});
const accountsPanel=typeof AccountsPanel==='undefined'?null:new AccountsPanel({
  root:$('accounts-content'),desktop:true,configurationPlaceholder:codexPathExample,
  read:force=>clientApi.accounts({entry:codexAccountEntry,action:'list',resetForecast:accountsPanel?.visible()&&accountsPanel?.value?.resetDynamicEnabled?(force?'refresh':true):false}),
  request:value=>clientApi.accounts({...value,entry:codexAccountEntry}),
  onUpdate:()=>{if(activeClientConfig==='codex'&&window.GatewayLayout?.settings?.cliOnly)desktopConnections?.renderClientHeader?.();},
});
window.GatewayLayout?.settings?.mountCodex(accountsPanel,quotaContinuationSetting,desktopConnections);
window.GatewayLayout?.settings?.mountClaudeCli(claudeCliAccessPanel);

let wslAccountsLoading;
window.loadWslAccounts=()=>{
  if(api.platform!=='win32')return Promise.reject(Error(t('当前电脑不支持 WSL 应用')));
  if(!wslAccountsLoading)wslAccountsLoading=new Promise((resolve,reject)=>{
    const script=document.createElement('script');script.src='../web/features/accounts/wsl-accounts.js';
    script.onload=()=>resolve();script.onerror=()=>{script.remove();wslAccountsLoading=null;reject(Error(t('WSL 账号管理面板尚未加载，请重新打开网关窗口')));};document.head.append(script);
  });
  return wslAccountsLoading;
};

// WSL access has its own scope; local panels keep their existing data and callbacks.
const wslAccountScopes=[];
function createWslAccountScopes(){
for(const provider of ['codex','claude']){
  const localRoot=provider==='codex'?$('accounts-content'):desktopConnections?.accountPanels?.claude?.root;
  if(!localRoot||wslAccountScopes.some(scope=>scope.provider===provider))continue;
  const wrapper=document.createElement('div'),label=document.createElement('label'),select=document.createElement('select'),caption=document.createElement('span'),root=document.createElement('div');
  wrapper.className='client-runtime';caption.dataset.i18n='运行环境';caption.textContent=t('运行环境');label.append(caption,select);wrapper.append(label,root);localRoot.before(wrapper);
  const request=value=>clientApi.cliAccess({action:'wslAccounts',provider,entry:select.value,operation:value.action,...Object.fromEntries(Object.entries(value).filter(([key])=>key!=='action'))});
  const panel=new WslAccountsPanel({root,provider,desktop:true,read:entry=>clientApi.cliAccess({action:'wslAccounts',provider,entry,operation:'list'}),request});
  root.accountPanel=panel;
  const localPanel=provider==='codex'?accountsPanel:desktopConnections?.accountPanels?.claude;
  if(localPanel){const visible=localPanel.visible.bind(localPanel);localPanel.visible=()=>!localRoot.hidden&&visible();}
  const localCli=provider==='codex'?null:$('cli-access-claude-content');
  let selectedWsl=false,revision=0;
  const choose=()=>{
    const local=select.value==='local',returning=local&&selectedWsl;
    selectedWsl=!local;localRoot.hidden=!local;root.hidden=local;
    if(localCli)localCli.hidden=!local;
    if(local){
      panel.clear();
      if(returning){
        window.GatewayLayout?.settings?.setEnvironment(provider,null);
        desktopConnections?.renderClientHeader?.();
      }
      if(returning){localPanel?.refresh();if(localCli)claudeCliAccessPanel?.refresh();}
      return;
    }
    if(panel.entry===select.value)return;
    if(localCli)claudeCliAccessPanel?.clear();
    if(localPanel){
      if(localPanel.clear)localPanel.clear();
      else{localPanel.generation++;localPanel.modelsRevision++;localPanel.loading=false;localPanel.busy=false;localPanel.closeEditor?.();clearTimeout(localPanel.timer);}
    }
    panel.select(select.value);
    window.GatewayLayout?.settings?.setEnvironment(provider,panel);
    desktopConnections?.renderClientHeader?.();
  };
  const load=async()=>{const current=++revision;try{const value=await clientApi.cliAccess({action:'wslAccounts',provider,operation:'environments'});if(current!==revision)return;const previous=select.value||'local';select.replaceChildren(new Option(t('此电脑'),'local'),...(value.environments||[]).map(row=>new Option([row.label||row.distribution,row.user,row.configDir].filter(Boolean).join(' · '),row.id)));select.value=[...select.options].some(row=>row.value===previous)?previous:'local';label.hidden=!(value.environments||[]).length;choose();}catch(error){if(current===revision){label.hidden=true;select.replaceChildren(new Option(t('此电脑'),'local'));choose();}}};
  select.onchange=choose;select.append(new Option(t('此电脑'),'local'));root.hidden=true;label.hidden=true;
  wslAccountScopes.push({provider,panel,load,
    reset(){
      revision++;panel.clear();selectedWsl=false;
      select.value='local';label.hidden=root.hidden=true;localRoot.hidden=false;
      if(localCli)localCli.hidden=false;
    },
    loadVisible(){
      if(activeTab==='accounts'&&activeClientConfig===provider)return load();
    },
  });
}
}
if(api.platform==='win32')window.loadWslAccounts().then(()=>{createWslAccountScopes();if(activeTab==='accounts')for(const scope of wslAccountScopes)scope.loadVisible();}).catch(error=>feedback(error.message,true));
document.addEventListener('bridge-client-config',event=>{if(api.platform==='win32'&&typeof WslAccountsPanel!=='undefined')createWslAccountScopes();for(const scope of wslAccountScopes){scope.reset();scope.loadVisible();}});
