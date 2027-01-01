'use strict';
let composerToolbar;
let historyTransferRequested=false;
// Capture once and remove the bearer fragment before any API request or chat routing.
function takePairingToken(){
  if(!location.hash.startsWith('#pair='))return null;
  const params=new URLSearchParams(location.hash.slice(1));
  const token=params.get('pair');
  historyTransferRequested=params.get('transfer')==='local';
  history.replaceState(null,'',location.pathname+location.search);
  return token;
}
let initialPairingToken=takePairingToken();
const $ = id => document.getElementById(id),t=BridgeI18n.t;
let csrf='', currentId=null, state=null, listOffset=0, listQuery='', approvalStamp='', sending=false;
let claudeCliAccessPanel=null;
let currentHost='local', listRows=[], listGeneration=0, listHasMore=false, listArchived=false, listSource='all', availableSources=[], listRenderStamp='';
let listComplete=false, listReadFinished=false, listIdentity='', listFilterKey='';
dismissibleChatNotice($('notice'),()=>JSON.stringify([listIdentity,currentHost,currentId]));
const composerDrafts=typeof ComposerDrafts==='function'?new ComposerDrafts():null;
let codexQuotes=null;
let draftGateway='',codexDraftScope=null,codexDraftTouched=false,restoringComposer=false,codexActiveAccountId;const codexProvisionalDrafts=new Map();
let listHostIds=[];
let sourceFilterStamp='';
let chatTimeline=null,reconnectFailure=null;
const dismissedHostFaults=new Map();
let codexReceipts;
const sessionActivity=new SessionActivity();
const recentInteractions=new Map();
function bumpRecency(id,host,at=Date.now()){
  const key=chatKey(id,host);recentInteractions.set(key,Math.max(at,recentInteractions.get(key)||0));
  const row=listRows.find(row=>row.id===id&&row.host===host);
  if(row&&at>row.recency){row.recency=at;listRows.sort((a,b)=>b.recency-a.recency);renderList();}
}
let activityWatch,activityScope='',listWatch,listWatchEntry;
const fastModeControl=new FastModeControl({root:$('fast-mode-control'),input:$('fast-mode-enabled')});
let modelRequest=0,modelTarget=null,modelSaving=false,modelScope='',modelIdentityInvalid=false,modelSelectionRevision=0;
function modelScopeKey(){return JSON.stringify([listIdentity,currentId,currentHost,state?.provider,state?.modelCatalogIdentity||'']);}
async function goalAction(action,payload) {
  const id=currentId,host=currentHost;
  const result=await api(sessionUrl(id,'goal/'+action,host),payload);
  if(!result.confirmed)throw Error('目标操作结果尚未确认，请查看目标状态');
  if(currentId===id&&currentHost===host){state={...state,goal:action==='cancel'?null:(result.result?.goal||result.result)};renderCodexWorkModes();}
  toast(action==='cancel'?'目标已关闭':action==='edit'?'目标已修改，保持暂停':payload.status==='paused'?'目标已暂停':'目标已恢复');
}
const workModes=new WorkModes({select:$('work-mode'),hint:$('mode-hint'),goalRoot:$('goal-state'),goalToggle:$('goal-toggle'),newId:uuid,
  onCancel:payload=>goalAction('cancel',payload),onStatus:payload=>goalAction('status',payload),onEdit:payload=>goalAction('edit',payload)});
window.addEventListener('focus',()=>{if(!$('app').hidden)accountsPanel?.refresh();});

// The account-page switch uses gateway state shared with desktop and mobile.
let quotaContinuationToggle=null;
if($('quota-continue-enabled')){
  const toggle=quotaContinuationToggle=new QuotaContinuationToggle({input:$('quota-continue-enabled'),error:$('quota-continue-error'),status:$('quota-continue-status'),
    tasks:$('quota-continue-tasks'),exclude:(threadId,excluded)=>api('/api/quota-continuation',{threadId,excluded}),
    read:()=>api('/api/quota-continuation'),write:enabled=>api('/api/quota-continuation',{enabled}),
    visible:()=>!document.hidden&&!$('app').hidden&&$('accounts-dialog').open&&!$('quota-continue-setting').hidden&&!window.BridgeSharedRelay});
  document.addEventListener('bridge-authenticated',()=>toggle.refresh());
  document.addEventListener('visibilitychange',()=>toggle.refresh());
  window.addEventListener('focus',()=>toggle.refresh());
  window.BridgeUpdates?.listen({kind:'quota-continuation'},()=>toggle.refresh(),{active:()=>toggle.visible()});
}
function chatKey(id=currentId,host=currentHost){return host+'|'+id;}
function sessionUrl(id,action='',host=currentHost){const path='/api/sessions/'+(window.OfflineChatReader?.enabled?encodeURIComponent(id):id)+(action?'/'+action:'')+'?host='+encodeURIComponent(host);return window.BridgeRelayURL?.(path)||path;}
function hostUrl(path,host=currentHost){const value=/^\/api\/sessions\/[0-9a-f-]{36}/.test(path)&&!/[?&]host=/.test(path)?path+(path.includes('?')?'&':'?')+'host='+encodeURIComponent(host):path;return window.BridgeRelayURL?.(value)||value;}
let listLoading=0;
let modelCatalogGeneration=0;const modelCatalogs=new Map();let catalogData={models:null,skills:null};let catalogResults={models:null,skills:null};let catalogTasks={models:null,skills:null};let selectedSkills=new Set(),invalidSkills=new Set(),skillIndex=new Map(),skillTotal=0,skillPages=[],skillQuery={q:'',offset:0,limit:200},skillSearchTimer,skillRequest=0;
function el(tag,cls,text){const node=document.createElement(tag);if(cls)node.className=cls;if(text!==undefined)node.textContent=text;return node;}
function toast(text){
  if(window.BridgePageLifecycle?.cancelled(text))return;
  if(typeof text?.message==='string')text=text.message;
  const original=$('toast'),dialog=[...document.querySelectorAll('dialog[open]')].filter(node=>!node.inert).at(-1);
  clearTimeout(toast.timer);if(toast.active&&toast.active!==original)toast.active.remove();original.hidden=true;
  const node=dialog?document.createElement('div'):original;
  if(dialog){node.className=original.className;node.setAttribute('role','status');dialog.append(node);}
  node.textContent=t(text);node.hidden=false;toast.active=node;
  toast.timer=setTimeout(()=>{if(node===original)node.hidden=true;else node.remove();},4200);
}
function renderHostErrors(hosts){
  const root=$('host-errors'),gateway=(window.BridgeRelayBase||location.origin||'')+'|';
  const active=new Set(hosts.map(host=>gateway+(host.host||host.label)));
  for(const key of dismissedHostFaults.keys())if(key.startsWith(gateway)&&!active.has(key))dismissedHostFaults.delete(key);
  root.replaceChildren();
  for(const host of hosts){
    const key=gateway+(host.host||host.label),fault=String(host.error||'');
    if(dismissedHostFaults.get(key)===fault)continue;
    const row=el('div','host-error-row');row.append(el('span','',host.label+'：'+fault));
    const retry=el('button','plain',t('重试'));retry.type='button';
    retry.onclick=()=>listSync.update(true);row.append(retry);
    const close=el('button','plain','×');close.type='button';close.setAttribute('aria-label',t('关闭连接错误'));
    close.onclick=()=>{dismissedHostFaults.set(key,fault);row.remove();root.hidden=!root.childElementCount;};
    row.append(close);root.append(row);
  }
  root.hidden=!root.childElementCount;
}
function clearListSnapshot(){
  clientNavigation.listBookmark=null;
  clientNavigation.listVisit=(clientNavigation.listVisit||0)+1;
  clientNavigation.listReadDone=false;
  activityWatch?.();activityWatch=null;activityScope='';
  browserNavigation.invalidate();
  for(let i=sessionStorage.length-1;i>=0;i--){const key=sessionStorage.key(i);if(key?.startsWith('codex-list-v1:')||key?.startsWith('desktop-list-v1:'))sessionStorage.removeItem(key);}
  for(let i=(window.BridgeLocalStateStorage||localStorage).length-1;i>=0;i--){const key=(window.BridgeLocalStateStorage||localStorage).key(i);if(key?.startsWith('codex-list-v1:')||key?.startsWith('desktop-list-v1:'))(window.BridgeLocalStateStorage||localStorage).removeItem(key);}
  window.BridgeHotOffline?.forgetCloud();
  listIdentity='';listFilterKey='';listHostIds=[];listRows=[];listOffset=0;listHasMore=false;listComplete=false;listReadFinished=false;availableSources=[];listRenderStamp='';listGeneration++;
}
function authLost(reason){void window.BridgeChatSyncCache?.suspend(['revoked','expired','loggedOut'].includes(reason)?reason:'unknownRejected');hideWebhookUrl();clearListSnapshot();if(!$('app').hidden)document.dispatchEvent(new Event('bridge-auth-lost'));showLogin();}
async function api(path,body,signal,authCurrent,onlineOnly=false,chatRead,{optional=false}={}){
  if(globalThis.window?.OfflineChatReader?.cold||!onlineOnly&&globalThis.window?.OfflineChatReader?.enabled)return globalThis.window.OfflineChatReader.request(path,body);
  const selected=body===undefined&&!!chatRead;
  const trace=selected?globalThis.window?.BridgeReadDiagnostics?.request(chatRead):null;
  const navigation=body===undefined||path==='/api/activity'?globalThis.window?.BridgePageLifecycle?.read(signal,selected):null;
  if(navigation)signal=navigation.signal;
  const wait=operation=>navigation?.wait?navigation.wait(operation):operation;
  const action=body!==undefined&&typeof path==='string'&&/\/(?:send|respond|stop|stop-task|continue-task|delivery|side-chat|create-side-chat|goal\/cancel)$/.test(path.split('?')[0]);
  const release=selected||action?globalThis.window?.BridgePageLifecycle?.prioritize?.():null;
  try{
    navigation?.check();
    const options={signal,credentials:'same-origin',cache:'no-store',headers:{}};
    if(body!==undefined){options.method='POST';options.headers={'Content-Type':'application/json','X-CSRF-Token':csrf};options.body=JSON.stringify(body);}
    let response;
    trace?.('fetch');
    try{response=await wait(fetch(hostUrl(path),options));}
    catch(error){
      navigation?.check();
      if(!optional&&!signal?.aborted&&error.name!=='AbortError'){
        trace?.('failed');
        globalThis.window?.BridgeChatSyncCache?.requireValidation();globalThis.window?.BridgeMobileHandoff?.unreachable();
        if(!onlineOnly&&globalThis.window?.BridgeHotOffline?.fallback){const value=await globalThis.window.BridgeHotOffline.fallback(path,body,signal,error);navigation?.check();trace?.('fallback');return value;}
      }
      throw error;
    }
    navigation?.check();
    trace?.('headers',response.status);
    if(!optional&&[502,503,504,522,523,524,530].includes(response.status)){
      const fallback=globalThis.window?.BridgeHotOffline?.fallback;
      if(!onlineOnly&&fallback){const value=await fallback(path,body,signal,Object.assign(Error(t('请求失败')),{status:response.status}));navigation?.check();trace?.('fallback');return value;}
      if(path==='/api/auth'||!fallback)globalThis.window?.BridgeMobileHandoff?.unreachable();
    }
    let data;
    try{data=await wait(response.json());}catch(error){navigation?.check();trace?.('decode-failed',response.status);throw Object.assign(error,{status:response.status});}
    navigation?.check();
    trace?.('decoded',response.status);
    if(path==='/api/auth'&&response.ok&&data?.deviceProof&&globalThis.window?.BridgeDevice){
      data=await window.BridgeDevice.authenticate(data,async()=>{
        const verified=await fetch(hostUrl(path),options);
        if(!verified.ok)throw Object.assign(Error(t('请求失败')),{status:verified.status});
        return verified.json();
      });
      navigation?.check();
    }
    if(!response.ok){
      if(response.status===401&&data.authStatus==='unknownRejected'&&body!==undefined&&csrf
          &&(globalThis.window?.BridgeDirect||globalThis.window?.BridgeDevice?.protocols)){
        // A gateway restart can invalidate just the proof. Recheck the session
        // once before clearing drafts and navigation. Never repeat the write.
        const check=await fetch(hostUrl('/api/auth'),{signal,credentials:'same-origin',cache:'no-store'});
        const current=check.ok&&await check.json();
        if(current?.authenticated&&current.csrf===options.headers['X-CSRF-Token']){
          throw Object.assign(Error(t('连接已恢复，请先检查刚才的操作结果。')),{status:409,code:'device_proof_changed'});
        }
      }
      if((response.status===401||data.authStatus==='revoked'||onlineOnly&&response.status===403&&['expired','unknownRejected'].includes(data.authStatus))&&(!authCurrent||authCurrent()))authLost(data.authStatus);
      throw Object.assign(Error(data.error||t('请求失败')),{loginStatus:data.loginStatus,status:response.status,code:data.code});
    }
    return data;
  }catch(error){
    trace?.(error?.code==='chat_read_timeout'?'timeout':signal?.aborted?'cancelled':error?.status?'http-error':'failed',error?.status);
    throw error;
  }finally{release?.();navigation?.release();}
}
const workbench=window.BridgeWorkbench=new Workbench({chat:$('chat'),request:api,csrf:()=>csrf,notify:toast,onUnauthorized:authLost,openChat,composer:$('message'),onReference:()=>window.BridgePresentation?.openChat()});
// Account quota is shared display data; automatic continuation has its own fresh preflight.
let codexQuotaDialog=null,codexBalanceDialog=null;
function codexOfflineReadRoute(){
  return currentId&&currentHost?{provider:'codex',host:currentHost,session:currentId}:null;
}
function openCodexOfflineRead(kind){
  const route=codexOfflineReadRoute();
  return window.BridgeOfflineReads?.open(route,kind,()=>
    !$('app').hidden&&$('app').classList.contains('chat-open')&&currentId===route.session&&currentHost===route.host&&isCodexClient(clientNavigation.provider),()=>state?.draftAccountIdentity);
}
function renderCodexOfflineQuota(){
  const route=codexOfflineReadRoute(),reads=window.BridgeOfflineReads;
  if(!route||!reads?.active()||$('app').hidden||!$('app').classList.contains('chat-open')||!isCodexClient(clientNavigation.provider))return;
  const groups=reads.snapshot(route,state?.draftAccountIdentity)?.quota?.value?.groups||[];
  codexQuota.root.hidden=codexQuota.root.disabled=!QuotaDisplay.hasReadings([],{groups});
  QuotaDisplay.renderTool(codexQuota.root,QuotaDisplay.accountWindows({visible:true,limits:groups}),{stale:!!groups.length});
}
const codexQuota=new AccountQuotaIndicator({
  open:()=>openCodexQuota(),
  context:()=>{
    if($('app').hidden||!isCodexClient(clientNavigation.provider)||!workbench.current||window.BridgeSharedRelay||window.BridgeOfflineReads?.active())return null;
    const host=workbench.current.host;
    if(host!=='local'&&!host?.startsWith('codex:'))return null;
    // openChat temporarily clears the view. Do not issue a second, ownerless account read.
    if(currentId&&(!state||currentHost!==host||state.preview))return null;
    const account=state?.draftAccountIdentity;
    return {key:JSON.stringify([listIdentity,draftGateway,host,account||null,account?null:workbench.current.id]),host,transient:!account};
  },
  visible:()=>!document.hidden&&!$('app').hidden&&$('app').classList.contains('chat-open'),
  read:(context,force)=>api('/api/account?cached='+(force?'0':'1')+(context.host==='local'?'':'&entry='+encodeURIComponent(context.host))),
  onChange:()=>{
    if(window.BridgeOfflineReads?.active())renderCodexOfflineQuota();
    else saveCodexOfflineQuota();
    if($('model-dialog').open)renderCodexQuota();
    if(codexQuotaDialog?.root.open){if(codexQuotaDialog.scope!==codexQuota.key)codexQuotaDialog.close();else renderCodexQuotaDetails();}
    if(codexBalanceDialog?.root.open&&(!codexQuota.value?.apiBalance||codexBalanceDialog.scope!==codexQuota.key))codexBalanceDialog.close();
    composerToolbar?.requestSync();
  }
});
codexQuota.root.id='quota-button';$('model-button').after(codexQuota.root);
function saveCodexOfflineQuota(){
  const reads=window.BridgeOfflineReads,value=codexQuota.value,context=codexQuota.context(),route=codexOfflineReadRoute();
  if(reads&&context&&value?.visible&&!value.apiBalance&&!codexQuota.error&&codexQuota.key===context.key&&route?.host===context.host)
    reads.save(route,state?.draftAccountIdentity,'quota',{value:{groups:value.limits||[]}},value.updatedAt);
}
function renderCodexQuota(){
  const root=$('model-quota-summary'),value=codexQuota.value;
  if(value?.apiBalance){
    const balance=el('button','tool-button',t('查看剩余额度'));
    balance.type='button';balance.onclick=openCodexQuota;root.replaceChildren(balance);return;
  }
  QuotaDisplay.summary(root,{groups:value?.visible?value.limits:[],checkedAt:value?.updatedAt,status:codexQuota.error?'stale':'ready'});
  if(codexQuota.error)root.append(el('p','error',codexQuota.error));
  if(value?.visible){const refresh=el('button','tool-button',t('刷新额度'));refresh.type='button';refresh.disabled=codexQuota.loading;refresh.onclick=()=>codexQuota.refresh(true);root.append(refresh);}
}
function renderCodexQuotaDetails(){
  const value=codexQuota.value;codexQuotaDialog.render({groups:value?.visible?value.limits:[],checkedAt:value?.updatedAt,status:codexQuota.error?'stale':'ready'},{loading:codexQuota.loading,error:codexQuota.error});
}
function openCodexQuota(){
  if(window.BridgeOfflineReads?.active())return openCodexOfflineRead('quota');
  if(codexQuota.root.hidden)return;
  if(codexQuota.value?.apiBalance){
    const context=codexQuota.context();
    if(!context||codexBalanceDialog?.root.open)return;
    const path='/api/accounts/account'+(context.host==='local'?'':'?entry='+encodeURIComponent(context.host));
    codexBalanceDialog=QuotaDisplay.openBalance(refresh=>api(path,{operation:'balance',refresh}),
      ()=>codexQuota.context()?.key===context.key&&codexQuota.value?.apiBalance);
    codexBalanceDialog.scope=context.key;return;
  }
  codexQuotaDialog ||= new QuotaDetailsDialog({refresh:()=>codexQuota.refresh(true)});codexQuotaDialog.scope=codexQuota.key;renderCodexQuotaDetails();codexQuotaDialog.show();codexQuota.refresh();
}

{
  const refresh=()=>codexQuota.refresh();
  if(workbench.tabs)new MutationObserver(refresh).observe(workbench.tabs,{childList:true});
  new MutationObserver(refresh).observe($('app'),{attributes:true,attributeFilter:['class','hidden']});
  for(const event of ['bridge-logged-out','bridge-auth-lost'])document.addEventListener(event,()=>codexQuota.clear());
  document.addEventListener('bridge-authenticated',refresh);document.addEventListener('visibilitychange',refresh);
  document.addEventListener('bridge-language',()=>codexQuota.render());window.addEventListener('focus',refresh);
}

async function sendSessionPin(identity,body,token){
  const controller=new AbortController(),timer=setTimeout(()=>controller.abort(),15000);
  try{return await api(identity.provider==='codex'?sessionUrl(identity.id,'pin',identity.host):ClientIdentity.path(identity.provider,'pin'),identity.provider==='codex'?body:{...body,sessionId:identity.id},controller.signal,()=>sessionPins.current(token));}finally{clearTimeout(timer);}
}
const sessionPins=new LocalSessionPins({newId:uuid,send:sendSessionPin,onChange:()=>{listRenderStamp='';renderList();desktopSessions.listStamp='';desktopSessions.renderList();if(listFilterKey)saveListSnapshot(listFilterKey);desktopSessions.rememberView();}});
function pinRow(row,provider='codex'){const identity={provider,id:row.id,host:row.host||'local'};return {...row,bridgePinned:sessionPins.value(identity,row.bridgePinned),pinPending:sessionPins.pending(identity)};}
const desktopSessions=new DesktopSessionsView({root:$('app'),manageUpdate:()=>clientNavigation.openManager(),pinPreferences:sessionPins,onSessionMenu:(button,row,provider)=>bindSessionMenu(button,row,provider),onOpenSessionMenu:(row,provider,button)=>getSessionMenu().show(sessionMenuContext(row,provider),{element:button}),select:$('desktop-backend'),request:api,notify:toast,csrf:()=>csrf,onUnauthorized:authLost,onSelect:provider=>{
  sharedSessionMenu?.close();if(provider!=='codex'){saveDraft();chatTimeline?.dispose();chatTimeline=null;currentId=null;state=null;renderCodexContext(null);workbench.reset();$('chat').hidden=true;$('welcome').hidden=false;$('app').classList.remove('chat-open');if(!browserNavigation.enabled())history.replaceState(null,'',location.pathname);}
}});
const clientNavigation=new ClientNavigation({view:desktopSessions,request:api,notify:toast});
clientNavigation.readIndicators=client=>{
  const codex=isCodexClient(client);
  const count=(codex?sessionActivity:desktopSessions.activity).readAll(client);
  if(codex)renderActivity();else desktopSessions.renderIndicators();
  return count;
};
const browserNavigation=new BrowserNavigation({
  read:()=>isCodexClient(clientNavigation.provider)?($('app').classList.contains('chat-open')&&currentId?{provider:'codex',id:currentId,host:currentHost}:null):(desktopSessions.isChatOpen?{provider:desktopSessions.provider,id:desktopSessions.sid,host:'local'}:null),
  restore:async(route,isCurrent=()=>true)=>{
    if($('app').hidden)return;
    document.querySelectorAll('dialog[open]').forEach(dialog=>dialog.close());
    if(!route){if(!isCodexClient(clientNavigation.provider))desktopSessions.backToList();else if($('app').classList.contains('chat-open'))$('back').click();return;}
    const auth=await api('/api/auth');
    if(!isCurrent())return;
    if(!auth.authenticated||$('app').hidden){history.replaceState(browserNavigation.entry(null),'',browserNavigation.url(null));return;}
    if(listIdentity&&listAuthIdentity(auth)!==listIdentity){browserNavigation.invalidate();return;}
    const entry=route.provider==='codex'?(isCodexEntry(route.host)?route.host:'codex'):route.provider;
    if(!clientNavigation.managementClients().some(client=>client.id===entry&&client.enabled)){
      toast('尚未启用应用，请打开应用管理。');history.replaceState(browserNavigation.entry(browserNavigation.read()),'',browserNavigation.url(browserNavigation.read()));return;
    }
    await clientNavigation.choose(entry,{activate:false});
    if(!isCurrent())return;
    if(route.provider==='codex')await openChat(route.id,route.host);
    else await desktopSessions.open(route.id);
  },onError:error=>toast(error)
});
browserNavigation.paused=true;
desktopSessions.onNavigation=()=>browserNavigation.sync();
desktopSessions.onHistoryInvalidated=()=>browserNavigation.invalidate();

let codexAccountEntry='desktop',preferredWslEntry=clientNavigation.initialHost||'',selectedCodexEntry=clientNavigation.initialHost?.startsWith('codex:')?clientNavigation.initialHost:null;
currentHost=clientNavigation.initialHost||currentHost;
function codexEntries(){return [...(clientNavigation.clients.find(row=>row.id==='codex')?.entries||[]),...clientNavigation.clients.filter(row=>row.kind==='codex-local')];}
function wslEntries(){return clientNavigation.wslSupported===true?codexEntries().filter(row=>row.kind==='wsl-cli'&&row.enabled):[];}
function accountUrl(path){return codexAccountEntry==='desktop'?path:path+(path.includes('?')?'&':'?')+'entry='+encodeURIComponent(codexAccountEntry);}
function refreshEntryAccounts(){
  const entries=codexEntries();
  codexAccountEntry=isCodexEntry(currentHost)&&entries.some(row=>row.id===currentHost)?currentHost:'desktop';
  accountsPanel?.clear();if($('accounts-dialog').open){renderAccountEntries();refreshSelectedAccounts();}
}
clientNavigation.onApplicationChange=(previous,provider,{host,loadList:readList=true}={})=>{
  if(provider==='codex'){
    selectedCodexEntry=host?.startsWith('codex:')?host:null;
    if(isCodexEntry(host))preferredWslEntry=host;
    restoreCodexFilters(host);
  }
  listGeneration++;saveDraft();if(host==='local'||isCodexEntry(host))currentHost=host;listRows=[];availableSources=[];listOffset=0;listHasMore=true;listComplete=false;listReadFinished=false;listFilterKey='';listRenderStamp='';sourceFilterStamp='';
  $('sessions').replaceChildren();$('host-errors').hidden=true;chatTimeline?.dispose();chatTimeline=null;currentId=null;state=null;renderCodexContext(null);workbench.reset();$('chat').hidden=true;$('welcome').hidden=false;$('app').classList.remove('chat-open');if(!browserNavigation.enabled())history.replaceState(null,'',location.pathname);browserNavigation.sync();
  $('new-chat').hidden=false;refreshEntryAccounts();renderSourceFilter();clientNavigation.syncReadAction?.();
  syncListWatch();syncActivity();
  if(provider==='codex'&&readList&&!$('app').hidden)return loadList(true).catch(e=>toast(e));
};
clientNavigation.onClientStates=clients=>{
  const previousSource=listSource;
  if(clientNavigation.provider==='codex'&&clientNavigation.wslSupported===true&&
     (clientNavigation.codexEntry?.startsWith('wsl:')||window.BridgeDisplayPreferences?.getList(selectedCodexEntry||'codex','source')==='wsl'))listSource='wsl';
  renderSourceFilter();
  if(previousSource!==listSource&&clientNavigation.provider==='codex'&&!$('app').hidden)loadList(true).catch(error=>toast(error));
  if(!currentId||clientNavigation.provider!=='codex')return;
  const codex=clients.find(row=>row.id==='codex'),entry=isCodexEntry(currentHost)?codexEntries().find(row=>row.id===currentHost):codex?.entries?.find(row=>row.id==='desktop')||codex;
  if(!entry?.enabled)clientNavigation.onApplicationChange('codex','codex');
  else if(currentHost==='local'&&state&&!state.connected&&!window.OfflineChatReader?.enabled&&currentAccess().source==='desktop')
    renderConnectionNotice(state,currentAccess());
};
desktopSessions.onListEnter=()=>{clientNavigation.listReadDone=false;clientNavigation.listVisit=(clientNavigation.listVisit||0)+1;if(!isCodexClient(clientNavigation.provider))desktopSessions.refresh();};
desktopSessions.onListReady=(provider,value)=>{clientNavigation.acknowledgeList(provider,value);window.BridgeChatSyncCache?.catalog?.(provider,value.sessions);window.BridgeSyncPrefetch?.list(provider,value.sessions,row=>({
  scope:window.BridgeChatSyncCache.scope(provider,'local',row.id),provider,title:row.title,url:desktopSessions.path('sync',row.id,provider),request:api
}));window.BridgeFeatures?.prefetchChat();};
async function uploadAttachment(key,id,file){const separator=key.indexOf('|'),host=key.slice(0,separator),thread=key.slice(separator+1);return ChatAttachments.uploadBinary(sessionUrl(thread,'uploads',host)+'&id='+encodeURIComponent(id)+'&name='+encodeURIComponent(file.name),file,'application/octet-stream',csrf,authLost);}
async function uploadAttachmentWithRetry(key,id,file){if(window.BridgeSharedRelay)return uploadAttachment(key,id,file);let last;for(let attempt=0;attempt<3;attempt++){try{return await uploadAttachment(key,id,file);}catch(error){last=error;if(error.name==='AbortError'||error.retryable===false||attempt===2)throw error;await new Promise(resolve=>setTimeout(resolve,400*(attempt+1)));}}if(last instanceof TypeError)last.message=t('附件上传中断，请重试');throw last;}
const attachments=new ChatAttachments({root:$('attachment-list'),button:$('attach-button'),anchor:()=>composerToolbar.anchor('attachments'),menuChoices:()=>composerToolbar.addChoices(),input:$('attachment-input'),chooseReference:()=>window.BridgeFileActions.pickReference(workbench),paste:$('message'),drop:$('composer'),preview:(key,id)=>{const at=key.indexOf('|'),host=key.slice(0,at),thread=key.slice(at+1);return hostUrl(sessionUrl(thread,'uploads/'+encodeURIComponent(id)+'/preview',host));},onDraftChange:()=>composerToolbar?.saveOfflineDraft(),onChange:()=>{if(currentId)$('send').disabled=sending||!attachments.ready()||!state||state.loadingHistory||state.activating||!currentAccess().canSend;composerToolbar?.requestSync();},thumbnail:async(key,id,file)=>{
  const separator=key.indexOf('|'),host=key.slice(0,separator),thread=key.slice(separator+1);
  const image=await attachments.thumbnailBlob(file);
  return ChatAttachments.uploadBinary(sessionUrl(thread,'uploads/'+encodeURIComponent(id)+'/thumb',host)+'&width='+image.width+'&height='+image.height,image.data,image.mime,csrf,authLost);
},upload:uploadAttachmentWithRetry});
workbench.attachReference=info=>attachments.addReference(info);
function visibleChat(){return currentId&&!workbench.isFileVisible&&!document.hidden&&window.BridgeChatForeground!==false&&$('app').classList.contains('chat-open')?chatKey():null;}
function reportVisibleChat(){
  if(document.hidden||window.BridgeChatForeground===false||$('app').hidden)return;
  const codex=isCodexClient(clientNavigation.provider);
  if(codex?(!visibleChat()||!chatTimeline||chatTimeline.cached||!chatTimeline.meta||chatTimeline.meta.loadingHistory):(!desktopSessions.visibleActivity()||!desktopSessions.state))return;
  if(codex&&chatTimeline.meta.connected){
    // A notification can bypass the list's activity refresh. Record the turn
    // actually displayed before a later list poll announces its completion.
    const latest=[...chatTimeline.rows.values()].map(value=>value.row).filter(row=>row.turnId).sort((a,b)=>a.order-b.order).at(-1);
    sessionActivity.update([{id:currentId,host:currentHost,connected:true,status:chatTimeline.meta.status,
      turnId:latest?.turnId,turnStatus:latest?.turnCompletionKnown===false?null:latest?.turnStatus}],chatKey());
    renderActivity();
  }
  clientNavigation.acknowledgeChat(codex?currentHost:'desktop:'+desktopSessions.provider,
    codex?currentId:desktopSessions.sid,codex?chatTimeline.meta.notificationRead:desktopSessions.notificationRead);
  document.dispatchEvent(new CustomEvent('bridge-chat-visible',{detail:{threadId:codex?currentId:desktopSessions.sid,host:codex?currentHost:'desktop:'+desktopSessions.provider}}));
}
desktopSessions.onDetailReady=reportVisibleChat;
window.addEventListener('focus',reportVisibleChat);
document.addEventListener('visibilitychange',reportVisibleChat);
function renderActivity(){
  for(const button of $('sessions').querySelectorAll('.session')){
    button.querySelector('.session-indicator')?.remove();const indicator=sessionActivity.indicator(chatKey(button.dataset.id,button.dataset.host));
    if(indicator){const dot=el('span','session-indicator '+indicator.kind);dot.title=t(indicator.label);dot.setAttribute('aria-label',t(indicator.label));button.querySelector('strong').prepend(dot);}
  }
  clientNavigation.syncReadAction?.();
}
function codexListEnabled(){
  if(clientNavigation.clientsKnown)return clientNavigation.managementClients().some(row=>row.enabled&&isCodexClient(row.id));
  return !Array.isArray(clientNavigation.enabledClients)||clientNavigation.enabledClients.some(isCodexClient);
}
function codexListVisible(){return codexListEnabled()&&!$('app').hidden&&isCodexClient(clientNavigation.provider)&&$('sidebar').getBoundingClientRect().width>0;}
function syncActivity(){
  const hosts=Object.create(null);
  for(const {host,id} of listRows.slice(0,500)){
    if(!hosts[host]&&Object.keys(hosts).length>=20)continue;
    const ids=hosts[host]??=[];if(ids.length<500)ids.push(id);
  }
  for(const ids of Object.values(hosts))ids.sort();
  const spec={kind:'activity',hosts};
  const scope=listRows.length?JSON.stringify([listIdentity,spec]):'';
  if(scope===activityScope)return;
  activityWatch?.();activityScope=scope;
  if(!scope)return;
  const current=()=>activityScope===scope&&!document.hidden&&codexListVisible();
  activityWatch=window.BridgeUpdates?.listen(spec,async()=>{
    const result=await api('/api/activity',{hosts},undefined,current);
    if(current()){sessionActivity.update(result.sessions,visibleChat());for(const row of result.sessions)if(row.recency)bumpRecency(row.id,row.host,row.recency);renderActivity();}
  },{active:current});
}
function syncListWatch(){
  const entry=codexListEnabled()&&isCodexClient(clientNavigation.provider)?selectedCodexEntry||'':null;
  if(entry===listWatchEntry)return;
  listWatch?.();listWatchEntry=entry;
  if(entry===null)return;
  listWatch=window.BridgeUpdates?.listen({kind:'list',provider:'codex',entry},async()=>{
    const identity=listIdentity;
    if(listLoading)await listReadDone;
    if(identity===listIdentity&&listWatchEntry===entry)return listSync.invalidate();
  },{active:codexListVisible,failed:error=>listSync.reportFailure(error)});
}
new MutationObserver(()=>window.BridgeUpdates?.sync()).observe($('app'),{attributes:true,attributeFilter:['class','hidden']});
window.addEventListener('resize',()=>window.BridgeUpdates?.sync());
for(const event of ['bridge-logged-out','bridge-auth-lost'])document.addEventListener(event,()=>window.BridgeUpdates?.suspend());
let loginStatus={attemptsRemaining:5,attemptLimit:5,blocked:false};
let rememberHours=168;
function renderLoginStatus(status=loginStatus){
  loginStatus=status||loginStatus;
  $('remember-duration').textContent=rememberHours===0?t('记住登录（不自动过期）'):
    t('记住登录（闲置 {duration}后过期）').replace('{duration}',BridgeI18n.loginDuration(rememberHours));
  $('login-attempts').textContent=loginStatus.blocked?t('此 IP 已被封禁，请在电脑网关 App 的“登录设备”中解除。'):t('剩余尝试次数：')+loginStatus.attemptsRemaining+'/'+loginStatus.attemptLimit+t('；连续输错 5 次将封禁此 IP。');
  $('login-button').disabled=loginStatus.blocked;
}
document.addEventListener('bridge-language',()=>renderLoginStatus());
function clearCodexProvisionalDrafts(){codexProvisionalDrafts.clear();for(let i=sessionStorage.length-1;i>=0;i--){const key=sessionStorage.key(i);if(key?.startsWith('draft:')||key?.startsWith('skills:'))sessionStorage.removeItem(key);}}
function showPairingRequired(auth){
  showLogin(false,auth.loginStatus);
  $('credentials').hidden=true;
  $('remember-login').parentElement.hidden=true;
  $('login-button').hidden=true;
  $('login-attempts').hidden=true;
  $('login-error').textContent=t('请使用 Bridge App 扫描电脑网关的配对二维码。');
}
let confirmationCheck;
function stopConfirmation(){
  clearTimeout(confirmationCheck);
  confirmationCheck=null;
  const panel=$('device-confirmation');
  if(panel){panel.hidden=true;$('device-check').onclick=null;$('login-button').hidden=false;}
}
function confirmPhone(auth){
  const panel=$('device-confirmation'),check=$('device-check'),hint=$('device-confirmation-hint');
  $('login').hidden=true;panel.hidden=false;
  $('device-code').textContent=auth.deviceConfirmation;
  hint.textContent=t('确认码五分钟内有效。确认后手机会自动连接，无需重新扫码。');
  $('device-login').hidden=auth.pairingOnly;
  $('device-login').onclick=()=>{stopConfirmation();showLogin(false,auth.loginStatus);};
  const verify=async()=>{
    if(check.disabled||check.onclick!==verify)return;
    clearTimeout(confirmationCheck);
    check.disabled=true;
    try{
      const next=await api('/api/auth');
      if(check.onclick!==verify)return;
      if(next.authenticated){stopConfirmation();csrf=next.csrf;return enter(next);}
      if(!next.deviceConfirmation){stopConfirmation();return startFromLink(null);}
      if($('device-code').textContent!==next.deviceConfirmation)return confirmPhone(next);
    }catch{hint.textContent=t('暂时无法连接，请检查网络后重试。');}
    finally{check.disabled=false;}
    if(check.onclick===verify)schedule();
  };
  const expires=Date.now()+300000;
  function schedule(){
    if(Date.now()>=expires){hint.textContent=t('确认码已过期，点击下方按钮重新获取。');return;}
    confirmationCheck=setTimeout(()=>document.hidden?schedule():verify(),4000);
  }
  check.onclick=verify;check.disabled=false;
  window.BridgeBootstrap?.ready();
  schedule();
}
function clearQuoteComposer(){if(typeof codexQuotes!=='undefined')codexQuotes?.reset();}
function showLogin(passwordless=false,status){codexReceipts?.clear();approvalStamp='';window.BridgeOfflineComposer?.suspend();sessionPins.suspend();renderCodexContext(null);clearQuoteComposer();if(typeof ChatTimeline!=='undefined')ChatTimeline.clearCache?.();else window.BridgeChatHistoryCache?.forget();draftGateway='';codexDraftScope=null;clearCodexProvisionalDrafts();codexActiveAccountId=undefined;window.BridgeDownloads?.clear();if(typeof codexCliAccessPanel!=='undefined')codexCliAccessPanel?.clear();claudeCliAccessPanel?.clear();if(window.BridgeCloudWeb){location.replace('/');return;}if(window.BridgeSharedRelay){location.replace((window.BridgeRelayBase||'')+'/relay/');return;}desktopSessions.clear();clientNavigation.clear?.();modelCatalogGeneration++;modelCatalogs.clear();catalogData.models=null;catalogResults.models=null;catalogTasks.models=null;workbench.reset();if(typeof accountsPanel!=='undefined')accountsPanel?.clear();chatTimeline?.dispose();chatTimeline=null;document.querySelectorAll('dialog[open]').forEach(d=>d.close());$('app').hidden=true;$('login').hidden=false;$('credentials').hidden=passwordless;$('noauth').hidden=!passwordless;$('username').required=!passwordless;$('password').value='';$('remember-login').parentElement.hidden=passwordless||BridgeHost.isNativeApp();$('login-attempts').hidden=passwordless;renderLoginStatus(status);if(window.BridgeBootstrap)window.BridgeBootstrap.ready();else $('bootstrap-status').hidden=true;}
async function start(pairingToken=null){
  if(window.OfflineChatReader?.cold){
    const archive=await window.OfflineChatReader.openArchive();
    composerToolbar.preferences.restoreOfflinePreferences();
    const language=window.BridgeNativeLanguage?.value||archive.uiLanguage;
    if(['en','zh'].includes(language)){$('phone-language').value=language;$('phone-language').onchange();}
    csrf=archive.csrf;
    return enter(archive,{preview:true});
  }
  window.BridgeBootstrap?.waitingForAuth();
  const address=new URL(location.href),passwordLogin=pairingToken===null&&address.searchParams.get('login')==='password';
  if(passwordLogin){address.searchParams.delete('login');history.replaceState(null,'',address.pathname+address.search+address.hash);}
  if(!passwordLogin&&pairingToken===null&&await window.BridgeHotOffline?.startCloud())return;
  const auth=window.BridgeBootstrap?.readAuth?await window.BridgeBootstrap.readAuth(signal=>api('/api/auth',undefined,signal)):await api('/api/auth');
  rememberHours=auth.rememberHours??168;
  const language=window.BridgeNativeLanguage?.value||auth.uiLanguage;
  if(['en','zh'].includes(language)){$('phone-language').value=language;$('phone-language').onchange();}
  if(passwordLogin&&!auth.pairingOnly){csrf=auth.csrf;showLogin(auth.passwordless,auth.loginStatus);return;}
  if(pairingToken!==null){
    try{window.BridgeBootstrap?.pairingSubmitted();const result=await api('/api/pair',{token:pairingToken});csrf=result.csrf;await enter();return;}
    catch(error){
      if(auth.authenticated){csrf=auth.csrf;await enter(auth);toast(error);}
      else if(auth.pairingOnly)showPairingRequired(auth);
      else{showLogin(auth.passwordless,auth.loginStatus);$('login-error').textContent=t(error.message);}
      return;
    }finally{pairingToken=null;}
  }
  if(!auth.authenticated&&auth.deviceConfirmation)return confirmPhone(auth);
  if(!auth.authenticated&&auth.pairingOnly)return showPairingRequired(auth);
  if(!auth.authenticated){if(auth.authStatus&&auth.authStatus!=='anonymous')void window.BridgeChatSyncCache?.suspend(auth.authStatus);clearListSnapshot();showLogin(auth.passwordless,auth.loginStatus);return;}csrf=auth.csrf;await enter(auth);
}
async function refreshComputer(verified){
  const fallback=window.BridgeDirect||window.BridgeCloudWorkbench?'':location.host;
  $('connected-computer').dataset.deviceName=verified?.computer?.name||fallback;
  $('computer-name').textContent=$('connected-computer').title=$('connected-computer').dataset.deviceName;
  try{const auth=verified?.computer?verified:await api('/api/auth');if(!auth.authenticated||$('app').hidden)return;
    const name=auth.computer?.name||fallback;$('connected-computer').dataset.deviceName=name;$('computer-name').textContent=name;
    $('connected-computer').title=[name,auth.computer?.platform,fallback].filter(Boolean).join(' · ');
  }catch{/* Older or temporarily unavailable gateways keep the connected address. */}
  finally{document.dispatchEvent(new Event('bridge-computer'));}
}
async function openHarness(){
  try{const state=await api('/api/harness');if(state.running)location.assign('/harness/');else toast(state.console==='linux'?'请在 Linux 控制台按 W 启动 Harness':'请在电脑 App 中启动 DeepSeek Harness');}
  catch(error){toast(error);}
}
$('harness-open').onclick=openHarness;
$('history-transfer-open').onclick=()=>{$('appearance-dialog').close();return window.BridgeHistoryTransfer?.open();};
$('transfer-usage').onclick=()=>window.BridgeTransferSettings?.usage(api);
$('transfer-logout').hidden=BridgeHost.isNativeApp();$('transfer-logout').onclick=()=>$('logout').click();
for(const id of ['transfer-clear','logged-out-cache'])if($(id)){
  $(id).hidden=BridgeHost.isNativeApp();$(id).onclick=()=>window.BridgeTransferSettings?.cleanup();
}

async function enter(authInfo,{preview=false}={}){
  desktopSessions.onListEnter();const chatLink=location.hash;$('desktop-backend').hidden=false;
  if(/(?:^|[?&])open=harness(?:&|$)/.test(location.search||'')){history.replaceState(null,'','/');await openHarness();}
  const verified=authInfo?.authenticated?authInfo:await api('/api/auth');
  if(!verified.authenticated)throw Error(t('登录状态暂不可用'));
  $('harness-open').hidden=preview||window.BridgeCloudWeb===true||verified.harnessWeb!==true;
  if(!preview){
    await window.BridgeDirect?.beforeBind();
    void window.BridgeDisplayPreferences?.bind(verified,api);
    await window.BridgeChatSyncCache?.bind(verified);
    window.BridgeHotOffline?.rememberCloud(verified);
    void window.BridgeHistoryTransfer?.connect(api,{open:historyTransferRequested});historyTransferRequested=false;
    $('history-transfer-open').hidden=!window.CodexBridgeNativeOffline;
    $('transfer-usage').hidden=!window.BridgeChatSyncCache?.supported();
    if(draftGateway&&draftGateway!==verified.draftIdentity){clearCodexProvisionalDrafts();if(typeof ChatTimeline!=='undefined')ChatTimeline.clearCache?.();}
    draftGateway=verified.draftIdentity||verified.sessionSync?.gatewayId||'';
    window.BridgeOfflineComposer?.bind(verified,api,proof=>{if(proof.csrf&&proof.csrf!==csrf){csrf=proof.csrf;window.BridgeUpdates?.bind(csrf,authLost,proof.updateTopics,proof.initialUpdates);}});
    sessionPins.bind(draftGateway?JSON.stringify([window.BridgeDirect?'direct':window.BridgeRelayBase||location.origin,draftGateway]):'');
    desktopSessions.bindDraftGateway?.(draftGateway);
  }
  const nextListIdentity=await listAuthIdentity(verified);
  if(listIdentity&&listIdentity!==nextListIdentity)renderCodexContext(null);
  listIdentity=nextListIdentity;
  desktopSessions.bindListCache(listIdentity,(window.BridgeCloudWorkbench&&verified.sessionSync?.gatewayId)||verified.instanceId||window.BridgeRelayBase||location.host);
  const target=clientNavigation.chatTarget?.(chatLink),direct=!!target&&!target.route&&Array.isArray(verified.enabledClients);
  clientNavigation.enabledClients=Array.isArray(verified.enabledClients)?verified.enabledClients.slice():null;
  if(codexListEnabled())restoreListSnapshot();
  if(!direct&&desktopSessions.previewCachedList(clientNavigation.provider))clientNavigation.paint();
  $('login').hidden=true;$('app').hidden=false;if(!preview){window.BridgeUpdates?.bind(csrf,authLost,verified.updateTopics,verified.initialUpdates);syncListWatch();document.dispatchEvent(new Event('bridge-authenticated'));}if(window.BridgeBootstrap)window.BridgeBootstrap.ready();else $('bootstrap-status').hidden=true;
  const identity=listIdentity,session=csrf;
  const refresh=()=>{
    if($('app').hidden||listIdentity!==identity||csrf!==session)return Promise.resolve();
    if(window.OfflineChatReader?.cold){
      const name=verified.computer?.name||t('离线');
      $('connected-computer').dataset.deviceName=name;$('connected-computer').title=name;$('computer-name').textContent=name;
    }else refreshComputer(verified);
    const clientsReady=clientNavigation.refresh();
    if(!window.OfflineChatReader?.cold)accountsPanel?.refresh();
    if(isCodexClient(clientNavigation.provider))loadList(true).catch(async e=>{await clientsReady.catch(()=>{});if(isCodexClient(clientNavigation.provider))toast(e);});
    return clientsReady;
  };
  if(direct){
    browserNavigation.paused=false;
    try{await clientNavigation.openChatLink(chatLink,openChat);}finally{setTimeout(refresh,0);}
    return;
  }
  await refresh();
  browserNavigation.paused=false;
  const restored=history.state?.bridgeNavigation===1&&history.state.scope===browserNavigation.scope&&history.state.route;
  if(restored&&restored.provider!=='codex'){browserNavigation.restoring=true;try{await browserNavigation.restore(restored);}finally{browserNavigation.restoring=false;}}
  else await clientNavigation.openChatLink(chatLink,openChat);
}
$('login-form').addEventListener('submit',async event=>{event.preventDefault();if(loginStatus.blocked)return;$('login-button').disabled=true;$('login-error').textContent='';try{const result=await api('/api/login',{username:$('username').value,password:$('password').value,remember:$('remember-login').checked});renderLoginStatus({attemptsRemaining:5,attemptLimit:5,blocked:false});csrf=result.csrf;$('password').value='';await enter();}catch(error){$('login-error').textContent=t(error.message);renderLoginStatus(error.loginStatus);}finally{$('login-button').disabled=loginStatus.blocked;}});
$('logout').onclick=async()=>{await api('/api/logout',{});await window.BridgeChatSyncCache?.suspend('loggedOut');hideWebhookUrl();document.dispatchEvent(new Event('bridge-logged-out'));csrf='';state=null;currentId=null;$('messages').replaceChildren();$('approvals').replaceChildren();$('queued').replaceChildren();$('sessions').replaceChildren();$('message').value='';sessionStorage.clear();clearListSnapshot();attachments.reset();sessionActivity.clear();recentInteractions.clear();showLogin();};
if(window.OfflineChatReader){
  const offlineReader=window.OfflineChatReader;
  let offlineListStamp=0;
  const offlineAccessLabel=()=>t(offlineReader.composerWritable===true||!offlineReader.cold&&!window.CodexBridgeNativeOffline?'可编辑草稿':'只读');
  const labelOfflineLists=()=>{
    if(offlineReader.historyOnly&&!$('exit-offline-records')){
      const exit=el('button','plain',t('退出离线记录浏览'));
      exit.type='button';exit.id='exit-offline-records';exit.dataset.i18n='退出离线记录浏览';
      exit.onclick=()=>offlineReader.back();clientNavigation.footer.append(exit);
    }
    for(const list of [$('sessions'),desktopSessions.rowsRoot]){
      if(!list?.parentElement)continue;
      let note=list.previousElementSibling;
      if(!note?.classList.contains('offline-list-status')){
        note=el('p','muted offline-list-status');list.before(note);
      }
      note.hidden=!offlineReader.enabled;
      const stamp=offlineListStamp&&Number.isFinite(new Date(offlineListStamp).getTime())?t('最后同步')+' '+new Date(offlineListStamp).toLocaleString():'';
      note.textContent=[t(window.BridgeHotOffline?.cloudPreview?'正在连接…':'离线'),offlineAccessLabel(),stamp].filter(Boolean).join(' · ');
    }
  };
  for(const event of ['bridge-offline-list','bridge-hot-offline','bridge-language'])
    document.addEventListener(event,notification=>{offlineListStamp=notification.detail?.syncedAt??offlineListStamp;labelOfflineLists();});

  offlineReader.backToList=()=>{
    if(!isCodexClient(clientNavigation.provider))return desktopSessions.backToList();
    if(!$('app').classList.contains('chat-open'))return false;
    $('back').click();return true;
  };
  offlineReader.showStatus=(syncedAt,gaps=false)=>{
    const codex=isCodexClient(clientNavigation.provider);
    const label=codex?$('status'):desktopSessions.status;
    const notice=codex?$('notice'):desktopSessions.notice;
    const info=codex?$('notice-text'):desktopSessions.notice;
    const parts=[offlineAccessLabel()];
    if(syncedAt&&Number.isFinite(new Date(syncedAt).getTime()))parts.push(t('最后同步')+' '+new Date(syncedAt).toLocaleString());
    if(gaps)parts.push(t('本机缓存可能缺少部分聊天记录'));
    label.textContent=t(window.BridgeHotOffline?.cloudPreview?'正在连接…':'离线');
    if(info&&notice){
      info.textContent=parts.join(' · ');notice.hidden=false;
      if(!codex&&!offlineReader.historyOnly){const reconnect=el('button','plain',t('重新连接'));reconnect.type='button';reconnect.onclick=()=>offlineReader.reconnect();notice.append(reconnect);}
    }
  };
  $('reconnect').addEventListener('click',event=>{if(offlineReader.enabled){event.preventDefault();event.stopImmediatePropagation();void offlineReader.reconnect();}},true);
  offlineReader.capture=()=>{
    const timeline=isCodexClient(clientNavigation.provider)?chatTimeline:desktopSessions.syncTimeline;
    // Restoring the first visible row would push the tail down as missing steps arrive.
    if(timeline?.following&&timeline.atBottom?.())return null;
    const anchor=timeline?.capture();
    if(!anchor)return null;
    const matches=item=>item&&(item.key===anchor.key||item.id!=null&&String(item.id)===anchor.key);
    const hasRowMap=typeof timeline.rows?.get==='function';
    const processRows=[...(timeline.sync?.processes?.values()||[])].flatMap(group=>Array.isArray(group?.rows)?group.rows:[]);
    const rows=hasRowMap?[...timeline.rows.values()].map(entry=>entry?.row).filter(Boolean):Array.isArray(timeline.sync?.rows)?timeline.sync.rows:[];
    const row=(hasRowMap?timeline.rows.get(anchor.key)?.row:rows.find(matches))||processRows.find(matches);
    if(!row)return null;
    const question=rows.find(item=>item.turnId===row.turnId&&item.role==='user'&&
      item.originalQuestion!==false&&!['supplement','steer','response'].includes(item.interaction));
    return {...anchor,turnId:row.turnId,...(question?.key?{questionKey:question.key}:{})};
  };
}
function listAuthIdentity(auth){
  const identity=window.BridgeCloudWorkbench&&auth?.sessionSync?.version===1?auth.sessionSync.identity:auth?.listCacheIdentity;
  return auth?.authenticated&&/^[0-9a-f]{64}$/.test(identity||'')?identity:'';
}
function listSnapshotKey(filter){return listIdentity?'codex-list-v1:'+listIdentity+':'+filter:'';}
function currentListFilter(){
  const fields=[$('search').value,$('archived').checked,listSource,$('list-mode').value];
  if(selectedCodexEntry)fields.push(selectedCodexEntry);
  return JSON.stringify(fields);
}
function restoreListSnapshot(filter=currentListFilter()){
  const key=listSnapshotKey(filter);if(!key)return false;
  let saved,legacy=false;
  for(const storage of [(window.BridgeLocalStateStorage||localStorage),sessionStorage]){
    try{
      const snapshot=storage.getItem(key);if(!snapshot||snapshot.length>512*1024)continue;
      const value=JSON.parse(snapshot);
      if(!value||!Array.isArray(value.rows)||value.rows.length>200||!value.rows.every(row=>row&&typeof row.id==='string'&&typeof row.host==='string')||
          !Array.isArray(value.sources)||!value.sources.every(source=>typeof source==='string')||
          !Array.isArray(value.hosts)||!value.hosts.every(host=>typeof host==='string'))continue;
      saved=value;legacy=storage===sessionStorage;break;
    }catch{}
  }
  if(!saved)return false;
  listFilterKey=filter;listRows=saved.rows;availableSources=saved.sources;listHostIds=saved.hosts;
  listOffset=saved.rows.length;listHasMore=saved.hasMore===true;listComplete=false;listReadFinished=false;
  listQuery=$('search').value;listArchived=$('archived').checked;renderSourceFilter();renderList();if(legacy)saveListSnapshot(filter);return true;
}
function saveListSnapshot(filter){
  if(window.BridgeCloudWorkbench&&window.OfflineChatReader?.enabled)return;
  const key=listSnapshotKey(filter);if(!key)return;
  const rows=(JSON.parse(filter)[3]==='recent'?[...listRows].sort((a,b)=>Number(pinRow(b).bridgePinned)-Number(pinRow(a).bridgePinned)||(b.recency-a.recency)||b.id.localeCompare(a.id)):listRows).slice(0,200),snapshot=JSON.stringify({rows,sources:availableSources,hosts:listHostIds,offset:rows.length,hasMore:listHasMore||listRows.length>rows.length});
  if(snapshot.length>512*1024)return;
  try{
    (window.BridgeLocalStateStorage||localStorage).setItem(key,snapshot);sessionStorage.removeItem(key);
    const keys=[];for(let i=0;i<(window.BridgeLocalStateStorage||localStorage).length;i++){const item=(window.BridgeLocalStateStorage||localStorage).key(i);if(item?.startsWith('codex-list-v1:')&&item!==key)keys.push(item);}
    for(const old of keys.slice(0,-7))(window.BridgeLocalStateStorage||localStorage).removeItem(old);
  }catch{try{sessionStorage.setItem(key,snapshot);}catch{}}
}
function restoreCodexFilters(host){
  const client=selectedCodexEntry||'codex',preferences=window.BridgeDisplayPreferences;
  $('list-mode').value=preferences?.getList(client,'mode')||'recent';
  listSource=host?.startsWith('wsl:')?'wsl':preferences?.getList(client,'source')||'all';
  renderSourceFilter();
}
restoreCodexFilters(clientNavigation.initialHost);
document.addEventListener('bridge-session-lists-restored',()=>{
  if(clientNavigation.provider!=='codex'){
    if(desktopSessions.provider!=='codex'){
      desktopSessions.restoreListFilters(desktopSessions.providerViews.get(desktopSessions.provider));
      desktopSessions.renderList();
    }
    return;
  }
  const before=currentListFilter();
  restoreCodexFilters(clientNavigation.codexEntry);
  if(before!==currentListFilter()&&!$('app').hidden)loadList(true).catch(e=>toast(e));
});
$('list-mode').onchange=()=>{
  window.BridgeDisplayPreferences?.saveList(selectedCodexEntry||'codex','mode',$('list-mode').value);
  return loadList(true).catch(e=>toast(e));
};
$('source-filter').onchange=()=>{
  listSource=$('source-filter').value;
  if(clientNavigation.codexEntry?.startsWith('wsl:'))clientNavigation.codexEntry=null;
  window.BridgeDisplayPreferences?.saveList(selectedCodexEntry||'codex','source',listSource);
  return loadList(true).catch(e=>toast(e));
};
function renderSourceFilter(){
  $('source-filter-label').hidden=false;
  const wsl=clientNavigation.wslSupported===true,stamp=BridgeI18n.locale()+':'+wsl;
  if(clientNavigation.wslSupported===false&&listSource==='wsl')listSource='all';
  if(stamp!==sourceFilterStamp){
    const options=[['all',t('全部会话')],['cli','CLI'],['ide','VS Code'],['desktop','APP'],...(wsl?[['wsl','WSL']]:[])];
    $('source-filter').replaceChildren(...options.map(([value,label])=>{const option=el('option','',label);option.value=value;return option;}));
    sourceFilterStamp=stamp;
  }
  if($('source-filter').value!==listSource)$('source-filter').value=listSource;
  return true;
}
if(typeof bindChatListToolbar==='function')bindChatListToolbar(document.querySelector('#sidebar .chat-list-toolbar'));
function sessionAccess(access){
  if(!access)return {source:'desktop',runtime:'desktop',canSend:true,canInterrupt:true,canApprove:true,canReconnect:true,canConfigure:true,canChangePermissions:true,canChangeModel:true,canSelectSkills:true,canUseModes:true,canUseGoal:true,canUseSideChat:true,canEditMessages:true,readOnly:false};
  const legacy=access.source==='desktop';
  const allowed=name=>(name==='canReconnect'||!access.readOnly)&&(access[name]===undefined?legacy:access[name]===true);
  const specific=name=>access[name]===undefined?allowed('canConfigure'):allowed(name);
  return {...access,source:access.source||'unknown',runtime:access.runtime||null,canSend:allowed('canSend'),canInterrupt:allowed('canInterrupt'),canApprove:allowed('canApprove'),canReconnect:allowed('canReconnect'),canConfigure:allowed('canConfigure'),canChangePermissions:specific('canChangePermissions'),canChangeModel:specific('canChangeModel'),canSelectSkills:specific('canSelectSkills'),canUseModes:allowed('canUseModes'),canUseGoal:allowed('canUseGoal'),canUseSideChat:allowed('canUseSideChat'),canEditMessages:allowed('canEditMessages'),readOnly:access.readOnly===true};
}
function currentAccess(){return sessionAccess(window.OfflineChatReader?.enabled?{source:'history'}:state?.access||listRows.find(row=>row.id===currentId&&row.host===currentHost)?.access);}
function sourceLabel(access){return access?.runtime==='wsl'?'WSL':access?.source==='cli'?'CLI':access?.source==='ide'?'VS Code':access?.source==='unknown'?t('其他来源'):'APP';}
function knownChatTitle(value){return typeof value==='string'&&value.trim()&&value!=='未命名聊天'?value:'';}
function renderChatTitle(view=state){
  const title=knownChatTitle(view?.title)||knownChatTitle(listRows.find(row=>row.id===currentId&&row.host===currentHost)?.title);
  const label=title||t(!view?'正在连接…':view.loadingHistory?'正在读取聊天…':'未命名聊天');
  if($('chat-title').textContent!==label)$('chat-title').textContent=label;
}
function renderList(){
  if(currentId&&isCodexClient(clientNavigation.provider))renderChatTitle();
  const displayedRows=listRows.map(row=>pinRow(row));
  const listProvider=clientNavigation.activeClient?.()||clientNavigation.provider;
  const stamp=JSON.stringify([$('list-mode').value,listIdentity,listProvider,currentId,currentHost,listHasMore,BridgeI18n.locale(),availableSources,listRows.length?null:[listComplete,listReadFinished],displayedRows.map(row=>[row.id,row.host,row.title,row.projectKey,row.projectName,row.hostLabel,row.recency,row.lastUserInputAt,row.bridgePinned,row.pinPending,row.archived,row.access,row.orphanedSideChat])]);
  if(stamp===listRenderStamp&&$('sessions').children.length){renderActivity();return;}
  listRenderStamp=stamp;
  const scrollTop=$('sessions').scrollTop;
  $('sessions').replaceChildren();
  const grouped=$('list-mode').value==='project', groups=new Map();
  let pinSection=null;
  const unassigned=chat=>chat.projectKey===(chat.host||'local')+'|unassigned';
  const ordered=grouped?[...displayedRows].sort((a,b)=>Number(unassigned(a))-Number(unassigned(b))||(b.recency-a.recency)||b.id.localeCompare(a.id)):[...displayedRows].sort((a,b)=>Number(!!b.bridgePinned)-Number(!!a.bridgePinned)||(b.recency-a.recency)||b.id.localeCompare(a.id));
  const hasPins=!grouped&&ordered.some(chat=>chat.bridgePinned);
  for(const chat of ordered){
    let parent=$('sessions');const location=chat.projectName+' · '+(chat.host==='local'?t('此电脑'):chat.hostLabel);
    if(hasPins&&pinSection!==!!chat.bridgePinned){pinSection=!!chat.bridgePinned;const label=el('h3','muted',t(pinSection?'置顶聊天':'最近聊天'));$('sessions').append(label);}
    if(grouped){
      if(!groups.has(chat.projectKey)){
        const details=el('details','project-group');
        details.open=localStorage.getItem('group:'+chat.projectKey)!=='closed';
        details.dataset.project=chat.projectKey;
        details.append(chatProjectSummary(el,chat.projectName,chat));
        details.ontoggle=()=>localStorage.setItem('group:'+chat.projectKey,details.open?'open':'closed');
        groups.set(chat.projectKey,details);$('sessions').append(details);
      }
      parent=groups.get(chat.projectKey);
    }
    const button=el('button','session'+(grouped?' project-session':'')+(chat.id===currentId&&chat.host===currentHost?' selected':''));
    button.dataset.id=chat.id;button.dataset.host=chat.host;
    button.append(el('strong','',chat.title));
    if(!grouped)button.append(el('span','session-source',sourceLabel(sessionAccess(chat.access))||t('其他来源')));
    const context=[chat.orphanedSideChat?t('侧边聊天（主聊天不可用）'):'',location].filter(Boolean).join(' · '),time=chatListTime(chat.lastUserInputAt);
    if(!grouped&&chat.pinPending)button.append(el('span','session-source',t('置顶设置待同步')));
    if(!grouped&&(context||time)){const meta=el('small');if(context)meta.append(el('span','',context));if(time)meta.append(el('time','',time));button.append(meta);}
    if(grouped){button.title=[chat.title,sourceLabel(sessionAccess(chat.access)),chat.orphanedSideChat?t('侧边聊天（主聊天不可用）'):'',chat.pinPending?t('置顶设置待同步'):''].filter(Boolean).join(' · ');button.setAttribute('aria-label',button.title);}
    button.onclick=()=>openListedChat(chat).catch(e=>toast(e));bindSessionMenu(button,chat);parent.append(button);
  }
  if(grouped&&groups.size>1)arrangeChatProjects($('sessions'),listIdentity,listProvider);
  if(listHasMore){const more=el('button','plain',t('加载更多聊天'));more.id='sessions-more';more.type='button';more.onclick=()=>loadList().catch(error=>toast(error));$('sessions').append(more);}
  if(!listRows.length)$('sessions').append(el('p','muted',t(listComplete?'没有找到聊天。':listReadFinished?'暂不可用':'正在读取…')));renderActivity();$('sessions').scrollTop=scrollTop;
}
let sharedSessionMenu;
function getSessionMenu(){return sharedSessionMenu||(sharedSessionMenu=new SessionMenu({translate:t,notify:toast,newId:uuid}));}
workbench.openSessionMenu=(chat,element)=>getSessionMenu().show(sessionMenuContext(chat),{element});
function bindSessionMenu(button,chat,provider='codex'){
  getSessionMenu().bind(button,()=>sessionMenuContext(chat,provider));
}
const cliConnectionsPanel=new CliConnectionsPanel({request:api,notify:toast,translate:t,
  identity:()=>csrf+'|'+listIdentity,currentClient:()=>clientNavigation.activeClient?.()||clientNavigation.provider,newId:uuid});
$('cli-connections-button').onclick=()=>{ $('appearance-dialog').close();cliConnectionsPanel.open(); };
function sessionMenuContext(chat,provider='codex'){
  const identity={provider,id:chat.id,host:chat.host||'local',runtime:chat.access?.runtime||chat.runtime};
  const scope=listIdentity,token=csrf,isCurrent=()=>!!scope&&scope===listIdentity&&token===csrf;
  const current=()=>provider==='codex'?clientNavigation.provider==='codex'&&currentId===chat.id&&currentHost===identity.host:
    desktopSessions.provider===provider&&desktopSessions.sid===chat.id;
  const detail=current()?(provider==='codex'?state:desktopSessions.state):null;
  const view={...chat,...detail},access=sessionAccess(view.access),caps=view.capabilities||{},nativeId=view.nativeId||(ClientIdentity.family(provider)==='claude'?null:chat.id);
  if (view.temporary) return {title:view.title, subtitle:t('临时侧边聊天'), isCurrent,
    source:{title:view.attachedParent?.title||t('主聊天'),open:()=>openChat(view.parentId,identity.host)}};
  const ensure=async()=>{
    if(!isCurrent())throw Error('连接或账号已变化，请重新打开会话菜单');
    if(!current()){
      await clientNavigation.choose(provider,{activate:false});
      if(!isCurrent())throw Error('连接或账号已变化，请重新打开会话菜单');
      if(provider==='codex')await openChat(chat.id,identity.host);else await desktopSessions.open(chat.id);
    }
    if(!isCurrent()||!current())throw Error('聊天已切换，请重新打开会话菜单');
  };
  const family=ClientIdentity.family(provider);
  const versionedRename=['claude','deepseek'].includes(family)&&view.access?.gateway==='rust';
  const nativeOnlyRename=family==='antigravity'||versionedRename;
  const context={title:view.title,subtitle:[clientNavigation.clients.find(client=>client.id===provider)?.name||provider,view.hostLabel||t('此电脑')].join(' · '),
    isCurrent,sessionId:nativeId,pinned:sessionPins.value(identity,chat.bridgePinned),archived:!!view.archived,
    pin:pinned=>{sessionPins.set(identity,pinned);toast(t('已在此设备保存，等待同步'));},
    link:provider==='codex'?window.BridgeSessionLinks.text(identity):null,
    nativeOrganization:true,projectName:view.projectName,
    organizationScope:provider==='codex'||caps.organization===true?'native':'bridge',
    renameScope:provider==='codex'||caps.rename===true||nativeOnlyRename?'native':'bridge',
    organization:async change=>{
      if(!isCurrent())throw Error('连接或账号已变化，请重新打开会话菜单');
      const result=await api(provider==='codex'?sessionUrl(chat.id,'organization',identity.host):
        ClientIdentity.path(provider,'organization',change?null:chat.id),
        provider==='codex'||!change?change:{...change,sessionId:chat.id},undefined,isCurrent);
      if(!isCurrent())throw Error('连接或账号已变化，请重新打开会话菜单');
      if(change)(provider==='codex'?loadList(true):desktopSessions.refresh()).catch(error=>toast(error));
      return result;
    },
    details:[['客户端',clientNavigation.clients.find(client=>client.id===provider)?.name||provider],['会话 ID',nativeId,true],
      ['运行位置',view.hostLabel||t('此电脑')],['会话类型',provider==='codex'?sourceLabel(view.access):(view.backend||view.runtime||'Desktop')],
      ['工作目录',view.cwd,true],['模型',[view.model,view.effort].filter(Boolean).join(' · ')],['提供商',view.provider],['项目',view.projectName]],
    notifications:async()=>{await ensure();if(provider==='codex')return openChatNotifications();return desktopSessions.notifications();},
    manage:async()=>{try{await ensure();await openMessageManagement();}catch(error){toast(error);}}};
  if(['codex','claude'].includes(family)&&(['cli','ide'].includes(access.source)||view.backend==='cli'||view.runtime==='wsl'))context.releaseCli=()=>cliConnectionsPanel.open({provider,sessionId:chat.id,host:identity.host});
  const renameIds=new Map();
  if(provider==='codex'?access.canConfigure:(!nativeOnlyRename||caps.rename===true))context.rename=async title=>{
    if(!isCurrent())throw Error('连接或账号已变化，请重新打开会话菜单');
    if(!renameIds.has(title))renameIds.set(title,uuid());
    const rustRename=provider==='codex'&&access.gateway==='rust';
    if(versionedRename&&(!current()||!view.controlRevision||view.controlRevision!==desktopSessions.state?.controlRevision))
      throw Error('聊天已变化，请重新打开会话菜单');
    const result=await api(provider==='codex'?sessionUrl(chat.id,'rename',identity.host):ClientIdentity.path(provider,'rename'),
      provider==='codex'?{title,...(rustRename?{id:renameIds.get(title)}:{})}:
        {title,id:renameIds.get(title),sessionId:chat.id,...(versionedRename?{expectedState:view.controlRevision}:{})},undefined,isCurrent);
    if(provider!=='codex'&&result.status!=='confirmed')throw Error('改名结果待核对；不会重复提交，请先在原客户端核对');
    if(!isCurrent())return;
    if(provider==='codex'){
      if(current()&&state){state.title=result.title;$('chat-title').textContent=result.title;}
      await loadList(true);
    }else{
      if(!versionedRename&&current()&&desktopSessions.state){desktopSessions.state.title=result.title;desktopSessions.title.textContent=result.title;}
      await desktopSessions.refresh();
    }
  };
  if(provider==='codex'&&access.canEditMessages||provider!=='codex'&&caps.fork===true)context.fork=async()=>{
    await ensure();
    if(provider==='codex'){
      if(!currentAccess().canEditMessages)throw Error('当前接入尚未开放聊天分支');
      const timeline=chatTimeline,row=[...timeline.rows.values()].map(item=>item.row).filter(row=>row.forkable).sort((a,b)=>b.order-a.order)[0];
      if(!row)throw Error('请等待聊天历史加载完成，并选择可创建分支的消息');
      return messageActions.open('fork',row,timeline);
    }
    const message=[...(desktopSessions.lastMessages||[])].reverse().find(row=>row.forkMessageId);
    if(!message)throw Error('当前聊天暂无可创建分支的消息');
    return desktopSessions.fork(message.forkMessageId);
  };
  const archiveId=uuid();
  const archiveAvailable=provider==='codex'&&access.gateway==='rust'?
    view.archived?identity.host==='local'&&caps.unarchive===true:
    view.connected===true&&(view.status==='idle'||view.status==='active')&&(view.status!=='active'||caps.stop===true):
    provider==='codex'||caps[view.archived?'unarchive':'archive']===true;
  if(archiveAvailable)context.archive=async()=>{
    if(!isCurrent())throw Error('连接或账号已变化，请重新打开会话菜单');
    const body={archived:!view.archived,id:archiveId,...(!view.archived?{disconnect:true}:{})};
    if(family==='deepseek'&&view.access?.gateway==='rust'){
      if(!current()||!view.controlRevision||view.controlRevision!==desktopSessions.state?.controlRevision)
        throw Error('聊天已变化，请重新打开会话菜单');
      body.expectedState=view.controlRevision;
    }
    const result=await api(provider==='codex'?sessionUrl(chat.id,'archive',identity.host):ClientIdentity.path(provider,'archive'),
      provider==='codex'?body:{...body,sessionId:chat.id},undefined,isCurrent);
    if(result.status!=='confirmed')throw Error(t('归档结果待核对，请检查原聊天；不会重复提交'));
    if(!isCurrent())return;
    if(!view.archived&&current()){
      if(provider==='codex')$('back').click();else desktopSessions.backToList();
    }
    if(provider==='codex')await loadList(true);else await desktopSessions.refresh();
  };
  if(provider==='codex'&&(identity.host==='local'||identity.host.startsWith('codex:'))&&
    (access.gateway!=='rust'||view.connected===true&&view.status==='idle')){
    const url=sessionUrl(chat.id,'delete',identity.host);let deleteId=uuid();
    context.deletion=async snapshot=>{
      if(!isCurrent())throw Error('连接或账号已变化，请重新打开会话菜单');
      const result=await api(url,snapshot?{id:deleteId,scope:snapshot.scope,confirmed:true,...(snapshot.retry?{retry:snapshot.retry}:{})}:undefined,undefined,isCurrent);
      if(!snapshot&&result.retry?.includes(deleteId))deleteId=uuid();
      if(snapshot){
        if(result.status!=='confirmed')throw Error('删除结果待核对；不会重复提交，请在原客户端检查');
        if(!isCurrent())return result;
        if(currentHost===identity.host&&result.scope.includes(currentId))$('back').click();
        await loadList(true);
      }
      return result;
    };
  }
  if(view.forkedFrom)context.source={title:view.forkedFrom.title,open:()=>openChat(view.forkedFrom.id,view.forkedFrom.host)};
  if(view.attachedParent?.available)context.source={title:view.attachedParent.title,open:()=>openChat(view.attachedParent.id,view.attachedParent.host)};
  return context;
}
window.openCodexSessionMenu=button=>{
  if(!currentId||!state)return;
  getSessionMenu().show(sessionMenuContext({...listRows.find(row=>row.id===currentId&&row.host===currentHost),...state,id:currentId,host:currentHost}),{element:button});
};
let listReadDone=Promise.resolve(),finishListRead;
async function loadList(reset=false){
  if(!codexListEnabled())return;
  if(!reset&&(listLoading||!listHasMore))return;
  const generation=++listGeneration,offset=reset?0:listOffset,pinRead=sessionPins.capture();
  const query=$('search').value,archived=$('archived').checked,source=listSource,mode=$('list-mode').value;
  const filter=currentListFilter();
  if(reset&&filter!==listFilterKey){
    if(!restoreListSnapshot(filter)){listRows=[];availableSources=[];listOffset=0;listHasMore=false;listHostIds=[];listFilterKey=filter;}
    $('sessions').scrollTop=0;
  }
  const targetCount=reset?Math.max(100,listRows.length):offset+100;
  listComplete=false;listReadFinished=false;renderList();if(!listLoading)listReadDone=new Promise(resolve=>finishListRead=resolve);listLoading++;if($('sessions-more'))$('sessions-more').disabled=true;
  const groups=new Map();for(const row of listRows)(groups.get(row.host)||groups.set(row.host,[]).get(row.host)).push(row);
  const sources=new Set(availableSources),freshSources=new Map(),errors=[];
  const publish=()=>{
    if(generation!==listGeneration)return [];
    const merged=[...groups.values()].flat().sort((a,b)=>(mode==='recent'?Number(pinRow(b).bridgePinned)-Number(pinRow(a).bridgePinned):0)||(b.recency-a.recency)||b.id.localeCompare(a.id)||b.host.localeCompare(a.host));
    listRows=merged.slice(0,targetCount);availableSources=[...sources].sort();renderList();
    if(freshSources.size){
      listOffset=listRows.length;listHasMore=merged.length>=targetCount;
      listQuery=query;listArchived=archived;listFilterKey=filter;
      saveListSnapshot(filter);
      window.BridgeChatSyncCache?.catalog?.('codex',listRows.filter(row=>freshSources.has(row.host||'local')));
      if(!query&&!archived&&targetCount===100)window.BridgeSyncPrefetch?.list('codex',merged.filter(row=>freshSources.has(row.host||'local')),row=>({
        scope:window.BridgeChatSyncCache.scope('codex',row.host||'local',row.id),provider:'codex',title:row.title,url:sessionUrl(row.id,'sync',row.host||'local'),request:api
      }));
    }
    return merged;
  };
  const read=async host=>{
    const url='/api/sessions?scope=host&host='+encodeURIComponent(host)+'&q='+encodeURIComponent(query)+'&offset='+(targetCount-100)+'&archived='+archived+'&source='+source+'&order='+encodeURIComponent(mode);
    try{
      const result=await api(url);if(generation!==listGeneration)return null;
      if(host==='local'){
        listHostIds=result.remoteHosts||[];
        for(const known of groups.keys())if(known!=='local'&&!listHostIds.includes(known))groups.delete(known);
      }
      if(result.complete===false||result.unavailableHosts?.length)errors.push(...(result.unavailableHosts||[{host,label:host,error:t('暂不可用')}]));
      else{
        for(const row of result.sessions){const key=chatKey(row.id,row.host);row.recency=Math.max(row.recency,recentInteractions.get(key)||0);}
        for(const row of result.sessions)sessionPins.observe({provider:'codex',host:row.host,id:row.id},row.bridgePinned,pinRead);
        const retained=mode==='recent'?(groups.get(host)||[]).filter(row=>sessionPins.pending({provider:'codex',host:row.host,id:row.id})&&pinRow(row).bridgePinned&&!result.sessions.some(fresh=>fresh.id===row.id)):[];
        groups.set(host,[...result.sessions,...retained]);freshSources.set(host,result.availableSources||[]);
        for(const item of result.availableSources||[])sources.add(item);
      }
      publish();return result;
    }catch(error){if(generation===listGeneration){errors.push({host,label:host,error:error.message});publish();}return null;}
  };
  try{
    const entry=selectedCodexEntry,local=await read(entry||'local');
    if(generation!==listGeneration)return;
    if(!entry)await Promise.all(listHostIds.map(read));
    if(generation!==listGeneration)return;
    const merged=publish();listReadFinished=true;listComplete=errors.length===0;
    if(listComplete){
      availableSources=[...new Set([...freshSources.values()].flat())].sort();
      listRows=merged.slice(0,targetCount);
      if(!renderSourceFilter()){loadList(true).catch(e=>toast(e));return;}
      saveListSnapshot(filter);clientNavigation.acknowledgeList('codex',{...local,unavailableHosts:[],complete:true});listSync.acknowledgeSuccess();
    }
    renderHostErrors(errors);renderList();syncActivity();if(!errors.length)window.BridgeFeatures?.prefetchChat();
    return listComplete;
  }finally{if(!--listLoading)finishListRead?.();if($('sessions-more'))$('sessions-more').disabled=false;}
}
function loadMoreSessions(){
  const root=$('sessions');
  if(document.hidden||$('app').hidden||!isCodexClient(clientNavigation.provider)||!root.clientHeight||listQuery!==$('search').value||listArchived!==$('archived').checked)return;
  if(root.scrollHeight-root.clientHeight-root.scrollTop<240)loadList().catch(e=>toast(e));
}
$('sessions').addEventListener('scroll',loadMoreSessions,{passive:true});
// Collapsed project groups may leave too little content for a scroll event.
$('sessions').addEventListener('wheel',event=>{if(event.deltaY>0)loadMoreSessions();},{passive:true});
let listTouch=null;
$('sessions').addEventListener('touchstart',event=>{listTouch=event.touches.length===1?{x:event.touches[0].clientX,y:event.touches[0].clientY}:null;},{passive:true});
$('sessions').addEventListener('touchmove',event=>{
  if(!listTouch)return;
  if(event.touches.length!==1){listTouch=null;return;}
  const dx=event.touches[0].clientX-listTouch.x,dy=listTouch.y-event.touches[0].clientY;
  if(Math.abs(dx)>Math.max(10,Math.abs(dy))){listTouch=null;return;}
  if(dy>40){listTouch=null;loadMoreSessions();}
},{passive:true});
$('sessions').addEventListener('touchend',()=>{listTouch=null;},{passive:true});
$('sessions').addEventListener('touchcancel',()=>{listTouch=null;},{passive:true});
$('search').oninput=()=>{clearTimeout(loadList.timer);loadList.timer=setTimeout(()=>loadList(true).catch(e=>toast(e)),300);};$('refresh').onclick=()=>loadList(true).catch(e=>toast(e));
function showReadDiagnostics(){
  const summary=$('read-diagnostics-summary');
  summary.textContent=window.BridgeReadDiagnostics.summary();
  summary.scrollTop=summary.scrollHeight;
}
$('open-read-diagnostics').onclick=()=>{
  $('read-diagnostics-dialog').showModal();
  showReadDiagnostics();
};
$('read-diagnostics-refresh').onclick=showReadDiagnostics;
$('read-diagnostics-clear').onclick=()=>{window.BridgeReadDiagnostics.clear();showReadDiagnostics();};
$('read-diagnostics-copy').onclick=()=>window.BridgeClipboard.copyWithFeedback(
  ()=>$('read-diagnostics-summary').textContent,$('read-diagnostics-copy'),toast);
let sessionDiagnosticsText='';
const diagnosticsPath='/api/sessions/diagnostics';
function renderSessionDiagnostics(value,summary){
  const hosts=Array.isArray(value.hosts)?value.hosts.slice():[];
  const needsCheck=hosts.filter(host=>host.status!=='ok').length;
  const headline=hosts.length?t(needsCheck?'{count} 台电脑需要检查':'可用电脑 {count} 台').replace('{count}',needsCheck||hosts.length):t('暂无检查结果');
  $('session-diagnostics-status').textContent=headline;
  const lines=[t('SSH 连接诊断'),headline];
  hosts.sort((a,b)=>Number(a.status==='ok')-Number(b.status==='ok'));
  for(const host of hosts){
    const name=host.host==='local'?t('此电脑'):t('远端电脑')+' '+(String(host.host).match(/^remote-(\d+)$/)?.[1]||'?');
    const ok=host.status==='ok',state=t(ok?'可用':'不可用');
    const phase=t(ok?'会话发现完成':host.phase==='ssh'?'SSH 连接失败':host.phase==='store'?'历史读取失败':'会话发现失败');
    const item=el('details','diagnostic-host'),head=el('summary'),label=el('span');
    item.open=!ok;item.dataset.state=ok?'ok':'error';
    label.append(el('strong','',name),el('small','',phase));
    head.append(label,el('span','diagnostic-state',state));item.append(head);
    lines.push('',name+'  '+state,phase);
    if(ok){
      const grid=el('dl');
      for(const [key,title] of [['visible','可见会话'],['archived','已归档'],['cli','CLI'],['desktop','Desktop'],['ide','IDE'],['subagent','子智能体'],['other','其他来源']]){
        const count=host.counts?.[key];
        if(!Number.isSafeInteger(count)||count<0)continue;
        const cell=el('div');
        cell.append(el('dt','',t(title)),el('dd','',String(count)));grid.append(cell);
        lines.push(t(title)+': '+count);
      }
      item.append(grid);
    }else{
      const hint=t(host.phase==='ssh'?'请检查远端电脑的网络与 SSH 登录。':'请检查会话目录的读取权限。');
      item.append(el('p','muted',hint));lines.push(hint);
    }
    summary.append(item);
  }
  return hosts.length?lines.join('\n'):'';
}
let diagnosticsRequest=0;
async function loadSessionDiagnostics(){
  const request=++diagnosticsRequest;
  const status=$('session-diagnostics-status'),summary=$('session-diagnostics-summary'),error=$('session-diagnostics-error');
  status.textContent=t('正在读取 SSH 连接诊断…');summary.replaceChildren();error.textContent='';sessionDiagnosticsText='';
  $('session-diagnostics-copy').disabled=$('session-diagnostics-refresh').disabled=true;
  try{
    const value=await api(diagnosticsPath);
    if(request!==diagnosticsRequest)return;
    sessionDiagnosticsText=renderSessionDiagnostics(value,summary);
    $('session-diagnostics-copy').disabled=!sessionDiagnosticsText;
  }catch(e){
    if(request!==diagnosticsRequest)return;
    status.textContent='';error.textContent=t(e.message);
  }finally{if(request===diagnosticsRequest)$('session-diagnostics-refresh').disabled=false;}
}
$('open-session-diagnostics').onclick=()=>{
  $('appearance-dialog').close();$('session-diagnostics-dialog').showModal();
  const exportLink=$('session-diagnostics-export');
  const nativeUnsupported=BridgeHost.isNativeApp()&&window.BridgeMobileCapabilities?.diagnosticsExport!==true;
  exportLink.hidden=nativeUnsupported;
  loadSessionDiagnostics();
};
$('session-diagnostics-refresh').onclick=loadSessionDiagnostics;
$('session-diagnostics-copy').onclick=()=>window.BridgeClipboard.copyWithFeedback(()=>sessionDiagnosticsText,$('session-diagnostics-copy'),toast);
$('session-diagnostics-export').onclick=event=>{if(BridgeHost.isNativeApp()&&window.BridgeMobileCapabilities?.diagnosticsExport!==true){event.preventDefault();return;}event.currentTarget.href=window.BridgeRelayURL?.(diagnosticsPath)||diagnosticsPath;};
$('archived').onchange=()=>loadList(true).catch(e=>toast(e));
const listSync=window.BridgeListSync=new ListSync({root:$('sessions'),status:$('list-sync'),refresh:()=>loadList(true),visible:()=>!$('app').hidden&&$('sidebar').getBoundingClientRect().width>0,ready:()=>!listLoading&&document.activeElement!==$('search')});
const contextCompactions=new Map(),contextCompacting=new Set();
function codexContextScope(id,host){return JSON.stringify([listIdentity,host,id]);}
function renderCodexContext(view){
  const reads=window.BridgeOfflineReads,route=reads&&codexOfflineReadRoute();
  if(reads?.active()&&view&&route){
    const usage=reads.snapshot(route,view.draftAccountIdentity)?.usage;
    contextUsageControl.update({...usage,id:currentId,scope:codexContextScope(currentId,currentHost),offline:true,readOnlyPreview:true});
    renderCodexOfflineQuota();
    return;
  }
  if(view?.connected&&!view.preview)reads?.saveUsage(route,view.draftAccountIdentity,view);
  const scope=codexContextScope(currentId,currentHost);
  const connecting=view&&!view.connected&&(view.loadingHistory||view.connecting||view.activating);
  contextUsageControl.update(view?{...view,scope,account:view.draftAccountIdentity,
    connected:connecting?undefined:view.connected,preview:view.preview||connecting,
    capabilities:view.readOnly||view.access?.readOnly?undefined:view.capabilities,
    busy:contextCompacting.has(JSON.stringify([scope,view.draftAccountIdentity]))}:null);
}
const contextUsageControl=new ContextUsageControl({onCompact:async()=>{
  const id=currentId,host=currentHost,scope=codexContextScope(id,host),account=state?.draftAccountIdentity,key=JSON.stringify([scope,account]);if(contextCompacting.has(key)||!state?.connected||window.BridgeOfflineReads?.active())return false;
  const requestId=contextCompactions.get(key)||uuid();contextCompactions.set(key,requestId);contextCompacting.add(key);renderCodexContext(state);
  try{const result=await api(sessionUrl(id,'compact',host),{id:requestId});if(result.status!=='accepted')throw Error(result.message||t('结果待核对，请检查桌面原会话'));contextCompactions.delete(key);toast(t('已提交上下文压缩'));return true;}
  catch(error){toast(error.message);return false;}
  finally{contextCompacting.delete(key);if(contextUsageControl.state?.scope===scope&&codexContextScope(currentId,currentHost)===scope&&state?.draftAccountIdentity===account)renderCodexContext(state);}
}});$('permissions-button').after(contextUsageControl.button);
function updateCodexOfflineReads(event){
  const reads=window.BridgeOfflineReads,route=codexOfflineReadRoute();reads?.draw?.();
  if(!reads||!route||!$('app').classList.contains('chat-open')||!isCodexClient(clientNavigation.provider))return;
  if(reads.active()){
    const snapshot=JSON.stringify([route,reads.snapshot(route,state?.draftAccountIdentity)]);
    if(event?.type==='bridge-offline-composer-change'&&(!reads.sameRoute(route,event.detail?.route)||snapshot===updateCodexOfflineReads.snapshot))return;
    updateCodexOfflineReads.snapshot=snapshot;
    $('model-dialog').close();codexQuotaDialog?.close();codexBalanceDialog?.close();
    $('model-button').disabled=false;
    renderCodexContext(state||{id:currentId});
    composerToolbar?.requestSync();
  }else if(contextUsageControl.state?.readOnlyPreview){
    contextUsageControl.dialog?.close();renderCodexContext(state);
    $('model-button').disabled=!state||!sessionAccess(state.access).canChangeModel;
    codexQuota.render();composerToolbar?.requestSync();
  }
}
window.addEventListener('bridge-offline-composer-change',updateCodexOfflineReads);
window.addEventListener('offline',()=>{updateCodexOfflineReads();void window.BridgeOfflineReads?.load(codexOfflineReadRoute());});
window.addEventListener('online',updateCodexOfflineReads);
document.addEventListener('bridge-hot-offline',()=>{updateCodexOfflineReads();void window.BridgeOfflineReads?.load(codexOfflineReadRoute());});

let newChatProjects=[],newChatEnvironments=[],newChatCanBrowse=false,newChatEntry='desktop',newChatPreferredHost='local',creatingChat=false,approvalBusy=0;
const newChatUrl=path=>path+(isCodexEntry(newChatEntry)?'?entry='+encodeURIComponent(newChatEntry):'');
const independentProject=()=>newChatEntry.startsWith('wsl:')||newChatEntry.startsWith('codex:')?newChatEntry+'|independent':'local|independent';
let newChatRequest=0,newChatModelsEnabled=false,newChatModelPicker=null;
let newChatOffersModels=false,newChatRequiresNativeProject=false;
function updateNewChatSubmit(){const selected=$('new-chat-project').value;$('new-chat-submit').disabled=creatingChat||!selected||selected==='__directory__'&&!$('new-chat-directory-path').value||newChatModelsEnabled&&(!newChatModelPicker||!newChatModelPicker.valid());}
function syncNewChatModels(){
  const project=$('new-chat-project').value,path=$('new-chat-directory-path').value,kind=$('new-chat-type').value==='wsl'?'cli':$('new-chat-type').value;
  const nativeProject=project===independentProject()||newChatProjects.some(row=>row.key===project&&(row.nativeProject===true||kind==='cli'&&row.type==='cli'));
  newChatModelsEnabled=newChatOffersModels&&(!newChatRequiresNativeProject||nativeProject);
  if(!newChatModelsEnabled){if(newChatModelPicker){newChatModelPicker.dispose();newChatModelPicker.root.remove();newChatModelPicker=null;}return;}
  if(!newChatModelPicker){const root=el('section');$('new-chat-form').insertBefore(root,$('new-chat-title').parentElement);newChatModelPicker=new window.BridgeCreationModelPicker({root,cache:modelCatalogs,namespace:()=>[listIdentity,newChatEnvironment().host,'codex'],isCurrent:()=>$('new-chat-dialog').open,onChange:updateNewChatSubmit});}
  if(!project||project==='__directory__'&&!path){newChatModelPicker.clear();return;}
  const query=new URLSearchParams({kind,...(project==='__directory__'?{path,host:$('new-chat-directory-host').value}:{project})});
  const base=newChatUrl('/api/projects/models'),scope=JSON.stringify([listIdentity,codexActiveAccountId,newChatEntry,query.toString()]);
  newChatModelPicker.load(scope,refresh=>api(base+(base.includes('?')?'&':'?')+query+(refresh?'&refresh=true':'')));
}
$('new-chat-dialog').addEventListener('close',()=>{newChatModelPicker?.dispose();newChatModelPicker?.root.remove();newChatModelPicker=null;newChatModelsEnabled=newChatOffersModels=newChatRequiresNativeProject=false;});
function newChatEnvironment(){return newChatEnvironments.find(row=>row.key===$('new-chat-entry').value)||{host:isCodexEntry(newChatEntry)?newChatEntry:'local',name:newChatEntry.startsWith('wsl:')?wslEntries().find(row=>row.id===newChatEntry)?.name:t('此电脑')};}
function renderNewChatProjects(){
  const kind=$('new-chat-type').value,wsl=kind==='wsl',environment=newChatEnvironment(),host=environment.host;
  $('new-chat-project').disabled=false;
  $('new-chat-directory-host').replaceChildren(new Option(environment.name||environment.hostLabel||host,host));
  $('new-chat-directory').hidden=true;$('new-chat-directory-path').value='';
  const projects=newChatProjects.filter(row=>(wsl||(row.type||'desktop')===kind)&&row.host===host);
  $('new-chat-project').replaceChildren();
  if(wsl||newChatEntry.startsWith('codex:')||kind==='desktop'&&host==='local')$('new-chat-project').append(new Option(t('不选择项目'),independentProject()));
  if(newChatCanBrowse)$('new-chat-project').append(new Option(t('选择其他目录…'),'__directory__'));
  $('new-chat-directory-browse').hidden=!newChatCanBrowse;$('new-chat-directory-browse').disabled=false;
  for(const project of projects)$('new-chat-project').append(new Option(project.name,project.key));
  const selected=listRows.find(row=>row.id===currentId&&row.host===currentHost)?.projectKey;
  if(projects.some(row=>row.key===selected))$('new-chat-project').value=selected;
  else if(projects.length&&!wsl)$('new-chat-project').value=projects[0].key;
  $('new-chat-project').onchange();
  if(!wsl&&!newChatEnvironments.length){$('new-chat-directory-browse').hidden=true;$('new-chat-project').replaceChildren();$('new-chat-submit').disabled=true;}
}
async function loadSelectedNewChatProjects(){
  const generation=++newChatRequest,host=newChatEnvironment().host;
  renderNewChatProjects();
  if($('new-chat-type').value!=='cli'||host==='local'||newChatEntry.startsWith('codex:'))return;
  $('new-chat-submit').disabled=true;$('new-chat-directory-browse').disabled=true;$('new-chat-project').disabled=true;
  $('new-chat-path').textContent=t('正在读取电脑项目…');$('new-chat-error').textContent='';
  try{
    const value=await api('/api/projects?host='+encodeURIComponent(host));
    if(generation!==newChatRequest||!$('new-chat-dialog').open)return;
    newChatProjects=newChatProjects.filter(row=>row.host!==host).concat(value.projects||[]);
    renderNewChatProjects();
  }catch(error){if(generation===newChatRequest&&$('new-chat-dialog').open){renderNewChatProjects();$('new-chat-error').textContent=t(error.message);}}
}
function newChatProjectsUrl(){
  return $('new-chat-type').value==='cli'&&newChatEntry==='desktop'?'/api/projects?kind=cli':newChatUrl('/api/projects');
}
async function loadNewChatProjects(){
  const generation=++newChatRequest,kind=$('new-chat-type').value,wsl=kind==='wsl';
  newChatOffersModels=newChatRequiresNativeProject=false;
  syncNewChatModels();
  newChatEntry=wsl?$('new-chat-entry').value:currentHost.startsWith('codex:')?currentHost:'desktop';
  const entry=newChatEntry;
  $('new-chat-description').textContent=wsl?'Codex · WSL':kind==='cli'?'Codex CLI':'Codex App';
  $('new-chat-error').textContent='';$('new-chat-submit').disabled=true;$('new-chat-directory-browse').disabled=true;
  $('new-chat-project').replaceChildren();$('new-chat-path').textContent=t('正在读取电脑项目…');
  $('new-chat-location-summary').textContent=t('正在读取电脑项目…');$('new-chat-location').hidden=false;
  $('new-chat-submit').textContent=t(wsl||kind==='cli'?'创建聊天':'创建并打开');
  if(wsl&&!entry)return;
  if(wsl){newChatProjects=[];newChatEnvironments=[];newChatCanBrowse=true;$('new-chat-entry-label').hidden=false;renderNewChatProjects();}
  try{
    const value=await api(newChatProjectsUrl());
    if(generation!==newChatRequest||entry!==newChatEntry||!$('new-chat-dialog').open)return;
    newChatOffersModels=value.createModels===true;newChatRequiresNativeProject=value.createModelsRequireNativeProject===true;
    newChatProjects=value.projects||[];newChatCanBrowse=value.canBrowse!==false&&(wsl||kind==='desktop'||Array.isArray(value.environments));
    if(!wsl){
      const environments=Array.isArray(value.environments)?value.environments.filter(row=>(row.type||row.surface)===kind):[];
      if(!Array.isArray(value.environments)){const hosts=new Map([['local',t('此电脑')]]);for(const row of newChatProjects)hosts.set(row.host,row.host==='local'?t('此电脑'):row.hostLabel||row.host);for(const [host,name] of hosts)environments.push({key:kind+'|'+host,host,name});}
      newChatEnvironments=environments;const previous=$('new-chat-entry').value;
      $('new-chat-entry').replaceChildren(...environments.map(row=>new Option(row.host==='local'?(row.name||row.hostLabel||t('此电脑')).replace('此电脑',t('此电脑')):row.name||row.hostLabel,row.key)));
      const selected=environments.find(row=>row.key===previous)||environments.find(row=>row.host===newChatPreferredHost);
      if(selected)$('new-chat-entry').value=selected.key;
      $('new-chat-entry-label').hidden=environments.length<2;
    }
    renderNewChatProjects();
    if(!wsl&&kind==='cli'&&newChatEnvironment().host!=='local')await loadSelectedNewChatProjects();
  }catch(error){if(generation===newChatRequest){$('new-chat-error').textContent=t(error.message);$('new-chat-path').textContent='';}}
}
$('new-chat').onclick=async()=>{
  const entries=wslEntries(),native=codexEntries().find(row=>row.id==='desktop'),type=$('new-chat-type');
  const wslOption=[...type.options].find(option=>option.value==='wsl');
  if(clientNavigation.wslSupported!==true)wslOption?.remove();
  else if(!wslOption)type.append(new Option('WSL','wsl'));
  for(const option of type.options)option.disabled=option.value==='wsl'?!entries.length:native?.enabled===false;
  $('new-chat-entry').replaceChildren(...entries.map(row=>new Option(row.name||row.label,row.id)));
  const preferred=currentHost.startsWith('wsl:')?currentHost:preferredWslEntry;
  if(entries.some(row=>row.id===preferred))$('new-chat-entry').value=preferred;
  newChatPreferredHost=currentHost;newChatEnvironments=[];
  type.disabled=currentHost.startsWith('codex:');
  type.value=currentHost.startsWith('codex:')?'cli':native?.enabled===false&&entries.length?'wsl':listSource==='wsl'&&entries.length?'wsl':listSource==='cli'?'cli':listSource==='all'&&currentHost.startsWith('wsl:')&&entries.length?'wsl':'desktop';
  $('new-chat-dialog').showModal();await loadNewChatProjects();
};
$('new-chat-type').onchange=()=>{
  if($('new-chat-type').value==='wsl'){$('new-chat-entry').replaceChildren(...wslEntries().map(row=>new Option(row.name||row.label,row.id)));if(wslEntries().some(row=>row.id===preferredWslEntry))$('new-chat-entry').value=preferredWslEntry;}
  return loadNewChatProjects();
};
$('new-chat-entry').onchange=()=>{if($('new-chat-type').value==='wsl'){preferredWslEntry=$('new-chat-entry').value;return loadNewChatProjects();}return loadSelectedNewChatProjects();};
$('new-chat-project').onchange=()=>{
  const value=$('new-chat-project').value,custom=value==='__directory__',path=custom?$('new-chat-directory-path').value:newChatProjects.find(row=>row.key===value)?.cwd||'';
  $('new-chat-directory').hidden=!custom;$('new-chat-directory-path').required=custom;
  $('new-chat-path').textContent=path;
  $('new-chat-location').hidden=!path;
  $('new-chat-location-summary').textContent=path.split(/[\\/]/).filter(Boolean).slice(-2).join(' / ')||path;
  $('new-chat-location').open=false;
  const browseLabel=$('new-chat-directory-browse').querySelector('[data-i18n]');browseLabel.dataset.i18n=path?'更换目录':'选择目录';browseLabel.textContent=t(browseLabel.dataset.i18n);
  syncNewChatModels();updateNewChatSubmit();
};
let folderPickerData=null;
$('new-chat-directory-host').onchange=()=>{$('new-chat-directory-path').value='';$('new-chat-project').onchange();};
$('new-chat-directory-browse').onclick=async()=>{
  if(!newChatCanBrowse)return;
  const request=newChatRequest,entry=newChatEntry,host=$('new-chat-directory-host').value,url=newChatUrl('/api/projects/browse');
  folderPickerData=null;
  return window.BridgeProjectPicker.choose({environment:host==='local'?(newChatEnvironment().name||'此电脑').replace('此电脑',t('此电脑')):newChatEnvironment().name,path:$('new-chat-directory-path').value||newChatProjects.find(row=>row.key===$('new-chat-project').value)?.cwd||null,
    request:body=>api(url,{host,...body}),isCurrent:()=>request===newChatRequest&&entry===newChatEntry&&$('new-chat-dialog').open,
    onChange:value=>folderPickerData=value,onSelect:value=>{$('new-chat-project').value='__directory__';$('new-chat-directory-path').value=value.path;$('new-chat-project').onchange();}});
};
$('new-chat-dialog').addEventListener('cancel',event=>{if(creatingChat)event.preventDefault();});
$('new-chat-form').onsubmit=async event=>{
  event.preventDefault();if(creatingChat)return;
  const project=$('new-chat-project').value,title=$('new-chat-title').value.trim(),kind=newChatEntry.startsWith('wsl:')?'wsl':newChatEntry.startsWith('codex:')?'cli':$('new-chat-type').value;
  const directory=project==='__directory__'?{path:$('new-chat-directory-path').value.trim(),createDirectory:false,host:$('new-chat-directory-host').value,...(kind==='cli'?{kind:'cli'}:{})}:null;
  if(directory&&!directory.path){$('new-chat-error').textContent=t('请输入完整的项目目录');return;}
  if(newChatModelsEnabled&&(!newChatModelPicker||!newChatModelPicker.valid()))return;
  const modelOptions=newChatModelsEnabled?newChatModelPicker.selection():{};
  const selection=directory?JSON.stringify(directory):project;
  if(!project){$('new-chat-error').textContent=t('请选择项目或不选择项目');return;}
  let attempt;
  try{attempt=JSON.parse(sessionStorage.getItem('new-chat-attempt')||'null');}catch{}
  const attemptKind=kind==='wsl'?undefined:kind;
  if(!attempt||attempt.selection!==selection||attempt.title!==title||attempt.entry!==newChatEntry||attempt.kind!==attemptKind||JSON.stringify(window.BridgeCreationModelPicker?.intent(attempt.modelOptions||{})||attempt.modelOptions||{})!==JSON.stringify(window.BridgeCreationModelPicker?.intent(modelOptions)||modelOptions))attempt={id:uuid(),selection,project,title,entry:newChatEntry,modelOptions,...(attemptKind?{kind:attemptKind}:{})};
  attempt.modelOptions=modelOptions;sessionStorage.setItem('new-chat-attempt',JSON.stringify(attempt));
  newChatRequest++;creatingChat=true;newChatModelPicker?.setBusy(true);setLanguageBusy();$('new-chat-error').textContent='';$('new-chat-submit').textContent=t('正在创建…');
  $('new-chat-form').querySelectorAll('input,select,button').forEach(n=>n.disabled=true);
  document.querySelector('[data-close="new-chat-dialog"]').disabled=true;
  try{
    if(directory&&attempt.project==='__directory__'){attempt.project=(await api(newChatUrl('/api/projects'),directory)).project.key;sessionStorage.setItem('new-chat-attempt',JSON.stringify(attempt));}
    if(kind==='desktop'&&attempt.project!=='local|independent'){
      const trust=await api('/api/projects/trust',{key:attempt.project,confirmed:false});
      if(trust.required){
        const accepted=await BridgeProjectPicker.confirmTrust({path:trust.path,environment:trust.environment,isCurrent:()=>$('new-chat-dialog').open&&creatingChat});
        if(!accepted)return;
        await api('/api/projects/trust',{key:attempt.project,confirmed:true,confirmation:trust.confirmation});
      }
    }
    if(newChatOffersModels&&newChatRequiresNativeProject&&!newChatModelsEnabled){
      // Read models only after registration and any required native consent.
      const updated=await api(newChatProjectsUrl());
      const native=updated.projects?.find(row=>row.key===attempt.project&&(kind==='cli'?row.type==='cli':row.nativeProject===true));
      if(!native)throw Error(t(kind==='cli'?'CLI 项目目录已变化，请重新选择':'请先在 Codex App 添加该目录后刷新'));
      newChatProjects=updated.projects;
      const select=$('new-chat-project');
      if(![...select.options].some(option=>option.value===native.key))select.append(new Option(native.name,native.key));
      select.value=native.key;select.onchange();
      return;
    }
    const result=await api(newChatUrl('/api/sessions'),{id:attempt.id,project:attempt.project,title:attempt.title,...attempt.modelOptions,...(attempt.kind?{kind:attempt.kind}:{})});
    sessionStorage.removeItem('new-chat-attempt');$('new-chat-dialog').close();
    $('search').value='';$('archived').checked=false;
    loadList(true).catch(e=>toast(e));toast(result.message);
    await openChat(result.id,result.host);
  }catch(e){
    if($('new-chat-dialog').open)$('new-chat-error').textContent=t(e.message)+t('；若结果不确定，请先刷新列表检查，避免重复创建。');
    else toast(t('聊天已创建，连接暂未完成：')+t(e.message));
  }finally{
    creatingChat=false;setLanguageBusy();$('new-chat-submit').textContent=t(kind==='desktop'?'创建并打开':'创建聊天');
    $('new-chat-form').querySelectorAll('input,select,button').forEach(n=>n.disabled=false);
    const selected=$('new-chat-project').value;
    newChatModelPicker?.setBusy(false);updateNewChatSubmit();
    document.querySelector('[data-close="new-chat-dialog"]').disabled=false;
  }
};
const messageActions=new MessageActions({request:api,openChat,refresh:()=>loadList(true).catch(e=>toast(e)),uuid,notify:toast,busy:value=>{approvalBusy+=value?1:-1;setLanguageBusy();}});
desktopSessions.messageActions=messageActions;
document.addEventListener('bridge-message-error',event=>toast(event.detail));
function messageManagementTarget(){
  if(clientNavigation.provider!=='codex'){
    if(!desktopSessions.sid||!desktopSessions.draftScope)return null;
    const provider=desktopSessions.provider,sid=desktopSessions.sid;
    const isAntigravity=ClientIdentity.family(provider)==='antigravity';
    return {scope:desktopSessions.draftScope,drafts:desktopSessions.composerDrafts,uuid,
      ...(isAntigravity?{
        kind:'desktop-queue',
        detailUrl:desktopSessions.path('detail',sid,provider),
        queueActionUrl:desktopSessions.path('queue-action',null,provider),
        sessionId:sid,
        loadToComposer:text=>desktopSessions.loadQueuedDraft(text),
      }:{})};
  }
  return currentId&&codexDraftScope?{scope:codexDraftScope,drafts:composerDrafts,temporary:sessionStorage,temporaryKey:'pending:'+chatKey(),
    url:sessionUrl(currentId,'message-management',currentHost),sendUrl:sessionUrl(currentId,'send',currentHost),uuid}:null;
}
workbench.temporaryCleanup=(id,host)=>{
  const scope={gateway:draftGateway,provider:'codex',account:'temporary:'+id,host,session:id};
  const cacheKey=JSON.stringify([listIdentity,host,id]),key=chatKey(id,host);
  return ()=>{
    for(const kind of ['draft','pending','pending-v2','queue-editor'])composerDrafts?.remove(composerDrafts.key(scope,kind));
    ChatTimeline.clearCache(cacheKey);
    if(draftGateway!==scope.gateway)return;
    codexProvisionalDrafts.delete(key);composerDrafts?.temporaryPending.delete('pending:'+key);
    for(const prefix of ['draft:','skills:','pending:'])sessionStorage.removeItem(prefix+key);
  };
};
function messageManagementChanged(recovery){
  if(currentId&&clientNavigation.provider==='codex'){
    const cleared=recovery?.clearedDraft;
    if(cleared&&composerDrafts.key(cleared.scope)===composerDrafts.key(codexDraftScope)&&!composerDrafts.load(codexDraftScope)&&
       $('message').value===cleared.draft.text&&JSON.stringify(codexQuotes?.quotes||[])===JSON.stringify(cleared.draft.quotes||[])){
      restoringComposer=true;$('message').value='';codexQuotes?.reset();selectedSkills.clear();renderSkillPills();restoringComposer=false;
      const references=cleared.body.references||[],ids=[...(cleared.body.attachments||[]),...attachments.rows.filter(row=>row.reference&&references.some(ref=>JSON.stringify(ref)===JSON.stringify(row.reference))).map(row=>row.id)];
      attachments.clear(chatKey(),ids);workModes.submitted(chatKey(),cleared.body.workMode);
      codexProvisionalDrafts.delete(chatKey());try{sessionStorage.removeItem('draft:'+chatKey());sessionStorage.removeItem('skills:'+chatKey());}catch{}
      window.BridgePresentation?.resizeMessage();
    }
    if(recovery?.resolved?.some(row=>['accepted','queued'].includes(row.status))&&!composerDrafts.pendingSend(codexDraftScope))$('send-error').textContent='';
    renderQueue(state?.submissions||[]);
    if(!composerDrafts.pendingSend(codexDraftScope)&&$('send-error').textContent===t('上次发送结果尚未确认，请检查聊天记录或先处理未确认记录。'))$('send-error').textContent='';
  }else if(desktopSessions.sid){
    desktopSessions.updateComposer();
    if(ClientIdentity.family(desktopSessions.provider)==='antigravity'&&recovery?.mutated){
      desktopSessions.invalidateReads(desktopSessions.provider);
      desktopSessions.refresh().catch(error=>toast(error));
    }
  }
}
const messageManagement=typeof MessageManagementBinding==='function'?new MessageManagementBinding({target:messageManagementTarget,request:api,notify:toast,translate:t,
  beforeOpen:()=>{document.querySelectorAll('dialog[open]').forEach(dialog=>dialog.close());},onChanged:messageManagementChanged}):null;
function openMessageManagement(){if(!messageManagementTarget()){toast('请先打开聊天并等待账号确认');return;}return messageManagement?.open();}
$('open-message-management').onclick=openMessageManagement;
desktopSessions.onManageMessages=openMessageManagement;

codexQuotes=typeof ComposerQuotes==='function'?new ComposerQuotes({messages:$('messages'),input:$('message'),container:$('message').parentElement,scope:()=>desktopSessions.provider==='codex'&&currentId&&codexDraftScope?.gateway===draftGateway&&codexDraftScope?.session===currentId&&codexDraftScope?.host===currentHost?codexDraftScope:null,onChange:()=>{codexDraftTouched=true;saveDraft();composerToolbar?.saveOfflineDraft?.();composerToolbar?.requestSync();},onError:text=>{$('send-error').textContent=text;},onPrompt:text=>{const input=$('message'),start=input.selectionStart,end=input.selectionEnd;input.value+=(input.value?'\n\n':'')+text;input.setSelectionRange(start,end);input.oninput();window.BridgePresentation?.openChat();},translate:t}):null;
workbench.quoteMessage=(text,source,target)=>{if(target.provider==='codex'&&target.id===currentId&&target.host===currentHost&&desktopSessions.provider==='codex')codexQuotes?.add(text,source);};

function imageComposerTarget(){
  if($('app').hidden||!$('app').classList.contains('chat-open'))return null;
  const codex=isCodexClient(clientNavigation.provider),view=desktopSessions;
  const quotes=codex?codexQuotes:view.quotes,panel=codex?attachments:view.attachments,workspace=codex?workbench:view.workbench;
  const id=codex?currentId:view.sid,provider=codex?'codex':view.provider,host=codex?currentHost:'local';
  if(!id||!quotes?.available()||!panel||panel.locked)return null;
  const key=codex?chatKey(id,host):JSON.stringify([provider,id]);
  if(panel.key!==key||!workspace?.current||(workspace.current.chatId||workspace.current.id)!==id||workspace.current.host!==host||(workspace.current.provider||'codex')!==provider)return null;
  if(codex){if(view.provider!=='codex'||$('chat').hidden||sending||!state||state.loadingHistory||state.activating||!currentAccess().canSend)return null;}
  else if(clientNavigation.provider!==provider||view.container.hidden||view.conversation.hidden||view.busy||!view.canMutate()||view.state?.capabilities?.attachments!==true)return null;
  return {provider,id,host,key,panel,workspace,scope:quotes.identity()};
}
function composerImageSource(value,target,capture=false){
  if(!value||!target)return null;
  if(value.context){
    const context=value.context;
    if(context.provider!==target.provider||context.id!==target.id||context.host!==target.host)return null;
    if(capture&&!value.url)return true;
    return value.composerScope===target.scope&&window.BridgeImageViewer.isRegisteredSource(value)&&/^data:image\/(?:png|jpeg|gif|webp);base64,[A-Za-z0-9+/]+={0,2}$/.test(value.url)?value.url:null;
  }
  let url;try{url=new URL(value.url,location.href);}catch{return null;}
  if(url.origin!==location.origin||url.username||url.password||url.hash)return null;
  const path=window.BridgeRelayPath?.(url.pathname)??url.pathname;
  const codex=/^\/api\/sessions\/([0-9a-f-]{36})\/(uploads\/[0-9a-f-]{36}\/preview|desktop-images\/[a-f0-9]{64}|files\/[a-f0-9]{64})$/.exec(path);
  const desktop=/^\/api\/desktop-sessions\/(claude|deepseek|zcode|antigravity)\/(uploads\/[0-9a-f-]{36}\/preview|images\/[a-f0-9]{64})$/.exec(path);
  const identityKey=codex?'host':'sessionId',identity=codex?target.host:target.id;
  if(codex?target.provider!=='codex'||codex[1]!==target.id:!desktop||desktop[1]!==target.provider)return null;
  if(url.searchParams.getAll(identityKey).length!==1||url.searchParams.get(identityKey)!==identity)return null;
  const variants=url.searchParams.getAll('variant');
  if(variants.length>1||variants.some(value=>!['thumb','original'].includes(value))||!(codex?codex[2]:desktop[2]).startsWith('uploads/')&&variants.length)return null;
  if([...url.searchParams.keys()].some(key=>key!==identityKey&&key!=='variant'))return null;
  return url.href;
}
window.BridgeImageViewer?.configureComposer({
  scope:()=>imageComposerTarget()?.scope??null,
  canReuse:value=>!!composerImageSource(value,imageComposerTarget(),true),
  async add(value,scope){
    const target=imageComposerTarget(),source=composerImageSource(value,target);
    if(!source||scope!==target.scope)return false;
    const response=await fetch(source,{credentials:'same-origin',redirect:'error'});
    if(!response.ok||response.redirected)throw Error(t('附件上传失败，请重试'));
    if(Number(response.headers.get('Content-Length'))>20*1024*1024)throw Error(t('每个附件需为 1 字节至 20 MB'));
    const blob=await response.blob();
    if(!/^image\/(?:png|jpeg|gif|webp)$/.test(blob.type))throw Error(t('此应用的消息附件仅支持图片；其他文件请使用文件传输。'));
    if(!blob.size||blob.size>20*1024*1024)throw Error(t('每个附件需为 1 字节至 20 MB'));
    const current=imageComposerTarget();
    if(!current||current.scope!==scope||current.panel!==target.panel||current.key!==target.key||!composerImageSource(value,current))return false;
    const file=new File([blob],value.name||t('图片附件'),{type:blob.type}),count=current.panel.rows.length;
    current.panel.add([file]);
    if(current.panel.rows.length===count){if(current.panel.error)throw Error(t(current.panel.error));return false;}
    current.workspace.select('chat');
    if(current.provider==='codex')window.BridgePresentation?.openChat();else desktopSessions.toolbar.setCollapsed(false);
    return true;
  }
});

const codexOfflineDraft={
  read:()=>({quotes:codexQuotes?.quotes.map(quote=>({...quote}))||[],text:$('message').value,selectionStart:$('message').selectionStart,selectionEnd:$('message').selectionEnd,workMode:workModes.selection||$('work-mode').value,skills:[...selectedSkills],attachmentDrafts:attachments.draftRows()}),
  restore(fields){
    restoringComposer=true;
    const input=$('message');input.value=fields.text||'';input.setSelectionRange(fields.selectionStart||0,fields.selectionEnd||0);
    codexQuotes?.restore(fields.quotes);selectedSkills=new Set(fields.skills||[]);
    workModes.selection=fields.workMode||null;renderCodexWorkModes();renderSkillPills();
    attachments.restoreDraftRows(fields.attachmentDrafts);
    restoringComposer=false;composerToolbar.requestInputResize();
  }
};
function syncCodexOfflineComposer(){
  const reader=window.OfflineChatReader;
  const route=currentId&&$('app').classList.contains('chat-open')?{provider:'codex',host:currentHost,session:currentId}:null;
  composerToolbar?.setOfflineRoute?.(route,!!reader?.enabled,codexOfflineDraft,codexDraftScope?.account||state?.draftAccountIdentity,!reader?.enabled||reader.composerWritable!==false);
  if(route&&reader?.enabled&&!attachments.locked)attachments.setLocked?.(true);
}
function saveDraft(){
  if(!currentId||restoringComposer)return null;
  const fields=codexOfflineDraft.read();
  if(window.OfflineChatReader?.enabled)return null;
  if(!codexDraftScope||!composerDrafts){if(draftGateway&&composerDrafts){if(codexDraftTouched)codexProvisionalDrafts.set(chatKey(),{gateway:draftGateway,account:'',...fields});}else sessionStorage.setItem('draft:'+chatKey(),fields.text);return null;}
  const saved=composerDrafts.save(codexDraftScope,fields);
  if(saved){codexProvisionalDrafts.delete(chatKey());sessionStorage.removeItem('draft:'+chatKey());sessionStorage.removeItem('skills:'+chatKey());}
  else{codexProvisionalDrafts.set(chatKey(),{gateway:draftGateway,account:codexDraftScope.account,...fields});sessionStorage.setItem('draft:'+chatKey(),fields.text);}
  return saved;
}
function bindCodexDraft(view){
  const account=view?.draftAccountIdentity||'';
  if(!account&&codexDraftScope){saveDraft();sessionStorage.removeItem('draft:'+chatKey());sessionStorage.removeItem('skills:'+chatKey());codexDraftScope=null;codexDraftTouched=false;codexQuotes?.reset();$('message').value='';selectedSkills.clear();renderSkillPills();return;}
  if(!draftGateway||!account||!currentId||!composerDrafts)return;
  const scope={gateway:draftGateway,provider:'codex',account,host:currentHost,session:currentId};
  const continuation=view?.draftContinuation;
  if(/^wsl:[0-9a-f]{32}$/.test(currentHost)&&view?.id===currentId&&view.host===currentHost&&
     continuation?.id===currentId&&continuation.entry===currentHost&&continuation.accountIdentity===account&&
     /^[a-f0-9]{64}$/.test(account)&&Array.isArray(continuation.previousAccountIdentities)&&continuation.previousAccountIdentities.length<=32){
    if(codexDraftScope&&codexDraftScope.account!==account)saveDraft();
    const options={temporary:sessionStorage,temporaryKey:'pending:'+chatKey()};
    if(!composerDrafts.pendingRecords(scope,options).length)for(const previousAccount of [...continuation.previousAccountIdentities].reverse()){
      if(!/^[a-f0-9]{64}$/.test(previousAccount)||previousAccount===account)continue;
      const previous={...scope,account:previousAccount},draft=composerDrafts.load(previous);
      if(!draft||!(draft.text||draft.quotes?.length)||composerDrafts.pendingRecords(previous,options).length)continue;
      if(composerDrafts.continueAccount(previous,scope))break;
    }
  }
  if(composerDrafts.key(scope)===composerDrafts.key(codexDraftScope))return;
  const switching=!!codexDraftScope;
  if(switching){saveDraft();sessionStorage.removeItem('draft:'+chatKey());sessionStorage.removeItem('skills:'+chatKey());let oldPending;try{oldPending=JSON.parse(sessionStorage.getItem('pending:'+chatKey()));}catch{}if(!oldPending?.account)sessionStorage.removeItem('pending:'+chatKey());}
  codexDraftScope=scope;
  const pending=codexProvisionalDrafts.get(chatKey());
  if(pending&&(pending.gateway!==draftGateway||pending.account&&pending.account!==account)){codexProvisionalDrafts.delete(chatKey());sessionStorage.removeItem('draft:'+chatKey());sessionStorage.removeItem('skills:'+chatKey());}
  const provisional=codexProvisionalDrafts.get(chatKey());
  const promoted=provisional&&composerDrafts.save(scope,provisional);
  if(promoted){codexProvisionalDrafts.delete(chatKey());sessionStorage.removeItem('draft:'+chatKey());sessionStorage.removeItem('skills:'+chatKey());}
  const stored=composerDrafts.load(scope);
  const legacy=(stored||provisional||window.BridgeSharedRelay)?null:composerDrafts.migrate(scope,sessionStorage,{text:'draft:'+chatKey(),skills:'skills:'+chatKey()});
  const draft=promoted||provisional||stored||legacy;
  if(draft&&(switching||!codexDraftTouched)){
    restoringComposer=true;
    $('message').value=draft.text;codexQuotes?.restore(draft.quotes);
    $('message').setSelectionRange(draft.selectionStart,draft.selectionEnd);
    workModes.selection=draft.workMode;renderCodexWorkModes();
    selectedSkills=new Set(draft.skills);renderSkillPills();
    restoringComposer=false;
    window.BridgePresentation?.resizeMessage();
  }else if(switching||!codexDraftTouched){codexQuotes?.reset();$('message').value='';workModes.selection=null;renderCodexWorkModes();selectedSkills.clear();renderSkillPills();}
  if(codexDraftTouched&&!switching)saveDraft();
  codexDraftTouched=false;
  messageManagement?.reconcile();
}
$('message').oninput=()=>{codexDraftTouched=true;saveDraft();composerToolbar.requestSync();};
$('message').addEventListener('keyup',saveDraft);
$('message').addEventListener('click',saveDraft);
$('work-mode').addEventListener('change',()=>{codexDraftTouched=true;saveDraft();});

let catalogStarted=false;
let chatOpenGeneration=0,chatOpenPending=null;
async function connectOpenedChat(timeline,id,host,loadedCli=false){
  if(timeline.openingConnection||timeline.manualReconnect||timeline.abort.signal.aborted||!timeline.active())return;
  timeline.openingConnection=true;
  if(loadedCli){
    reconnectFailure=null;
    timeline.joiningLoadedCli=true;
    $('notice').hidden=false;
    renderReconnectButton(state,currentAccess());
    $('notice-text').textContent=t('正在连接原 SSH 会话…');
  }
  try{
    const body=loadedCli?{sshLoadedCli:true}:ClientIdentity.codexSsh(host)?{activate:true,sshDesktop:true}:{activate:true};
    const connect=signal=>api(sessionUrl(id,'reconnect',host),body,signal);
    const result=loadedCli?await ClientLifecycle.request(connect,{timeout:25000,signal:timeline.abort.signal})
      :await connect(timeline.abort.signal);
    if((body.sshDesktop||loadedCli)&&result?.connected&&timeline.active()&&!timeline.abort.signal.aborted&&state?.connected!==true)
      void timeline.sync?.readChange?.();
  }catch(error){
    if(!timeline.abort.signal.aborted&&timeline.active()){
      if(loadedCli){if(!state?.connected)reconnectFailure=error.message;}
      else toast(error.message);
    }
  }finally{
    timeline.openingConnection=false;
    if(loadedCli){
      timeline.joiningLoadedCli=false;
      if(timeline===chatTimeline&&!timeline.abort.signal.aborted&&!window.OfflineChatReader?.enabled){
        const access=currentAccess();
        renderReconnectButton(state,access);
        if(!state?.connected&&access.source==='cli')$('notice-text').textContent=cliNotice(state||{},access);
      }
    }
  }
}
async function openListedChat({id,host}){
  // Only a deliberate list selection may rejoin an existing SSH CLI writer.
  // History navigation and background refreshes remain passive.
  const same=currentId===id&&currentHost===host&&chatTimeline,access=state?.access;
  const rejoin=same&&ClientIdentity.codexSsh(host)&&!window.OfflineChatReader?.enabled&&state?.connected===false&&
    access?.canReconnect&&(access.source==='desktop'&&!access.readOnly||access.source==='cli'&&access.canJoinLoadedCli===true);
  await openChat(id,host,{fromList:true});
  if(!rejoin||same!==chatTimeline||!visibleChat()||messageActions.pending||window.OfflineChatReader?.enabled||
     state?.connected!==false||state.connecting||state.activating||state.access!==access)return;
  await connectOpenedChat(same,id,host,access.source==='cli');
}
async function openChat(id,host="local",{fromList=false}={}){
  window.BridgeReadDiagnostics?.record('open',{provider:'codex'});
  sharedSessionMenu?.close();
  if(messageActions.pending&&messageActions.dialog.open){window.BridgeReadDiagnostics?.record('busy');return;}
  if(chatOpenPending?.id===id&&chatOpenPending.host===host&&chatOpenPending.generation===chatOpenGeneration){
    window.BridgeReadDiagnostics?.record('busy');return;
  }
  const openGeneration=++chatOpenGeneration,routeProvider=clientNavigation.provider;
  if(currentId===id&&currentHost===host&&chatTimeline&&!chatTimeline.abort.signal.aborted){
    chatTimeline.openGeneration=openGeneration;
    workbench.select(workbench.current?.chatId===workbench.current?.id?'chat':'child:'+id);
    $('app').classList.add('chat-open');
    syncCodexOfflineComposer();
    // Resume the retained listener before layout and read receipts. The
    // class observer will see the same selection and reuse its subscription.
    window.BridgeUpdates?.sync?.();
    renderChatTitle();window.BridgePresentation?.openChat();browserNavigation.sync();reportVisibleChat();return;
  }
  // The generation already blocks stale renders. Keep the subscription
  // until the new route is resolved and the previous timeline is disposed.
  let route, routeAccess;
  const known=listRows.find(row=>row.id===id&&row.host===host);
  try{
    route=known&&!known.attachedParentId?{rootId:id,cwd:known.cwd}:await workbench.resolveChat(id,host,async target=>{
      let meta;
      if(window.BridgeChatSyncCache?.supported()){
        try{meta=(await api(sessionUrl(target,'sync',host)+'&mode=recent&indexOnly=1',undefined,undefined,undefined,false,{mode:'route'})).meta;}
        catch(error){if(![404,405,501].includes(error.status))throw error;}
      }
      if(!meta)meta=(await api(sessionUrl(target,'timeline',host)+'&limit=1',undefined,undefined,undefined,false,{mode:'route'})).meta;
      if(target===id)routeAccess=meta.access;
      return meta;
    });
  }
  catch(error){
    if(openGeneration===chatOpenGeneration&&clientNavigation.provider===routeProvider){
      if(chatTimeline&&!chatTimeline.abort.signal.aborted){
        chatTimeline.openGeneration=openGeneration;
        if(!window.OfflineChatReader?.enabled)chatTimeline.wakeSync?.();
      }
      toast(error);
    }
    return;
  }
  if(openGeneration!==chatOpenGeneration||clientNavigation.provider!==routeProvider)return;
  messageActions.dialog.close();workbench.open(id,host,route);saveDraft();chatTimeline?.dispose();codexQuotes?.reset();currentId=id;currentHost=host;refreshEntryAccounts();codexDraftScope=null;codexDraftTouched=false;state=null;catalogStarted=false;workbench.current.access=sessionAccess(listRows.find(row=>row.id===id&&row.host===host)?.access);contextUsageControl.update(null);workModes.open(chatKey(id,host));attachments.open(chatKey(id,host));modelCatalogGeneration++;catalogData={models:null,skills:null};catalogResults={models:null,skills:null};catalogTasks={models:null,skills:null};skillIndex=new Map();skillTotal=0;skillPages=[];skillQuery={q:'',offset:0,limit:200};invalidSkills=new Set();skillRequest++;modelRequest++;modelTarget=null;fastModeControl.reset();$('model-dialog').close();notificationState={available:false,watching:false,notifyOnCompletion:false};notificationRequest++;$('notify-dialog').close();try{selectedSkills=new Set(JSON.parse(!draftGateway?sessionStorage.getItem('skills:'+chatKey(id,host))||'[]':'[]'));}catch{selectedSkills=new Set();}renderSkillPills();approvalStamp='';$('messages').replaceChildren();$('approvals').replaceChildren();$('queued').replaceChildren();$('message').value=!draftGateway?sessionStorage.getItem('draft:'+chatKey(id,host))||'':'';$('send-error').textContent='';renderChatTitle();$('status').textContent=t('连接中');$('welcome').hidden=true;$('chat').hidden=false;$('app').classList.add('chat-open');$('send').disabled=true;if(!browserNavigation.sync({provider:'codex',id,host}))history.replaceState(null,'','#'+id+'~'+encodeURIComponent(host));document.querySelectorAll('.session').forEach(n=>n.classList.toggle('selected',n.dataset.id===id&&n.dataset.host===host));const opening=workbench.current;
const pending=chatOpenPending={id,host,generation:openGeneration};
let timeline;
const active=()=>!$('app').hidden&&$('app').classList.contains('chat-open')&&clientNavigation.provider===routeProvider&&
  currentId===id&&currentHost===host&&workbench.current===opening&&
  (timeline?chatTimeline===timeline&&timeline.openGeneration===chatOpenGeneration:openGeneration===chatOpenGeneration);
const cacheKey=listIdentity?JSON.stringify([listIdentity,host,id]):'',authIdentity=listIdentity;
const syncScope=window.BridgeChatSync?.scope('codex',host,id,cacheKey)||'';
const offline=window.OfflineChatReader?.enabled;
$('model-button').disabled=!window.BridgeOfflineReads?.active();
syncCodexOfflineComposer();
const updates={kind:'session',provider:'codex',entry:isCodexEntry(host)?host:'',host,id};
const syncTarget=(offline||syncScope)&&window.BridgeChatSync?{scope:syncScope,offline,legacyScope:cacheKey,provider:'codex',title:known?.title,updates,
  url:sessionUrl(id,'sync',host),reconnectUrl:sessionUrl(id,'reconnect',host),request:api,authorized:()=>listIdentity===authIdentity&&!$('app').hidden}:undefined;
const initialSync=syncTarget?window.BridgeChatSync.begin(syncTarget,active):null;
window.BridgeReadDiagnostics?.record('prepare');
try{if(window.BridgeFeatures)await window.BridgeFeatures.load('chat');}
catch(error){
  window.BridgeReadDiagnostics?.record('assets-failed');
  initialSync?.cancel();
  if(active()){$('status').textContent=t('连接失败');$('send-error').textContent=t(error.message);}
  return;
}finally{if(chatOpenPending===pending)chatOpenPending=null;}
window.BridgeReadDiagnostics?.record('ready');
if(!active()){initialSync?.cancel();return;}
timeline=chatTimeline=new ChatTimeline({cacheKey,active,syncTarget,initialSync,updates,
  renderCachedContext:usage=>{
    if(active()&&listIdentity===authIdentity&&(!state||state.loadingHistory&&!state.contextUsage)){
      renderCodexContext({...usage,id,draftAccountIdentity:state?.draftAccountIdentity,preview:true,offline});
      composerToolbar?.requestSync();
    }
  },
  url:action=>sessionUrl(id,action,host),request:api,renderMeta:renderState,onReady:reportVisibleChat,onFile:(path,row,index,reader)=>{
    const session=workbench.current;if(!active()||!session||(session.chatId||session.id)!==id||session.host!==host)return;
    workbench.reviewTurn({row,index,readPatch:(...args)=>reader.readPatch(...args)});
  },onAgent:(agent,row)=>{
    const session=workbench.current;if(!active()||!session||(session.chatId||session.id)!==id||session.host!==host)return;
    workbench.reviewTurn({row,agent,readAgent:(agentId,signal)=>api(sessionUrl(id,'subagents',host)+'&id='+encodeURIComponent(agentId),undefined,signal)});
  },canEdit:()=>currentAccess().canEditMessages,renderText:(node,text,files,fullText)=>renderMarkdown(node,text,files,file=>timeline.fileUrl(file),{fullText}),onAction:(action,row,timeline)=>{if(!currentAccess().canEditMessages)return;const pendingKey='fork-edit:'+host+'|'+id;let pending;try{pending=JSON.parse(sessionStorage.getItem(pendingKey));}catch{}if(pending&&pending.sourceTurnId===row.turnId&&action==='edit'){sessionStorage.setItem('message-edit:'+timeline.url('message-action')+':'+row.key,pending.text);sessionStorage.removeItem(pendingKey);}return messageActions.open(action,row,timeline);},status:text=>{$('status').textContent=t(text);}});
  timeline.openGeneration=openGeneration;
  reconnectFailure=null;
  $('reconnect').disabled=false;
  window.BridgePresentation?.openChat();
  const reading=timeline.start();
  if(offline){void window.BridgeOfflineReads?.load(codexOfflineReadRoute());return reading;}
  const openingAccess=sessionAccess(known?.access||routeAccess);
  if(fromList&&visibleChat()&&ClientIdentity.codexSsh(host)&&openingAccess.source==='cli'&&
     openingAccess.canJoinLoadedCli===true&&openingAccess.canReconnect&&state?.connected!==true)
    void connectOpenedChat(timeline,id,host,true);
  if(openingAccess.source==='desktop'&&openingAccess.canReconnect&&!openingAccess.readOnly&&
     (!ClientIdentity.codexSsh(host)||(known?.access||routeAccess)?.source==='desktop'))void connectOpenedChat(timeline,id,host);
  await reading;
  if(!timeline.abort.signal.aborted&&workbench.current?.chatScroll?.has(id))$('timeline').scrollTop=workbench.current.chatScroll.get(id);
  if(!timeline.abort.signal.aborted){scheduleCatalog();loadNotificationState(id,host);}
}
let notificationState={available:false,watching:false,notifyOnCompletion:false},notificationRequest=0;
async function loadNotificationState(id=currentId,host=currentHost){
  const request=++notificationRequest;
  try{const result=await api(sessionUrl(id,'notifications',host));if(request!==notificationRequest||id!==currentId||host!==currentHost)return;notificationState=result;return true;}
  catch(e){if(request===notificationRequest&&id===currentId&&host===currentHost){$('notify-error').textContent=t(e.message);notificationState={...notificationState,error:e.message};}return false;}
}
async function openChatNotifications(){
  const key=chatKey();
  $('notify-error').textContent='';$('notify-dialog').showModal();
  for(const id of ['notify-enabled','notify-completion','notify-save'])$(id).disabled=true;
  const loaded=await loadNotificationState();
  if(!$('notify-dialog').open||key!==chatKey()||!loaded)return;
  $('notify-enabled').value=notificationState.requests||'inherit';
  $('notify-completion').value=notificationState.completion||'inherit';
  for(const id of ['notify-enabled','notify-completion','notify-save'])$(id).disabled=false;
  $('notify-channel-status').textContent=t(notificationState.available?'通知通道已开启':'尚未配置通知通道，请在第三方通知中配置。');
}
$('notify-form').onsubmit=async event=>{
  event.preventDefault();
  const id=currentId,host=currentHost,request=++notificationRequest;
  const body={requests:$('notify-enabled').value,completion:$('notify-completion').value};
  $('notify-save').disabled=true;$('notify-error').textContent='';
  try{
    const result=await api(sessionUrl(id,'notifications',host),body);
    if(request!==notificationRequest||id!==currentId||host!==currentHost)return;
    notificationState=result;$('notify-dialog').close();toast('聊天提醒设置已保存');
  }catch(e){if(request===notificationRequest&&id===currentId&&host===currentHost)$('notify-error').textContent=t(e.message);}
  finally{if(request===notificationRequest&&id===currentId&&host===currentHost){$('notify-save').disabled=false;}}
};
async function loadResetDynamicSetting(){
  const input=$('appearance-reset-dynamic'),gemini=$('appearance-gemini-reset');
  input.disabled=gemini.disabled=true;
  try{
    const value=await api('/api/accounts');input.checked=!!value.resetDynamicEnabled;input.disabled=false;
    gemini.closest('label').hidden=typeof value.geminiResetEnabled!=='boolean';
    gemini.checked=!!value.geminiResetEnabled;gemini.disabled=false;
  }
  catch(error){$('reset-dynamic-error').textContent=t(error.message);}
}
function geminiReset({check,...changes}={}){
  return api('/api/accounts/gemini-reset'+(check?'?check='+check:''),Object.keys(changes).length?changes:undefined);
}
$('appearance-gemini-reset').onchange=async event=>{
  const input=event.target;input.disabled=true;$('reset-dynamic-error').textContent='';
  try{const value=await geminiReset({enabled:input.checked});input.checked=value.enabled;input.disabled=false;}
  catch(error){$('reset-dynamic-error').textContent=t(error.message);await loadResetDynamicSetting();}
};
$('appearance-reset-dynamic').onchange=async event=>{
  const input=event.target;input.disabled=true;$('reset-dynamic-error').textContent='';
  try{const value=await api('/api/accounts/reset-dynamic',{enabled:input.checked});input.checked=value.resetDynamicEnabled;accountsPanel?.accept(value);if(value.resetDynamicEnabled&&accountsPanel?.visible())accountsPanel.refresh();}
  catch(error){$('reset-dynamic-error').textContent=t(error.message);await loadResetDynamicSetting();}
  finally{input.disabled=false;}
};
let notificationDefaultsRequest=0;
window.loadNotificationDefaults=async()=>{
  if(window.BridgeSharedRelay){$('appearance-reset-dynamic').closest('fieldset').hidden=true;return;}
  loadResetDynamicSetting();
  const request=++notificationDefaultsRequest;
  for(const id of ['notification-requests','notification-completions'])$(id).disabled=true;
  $('notification-settings-error').textContent='';
  if($('app').hidden)return;
  try{
    const result=await api('/api/notifications/defaults');if(request!==notificationDefaultsRequest)return;
    $('notification-requests').checked=result.requests;$('notification-completions').checked=result.completion;
    for(const id of ['notification-requests','notification-completions'])$(id).disabled=false;
  }catch(error){$('notification-settings-error').textContent=t(error.message);}
};
async function saveNotificationDefaults(){
  const body={requests:$('notification-requests').checked,completion:$('notification-completions').checked};
  for(const id of ['notification-requests','notification-completions'])$(id).disabled=true;
  try{await api('/api/notifications/defaults',body);if(currentId)await loadNotificationState();}
  catch(error){await window.loadNotificationDefaults();$('notification-settings-error').textContent=t(error.message);return;}
  await window.loadNotificationDefaults();
}
$('notification-requests').onchange=$('notification-completions').onchange=saveNotificationDefaults;
$('back').onclick=()=>{if(window.OfflineChatReader?.enabled)window.OfflineChatReader.leaveSession();saveDraft();workbench.cancelLocate();desktopSessions.onListEnter();workbench.rememberScroll();workbench.stopThumbnails();$('app').classList.remove('chat-open');syncCodexOfflineComposer();contextUsageControl.dialog?.close();if(!browserNavigation.sync(null))history.replaceState(null,'',location.pathname);loadList(true).catch(e=>toast(e));};
function applyEntryCapabilities(view){
  const caps=view?.access?.runtime==='wsl'||view?.endpointId?.startsWith('wsl:')?view.capabilities||{}:{};
  for(const [id,capability] of [['permissions-button','permissions'],['skills-button','skills']])$(id).hidden=caps[capability]===false;
  const sendCaps=view?.capabilities||{};
  $('send-mode').querySelector('[value=send]').disabled=sendCaps.sendModes?.send===false;
  const queue=$('send-mode').querySelector('[value=queue]');if(queue)queue.disabled=sendCaps.queue===false||sendCaps.sendModes?.queue===false;

  if(caps.skills===false){selectedSkills.clear();invalidSkills.clear();renderSkillPills();}
  if(caps.plan===false){workModes.selection='default';$('work-mode').value='default';}
  $('work-mode').hidden=caps.plan===false;
}
function modelEffortName(value){
  const labels={none:'无',minimal:'最低',low:'低',medium:'中',high:'高',xhigh:'极高',max:'Max',ultra:'Ultra'};
  return Object.hasOwn(labels,value)?t(labels[value]):value;
}
function renderComposerModel(view=state){
  const model=view?.model||'',rows=catalogData.models;
  if(renderComposerModel.catalog!==rows){
    renderComposerModel.catalog=rows;
    renderComposerModel.names=new Map(Array.isArray(rows)?rows.map(row=>[row.id,row.name]):[]);
  }
  const name=renderComposerModel.names?.get(model)||view?.modelDisplayName||model||t('模型');
  const effort=view?.effort?modelEffortName(view.effort):'';
  const modelName=$('model-name'),modelEffort=$('model-effort'),button=$('model-button');
  const fast=typeof FastModeControl!=='undefined'&&FastModeControl.mark?.(button,view,catalogResults.models);
  const effortText=effort?'· '+effort:'',title=[model||t('模型'),effort,fast&&t('Fast 模式')].filter(Boolean).join(' · ');
  if(modelName.textContent!==name)modelName.textContent=name;
  if(modelEffort.textContent!==effortText)modelEffort.textContent=effortText;
  if(modelEffort.hidden!==!effort)modelEffort.hidden=!effort;
  if(button.title!==title)button.title=title;
}
function renderCodexWorkModes(view=state,mode=composerToolbar?.actionMode()||'send',access=sessionAccess(view?.access)){
  const modesView=view?.access&&!access.canUseGoal
    ?{...view,goalRuntimeAvailable:false,capabilities:{...view.capabilities,goal:false}}:view;
  workModes.render(modesView,mode,sending);
  if(view?.access&&!access.canUseModes){$('work-mode').disabled=true;$('work-mode').value='default';}
}
function codexAttachmentsLocked(view,access){
  return sending||!!window.OfflineChatReader?.enabled||!access.canSend||
    (access.gateway==='rust'&&!view?.capabilities?.attachments&&!view?.capabilities?.projectReferences);
}
function cliNotice(view,access){
  if(chatTimeline?.joiningLoadedCli)return t('正在连接原 SSH 会话…');
  return t(reconnectFailure||view.connectionError)||t(access.canReconnect?'可先阅读聊天历史；继续时将连接或恢复原 CLI 会话。':access.reason||'CLI 聊天历史可阅读；当前无法继续此会话。');
}
function renderReconnectButton(view,access){
  const button=$('reconnect'),joining=chatTimeline?.joiningLoadedCli&&access.source==='cli';
  button.hidden=(!!view?.access||!!window.OfflineChatReader?.enabled||!!joining)&&!access.canReconnect;
  button.disabled=!window.OfflineChatReader?.enabled&&!!(joining||chatTimeline?.manualReconnect);
  button.textContent=t(joining?'正在连接…':access.source==='cli'?'继续会话':view?.rebuildRecommended||view?.desktopRestartRecommended?'重建连接':'重新连接');
}
function renderConnectionNotice(view,access){
  const reader=window.OfflineChatReader;
  const joinQuestions=access.questionJoinRequired===true&&access.canReconnect&&!reader?.enabled;
  $('notice').hidden=view.connected&&!joinQuestions;
  $('notice-text').textContent=view.readOnlyReason?t(view.readOnlyReason):access.source==='cli'?cliNotice(view,access):(view.access||reader?.enabled)&&!access.canReconnect?(t(access.reason)||t('已保存的历史可阅读；当前来源未提供远程控制。')):view.desktopRestartRecommended?t('尚未连接原桌面会话。可再次重建连接；若仍失败，可在应用管理中核对任务后重启 Codex。'):view.activating?t('正在自动连接；必要时会在电脑 Codex 中打开此聊天。'):view.connecting?t('正在连接桌面，可先阅读已保存的历史。'):reconnectFailure?t(reconnectFailure):view.rebuildRecommended?t('桌面连接已失效，建议重建连接。聊天历史和草稿会保留。'):t(view.connectionError)||t('暂未连接，可先阅读历史或点击重新连接。');
  if(joinQuestions)$('notice-text').textContent=t(reconnectFailure||'用当前登录继续会话后，即可回答问题。');
  renderReconnectButton(view,access);
  if(view.connected&&view.unverifiedHistoryCount&&!reader?.enabled){
    $('notice').hidden=false;
    $('notice-text').textContent=t('部分回复尚未核实，请在电脑端核对原会话。');
    $('reconnect').hidden=true;
  }
  if(window.OfflineChatReader?.enabled){
    OfflineChatReader.showStatus(view.offlineSync,view.offlineGaps);$('reconnect').hidden=false;
  }
  $('reconnect-manager').hidden=view.connected||!view.desktopRestartRecommended;
  const nativeClient=clientNavigation?.managementClients().find(client=>client.id==='codex');
  const canInitialize=!reader?.enabled&&!view.connected&&currentHost==='local'&&access.source==='desktop'&&nativeClient?.canInitializeDesktop===true;
  $('initialize-codex').hidden=!canInitialize;
  if(canInitialize&&nativeClient.desktopInitializationRequired&&!view.readOnlyReason&&!view.activating){
    $('notice-text').textContent=t('本次 Codex 未加载接入组件，请核对桌面任务后初始化连接。');
    $('reconnect').hidden=true;
  }
}
function renderState(view){
  applyEntryCapabilities(view);
  const reader=globalThis.window?.OfflineChatReader;
  if(!reader?.enabled&&view.connected&&typeof workbench!=='undefined'&&workbench.current?.id===currentId)
    workbench.bindWorkspace?.(view.cwd,view.draftAccountIdentity,draftGateway);
  if(!reader?.enabled&&view.connected&&view.draftAccountIdentity&&currentId){
    void window.BridgeOfflineComposer?.observe({provider:'codex',host:currentHost,session:currentId},{
      gateway:draftGateway||window.BridgeChatSyncCache?.owner?.gatewayId,account:view.draftAccountIdentity,canSend:sessionAccess(view.access).canSend,title:view.title,
    }).catch(()=>{});
  }
  renderCodexContext(view);state=view;
  if(typeof codexQuota!=='undefined'&&!reader?.enabled&&codexQuota.key!==(codexQuota.context()?.key??null))void codexQuota.refresh();
  if(window.BridgeOfflineReads&&!reader?.enabled)saveCodexOfflineQuota();if(!reader?.enabled&&typeof bindCodexDraft==='function')bindCodexDraft(view);
  if(typeof syncCodexOfflineComposer==='function')syncCodexOfflineComposer();
  if(typeof messageManagement!=='undefined')messageManagement?.reconcile();
  if(typeof document!=='undefined')for(const dialog of document.querySelectorAll('dialog[data-permission-runtime]')){
    if(!view.connected||dialog.dataset.permissionThread!==currentId||dialog.dataset.permissionHost!==currentHost||
       dialog.dataset.permissionRuntime!==(view.access?.runtime||'desktop'))dialog.close();
  }
  if(view.connected)reconnectFailure=null;
  const access=reader?.enabled?sessionAccess({source:'history'}):sessionAccess(view.access),limited=!!view.access||!!reader?.enabled;
  const attachmentsLocked=codexAttachmentsLocked(view,access);
  if(attachments.locked!==attachmentsLocked)attachments.setLocked(attachmentsLocked);
  $('permissions-button').dataset.permissionMode=view.permissionMode||'';
  const permissionText=t({'ask':'请求批准','auto-review':'帮我批准','full-access':'完全访问'}[view.permissionMode]||'权限');if($('permissions-button').textContent!==permissionText)$('permissions-button').textContent=permissionText;
  $('permissions-button').disabled=!view.connected||!access.canChangePermissions;
  if($('model-dialog').open&&modelTarget===chatKey())syncModelDialog(view);
  renderChatTitle(view);
  renderComposerModel(view);
  $('status').textContent=!view.connected?(view.loadingHistory?t('读取历史中'):view.activating?t('正在恢复会话…'):access.source==='cli'?t('历史记录'):view.connecting?t('连接桌面中'):t('历史记录')):view.requests.length?t('等待回应'):view.status==='active'?t('运行中'):t('已连接');
  $('status').classList.toggle('offline',!view.connected);
  renderConnectionNotice(view,access);
  renderChatProgress($('working'),{agentName:'Codex',active:view.status==='active',compacting:view.contextCompacting,waiting:!!view.requests.length,connected:!!view.connected});if(!view.connected&&view.status!=='active')$('working').hidden=true;$('stop').hidden=view.status!=='active'||!view.connected||!access.canInterrupt;
  const canResume=view.connected&&view.capabilities?.resumeTask===true&&access.canResumeTask===true&&!access.readOnly;
  $('send').disabled=view.loadingHistory||view.activating||sending||!attachments.ready()||(!access.canSend&&!canResume);
  $('message').disabled=limited&&!access.canSend;
  $('attach-button').disabled=attachmentsLocked;
  $('model-button').disabled=!window.BridgeOfflineReads?.active()&&limited&&!access.canChangeModel;
  $('skills-button').disabled=limited&&!access.canSelectSkills;
  if(access.canChangeModel||access.canSelectSkills)scheduleCatalog();
  $('send-mode').disabled=limited&&!access.canSend;
  $('send-mode').querySelector('[value=steer]').disabled=!access.canSend||view.capabilities?.steer===false||view.capabilities?.sendModes?.steer===false;
  renderCodexWorkModes(view,undefined,access);
  workbench.current.access=access;
  // Parent workspace identity is resolved before opening the native child route.
  chatTimeline?.refreshActions();
  renderApprovals(access.canApprove?view.requests:[],!!(view.connected&&access.canApprove));renderQueue(view.submissions||[]);
  if(typeof composerToolbar!=='undefined')composerToolbar?.prediction?.sync();
  if(typeof composerCommands!=='undefined')composerCommands.refresh();
}
function jsonPretty(value){return typeof value==='string'?value:JSON.stringify(value,null,2);}
async function respondToRequest(id,host,requestId,response){
  const timeline=chatTimeline;
  const result=await api(sessionUrl(id,'respond',host),{requestId,response});
  // Refresh the authoritative request list after the receipt, even if the
  // stream event arrived first. Never replay the write or dismiss by timeout.
  if(timeline&&timeline===chatTimeline&&currentId===id&&currentHost===host){
    if(timeline.sync?.afterWrite)void timeline.sync.afterWrite();
    else void timeline.sync?.readChange();
  }
  return result;
}
function approvalScope(){
  return JSON.stringify([draftGateway,listIdentity,'codex',currentHost,currentId,state?.draftAccountIdentity||codexDraftScope?.account||'']);
}
function bindApproval(card,request){
  const id=currentId,host=currentHost,scope=approvalScope();
  const current=()=>scope===approvalScope()&&card.parentElement===$('approvals');
  const check=async()=>{
    const timeline=chatTimeline;
    if(!current()||!timeline||timeline.sync?.watching?.()===false||timeline.sync?.reading)return false;
    const result=timeline.sync?await (timeline.sync.recheckRequests?.()??timeline.sync.readChange()):await timeline.start();
    return result!==false&&timeline===chatTimeline&&timeline.sync?.watching?.()!==false&&current();
  };
  (codexReceipts??=new ChatApprovalUI.Receipts()).bind(card,scope,ChatApprovalUI.identity(request),check);
  card.answerRequest=async response=>{
    if(card.wasMounted&&card.parentElement!==$('approvals'))return;
    const token=codexReceipts.begin(card);
    if(!token)return;
    const finish=status=>codexReceipts.finish(token,status,$('approvals'));
    const error=card.querySelector('.error');
    if(error)error.textContent='';
    approvalBusy++;setLanguageBusy();
    try{
      const result=await respondToRequest(id,host,request.id,response);
      if(['ignored','unknown','uncertain'].includes(result?.status)){finish(result.status);return;}
      if(response.action==='skip'){
        if(result?.status!=='skipped'){finish('unknown');return;}
        const mounted=finish(null);
        if(!mounted||scope!==approvalScope())return;
        const remaining=[...$('approvals').children].flatMap(node=>{
          const row=node.approvalRequest;
          if(!row)return [];
          if(node!==mounted)return [row];
          const questions=row.params.questions.filter(q=>q.id!==response.questionId);
          return questions.length?[{...row,params:{...row.params,questions}}]:[];
        });
        renderApprovals(remaining);toast('已在远程跳过');return;
      }
      if(!result||result.ok===false||result.status&&!['accepted','queued','ready'].includes(result.status))
        throw Error(result?.message||'发送失败');
      const answer=request.method==='bridge/requestUserInputAsync'&&result.status==='accepted'&&!result.duplicate&&result.answerState;
      const status=result.status==='queued'?'queued':answer==='received'?'received':'accepted';
      const mounted=finish(status);
      if(mounted&&scope===approvalScope()){
        if(answer==='answered')renderApprovals([...$('approvals').children].filter(n=>n!==mounted).map(n=>n.approvalRequest));
        bumpRecency(id,host);toast(status==='queued'?'已加入待发送队列':'已发送回应');
        mounted.accepted?.(response);
      }
    }catch(e){
      if(ChatApprovalUI.uncertain(e)){finish('unknown');return;}
      const target=finish(null)?.querySelector('.error');
      if(target)target.textContent=t(e.message);
    }finally{approvalBusy--;setLanguageBusy();}
  };
  return card;
}
function renderApprovals(requests,authoritative=true){
  const scope=approvalScope(),language=BridgeI18n.language();
  const stamp=ChatApprovalUI.identity([scope,language,requests,authoritative]);
  if(stamp===approvalStamp)return;
  approvalStamp=stamp;
  if(authoritative)codexReceipts?.reconcile(scope,new Set(requests.map(ChatApprovalUI.identity)));
  const container=$('approvals'),previous=new Map([...container.children].map(card=>[card.dataset.request,card])),kept=new Set();
  let position=0;
  for(const request of requests){
    const old=previous.get(String(request.id)),requestStamp=ChatApprovalUI.identity([scope,language,request]);
    const mount=card=>{
      card.approvalRequest=request;card.requestStamp=requestStamp;card.wasMounted=true;kept.add(card);
      const before=container.children[position++];
      if(before!==card)container.insertBefore(card,before||null);
    };
    if(old?.requestStamp===requestStamp){mount(old);continue;}
    if(request.method==='bridge/requestUserInputAsync'&&request.supported){
      mount(renderAsyncApproval(request,old?.receiptScope===scope?old:null));continue;
    }
    if(request.supported&&request.params?.computerUse){mount(renderComputerApproval(request));continue;}
    if(request.method==='item/plan/requestImplementation'&&request.supported){mount(renderPlanApproval(request));continue;}
    const card=el('section','approval');card.dataset.request=String(request.id);
    const params=request.params||{}, method=request.method;
    const heading=method.includes('requestUserInput')?t('Codex 需要你的回复'):method.includes('fileChange')?t('允许修改文件？'):method.includes('commandExecution')?t('允许运行此命令？'):method.includes('permissions')?t('允许本轮权限？'):t('待确认请求');ChatApprovalUI.heading(card,method.includes('requestUserInput')?'问题':heading,method.includes('requestUserInput'));
    const controls={};
    if(!request.supported){card.append(el('p','',params.message||t('请在桌面 App 处理此请求')));mount(card);continue;}if(params.reason)card.append(el('p','',params.reason));
    if(params.command)card.append(el('pre','',jsonPretty(params.command)));
    if(params.cwd)card.append(el('p','muted',params.cwd));for(const key of ['changes','grantRoot','permissions','networkApprovalContext'])if(params[key])card.append(el('pre','',jsonPretty(params[key])));
    const form=el('form');
    if(method.includes('requestUserInput')){for(const question of params.questions||[]){const field=ChatApprovalUI.question(question);form.append(field);controls[question.id]=field.answer;}}
    else if(method==='mcpServer/elicitation/request'){if(params.message)form.append(el('p','',params.message));
    const schema=params.requestedSchema||{};for(const [key,field] of Object.entries(schema.properties||{})){const label=el('label','',field.title||key);let input;
    if(field.enum){input=el('select');input.append(new Option(t('请选择…'),''));for(const [i,value] of field.enum.entries())input.append(new Option(field.enumNames?.[i]||String(value),String(value)));}else{input=el('input');input.type=field.type==='boolean'?'checkbox':['number','integer'].includes(field.type)?'number':'text';
    if(input.type==='number')input.step=field.type==='integer'?'1':'any';}input.required=(schema.required||[]).includes(key)&&input.type!=='checkbox';
    if(field.description)label.append(el('p','muted',field.description));label.append(input);form.append(label);controls[key]=()=>input.type==='checkbox'?input.checked:input.value===''?undefined:['number','integer'].includes(field.type)?Number(input.value):input.value;}}const actions=el('div','actions'),error=el('p','error');
    const submit=response=>card.answerRequest(response);
    const isInput=method.includes('requestUserInput'),isMcp=method==='mcpServer/elicitation/request';
    const yes=el('button','primary',isInput?t('发送'):t('本次允许'));yes.type='submit';
    const available=params.availableDecisions;
    const canAccept=!available||available.includes('accept');
    if(isInput||isMcp||canAccept)actions.append(yes);
    if(!isInput){const no=el('button','secondary',t('拒绝'));no.type='button';no.onclick=()=>submit(isMcp?{action:'decline'}:{decision:'decline'});
    if(!available||available.includes('decline'))actions.append(no);
    if(method.includes('commandExecution')||method.includes('fileChange')||isMcp){const cancel=el('button','secondary',t('取消'));cancel.type='button';cancel.onclick=()=>submit(isMcp?{action:'cancel'}:{decision:'cancel'});
    if(!available||available.includes('cancel'))actions.append(cancel);}}form.onsubmit=event=>{event.preventDefault();
    if(isInput){const answers={};for(const [key,get] of Object.entries(controls)){const value=get();
    if(!value.trim()){error.textContent=t('请回答所有问题');return;}answers[key]=[value];}submit({answers});}
    else if(isMcp){const content={};for(const [key,get] of Object.entries(controls)){const value=get();
    if(value!==undefined)content[key]=value;}submit({action:'accept',content});}else submit({decision:'accept'});};form.append(actions,error);card.append(form);
    mount(bindApproval(card,request));
  }
  for(const card of [...container.children])if(!kept.has(card))card.remove();
}
function renderAsyncApproval(request, previous){
  const card=el('section','approval'),form=el('form'),error=el('p','error');
  card.dataset.request=String(request.id);ChatApprovalUI.heading(card,'问题',true);
  const controls={},fields=new Map([...(previous?.querySelectorAll('[data-question]')||[])].map(node=>[node.dataset.question,node]));
  const submit=response=>card.answerRequest(response);
  for(const question of request.params.questions){
    const prior=fields.get(String(question.id)),signature=ChatApprovalUI.identity(question);
    const field=prior?.questionIdentity===signature?prior:ChatApprovalUI.question(question);
    field.questionIdentity=signature;
    field.querySelector('.actions')?.remove();
    field.append(ChatApprovalUI.questionActions({skip:()=>submit({action:'skip',questionId:question.id}),send:request.params.questions.length===1}));
    const select=field.querySelector('select');
    if(select){
      select.options[0].textContent=t('请选择…');
      if(question.allowCustom!==false)select.options[select.options.length-1].textContent=t('自行填写');
    }
    const reply=field.querySelector('textarea');
    if(reply){reply.placeholder=t('回复…');reply.setAttribute('aria-label',t('输入你的回复'));}
    controls[question.id]=field.answer;form.append(field);
  }
  const singleQuestion=request.params.questions.length===1;
  form.onsubmit=event=>{
    event.preventDefault();const answers={};
    for(const [key,get] of Object.entries(controls)){
      const value=get();if(!value.trim()){error.textContent=t('请回答所有问题');return;}answers[key]=[value];
    }
    submit({answers});
  };
  if(!singleQuestion)form.append(ChatApprovalUI.questionActions());
  form.append(error);card.append(form);
  return bindApproval(card,request);
}

function renderComputerApproval(request){
  const card=el('section','approval'),computer=request.params.computerUse;
  card.dataset.request=String(request.id);ChatApprovalUI.heading(card,'允许使用电脑应用？');card.append(el('p','',computer.app));
  if(request.params.message)card.append(el('p','',request.params.message));
  const actions=el('div','actions'),error=el('p','error');card.append(actions,error);
  function choice(label,response,primary=false){const button=el('button',primary?'primary':'secondary',t(label));button.type='button';button.onclick=()=>card.answerRequest(response);actions.append(button);}
  if(computer.persistModes.includes('always'))choice('始终允许',{action:'accept',persist:'always'});
  choice('拒绝',{action:'decline'});
  if(computer.persistModes.includes('session'))choice('允许此对话',{action:'accept',persist:'session'},true);
  else choice('本次允许',{action:'accept'},true);
  return bindApproval(card,request);
}
function renderPlanApproval(request){
  const key=chatKey(currentId,currentHost),card=el('section','approval plan-approval');
  card.dataset.request=String(request.id);ChatApprovalUI.heading(card,'计划已就绪');
  const details=el('details'),summary=el('summary','',t('查看计划')),content=el('div','plan-content');
  renderMarkdown(content,request.params.planContent||'',[],()=>null);details.append(summary,content);card.append(details);
  const label=el('label','',t('修改意见（可选）')),input=el('textarea');input.rows=2;input.maxLength=20000;label.append(input);card.append(label);
  const actions=el('div','actions'),yes=el('button','primary',t('按照当前规划结果执行')),revise=el('button','secondary',t('按照修改意见继续规划')),error=el('p','error');
  yes.type=revise.type='button';actions.append(yes,revise);card.append(actions,error);
  function updateActions(){
    const hasFeedback=!!input.value.trim();
    yes.disabled=!!card.replyStatus||hasFeedback;revise.disabled=!!card.replyStatus||!hasFeedback;
    yes.className=hasFeedback?'secondary':'primary';revise.className=hasFeedback?'primary':'secondary';
  }
  card.updateActions=updateActions;input.oninput=updateActions;updateActions();
  async function submit(action){
    if(card.replyStatus)return;
    if(action==='implement'&&input.value.trim()){updateActions();return;}
    if(action==='revise'&&!input.value.trim()){error.textContent=t('请填写修改意见');return;}
    const response=action==='implement'?{action}:{action,text:input.value};
    return card.answerRequest(response);
  }
  card.accepted=({action})=>{
    workModes.selection=action==='implement'?'default':'plan';
    sessionStorage.setItem('work-mode:'+key,workModes.selection);workModes.render();
  };
  yes.onclick=()=>submit('implement');revise.onclick=()=>submit('revise');
  return bindApproval(card,request);
}
async function ignoreSubmission(value){
  const scope=currentId===value.threadId&&currentHost===value.host?codexDraftScope:null;
  const result=await api('/api/accounts/ignore-submission',value);
  const key='pending:'+chatKey(value.threadId,value.host);
  try{if(JSON.parse(sessionStorage.getItem(key))?.id===value.submissionId)sessionStorage.removeItem(key);}catch{}
  if(composerDrafts.temporaryPending.get(key)?.id===value.submissionId)composerDrafts.temporaryPending.delete(key);
  if(scope)await composerDrafts.settleSend(scope,value.submissionId,null,'ignore');
  if(currentId===value.threadId&&currentHost===value.host&&state){state.submissions=(state.submissions||[]).filter(row=>row.id!==value.submissionId);renderQueue(state.submissions);}
  return result;
}
function renderQueue(rows){
  $('queued').replaceChildren();
  const pending=codexDraftScope&&composerDrafts?.pendingRecords(codexDraftScope,{temporary:sessionStorage,temporaryKey:'pending:'+chatKey()})||[];
  if(rows.length||pending.length){const manage=el('button','plain',t('消息管理'));manage.type='button';manage.onclick=openMessageManagement;$('queued').append(manage);}
  const target=currentId,host=currentHost;
  for(const row of rows){
    const text=typeof row?.text==='string'?row.text:String(row?.text??'');
    const card=el('div','queue-card'),reply=text.startsWith('<send_user_message_question_reply>');
    card.append(el('strong','',row.status==='queued'?t('等待当前任务完成'):t('发送结果待确认')),el('p','',reply?t('问题回复'):text));
    if(row.attachments?.length)card.append(el('small','muted',t('附件：')+row.attachments.join('、')));
    if(row.status==='queued'){
      const cancel=el('button','plain',t('撤回待发送消息'));
      cancel.onclick=async()=>{try{await api(sessionUrl(target,'queue',host),{id:row.id});toast('已撤回');}catch(e){toast(e.message);}};card.append(cancel);
    }else{
      card.append(el('p','muted',t('请检查聊天记录。网关不会自动重发这条消息。')));
      const ignore=el('button','plain',t('忽略'));
      ignore.onclick=async()=>{
        if(state?.temporary)return openMessageManagement();
        if(!window.confirm(t('忽略只会移除未确认提示，不会撤回或重发消息。请先检查聊天记录。')))return;
        ignore.disabled=true;
        try{accountsPanel?.accept(await ignoreSubmission({threadId:target,submissionId:row.id,host}));toast('已忽略未确认记录');}
        catch(e){ignore.disabled=false;toast(e.message);}
      };if(!window.BridgeSharedRelay)card.append(ignore);
    }
    $('queued').append(card);
  }
}
function uuid(){const bytes=crypto.getRandomValues(new Uint8Array(16));bytes[6]=(bytes[6]&15)|64;bytes[8]=(bytes[8]&63)|128;const h=[...bytes].map(x=>x.toString(16).padStart(2,'0')).join('');return h.slice(0,8)+'-'+h.slice(8,12)+'-'+h.slice(12,16)+'-'+h.slice(16,20)+'-'+h.slice(20);}
async function resumeCodexTask(){
  const access=currentAccess();
  if(sending||!currentId||composerToolbar.localCompose||access.readOnly||(!access.canSend&&access.canResumeTask!==true)||!state?.connected||
     !['idle','systemError'].includes(state.status)||state.capabilities?.resumeTask!==true||
     $('message').value.trim()||attachments.rows.length||codexQuotes?.quotes.length)return;
  const target=currentId,targetHost=currentHost,turnId=state.resumeTurnId;
  if(!turnId){
    $('send-error').textContent=t('原生任务已变化或正在等待确认，请刷新后再继续');
    window.BridgePresentation?.showError();
    return;
  }
  const key='resume-task:'+JSON.stringify([draftGateway,targetHost,target,state.provider,state.draftAccountIdentity,turnId]);
  let id;try{id=sessionStorage.getItem(key);}catch{}
  if(!id){id=uuid();try{sessionStorage.setItem(key,id);}catch{}}
  sending=true;composerToolbar.requestSync?.();$('send-error').textContent='';
  try{
    const result=await api(sessionUrl(target,'continue-task',targetHost),{id,turnId});
    if(result.status!=='accepted')throw Error(t('继续任务的结果尚未确认，请核对原会话；再次点击不会重复执行。'));
    bumpRecency(target,targetHost);toast('已请求继续原生任务');
  }catch(error){
    if(currentId===target&&currentHost===targetHost){$('send-error').textContent=t(error.message);window.BridgePresentation?.showError();}
  }finally{sending=false;composerToolbar.requestSync?.();}
}
$('composer').onsubmit=async event=>{
  event.preventDefault();
  if($('message').value.startsWith('/')&&await composerCommands.consume())return;
  if(composerToolbar.localCompose){
    const key='pending:'+chatKey();
    let provisional=composerDrafts?.temporaryPending.get(key);
    try{provisional=JSON.parse(sessionStorage.getItem(key))||provisional;}catch{}
    if(sending||composerDrafts?.pendingRecords(codexDraftScope,{temporary:sessionStorage,temporaryKey:key}).length||
       provisional?.id&&provisional.gateway===draftGateway&&provisional.target===chatKey()){
      $('send-error').textContent=t('上次发送结果尚未确认，请检查聊天记录或先处理未确认记录。');return;
    }
    if(!attachments.ready()||['plan','goal'].includes(workModes.selection)){
      $('send-error').textContent=t(!attachments.ready()?'仍有附件需要联网后上传。草稿已保留。':'特殊工作模式需联网发送。草稿已保留。');return;
    }
    if(invalidSkills.size){$('send-error').textContent=t('已选 Skill 已失效，请刷新列表后重新选择');return;}
    const text=codexQuotes?.serialize($('message').value)??$('message').value;
    if(text.length>100000){$('send-error').textContent=t('消息含引用超过 100000 字符，请缩短后发送');return;}
    $('send-error').textContent='';
    const keyForAttachments=attachments.key, skills=selectedSkills;
    const body={text,mode:'send',workMode:'default',uiLocale:BridgeI18n.locale(),attachments:attachments.ids(),skills:[...skills].sort()};
    const references=attachments.references();if(references.length)body.references=references;
    return composerToolbar.enqueueOffline(body,(content,sameView)=>{
      attachments.clear(keyForAttachments,[...content.attachments]);
      for(const id of content.skills)skills.delete(id);
      if(sameView){
        codexQuotes?.restore(codexQuotes.quotes.filter(quote=>!content.quotes.has(JSON.stringify(quote))));
        renderSkillPills();
      }
    });
  }
  if(composerToolbar.actionMode()==='resume')return resumeCodexTask();
  if(sending||!currentId||!currentAccess().canSend)return;
  const rawText=$('message').value,submittedQuotes=JSON.stringify(codexQuotes?.quotes||[]),text=codexQuotes?codexQuotes.serialize(rawText):rawText;
  if(text.length>100000){$('send-error').textContent=t('消息含引用超过 100000 字符，请缩短后发送');return;}
  if(!attachments.ready()){toast('请等待附件上传完成');return;}
  const attachmentIds=attachments.ids(),references=attachments.references(),submittedAttachmentIds=attachments.rows.map(row=>row.id);if(!text.trim()&&!submittedAttachmentIds.length)return;
  const mode=composerToolbar.actionMode(),workMode=workModes.value(mode);
  if(state?.capabilities?.sendModes?.[mode]===false||mode==='queue'&&state?.capabilities?.queue===false||mode==='steer'&&state?.capabilities?.steer===false)return;
  if(workMode==='goal'&&submittedAttachmentIds.length){$('send-error').textContent=t('目标模式暂不支持附件');return;}
  if(invalidSkills.size){$('send-error').textContent=t('已选 Skill 已失效，请刷新列表后重新选择');return;}
  const skills=[...selectedSkills].sort(),scope=codexDraftScope;
  const body={text,mode,skills,workMode,attachments:attachmentIds,uiLocale:BridgeI18n.locale()};if(references.length)body.references=references;
  const revision=saveDraft()?.revision,submittedProvisional=codexProvisionalDrafts.get(chatKey());
  const submittedKey=chatKey(),legacyKey='pending:'+submittedKey;let legacy=composerDrafts.temporaryPending.get(legacyKey);try{legacy=JSON.parse(sessionStorage.getItem(legacyKey))||legacy;}catch{}
  const matchingLegacy=legacy?.id&&legacy.gateway===draftGateway&&legacy.target===submittedKey&&(!legacy.account||legacy.account===scope?.account);
  const sameLegacy=matchingLegacy&&['text','mode','workMode','skills','attachments','references','uiLocale'].every(field=>JSON.stringify(legacy[field])===JSON.stringify(body[field]));
  const attempt=uuid(),target=currentId,targetHost=currentHost,submittedTimeline=chatTimeline;
  const reading=submittedTimeline&&window.BridgeChatReading?.trackSend?.($('timeline'));
  let pending,usedDurable=false;
  sending=true;
  try{
    if(matchingLegacy&&legacy.text===body.text&&!sameLegacy){$('send-error').textContent=t('上次发送结果尚未确认，请检查聊天记录或先处理未确认记录。');renderQueue(state?.submissions||[]);messageManagement?.reconcile();return;}
    if(scope&&composerDrafts){pending=await composerDrafts.beginSend(scope,body,sameLegacy?legacy.id:uuid(),attempt,!!sameLegacy);usedDurable=!!pending;if(!pending&&composerDrafts.pendingSend(scope)){pending={blocked:true};}if(usedDurable&&sameLegacy&&!pending.blocked){composerDrafts.temporaryPending.delete(legacyKey);try{sessionStorage.removeItem(legacyKey);}catch{}}}
    if(pending?.blocked){$('send-error').textContent=t('上次发送结果尚未确认，请检查聊天记录或先处理未确认记录。');renderQueue(state?.submissions||[]);messageManagement?.reconcile();return;}
    if(!pending){pending=sameLegacy?legacy:{id:uuid(),gateway:draftGateway,target:submittedKey,account:scope?.account||'',...body};
      pending={...pending,attempts:[...(sameLegacy&&Array.isArray(legacy.attempts)?legacy.attempts:[]),attempt],untracked:!!(sameLegacy&&(legacy.untracked||!Array.isArray(legacy.attempts)))};composerDrafts.temporaryPending.set(legacyKey,pending);try{sessionStorage.setItem(legacyKey,JSON.stringify(pending));}catch{} }
    attachments.setLocked(true);renderCodexWorkModes(state,mode);$('send').disabled=true;$('send-error').textContent='';
    const result=await api(sessionUrl(target,'send',targetHost),{...body,id:pending.id});
    if(reading?.accepted(result)&&submittedTimeline===chatTimeline&&visibleChat()===submittedKey&&
        composerDrafts.key(scope)===composerDrafts.key(codexDraftScope))submittedTimeline.showLatest();
    if(currentId===target&&currentHost===targetHost)chatTimeline?.wakeSync();
    if(result.status==='ignored')throw Error(t('这条未确认记录已忽略，请刷新后重新编辑消息。'));
    if(result.status==='unknown')throw Error(t('消息可能已送达，请检查聊天记录。再次点击不会重复提交。'));
    bumpRecency(target,targetHost);
    const sameRevision=usedDurable?composerDrafts.load(scope)?.revision===revision:$('message').value===rawText&&JSON.stringify(codexQuotes?.quotes||[])===submittedQuotes;
    let confirmed=usedDurable?await composerDrafts.settleSend(scope,pending.id,attempt,'confirm',revision):false;
    if(!usedDurable){let saved=composerDrafts.temporaryPending.get(legacyKey);try{saved=JSON.parse(sessionStorage.getItem(legacyKey))||saved;}catch{}confirmed=saved?.id===pending.id&&saved.attempts?.includes(attempt);if(confirmed){composerDrafts.temporaryPending.delete(legacyKey);try{sessionStorage.removeItem(legacyKey);}catch{}}}
    if(confirmed&&submittedProvisional&&JSON.stringify(codexProvisionalDrafts.get(chatKey(target,targetHost)))===JSON.stringify(submittedProvisional)){codexProvisionalDrafts.delete(chatKey(target,targetHost));try{sessionStorage.removeItem('draft:'+chatKey(target,targetHost));sessionStorage.removeItem('skills:'+chatKey(target,targetHost));}catch{}}
    if(confirmed)attachments.clear(chatKey(target,targetHost),submittedAttachmentIds);
    if(confirmed&&sameRevision&&$('message').value===rawText&&JSON.stringify(codexQuotes?.quotes||[])===submittedQuotes){
      if(!usedDurable)try{sessionStorage.removeItem('draft:'+chatKey(target,targetHost));}catch{}
      workModes.submitted(chatKey(target,targetHost),workMode);
      if(currentId===target&&currentHost===targetHost&&composerDrafts.key(codexDraftScope)===composerDrafts.key(scope)){
        restoringComposer=true;$('message').value='';codexQuotes?.reset();selectedSkills.clear();renderSkillPills();restoringComposer=false;
        composerToolbar.saveOfflineDraft?.(codexOfflineDraft.read());
        window.BridgePresentation?.resizeMessage();
      }
    }
    if(workMode==='goal')toast(result.activation?.status==='queued'?t('目标已创建，启动已排队'):result.activation?t('目标已创建，正在启动'):t('已提交目标请求，等待桌面确认'));
    else if(result.status==='queued')toast(t('已加入待发送队列'));
  }catch(error){
    // Only an explicit pre-submission rejection permits changing this request.
    // Unknown delivery and network failures retain their original pending ID.
    if(error.status===400&&error.code==='send_not_submitted'){
      if(usedDurable)await composerDrafts.settleSend(scope,pending.id,attempt,'reject');
      else {let saved=composerDrafts.temporaryPending.get(legacyKey);try{saved=JSON.parse(sessionStorage.getItem(legacyKey))||saved;}catch{}if(saved?.id===pending.id&&saved.attempts?.includes(attempt)){saved.attempts=saved.attempts.filter(value=>value!==attempt);if(!saved.untracked&&!saved.attempts.length){composerDrafts.temporaryPending.delete(legacyKey);try{sessionStorage.removeItem(legacyKey);}catch{}}else{composerDrafts.temporaryPending.set(legacyKey,saved);try{sessionStorage.setItem(legacyKey,JSON.stringify(saved));}catch{}}}}
    }
    if(currentId===target&&currentHost===targetHost){$('send-error').textContent=t(error.message);window.BridgePresentation?.showError();}
    if(error.code!=='send_not_submitted'&&currentId===target&&currentHost===targetHost)await messageManagement?.reconcile();
  }
  finally{reading?.cancel();sending=false;attachments.setLocked(codexAttachmentsLocked(state,currentAccess()));renderCodexWorkModes();$('send').disabled=!state||state.loadingHistory||state.activating||!attachments.ready()||!currentAccess().canSend;composerToolbar.requestSync?.();}
};
$('message').onkeydown=event=>{if(event.key==='Enter'&&(event.metaKey||event.ctrlKey)){event.preventDefault();$('composer').requestSubmit();}};
function chatCommandActions(chat,provider,button){
  if(!chat?.id)return [];
  const context=sessionMenuContext(chat,provider);
  return ComposerCommands.session(context,view=>getSessionMenu().show(context,{element:button},view));
}
composerToolbar=new ComposerToolbar({form:$('composer'),tools:$('composer').querySelector('.composer-tools'),bottom:$('composer').querySelector('.compose-bottom'),actions:$('composer').querySelector('.compose-actions'),input:$('message'),body:$('composer-body'),hint:$('mode-hint'),onPreferenceChange:()=>renderCodexWorkModes(),sendState:()=>({running:state?.status==='active',hasDraft:!!$('message').value.trim()||attachments.rows.length>0||!!codexQuotes?.quotes.length,resumeAvailable:state?.connected&&state?.capabilities?.resumeTask===true,pending:sending,sending}),workMode:$('work-mode'),controls:{model:$('model-button'),quota:codexQuota.root,skills:$('skills-button'),permissions:$('permissions-button'),context:contextUsageControl.button,attachments:$('attach-button'),sendMode:$('send-mode')}});
document.addEventListener('bridge-hot-offline',()=>{
  if(isCodexClient(clientNavigation.provider)&&currentId){
    syncCodexOfflineComposer();
    if(state)renderState(state);
    attachments.setLocked(codexAttachmentsLocked(state,currentAccess()));
    composerToolbar.requestSync();
  }else desktopSessions.updateComposer();
});
for(const event of ['bridge-auth-lost','bridge-logged-out'])document.addEventListener(event,()=>{
  composerToolbar.setOfflineRoute(null,false);
  desktopSessions.toolbar.setOfflineRoute(null,false);
});
workModes.onRender=()=>composerToolbar.requestSync();
// The shell and cached toolbar can upgrade independently on mobile.
$('open-suggestion-settings')?.addEventListener('click',()=>{
  const toolbar=isCodexClient(clientNavigation.provider)?composerToolbar:desktopSessions.toolbar;
  if(toolbar?.prediction?.openSettings)void toolbar.prediction.openSettings(true);
  else toast('建议设置暂时无法打开');
});
composerToolbar.bindPredictions?.({
  context:(settings=false)=>{
    if(!isCodexClient(clientNavigation.provider)||$('app').hidden||window.OfflineChatReader?.enabled)return null;
    const hasSession=!!(currentId&&state?.id===currentId&&$('app').classList.contains('chat-open')&&!$('chat').hidden);
    if(!settings&&!hasSession)return null;
    const view=hasSession?state:{};
    return {view,hasSession,name:'Codex',localCodex:currentHost==='local',manageUpdate:()=>clientNavigation.openManager(),identity:[listIdentity,currentHost,currentId,codexActiveAccountId],
      hasHistory:!!(view.messageCount||view.messages?.length||chatTimeline?.rows?.size),
      preferenceScope:[listIdentity,draftGateway,currentHost,'codex'],supportsEffort:!view.provider||view.provider==='openai',
      reason:!view.connected?'当前仅能浏览历史，连接后可使用接入提供的建议':'当前接入尚未提供建议，已保存的设置将在支持时生效',
      path:sessionUrl(currentId,'prediction',currentHost),canSend:hasSession&&currentAccess().canSend,
      busy:sending,draft:attachments.rows.length||codexQuotes?.quotes.length||selectedSkills.size};
  },
  catalog:()=>cachedCodexModels()||loadCatalogKind('models'),
  readPrompt:(body,signal,current)=>api('/api/suggestion-prompt',body,signal,current,true,undefined,{optional:true}),
  effortName:modelEffortName,
  request:({path,turn,token,generate,options},signal)=>api(path,{sourceTurnId:turn,predictionId:token,generate,...(options?{options}:{})},signal,
    ()=>!signal.aborted&&state?.composerPrediction?.id===token,true,undefined,{optional:true}),
  notify:toast,
});
const composerCommands=new ComposerCommands({input:$('message'),
  scope:()=>currentId&&desktopSessions.provider==='codex'&&!$('chat').hidden?skillScope():null,
  lookup:lookupCommandSkill,
  actions:name=>[...ComposerCommands.controls({model:$('model-button'),skills:$('skills-button'),permissions:$('permissions-button'),context:contextUsageControl,workMode:$('work-mode')}),
    ...chatCommandActions({...state,id:currentId,host:currentHost},'codex',$('message')),
    {id:'new',label:'新聊天',enabled:!$('new-chat').disabled,run:()=>$('new-chat').click()},
    {id:'side',label:'侧边聊天',enabled:!!state&&currentAccess().canUseSideChat,run:()=>workbench.sideChat()},
    ...commandSkills(name)],onError:toast});
desktopSessions.commandActions=()=>[...chatCommandActions({...desktopSessions.state,id:desktopSessions.sid},desktopSessions.provider,desktopSessions.input),
  {id:'new',label:'新聊天',enabled:!$('new-chat').disabled,run:()=>$('new-chat').click()}];

$('stop').onclick=async()=>{
  const access=currentAccess();if(!access.canInterrupt)return;
  const body={};
  if(access.gateway==='rust'){
    if(!state?.activeTurnId)return;
    body.expectedTurnId=state.activeTurnId;
  }
  try{
    const result=await api(sessionUrl(currentId,'stop',currentHost),body);
    toast(result?.status==='unknown'?'结果待核对，请检查桌面原会话':'已请求停止');
  }catch(e){toast(e.message);}
};
$('reconnect').onclick=async()=>{
  const access=currentAccess();if(!access.canReconnect||$('reconnect').disabled)return;
  const id=currentId,host=currentHost,timeline=chatTimeline,rebuild=state?.rebuildRecommended||state?.desktopRestartRecommended;
  if(timeline)timeline.manualReconnect=true;
  $('reconnect').disabled=true;reconnectFailure=null;
  try{
    const result=await api(sessionUrl(id,'reconnect',host),{activate:true,...(rebuild?{rebuild:true}:{})});
    if(id===currentId&&host===currentHost&&timeline===chatTimeline&&!timeline?.abort?.signal.aborted){
      if(access.gateway==='rust')await timeline?.refreshMeta();
      else if(result?.connected&&!state?.connected)void timeline?.sync?.readChange?.();
    }
  }
  catch(e){if(id===currentId&&host===currentHost&&timeline===chatTimeline){reconnectFailure=e.message;$('notice').hidden=false;$('notice-text').textContent=t(e.message);toast(e.message);}}
  finally{
    if(timeline)timeline.manualReconnect=false;
    if(id===currentId&&host===currentHost&&timeline===chatTimeline)$('reconnect').disabled=false;
  }
};
$('reconnect-manager').onclick=()=>clientNavigation.openManager();
$('initialize-codex').onclick=async()=>{
  const button=$('initialize-codex');if(button.disabled)return;button.disabled=true;
  try{await clientNavigation.initialize('codex');}finally{button.disabled=false;}
};
document.querySelectorAll('[data-close]').forEach(button=>button.onclick=()=>$(button.dataset.close).close());
function cachedCodexModels(){
  const identity=state?.modelCatalogIdentity||'',scope=JSON.stringify([listIdentity,currentId,currentHost,state?.provider,identity]);
  return window.BridgeModelCatalogCache.read(modelCatalogs,[listIdentity,currentHost,'codex'],identity)||(catalogResults.models?._scope===scope?catalogResults.models:null);
}
async function loadCatalogKind(kind,refresh=false){
  if(kind!=='models')throw Error(t('未知目录类型'));
  if(refresh)modelCatalogGeneration++;
  const target=currentId,targetHost=currentHost,provider=state?.provider,generation=modelCatalogGeneration;
  const accountIdentity=state?.modelCatalogIdentity||'',draftAccount=state?.draftAccountIdentity,gatewayIdentity=listIdentity;
  if(window.BridgeOfflineReads?.active())return;
  const identity=JSON.stringify([gatewayIdentity,target,targetHost,provider,accountIdentity]);
  if(!refresh&&catalogTasks[kind]?.identity===identity)return catalogTasks[kind];
  const request=api('/api/sessions/'+target+'/catalog?kind='+kind+(refresh?'&refresh=true':'')).then(value=>{
    if(currentId!==target||currentHost!==targetHost||state?.provider!==provider||(state?.modelCatalogIdentity||'')!==accountIdentity||listIdentity!==gatewayIdentity||generation!==modelCatalogGeneration)throw Error(t('聊天已切换'));
    if(accountIdentity&&value?.cache?.identity!==accountIdentity)throw Object.assign(Error(t('账号已切换，请重新打开模型设置')),{code:'model_identity_changed'});
    const payload=value?.[kind]??value?.data??value;
    if(!Array.isArray(payload)){
      const actual=payload===null?'null':typeof payload;
      throw Error(t('模型目录返回无效')+' ('+kind+': '+actual+')');
    }
    catalogData[kind]=payload.map(row=>{
      if(typeof row==='string')return {id:row,name:row};
      const id=row?.id||row?.model;
      return typeof id==='string'&&id?{...row,id,name:row.name||row.displayName||id}:null;
    }).filter(Boolean);
    const result={...value,kind,[kind]:catalogData[kind],_scope:identity};
    catalogResults[kind]=result;
    if(accountIdentity&&value?.cache?.identity===accountIdentity){Object.assign(result,window.BridgeModelCatalogCache.write(modelCatalogs,[gatewayIdentity,targetHost,'codex'],result));catalogData[kind]=result[kind];}
    if(state?.draftAccountIdentity===draftAccount)window.BridgeOfflineReads?.saveModels({provider:'codex',host:targetHost,session:target},draftAccount,result);
    renderComposerModel();
    return result;
  }).finally(()=>{if(catalogTasks[kind]===request)catalogTasks[kind]=null;});
  request.identity=identity;catalogTasks[kind]=request;
  return request;
}
let skillCatalogScope='';
function skillScope(){
  return JSON.stringify([listIdentity,currentHost,currentId,state?.draftAccountIdentity||codexActiveAccountId,state?.cwd||'',state?.provider||'']);
}
function canPickCommandSkill(){
  return !!state&&!!currentId&&currentAccess().canSelectSkills&&!$('skills-button').hidden&&!$('skills-button').disabled&&!composerToolbar.localCompose;
}
function commandSkills(name){
  if(!name||!canPickCommandSkill()||skillCatalogScope!==skillScope())return [];
  return ComposerCommands.skillActions(skillIndex.values(),{name,enabled:!sending,select:skill=>selectCodexSkill(skill,true)});
}
// The dialog owns its scroll position, paging and filter. Search later pages without replacing it.
async function lookupCommandSkill(name){
  if(!canPickCommandSkill())return true;
  const scope=skillScope(),generation=skillRequest;
  if(skillCatalogScope===scope&&catalogResults.skills&&!skillQuery.q&&skillPages.length>=skillTotal)return true;
  const value=await api('/api/sessions/'+currentId+'/catalog?kind=skills&q='+encodeURIComponent(name)+'&limit='+skillQuery.limit+'&offset=0');
  if(generation!==skillRequest||scope!==skillScope()||!canPickCommandSkill()||!Array.isArray(value?.skills))return false;
  if(skillCatalogScope&&scope!==skillCatalogScope)return false;
  skillCatalogScope=scope;
  for(const skill of value.skills)if(skill?.id&&skill.name===name)skillIndex.set(skill.id,skill);
  return true;
}
function resetSkillCatalog(){
  skillCatalogScope='';
  clearTimeout(skillSearchTimer);$('skill-search').value='';$('skill-list').scrollTop=0;skillRequest++;
  catalogData.skills=[];catalogResults.skills=null;catalogTasks.skills=null;
  skillIndex=new Map();skillTotal=0;skillPages=[];skillQuery={q:'',offset:0,limit:200};invalidSkills=new Set();
}
async function loadSkills({refresh=false,append=false}={}){
  const target=currentId,targetHost=currentHost,scope=skillScope();
  if(skillCatalogScope&&scope!==skillCatalogScope)resetSkillCatalog();
  skillCatalogScope=scope;
  const query={...skillQuery};
  if(!refresh&&!append&&catalogResults.skills)return catalogResults.skills;
  if(!refresh&&!append&&catalogTasks.skills)return catalogTasks.skills;
  if(refresh){
    skillRequest++;catalogTasks.skills=null;catalogResults.skills=null;skillPages=[];skillQuery.offset=0;invalidSkills=new Set();skillIndex.clear();
    $('skill-list').scrollTop=0;
  }
  query.offset=refresh?0:skillQuery.offset;
  const generation=skillRequest;
  const requestKey=chatKey(target,targetHost)+'|'+query.q+'|'+query.offset;
  if(!append&&catalogTasks.skills?.key===requestKey&&catalogTasks.skills?.generation===generation)return catalogTasks.skills;
  const ids=[...selectedSkills].slice(0,8);
  const path='/api/sessions/'+target+'/catalog?kind=skills&q='+encodeURIComponent(query.q)+'&limit='+query.limit+'&offset='+query.offset+(refresh?'&refresh=true':'')+ids.map(id=>'&id='+encodeURIComponent(id)).join('');
  const request=api(path).then(value=>{
    if(currentId!==target||currentHost!==targetHost||generation!==skillRequest||scope!==skillScope())return value;
    const rows=Array.isArray(value?.skills)?value.skills:[];
    if(!Array.isArray(value?.skills))throw Error(t('模型目录返回无效')+' (skills: '+(value?.skills===null?'null':typeof value?.skills)+')');
    if(refresh||!append)skillPages=[];
    const existing=refresh||!append?new Set():new Set(skillPages.map(row=>row.id));
    for(const row of rows){if(!existing.has(row.id)){skillPages.push(row);existing.add(row.id);}}
    catalogData.skills=skillPages;
    for(const row of [...rows,...(Array.isArray(value.selectedSkills)?value.selectedSkills:[])])if(row?.id)skillIndex.set(row.id,row);
    skillTotal=Math.max(0,Number(value.total)||0);
    skillQuery.offset=skillPages.length;
    catalogResults.skills=value;
    const valid=new Set((Array.isArray(value.selectedSkills)?value.selectedSkills:[]).map(row=>row.id));
    const checked=new Set(ids);
    invalidSkills=new Set([...selectedSkills].filter(id=>checked.has(id)?!valid.has(id):invalidSkills.has(id)));
    renderSkillPills();renderSkills();renderSkillCache(value);$('skills-error').textContent=[...(value.errors||[]),value.refreshError].filter(Boolean).join('\n');
    composerCommands.refresh();
    return value;
  }).finally(()=>{
    if(catalogTasks.skills===request&&generation===skillRequest)catalogTasks.skills=null;
  });
  request.key=requestKey;request.generation=generation;catalogTasks.skills=request;
  return request;
}
function renderSkillCache(value){
  const node=$('skills-cache');if(!node)return;
  const state=value?.cache?.state;
  node.textContent=state==='stale'?t('正在显示缓存 Skill，后台会自动刷新。'):state==='legacy'?t('正在显示旧版缓存 Skill，后台会自动刷新。'):'';
}
function scheduleCatalog(){
  const access=currentAccess();if(state?.loadingHistory||catalogStarted||!currentId||!(access.canChangeModel||access.canSelectSkills))return;
  catalogStarted=true;const timeline=chatTimeline,generation=chatOpenGeneration,catalogGeneration=modelCatalogGeneration;
  // Run after the current timeline render, and discard work for a replaced chat/account.
  setTimeout(()=>{if(generation===chatOpenGeneration&&catalogGeneration===modelCatalogGeneration&&timeline===chatTimeline&&!timeline?.abort.signal.aborted)startCatalog();},0);
}
function startCatalog(){
  loadCatalogKind('models').catch(()=>{});
  resetSkillCatalog();loadSkills().catch(()=>{});
}
function resetModelCatalog(){
  modelCatalogGeneration++;catalogData.models=null;catalogResults.models=null;catalogTasks.models=null;
  modelRequest++;modelTarget=null;fastModeControl.reset();$('model-dialog').close();
}
function updateModelScrollHint(){
  const list=$('model-options');
  $('model-list-field').classList.toggle('has-more',list.scrollHeight-list.clientHeight-list.scrollTop>1);
}
$('model-options').addEventListener('scroll',updateModelScrollHint,{passive:true});
if(typeof ResizeObserver!=='undefined')new ResizeObserver(updateModelScrollHint).observe($('model-options'));
function renderModelChoices(){
  const list=$('model-options');list.replaceChildren();
  const models=Array.isArray(catalogData?.models)?catalogData.models:[],byId=new Map(models.map(model=>[model.id,model]));
  for(const option of $('model-select').children){
    if(!option.value)continue;
    const row=el('label','model-choice'),input=el('input'),name=el('span','model-choice-name'),check=el('span','model-choice-check','✓');
    input.type='radio';input.name='model-choice';input.value=option.value;input.checked=option.value===$('model-select').value;input.disabled=modelSaving;
    const baseId=option.value.split('/').at(-1),base=byId.get(baseId),routed=option.value.includes('/')&&!!base;
    name.textContent=option.textContent.includes('\ufffd')?(base?.name?.includes('\ufffd')?baseId:base?.name||baseId):option.textContent;
    row.title=option.value==='__custom__'?name.textContent:option.value;
    check.setAttribute('aria-hidden','true');
    input.onchange=()=>{if(!input.checked)return;$('model-select').value=input.value;modelSelectionRevision++;renderEfforts();};
    row.append(input,name);
    if(routed)row.append(el('small','model-choice-badge',t('聚合')));
    row.append(check);list.append(row);
  }
  const selected=list.querySelector('input:checked')?.closest('label');
  if(selected)list.scrollTop=selected.offsetTop-(list.clientHeight-selected.clientHeight)/2;
  updateModelScrollHint();
}
function renderEffortChoices(){
  const list=$('effort-options');list.replaceChildren();
  const count=$('effort-select').children.length;
  list.hidden=!count;
  list.style.setProperty('--effort-columns',count<=4?Math.max(1,count):count<=6?3:4);
  for(const option of $('effort-select').children){
    const row=el('label','effort-choice'),input=el('input'),name=el('span','',modelEffortName(option.value));
    input.type='radio';input.name='effort-choice';input.value=option.value;input.checked=option.value===$('effort-select').value;input.disabled=modelSaving||$('effort-select').disabled;
    input.onchange=()=>{if(input.checked){$('effort-select').value=input.value;$('effort-select').onchange();}};
    row.append(input,name);list.append(row);
  }
}
function selectedModelId(){
  const id=$('model-select').value;
  return id==='__custom__'?$('custom-model').value.trim():id;
}
function modelDraft(){
  return {model:selectedModelId(),
    effort:$('custom-effort').hidden?$('effort-select').value:$('custom-effort').value.trim(),...fastModeControl.payload()};
}
function updateModelSave(){
  const missing=$('effort-select').required&&!$('effort-select').value;
  const message=t('所选思考强度已不可用，请重新选择模型或思考强度。');
  if(missing)$('model-error').textContent=message;
  else if($('model-error').textContent===message)$('model-error').textContent='';
  $('model-save').disabled=modelIdentityInvalid||modelScope!==modelScopeKey()||!state?.connected||!selectedModelId()||missing;
}
function renderEfforts({effort=state?.effort,keepFast=false,retain=false}={}){
  const id=$('model-select').value,models=Array.isArray(catalogData?.models)?catalogData.models:[];
  const selected=selectedModelId(),model=models.find(m=>m.id===selected);
  for(const input of $('model-options').querySelectorAll('input'))input.checked=input.value===id;
  $('custom-model-label').hidden=id!=='__custom__';$('custom-model').required=id==='__custom__';
  const options=Array.isArray(model?.efforts)?model.efforts:[],select=$('effort-select'),manual=$('custom-effort');
  if(!keepFast)fastModeControl.select(id);
  const sameModel=selected===(state?.model||catalogResults.models?.currentModel);
  const preserve=retain||(sameModel&&effort&&fastModeControl.available());
  select.replaceChildren(...options.map(value=>new Option(value,value)));
  select.required=!!options.length;select.disabled=!options.length;
  select.value=options.includes(effort)?effort:preserve?'':options.includes(model?.defaultEffort)?model.defaultEffort:options[0]||'';
  manual.hidden=!!options.length;manual.disabled=manual.hidden;
  manual.value=!manual.hidden&&(retain||sameModel)?effort||'':'';
  renderEffortChoices();
  updateModelSave();
}
function renderModelSelection(catalog,retained){
  const current=retained?retained.model:state?.model||catalog.currentModel;
  const models=Array.isArray(catalog.models)?catalog.models:[],known=models.some(m=>m.id===current);
  $('model-select').value=known?current:!retained&&catalog.modelSource==='api'&&models.length?'':'__custom__';
  $('custom-model').value=current||'';
  $('model-error').textContent=catalog.modelSource==='api'&&!known&&models.length?t('当前聊天模型不在上游列表中，请选择可用模型后应用。'):'';
  renderModelChoices();fastModeControl.open(catalog,state,$('model-select').value,retained?.fastMode);
  renderEfforts({effort:retained?retained.effort:state?.effort||catalog.currentEffort,keepFast:true,retain:!!retained});
}
function syncModelDialog(view){
  const {catalog,view:previous}=fastModeControl;
  fastModeControl.sync(view);
  if(!catalog||modelSaving||modelIdentityInvalid)return;
  if(modelScope!==modelScopeKey()){$('model-save').disabled=true;return;}
  // History may open the picker before the desktop supplies its live settings.
  if(view.connected&&!modelSelectionRevision&&!fastModeControl.dirty&&
     (!previous?.connected||previous.model!==view.model||previous.effort!==view.effort)){
    renderModelSelection(catalog);
  }else if(previous?.connected!==view.connected)updateModelSave();
}
async function openModelDialog(forceRefresh=false){
  if(window.BridgeOfflineReads?.active()){if(!forceRefresh)return openCodexOfflineRead('models');return;}
  if(modelSaving)return;
  $('model-refresh').disabled=true;
  if(!forceRefresh||modelScope!==modelScopeKey())modelSelectionRevision=0;
  const previous=forceRefresh&&modelScope===modelScopeKey()?modelDraft():null,selectionRevision=modelSelectionRevision;
  const request=++modelRequest,target=chatKey();modelTarget=target;modelIdentityInvalid=modelIdentityInvalid&&modelScope===modelScopeKey();modelScope=modelScopeKey();fastModeControl.reset();
  $('model-form').querySelectorAll('input,select,button').forEach(n=>n.disabled=false);
  const identity=state?.modelCatalogIdentity||'',scope=JSON.stringify([listIdentity,currentId,currentHost,state?.provider,identity]),cached=cachedCodexModels();
  const active=()=>request===modelRequest&&target===chatKey()&&scope===JSON.stringify([listIdentity,currentId,currentHost,state?.provider,state?.modelCatalogIdentity||'']);
  const showCatalog=catalog=>{
    window.BridgeOfflineReads?.saveModels(codexOfflineReadRoute(),state?.draftAccountIdentity,catalog);
    const retained=modelSelectionRevision!==selectionRevision||fastModeControl.dirty?modelDraft():previous;
    catalogData.models=catalog.models;catalogResults.models=catalog;
    $('model-select').replaceChildren(...(catalog.modelSource==='api'?[new Option(t('请选择上游模型'),'')]:[]),...(Array.isArray(catalog.models)?catalog.models:[]).map(m=>new Option(m.name,m.id)),new Option(t('自定义模型…'),'__custom__'));
    const updated=catalog.cache?.updatedAt;$('model-updated').textContent=[catalog.modelError?t(catalog.modelError):'',Number.isFinite(updated)&&updated>0?t('更新于：')+new Date(updated*1000).toLocaleString(BridgeI18n.locale()):''].filter(Boolean).join(' · ');
    renderModelSelection(catalog,retained);
  };
  renderCodexQuota();codexQuota.refresh();
  $('model-error').textContent='';if(cached?.models?.length)showCatalog(cached);else{$('model-updated').textContent='';$('model-select').replaceChildren(new Option(t('读取模型列表…'),''));$('model-options').textContent=t('读取模型列表…');$('effort-options').replaceChildren();$('custom-effort').hidden=true;$('custom-effort').value='';$('model-save').disabled=true;}if(!$('model-dialog').open)$('model-dialog').showModal();
  try{
    const catalog=await loadCatalogKind('models',forceRefresh);
    if(!active()){if(request===modelRequest)$('model-dialog').close();return;}
    modelIdentityInvalid=false;showCatalog(catalog);
  }catch(e){if(active()){
    if(e.code==='model_identity_changed'||modelIdentityInvalid){modelIdentityInvalid=true;$('model-error').textContent=t(e.message);$('model-updated').textContent='';$('model-save').disabled=true;return;}
    if(!cached?.models?.length)showCatalog({models:[],fastMode:{allowed:false}});
    $('model-updated').textContent=t(e.message)+' · '+t('可手动填写模型');
  }}
  finally{if(request===modelRequest)$('model-refresh').disabled=false;}
}
$('model-button').onclick=()=>openModelDialog();
$('model-refresh').onclick=()=>openModelDialog(true);
$('model-select').onchange=()=>{modelSelectionRevision++;renderEfforts();};
$('custom-model').oninput=()=>{modelSelectionRevision++;renderEfforts();};
$('effort-select').onchange=()=>{modelSelectionRevision++;updateModelSave();};
$('custom-effort').oninput=()=>{modelSelectionRevision++;};
$('model-form').onsubmit=async event=>{
  event.preventDefault();if(window.BridgeOfflineReads?.active()||modelSaving||modelIdentityInvalid||modelScope!==modelScopeKey()||modelTarget!==chatKey()||$('model-save').disabled)return;
  const request=modelRequest,target=currentId,host=currentHost;
  const {model,effort,...speed}=modelDraft();
  const body={model,...(effort?{effort}:{}),...speed};
  modelSaving=true;fastModeControl.setBusy(true);$('model-form').querySelectorAll('input,select,button').forEach(n=>n.disabled=true);$('model-save').disabled=true;$('model-error').textContent='';
  try{
    const result=await api(sessionUrl(target,'settings',host),body);
    if(request===modelRequest&&chatKey(target,host)===chatKey()){$('model-dialog').close();toast(result.confirmed?t('桌面模型设置已同步'):t('桌面已接受设置，等待同步'));}
  }catch(e){if(request===modelRequest&&chatKey(target,host)===chatKey())$('model-error').textContent=t(e.message);}
  finally{modelSaving=false;if(request===modelRequest){$('model-form').querySelectorAll('input,select,button').forEach(n=>n.disabled=false);fastModeControl.setBusy(false);renderEfforts({effort,keepFast:true,retain:true});}}
};
function renderSkillPills(){
  $('skill-count').textContent=selectedSkills.size?'('+selectedSkills.size+')':'';
  $('skill-pills').replaceChildren();
  for(const id of selectedSkills){
    const skill=skillIndex.get(id),invalid=invalidSkills.has(id);
    const pill=el('button','skill-pill'+(invalid?' invalid':''),(skill?.displayName||(invalid?t('已失效 Skill'):t('已选 Skill')))+' ×');
    pill.type='button';pill.onclick=()=>{codexDraftTouched=true;selectedSkills.delete(id);invalidSkills.delete(id);renderSkillPills();renderSkills();composerToolbar.saveOfflineDraft?.();};
    $('skill-pills').append(pill);
  }
  if(codexDraftScope||codexDraftTouched&&draftGateway)saveDraft();else if(currentId&&!draftGateway)sessionStorage.setItem('skills:'+chatKey(),JSON.stringify([...selectedSkills]));
}
function selectCodexSkill(skill,checked){
  if(skillCatalogScope!==skillScope()||skillIndex.get(skill.id)?.name!==skill.name||!currentAccess().canSelectSkills)return false;
  if(checked&&!selectedSkills.has(skill.id)&&selectedSkills.size>=8){toast('最多选择 8 个 Skill');return false;}
  codexDraftTouched=true;
  if(checked){selectedSkills.add(skill.id);invalidSkills.delete(skill.id);}else selectedSkills.delete(skill.id);
  renderSkillPills();composerToolbar.saveOfflineDraft?.();
  return true;
}
function renderSkills(){
  const scope=skillCatalogScope,list=$('skill-list'),rows=Array.isArray(catalogData?.skills)?catalogData.skills:[];
  const search=$('skill-search').value.toLocaleLowerCase();
  const visible=search===skillQuery.q.toLocaleLowerCase()?rows:rows.filter(skill=>[skill.name,skill.displayName,skill.description].join(' ').toLocaleLowerCase().includes(search));
  list.replaceChildren();
  for(const skill of visible){
    const label=el('label','skill-option');
    const input=el('input');input.type='checkbox';input.value=skill.id;input.checked=selectedSkills.has(skill.id);
    input.onchange=()=>{if(scope!==skillScope()||!selectCodexSkill(skill,input.checked))input.checked=selectedSkills.has(skill.id);};
    const content=el('span');content.append(el('strong','',skill.displayName),el('small','',skill.description));
    label.append(input,content);list.append(label);
  }
  if(!visible.length)list.append(el('p','muted',t('没有匹配的 Skill')));
}
async function openSkills(refresh=false){
  if(!currentId)return;$('skills-error').textContent='';if(!$('skills-dialog').open)$('skills-dialog').showModal();
  if(catalogData.skills?.length)renderSkills();
  else $('skill-list').textContent=t('正在读取已安装 Skill…');
  try{await loadSkills({refresh});renderSkills();renderSkillPills();}
  catch(e){
    if(catalogData.skills?.length)renderSkills();
    else $('skill-list').textContent=t('Skill 加载失败，请点击刷新重试');
    $('skills-error').textContent=t(e.message);renderSkillPills();
  }
}
function skillScroll(){
  const list=$('skill-list');
  if(skillTotal>skillPages.length&&list.scrollHeight-list.clientHeight-list.scrollTop<240&&!catalogTasks.skills)loadSkills({append:true}).catch(e=>toast(e));
}
$('skills-button').onclick=()=>openSkills();$('skills-refresh').onclick=()=>openSkills(true);
$('skill-list').onscroll=skillScroll;
$('skill-search').oninput=()=>{clearTimeout(skillSearchTimer);skillSearchTimer=setTimeout(()=>{skillRequest++;skillQuery.q=$('skill-search').value;skillQuery.offset=0;skillPages=[];catalogData.skills=[];catalogResults.skills=null;catalogTasks.skills=null;$('skill-list').scrollTop=0;renderSkills();loadSkills().catch(e=>{$('skills-error').textContent=t(e.message);});},200);};
window.addEventListener('pagehide',saveDraft);
function startFromLink(token){stopConfirmation();return start(token).catch(error=>{if(error.startupCancelled)return;if(window.BridgeBootstrap?.failed(error.status,error.name==='AbortError'))return;showLogin();$('login-error').textContent=t('无法连接网关，请检查网络后重新加载。');});}
startFromLink(initialPairingToken);initialPairingToken=null;
window.BridgeOpenChatLink=hash=>{
  if($('app').hidden||!csrf||typeof hash!=='string'||!clientNavigation.chatTarget(hash))return false;
  clientNavigation.openChatLink(hash,openChat).catch(error=>toast(error));return true;
};
window.addEventListener('hashchange',()=>{const token=takePairingToken();if(token!==null)startFromLink(token);else if(!$('app').hidden&&(!browserNavigation.enabled()||history.state?.bridgeNavigation!==1))clientNavigation.openChatLink(location.hash,openChat).catch(error=>toast(error));});
function setLanguageBusy(){$('phone-language').disabled=!!(approvalBusy||creatingChat);$('appearance-language').disabled=$('phone-language').disabled;}
$('phone-language').value=BridgeI18n.language();
$('phone-language').onchange=()=>{
  if(approvalBusy||creatingChat)return;
  const replies=[...$('approvals').querySelectorAll('input,textarea,select')].map(node=>({value:node.value,checked:node.checked}));
  BridgeI18n.setLanguage($('phone-language').value);BridgeI18n.apply();if(typeof accountsPanel!=="undefined")accountsPanel?.render();renderSourceFilter();renderList();
  $('new-chat-help').textContent=t($('new-chat-type').value==='cli'?'选择已有 CLI 项目目录，在此创建聊天。':'选择已有项目，或不选择项目创建独立聊天。电脑会打开这条聊天。');
  $('new-chat-submit').textContent=t($('new-chat-type').value==='desktop'?'创建并打开':'创建聊天');
  for(const id of ['login-error','send-error','model-error','skills-error','new-chat-error','notify-error','pushplus-error','toast'])$(id).textContent=t($(id).textContent);
  for(const option of $('new-chat-project').options){const project=newChatProjects.find(p=>p.key===option.value);option.textContent=project?project.name:t(option.value==='__directory__'?'选择其他目录…':'不选择项目');}
  for(const option of $('new-chat-entry').options){const environment=newChatEnvironments.find(row=>row.key===option.value);if(environment?.host==='local')option.textContent=(environment.name||environment.hostLabel||'此电脑').replace('此电脑',t('此电脑'));}
  if($('model-select').querySelector('[value=__custom__]'))$('model-select').querySelector('[value=__custom__]').textContent=t('自定义模型…');
  if($('model-dialog').open){renderModelChoices();renderEffortChoices();}
  if(state){approvalStamp='';renderState(state);[...$('approvals').querySelectorAll('input,textarea,select')].forEach((node,i)=>{if(replies[i]){node.value=replies[i].value;node.checked=replies[i].checked;if(node.tagName==='SELECT')node.dispatchEvent(new Event('change'));}});}
  if(chatTimeline)chatTimeline.relabel();messageActions.relabel();
  workbench.relabel();attachments.render();renderActivity();
  renderSkillPills();if(catalogData)renderSkills();
};
BridgeI18n.apply();

let notificationChannelBusy=false,selectedNotificationChannel='',notificationListRequest=0,notificationCommonLoaded=false;
const defaultWebhookBodyTemplate=JSON.stringify({event:'{{event}}',title:'{{title}}',body:'{{body}}',session_name:'{{session_name}}',url:'{{url}}'},null,2);
let savedWebhookFields=null,webhookTemplates={},webhookResolvedProvider='generic',revealedWebhookUrl='',webhookRevealRequest=0;
let webhookConfig={},selectedWebhookId='legacy',creatingWebhook=false;
function webhookRows(){return webhookConfig.webhookEndpoints||[{...webhookConfig,webhookId:'legacy',webhookName:t('默认 Webhook')}];}
function currentWebhook(){return webhookRows().find(row=>row.webhookId===selectedWebhookId)||{};}
function renderWebhookList(){
  $('webhook-endpoint-list').replaceChildren();
  const rows=[...webhookRows()];if(!rows.some(row=>row.webhookId==='legacy'))rows.unshift({webhookId:'legacy',webhookName:t('默认 Webhook')});
  $('webhook-endpoints').hidden=!(webhookConfig.webhookEndpoints||rows).length;
  for(const row of rows){const button=document.createElement('button');button.type='button';button.className='plain';button.dataset.webhookId=row.webhookId;button.setAttribute('aria-current',String(!creatingWebhook&&selectedWebhookId===row.webhookId));button.textContent=[row.webhookName||t('默认 Webhook'),row.webhookUrlDisplay||'',t(row.webhookEnabled?'已启用':'未启用')].filter(Boolean).join(' · ');button.onclick=()=>selectWebhook(row.webhookId);$('webhook-endpoint-list').append(button);}
  $('webhook-delete').hidden=creatingWebhook||!webhookRows().some(row=>row.webhookId===selectedWebhookId);
}
function selectWebhook(id){if(notificationChannelBusy)return;if(webhookDirty()){$('webhook-error').textContent=t('请先保存或取消当前修改。');return;}selectedWebhookId=id;creatingWebhook=false;renderWebhookChannel(currentWebhook());renderWebhookList();$('webhook-error').textContent='';}
function webhookUrlDraft(){return $('webhook-url').value===revealedWebhookUrl?'':$('webhook-url').value.trim();}
function selectedWebhookTemplate(){return webhookTemplates[$('webhook-provider').value==='auto'?webhookResolvedProvider:$('webhook-provider').value]||webhookTemplates.generic||defaultWebhookBodyTemplate;}
function switchWebhookTemplate(){const current=$('webhook-body-template').value;if(!current.trim()||(current===defaultWebhookBodyTemplate||Object.values(webhookTemplates).includes(current)))$('webhook-body-template').value=selectedWebhookTemplate();}
function hideWebhookUrl(){webhookRevealRequest++;if(revealedWebhookUrl&&$('webhook-url').value===revealedWebhookUrl)$('webhook-url').value='';revealedWebhookUrl='';$('webhook-url').type='password';$('webhook-url-eye').textContent=t('显示地址');$('webhook-url-eye').setAttribute('aria-label',t('显示地址'));}
async function toggleWebhookUrl(){
  if($('webhook-url').type==='text'){hideWebhookUrl();return;}
  if($('webhook-url').value||!savedWebhookHasUrl){$('webhook-url').type='text';$('webhook-url-eye').textContent=t('隐藏地址');$('webhook-url-eye').setAttribute('aria-label',t('隐藏地址'));return;}
  const request=++webhookRevealRequest,before=$('webhook-url').value,host=currentHost,chat=currentId,token=csrf;
  const id=selectedWebhookId;try{const result=await api('/api/notifications/channels/webhook/url',{webhookId:id});if(request!==webhookRevealRequest||selectedWebhookId!==id||!$('webhook-dialog').open||$('webhook-url').value!==before||currentHost!==host||currentId!==chat||csrf!==token)return;revealedWebhookUrl=result.webhookUrl||'';$('webhook-url').value=revealedWebhookUrl;$('webhook-url').type='text';$('webhook-url-eye').textContent=t('隐藏地址');$('webhook-url-eye').setAttribute('aria-label',t('隐藏地址'));}catch(error){$('webhook-error').textContent=t(error.message);}
}
let savedWebhookHasUrl=false;
function webhookFields(){return {webhookName:$('webhook-name').value.trim(),webhookEnabled:$('webhook-enabled').checked,webhookProvider:$('webhook-provider').value,webhookSignEnabled:$('webhook-sign-enabled').checked,webhookBodyTemplate:$('webhook-body-template').value,clearWebhookUrl:$('webhook-clear-url').checked,clearWebhookHeaders:$('webhook-clear-headers').checked,clearWebhookSignSecret:$('webhook-clear-sign-secret').checked};}
function webhookDirty(){return creatingWebhook||!savedWebhookFields||JSON.stringify(webhookFields())!==JSON.stringify(savedWebhookFields)||!!(webhookUrlDraft()||$('webhook-headers').value||$('webhook-sign-secret').value);}
function webhookProviderHint(config){const provider=$('webhook-provider').value;return t(({auto:config.webhookResolvedProvider==='feishu'?'已识别飞书地址；默认模板自动使用飞书格式。':'按地址自动识别服务类型，并选择相应默认模板。',generic:'自定义 HTTPS Webhook，可编辑 JSON 正文。',feishu:'飞书群机器人地址形如 open.feishu.cn/open-apis/bot/v2/hook/…；签名可选。',dingtalk:'钉钉群机器人地址形如 oapi.dingtalk.com/robot/send?access_token=…；签名可选。',discord:'Discord 地址形如 discord.com/api/webhooks/…；content 最多 2000 字符。',telegram:'Telegram 地址形如 api.telegram.org/bot…/sendMessage；在 JSON 中填写 chat_id，text 最多 4096 字符。'})[provider]||'');}
function renderWebhookChannel(config){
  hideWebhookUrl();webhookTemplates=config.webhookTemplates||webhookTemplates;webhookResolvedProvider=config.webhookResolvedProvider||'generic';savedWebhookHasUrl=!!config.hasWebhookUrl;
  $('webhook-name').value=config.webhookName|| (selectedWebhookId==='legacy'?t('默认 Webhook'):'');$('webhook-name').disabled=selectedWebhookId==='legacy'&&!creatingWebhook;
  $('webhook-enabled').checked=!!config.webhookEnabled;
  $('webhook-provider').value=config.webhookProvider||'auto';$('webhook-sign-enabled').checked=!!config.webhookSignEnabled;
  $('webhook-url').value='';$('webhook-headers').value='';$('webhook-sign-secret').value='';
  $('webhook-clear-url').checked=false;$('webhook-clear-headers').checked=false;$('webhook-clear-sign-secret').checked=false;
  $('webhook-body-template').value=config.webhookBodyTemplate||defaultWebhookBodyTemplate;
  $('webhook-url-saved').textContent=config.hasWebhookUrl?t('地址已保存：')+(config.webhookUrlDisplay||''):t('尚未保存地址');
  $('webhook-url').placeholder=t(config.hasWebhookUrl?'已保存，留空保留':'输入 HTTPS 地址');
  $('webhook-headers-saved').textContent=t(config.hasWebhookHeaders?'已保存请求头；留空保留':'尚未保存请求头');
  $('webhook-sign-saved').textContent=t(config.hasWebhookSignSecret?'已保存签名密钥；留空保留':'尚未保存签名密钥');
  $('webhook-provider-hint').textContent=webhookProviderHint(config);
  savedWebhookFields=webhookFields();
}
function webhookHeaders(){
  const raw=$('webhook-headers').value.trim();if(!raw)return {};
  let value;try{value=JSON.parse(raw);}catch{throw Error(t('请求头必须是有效的 JSON 对象。'));}
  if(!value||Array.isArray(value)||typeof value!=='object'||Object.entries(value).some(([key,item])=>!key||typeof item!=='string'))throw Error(t('请求头必须是字符串键值组成的 JSON 对象。'));
  return value;
}
async function webhookAction(test){
  if(notificationChannelBusy)return;
  if(test&&webhookDirty()){$('webhook-error').textContent=t('请先保存通知配置，再发送测试通知。');return;}
  if(!test){try{webhookHeaders();}catch(error){$('webhook-error').textContent=error.message;return;}}
  notificationChannelBusy=true;for(const id of ['webhook-save','webhook-test','webhook-delete'])$(id).disabled=true;$('webhook-error').textContent='';
  const identity=[currentHost,currentId,csrf,selectedWebhookId,creatingWebhook];
  const stillHere=()=>$('webhook-dialog').open&&currentHost===identity[0]&&currentId===identity[1]&&csrf===identity[2]&&selectedWebhookId===identity[3]&&creatingWebhook===identity[4];
  try{
    const url='/api/notifications/channels/webhook';
    if(test){const result=await api(url+'/test',{webhookId:selectedWebhookId});toast(result.message||'Webhook 已接受测试请求，请检查接收服务');}
    else{
      const submittedFields=webhookFields(),submittedUrl=$('webhook-url').value,submittedHeaders=$('webhook-headers').value,submittedSecret=$('webhook-sign-secret').value;
      const body={action:'upsert',...(creatingWebhook?{}:{webhookId:selectedWebhookId}),...submittedFields,webhookUrl:webhookUrlDraft(),webhookHeaders:webhookHeaders(),webhookSignSecret:submittedSecret};
      const saved=await api(url+'/endpoints',body);
      if(!stillHere())return;
      const unchanged=JSON.stringify(webhookFields())===JSON.stringify(submittedFields)&&$('webhook-url').value===submittedUrl&&$('webhook-headers').value===submittedHeaders&&$('webhook-sign-secret').value===submittedSecret;
      webhookConfig=saved;selectedWebhookId=saved.selectedWebhookId||selectedWebhookId;creatingWebhook=false;
      savedWebhookFields=submittedFields;
      if(unchanged)renderWebhookChannel(currentWebhook());renderWebhookList();
      toast('Webhook 配置已保存');if(currentId)await loadNotificationState(currentId,currentHost);
    }
  }catch(error){if(stillHere())$('webhook-error').textContent=t(error.message);}
  finally{notificationChannelBusy=false;for(const id of ['webhook-save','webhook-test','webhook-delete'])$(id).disabled=false;}
}
$('webhook-add').onclick=()=>{if(notificationChannelBusy)return;if(webhookDirty()){$('webhook-error').textContent=t('请先保存或取消当前修改。');return;}creatingWebhook=true;selectedWebhookId='';renderWebhookChannel({webhookProvider:'auto',webhookBodyTemplate:webhookTemplates.generic,webhookTemplates});renderWebhookList();$('webhook-name').focus();};
$('webhook-cancel').onclick=()=>{if(notificationChannelBusy)return;creatingWebhook=false;selectedWebhookId=webhookRows().some(row=>row.webhookId===selectedWebhookId)?selectedWebhookId:(webhookRows()[0]?.webhookId||'legacy');renderWebhookChannel(currentWebhook());renderWebhookList();$('webhook-error').textContent='';};
$('webhook-delete').onclick=async()=>{if(notificationChannelBusy||!confirm(t('确定删除此 Webhook 配置？')))return;notificationChannelBusy=true;const id=selectedWebhookId,host=currentHost,chat=currentId,token=csrf;try{const saved=await api('/api/notifications/channels/webhook/endpoints',{action:'delete',webhookId:id});if(!$('webhook-dialog').open||selectedWebhookId!==id||currentHost!==host||currentId!==chat||csrf!==token)return;webhookConfig=saved;selectedWebhookId=saved.selectedWebhookId||'legacy';creatingWebhook=false;renderWebhookChannel(currentWebhook());renderWebhookList();toast('Webhook 配置已删除');}catch(error){if($('webhook-dialog').open&&selectedWebhookId===id)$('webhook-error').textContent=t(error.message);}finally{notificationChannelBusy=false;}};
$('webhook-form').onsubmit=event=>{event.preventDefault();return webhookAction(false);};
$('webhook-test').onclick=()=>webhookAction(true);
$('webhook-provider').onchange=()=>{$('webhook-provider-hint').textContent=webhookProviderHint({webhookResolvedProvider});switchWebhookTemplate();};
$('webhook-use-template').onclick=()=>{$('webhook-body-template').value=selectedWebhookTemplate();};
$('webhook-url-eye').onclick=toggleWebhookUrl;
$('webhook-url').addEventListener('input',()=>{if(revealedWebhookUrl&&$('webhook-url').value!==revealedWebhookUrl)revealedWebhookUrl='';webhookRevealRequest++;});
$('webhook-dialog').addEventListener('close',()=>{hideWebhookUrl();savedWebhookFields=null;});
$('webhook-back').onclick=()=>{$('webhook-dialog').close();$('pushplus-settings').onclick();};
const notificationChannelDetails={
  bark:{name:'Bark',enabled:'barkEnabled',server:'barkServer',secret:'barkKey',hasSecret:'hasBarkKey',clear:'clearBarkKey',secretLabel:'Device Key',help:'在 iPhone 的 Bark 中获取 Device Key，并填写服务地址。'},
  ntfy:{name:'ntfy',enabled:'enabled',server:'server',secret:'token',hasSecret:'hasToken',clear:'clearToken',secretLabel:'Token',help:'在 Android 的 ntfy 中订阅相同服务和主题。公共主题可以留空 Token。'},
  pushplus:{name:'PushPlus',enabled:'pushplusEnabled',secret:'pushplusToken',hasSecret:'hasPushplusToken',clear:'clearPushplusToken',secretLabel:'Token',help:'通过微信获取 PushPlus Token，保存后可以发送测试通知。'}
};
function renderNotificationChannel(config){
  const channel=notificationChannelDetails[selectedNotificationChannel];
  $('pushplus-heading').textContent=channel.name;
  $('notification-channel-help').textContent=t(channel.help);
  $('pushplus-help').hidden=selectedNotificationChannel!=='pushplus';
  $('notification-channel-enable-label').textContent=t('启用 '+channel.name);
  $('pushplus-enabled').checked=!!config[channel.enabled];
  $('notification-server-row').hidden=!channel.server;
  $('notification-topic-row').hidden=selectedNotificationChannel!=='ntfy';
  if(channel.server){
    $('notification-server-label').textContent=t(channel.name+' 服务地址');
    $('notification-server').value=config[channel.server]||'';
  }
  if(selectedNotificationChannel==='ntfy')$('notification-topic').value=config.topic||'';
  $('notification-secret-label').textContent=channel.secretLabel;
  $('notification-clear-label').textContent=t('清除已保存的 '+channel.secretLabel);
  $('pushplus-token').value='';$('pushplus-clear').checked=false;
  $('pushplus-token').placeholder=t(config[channel.hasSecret]?'已保存，留空保留':'填写 '+channel.name+' '+channel.secretLabel);
}
function renderNotificationCommon(config){
  for(const id of ['security-enabled','address-enabled','include-title','include-answer'])$('notification-'+id).checked=!!config[{'security-enabled':'securityEnabled','address-enabled':'addressEnabled','include-title':'includeTitle','include-answer':'includeAnswer'}[id]];
  $('notification-address-name').value=config.addressName||'';
  $('notification-click-base').value=config.clickBase||'';
}
function notificationCommonControls(enabled){
  for(const id of ['security-enabled','address-enabled','address-name','include-title','include-answer','click-base','common-save'])$('notification-'+id).disabled=!enabled;
}
async function loadNotificationCommon(request){
  notificationCommonLoaded=false;notificationCommonControls(false);
  $('notification-common-retry').hidden=true;$('notification-common-error').textContent='';
  try{
    const config=await api('/api/notifications/channels/common');
    if(request!==notificationListRequest||!$('notification-channels-dialog').open)return;
    renderNotificationCommon(config);notificationCommonLoaded=true;notificationCommonControls(true);
  }catch(error){
    if(request!==notificationListRequest||!$('notification-channels-dialog').open)return;
    $('notification-common-error').textContent=t(error.message);$('notification-common-retry').hidden=false;
  }
}
async function loadNotificationChannelStatuses(request){
  const names=[...Object.keys(notificationChannelDetails),'webhook'];
  for(const name of names)$('notification-status-'+name).textContent=t('读取中');
  const responses=await Promise.allSettled(names.map(name=>api('/api/notifications/channels/'+name)));
  if(request!==notificationListRequest||!$('notification-channels-dialog').open)return;
  for(const [index,name] of names.entries()){
    const result=responses[index],channel=notificationChannelDetails[name];
    const rows=name==='webhook'?(result.value?.webhookEndpoints||[result.value]):[];
    const configured=result.status==='fulfilled'&&(name==='webhook'?rows.some(row=>row?.hasWebhookUrl):name==='ntfy'?!!result.value.topic:!!result.value[channel.hasSecret]);
    const enabled=name==='webhook'?rows.some(row=>row?.webhookEnabled):result.value?.[channel.enabled];
    const status=result.status==='rejected'?'读取失败':configured?(enabled?'已开启':'已关闭'):'未配置';
    $('notification-status-'+name).textContent=t(status);
  }
}
$('pushplus-settings').onclick=async()=>{
  if(notificationChannelBusy)return;
  const request=++notificationListRequest;
  $('notification-channels-dialog').showModal();
  await Promise.all([loadNotificationCommon(request),loadNotificationChannelStatuses(request)]);
};
$('notification-channels-dialog').addEventListener('close',()=>{notificationListRequest++;notificationCommonLoaded=false;notificationCommonControls(false);});
$('notification-common-retry').onclick=()=>loadNotificationCommon(notificationListRequest);
for(const button of document.querySelectorAll('[data-notification-channel]'))button.onclick=async()=>{
  if(notificationChannelBusy)return;
  const channel=button.dataset.notificationChannel;
  const request=notificationListRequest;
  notificationChannelBusy=true;button.disabled=true;
  try{
    const config=await api('/api/notifications/channels/'+channel);
    if(request!==notificationListRequest||!$('notification-channels-dialog').open)return;
    if(channel==='webhook'){
      webhookConfig=config;webhookTemplates=config.webhookTemplates||webhookTemplates;selectedWebhookId=config.webhookEndpoints?.[0]?.webhookId||'legacy';creatingWebhook=false;renderWebhookChannel(currentWebhook());renderWebhookList();$('webhook-error').textContent='';$('notification-channels-dialog').close();$('webhook-dialog').showModal();return;
    }
    selectedNotificationChannel=channel;
    renderNotificationChannel(config);
    $('pushplus-error').textContent='';
    $('notification-channels-dialog').close();
    $('pushplus-dialog').showModal();
  }catch(error){if(request===notificationListRequest&&$('notification-channels-dialog').open)$('notification-common-error').textContent=t(error.message);}
  finally{notificationChannelBusy=false;button.disabled=false;}
};
$('notification-channel-back').onclick=()=>{$('pushplus-dialog').close();$('pushplus-settings').onclick();};
$('notification-common-save').onclick=async()=>{
  if(notificationChannelBusy||!notificationCommonLoaded||!$('notification-channels-dialog').open)return;
  notificationChannelBusy=true;$('notification-common-save').disabled=true;$('notification-common-error').textContent='';
  const request=notificationListRequest;
  try{
    const config=await api('/api/notifications/channels/common',{
      securityEnabled:$('notification-security-enabled').checked,
      addressEnabled:$('notification-address-enabled').checked,
      addressName:$('notification-address-name').value.trim(),
      includeTitle:$('notification-include-title').checked,
      includeAnswer:$('notification-include-answer').checked,
      clickBase:$('notification-click-base').value.trim()
    });
    if(request===notificationListRequest&&$('notification-channels-dialog').open){renderNotificationCommon(config);toast('通用通知设置已保存');}
  }catch(error){if(request===notificationListRequest&&$('notification-channels-dialog').open)$('notification-common-error').textContent=t(error.message);}
  finally{notificationChannelBusy=false;if(request===notificationListRequest&&notificationCommonLoaded)notificationCommonControls(true);}
};
async function notificationChannelAction(test){
  if(notificationChannelBusy||!selectedNotificationChannel)return;
  notificationChannelBusy=true;
  const ids=['pushplus-save','pushplus-test','pushplus-enabled','notification-server','notification-topic','pushplus-token','pushplus-clear'];
  for(const id of ids)$(id).disabled=true;
  $('pushplus-error').textContent='';
  const channel=notificationChannelDetails[selectedNotificationChannel];
  try{
    const url='/api/notifications/channels/'+selectedNotificationChannel;
    if(test){
      await api(url+'/test',{});
      toast(channel.name+' 已接受测试通知，请在手机确认是否收到');
    }else{
      const body={[channel.enabled]:$('pushplus-enabled').checked,[channel.secret]:$('pushplus-token').value.trim(),[channel.clear]:$('pushplus-clear').checked};
      if(channel.server)body[channel.server]=$('notification-server').value.trim();
      if(selectedNotificationChannel==='ntfy')body.topic=$('notification-topic').value.trim();
      renderNotificationChannel(await api(url,body));
      toast(channel.name+' 配置已保存');
      if(currentId)await loadNotificationState(currentId,currentHost);
    }
  }catch(error){$('pushplus-error').textContent=t(error.message);}
  finally{notificationChannelBusy=false;for(const id of ids)$(id).disabled=false;}
}
$('pushplus-form').onsubmit=event=>{event.preventDefault();return notificationChannelAction(false);};
$('pushplus-test').onclick=()=>notificationChannelAction(true);

const codexCliRoot=el('div');
const codexCliDetails=el('details'),codexCliSummary=el('summary','',t('新建 Codex API 接入'));codexCliSummary.dataset.i18n='新建 Codex API 接入';codexCliDetails.append(codexCliSummary,codexCliRoot);$('accounts-dialog').append(codexCliDetails);
const codexCliAccessPanel=typeof CliAccessPanel==='undefined'?null:new CliAccessPanel({root:codexCliRoot,provider:'codex',formOnly:true,onChanged:()=>accountsPanel?.refresh(),read:()=>api('/api/cli-access'),request:value=>api('/api/cli-access',value)});
let codexWslRoot=null,codexWslAccounts=null,accountEntryControls=null,accountEntrySelect=null;
async function loadWslAccounts(){
  if(clientNavigation.wslSupported!==true)return false;
  await window.BridgeFeatures.load('wsl');
  return clientNavigation.wslSupported===true;
}
async function refreshSelectedAccounts(){
  if(codexAccountEntry==='desktop'||codexAccountEntry.startsWith('codex:')){codexWslAccounts?.clear();accountsPanel?.refresh();if(codexAccountEntry==='desktop')codexCliAccessPanel?.refresh();return;}
  const entry=codexAccountEntry;
  try{
    if(!await loadWslAccounts()||!$('accounts-dialog').open||codexAccountEntry!==entry)return;
    if(!codexWslAccounts)codexWslAccounts=new WslAccountsPanel({root:codexWslRoot,provider:'codex',read:entry=>api('/api/wsl-accounts?provider=codex&entry='+encodeURIComponent(entry)),request:value=>api('/api/wsl-accounts',value)});
    codexWslAccounts.select(entry);
  }catch(error){if($('accounts-dialog').open&&codexAccountEntry===entry)toast(error);}
}
$('accounts-dialog').addEventListener('close',()=>{codexCliAccessPanel?.clear();codexWslAccounts?.clear();window.BridgeUpdates?.sync();});
function renderAccountEntries(){
  const independent=codexAccountEntry.startsWith('codex:'),entries=codexEntries().filter(row=>row.enabled&&(independent?row.id===codexAccountEntry:clientNavigation.wslSupported===true&&row.kind==='wsl-cli'));
  if(entries.length&&!accountEntryControls){
    accountEntryControls=el('div','accounts-runtime-controls');const label=el('label','',t('运行环境'));accountEntrySelect=el('select');accountEntrySelect.setAttribute('aria-label',t('运行环境'));label.append(accountEntrySelect);accountEntryControls.append(label);$('accounts-heading').closest('.picker-head').after(accountEntryControls);
    codexWslRoot=el('div');$('accounts-dialog').append(codexWslRoot);
    accountEntrySelect.onchange=()=>{codexAccountEntry=accountEntrySelect.value;accountsPanel?.clear();renderAccountEntries();refreshSelectedAccounts();};
  }
  if(codexAccountEntry!=='desktop'&&!entries.some(row=>row.id===codexAccountEntry))codexAccountEntry='desktop';
  if(accountEntrySelect){accountEntrySelect.replaceChildren(new Option(t('此电脑'),'desktop'),...entries.map(row=>new Option(row.name||row.label,row.id)));accountEntrySelect.value=codexAccountEntry;accountEntryControls.hidden=independent||!entries.length;}
  codexCliDetails.hidden=codexAccountEntry!=='desktop';$('accounts-content').hidden=codexAccountEntry.startsWith('wsl:');if(codexWslRoot)codexWslRoot.hidden=!codexAccountEntry.startsWith('wsl:');if(typeof accountsPanel!=='undefined'&&accountsPanel)accountsPanel.refreshButton.hidden=codexAccountEntry.startsWith('wsl:');
  if($('quota-continue-setting')){$('quota-continue-setting').hidden=codexAccountEntry!=='desktop'||!!window.BridgeSharedRelay;quotaContinuationToggle?.refresh();window.BridgeUpdates?.sync();}
  if(codexCliDetails.hidden)codexCliAccessPanel?.clear();
}

const accountsPanel=BridgeHost.isLegacySharedRelay()||typeof AccountsPanel==='undefined'?null:new AccountsPanel({root:$('accounts-content'),toolbar:$('accounts-heading'),read:force=>api(accountUrl('/api/accounts'+(accountsPanel?.visible()&&accountsPanel?.value?.resetDynamicEnabled?'?resetForecast='+(force?'refresh':'1'):''))),request:({action,...value})=>action==='ignoreSubmission'?ignoreSubmission(value):api(accountUrl(action==='initializeDesktopRuntime'||action==='releaseDesktopRuntime'?'/api/accounts/desktop-runtime':action==='setSshEnabled'?'/api/accounts/ssh-enabled':action==='retrySsh'?'/api/accounts/ssh-retry':action==='account'?'/api/accounts/account':action==='details'?'/api/accounts/details':action==='reminders'?'/api/accounts/reminders':action==='checkDesktopUpdate'||action==='requestDesktopUpdate'?'/api/accounts/desktop-update':'/api/accounts/switch'),action==='releaseDesktopRuntime'?{action:'release',...value}:action==='checkDesktopUpdate'||action==='requestDesktopUpdate'?{action,...value}:value).then(result=>{if(action==='setSshEnabled')void loadList(true);return result;}),onChanged:value=>{
  if(codexActiveAccountId!==undefined&&codexActiveAccountId!==value.activeId){
    const host=codexAccountEntry==='desktop'?'local':codexAccountEntry;
    codexQuota.clear();
    workbench.discardHost?.(host);
    if(currentHost===host){saveDraft();renderCodexContext(null);window.BridgeOfflineReads?.current?.close();}
    void window.BridgeOfflineComposer?.invalidate?.('codex',host)?.catch(()=>{});
    browserNavigation.invalidate();if(typeof ChatTimeline!=='undefined')ChatTimeline.clearCache?.();
    clearCodexProvisionalDrafts();clearQuoteComposer();codexDraftScope=null;codexDraftTouched=false;
  }
  resetModelCatalog();
},onUpdate:value=>{codexActiveAccountId=value.activeId;const label='账号管理';$('accounts-button').setAttribute('data-i18n',label);$('accounts-button').textContent=t(label);}});
accountsPanel?.attachApiAccess(codexCliAccessPanel,codexCliDetails);
if(accountsPanel&&$('quota-continue-setting')){accountsPanel.desktopRuntime.after($('quota-continue-setting'));$('quota-continue-setting').hidden=false;}
clientNavigation.openQuotaNotice=event=>openCurrentAccounts(event);
function openCurrentAccounts(notice=null){
  const activeProvider=clientNavigation.provider,provider=ClientIdentity.family(activeProvider),entry=ClientIdentity.entry(activeProvider)?activeProvider:provider;
  if(!provider)return false;
  if(isCodexClient(provider)){
    if(!accountsPanel)return false;
    refreshEntryAccounts();renderAccountEntries();accountsPanel.quotaNotice=notice;
    $('accounts-dialog').showModal();refreshSelectedAccounts();quotaContinuationToggle?.refresh();window.BridgeUpdates?.sync();return true;
  }
  const name=clientNavigation.clients.find(row=>row.id===activeProvider)?.name||provider;
  const dialog=desktopSessions.dialog('账号与接入'),content=el('div','provider-account');
  const head=dialog.querySelector('.picker-head'),title=head.querySelector('h2'),toolbar=el('div','accounts-dialog-heading');
  title.classList.add('dialog-content-start');title.tabIndex=-1;title.autofocus=true;title.replaceWith(toolbar);toolbar.append(title);
  dialog.append(el('p','account-muted',name),content);
  const panel=new DesktopClientAccountsPanel({root:content,provider,toolbar,
    resetUpdates:provider==='antigravity'&&!window.BridgeSharedRelay?geminiReset:null,
    read:()=>api(ClientIdentity.path(entry,'accounts')),
    request:value=>api(ClientIdentity.path(entry,'accounts'),value),
    readModels:async(refresh=false)=>{const namespace=[desktopSessions.listCacheIdentity,desktopSessions.listCacheHost||'local',entry],value=await api(ClientIdentity.path(entry,'account',null,refresh?{refresh:'true'}:{}));return {...value,...window.BridgeModelCatalogCache.write(desktopSessions.modelCatalogs,namespace,value)};},
    onChanged:(value,previous)=>desktopSessions.accountChanged(entry,previous,value)
  });
  const unbindConnection=clientNavigation.bindAccountManagement(panel,entry);
  panel.quotaNotice=notice;
  let claudeWslAccounts=null,selectClaudeAccounts=null;
  if(provider==='claude'&&!ClientIdentity.entry(entry)&&typeof CliAccessPanel!=='undefined'){
    const details=el('details','account-compact'),root=el('div'),summary=el('summary','',t('Claude Code CLI 接入'));summary.dataset.i18n='Claude Code CLI 接入';details.append(summary,root);dialog.append(details);
    claudeCliAccessPanel=new CliAccessPanel({root,provider:'claude',read:()=>api('/api/cli-access'),request:value=>api('/api/cli-access',value)});
    const initializeWsl=async()=>{
    if(!await loadWslAccounts()||!dialog.open)return;
    const selectorControls=el('div','accounts-runtime-controls'),selectorLabel=el('label','',t('运行环境')),selector=el('select'),wslRoot=el('div');selector.setAttribute('aria-label',t('运行环境'));selectorLabel.append(selector);selectorControls.append(selectorLabel);head.after(selectorControls);dialog.append(wslRoot);
    claudeWslAccounts=new WslAccountsPanel({root:wslRoot,provider:'claude',onSwitched:value=>desktopSessions.continueWslAccountDrafts(value),read:entry=>api('/api/wsl-accounts?provider=claude&entry='+encodeURIComponent(entry)),request:value=>api('/api/wsl-accounts',value)});
    const entries=clientNavigation.clients.find(row=>row.id==='claude')?.entries||[];
    const targets=entries.filter(row=>row.id?.startsWith('wsl-claude:'));
    selector.append(new Option(t('此电脑'),'local'),...targets.map(row=>new Option(row.name||row.label||row.id,row.id)));selectorControls.hidden=!targets.length;
    const select=()=>{const local=selector.value==='local';content.hidden=!local;details.hidden=!local;panel.refreshButton.hidden=!local;if(local){claudeWslAccounts.clear();panel.resume();claudeCliAccessPanel.refresh();}else{panel.generation++;panel.modelsRevision++;clearTimeout(panel.timer);panel.loading=false;panel.busy=false;claudeCliAccessPanel.clear();claudeWslAccounts.select(selector.value);}};
    selector.onchange=select;const activeEntry=desktopSessions.isChatOpen&&desktopSessions.state?.runtime==='wsl'?desktopSessions.state.host:activeProvider;if(targets.some(row=>row.id===activeEntry))selector.value=activeEntry;select();
    };
    selectClaudeAccounts=()=>{if(clientNavigation.wslSupported===true)initializeWsl().catch(error=>{if(dialog.open)toast(error);});else{panel.resume();claudeCliAccessPanel.refresh();}};
  }
  dialog.addEventListener('close',()=>{unbindConnection();panel.dispose();claudeWslAccounts?.dispose();claudeCliAccessPanel?.dispose();claudeCliAccessPanel=null;});dialog.showModal();if(selectClaudeAccounts)selectClaudeAccounts();else panel.resume();
  return true;
}
$('accounts-button').onclick=()=>openCurrentAccounts();
window.BridgeNavigation={
  accounts:()=>openCurrentAccounts(),
  back(){
    const dialog=[...document.querySelectorAll('dialog[open]')].at(-1);if(dialog){dialog.close();return true;}
    if(!isCodexClient(clientNavigation.provider)){
      if(desktopSessions.workbench?.back())return true;
      return desktopSessions.backToList();
    }
    if(workbench.back())return true;
    if($('app').classList.contains('chat-open')){$('back').click();return true;}
    return false;
  }
};

$('permissions-button').onclick=()=>{
  if(!currentId||!state?.connected)return;
  const id=currentId,host=currentHost,runtime=state.access?.runtime||'desktop',dialog=el('dialog','picker'),head=el('div','picker-head');
  dialog.dataset.permissionThread=id;dialog.dataset.permissionHost=host;dialog.dataset.permissionRuntime=runtime;
  const isCurrent=()=>{
    const current=dialog.open&&currentId===id&&currentHost===host&&state?.connected===true&&
      (state.access?.runtime||'desktop')===runtime;
    if(!current&&dialog.open)dialog.close();
    return current;
  };
  head.append(el('h2','',t('会话权限')));const close=el('button','icon-button','×');close.type='button';close.setAttribute('aria-label',t('关闭'));close.onclick=()=>dialog.close();head.append(close);dialog.append(head,el('p','muted',t('保存后从下一轮生效')));
  if(state.linuxPermissionChecks===true||state.access?.runtime==='cli'){
    document.body.append(dialog);dialog.addEventListener('close',()=>dialog.remove());dialog.showModal();
    permissionPicker(dialog,{nativeCli:runtime==='cli',load:()=>api(sessionUrl(id,'permissions',host)),
      save:preset=>api(sessionUrl(id,'permissions',host),{preset,confirmed:preset==='full-access',expectedRuntime:runtime}),
      isCurrent,onSaved:()=>toast('权限已更新')});
    return;
  }
  const error=el('p','error');
  for(const [preset,label,help] of [['ask','请求批准','需要额外权限时询问你。'],['auto-review','帮我批准','由 Codex 审核需要额外权限的操作。'],['full-access','完全访问权限','允许访问工作区外的文件和网络，无需逐次批准。']]){
    const button=permissionOption(el('button'),preset,label,help,state.permissionMode===preset);
    button.onclick=async()=>{
      if(!isCurrent())return;
      if(preset==='full-access'&&!confirm(t('允许此会话完全访问电脑文件和网络？请仅在信任任务内容时开启。')))return;
      dialog.querySelectorAll('button').forEach(b=>b.disabled=true);
      try{const result=await api(sessionUrl(id,'permissions',host),{preset,confirmed:preset==='full-access',expectedRuntime:runtime});if(!isCurrent())return;if(result.confirmed){dialog.close();toast('权限已更新');}else error.textContent=t('已提交权限设置，等待桌面确认。');}
      catch(e){if(isCurrent())error.textContent=t(e.message);}finally{dialog.querySelectorAll('button').forEach(b=>b.disabled=false);}
    };dialog.append(button);
  }
  dialog.append(error);document.body.append(dialog);dialog.addEventListener('close',()=>dialog.remove());dialog.showModal();
};


const fileTransferSettings=window.BridgeFileActions?.mountSettings($('appearance-dialog'),value=>api('/api/file-transfer',value));
if(fileTransferSettings)$('appearance-dialog').querySelector('.settings-action-row')?.after(fileTransferSettings);
