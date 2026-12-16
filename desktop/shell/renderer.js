'use strict';
const $=id=>document.getElementById(id),api=window.bridgeDesktop,t=BridgeI18n.t;
const quotaContinuationSetting=$('quota-continue-setting');
let activeClientConfig=null;
const quotaContinuationToggle=quotaContinuationSetting?new QuotaContinuationToggle({
  input:$('quota-continue-enabled'),error:$('quota-continue-error'),status:$('quota-continue-status'),
  tasks:$('quota-continue-tasks'),exclude:(threadId,excluded)=>api.accounts({action:'quotaContinuation',threadId,excluded}),
  read:()=>api.accounts({action:'quotaContinuation'}),write:enabled=>api.accounts({action:'quotaContinuation',enabled}),
  visible:()=>!document.hidden&&activeTab==='accounts'&&activeClientConfig==='codex'
}):null;
if(quotaContinuationToggle){
  const refreshQuota=()=>quotaContinuationToggle.refresh();
  window.addEventListener('focus',refreshQuota);
  document.addEventListener('visibilitychange',refreshQuota);
  document.addEventListener('bridge-client-config',event=>{
    activeClientConfig=event.detail;
    quotaContinuationSetting.hidden=activeClientConfig!=='codex';
    refreshQuota();
  });
  setInterval(refreshQuota,10000);
}
let appearanceRevision=0,appearanceTheme='system';
const appearanceButtons=[...document.querySelectorAll('[data-set-theme]')];
async function updateAppearance(theme){
  if(typeof api.appearance!=='function')return;
  const revision=++appearanceRevision,directory=snapshot?.dataDir;
  try{
    const value=await api.appearance(theme);
    if(revision===appearanceRevision&&directory===snapshot?.dataDir)appearanceTheme=value.theme;
  }catch(error){
    if(revision===appearanceRevision)feedback(error.message,true);
  }finally{
    if(revision===appearanceRevision)for(const button of appearanceButtons){
      button.setAttribute('aria-pressed',String(button.dataset.setTheme===appearanceTheme));
    }
  }
}
for(const button of appearanceButtons)button.onclick=()=>updateAppearance(button.dataset.setTheme);
let snapshot,dirty=false,loading,startingUntil=0,startingTimer,activeTab='overview',activeMaintenanceTab='general',savedFields={},lastFeedback;
let gatewayStartFailure=null,startingFor=null;
let networkAdaptationState,networkAdaptationBusy=false,networkAdaptationRevision=0,networkAdaptationError='';
const defaultWebhookBodyTemplate=JSON.stringify({event:'{{event}}',title:'{{title}}',body:'{{body}}',session_name:'{{session_name}}',url:'{{url}}'},null,2);
let webhookTemplates={},revealedWebhookUrl='',webhookRevealRequest=0;
let webhookSelectedId='legacy',webhookCreating=false,webhookSavedFields=null,webhookSaving=false,webhookRenderedRowSignature='';
function webhookRows(){const config=snapshot?.notifications||{};return config.webhookEndpoints||[{...config,webhookId:'legacy',webhookName:t('默认 Webhook')}];}
function webhookRow(){return webhookRows().find(row=>row.webhookId===webhookSelectedId)||{};}
function webhookFields(){return {webhookName:webhookSelectedId==='legacy'?'默认 Webhook':$('webhook-name').value.trim(),webhookEnabled:$('webhook-enabled').checked,webhookProvider:$('webhook-provider').value,webhookSignEnabled:$('webhook-sign-enabled').checked,webhookBodyTemplate:$('webhook-body-template').value,clearWebhookUrl:$('clear-webhook-url').checked,clearWebhookHeaders:$('clear-webhook-headers').checked,clearWebhookSignSecret:$('clear-webhook-sign-secret').checked};}
function webhookDirty(){return webhookCreating||!webhookSavedFields||JSON.stringify(webhookFields())!==JSON.stringify(webhookSavedFields)||!!(webhookUrlDraft()||$('webhook-headers').value||$('webhook-sign-secret').value);}
function webhookDisplayName(row){return row.webhookId==='legacy'&&(!row.webhookName||row.webhookName==='默认 Webhook')?t('默认 Webhook'):row.webhookName||'';}
function renderWebhookList(){const list=$('webhook-endpoint-list');list.replaceChildren();const rows=[...webhookRows()];if(!rows.some(row=>row.webhookId==='legacy'))rows.unshift({webhookId:'legacy',webhookName:'默认 Webhook'});for(const row of rows){const button=document.createElement('button');button.type='button';button.dataset.webhookId=row.webhookId;button.setAttribute('aria-current',String(!webhookCreating&&webhookSelectedId===row.webhookId));button.textContent=[webhookDisplayName(row),row.webhookUrlDisplay||'',t(row.webhookEnabled?'已启用':'未启用')].filter(Boolean).join(' · ');button.onclick=()=>selectWebhook(row.webhookId);list.append(button);}$('webhook-delete').hidden=webhookCreating||!webhookRows().some(row=>row.webhookId===webhookSelectedId);}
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
function selectWebhook(id){if(webhookSaving)return;if(webhookDirty()){feedback(t('请先保存或取消当前修改。'),true);return;}webhookSelectedId=id;webhookCreating=false;renderWebhookEditor(webhookRow());renderWebhookList();}
function webhookUrlDraft(){return $('webhook-url').value===revealedWebhookUrl?'':$('webhook-url').value.trim();}
function selectedWebhookTemplate(config=webhookRow()){const provider=$('webhook-provider').value;return webhookTemplates[provider==='auto'?config.webhookResolvedProvider||'generic':provider]||webhookTemplates.generic||defaultWebhookBodyTemplate;}
function switchWebhookTemplate(){const current=$('webhook-body-template').value;if(!current.trim()||(current===defaultWebhookBodyTemplate||Object.values(webhookTemplates).includes(current)))input('webhook-body-template',selectedWebhookTemplate());updateDirty();}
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
const titles={'desktop-sessions':'桌面会话',harness:'Harness 官方 Web',overview:t('概览'),network:t('网络访问'),devices:t('登录与设备'),notifications:t('消息通知'),advanced:t('应用与维护'),accounts:t('客户端与接入'),account:t('账户与额度'),updates:t('应用更新'),logs:t('运行日志')};
const watchPanel=new WatchPanel({root:$('watches'),read:dataDir=>api.notificationWatches({action:'list',dataDir}),change:value=>api.notificationWatches(value)});
const harnessPanel=typeof HarnessPanel==='undefined'?null:new HarnessPanel({root:$('harness-panel'),api,t,feedback});
const desktopConnections=typeof DesktopConnectionsPanel==='undefined'?null:new DesktopConnectionsPanel({root:$('desktop-connections'),api,feedback});
const desktopOverview=new DesktopOverview({
  root:document.querySelector('[data-panel="overview"]'),hero:$('hero-card'),
  api,connections:desktopConnections,selectTab:tab,reportError:showError,
});
const codexPathExample=desktopConnections?.configurationExample?.('codex')||'~/.codex';
$('codex-home').placeholder=codexPathExample;
const loginFields={mode:'auth-mode',username:'username',sessionHours:'session-hours'};
const pathFields={codexHome:'codex-home',ipcPath:'ipc-path',codexBin:'codex-bin'};
const notificationFields={
  mobileEnabled:'mobile-enabled',mobileAppLinks:'mobile-app-links',securityEnabled:'security-enabled',
  addressEnabled:'address-enabled',addressName:'address-name',clickBase:'click-base',
  includeTitle:'include-title',includeAnswer:'include-answer',
  enabled:'ntfy-enabled',server:'ntfy-server',topic:'ntfy-topic',token:'ntfy-token',clearToken:'clear-token',
  pushplusEnabled:'pushplus-enabled',pushplusToken:'pushplus-token',clearPushplusToken:'clear-pushplus-token',
  barkEnabled:'bark-enabled',barkServer:'bark-server',barkKey:'bark-key',clearBarkKey:'clear-bark-key'
};
const startupFields={autoStart:'auto-start',loginStartup:'login-startup'};
const passwordFields={password:'password',revokeBoundDevices:'revoke-bound-devices'};
const gatewayFieldIds=new Set([loginFields,pathFields,notificationFields,startupFields,passwordFields].flatMap(Object.values));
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
  refreshConnectionControls();
  renderCredentialMigration();
  $('choose-data').disabled=cloudflaredBusy||credentialMigrationBusy;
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
function revealField(node){
  if(!node)return;
  const panel=node.closest('[data-panel]');if(panel)tab(panel.dataset.panel);
  const client=node.closest('[data-client-config]')?.dataset.clientConfig;
  if(client)window.GatewayLayout?.selectClient(client);
  for(let parent=node.parentElement;parent;parent=parent.parentElement)if(parent.tagName==='DETAILS')parent.open=true;
  const dialog=node.closest('dialog');if(dialog&&!dialog.open)dialog.showModal();
  node.scrollIntoView({block:'center',behavior:'instant'});node.focus({preventScroll:true});
}
function focusField(node){
  if(!node)return;
  revealField(node);
  document.querySelectorAll('[aria-invalid="true"]').forEach(item=>item.removeAttribute('aria-invalid'));
  node.setAttribute('aria-invalid','true');
  node.addEventListener('input',()=>node.removeAttribute('aria-invalid'),{once:true});
}
function unwrapValidation(value){if(value?.validationError)throw Object.assign(Error(value.validationError.message),{validation:value.validationError});return value;}
function showError(error){
  const location=error.validation;
  if(location?.connectionId&&editedConnection?.id!==location.connectionId&&!$('connection-'+location.connectionId+'-'+location.field)){
    const row=snapshot?.preferences.connections.find(item=>item.id===location.connectionId);
    if(row)openConnectionEditor(row);
  }
  if(location)focusField($(location.connectionId?'connection-'+location.connectionId+'-'+location.field:location.field));
  feedback(error.message,true);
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
function tab(name){const requested=name,previous=activeTab;name=moduleName(name);
  if(name!==previous)closeNetworkPairing();
  activeTab=name;
  document.body.dataset.activeTab=name;
  if(name==='advanced')activeMaintenanceTab=['updates','logs'].includes(requested)?requested:'general';
  if(name!=='notifications')hideWebhookUrl();
  if(name!=='accounts'&&typeof claudeCliAccessPanel!=='undefined')claudeCliAccessPanel?.clear();
  document.querySelectorAll('[data-panel]').forEach(node=>node.hidden=moduleName(node.dataset.panel)!==name);
  desktopConnections?.syncPolling();
  if(name==='network')void window.CloudPanel?.refreshDirectory();
  if(name==='accounts'){
    if(!desktopConnections?.clients)desktopConnections?.loadClients();
    else {desktopConnections.refresh();desktopConnections.refreshClients();}
    if(!$('harness-panel').classList.contains('client-config-hidden'))harnessPanel?.refresh();
    if(typeof wslAccountScopes!=='undefined')for(const scope of wslAccountScopes)scope.loadVisible();
  }
  if(name==='accounts'&&!$('accounts-content').hidden&&!$('accounts-content').closest('[data-client-config]')?.classList.contains('client-config-hidden'))accountsPanel?.refresh();else accountsPanel?.resume();
  document.querySelectorAll('[data-tab]').forEach(node=>{
    const current=node.dataset.tab===name;
    node.classList.toggle('active',current);
    if(current)node.setAttribute('aria-current','page');else node.removeAttribute('aria-current');
  });
  window.GatewayLayout?.tab(name,{section:requested});$('page-title').textContent=t(titles[name]);
  if(snapshot){
    if(previous==='overview'||previous==='network')renderSaveBar();
    else updateDirty();
    if(name==='advanced')renderUpdate();
    else renderUpdateBanner(snapshot.update);
  }
  if(name==='advanced')loadLogs();
  if(name==='devices')loadDevices();
  loadVisibleSecrets();
  if(name==='accounts')quotaContinuationToggle?.refresh();
  if(name==='overview')desktopOverview.refreshClients();
  desktopOverview.widgets.syncVisibility();
  if(snapshot&&(name==='notifications'||name==='advanced'))renderNotificationStatus(snapshot);
  if(snapshot&&name==='network')renderTransferEntries(snapshot);
  refreshSnapshotDetails();
  if(['desktop-sessions','harness'].includes(requested))document.querySelectorAll('[data-panel="'+requested+'"] > details').forEach(node=>node.open=true);
}
document.querySelectorAll('[data-tab]').forEach(button=>button.onclick=()=>tab(button.dataset.tab));
document.querySelectorAll('[data-jump]').forEach(button=>button.onclick=()=>tab(button.dataset.jump));
$('settings').oninput=$('settings').onchange=()=>{if(snapshot){$('revoke-bound-devices-option').hidden=!$('password').value;updateDirty();}};
$('login-startup').onchange=()=>{if($('login-startup').checked)$('auto-start').checked=true;$('auto-start').disabled=$('login-startup').checked;updateDirty();};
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
  $('start').disabled=blocked||!snapshot||running||starting;
  $('start').setAttribute('aria-busy',String(starting));
  $('stop').disabled=networkApplying||!running||startPending||stopPending;
  $('stop').setAttribute('aria-busy',String(stopPending));
  $('overview-workbench').disabled=!running||!snapshot.urls?.length;
  if(!snapshot)return;
  if(gatewayStartFailure&&(running||gatewayStartFailure.dataDir!==snapshot.dataDir||gatewayStartFailure.port!==snapshot.preferences.port)){
    gatewayStartFailure=null;
  }
  const portFailure=snapshot.runtime.portOccupied?{portOccupied:true,message:'端口已被占用，请更换监听端口后重试'}:null;
  const failure=running||starting?null:(gatewayStartFailure?.portOccupied?gatewayStartFailure:portFailure||gatewayStartFailure)
    ||(startingUntil?{message:'网关启动超时，请查看运行日志。'}:null);
  desktopOverview.render(snapshot,{starting,stopping:stopPending,failure,blocked});
}
function renderNotificationStatus(value){
  const running=value.runtime.running;
  const notificationsEnabled=value.notifications.enabled||value.notifications.barkEnabled||value.notifications.pushplusEnabled||value.notifications.webhookEndpoints?.some(row=>row.webhookEnabled)||value.notifications.webhookEnabled;
  const channelKeys={'bark-enabled':'barkEnabled','ntfy-enabled':'enabled','pushplus-enabled':'pushplusEnabled','webhook-enabled':'webhookEnabled','mobile-enabled':'mobileEnabled'};
  for(const status of document.querySelectorAll('[data-notification-status]'))status.textContent=t((status.dataset.notificationStatus==='webhook-enabled'?value.notifications.webhookEndpoints?.some(row=>row.webhookEnabled):value.notifications[channelKeys[status.dataset.notificationStatus]])?'已启用':'未启用');
  const addressReady=value.notifications.addressEnabled&&notificationsEnabled;
  const addressHint=!value.notifications.addressEnabled?t('入口通知未开启，网关启动或地址变化时不会自动通知你。'):!notificationsEnabled?t('请启用至少一个通知通道，并发送测试通知。'):t('入口通知已开启，每次启动网关都会发送地址，入口变化后补发更新。请先确认手机能收到测试通知。');
  const addressRecords=Object.values(value.addressNotificationStatus?.deliveries||{});
  const addressFailed=addressRecords.some(record=>record.error);
  const securityFailed=Object.values(value.securityNotificationStatus||{}).some(row=>Object.values(row).some(delivery=>delivery?.error));
  $('security-notification-state').textContent=securityFailed?t('封禁通知发送失败，将自动重试。'):!notificationsEnabled?t('请启用至少一个通知通道，并发送测试通知。'):'';
  $('address-notification-state').textContent=addressHint+(addressReady&&addressFailed?' '+t('部分入口通知发送失败，将自动重试。'):'');
  $('update-address-state').hidden=!value.preferences.tunnel;
  $('update-address-state').textContent=addressHint;
  for(const [channel,id] of [['ntfy','notification-detail'],['bark','bark-detail'],['pushplus','pushplus-detail'],['webhook','webhook-detail']]){
    const status=value.notificationStatus[channel]||(channel==='ntfy'?value.notificationStatus:{});
    $(id).textContent=t(status.error)||(status.lastSent?t('最近一次发送：')+new Date(status.lastSent*1000).toLocaleString(BridgeI18n.locale()):t('尚无发送记录'));
  }
  $('notification-readiness').textContent=!notificationsEnabled?t('尚未开启手机通知：填写并保存后，先发送测试通知。'):!running?t('网关尚未启动：可以先测试通知接收，聊天提醒需要启动网关。'):!value.runtime.supportsNotifications?t('当前网关版本不支持聊天提醒。请用上方的网关状态条停止并重新启动网关，再刷新手机网页。'):t('网关已就绪：在手机聊天中点击“提醒”，勾选“开启聊天提醒”并保存。');
}
function refreshSnapshotDetails(){
  if(!snapshot)return;
  if(cloudPairingPending||activeTab==='network'||activeTab==='overview')openCloudPanel();
  refreshCloudStatus();
  if(activeTab==='notifications')void watchPanel.refresh(snapshot);
}
function render(value){
  $('login-startup-setting').hidden=$('login-startup-hint').hidden=!value.loginStartup?.supported;
  $('login-startup-hint').textContent=t(value.loginStartup?.requiresApproval?'请在系统设置的登录项中允许此应用。':'开启后，登录电脑时自动启动网关。');
  if(snapshot&&(snapshot.runtime.instanceId!==value.runtime.instanceId||snapshot.dataDir!==value.dataDir)){resetPairing();connectionSetupState.clear();}
  if(snapshot&&snapshot.dataDir!==value.dataDir){hideWebhookUrl();webhookSavedFields=null;webhookCreating=false;webhookSelectedId='legacy';resetSecretFields();harnessPanel?.clear();if(activeTab==='accounts'&&!$('harness-panel').classList.contains('client-config-hidden'))harnessPanel?.refresh();watchPanel.clear();devicesState=null;devicesDirty=false;$('device-list').replaceChildren();$('auto-blocks').replaceChildren();}
  const appearanceChanged=snapshot?.dataDir!==value.dataDir;
  snapshot=value;if(appearanceChanged)void updateAppearance();const running=value.runtime.running;
  if(appearanceChanged)credentialMigrationError='';
  if(appearanceChanged||value.runtime.running||passwordRetry?.passwordRevision!==value.passwordRevision)passwordRetry=null;
  renderCredentialMigration();
  if(!networkAdaptationBusy){if(typeof value.networkAdaptation?.enabled==='boolean')networkAdaptationError='';renderNetworkAdaptation(value.networkAdaptation??null);}
  if(running||value.runtime.portOccupied){startingUntil=0;clearTimeout(startingTimer);}
  $('credentials').disabled=!value.credentialsAvailable;
  renderNotificationStatus(value);
  $('data-dir').textContent=value.dataDir;
  if(!running||networkPairing?.transfer&&!value.preferences.lan)closeNetworkPairing();
  prunePairing(value.urls);
  if(activeTab==='network')renderTransferEntries(value);
  if(!dirty){
    const p=value.preferences,n=value.notifications;
    for(const [id,key] of [['codex-home','codexHome'],['ipc-path','ipcPath'],['codex-bin','codexBin']])input(id,p[key]);
    $('login-startup').checked=!!(value.loginStartup?.enabled||value.loginStartup?.requiresApproval);$('auto-start').checked=p.autoStart;$('auto-start').disabled=!!(value.loginStartup?.enabled||value.loginStartup?.requiresApproval);
    input('auth-mode',value.auth.mode);input('session-hours',value.auth.sessionHours??12);input('username',value.auth.username);$('revoke-bound-devices').checked=true;$('revoke-bound-devices-option').hidden=!$('password').value;
    $('mobile-enabled').checked=!!n.mobileEnabled;$('mobile-app-links').checked=!!n.mobileAppLinks;
    $('ntfy-enabled').checked=n.enabled;input('ntfy-server',n.server);input('ntfy-topic',n.topic);input('click-base',n.clickBase);$('include-title').checked=n.includeTitle;$('include-answer').checked=!!n.includeAnswer;
    $('bark-enabled').checked=!!n.barkEnabled;input('bark-server',n.barkServer||'https://api.day.app');
    $('pushplus-enabled').checked=!!n.pushplusEnabled;
    $('security-enabled').checked=n.securityEnabled!==false;$('address-enabled').checked=!!n.addressEnabled;input('address-name',n.addressName||'');
    savedFields=fieldValues();
  }
  $('ntfy-token').placeholder=value.notifications.hasToken?t('已保存；留空保留，服务地址变化时清除'):t('如服务需要认证，在这里填写');
  $('bark-key').placeholder=value.notifications.hasBarkKey?t('已保存；留空保留，服务地址变化时清除'):t('填写 Bark App 中的 Device Key');
  $('pushplus-token').placeholder=value.notifications.hasPushplusToken?t('已保存，留空保留'):t('填写 PushPlus Token');
  if(!webhookCreating){if(!webhookRows().some(row=>row.webhookId===webhookSelectedId)&&(!webhookSavedFields||!webhookDirty()))webhookSelectedId=webhookRows()[0]?.webhookId||'legacy';const row=webhookRow();if(!webhookSavedFields||(JSON.stringify(row)!==webhookRenderedRowSignature&&!webhookDirty()))renderWebhookEditor(row);}
  renderWebhookCopy(webhookCreating?{}:webhookRow());
  renderWebhookList();
  syncNetwork(value);
  updateDirty();
  for(const id of ['codex-home','ipc-path','codex-bin'])$(id).disabled=running;
  document.querySelectorAll('[data-pick]').forEach(button=>button.disabled=running&&button.dataset.pick!=='cloudflared');
  renderCloudflared();
  renderUpdate();
  loadVisibleSecrets();
  refreshSnapshotDetails();
}
let renderedSnapshot='',renderedValue,renderedDirty=false,snapshotEvent=0,refreshAfterSave=false;
function snapshotSettingsSignature({notificationStatus,addressNotificationStatus,securityNotificationStatus,networkStatus,
  urls,notificationUrls,externalStatus,quickTunnel,...settings}){
  return JSON.stringify(settings);
}
function applySnapshot(value){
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
    if(activeTab==='notifications'||activeTab==='advanced')renderNotificationStatus(snapshot);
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
function changedSettings(mapping,submitted){
  const patch={};
  for(const [key,id] of Object.entries(mapping)){
    if(!Object.hasOwn(submitted,id)||submitted[id]===savedFields[id])continue;
    const raw=submitted[id];
    patch[key]=id==='session-hours'?Number(raw):typeof raw==='string'&&!['ntfy-token','bark-key','pushplus-token','password'].includes(id)?raw.trim():raw;
  }
  return patch;
}
function acknowledgeSettings(mapping,submitted){
  for(const id of Object.values(mapping)){
    if(!Object.hasOwn(submitted,id))continue;
    if(id==='password'||id.startsWith('clear-')){
      const reset=id==='password'?'':false;
      if(fieldValue($(id))===submitted[id])$(id)[id==='password'?'value':'checked']=reset;
      savedFields[id]=reset;
    }else{
      savedFields[id]=submitted[id];
    }
  }
}
let passwordRetry=null;
function canRetryPassword(value){
  return passwordRetry&&passwordRetry.dataDir===value.dataDir&&passwordRetry.port===value.preferences.port&&
    passwordRetry.passwordRevision===value.passwordRevision&&!value.runtime.running&&!value.runtime.portOccupied;
}
async function submitPassword(value,password,revokeBoundDevices){
  const request={dataDir:value.dataDir,passwordRevision:value.passwordRevision,
    instanceId:value.runtime.running?value.runtime.instanceId:null,password,revokeBoundDevices};
  let result=unwrapValidation(await api.changePassword(request));
  while(result.confirmation){
    if(!window.confirm(t('重启网关将中断以下任务。现在重启吗？')+'\n'+result.impact.map(t).join('、')))return null;
    result=unwrapValidation(await api.changePassword({...request,confirmation:result.confirmation}));
  }
  if(!result.saved)throw Error(t('未能确认设置是否生效，请刷新后检查。'));
  passwordRetry=result.restartError?{dataDir:value.dataDir,port:value.preferences.port,passwordRevision:result.passwordRevision}:null;
  return result;
}
$('settings').onsubmit=async event=>{
  event.preventDefault();
  if(!snapshot||activeTab==='network'||networkApplying||saving||busyActions.size||startPending||stopPending)return;
  const invalid=fields().find(node=>!node.disabled&&node.validity?.valid===false&&fieldValue(node)!==savedFields[node.id]);
  if(invalid){focusField(invalid);feedback(invalid.validationMessage,true);return;}
  const submitted=fieldValues(),directory=snapshot.dataDir;
  const auth=changedSettings(loginFields,submitted),paths=changedSettings(pathFields,submitted);
  const startup=changedSettings(startupFields,submitted),notifications=changedSettings(notificationFields,submitted);
  const password=changedSettings(passwordFields,submitted).password;
  if(password){
    if(!submitted['revoke-bound-devices']&&(auth.mode||auth.username)){
      feedback(t('保留手机绑定需保持原账号和账号密码登录方式。'),true);return;
    }
    if(!window.confirm(t(snapshot.runtime.running?'保存新密码将重启网关并使网页登录失效，继续吗？':'确认保存新密码吗？')))return;
  }
  saving=true;$('save').disabled=true;snapshotEvent++;
  let value=snapshot,passwordResult;
  try{
    // Commit each module's baseline only after its own acknowledgement. Later edits stay dirty.
    if(Object.keys(paths).length){
      value=unwrapValidation(await api.save({preferences:paths},directory));
      acknowledgeSettings(pathFields,submitted);
    }
    if(Object.keys(startup).length){
      const edit={autoStart:submitted['auto-start']};
      if(value.loginStartup?.supported)edit.loginStartup=submitted['login-startup'];
      const result=unwrapValidation(await api.startupSettings(edit,directory));
      value={...value,preferences:{...value.preferences,autoStart:result.autoStart},loginStartup:result.loginStartup};
      acknowledgeSettings(startupFields,submitted);
    }
    if(Object.keys(notifications).length){
      value={...value,notifications:unwrapValidation(await api.notificationSettings(notifications,directory))};
      acknowledgeSettings(notificationFields,submitted);
    }
    if(Object.keys(auth).length){
      value={...value,...unwrapValidation(await api.authSettings(auth,directory))};
      acknowledgeSettings(loginFields,submitted);
    }
    if(password){
      passwordResult=await submitPassword(value,password,submitted['revoke-bound-devices']);
      if(!passwordResult){refreshAfterSave=true;return;}
      value={...value,passwordRevision:passwordResult.passwordRevision,
        runtime:passwordResult.restartError?{...value.runtime,running:false,instanceId:null}:value.runtime};
      acknowledgeSettings(passwordFields,submitted);
      $('revoke-bound-devices-option').hidden=!$('password').value;
      refreshAfterSave=true;
    }
    updateDirty();applySnapshot(value);
    if(Object.keys(notifications).length)await loadSavedSecrets(true);
    const warning=passwordResult?.restartError?[t('密码已保存，网关启动失败。请点击「启动」重试。'),passwordResult.restartError].join(' '):'';
    const message=[warning,passwordResult?.cleanupError].filter(Boolean).join(' ');
    feedback(message||t(dirty?'已保存提交的配置，仍有新修改待保存。':'配置已保存'),!!message);
  }catch(e){refreshAfterSave=true;showError(e);}finally{
    saving=false;updateDirty();renderGatewayActions();
    if(refreshAfterSave){refreshAfterSave=false;void Promise.resolve(loading).then(()=>refresh());}
  }
};
async function startGateway(){
  if(!snapshot||networkApplying||saving||cloudflaredBusy||startPending||stopPending||snapshot.runtime.running||Date.now()<startingUntil)return;
  if(dirty){feedback(t('请先保存配置，再启动网关。'),true);return;}
  const dataDir=snapshot.dataDir,port=snapshot.preferences.port;
  gatewayStartFailure=null;
  startPending=true;
  renderGatewayActions();
  try{
    if(snapshot.preferences.tunnel){
      try{await api.checkCloudflared(snapshot.preferences.cloudflared);}
      catch(error){if(activeTab!=='overview')openCloudflareSetup();throw error;}
    }
    const retry=canRetryPassword(snapshot)?passwordRetry:null;
    const result=unwrapValidation(await (retry?api.retryPasswordStart(retry):api.start()));
    passwordRetry=null;
    startingFor={dataDir,port};
    startingUntil=result.started?Date.now()+70000:0;
    if(startingUntil)startingTimer=setTimeout(()=>refresh(true),70000);
    await refresh();
  }catch(error){
    startingUntil=0;
    clearTimeout(startingTimer);
    const message=error.message.replace(/^Error invoking remote method '[^']+': (?:Error: )?/,'');
    gatewayStartFailure={dataDir,port,message,portOccupied:error.validation?.field==='port'};
  }finally{
    startPending=false;
    renderGatewayActions();
  }
}
async function stopGateway(){if(networkApplying||startPending||stopPending||!snapshot?.runtime.running)return;stopPending=true;renderGatewayActions();try{await api.stop();startingUntil=0;await refresh();}catch(e){feedback(e.message,true);}finally{stopPending=false;renderGatewayActions();}}
$('start').onclick=startGateway;
$('stop').onclick=stopGateway;
$('overview-workbench').onclick=()=>{
  if(!snapshot?.runtime.running)return;
  const url=snapshot.urls?.find(url=>url.startsWith('https:'))||snapshot.urls?.[0];
  if(url)api.open(url).catch(error=>feedback(error.message,true));
};
for(const [id,channel] of [['test-notification','ntfy'],['test-bark','bark'],['test-pushplus','pushplus'],['test-address','address']])$(id).onclick=async()=>{if(dirty){feedback(t('请先保存通知配置，再发送测试通知。'),true);return;}$(id).disabled=true;try{feedback((await api.testNotification({channel})).message);}catch(e){feedback(e.message,true);}finally{$(id).disabled=false;}};
$('webhook-add').onclick=()=>{if(webhookSaving)return;if(webhookDirty()){feedback(t('请先保存或取消当前修改。'),true);return;}webhookCreating=true;webhookSelectedId='';renderWebhookEditor({webhookProvider:'auto',webhookBodyTemplate:webhookTemplates.generic,webhookTemplates});renderWebhookList();$('webhook-name').focus();};
$('webhook-cancel').onclick=()=>{if(webhookSaving)return;webhookCreating=false;webhookSelectedId=webhookRows().some(row=>row.webhookId===webhookSelectedId)?webhookSelectedId:webhookRows()[0]?.webhookId||'legacy';renderWebhookEditor(webhookRow());renderWebhookList();};
$('webhook-save').onclick=async()=>{
  if(webhookSaving)return;
  let headers;try{headers=webhookHeaders();}catch(error){showError(error);return;}
  webhookSaving=true;
  const submitted=webhookFields(),url=$('webhook-url').value,rawHeaders=$('webhook-headers').value,secret=$('webhook-sign-secret').value,directory=snapshot?.dataDir;
  try{
    const body={action:'upsert',...(webhookCreating?{}:{webhookId:webhookSelectedId}),...submitted,webhookUrl:webhookUrlDraft(),webhookHeaders:headers,webhookSignSecret:secret};
    const result=unwrapValidation(await api.webhookEndpoint(body));
    if(snapshot?.dataDir!==directory)return;
    const edited=JSON.stringify(webhookFields())!==JSON.stringify(submitted)||$('webhook-url').value!==url||$('webhook-headers').value!==rawHeaders||$('webhook-sign-secret').value!==secret;
    webhookSelectedId=result.selectedWebhookId||webhookSelectedId;webhookCreating=false;
    if(edited){
      for(const [id,value] of [['webhook-url',url],['webhook-headers',rawHeaders],['webhook-sign-secret',secret]])if($(id).value===value)$(id).value='';
      for(const [id,key] of [['clear-webhook-url','clearWebhookUrl'],['clear-webhook-headers','clearWebhookHeaders'],['clear-webhook-sign-secret','clearWebhookSignSecret']])if($(id).checked===submitted[key])$(id).checked=false;
      webhookSavedFields={...submitted,clearWebhookUrl:false,clearWebhookHeaders:false,clearWebhookSignSecret:false};
      webhookRenderedRowSignature=JSON.stringify(result.webhookEndpoints?.find(row=>row.webhookId===webhookSelectedId)||{});
    }else webhookSavedFields=null;
    render({...snapshot,notifications:{...snapshot.notifications,...result}});
    feedback(t(edited?'已保存提交的配置，仍有新修改待保存。':'Webhook 配置已保存'));
  }catch(error){showError(error);}finally{webhookSaving=false;}
};
$('test-webhook').onclick=async()=>{if(webhookDirty()){feedback(t('请先保存通知配置，再发送测试通知。'),true);return;}$('test-webhook').disabled=true;try{feedback((await api.testNotification({channel:'webhook',webhookId:webhookSelectedId})).message);}catch(error){showError(error);}finally{$('test-webhook').disabled=false;}};
$('webhook-delete').onclick=async()=>{if(webhookSaving||!window.confirm(t('确定删除此 Webhook 配置？')))return;webhookSaving=true;try{const result=unwrapValidation(await api.webhookEndpoint({action:'delete',webhookId:webhookSelectedId}));webhookSelectedId=result.selectedWebhookId||'legacy';webhookCreating=false;webhookSavedFields=null;render({...snapshot,notifications:{...snapshot.notifications,...result}});feedback(t('Webhook 配置已删除'));}catch(error){showError(error);}finally{webhookSaving=false;}};
$('webhook-provider').addEventListener('change',()=>{$('webhook-provider-hint').textContent=webhookProviderHint(webhookRow());switchWebhookTemplate();});
$('webhook-use-template').onclick=()=>{input('webhook-body-template',selectedWebhookTemplate());updateDirty();};
$('webhook-url-eye').onclick=toggleWebhookUrl;
$('webhook-url').addEventListener('input',()=>{if(revealedWebhookUrl&&$('webhook-url').value!==revealedWebhookUrl)revealedWebhookUrl='';webhookRevealRequest++;});
$('ntfy-help').onclick=()=>api.open('ntfy-help').catch(e=>feedback(e.message,true));
$('bark-help').onclick=()=>api.open('bark-help').catch(e=>feedback(e.message,true));
for(const id of ['project-home'])$(id).onclick=()=>api.open(id).catch(e=>feedback(e.message,true));
for(const id of ['pushplus-home','pushplus-verify','pushplus-limits'])$(id).onclick=()=>api.open(id).catch(e=>feedback(e.message,true));
$('generate-topic').onclick=()=>{input('ntfy-topic','codex-'+crypto.randomUUID().replaceAll('-',''));updateDirty();};
$('credentials').onclick=()=>api.open('credentials').catch(e=>feedback(e.message,true));
$('migrate-all-credentials').onclick=migrateAllCredentials;
$('open-data').onclick=()=>api.open('data').catch(e=>feedback(e.message,true));
$('choose-data').onclick=async()=>{try{if(await api.choose('data')){dirty=false;await refresh();feedback(t('已切换网关目录，原来的网关进程继续运行。'));}}catch(e){feedback(e.message,true);}};
for(const button of document.querySelectorAll('[data-pick]'))button.onclick=async()=>{try{const selected=await api.choose(button.dataset.kind);if(selected){input(button.dataset.pick,selected);updateDirty();}}catch(e){feedback(e.message,true);}};
function quickTunnelMessage(){
  if(snapshot?.quickTunnel?.message&&snapshot.runtime.running)return t(snapshot.quickTunnel.message);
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
  $('choose-data').disabled=cloudflaredBusy||credentialMigrationBusy;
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
async function loadLogs(){try{$('log-output').textContent=(await api.logs()).text||t('暂无运行日志');$('log-output').scrollTop=0;}catch(e){feedback(e.message,true);}}
$('refresh-logs').onclick=loadLogs;
for(const id of ['password','ntfy-token','bark-key','pushplus-token'])secretControl($(id));
const offEvents=api.onEvents?.(event=>{
  if(event.directory)window.CloudPanel?.directoryChanged();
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
  if(event.update&&snapshot){snapshot.update=event.update;renderUpdate();}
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
function applyLanguage(value){
  BridgeI18n.setLanguage(value==='en'?'en':'zh');BridgeI18n.apply();if(typeof accountsPanel!=="undefined")accountsPanel?.render();
  syncLanguageButtons();
  document.title=t('Codex 手机网关');
  if(snapshot){const pending=dirty;dirty=true;render(snapshot);dirty=pending;renderConnections();if(editedConnection)renderConnectionEditor(editedConnection);else updateDirty();}
  if(lastFeedback)feedback(...lastFeedback);
  tab(activeTab==='advanced'&&activeMaintenanceTab!=='general'?activeMaintenanceTab:activeTab);
  renderPairing();if(devicesState)renderDevices(devicesState);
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
bindNetworkSettings();
bindNetworkPairing();

const updateMessages={idle:'检查是否有新版本。',checking:'正在检查更新…',current:'当前已是最新可用版本。',available:'有新版本可用。',skipped:'已跳过此版本。手动检查仍可更新。',downloading:'正在下载更新…',preparing:'正在验证并准备更新…',restarting:'即将重启应用…',downloaded:'更新包已校验并保存，请手动完成安装或替换。当前版本仍在运行。','installer-handoff':'更新包已校验并交给系统打开，请在安装器中完成安装。当前版本仍在运行。','manual-release':'已打开官方发布页，请手动下载并安装此版本。',unsupported:'当前系统或运行方式不支持应用内更新，请从发布页面下载新版。'};
let updateBusy=false,updateChannel;
const updateCacheState={entries:[],totalBytes:0,selected:new Set(),loaded:false,loading:false,deleting:false,stale:true,error:'',message:'',listSignature:''};
let updateCacheSnapshot;
function updateCacheBusy(){return updateBusy||['checking','downloading','preparing','restarting'].includes(snapshot?.update?.state);}
function updateCacheVisible(){return activeTab==='advanced'&&activeMaintenanceTab==='updates';}
function updateCacheSize(value){const bytes=Math.max(0,Number(value)||0);if(bytes<1024)return bytes+' B';const units=['KiB','MiB','GiB'];let size=bytes/1024,index=0;while(size>=1024&&index<units.length-1){size/=1024;index++;}return size.toLocaleString(BridgeI18n.locale(),{maximumFractionDigits:1})+' '+units[index];}
function renderUpdateCache(){
  const state=updateCacheState,busy=updateCacheBusy(),locked=busy||state.loading||state.deleting;
  const eligible=state.entries.filter(entry=>!entry.inUse);
  state.selected=new Set([...state.selected].filter(id=>eligible.some(entry=>entry.id===id)));
  const selected=state.selected.size;
  $('update-cache-all').disabled=locked||!eligible.length;
  $('update-cache-all').checked=eligible.length>0&&selected===eligible.length;
  $('update-cache-all').indeterminate=selected>0&&selected<eligible.length;
  $('update-cache-refresh').disabled=locked;
  $('update-cache-delete').disabled=locked||!selected;
  $('update-cache-summary').textContent=state.loaded?t('{count} 个更新包 · {size}').replace('{count}',state.entries.length).replace('{size}',updateCacheSize(state.totalBytes)):'';
  const message=state.deleting?'正在删除所选缓存…':state.loading?'正在读取下载缓存…':state.error?'缓存操作失败，请重试。':busy?'更新进行中，暂时无法删除缓存。':state.message||(!state.entries.length&&state.loaded?'暂无下载缓存。':'');
  $('update-cache-state').textContent=t(message)+(state.error?' '+t(state.error):'');
  $('update-cache-state').classList.toggle('state-error',!!state.error);
  const signature=JSON.stringify([state.entries,BridgeI18n.language()]);
  if(signature!==state.listSignature){
    state.listSignature=signature;
    $('update-cache-list').replaceChildren();
    for(const entry of state.entries){
      const row=document.createElement('label'),box=document.createElement('input'),info=document.createElement('span'),version=document.createElement('strong'),details=document.createElement('small'),size=document.createElement('span');
      row.className='update-cache-entry';box.type='checkbox';box.dataset.updateCacheId=entry.id;
      info.className='update-cache-info';version.textContent=entry.version||t('未知版本');
      const platform=({darwin:'macOS',win32:'Windows',linux:'Linux'})[entry.platform]||entry.platform;
      details.textContent=[platform,entry.arch].filter(Boolean).join(' / ')+' · '+String(entry.format||'').toUpperCase();
      info.append(version,details);size.className='update-cache-size';size.textContent=updateCacheSize(entry.size);
      if(entry.inUse){const status=document.createElement('small');status.textContent=t('使用中');status.className='update-cache-in-use';size.append(status);}
      box.onchange=()=>{if(updateCacheBusy()||state.loading||state.deleting||entry.inUse)return;if(box.checked)state.selected.add(entry.id);else state.selected.delete(entry.id);state.message='';renderUpdateCache();};
      row.append(box,info,size);$('update-cache-list').append(row);
    }
  }
  for(const box of $('update-cache-list').querySelectorAll('input')){box.checked=state.selected.has(box.dataset.updateCacheId);box.disabled=locked||!!state.entries.find(entry=>entry.id===box.dataset.updateCacheId)?.inUse;}
}
function acceptUpdateCache(value){
  const state=updateCacheState;state.entries=value.entries||[];state.totalBytes=value.totalBytes||0;state.loaded=true;state.stale=false;
}
async function loadUpdateCache(force=false){
  const state=updateCacheState;
  if(typeof api.updateCache!=='function'||state.loading||state.deleting||updateCacheBusy()||!force&&state.loaded&&!state.stale)return;
  state.loading=true;state.error='';state.message='';renderUpdateCache();
  try{acceptUpdateCache(await api.updateCache({action:'list'}));}
  catch(error){state.error=error.message;state.stale=false;}
  finally{state.loading=false;renderUpdateCache();}
}
$('update-cache-all').onchange=()=>{const state=updateCacheState;if(updateCacheBusy()||state.loading||state.deleting)return;state.selected=$('update-cache-all').checked?new Set(state.entries.filter(entry=>!entry.inUse).map(entry=>entry.id)):new Set();state.message='';renderUpdateCache();};
$('update-cache-refresh').onclick=()=>loadUpdateCache(true);
$('update-cache-delete').onclick=async()=>{
  const state=updateCacheState;if(updateCacheBusy()||state.loading||state.deleting||!state.selected.size)return;
  state.deleting=true;state.error='';state.message='';renderUpdate();
  try{const result=await api.updateCache({action:'delete',ids:[...state.selected]});if(result.entries)acceptUpdateCache(result);if(result.cancelled)state.message='已取消删除，缓存已保留。';else{state.selected.clear();state.message='所选下载缓存已删除。';}}
  catch(error){state.error=error.message;}
  finally{state.deleting=false;renderUpdate();}
};
const updateVersionsState={value:null,loading:false,selecting:false,error:'',filter:'all',version:'',assetId:'',candidateId:'',signature:''};
function updateVersionRelease(){return updateVersionsState.value?.releases?.find(release=>release.version===updateVersionsState.version);}
function updateVersionAsset(){return updateVersionRelease()?.assets?.find(asset=>asset.id===updateVersionsState.assetId);}
function renderUpdateVersions(){
  const state=updateVersionsState,value=snapshot?.update||{},busy=updateCacheBusy()||updateCacheState.deleting||state.loading||state.selecting;
  const releases=(state.value?.releases||[]).filter(release=>state.filter==='all'||release.channel===state.filter);
  const signature=JSON.stringify([state.value,state.filter,state.version,state.assetId,BridgeI18n.language()]);
  if(signature!==state.signature){
    state.signature=signature;
    $('update-versions-channel').value=state.filter;
    $('update-versions-version').replaceChildren(new Option(t('请选择版本'),''),...releases.map(release=>new Option(release.version+' · '+t(release.channel==='preview'?'预览版（Preview）':'稳定版（Stable）'),release.version)));
    $('update-versions-version').value=state.version;
    $('update-versions-asset').replaceChildren(...(updateVersionRelease()?.assets||[]).map(asset=>new Option(String(asset.format).toUpperCase()+' · '+updateCacheSize(asset.size),asset.id)));
    $('update-versions-asset').value=state.assetId;
  }
  const platform=state.value&&[({darwin:'macOS',win32:'Windows',linux:'Linux'})[state.value.platform]||state.value.platform,state.value.arch].filter(Boolean).join(' / ');
  $('update-versions-platform').textContent=platform?t('适用于此电脑：')+platform:'';
  $('update-versions-refresh').disabled=busy;
  $('update-versions-channel').disabled=busy;
  $('update-versions-version').disabled=busy||!releases.length;
  $('update-versions-asset').disabled=busy||!updateVersionRelease();
  $('update-versions-package').textContent=updateVersionAsset()?.name||'';
  const message=state.loading?'正在读取官方历史版本…':state.selecting?'正在读取所选安装包…':state.error?'历史版本操作失败，请重试。':state.value&&!releases.length?'此渠道暂无适用于此电脑的安装包。':'';
  $('update-versions-state').textContent=t(message)+(state.error?' '+t(state.error):'');
  $('update-versions-state').classList.toggle('state-error',!!state.error);
  const selected=value.selected&&state.candidateId&&state.candidateId===value.candidateId&&!!updateVersionAsset();
  $('update-versions-download').disabled=busy||!selected;
  $('update-versions-install').disabled=busy||!selected||value.canInstall===false;
  $('update-versions-install').hidden=value.canInstall===false;
  $('update-versions-install').textContent=t(value.manualInstall?(value.path?'打开安装包':'下载并打开安装包'):'切换版本并重启');
}
async function loadUpdateVersions(force=false){
  const state=updateVersionsState;
  if(typeof api.updateVersions!=='function'||state.loading||state.selecting||updateCacheBusy()||updateCacheState.deleting||state.value&&!force)return;
  const previousAsset=updateVersionAsset();let reselect=false;
  state.loading=true;state.error='';renderUpdateVersions();
  try{
    state.value=await api.updateVersions({action:'list'});
    if(state.version){const asset=updateVersionRelease()?.assets?.find(asset=>asset.name===previousAsset?.name);state.candidateId='';if(asset){state.assetId=asset.id;reselect=true;}else{state.version='';state.assetId='';}}
  }
  catch(error){state.error=error.message;}
  finally{state.loading=false;renderUpdateVersions();}
  if(reselect)await selectUpdateVersion();
}
async function selectUpdateVersion(){
  const state=updateVersionsState;if(updateCacheBusy()||updateCacheState.deleting||state.selecting||!updateVersionAsset())return;
  state.selecting=true;state.error='';state.candidateId='';updateBusy=true;renderUpdate();
  try{const value=await api.updateVersions({action:'select',id:state.assetId});state.candidateId=value.candidateId;await refresh();}
  catch(error){state.error=error.message;}
  finally{state.selecting=false;updateBusy=false;renderUpdate();}
}
$('update-versions-channel').onchange=()=>{const state=updateVersionsState;state.filter=$('update-versions-channel').value;if(state.version&&state.filter!=='all'&&updateVersionRelease()?.channel!==state.filter){state.version='';state.assetId='';state.candidateId='';}renderUpdateVersions();};
$('update-versions-version').onchange=()=>{const state=updateVersionsState;state.version=$('update-versions-version').value;const assets=updateVersionRelease()?.assets||[];state.assetId=(assets.find(asset=>asset.format==='zip')||assets[0])?.id||'';if(state.assetId)return selectUpdateVersion();renderUpdateVersions();};
$('update-versions-asset').onchange=()=>{updateVersionsState.assetId=$('update-versions-asset').value;return selectUpdateVersion();};
$('update-versions-refresh').onclick=()=>loadUpdateVersions(true);
$('update-versions-download').onclick=async()=>{
  if(updateCacheBusy()||updateCacheState.deleting||!updateVersionsState.candidateId||updateVersionsState.candidateId!==snapshot?.update?.candidateId)return;
  updateBusy=true;renderUpdate();
  try{await api.downloadUpdate({candidateId:updateVersionsState.candidateId});await refresh();}
  catch(error){feedback(error.message,true);}
  finally{updateBusy=false;updateCacheState.stale=true;renderUpdate();}
};
$('update-versions-install').onclick=()=>{if(updateVersionsState.candidateId&&updateVersionsState.candidateId===snapshot?.update?.candidateId)return $('install-update').onclick();};
document.querySelectorAll('[data-maintenance-tab]').forEach(button=>button.addEventListener('click',()=>{activeMaintenanceTab=button.dataset.maintenanceTab;if(activeMaintenanceTab==='updates'){loadUpdateCache();loadUpdateVersions();}}));
function renderUpdateBanner(value){
  if(!value)return;
  const banner=$('update-banner'),hidden=value.state!=='available'||!!value.selected||activeTab==='advanced';
  if(banner.hidden!==hidden)banner.hidden=hidden;
}
function renderUpdate(){
  const value=snapshot?.update;if(!value)return;
  const busy=['downloading','preparing','restarting'].includes(value.state)||updateBusy||updateCacheState.deleting;
  updateChannel??=value.channel||(value.current.includes('-')?'preview':'stable');
  $('update-channel').value=updateChannel;
  $('update-channel').disabled=busy||value.state==='unsupported';
  $('update-version').textContent=t('当前版本：')+value.current+(value.version?' → '+value.version:'');
  $('update-state').textContent=(value.canInstall===false?t('Test 版支持下载和缓存管理，请手动安装所选版本。')+'\n':'')+(value.selected&&value.state==='available'?t('已选择安装版本。'):value.message?t(value.message):t(value.skipped?'已跳过此版本。手动检查仍可更新。':value.selected&&!value.manualInstall&&value.state==='downloaded'?'所选安装包已校验并缓存，点击“切换版本并重启”完成安装。当前版本仍在运行。':value.manualRelease&&value.state==='available'?'此版本缺少签名的 Linux 更新包信息，请从官方发布页手动安装。':updateMessages[value.state]||''))+(value.path?'\n'+value.path:'');
  $('update-badge').hidden=value.state!=='available'||!!value.selected;
  renderUpdateBanner(value);
  $('update-banner').textContent=t('发现新版本，点击查看：')+(value.version||'');
  $('check-update').disabled=busy||value.state==='checking'||value.state==='unsupported';
  $('skip-update').hidden=value.state!=='available'||value.skipped===true||!!value.selected;
  $('skip-update').disabled=busy||value.state==='checking';
  $('install-update').hidden=value.canInstall===false||!value.version||value.selected||['current','unsupported','downloaded','installer-handoff','manual-release'].includes(value.state);
  $('install-update').textContent=t(value.manualRelease?'打开官方发布页':value.manualInstall?'下载所选版本':value.intent==='return-stable'?'返回稳定版并重启':value.intent==='opt-in-preview'?'安装预览版并重启':'更新并重启');
  $('install-update').disabled=busy||value.state==='checking';
  $('update-notes').hidden=!value.notes;$('update-notes').textContent=value.notes||'';
  $('update-progress').hidden=value.state!=='downloading';
  $('update-progress').value=value.total?100*value.received/value.total:0;
  let result=snapshot.updateResult;
  // A successful record describes the app that was installed at that time.
  // Manual app replacement preserves this data file, so an old success cannot
  // claim that the newly deployed binary is still that older release.
  if(result?.state==='updated'&&result.version!==value.current)result=null;
  $('update-result').hidden=!result;
  $('update-result').textContent=result?(result.state==='updated'?t('已更新到 ')+result.version:result.recovered?t('上次更新未完成，已恢复原版本。')+' '+t(result.message):t('更新恢复未完成，请查看数据目录中的 desktop-update.log。')):'';
  if(busy){
    $('settings').inert=true;
    for(const id of ['start','stop','choose-data','install-cloudflared'])$(id).disabled=true;
  }else $('settings').inert=false;
  const cacheSnapshot=JSON.stringify([value.state,value.path]);
  if(updateCacheSnapshot!==undefined&&updateCacheSnapshot!==cacheSnapshot&&['downloading','preparing','restarting','downloaded','installer-handoff','error'].includes(value.state))updateCacheState.stale=true;
  updateCacheSnapshot=cacheSnapshot;
  renderUpdateCache();
  renderUpdateVersions();
  if(updateCacheVisible()){if(updateCacheState.stale)loadUpdateCache();if(!updateVersionsState.value&&!updateVersionsState.error)loadUpdateVersions();}
}
async function checkUpdateChannel(){
  if(updateBusy||updateCacheState.deleting)return;
  updateChannel=$('update-channel').value;
  updateBusy=true;renderUpdate();
  try{await api.checkUpdate({channel:updateChannel});await refresh();}
  catch(error){feedback(error.message,true);}
  finally{updateBusy=false;renderUpdate();}
}
$('check-update').onclick=checkUpdateChannel;
$('update-channel').onchange=checkUpdateChannel;
$('skip-update').onclick=async()=>{
  if(updateBusy||updateCacheState.deleting)return;
  updateBusy=true;renderUpdate();
  try{await api.skipUpdate();await refresh();}
  catch(error){feedback(error.message,true);}
  finally{updateBusy=false;renderUpdate();}
};
$('install-update').onclick=async()=>{
  if(updateBusy||updateCacheState.deleting)return;
  if(dirty||devicesDirty||networkApplying||editedConnection&&connectionEdited(editedConnection)){feedback('请先保存配置，再更新应用。',true);return;}
  if(cloudflaredBusy||startPending||$('save').disabled||busyActions.size){feedback('请等待当前操作完成后再更新。',true);return;}
  updateBusy=true;renderUpdate();
  try{await api.installUpdate({candidateId:snapshot?.update?.candidateId});await refresh();}catch(error){feedback(error.message,true);}
  finally{updateBusy=false;updateCacheState.stale=true;renderUpdate();}
};
$('update-releases').onclick=()=>api.open('releases').catch(error=>feedback(error.message,true));

let devicesState=null,devicesDirty=false,devicesBusy=false;
function renderTransferTable(container,data){
  if(!data.sessions.length){container.textContent=t('暂无会话传输记录。');return;}
  const total=document.createElement('p');
  total.className='transfer-total';
  total.textContent=t('累计传输 {size}').replace('{size}',updateCacheSize(data.totalBytes));
  if(Number.isFinite(data.totalReusedBytes))total.textContent+=' · '+t('缓存复用')+' '+updateCacheSize(data.totalReusedBytes);
  const note=document.createElement('p');
  note.className='transfer-total';
  note.textContent=t('统计网关发送的会话数据，重复传输会累加。实际占用请查看设备的存储空间。');
  const viewport=document.createElement('div'),table=document.createElement('table');
  viewport.className='transfer-table-scroll';viewport.tabIndex=0;
  viewport.setAttribute('role','region');viewport.setAttribute('aria-label',t('传输用量'));
  const header=table.createTHead().insertRow();
  for(const name of ['Agent 平台与连接方式','累计传输','聊天名称']){
    const cell=document.createElement('th');cell.scope='col';cell.textContent=t(name);header.append(cell);
  }
  const providers={codex:'Codex',claude:'Claude',deepseek:'DeepSeek',zcode:'ZCode',antigravity:'Antigravity'};
  const methods={app:'APP',cli:'CLI',ide:'IDE',code:'Code',cowork:'Cowork'};
  const body=table.createTBody();
  for(const item of data.sessions){
    const row=body.insertRow(),source=row.insertCell(),bytes=row.insertCell(),chat=row.insertCell();
    const family=item.provider.split(':')[0],method=methods[item.method];
    let host=item.hostLabel||item.host;
    if(host==='local')host=family==='codex'||item.hostLabel||method?t('此电脑'):'';
    else if(host==='此电脑')host=t('此电脑');
    source.textContent=[providers[family]||family,method,host].filter(Boolean).join(' · ');
    source.title=source.textContent;bytes.textContent=updateCacheSize(item.bytes);
    bytes.title=Number(item.bytes).toLocaleString(BridgeI18n.locale())+' B';
    chat.textContent=item.title||item.sessionId;chat.title=chat.textContent;
  }
  viewport.append(table);container.replaceChildren(total,note,viewport);
}
function devicePolicy(){
  const lines=id=>$(id).value.split('\n').map(value=>value.trim()).filter(Boolean);
  return {allowlistEnabled:$('allowlist-enabled').checked,allowlist:lines('ip-allowlist'),blocklist:lines('ip-blocklist'),trustedProxies:lines('trusted-proxies')};
}
function renderDevices(value){
  devicesState=value;
  if(!devicesDirty){
    $('allowlist-enabled').checked=value.policy.allowlistEnabled;
    for(const [id,key] of [['ip-allowlist','allowlist'],['ip-blocklist','blocklist'],['trusted-proxies','trustedProxies']])input(id,value.policy[key].join('\n'));
  }
  $('auto-blocks').replaceChildren();
  if(!value.autoBlocks?.length)$('auto-blocks').textContent=t('暂无自动封禁的 IP。');
  for(const block of value.autoBlocks||[]){
    const row=document.createElement('div');row.className='device-row';
    const text=document.createElement('p');text.textContent=block.ip+' · '+new Date(block.blockedAt*1000).toLocaleString(BridgeI18n.locale());
    const button=document.createElement('button');button.type='button';button.textContent=t('解除封禁并重置次数');button.disabled=devicesBusy;
    button.onclick=()=>{if(devicesDirty){feedback(t('请先保存 IP 规则。'),true);return;}return changeDevices({action:'unblock',ip:block.ip});};row.append(text,button);$('auto-blocks').append(row);
  }
  if(!devicesBusy&&$('device-list').querySelector('.device-rename'))return;
  $('device-list').replaceChildren();
  if(!value.sessions.length)$('device-list').textContent=t('暂无有效登录记录。');
  const date=value=>new Date(value*1000).toLocaleString(BridgeI18n.locale());
  for(const session of value.sessions){
    const row=document.createElement('div');row.className='device-row';
    const address=document.createElement('strong');address.textContent=session.name?session.name+'（'+session.ip+'）':session.ip;
    const browser=document.createElement('p'),info=session.clientInfo||{};
    browser.textContent=[session.trustedDevice?t('已绑定手机'):'',info.kind==='app'?t('手机 App'):info.browser?[info.browser,info.browserVersion].filter(Boolean).join(' '):t('浏览器'),
      info.model,[info.platform,info.osVersion].filter(Boolean).join(' '),
      info.appVersion?'v'+info.appVersion+(info.build?' ('+info.build+')':''):''].filter(Boolean).join(' · ');
    const detail=document.createElement('p');detail.className='hint';
    detail.textContent=t(session.source==='proxy'?'代理 IP（未提供客户端地址）':session.source==='forwarded'?'经可信代理转发':'直连地址')+' · '+t('登录时间：')+date(session.created)+' · '+t('最近访问：')+date(session.lastSeen)+' · '+t('有效期至：')+(session.expires?date(session.expires):t('不自动过期'));
    const actions=document.createElement('div');actions.className='actions';
    for(const [label,action] of [['重命名','rename'],['撤销登录','revoke'],['封禁此 IP','block'],['加入白名单','allow']]){
      const button=document.createElement('button');button.type='button';button.textContent=t(action==='revoke'&&session.trustedDevice?'解除绑定':label);button.disabled=devicesBusy;
      button.onclick=()=>{
        if(action==='allow'){
          input('ip-allowlist',[...new Set([...devicePolicy().allowlist,session.ip])].join('\n'));
          devicesDirty=true;$('device-feedback').textContent=t('白名单有未保存的修改。');return;
        }
        if(devicesDirty){feedback(t('请先保存 IP 规则。'),true);return;}
        if(action==='rename'){
          const existing=$('device-list').querySelector('.device-rename input');
          if(existing){existing.focus();return;}
          const form=document.createElement('form'),name=document.createElement('input'),save=document.createElement('button'),cancel=document.createElement('button');
          form.className='device-rename';name.type='text';name.value=session.name||'';name.maxLength=80;
          name.setAttribute('aria-label',t('设备名称'));name.placeholder=t('留空则显示 IP');
          save.type='submit';save.textContent=t('保存名称');cancel.type='button';cancel.textContent=t('取消');
          button.disabled=true;
          cancel.onclick=()=>{form.remove();button.disabled=false;button.focus();};
          form.onsubmit=event=>{
            event.preventDefault();
            if(devicesDirty){feedback(t('请先保存 IP 规则。'),true);return;}
            const value=name.value;form.remove();return changeDevices({action:'rename',id:session.id,name:value});
          };
          form.append(name,save,cancel);actions.after(form);name.focus();name.select();return;
        }
        return changeDevices({action,id:session.id});
      };
      actions.append(button);
    }
    const usage=document.createElement('details'),summary=document.createElement('summary'),totals=document.createElement('div');
    usage.className='device-transfer';
    summary.textContent=t('传输用量');
    usage.append(summary,totals);
    usage.ontoggle=async()=>{
      if(!usage.open)return;
      totals.textContent=t('正在读取…');
      try{
        const data=await api.devices({action:'usage',id:session.id});
        if(!usage.isConnected||!usage.open)return;
        renderTransferTable(totals,data);
      }catch(error){totals.textContent=error.message;}
    };
    row.append(address,browser,detail,actions,usage);$('device-list').append(row);
  }
}
async function loadDevices(){
  if(devicesBusy)return;
  devicesBusy=true;$('refresh-devices').disabled=true;$('device-policy').inert=true;
  try{renderDevices(await api.devices({action:'list'}));}
  catch(error){feedback(error.message,true);}
  finally{devicesBusy=false;$('refresh-devices').disabled=false;$('device-policy').inert=false;$('save-device-policy').disabled=!devicesState;if(devicesState)renderDevices(devicesState);}
}
async function changeDevices(payload){
  if(devicesBusy)return;
  devicesBusy=true;busyActions.add('devices');$('device-policy').inert=true;$('refresh-devices').disabled=true;
  if(devicesState)renderDevices(devicesState);
  try{
    const value=await api.devices(payload);
    devicesDirty=false;renderDevices(value);
    $('device-feedback').textContent=t(payload.action==='save'?'IP 规则已保存并生效。':payload.action==='block'?'IP 已封禁，关联登录已撤销。':payload.action==='unblock'?'IP 已解封，剩余尝试次数已重置。':payload.action==='rename'?'设备名称已保存。':'登录已撤销。');
  }catch(error){feedback(error.message,true);}
  finally{devicesBusy=false;busyActions.delete('devices');$('device-policy').inert=false;$('refresh-devices').disabled=false;if(devicesState)renderDevices(devicesState);}
}
$('refresh-devices').onclick=loadDevices;
$('device-policy').oninput=$('device-policy').onchange=()=>{devicesDirty=true;$('device-feedback').textContent=t('IP 规则有未保存的修改。');};
$('device-policy').onsubmit=event=>{event.preventDefault();return changeDevices({action:'save',policy:devicePolicy()});};

const claudeCliAccessPanel=typeof CliAccessPanel==='undefined'?null:new CliAccessPanel({root:$('cli-access-claude-content'),provider:'claude',read:()=>api.cliAccess({action:'list'}),request:value=>api.cliAccess(value)});
document.addEventListener('bridge-client-config',event=>{if(event.detail==='deepseek')harnessPanel?.refresh();claudeCliAccessPanel?.clear();if(event.detail==='claude'&&!$('cli-access-claude-content').hidden)claudeCliAccessPanel?.refresh();});
let codexAccountEntry='desktop';
document.addEventListener('bridge-client-config',event=>{const next=event.detail?.startsWith('codex:')?event.detail:'desktop';if(codexAccountEntry!==next){codexAccountEntry=next;accountsPanel?.clear();accountsPanel?.resetForm();}if(event.detail==='codex'||next!=='desktop')accountsPanel?.refresh();});
const accountsPanel=typeof AccountsPanel==='undefined'?null:new AccountsPanel({root:$('accounts-content'),desktop:true,configurationPlaceholder:codexPathExample,read:force=>api.accounts({entry:codexAccountEntry,action:'list',resetForecast:accountsPanel?.visible()&&accountsPanel?.value?.resetDynamicEnabled?(force?'refresh':true):false}),request:value=>api.accounts({...value,entry:codexAccountEntry})});
if(accountsPanel&&quotaContinuationSetting)accountsPanel.desktopRuntime?.after(quotaContinuationSetting);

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
  caption.dataset.i18n='运行环境';caption.textContent=t('运行环境');label.append(caption,select);wrapper.append(label,root);localRoot.before(wrapper);
  const request=value=>api.cliAccess({action:'wslAccounts',provider,entry:select.value,operation:value.action,...Object.fromEntries(Object.entries(value).filter(([key])=>key!=='action'))});
  const panel=new WslAccountsPanel({root,provider,desktop:true,read:entry=>api.cliAccess({action:'wslAccounts',provider,entry,operation:'list'}),request});
  const localPanel=provider==='codex'?accountsPanel:desktopConnections?.accountPanels?.claude;
  if(localPanel){const visible=localPanel.visible.bind(localPanel);localPanel.visible=()=>!localRoot.hidden&&visible();}
  const localCli=provider==='codex'?null:$('cli-access-claude-content');
  let selectedWsl=false;
  const choose=()=>{const local=select.value==='local',returning=local&&selectedWsl;selectedWsl=!local;localRoot.hidden=!local;if(localCli)localCli.hidden=!local;if(local){panel.clear();if(returning){localPanel?.refresh();if(localCli&&!localCli.hidden)(provider==='claude'?claudeCliAccessPanel:null)?.refresh();}}else {(provider==='claude'?claudeCliAccessPanel:null)?.clear();if(localPanel){if(localPanel.clear)localPanel.clear();else{localPanel.generation++;localPanel.modelsRevision++;localPanel.loading=false;localPanel.busy=false;localPanel.closeEditor?.();clearTimeout(localPanel.timer);}}panel.select(select.value);}};
  let revision=0;
  const load=async()=>{const current=++revision;try{const value=await api.cliAccess({action:'wslAccounts',provider,operation:'environments'});if(current!==revision)return;const previous=select.value||'local';select.replaceChildren(new Option(t('此电脑'),'local'),...(value.environments||[]).map(row=>new Option([row.label||row.distribution,row.user,row.configDir].filter(Boolean).join(' · '),row.id)));select.value=[...select.options].some(row=>row.value===previous)?previous:'local';label.hidden=!(value.environments||[]).length;choose();}catch(error){if(current===revision){label.hidden=true;select.replaceChildren(new Option(t('此电脑'),'local'));choose();}}};
  select.onchange=choose;select.append(new Option(t('此电脑'),'local'));root.hidden=true;label.hidden=true;wslAccountScopes.push({provider,panel,load,loadVisible(){if(activeTab==='accounts'&&!localRoot.closest('[data-client-config]')?.classList.contains('client-config-hidden'))return load();}});
}
}
if(api.platform==='win32')window.loadWslAccounts().then(()=>{createWslAccountScopes();if(activeTab==='accounts')for(const scope of wslAccountScopes)scope.loadVisible();}).catch(error=>feedback(error.message,true));
document.addEventListener('bridge-client-config',event=>{if(api.platform==='win32'&&typeof WslAccountsPanel!=='undefined')createWslAccountScopes();for(const scope of wslAccountScopes){scope.panel.clear();scope.loadVisible();}});
