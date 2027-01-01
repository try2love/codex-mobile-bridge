'use strict';
function clientLabelValue(label,value){return label+(BridgeI18n.language()==='en'?': ':'：')+value;}
function clientAccessibleList(parts){return parts.join(BridgeI18n.language()==='en'?', ':'，');}
function clientWalletIdentity(value){return JSON.stringify([value.modelCatalogIdentity,[...(value.activeIds||[value.activeId])].sort()]);}
function clientQuotaOwner(value){return value.loginAccount||value.accounts?.find(row=>row.id===value.activeId);}
function clientQuotaKey(row){return JSON.stringify([row?.id,row?.accountKey||row?.email,row?.kind]);}
function clientQuotaSettled(value){return ['idle','complete','restored','failed'].includes(value.switch?.phase||'idle');}
function clientHomeName(client){
  // The provider prepends these fixed prefixes. The instance label itself is user data.
  const provider=({'wsl-cli':'Codex','wsl-claude-cli':'Claude Code'})[client.kind];
  const prefix='WSL '+provider+' · ';
  return provider&&client.name?.startsWith(prefix)?clientLabelValue(provider,client.name.slice(prefix.length)):client.name;
}
class DesktopConnectionsPanel {
  constructor({root,api,feedback,summaryScope=()=>null,summaryRunning=()=>true}) {
    Object.assign(this,{root,api,feedback,summaryScope,summaryRunning,clientsRevision:0,statusRevision:0});
    this.homeWallets=new Map();
    window.addEventListener?.('pagehide',()=>this.resetHomeWallets(),{once:true});
    this.deepseekHome=root.querySelector('[data-deepseek-home]');
    this.deepseekHome.placeholder=this.configurationExample('deepseek');
    this.deepseekHome.oninput=()=>{this.deepseekHomeEdited=true;};
    this.applicationsButton=document.getElementById('client-applications');
    if(this.applicationsButton)this.applicationsButton.onclick=()=>this.editApplications();
    const add=document.getElementById('add-client');if(add)add.onclick=()=>this.addClient();
    const refresh=document.getElementById('refresh-clients');if(refresh)refresh.onclick=()=>this.scan(true);
    document.addEventListener('visibilitychange',()=>{this.syncPolling();if(!document.hidden)this.readVisibleClients();});
    root.querySelectorAll('[data-desktop-action]').forEach(button=>button.onclick=()=>button.dataset.desktopAction==='scan'?this.scan(true):this.action(button.dataset.desktopAction));
    root.querySelector('[data-desktop-choose]').onclick=async()=>{try{const path=await api.choose('folder');if(path){this.deepseekHome.value=path;this.deepseekHomeEdited=true;}}catch(error){feedback(error.message,true);}};
    document.addEventListener('bridge-language',()=>{
      this.renderClients();this.renderScan();this.zcodeOfficial?.render();
      // Account reads update the slots themselves. Inventory-only updates preserve their contents.
      if(this.homeQuota)this.renderHomeQuota(this.homeQuota);
      for(const state of this.homeWallets.values())this.renderHomeWallet(state);
    });
    this.accountPanels={};this.managementPages=new Map();this.removalControls=new Map();
    document.addEventListener('bridge-client-config',event=>{if(event.detail!=='zcode')this.zcodeOfficial?.clearHistory();this.activeClientId=event.detail;for(const [id,control] of this.removalControls)control.hidden=id!==event.detail;this.ensureAccountPanel(event.detail);this.renderClientHeader();this.resumeAccounts();});
  }
  configurationExample(family){
    const windows=this.api.platform==='win32',home=windows?'C:\\Users\\username':this.api.platform==='darwin'?'/Users/username':'/home/username';
    if(family==='claude')return home+(windows?'\\AppData\\Roaming\\Claude':this.api.platform==='darwin'?'/Library/Application Support/Claude':'/.config/Claude');
    return home+(windows?'\\':'/')+(family==='codex'?'.codex':'.dsh');
  }
  ensureAccountPanel(provider){
    if(!['claude','deepseek'].includes(provider)||typeof DesktopClientAccountsPanel==='undefined')return;
    if(this.api.desktopServiceMode==='cli-only'&&this.clients?.find(row=>row.id===provider)?.capabilities?.accounts!==true)return;
    if(this.accountPanels[provider])return this.accountPanels[provider];
    const article=this.root.querySelector('[data-client-config="'+provider+'"]');if(!article)return;
    const content=document.createElement('div');content.dataset.clientAccounts='';content.dataset.clientPane='accounts';article.querySelector('.client-auto-setup').after(content);
    this.accountPanels[provider]=new DesktopClientAccountsPanel({root:content,provider,desktop:true,
      read:()=>this.api.desktopSessions({action:'accounts',provider,operation:'list'}),
      request:({action,...value})=>this.api.desktopSessions({action:'accounts',provider,operation:action,...value}),
      readModels:(refresh=false)=>this.api.desktopSessions({action:'account',provider,refresh}),
      visible:()=>!document.hidden&&!document.getElementById('clients-page').hidden&&this.activeClientId===provider&&!content.classList.contains('client-pane-hidden'),
      onUpdate:provider==='deepseek'?this.walletIdentityObserver(provider):undefined,onChanged:()=>this.refreshClients(true)});
    window.GatewayLayout?.settings?.mountAccounts(this.accountPanels[provider]);
    return this.accountPanels[provider];
  }
  renderManualPlugin(info){
    const section=this.root.querySelector('[data-deepseek-manual]');
    const t=BridgeI18n.t,status=section?.querySelector?.('[data-deepseek-plugin-status]');
    if(!status)return;
    const button=section.querySelector('[data-desktop-action="export-deepseek-plugin"]');
    const help=section.querySelector('[data-deepseek-manual-help]');
    const state=info?.state;
    const labels={update:'插件可更新',compatible:'协议兼容',incompatible:'插件协议不兼容',reload:'等待重新加载',unverified:'无法核验插件版本'};
    const parts=[info?.installed&&t('已安装插件')+' '+info.installed,
      info?.available&&t('网关内置')+' '+info.available,labels[state]&&t(labels[state])];
    status.textContent=parts.filter(Boolean).join(' · ');status.hidden=!status.textContent;
    const update=state==='update';
    button.dataset.i18n=update?'导出更新包':'导出插件包';
    button.textContent=t(button.dataset.i18n);
    help.dataset.i18n=state==='reload'?'等任务和审批结束后，在原客户端重新加载插件即可。':
      state==='incompatible'?'请核对网关和插件版本。保留原档案，暂勿卸载或降级。':
      state==='unverified'?'请确认原客户端使用的档案和插件目录，保留现有绑定。':
      state&&state!=='unbound'?'请在任务和审批结束后，用原客户端的插件管理更新并重新加载。保留原档案和凭据，无需解除绑定。':'在第三方客户端中安装导出的插件并加载，再选择当前档案下的 codex-mobile-bridge/binding.json。';
    help.textContent=t(help.dataset.i18n);
  }
  renderDetails(){
    const value=this.connectionValue,clients=this.managementClients();
    this.renderManualPlugin(value?.deepseekPlugin);
    const binding=this.root.querySelector('[data-deepseek-binding]');if(binding)binding.textContent=value?.deepseekBinding?.file||'';
    for(const provider of ['deepseek','claude']){
      const client=clients.find(client=>client.id===provider),backend=value?.backends?.[provider],node=this.root.querySelector('[data-desktop-status='+provider+']');
      const state=client&&this.connection(client);
      const reason=client?.enabled===false&&!state.waiting&&client.setupStatus!=='unsupported'?'未启用':state?.reason||this.statusError||backend?.reason||state?.label||(backend?(backend.connected?'已连接桌面':'尚未连接'):'正在检查接入…');
      node.dataset.i18n=reason;node.textContent=BridgeI18n.t(reason);
    }
    const setup=this.root.querySelector('[data-desktop-action="setup-claude"]');
    if(setup)setup.hidden=clients.find(client=>client.id==='claude')?.enabled===false;
    const accounts=document.getElementById('accounts-content');
    if(accounts)accounts.classList.toggle('access-disabled',clients.find(client=>client.id==='codex')?.enabled===false);
    this.root.querySelector('[data-claude-workspace]').textContent=value?.claudeWorkspace||'';
    const home=value?.backends?.claude?.dataHome||'';
    this.root.querySelector('[data-claude-home]').textContent=home;
    this.root.querySelector('[data-claude-data]').hidden=!home;
    const container=this.root.querySelector('[data-client-config="deepseek"] .client-auto-setup');
    if(container){
      let actions=container.querySelector('.deepseek-recovery-actions');if(!actions){actions=document.createElement('div');actions.className='actions deepseek-recovery-actions';container.append(actions);}actions.replaceChildren();
      const client=this.clients?.find(row=>row.id==='deepseek');
      if(client?.enabled&&(client.backgroundRunning||client.installed&&client.setupStatus==='failed')){const reconnect=document.createElement('button');reconnect.type='button';reconnect.textContent=BridgeI18n.t('恢复并重新接入');reconnect.disabled=this.busy||this.scanning||!!this.choosingClient||this.hasUncertain();reconnect.onclick=()=>this.recoverDeepseek(true);actions.append(reconnect);}
      if(client?.running){const quit=document.createElement('button');quit.type='button';quit.textContent=BridgeI18n.t('完整退出');quit.disabled=this.busy||this.scanning||!!this.choosingClient||this.hasUncertain();quit.onclick=()=>this.recoverDeepseek(false);actions.append(quit);}
    }
  }
  async refresh(){
    const revision=++this.statusRevision;
    try{
      const value=await ClientLifecycle.request(()=>this.api.desktopSessions({action:'status'}),{timeout:this.statusTimeout??10000,uncertain:false,message:'客户端状态读取超时，请重试。'});if(revision!==this.statusRevision)return;
      this.connectionValue=value;this.statusError='';if(document.activeElement!==this.deepseekHome&&!this.deepseekHomeEdited)this.deepseekHome.value=value.deepseekHome||'';
      this.renderDetails();
    }catch(error){if(revision!==this.statusRevision)return;this.statusError=error.message;this.scanMessage=error.message;this.scanError=true;this.renderScan();this.renderDetails();}
  }
  applyClientSnapshot(value,scope=this.summaryScope()){
    this.clientsPending=value.pending===true;this.clientsError=value.refreshError||'';
    const clients=(this.clientsPending||this.clientsError)&&!value.clients.length&&this.clients?.length?this.clients:value.clients;
    if(!this.clientsPending&&!this.clientsError)ClientLifecycle.reconcile(this.operationFailures,this.managementClients(clients));
    if(scope===this.summaryScope()&&clients===value.clients&&!this.clientsPending&&!this.clientsError)this.homeScopePending=false;
    this.clients=clients;this.instanceError=value.instanceError||'';
    if(value.deepseekPlugin)this.connectionValue={...this.connectionValue,deepseekPlugin:value.deepseekPlugin};
    this.inventoryAvailable=value.inventoryAvailable??this.inventoryAvailable;
    const hidePaths=value.applicationPathsSupported!==true;
    if(this.applicationsButton&&!this.clientsPending&&!this.clientsError&&this.applicationsButton.hidden!==hidePaths)this.applicationsButton.hidden=hidePaths;
    this.wslDistributions=value.wslDistributions??this.wslDistributions;
    this.gatewayRunning=value.gatewayRunning??this.gatewayRunning;this.windowsSession=value.windowsSession??this.windowsSession;
  }
  async loadClients(){
    await this.refreshClients();
    if(this.inventoryAvailable===false)await this.scan();
  }
  async refreshClients(refresh=false){
    const root=document.getElementById('client-overview');if(!root||this.scanning||this.choosingClient||(this.busy&&!refresh))return;
    if(this.clientsLoading){await this.clientsLoading;if(refresh)return this.refreshClients(true);return;}
    const revision=this.clientsRevision,scope=this.summaryScope();
    const pending=(async()=>{
      try{const value=await ClientLifecycle.request(()=>this.api.desktopSessions({action:'clients',refresh}),{timeout:this.statusTimeout??10000,uncertain:false,message:'客户端状态读取超时，请重试。'});if(revision!==this.clientsRevision)return;this.applyClientSnapshot(value,scope);this.renderScan();}
      catch(error){if(revision!==this.clientsRevision)return;this.clientsPending=false;this.clientsError=error.message;this.renderScan();}
    })();
    this.clientsLoading=pending;try{await pending;}finally{if(this.clientsLoading===pending)this.clientsLoading=null;this.renderClients();}
  }
  connection(client){
    const pendingEnable=this.gatewayRunning!==false&&this.pendingClient?.id===client.id&&this.pendingClient.enabled;
    const cliAvailable=client.id==='claude'?client.localCliAvailable:client.cliAvailable;
    // The generic phase can mask the permission or trust step that needs attention.
    const connectionState=client.connectionState==='needs-initialization'&&['needs-permission','needs-developer-mode','needs-trust'].includes(client.setupStatus)
      ?undefined:client.connectionState;
    const state=ClientLifecycle.connection({...client,connectionState,cliAvailable,pendingEnable});
    if(!client.enabled&&!pendingEnable&&!['starting','connecting'].includes(connectionState||client.setupStatus))state.waiting=false;
    if(pendingEnable&&client.installed===false&&cliAvailable)state.label='正在连接，请稍候…';
    return state;
  }
  clientAccess(client){
    const t=BridgeI18n.t;
    if(client.kind==='wsl-cli'||client.kind==='wsl-claude-cli')return {scope:'WSL',routes:[client.kind==='wsl-cli'?'WSL Codex CLI':'WSL Claude Code']};
    const scope=t(['codex-local','desktop-profile'].includes(client.kind)?'独立配置':'此电脑');
    const routes=[],family=client.family||client.id;
    if(client.kind==='codex-local')routes.push('VS Code / CLI');
    else if(family==='codex'||family==='claude'){
      if(client.installed)routes.push(family==='codex'?'Codex App':'Claude Desktop');
      if(family==='codex'?client.cliAvailable:client.localCliAvailable)routes.push(family==='codex'?'Codex CLI':'Claude Code CLI');
    }else if(family==='deepseek'){
      const manual=client.bindingMode==='manual';
      routes.push(manual?t('手动绑定'):'DeepSeek Harness');
      if(manual&&this.connectionValue?.deepseekPlugin?.state==='update')routes.push(t('插件可更新'));
    }else if(family==='antigravity'&&client.setupStatus==='history-only')routes.push(t('本机历史'));
    else if(family==='zcode')routes.push(t(ClientLifecycle.connectionModeLabel(client)||'待确认'));
    else if(client.installed)routes.push(client.name);
    return {scope,routes:routes.length?routes:[t('待确认')]};
  }
  managementClients(clients=this.clients||[]){return clients.flatMap(client=>client.id==='codex'&&client.entries?.length?client.entries.map(entry=>({...entry,id:entry.id==='desktop'?'codex':entry.id,parentId:'codex'})):client.id==='claude'&&client.entries?.length?[{...client,enabled:client.nativeEnabled??client.enabled,parentId:'claude'},...client.entries.map(entry=>({...entry,parentId:'claude'}))]:[client]);}
  withClientEnabled(id,enabled){return this.clients.map(client=>{if(client.id==='codex'&&client.entries?.length){const entries=client.entries.map(entry=>(entry.id==='desktop'?'codex':entry.id)===id?{...entry,enabled}:entry);return {...client,entries,desktopEnabled:entries.find(entry=>entry.id==='desktop')?.enabled,enabled:entries.some(entry=>entry.enabled)};}if(client.id==='claude'&&client.entries?.length){const entries=client.entries.map(entry=>entry.id===id?{...entry,enabled}:entry),nativeEnabled=client.id===id?enabled:client.nativeEnabled??client.enabled;return {...client,entries,nativeEnabled,enabled:nativeEnabled||entries.some(entry=>entry.enabled)};}return client.id===id?{...client,enabled}:client;});}
  hasUncertain(){return [...(this.operationFailures?.values()||[])].some(value=>value.uncertain);}
  retryOperation(id){
    const failure=this.operationFailures?.get(id);if(!failure||this.hasUncertain())return;
    if(failure.action==='connect-wsl')return this.connectWsl(id);
    if(typeof failure.recoveryRestart==='boolean')return this.recoverDeepseek(failure.recoveryRestart);
    if(failure.desktopAction)return this.action(failure.desktopAction);
    if(failure.action==='initialize')return id==='claude'?this.action('connect-claude'):this.toggleClient(id,true,{initializeDesktop:true});
    if(id==='zcode'&&failure.action==='enable'&&failure.connectionMode!=='official-remote'&&this.connection(this.managementClients().find(client=>client.id===id)).canInitialize)return this.toggleClient(id,true,{initializeDesktop:true});
    return this.toggleClient(id,failure.action==='enable',{connectionMode:failure.connectionMode});
  }
  syncPolling(){
    const page=document.getElementById('clients-page'),visible=!document.hidden&&!page.hidden;
    const home=visible&&!page.classList.contains('configuration-open');
    if(home!==this.homeWasVisible)this.updateHomeVisibility(home);
    // Native apps can start or exit without changing a profile file. Reuse the
    // same visible-only read loop for those changes and pending native startup.
    const interval=visible?(this.clientsPending||this.managementClients().some(client=>this.connection(client).waiting)?2000:15000):0;
    if(interval===(this.pollInterval||0))return;
    clearInterval(this.pollTimer);this.pollInterval=interval;
    if(interval)this.pollTimer=setInterval(()=>this.pollClients(interval===2000),interval);
  }
  pollClients(fast=false){
    if(fast&&!this.clientsPending&&!this.managementClients().some(client=>this.connection(client).waiting))return;
    return this.readVisibleClients();
  }
  async readVisibleClients(afterCurrent=false){
    if(document.hidden||document.getElementById('clients-page').hidden||(this.hasUncertain()&&!this.clientsPending))return;
    if(afterCurrent&&this.clientsLoading){
      await this.clientsLoading;
      return this.readVisibleClients();
    }
    return this.refreshClients();
  }
  async scan(manual=false){
    if(this.scanning||this.busy||this.choosingClient)return;this.scanning=true;this.clientsRevision++;this.statusRevision++;this.clientsError='';this.scanIssues=null;this.scanMessage='正在扫描本机客户端…';this.scanError=false;this.renderScan();
    let gotSnapshot=false;const scope=this.summaryScope();
    try{
      const value=await this.api.desktopSessions({action:'scan',setup:false,inventoryOnly:!manual});
      if(value.clients){this.applyClientSnapshot(value,scope);gotSnapshot=true;}
      this.scanIssues=value.errors;this.scanError=!!this.scanIssues?.length;this.scanMessage='';
      const page=document.getElementById('clients-page');
      if(manual&&!this.scanError&&!this.clientsError&&!this.instanceError&&page&&!page.hidden&&!page.classList.contains('configuration-open'))this.feedback(BridgeI18n.t('扫描完成'));
    }
    catch(error){this.scanMessage=error.message;this.scanError=true;if(manual)this.feedback(error.message,true);}
    finally{this.scanning=false;this.renderScan();if(gotSnapshot)this.renderClients();else await this.refreshClients(true);await this.refresh();}
    await this.showClaudeSetup(true);
  }
  async showClaudeSetup(automatic=false){
    const client=this.clients?.find(row=>row.id==='claude');
    if(this.claudeSetupOpen||this.busy||this.scanning||this.choosingClient||this.hasUncertain()||!client?.installed||!(client.nativeEnabled??client.enabled)||client.setupStatus==='unsupported')return;
    const workspace=this.connectionValue?.claudeWorkspace;if(!workspace&&!client.localDesktop)return;
    const key='claude:setup-guide:'+workspace;
    if(automatic&&(client.connected||this.claudeSetupOffered||localStorage.getItem(key)==='seen'))return;
    this.claudeSetupOpen=true;this.claudeSetupOffered=true;this.choosingClient='claude';this.renderClients();this.renderScan();
    const release=()=>{this.claudeSetupOpen=false;this.choosingClient=null;this.renderClients();this.renderScan();};
    try{
      let value=await this.api.desktopSessions({action:'claude-prerequisites'});
      if(!value.supported){release();return;}
      const node=(tag,text)=>{const n=document.createElement(tag);if(text!==undefined){n.dataset.i18n=text;n.textContent=BridgeI18n.t(text);}return n;};
      const dialog=node('dialog');dialog.className='client-disable-dialog';
      const title=node('h2','Claude 接入准备');title.id='claude-setup-title';dialog.setAttribute('aria-labelledby',title.id);
      const intro=node('p','首次接入需要完成以下准备。辅助功能与目录信任分别确认，网关不会代替你授予目录信任。');
      const permission=node('p'),developer=node('p'),trust=node('p'),reason=node('p');reason.setAttribute('role','status');
      const path=node('p');path.textContent=value.workspace;path.className='mono';
      const actions=node('div');actions.className='client-disable-options';
      const authorize=node('button','检查并申请辅助功能权限'),copy=node('button','复制连接目录'),check=node('button','重新检查'),start=node('button','初始化连接'),close=node('button','稍后设置');
      let busy=false,closed=false,initialize=false;
      const render=()=>{
        permission.hidden=value.platform!=='darwin';authorize.hidden=value.platform!=='darwin';
        permission.textContent=BridgeI18n.t(value.accessibility?.setupState==='ready'?'辅助功能：已授权':'请为当前网关 App 开启辅助功能权限。');
        developer.textContent=BridgeI18n.t(value.developerMode?'开发者模式：已开启':'开发者模式：请在 Claude 中确认开启');
        trust.textContent=BridgeI18n.t(value.connected?'目录信任：当前连接已验证':'目录信任：在 Claude 的 Code 页面选择下方目录，并亲自确认信任；完成后点击“初始化连接”。');
        for(const button of [authorize,copy,check,start])button.disabled=busy;
        authorize.disabled=busy||value.accessibility?.setupState==='ready';
        const needsGateway=!value.gatewayRunning&&!value.localDesktop;
        start.disabled=busy||needsGateway||value.connected||(value.localDesktop&&!value.developerMode)||(value.platform==='darwin'&&value.accessibility?.setupState!=='ready');
        reason.textContent=BridgeI18n.t(needsGateway?'可先完成授权准备；启动网关后再初始化连接。':value.accessibility?.reason||'');
      };
      const refresh=async requestPermission=>{
        if(busy||closed)return;busy=true;render();
        try{const result=await this.api.desktopSessions({action:'claude-prerequisites',requestPermission});if(!closed)value=result;}
        catch(error){if(!closed)this.feedback(error.message,true);}
        finally{busy=false;if(!closed)render();}
      };
      authorize.onclick=()=>refresh(true);check.onclick=()=>refresh(false);
      copy.onclick=async()=>{
        try{
          if(value.localDesktop)await navigator.clipboard.writeText(value.workspace);
          else await this.api.desktopSessions({action:'copy-claude-workspace'});
          if(!closed)reason.textContent=BridgeI18n.t('连接目录已复制');
        }catch(error){if(!closed)this.feedback(error.message,true);}
      };
      start.onclick=()=>{initialize=true;dialog.close();};close.onclick=()=>dialog.close();
      dialog.addEventListener('close',()=>{closed=true;localStorage.setItem(key,'seen');dialog.remove();release();if(initialize)this.action('connect-claude');},{once:true});
      for(const button of [authorize,copy,check,start,close])button.type='button';
      actions.append(authorize,copy,check,start,close);dialog.append(title,intro,permission,developer,trust,path,reason,actions);document.body.append(dialog);render();dialog.showModal();close.focus();
    }catch(error){release();this.feedback(error.message,true);}
  }
  renderScan(){
    const node=document.getElementById('client-scan-status'),blocked=!!this.scanning||!!this.busy||!!this.choosingClient;
    if(node){
      const t=BridgeI18n.t,message=this.instanceError||this.clientsError||this.scanMessage;
      const result=message?t(message):this.scanIssues?.map(row=>clientLabelValue(row.distribution,t(row.error))).join('\n');
      const text=[result,t(ClientLifecycle.sessionNotice(this.windowsSession))].filter(Boolean).join('\n');
      if(node.textContent!==text)node.textContent=text;
      node.classList.toggle('error',!!this.scanError||!!this.instanceError||!!this.clientsError);
      if(node.dataset.scanning!==String(!!this.scanning))node.dataset.scanning=String(!!this.scanning);
    }
    const pathsBlocked=blocked||!!this.clientProfileLoading||this.hasUncertain();
    if(this.applicationsButton&&this.applicationsButton.disabled!==pathsBlocked)this.applicationsButton.disabled=pathsBlocked;
    const button=document.getElementById('refresh-clients');
    if(button){
      const label=button.querySelector('[data-client-scan-label]')||button,key=this.scanning?'正在扫描…':'重新扫描',text=BridgeI18n.t(key);
      if(button.disabled!==blocked)button.disabled=blocked;
      if(label.dataset.i18n!==key)label.dataset.i18n=key;
      if(label.textContent!==text)label.textContent=text;
    }
    this.root.querySelectorAll('[data-desktop-action]').forEach(button=>button.disabled=blocked||(button.dataset.desktopAction!=='scan'&&this.hasUncertain()));
  }
  async updateComponent(client){
    if(!this.gatewayRunning||this.busy||this.scanning||this.choosingClient||this.hasUncertain())return;
    this.choosingClient=client.id;
    try{
      const payload=await ClientLifecycle.chooseComponentUpdate(client);
      if(!payload||this.managementClients().find(row=>row.id===client.id)?.componentUpdate?.target!==payload.target)return;
      this.busy=true;this.clientsRevision++;this.statusRevision++;this.renderClients();this.renderScan();
      const result=await ClientLifecycle.request(()=>this.api.desktopSessions(payload),{timeout:90000});
      if(result.clients)this.clients=result.clients;
    }catch(error){this.feedback(error.message,true);}
    finally{this.busy=false;this.choosingClient=null;this.renderClients();this.renderScan();await this.refreshClients(true);}
  }
  async toggleClient(id,enabled,{initializeDesktop=false,connectionMode}={}){
    const client=this.managementClients().find(row=>row.id===id);
    initializeDesktop=initializeDesktop||enabled&&id==='codex'&&client?.localDesktop===true&&client.configured!==true;
    if(this.busy||this.scanning||this.choosingClient||this.hasUncertain()||!client||(enabled&&!(client.selectable??client.configured)))return;
    let choice;
    if(initializeDesktop&&(!enabled||this.gatewayRunning===false&&!client.localDesktop||!this.connection(client).canInitialize))return;
    if(initializeDesktop||(!enabled&&this.gatewayRunning!==false&&client.canQuitDesktop!==false)){
      this.choosingClient=id;this.clientsRevision++;this.statusRevision++;this.renderClients();this.renderScan();
      try{choice=await (initializeDesktop?ClientLifecycle.chooseInitialize(client):ClientLifecycle.chooseDisable(client));}
      finally{this.choosingClient=null;this.renderClients();this.renderScan();}
      if(choice===null||initializeDesktop&&!choice)return;
    }
    if(id==='codex'&&initializeDesktop){
      this.busy=true;this.operationFailures??=new Map();this.operationFailures.delete(id);this.renderClients();
      try{
        const initialized=await ClientLifecycle.request(()=>this.api.accounts({action:'initializeDesktopRuntime',...ClientLifecycle.codexInitialization(choice)}),{timeout:this.lifecycleTimeout??45000});
        const review=initialized?.desktopRuntime?.initializationConfirmation;
        if(client.localDesktop===true&&review){
          if(!window.confirm(BridgeI18n.t(review.reason))){
            await this.api.accounts({action:'cancelDesktopRuntimeInitialization',requestId:review.requestId,quitConfirmation:review.token});
            return;
          }
          await ClientLifecycle.request(()=>this.api.accounts({action:'initializeDesktopRuntime',requestId:review.requestId,confirmed:true,tasksConfirmed:true,acknowledgeUnavailable:true,quitConfirmation:review.token}),{timeout:this.lifecycleTimeout??45000});
        }
        this.feedback(BridgeI18n.t('正在初始化 Codex 连接'));
      }catch(error){this.operationFailures.set(id,ClientLifecycle.failure('initialize',error,'desktop'));this.feedback(error.message,true);}
      finally{this.busy=false;await this.refreshClients(true);}
      return;
    }
    const intent={...ClientLifecycle.initializationFields(initializeDesktop&&choice),...(connectionMode?{connectionMode}:{})};
    const acknowledgeUnavailable=!enabled&&choice==='recovery',forceDesktop=choice==='force';
    const quitDesktop=!enabled&&(choice===true||forceDesktop||acknowledgeUnavailable);
    const before=this.clients;
    this.operationFailures??=new Map();this.operationFailures.delete(id);
    this.busy=true;this.pendingClient={id,enabled,quitDesktop,forceDesktop};this.clientsRevision++;this.statusRevision++;
    if(!(id==='codex'&&client.quitConfirmationSupported===true&&quitDesktop&&!forceDesktop))this.clients=this.withClientEnabled(id,enabled);
    this.renderClients();this.renderScan();
    try{const value=await ClientLifecycle.toggleRequest(client,{action:'toggle-client',provider:id,enabled,...intent,...(!enabled?{quitDesktop}:{}),...(forceDesktop?{forceDesktop:true,forceConfirmed:true}:{}),...(acknowledgeUnavailable?{acknowledgeUnavailable:true}:{})},payload=>this.api.desktopSessions(payload),{timeout:this.lifecycleTimeout??45000});if(value.clients)this.clients=value.clients;this.gatewayRunning=value.gatewayRunning??this.gatewayRunning;this.windowsSession=value.windowsSession??this.windowsSession;}
    catch(error){this.operationFailures.set(id,{...ClientLifecycle.failure(initializeDesktop?'initialize':enabled?'enable':forceDesktop?'force':quitDesktop?'quit':'disable',error,'desktop'),connectionMode:intent.connectionMode});this.clients=before;this.feedback(error.message,true);}
    finally{this.busy=false;this.pendingClient=null;this.renderClients();this.renderScan();await this.refreshClients(true);}
  }
  async startWsl(distribution){
    if(!this.gatewayRunning||this.busy||this.scanning||this.choosingClient||this.hasUncertain()||
        !this.wslDistributions?.some(row=>row.distribution===distribution))return;
    this.startingWsl=distribution;this.busy=true;this.clientsRevision++;this.statusRevision++;
    this.scanMessage='';this.scanIssues=null;this.renderClients();this.renderScan();
    try{
      const value=await ClientLifecycle.request(()=>this.api.desktopSessions({action:'start-wsl',distribution}),{timeout:this.lifecycleTimeout??120000});
      this.applyClientSnapshot(value);this.scanIssues=value.errors;this.scanError=!!this.scanIssues?.length;
      if(!this.scanError&&this.wslDistributions?.some(row=>row.distribution===distribution))
        this.feedback(BridgeI18n.t('未发现可接入的 Codex 或 Claude Code 配置'));
    }catch(error){this.scanMessage=error.message;this.scanError=true;this.feedback(BridgeI18n.t(error.message),true);}
    finally{this.busy=false;this.startingWsl=null;this.renderClients();this.renderScan();}
  }
  async connectWsl(id){
    const client=this.managementClients().find(row=>row.id===id);
    if(!client||this.busy||this.scanning||this.choosingClient||this.hasUncertain()||this.gatewayRunning===false||!this.connection(client).canConnectWsl)return;
    this.operationFailures??=new Map();this.operationFailures.delete(id);
    this.busy=true;this.connectingWsl=id;this.clientsRevision++;this.statusRevision++;this.renderClients();this.renderScan();
    try{await ClientLifecycle.connectWsl(client,({action,...fields})=>this.api.cliAccess({action:'wslAccounts',...fields,operation:action}),{timeout:this.lifecycleTimeout??120000});}
    catch(error){this.operationFailures.set(id,ClientLifecycle.failure('connect-wsl',error,'desktop'));this.feedback(error.message,true);}
    finally{this.busy=false;this.connectingWsl=null;this.renderClients();this.renderScan();await this.refreshClients(true);}
  }
  async selectConnectionMode(id,mode){
    const client=this.managementClients().find(row=>row.id===id);
    if(!client||this.busy||this.scanning||this.choosingClient||this.hasUncertain())return;
    this.choosingClient=id;this.clientsRevision++;this.statusRevision++;this.renderClients();this.renderScan();let accepted;
    try{accepted=await ClientLifecycle.confirmConnectionMode(client,mode);}finally{this.choosingClient=null;this.renderClients();this.renderScan();}
    if(accepted&&this.api.desktopServiceMode==='cli-only'&&id==='zcode'&&mode==='official-remote'){
      this.busy=true;this.clientsRevision++;this.statusRevision++;this.renderClients();this.renderScan();
      try{await this.api.desktopSessions({action:'zcode-official-connect'});}
      catch(error){this.feedback(error.message,true);}
      finally{this.busy=false;this.renderClients();this.renderScan();}
      await this.zcodeOfficial?.refresh();return;
    }
    if(accepted){await this.toggleClient(id,true,{connectionMode:mode});if(id==='zcode')await this.zcodeOfficial?.refresh();}
  }
  async editApplications(){
    if(this.clientProfileLoading||this.openClientProfile?.open||this.applicationsButton.disabled)return;
    this.clientProfileLoading=true;this.renderScan();
    const request=(operation,fields)=>this.api.desktopSessions({action:'client-profiles',operation,...fields});
    try{
      const {applications}=await request('applications'),page=document.getElementById('clients-page');
      if(page?.hidden||page?.classList.contains('configuration-open')||this.applicationsButton.hidden)return;
      if(!applications?.length)throw Error('暂无可选程序');
      const view=this.clientProfileDialog(),{dialog,title}=view,{node,button,field,formActions}=DesktopUI,t=BridgeI18n.t;
      title.textContent=t('程序路径');
      const form=node('form','client-add-form'),fields=node('div','ui-stack');
      const client=field('application-client','客户端',{},node('select'));
      const path=field('application-path','应用程序路径',{spellcheck:false,autocomplete:'off'});
      for(const item of applications)client.input.append(node('option','',item.name));
      const modes=node('div','ui-segment client-add-environment'),automatic=node('button','','自动识别'),manual=node('button','','手动指定');
      modes.setAttribute('role','group');modes.setAttribute('aria-label',t('程序路径'));
      automatic.type=manual.type='button';modes.append(automatic,manual);
      const choose=button('选择应用程序','is-surface'),line=node('div','ui-field-row client-add-path');
      line.append(path.input,choose);path.block.replaceChildren(path.caption,line);
      fields.append(client.block,modes,path.block);form.append(fields);dialog.append(form);
      const {error,cancel,save}=formActions(form,'保存','取消');
      let current,draft,custom,busy=false;
      const update=()=>{
        for(const control of [client.input,automatic,manual,path.input,choose,cancel])control.disabled=busy;
        save.disabled=busy||(custom?!draft.trim()||draft.trim()===current.application:!current.application);
        path.input.title=path.input.value;
      };
      const mode=selected=>{
        custom=selected;automatic.setAttribute('aria-pressed',String(!custom));manual.setAttribute('aria-pressed',String(custom));
        path.input.readOnly=!custom;choose.hidden=!custom;
        path.input.placeholder=t(custom?'选择应用程序，或输入完整路径':current.application?'保存后重新识别':'尚未发现程序');
        path.input.value=custom?draft:current.application?'':current.detected;
        error.textContent=custom&&current.missing&&draft===current.application?t('原路径已不可用，请重新选择或恢复自动识别。'):'';
        update();
      };
      const select=()=>{
        current=applications[client.input.selectedIndex];draft=current.application||current.detected||'';
        mode(!!current.application);
      };
      select();client.input.onchange=select;
      automatic.onclick=()=>mode(false);manual.onclick=()=>{mode(true);path.input.focus();path.input.select();};
      path.input.oninput=()=>{draft=path.input.value;error.textContent='';update();};
      cancel.onclick=()=>dialog.close();
      dialog.addEventListener('cancel',event=>{if(busy)event.preventDefault();});
      const run=async task=>{
        if(busy||!view.isOpen())return;
        busy=true;error.textContent='';update();
        try{await task();}catch(e){if(view.isOpen())error.textContent=t(e.message);}
        finally{busy=false;if(view.isOpen())update();}
      };
      choose.onclick=()=>run(async()=>{
        const file=await this.api.choose('file');if(file&&view.isOpen()){draft=file;mode(true);}
      });
      form.onsubmit=event=>{
        event.preventDefault();if(save.disabled)return;
        run(async()=>{
          await request('set-application',{family:current.family,surface:current.surface,
            application:custom?draft.trim():null,previous:current.application});
          dialog.close();await this.refreshClients(true);this.feedback(t('配置已保存'));
        });
      };
      view.show(client.input);
    }catch(e){this.feedback(BridgeI18n.t(e.message),true);}
    finally{this.clientProfileLoading=false;this.renderScan();}
  }
  async addClient(){
    if(this.clientProfileLoading||this.openClientProfile?.open)return;
    this.clientProfileLoading=true;
    try{
      const value=await this.api.desktopSessions({action:'client-profiles',operation:'list'});
      const page=document.getElementById('clients-page');
      if(page?.hidden||page?.classList.contains('configuration-open'))return;
      const view=this.clientProfileDialog(),{dialog,title}=view,{node,button}=DesktopUI,t=BridgeI18n.t;
      title.textContent=t('添加客户端');
      const picker=node('div','client-add-picker'),list=node('div','client-add-types squircle');
      const actions=node('div','dialog-actions'),cancel=button('取消','is-surface');
      cancel.onclick=()=>dialog.close();actions.append(cancel);picker.append(list,actions);dialog.append(picker);
      const families=[
        ['codex','Codex','独立配置目录','独立配置目录或 WSL 实例'],
        ['claude','Claude','独立配置目录','独立配置目录或 WSL Claude Code'],
        ['deepseek','DSH','独立 DeepSeek Harness 数据目录'],
        ['antigravity','Antigravity','指定已安装的 App、IDE 或 agy 程序'],
        ['zcode','ZCode','选择已安装的 ZCode 应用'],
      ];
      for(const [family,label,description,wslDescription] of families){
        const capability=value.capabilities?.find(row=>row.family===family),option=node('button','client-add-type');
        const icon=node('span','client-add-type-icon'),image=node('img'),copy=node('span','client-add-type-copy');
        const name=node('strong','client-add-type-name',label);
        const available=capability?.supported===true;
        const wslSupported=available&&this.api.platform==='win32'&&capability.wslSupported===true&&['codex','claude'].includes(family);
        const summary=node('span','client-add-type-summary',!available
          ?capability?.reason||'暂不可用'
          :wslSupported?wslDescription:description);
        option.type='button';option.disabled=!available;option.dataset.clientAddFamily=family;
        name.id='client-add-type-'+family;summary.id=name.id+'-description';
        option.setAttribute('aria-labelledby',name.id);option.setAttribute('aria-describedby',summary.id);
        image.src='../web/client-icons/'+family+'.png';image.alt='';icon.append(image);copy.append(name,summary);option.append(icon,copy);
        if(!option.disabled){
          const arrow=node('span','chevron','›');arrow.setAttribute('aria-hidden','true');option.append(arrow);
        }
        option.onclick=()=>{
          if(option.disabled||picker.hidden||!view.isOpen())return;
          const back=()=>{form.hidden=true;form.remove();picker.hidden=false;title.textContent=t('添加客户端');option.focus();};
          const {form,home}=this.clientProfileForm(view,{family,label,kind:capability.kind,wslSupported},back);
          picker.hidden=true;dialog.append(form);home.focus();
        };
        list.append(option);
      }
      view.show(cancel);
    }catch(error){this.feedback(error.message,true);}
    finally{this.clientProfileLoading=false;this.renderScan();}
  }
  clientProfileDialog(){
    const {node}=DesktopUI;
    const dialog=node('dialog','ui-dialog ui-form-dialog squircle client-add-dialog'),title=node('h2','ui-form-title');
    title.id='client-add-title';dialog.setAttribute('aria-labelledby',title.id);dialog.append(title);
    let closed=false;
    dialog.addEventListener('close',()=>{
      closed=true;if(this.openClientProfile===dialog)this.openClientProfile=null;dialog.remove();
    });
    const show=focus=>{
      this.openClientProfile=dialog;document.body.append(dialog);dialog.showModal();focus.focus();
    };
    return {dialog,title,show,isOpen:()=>!closed&&dialog.open};
  }
  clientProfileForm(view,{family,label,kind,wslSupported},back){
    const {dialog,title}=view,{node,button}=DesktopUI,t=BridgeI18n.t,application=kind==='default-application';
    title.textContent=t('添加 Codex 客户端').replace('Codex',label);
    const field=(id,text,maxLength)=>{
      return DesktopUI.field('client-add-'+id,text,{required:true,...(maxLength?{maxLength}:{})});
    };
    const nameField=field('name','客户端名称',80),homeField=field('path',application?'应用程序路径':'Codex 配置目录');
    const name=nameField.input,home=homeField.input;name.value=t('Codex 独立配置').replace('Codex',label);
    const help=node('p','hint ui-field-help');
    const localHelp=application?(family==='antigravity'?'支持 App、IDE 或官方 agy 程序，原账号和会话不变。':'保存后可在管理页选择连接方式。'):'使用此目录中的账号和会话，不更改默认接入。';
    const choose=button(application?'选择应用程序':'选择文件夹','is-surface'),scan=button('扫描配置','is-surface');
    const pathRow=node('div','ui-field-row client-add-path'),tools=node('div','client-add-tools');
    pathRow.append(home,choose);homeField.block.replaceChildren(homeField.caption,pathRow);
    const candidates=node('div','client-config-candidates');candidates.hidden=true;
    const form=node('form','client-add-form'),fields=node('div','ui-stack');
    const wslFields=node('div','client-add-wsl-fields'),distroField=field('distro','WSL 发行版',256),userField=field('user','Linux 用户',256);
    const distribution=distroField.input,user=userField.input;
    distribution.placeholder='Ubuntu-24.04';user.placeholder='username';wslFields.append(distroField.block,userField.block);

    const environmentField=node('div','ui-field-block'),environmentLabel=node('span','ui-field-label','运行环境');
    const segment=node('div','ui-segment client-add-environment');
    environmentLabel.id='client-add-environment-label';segment.setAttribute('role','group');segment.setAttribute('aria-labelledby',environmentLabel.id);environmentField.append(environmentLabel,segment);
    const environmentButtons=Object.fromEntries([['local','此电脑'],['wsl','WSL']].map(([id,label])=>{
      const option=node('button','',label);option.type='button';option.dataset.envBtn=id;segment.append(option);return [id,option];
    }));
    tools.append(scan);
    fields.append(...(wslSupported?[environmentField]:[]),...(application?[]:[nameField.block]),...(wslSupported?[wslFields]:[]),homeField.block,help,tools,candidates);
    form.append(fields);
    const {error,cancel:backButton}=DesktopUI.formActions(form,'保存配置','返回');
    let environment='local',busy=false;const drafts={local:{home:'',name:name.value},wsl:{home:'',name:name.value}},isWsl=()=>wslSupported&&environment==='wsl';
    const alive=()=>view.isOpen()&&!form.hidden;
    const clearCandidates=()=>{candidates.replaceChildren();candidates.hidden=true;};
    const updateControls=()=>{
      distribution.disabled=user.disabled=busy||!isWsl();
      for(const control of form.querySelectorAll('button'))control.disabled=busy;
      form.setAttribute('aria-busy',String(busy));
    };
    const updatePathHint=()=>{
      const hint=isWsl()?'/home/'+(user.value.trim()||'username')+(family==='codex'?'/.codex':'/.claude')
        :application?t('选择应用程序，或输入完整路径'):this.configurationExample(family);
      if(home.placeholder!==hint)home.placeholder=hint;
    };
    const updateEnvironment=()=>{
      const selected=isWsl();
      wslFields.hidden=!selected;choose.hidden=selected;scan.hidden=tools.hidden=application||selected;
      for(const [id,option] of Object.entries(environmentButtons))option.setAttribute('aria-pressed',String(id===environment));
      homeField.caption.textContent=selected?t('Linux 配置目录'):application?t('应用程序路径'):t('Codex 配置目录').replace('Codex',label);
      help.textContent=t(selected?'请先启动 WSL 发行版。保存时只检查配置目录。':localHelp);
      updatePathHint();updateControls();
    };
    for(const [id,option] of Object.entries(environmentButtons)){
      option.onclick=()=>{
        if(!alive()||busy||!wslSupported||id===environment)return;
        drafts[environment]={home:home.value,name:name.value};environment=id;const draft=drafts[id];home.value=draft.home;name.value=draft.name;
        clearCandidates();error.textContent='';updateEnvironment();
      };
    }
    user.oninput=updatePathHint;updateEnvironment();
    const run=async task=>{
      if(busy||!alive())return;
      busy=true;error.textContent='';updateControls();
      try{await task();}catch(e){if(alive())error.textContent=t(e.message);}
      finally{busy=false;if(alive())updateControls();}
    };
    choose.onclick=()=>run(async()=>{
      const path=await this.api.choose(application?'file':'folder');if(path&&alive())home.value=path;
    });
    scan.onclick=()=>run(async()=>{
      const value=await this.api.desktopSessions({action:'client-profiles',operation:'scan',family,kind});if(!alive())return;
      clearCandidates();candidates.hidden=false;
      const rows=(value.candidates||[]).filter(row=>row.family===family&&row.kind===kind);
      if(!rows.length){candidates.append(node('p','ui-field-help','未发现新的配置目录，可选择文件夹或手动输入路径。'));return;}
      for(const row of rows){
        const choice=button(undefined,'is-surface client-add-candidate');choice.textContent=row.home;
        choice.onclick=()=>{if(!busy&&alive()){
          home.value=row.home;const basename=row.home.split(/[\\/]/).at(-1);
          name.value=family==='codex'&&row.label==='Codex · '+basename?'Codex '+basename:row.label;
        }};candidates.append(choice);
      }
    });
    form.onsubmit=event=>{
      event.preventDefault();
      return run(async()=>{
        const profile=isWsl()
          ?{kind:'wsl-cli',distribution:distribution.value,user:user.value,home:home.value,label:name.value}
          :application?{kind,application:home.value}:{kind,home:home.value,label:name.value};
        const value=await this.api.desktopSessions({action:'client-profiles',operation:'save',family,...profile});
        if(!alive())return;
        dialog.close();await this.refreshClients(true);this.feedback(t('Codex 客户端已保存').replace('Codex',label));
        if(value.instance?.id)await this.manageClient(this.managementClients().find(row=>row.id===value.instance.id)||value.instance);
      });
    };
    backButton.onclick=()=>{if(!busy&&alive())back();};
    return {form,home};
  }
  visibleClients(clients=this.clients||[]){
    return this.managementClients(clients).filter(client=>{
      // An enabled WSL entry also sets the aggregate Claude configured and CLI flags.
      if(client.id==='claude'&&!client.enabled&&!client.installed&&!client.running&&!client.connected&&client.entries?.some(entry=>entry.enabled))return client.localCliAvailable===true;
      return client.installed||client.cliAvailable||client.configured||client.enabled||client.connected||client.running||client.kind==='desktop-profile'||client.bindingMode==='manual';
    });
  }
  renderClientHeader(){
    if(!this.activeClientId||!window.GatewayLayout?.settings)return;
    const clients=this.managementClients(),settings=window.GatewayLayout.settings;
    const client=clients.find(row=>row.id===this.activeClientId);
    if(!client){
      // Overview can open Codex before the first inventory response.
      if(this.activeClientId==='codex'){
        const codex={id:'codex',name:'Codex'};
        settings.update(codex,codex,{scope:BridgeI18n.t('此电脑'),routes:[]},{},[]);
      }
      return;
    }
    const target=settings.wsl&&clients.find(row=>row.id===settings.wsl.entry);
    const entry=target||client;
    settings.update(client,entry,this.clientAccess(entry),this.connection(entry),this.homeClientView(entry).actions);
  }
  homeClientView(client){
    const t=BridgeI18n.t,displayName=clientHomeName(client);
    const pending=this.pendingClient?.id===client.id?this.pendingClient:null,state=this.connection(client),failure=this.operationFailures?.get(client.id);
    const connecting=this.connectingWsl===client.id,blocked=!!(this.busy||this.scanning||this.choosingClient),uncertain=this.hasUncertain();
    let label,reason='',tone='';
    if(pending||connecting){
      label=connecting?'正在启动 WSL 并读取接入状态。':this.gatewayRunning===false?'正在保存…':pending.enabled
        ?(state.waiting?state.label:client.id==='claude'?'正在连接…':'正在打开应用…')
        :pending.forceDesktop?'正在后台强制结束…':pending.quitDesktop?'正在退出应用…':'正在停用接入…';
      reason=!connecting&&pending.enabled&&state.waiting?state.reason:'';
      tone='is-amber';
    }else if(failure){
      label=failure.uncertain?'待确认':'操作失败';reason=ClientLifecycle.failureMessage(failure);tone=failure.uncertain?'is-amber':'is-error';
    }else if(this.gatewayRunning===false&&client.enabled&&!client.localDesktop){
      label='随网关启动';
    }else if(!client.enabled&&!state.waiting&&client.setupStatus!=='unsupported'){
      label='未启用';
    }else if(client.setupStatus==='needs-initialization'&&!state.error&&!state.ready&&!state.waiting&&(state.canInitialize||client.id==='claude'&&client.installed)){
      label='尚未连接';
    }else if(state.ready&&state.label==='已连接'){
      label=state.label;tone='is-jade';
    }else{
      label=state.label;reason=state.reason;tone=state.error?'is-error':'is-amber';
    }
    const actions=[],action=(id,text,variant,disabled,run)=>actions.push({id,text:t(text),variant,disabled:!!disabled,run});
    const update=ClientLifecycle.componentStatus(client);
    if(update&&!pending&&!failure&&this.gatewayRunning!==false){
      label=update;reason='';tone=client.componentUpdate.state==='failed'?'is-error':'is-amber';
      if(client.componentUpdate.state==='waiting')
        action('update-component','更新接入组件','is-soft',blocked||uncertain,()=>this.updateComponent(client));
    }
    if(!failure&&(state.canConnectWsl||connecting)&&this.gatewayRunning!==false)
      action('wsl',connecting?'正在连接，请稍候…':'启动并连接 WSL','is-primary',blocked||uncertain,()=>this.connectWsl(client.id));
    if(failure)action(failure.uncertain?'refresh':'retry',failure.uncertain?'刷新状态':ClientLifecycle.retryLabel(failure.action),'is-primary',
      blocked||this.clientsLoading||(!failure.uncertain&&uncertain),()=>failure.uncertain?this.refreshClients(true):this.retryOperation(client.id));
    if(!failure&&state.retryable&&this.gatewayRunning!==false)
      action('reconnect','重试连接','is-primary',blocked||uncertain,()=>this.toggleClient(client.id,true));
    if((client.enabled||client.localDesktop===true)&&!failure?.uncertain&&['codex','zcode'].includes(client.id)&&!(client.id==='codex'&&state.ready&&client.componentUpdate?.state!=='failed')&&state.canInitialize&&(this.gatewayRunning!==false||client.localDesktop===true))
      action('initialize',state.initializeLabel,'is-soft',blocked||uncertain,()=>this.toggleClient(client.id,true,{initializeDesktop:true}));
    const canRecover=!update||client.componentUpdate.state==='failed';
    if(canRecover&&client.enabled&&!failure&&client.id==='deepseek'&&client.backgroundRunning&&(!client.mainRunning||['restart-required','failed'].includes(client.setupStatus))){
      action('recover','恢复并重新接入','is-primary',blocked||uncertain,()=>this.recoverDeepseek(true));
    }else if(canRecover&&client.enabled&&!failure&&this.gatewayRunning!==false&&client.id==='deepseek'&&['restart-required','needs-first-launch'].includes(client.setupStatus)){
      const restart=client.setupStatus==='restart-required',command=restart?'restart-deepseek':'connect-deepseek';
      action(command,restart?'重启并接入':'打开并接入','is-primary',blocked||uncertain,()=>this.action(command));
    }
    if((client.enabled||state.waiting)&&!failure&&(this.gatewayRunning!==false||client.localDesktop)&&client.id==='claude'&&client.installed&&!client.connected&&client.setupStatus!=='unsupported'){
      const restart=client.setupStatus==='restart-required',waiting=state.waiting,setup=client.localDesktop||client.setupStatus==='needs-trust';
      const text=waiting?'取消连接':restart?'重启并接入':setup?'Claude 接入准备':client.setupStatus==='needs-permission'?'授权并连接':['needs-developer-mode','needs-trust','needs-unlock','needs-desktop','needs-retry'].includes(client.setupStatus)?'重试初始化':client.componentUpdate?.state==='initialization'?state.initializeLabel:'初始化连接';
      const command=waiting?'cancel-claude':restart?'restart-claude':setup?'setup-claude':'connect-claude';
      action(command,text,waiting?'is-soft':'is-primary',blocked||uncertain,()=>this.action(command));
    }
    if(client.id==='claude'&&!client.connected&&client.canConfirmQuit)
      action('quit-claude','退出 Claude…','is-soft',this.busy||this.scanning,()=>this.quitClaude());
    if(!client.enabled&&client.running&&client.canQuitDesktop!==false&&this.gatewayRunning!==false)
      action('quit-desktop','关闭电脑 App…','is-soft',blocked||uncertain,()=>this.toggleClient(client.id,false));
    const wallet=!actions.length&&!this.homeScopePending&&this.summaryRunning()&&client.enabled&&this.gatewayRunning===true&&!pending
      &&(client.id==='codex'||client.id==='deepseek'||client.family==='deepseek')?client.id:null;
    const status=label===undefined?'':t(label),statusReason=reason?t(reason):'';
    return {parent:client.parentId||null,enabled:!!client.enabled,icon:client.icon||client.id,name:t(displayName),
      routes:this.clientAccess(client).routes,routesLabel:t('接入方式'),
      wsl:['wsl-cli','wsl-claude-cli'].includes(client.kind),status:statusReason&&statusReason!==status?clientLabelValue(status,statusReason):status,
      tone,statusBusy:String(!!pending||connecting||state.waiting),manage:t('管理')+' '+displayName,
      toggleLabel:t('启用')+' '+displayName,toggleTitle:client.reason&&(reason||!client.enabled&&!(client.selectable??client.configured))?t(client.reason):'',toggleBusy:String(!!pending||connecting),
      toggleDisabled:!!((!client.enabled&&!(client.selectable??client.configured))||blocked||uncertain),actions,wallet};
  }
  buildHomeClientRow(id){
    const {node}=DesktopUI;
    const row=node('li','client-row'),leading=node('button','client-row-leading'),logo=node('span','client-row-logo'),img=node('img');
    const identity=node('span','client-row-text'),name=node('span','client-row-name'),title=node('strong'),status=node('span','client-row-status');
    const routes=node('div','client-row-routes');
    routes.setAttribute('role','group');
    const extra=node('div','client-row-extra'),controls=node('div','client-row-controls'),gear=node('button','ghost-icon-btn'),toggle=node('input','ui-switch');
    const badge=node('span','ui-badge is-iris','WSL');
    row.dataset.clientId=id;leading.type=gear.type='button';leading.dataset.clientLeading=id;
    gear.dataset.manageClient=id;gear.dataset.manageKind='settings';
    gear.innerHTML='<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1.51 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>';
    toggle.type='checkbox';toggle.setAttribute('role','switch');status.setAttribute('role','status');img.alt='';
    logo.append(img);name.append(title);identity.append(name,status);leading.append(logo,identity);
    controls.append(gear,toggle);row.append(leading,routes,extra,controls);
    const entry={row,img,name,title,badge,status,routes,extra,gear,toggle};
    leading.onclick=gear.onclick=()=>this.manageClient(entry.client);
    toggle.onchange=()=>this.toggleClient(id,toggle.checked);
    return entry;
  }
  updateHomeClientRow(entry,client){
    // Management always sees the latest client, even when none of its visible fields changed.
    entry.client=client;
    const view=this.homeClientView(client),before=entry.view||{};
    const {row,img,name,title,badge,status,routes,extra,gear,toggle}=entry;
    if(before.parent!==view.parent){if(view.parent)row.dataset.clientParent=view.parent;else delete row.dataset.clientParent;}
    if(before.enabled!==view.enabled)row.className='client-row'+(view.enabled?'':' is-disabled');
    if(before.icon!==view.icon)img.src='../web/client-icons/'+view.icon+'.png';
    if(before.name!==view.name)title.textContent=view.name;
    if(before.wsl!==view.wsl){if(view.wsl)name.append(badge);else if(before.wsl)badge.remove();}
    if(before.status!==view.status)status.textContent=view.status;
    if(before.routes?.length!==view.routes.length||view.routes.some((route,i)=>before.routes[i]!==route)){
      routes.replaceChildren(...view.routes.map(route=>{
        const label=document.createElement('span');label.textContent=route;return label;
      }));
    }
    if(before.routesLabel!==view.routesLabel)routes.setAttribute('aria-label',view.routesLabel);
    if(before.tone!==view.tone)status.className='client-row-status'+(view.tone?' '+view.tone:'');
    if(before.statusBusy!==view.statusBusy)status.setAttribute('aria-busy',view.statusBusy);
    if(before.manage!==view.manage){gear.title=view.manage;gear.setAttribute('aria-label',view.manage);}
    if(toggle.checked!==view.enabled)toggle.checked=view.enabled;
    if(toggle.disabled!==view.toggleDisabled)toggle.disabled=view.toggleDisabled;
    if(before.toggleBusy!==view.toggleBusy)toggle.setAttribute('aria-busy',view.toggleBusy);
    if(before.toggleLabel!==view.toggleLabel)toggle.setAttribute('aria-label',view.toggleLabel);
    if(before.toggleTitle!==view.toggleTitle)toggle.title=view.toggleTitle;

    const actionKey=JSON.stringify(view.actions.map(({id,text,variant,disabled})=>[id,text,variant,disabled]));
    entry.view=view;
    if(entry.actionKey===actionKey&&(extra.dataset.clientAccount||null)===view.wallet)return;
    entry.actionKey=actionKey;
    // Preserve a still-eligible account slot (and its live quota/balance) across state updates.
    this.homeSummaryViews?.delete(extra);
    extra.replaceChildren();extra.hidden=!view.actions.length;
    if(view.wallet)extra.dataset.clientAccount=view.wallet;else delete extra.dataset.clientAccount;
    if(view.actions.length){
      const buttons=document.createElement('div');buttons.className='client-inline-actions';
      for(const spec of view.actions){
        const button=document.createElement('button');button.type='button';button.className='btn is-pill '+spec.variant;
        button.textContent=spec.text;button.disabled=spec.disabled;
        button.onclick=()=>entry.view.actions.find(action=>action.id===spec.id)?.run();
        buttons.append(button);
      }
      extra.append(buttons);
    }
  }
  reconcileHomeRows(root,clients){
    const entries=this.homeClientRows??=new Map(),ids=new Set(clients.map(client=>client.id));
    for(const [id,entry] of entries)if(!ids.has(id)){entry.row.remove();entries.delete(id);}
    if(!clients.length){
      const empty=this.homeClientEmpty??=Object.assign(document.createElement('p'),{className:'client-empty ui-card squircle'});
      const text=BridgeI18n.t('尚未发现客户端，请添加客户端或重新扫描。');
      if(empty.textContent!==text)empty.textContent=text;
      if(root.children[0]!==empty)root.replaceChildren(empty);
      return;
    }
    const list=this.homeClientList??=Object.assign(document.createElement('ul'),{className:'client-list ui-card squircle'});
    if(root.children[0]!==list){list.setAttribute('role','list');root.replaceChildren(list);}
    const focused=document.activeElement;
    let restoreFocus=false;
    clients.forEach((client,index)=>{
      let entry=entries.get(client.id);
      if(!entry){entry=this.buildHomeClientRow(client.id);entries.set(client.id,entry);}
      this.updateHomeClientRow(entry,client);
      const before=list.children[index]||null;
      if(before===entry.row)return;
      if(entry.row.parentNode===list&&typeof list.moveBefore==='function'){
        list.moveBefore(entry.row,before);
      }else{
        restoreFocus||=!!focused&&!!entry.row.contains?.(focused);
        list.insertBefore(entry.row,before);
      }
    });
    if(restoreFocus&&focused.isConnected&&!focused.disabled&&document.activeElement===document.body)focused.focus({preventScroll:true});
  }
  renderWslDistributions(root){
    const rows=ClientLifecycle.wslDiscovery(this.wslDistributions,{starting:this.startingWsl,running:this.gatewayRunning,
      blocked:!!this.busy||!!this.scanning||!!this.choosingClient||this.hasUncertain()});
    if(!rows.length){this.distributionList?.remove();this.distributionList=null;return;}
    const {node}=DesktopUI,list=this.distributionList??=node('ul','client-list ui-card squircle wsl-distributions');
    if(list.parentNode!==root)root.append(list);
    const signature=JSON.stringify([BridgeI18n.language(),rows]);
    if(list.dataset.snapshot===signature)return;
    list.dataset.snapshot=signature;list.replaceChildren();
    for(const item of rows){
      const row=node('li','client-row'),text=node('span','client-row-text'),title=node('strong','',item.distribution);
      const button=node('button','btn is-pill is-soft',BridgeI18n.t(item.action));
      text.append(title,node('span','client-row-status',BridgeI18n.t(item.label)));
      button.type='button';button.disabled=item.disabled;button.setAttribute('aria-label',button.textContent+' '+item.distribution);
      button.onclick=()=>this.startWsl(item.distribution);row.append(text,button);list.append(row);
    }
  }
  renderClients(){
    this.renderDetails();
    const root=document.getElementById('client-overview');if(!root||!this.clients)return;
    this.reconcileHomeRows(root,this.visibleClients());
    this.renderWslDistributions(root);
    this.renderClientHeader();
    for(const [id,panel] of this.connectionModePanels||[])panel.render(this.managementClients().find(row=>row.id===id));
    this.resumeAccounts();this.syncPolling();
  }
  async manageClient(client){
    const layout=window.GatewayLayout,request=this.managementRequest=(this.managementRequest||0)+1;
    try{
      if(!layout.hasClient(client.id)){
        const wsl=['wsl-cli','wsl-claude-cli'].includes(client.kind);
        if(wsl&&typeof WslAccountsPanel==='undefined')await window.loadWslAccounts();
        if(request!==this.managementRequest)return;
        const page=layout.clientPage(client.id),article=document.createElement('article'),title=document.createElement('h2'),description=document.createElement('p'),notice=document.createElement('p'),content=document.createElement('div');
        title.textContent=client.name;description.textContent=BridgeI18n.t(client.description||'');notice.textContent=BridgeI18n.t(client.configurationNotice||'');notice.hidden=!client.configurationNotice;article.append(title,description,notice);
        if(client.id==='zcode')description.dataset.clientPane=notice.dataset.clientPane='connection';
        if(client.accountNotice){const note=document.createElement('p');note.dataset.clientPane='accounts';note.dataset.i18n=client.accountNotice;note.textContent=BridgeI18n.t(client.accountNotice);article.append(note);}
        content.dataset.clientAccounts='';
        if(!wsl)content.dataset.clientPane='accounts';
        article.append(content);page.append(article);
        if(client.id==='zcode'||ClientLifecycle.connectionModes(client).length>1)this.mountConnectionModes(article,content,client);
        if(client.id==='zcode')this.mountZcodeOfficial(article,content);
        if(wsl){
          const provider=client.kind==='wsl-claude-cli'?'claude':'codex',entry=client.id;
          const panel=new WslAccountsPanel({root:content,provider,desktop:true,
            read:selected=>this.api.cliAccess({action:'wslAccounts',provider,entry:selected,operation:'list'}),
            request:({action,provider:_provider,entry:_entry,...fields})=>this.api.cliAccess({action:'wslAccounts',provider,entry,operation:action,...fields})});
          content.accountPanel=panel;
          this.managementPages.set(entry,{panel,open:()=>panel.select(entry)});
        }else if(client.capabilities?.accounts===true){
          const provider=client.family||client.id,entry=client.kind==='desktop-profile'?client.id:null,scope=entry?{entry}:{},panel=new DesktopClientAccountsPanel({root:content,provider,desktop:true,
            resetUpdates:provider==='antigravity'?value=>this.api.accounts({action:'geminiReset',...value}):null,
            openResetLink:url=>this.api.open(url).catch(error=>this.feedback(error.message,true)),
            read:()=>this.api.desktopSessions({action:'accounts',provider,...scope,operation:'list'}),
            request:({action,provider:_provider,entry:_entry,...value})=>this.api.desktopSessions({action:'accounts',provider,...scope,operation:action,...value}),
            readModels:refresh=>this.api.desktopSessions({action:'account',provider,...scope,refresh}),
            visible:()=>!document.hidden&&!page.hidden&&!page.classList.contains('client-config-hidden'),
            onUpdate:provider==='deepseek'?this.walletIdentityObserver(client.id):undefined,onChanged:()=>this.refreshClients(true)});
          if(provider==='zcode')panel.remoteChanged=()=>this.zcodeOfficial?.refresh();
          layout.settings?.mountAccounts(panel);
          this.accountPanels[client.id]=panel;this.managementPages.set(client.id,{panel,open:()=>panel.resume()});
        }
        if(client.id==='antigravity'&&client.capabilities?.management===true){
          const native=document.createElement('section'),accounts=this.managementPages.get(client.id);article.append(native);
          this.mountAntigravityManagement(native,client);
          const management=this.managementPages.get(client.id);
          if(accounts)this.managementPages.set(client.id,{panel:accounts.panel,open:()=>{accounts.open();return management.open();}});
        }
      }
      const removable=this.api.desktopServiceMode!=='cli-only'||client.capabilities?.remove===true;
      if(removable&&['codex-local','desktop-profile'].includes(client.kind))this.mountClientRemoval(layout.clientPage(client.id),client);
      layout.selectClient(client.id);this.managementPages.get(client.id)?.open();
      if(client.id==='zcode')await this.zcodeOfficial?.refresh();
    }catch(error){this.feedback(error.message,true);}
  }
  mountClientRemoval(page,client){
    if(this.removalControls.has(client.id))return;
    const section=document.createElement('article'),hint=document.createElement('p'),button=document.createElement('button');
    hint.className='hint';hint.dataset.i18n='移除仅取消网关中的客户端登记，保留原应用、账号、聊天和配置文件。';hint.textContent=BridgeI18n.t(hint.dataset.i18n);
    button.type='button';button.dataset.i18n='移除此客户端配置';button.textContent=BridgeI18n.t(button.dataset.i18n);button.onclick=()=>this.removeClient(client.id);
    section.dataset.removeClient=client.id;section.append(hint,button);page.append(section);this.removalControls.set(client.id,section);
  }
  async removeClient(id){
    if(this.busy||this.scanning||this.removingClient)return;
    const client=this.managementClients().find(row=>row.id===id);if(!client||!['codex-local','desktop-profile'].includes(client.kind))return;
    if(client.enabled){this.feedback(BridgeI18n.t('请先停用此客户端的手机接入，再移除配置'),true);return;}
    if(!window.confirm(BridgeI18n.t('确认移除此客户端配置？原应用、账号、聊天和配置文件都会保留。')+'\n'+client.name))return;
    this.removingClient=id;const control=this.removalControls.get(id),button=control?.querySelector('button');if(button)button.disabled=true;
    try{
      await this.api.desktopSessions({action:'client-profiles',operation:'remove',family:client.family||'codex',entry:id,confirmed:true});
      this.accountPanels[id]?.dispose();delete this.accountPanels[id];this.managementPages.delete(id);control?.remove();this.removalControls.delete(id);
      window.GatewayLayout.forgetClient(id);await this.refreshClients(true);this.feedback(BridgeI18n.t('客户端配置已移除'));
    }catch(error){this.feedback(error.message,true);}
    finally{this.removingClient=null;if(button)button.disabled=false;}
  }
  mountConnectionModes(article,before,client){
    const section=document.createElement('section');section.className='accounts-panel';section.dataset.clientConnectionModes=client.id;article.insertBefore(section,before);
    if(client.id==='zcode')section.dataset.clientPane='connection';
    const methods=ClientLifecycle.mountConnectionModes(section);
    const render=value=>{
      const modes=ClientLifecycle.connectionModes(value);
      // An initial inventory can be incomplete. Missing modes must never authorize a switch.
      if(client.id==='zcode'&&modes.length<2){
        const choices=[...modes];
        for(const [id,label] of [['private-pipe','本机连接'],['official-remote','官方远控']]){
          if(!choices.some(mode=>mode.id===id))choices.push({id,label,available:false,configured:false,reason:'连接方式信息不完整，请刷新客户端列表。'});
        }
        value={...value,connectionModes:choices};
      }
      methods.update(value,{disabled:this.busy||this.scanning||!!this.choosingClient||this.hasUncertain(),select:mode=>this.selectConnectionMode(client.id,mode)});
    };
    this.connectionModePanels??=new Map();this.connectionModePanels.set(client.id,{render});render(client);
    if(client.id==='zcode')window.GatewayLayout?.settings?.mountConnectionAction(section);
  }
  mountAntigravityManagement(root,client){
    const node=(tag,text,cls='')=>{const n=document.createElement(tag);n.className=cls;if(text!==undefined){if(tag!=='option')n.dataset.i18n=text;n.textContent=BridgeI18n.t(text);}return n;};
    root.className='accounts-panel';root.dataset.antigravityManagement='';root.dataset.clientPane='sessions';
    const heading=node('div',undefined,'accounts-toolbar'),refresh=node('button','重新加载');refresh.type='button';heading.append(node('h3','会话设置'),refresh);
    const runtime=node('button');runtime.type='button';heading.append(runtime);
    const status=node('p',undefined,'account-muted'),error=node('p',undefined,'error'),plugin=node('p',undefined,'account-muted');status.setAttribute('role','status');error.setAttribute('role','alert');
    const form=node('div',undefined,'cli-access-form'),field=(title,control)=>{const label=node('label');label.append(node('span',title),control);form.append(label);control.setAttribute('aria-label',BridgeI18n.t(title));return label;};
    const source=node('select'),session=node('select'),permission=node('select'),modelRoot=node('div');field('会话来源',source);field('聊天',session);form.append(modelRoot);const permissionField=field('审批方式',permission);
    const modelActions=node('div',undefined,'actions'),saveModel=node('button','应用模型'),savePermission=node('button','应用审批方式');for(const b of [saveModel,savePermission])b.type='button';modelActions.append(saveModel,savePermission);
    const help=node('p','配置仅应用于所选来源的这条聊天。模型来自原客户端；审批需要原会话加载网关 Hook。账号接入在上方管理。','account-muted');root.append(heading,status,error,plugin,form,modelActions,help);
    const readOnly=client.readOnly===true,localModels=readOnly&&client.capabilities?.localModelSettings===true;
    if(readOnly){
      help.textContent=BridgeI18n.t(localModels?'模型选择仅用于通过 Bridge 发送到这条聊天的消息。审批方式由原客户端管理。':'可查看本机聊天和已连接来源的模型。请在原客户端更改模型与审批方式。');
      plugin.hidden=modelRoot.hidden=permissionField.hidden=savePermission.hidden=modelActions.hidden=true;
    }
    let value=null,busy=false,stale=true,picker;
    const currentSource=()=>value?.surfaces?.find(row=>row.id===source.value),currentSession=()=>currentSource()?.sessions?.find(row=>row.id===session.value);
    const option=(label,id)=>{const n=node('option',label);n.value=id;return n;};
    let verifiedCatalog=null;
    const canBrowse=()=>!!currentSession()&&currentSource()?.connected===true&&(readOnly?value?.readOnly===true:value?.enabled===true);
    const updateModel=()=>{
      const row=currentSession(),choice=picker?.valid()?picker.selection():null;
      const allowLocal=localModels&&row?.archived===false&&verifiedCatalog?.capabilities?.localModelSettings===true&&verifiedCatalog.cache?.identity===choice?.modelCatalogIdentity;
      if(readOnly)modelActions.hidden=!localModels||!canBrowse()||row?.archived!==false;
      const current=readOnly?verifiedCatalog?.currentModel:row?.model,effort=readOnly?verifiedCatalog?.currentEffort:row?.effort;
      saveModel.disabled=readOnly&&!allowLocal||busy||stale||!canBrowse()||!choice||choice.model===(current||'')&&(choice.effort||'')===(effort||'');
    };
    picker=new window.BridgeCreationModelPicker({root:modelRoot,cache:new Map(),namespace:()=>[client.id,source.value],onChange:updateModel,fallbackCapabilities:{manualModels:!readOnly,manualEffort:false,effort:false}});
    picker.manualModel.placeholder=BridgeI18n.t('完整原生模型标识，例如 MODEL_PLACEHOLDER_M525');
    const render=()=>{
      const origin=currentSource(),row=currentSession(),enabled=value?.enabled===true;
      const action=ClientLifecycle.antigravityControl(value,source.value);
      runtime.hidden=!action;runtime.disabled=!action||busy||stale;
      runtime.textContent=action?BridgeI18n.t(action.label):'';
      status.textContent=BridgeI18n.t(busy?'正在读取配置…':origin?(origin.historyAvailable?'本机历史可用':'未发现本机历史')+' · '+(origin.connected?'原生服务已连接':'原生服务未连接'):'');
      const routing=origin?.id==='cli'||origin?.id==='ide';
      permissionField.hidden=savePermission.hidden=readOnly||!routing;
      help.hidden=!readOnly&&!routing;
      plugin.textContent=BridgeI18n.t(value?.plugin?.active?(routing?'网关 Hook 已启用；原会话加载后可使用审批与排队。':'网关 Hook 已启用。原会话加载后可使用排队。'):value?.plugin?.enabled?'网关 Hook 已安装；启用接入后生效。':'启用 Antigravity 接入后可安装并启用网关 Hook。');
      source.disabled=refresh.disabled=busy;session.disabled=busy||!origin?.sessions?.length;
      if(readOnly)modelRoot.hidden=stale||!canBrowse();
      picker.setBusy(busy||stale||!canBrowse());
      permission.disabled=readOnly||!routing||busy||stale||!enabled||!row||value?.plugin?.active!==true;
      savePermission.disabled=permission.disabled||permission.value===row?.permissionMode;
      updateModel();
    };
    const selectSession=async()=>{
      const row=currentSession(),surface=source.value,sid=session.value,scope=JSON.stringify([surface,sid]);
      permission.replaceChildren(...(value?.permissionOptions||[]).map(o=>option(o.label,o.value)));
      permission.value=row?.permissionMode||'desktop';
      const same=picker.scope===scope;
      if(readOnly){verifiedCatalog=null;picker.cache.clear();}
      if(readOnly||!same)picker.clear();
      render();
      if(!canBrowse())return;
      const loadCatalog=async refresh=>{
        if(localModels){verifiedCatalog=null;updateModel();}
        const catalog=await this.api.desktopSessions({action:'antigravity-management',operation:'catalog',surface,sessionId:sid,refresh});
        if(localModels&&picker.scope===scope&&picker.read===loadCatalog)verifiedCatalog=catalog;
        return {...catalog,currentModel:row.model||catalog.currentModel||'',currentEffort:row.effort||catalog.currentEffort||''};
      };
      await picker.load(scope,loadCatalog,same);
    };
    const selectSource=async()=>{const rows=currentSource()?.sessions||[],previous=session.value;session.replaceChildren(...rows.map(row=>option(row.title||'新会话',row.id)));session.value=rows.some(row=>row.id===previous)?previous:rows[0]?.id||'';await selectSession();};
    const read=async()=>{value=await this.api.desktopSessions({action:'antigravity-management',operation:'list'});stale=false;const previous=source.value;source.replaceChildren(...(value.surfaces||[]).map(row=>option(row.name,row.id)));source.value=value.surfaces?.some(row=>row.id===previous)?previous:value.surfaces?.find(row=>row.historyAvailable)?.id||value.surfaces?.[0]?.id||'';};
    const run=async task=>{if(busy)return;busy=true;error.textContent='';render();let ok=false;try{await task();ok=true;}catch(e){stale=true;error.textContent=BridgeI18n.t(e.message);}finally{busy=false;render();}return ok;};
    const reload=async()=>{if(await run(read))await selectSource();};
    refresh.onclick=reload;source.onchange=selectSource;session.onchange=selectSession;permission.onchange=render;
    runtime.onclick=async()=>{
      const action=ClientLifecycle.antigravityControl(value,source.value);
      if(runtime.disabled||!action)return;
      const stop=action.payload.operation==='stop';
      if(stop&&!window.confirm(BridgeI18n.t('确认{action}？请先保存工作。').replace('{action}',BridgeI18n.t(action.label))))return;
      if(await run(async()=>{
        const result=await this.api.desktopSessions(action.payload);
        this.feedback(BridgeI18n.t(action.notice(result)));
        await read();
      }))await selectSource();
    };
    const save=async operation=>{const button=operation==='settings'?saveModel:savePermission;if(button.disabled)return;const choice=operation==='settings'?picker.selection():{mode:permission.value};if(await run(async()=>{const result=await this.api.desktopSessions({action:'antigravity-management',operation,surface:source.value,sessionId:session.value,id:crypto.randomUUID(),...choice});if(result.status!=='accepted')throw Error(result.message||'配置结果待核对，请重新加载');await read();this.feedback(BridgeI18n.t('配置已保存'));}))await selectSource();};
    saveModel.onclick=()=>save('settings');savePermission.onclick=()=>save('access');
    this.managementPages.set(client.id,{open:reload});render();
  }
  mountZcodeOfficial(article,before){
    const node=(tag,text,cls='')=>{const value=document.createElement(tag);value.className=cls;if(text!==undefined){value.dataset.i18n=text;value.textContent=BridgeI18n.t(text);}return value;};
    const section=node('section',undefined,'accounts-panel'),heading=node('div',undefined,'account-heading');section.dataset.zcodeOfficial='';section.dataset.clientPane='connection';
    const title=node('h3','官方远控'),refresh=node('button','刷新状态','accounts-refresh');heading.append(title,refresh);
    const help=node('p','使用与此电脑 ZCode 相同的官方账号，并在原 App 中开启 Web 远程控制。会话数据经过 ZCode 官方中继。','account-muted');
    const guide=node('details',undefined,'notification-guide guide-more');guide.dataset.zcodeOfficialGuide='';guide.open=true;
    const steps=node('ol',undefined,'setup-steps');
    for(const [title,description] of [
      ['启动 ZCode 并登录','打开此电脑的 ZCode，登录官方账号。API Key 不能代替官方账号登录。'],
      ['打开移动端远程控制','在 ZCode 左下角打开“移动端远程控制”，开启远控并复制此电脑的连接链接。'],
      ['保存官方远控链接','将链接粘贴到下方“官方远控链接”，点击“保存连接配置”。'],
      ['在网关登录同一账号','点击“登录官方账号”，使用与原 App 相同的官方站点和登录方式，确认登录的是同一账号。'],
      ['连接官方远控','点击“连接官方远控”，在确认框中选择使用官方远控。'],
      ['启动网关并连接手机','网关尚未运行时，在“概览”点击“启动网关”；已运行则无需重启。随后用手机 App 或 Web 连接此网关。'],
      ['确认连接成功','网关应显示“官方远控已连接”，ZCode 左下角远控标识变为绿色。黄色表示启动、连接或等待接入，红色表示错误。']
    ]){const item=node('li');item.append(node('strong',title),node('p',description));steps.append(item);}
    guide.append(node('summary','首次连接步骤'),steps,node('p','原 App 的绿色标识可能来自其他已连接终端，请同时核对本网关的连接状态。','hint'));
    const status=node('p'),reason=node('p',undefined,'hint'),saved=node('p',undefined,'hint');status.setAttribute('role','status');reason.setAttribute('role','status');saved.setAttribute('role','status');
    const label=node('label'),link=node('input');link.type='url';link.autocomplete='off';link.spellcheck=false;link.maxLength=4096;link.dataset.i18nPlaceholder='粘贴此电脑的 Web 远程控制链接';link.placeholder=BridgeI18n.t(link.dataset.i18nPlaceholder);label.append(node('span','官方远控链接'),link);
    const actions=node('div',undefined,'actions'),buttons={};
    for(const [action,text] of [['save','保存连接配置'],['login','登录官方账号'],['migrate','迁移旧登录'],['browser-login','使用系统浏览器登录'],['connect','连接官方远控'],['disconnect','断开官方远控'],['forget','清除官方登录']]){
      const button=node('button',text);button.type='button';button.dataset.officialAction=action;buttons[action]=button;actions.append(button);
    }
    const receiptRow=node('div'),receiptLabel=node('label'),receipt=node('input'),submitReceipt=node('button','提交授权回执');
    receipt.type='url';receipt.autocomplete='off';receipt.spellcheck=false;receipt.maxLength=16384;receipt.dataset.i18nPlaceholder='粘贴浏览器完成授权后的完整回调地址';receipt.placeholder=BridgeI18n.t(receipt.dataset.i18nPlaceholder);
    receiptLabel.append(node('span','授权回执'),receipt);submitReceipt.type='button';submitReceipt.dataset.officialAction='login-receipt';buttons['login-receipt']=submitReceipt;
    receiptRow.append(node('p','通常会自动完成登录；未返回时，可在这里粘贴完整回调地址。','account-muted'),receiptLabel,submitReceipt);
    refresh.type='button';section.append(heading,help,guide,status,reason,label,saved,actions,receiptRow);article.insertBefore(section,before);
    let busy=false,pendingAction='',loadedLink='',error='',guidePending=true;
    const panel=this.zcodeOfficial={value:null};
    const closedDuringAction=new Set();
    panel.clearHistory=()=>{
      panel.rows?.remove();
      panel.rows=null;
    };
    const render=()=>{
      const value=panel.value,unavailable=!value,edited=link.value.trim()!==loadedLink;
      if(value&&guidePending){guide.open=!value.configured;guidePending=false;}
      status.textContent=value?[(value.configured?BridgeI18n.t('已登录')+(value.accountName?' · '+value.accountName:'')+(value.provider?' · '+value.provider:''):BridgeI18n.t('尚未登录官方账号')),
        BridgeI18n.t(value.connected?'官方远控已连接':'官方远控未连接')].join('；'):'';
      reason.textContent=BridgeI18n.t(busy?({state:'正在刷新状态…',save:'正在保存连接配置…',login:'正在打开官方登录…','browser-login':'正在打开官方登录…',migrate:'正在迁移旧登录…','login-receipt':'正在提交授权回执…',connect:'正在连接官方远控…',disconnect:'正在断开官方远控…',forget:'正在清除官方登录…'})[pendingAction]:error||value?.reason||'');reason.className=error?'error':'hint';
      saved.textContent=BridgeI18n.t(edited?'连接配置已修改，尚未保存。':loadedLink?'连接配置已保存。登录失效时需要重新验证。':'请保存此电脑的官方远控链接，再完成官方登录。');label.dataset.dirty=String(edited);
      link.disabled=busy;refresh.disabled=busy;for(const button of Object.values(buttons))button.disabled=busy||unavailable;
      buttons.save.disabled=busy||unavailable||!link.value.trim()||!edited;buttons.login.disabled=busy||unavailable||!loadedLink||edited;buttons.connect.disabled=busy||unavailable||!value?.configured||!loadedLink||edited||value?.connected===true;
      buttons['browser-login'].disabled=buttons.login.disabled;
      if(this.api.desktopServiceMode==='cli-only'){
        buttons['browser-login'].disabled=true;
        if(value?.connected)link.disabled=buttons.save.disabled=buttons.login.disabled=true;
      }
      buttons.migrate.hidden=!value?.legacyLoginSaved;buttons.migrate.disabled=busy||unavailable||!value?.legacyLoginSaved||edited;
      receiptRow.hidden=!value?.browserLoginPending;if(receiptRow.hidden)receipt.value='';receipt.disabled=busy;
      submitReceipt.disabled=busy||unavailable||edited||!value?.browserLoginPending||!receipt.value.trim();
      buttons.disconnect.disabled=busy||!value?.connected;buttons.forget.disabled=busy||!(value?.configured||value?.loginSaved);
    };
    panel.disconnected=generation=>{
      if(busy)closedDuringAction.add(generation);
      if(panel.value?.relayGeneration!==generation)return;
      panel.clearHistory();
      panel.value={...panel.value,connected:false,relayGeneration:null};
      render();
    };
    const perform=async action=>{
      if(busy||this.busy||this.scanning||this.choosingClient)return;
      if(action!=='state'&&buttons[action].disabled)return;
      if(action==='connect')return this.selectConnectionMode('zcode','official-remote');
      if(action==='forget'&&!window.confirm(BridgeI18n.t('清除网关保存的官方登录并断开官方远控？已保存的链接、ZCode 原 App 的账号和任务会保留。')))return;
      panel.clearHistory();
      const edited=link.value!==loadedLink;busy=true;pendingAction=action;error='';this.busy=true;render();this.renderClients();this.renderScan();
      try{
        const value=await this.api.desktopSessions({action:'zcode-official-'+action,...(['save','login','browser-login','connect'].includes(action)?{link:link.value.trim()}:{}),...(action==='login-receipt'?{receipt:receipt.value.trim()}:{})});
        if(action==='login-receipt')receipt.value='';
        panel.value=value;if(!edited||['save','forget'].includes(action))link.value=value.link||'';loadedLink=value.link||'';
      }catch(failure){error=failure.message;this.feedback(error,true);panel.value=null;if(action!=='state')try{panel.value=await this.api.desktopSessions({action:'zcode-official-state'});}catch(_){}}
      finally{
        busy=false;this.busy=false;
        if(closedDuringAction.has(panel.value?.relayGeneration))panel.disconnected(panel.value.relayGeneration);
        closedDuringAction.clear();
        render();this.renderClients();this.renderScan();
      }
      if(action==='state'&&this.api.desktopServiceMode==='cli-only'&&panel.value?.connected&&panel.value.relayGeneration){
        const rows=panel.rows=node('div');
        section.append(rows);
        const current=()=>panel.rows===rows;
        const failed=async failure=>{
          if(!current())return;
          const state=await this.api.desktopSessions({action:'zcode-official-state'}).catch(()=>null);
          if(!current())return;
          if(!state?.connected||state.relayGeneration!==panel.value.relayGeneration){
            panel.clearHistory();
            panel.value=state;
            error=failure.message;
            render();
          }
        };
        await this.readZcodeSessions(rows,panel.value.relayGeneration,current,failed);
      }
      if(!['state','login','browser-login','login-receipt'].includes(action))await this.refreshClients(true);
    };
    for(const [action,button] of Object.entries(buttons))button.onclick=()=>perform(action);
    panel.render=render;refresh.onclick=panel.refresh=()=>perform('state');link.oninput=receipt.oninput=render;render();
  }
  async readZcodeSessions(root,relayGeneration,current,failed){
    const t=BridgeI18n.t;
    const status=document.createElement('p');
    status.className='account-muted';
    status.setAttribute('role','status');
    status.textContent=t('正在读取…');
    root.append(status);
    try{
      const listing=await this.api.desktopSessions({action:'zcode-official-browse'});
      if(!current())return;
      if(!listing.connected||!listing.readOnly||listing.relayGeneration!==relayGeneration)throw Error(t('读取失败'));
      const projects=new Map(listing.projects.map(project=>[project.id,project.name]));
      status.textContent=listing.sessions.length?t('聊天')+' · '+t('只读'):t('没有匹配的聊天');
      let offset=0;
      const more=document.createElement('button');
      more.type='button';
      more.textContent=t('加载更多');
      const appendRows=()=>{
        more.remove();
        const batch=listing.sessions.slice(offset,offset+40);
        for(const session of batch){
          const row=document.createElement('details'),summary=document.createElement('summary');
          row.className='account-compact';
          summary.textContent=[projects.get(session.projectId),session.title||t('新聊天'),session.archived&&t('已归档')].filter(Boolean).join(' · ');
          row.append(summary);
          root.append(row);
          const target={relayGeneration,sessionId:session.id,projectId:session.projectId??null};
          this.bindZcodeHistory(row,target,current,failed);
        }
        offset+=batch.length;
        if(offset<listing.sessions.length)root.append(more);
      };
      more.onclick=appendRows;
      appendRows();
    }catch(failure){
      if(!current())return;
      status.textContent=failure.message;
      await failed(failure);
    }
  }
  bindZcodeHistory(row,target,current,failed){
    const t=BridgeI18n.t;
    let body;
    row.ontoggle=async()=>{
      body?.remove();
      body=null;
      if(!row.open||!current())return;
      const view=body=document.createElement('div');
      const status=document.createElement('p'),older=document.createElement('button'),messages=document.createElement('div');
      status.className='hint';
      status.setAttribute('role','status');
      older.type='button';
      older.hidden=true;
      older.textContent=t('加载更早内容');
      view.append(status,older,messages);
      row.append(view);
      const active=()=>current()&&row.open&&body===view;
      const load=async cursor=>{
        if(!active()||older.disabled)return;
        older.disabled=true;
        status.textContent=t('正在读取…');
        try{
          const request={action:'zcode-official-history',...target};
          if(cursor)Object.assign(request,{beforeRowId:cursor.beforeRowId,revision:cursor.revision,logEpoch:cursor.logEpoch});
          const page=await this.api.desktopSessions(request);
          if(!active())return;
          const next=page.history;
          if(!page.readOnly||page.sessionId!==target.sessionId||page.projectId!==target.projectId||
              next?.relayGeneration!==target.relayGeneration||
              (cursor&&(next.revision!==cursor.revision||next.logEpoch!==cursor.logEpoch))){
            throw Error(t('读取失败'));
          }
          const group=document.createElement('div');
          for(const message of page.messages){
            const speaker=document.createElement('strong'),content=document.createElement('p');
            speaker.textContent=message.role==='user'?t('你'):'ZCode';
            content.textContent=message.text;
            content.className='mono';
            group.append(speaker,content);
          }
          if(page.messages.length)messages.insertBefore(group,messages.children[0]||null);
          status.textContent=messages.children.length||next.hasMore?'':t('这条聊天还没有消息');
          older.hidden=!next.hasMore;
          older.onclick=()=>load(next);
          older.disabled=false;
        }catch(failure){
          if(!active())return;
          messages.replaceChildren();
          older.hidden=true;
          status.textContent=failure.message;
          await failed(failure);
        }
      };
      await load(null);
    };
  }
  resumeAccounts(){
    this.resumeHomeWallets();
    for(const panel of Object.values(this.accountPanels))panel.resume();
  }
  homeVisible(){
    const page=document.getElementById('clients-page');
    return !document.hidden&&!page.hidden&&!page.classList.contains('configuration-open');
  }
  updateHomeVisibility(visible){
    if(visible){this.homeWasVisible=true;this.resumeHomeQuota();return;}
    if(!this.homeWasVisible)return;
    this.homeWasVisible=false;this.homeWallets.clear();this.clearHomeQuota();
    for(const cell of document.getElementById('client-overview').querySelectorAll('[data-client-account]'))this.clearHomeSummary(cell);
  }
  resetHomeWallets(){
    this.homeWallets.clear();this.clearHomeQuota();this.homeScopePending=true;
    for(const cell of document.getElementById('client-overview').querySelectorAll('[data-client-account]')){
      this.clearHomeSummary(cell);delete cell.dataset.clientAccount;
    }
  }
  homeSlot(id){
    return document.getElementById('client-overview').querySelector('[data-client-account="'+id+'"]');
  }
  resumeHomeWallets(){
    this.updateHomeVisibility(this.homeVisible());
    if(!this.homeWasVisible)return;
    const slots=document.getElementById('client-overview').querySelectorAll('[data-client-account]');
    const ids=new Set([...slots].map(cell=>cell.dataset.clientAccount).filter(id=>id!=='codex'));
    for(const id of this.homeWallets.keys())if(!ids.has(id))this.homeWallets.delete(id);
    for(const id of ids){
      let state=this.homeWallets.get(id);
      if(!state||state.scope!==this.summaryScope()){state={id,scope:this.summaryScope(),nextRead:0};this.homeWallets.set(id,state);}
      if(!state.loading&&Date.now()>=state.nextRead)void this.readHomeWallet(state);
    }
  }
  walletIdentityObserver(id){
    // Detail mutations may finish after Back. Only invalidate this entry; never publish detail data here.
    let previous;
    return value=>{
      const next=clientWalletIdentity(value),changed=previous!==undefined&&next!==previous;previous=next;
      const state=this.homeWallets.get(id);
      if(changed&&state&&(!state.value||clientWalletIdentity(state.value)!==next)){
        this.homeWallets.delete(id);this.resumeHomeWallets();
      }
    };
  }
  async readHomeWallet(state,accountId){
    const current=()=>this.homeWallets.get(state.id)===state&&state.scope===this.summaryScope()&&this.homeVisible()&&!!this.homeSlot(state.id);
    if(!current()||state.loading)return;
    const scope=state.id==='deepseek'?{}:{entry:state.id};
    const request=(operation,fields)=>this.api.desktopSessions({action:'accounts',provider:'deepseek',...scope,operation,...fields});
    let single=accountId,nextRead=Date.now()+300000;
    state.loading=true;state.error=false;this.renderHomeWallet(state);
    try{
      // The list carries this entry's current IDs and any fingerprint-matched cached wallets.
      // A partial read never touches the legacy account panel's all-accounts freshness clock.
      for(let attempt=0;attempt<2;attempt++){
        if(!single){
          const listed=await request('list').catch(error=>{if(current())state.value=null;throw error;});
          if(!current())return;state.value=listed;
        }
        const value=state.value,active=new Set(value.activeIds||[value.activeId]);
        let switched=false;
        for(const row of value.accounts){
          if(!current())return;
          if(!active.has(row.id)||!this.canReadHomeWallet(value,row)||(single&&row.id!==single))continue;
          const usage=row.usage||row.quota,expires=(usage?.checkedAt||0)*1000+(usage?.status==='error'?60000:300000);
          if(!single&&Date.now()<expires){nextRead=Math.min(nextRead,expires);continue;}
          if(!single)this.renderHomeWallet(state);
          try{
            const result=await request('details',{id:row.id,refresh:!!single});if(!current())return;
            if(clientWalletIdentity(result)!==clientWalletIdentity(value)){switched=true;state.value=null;break;}
            state.value=result;
          }catch(error){if(!current())return;state.error=true;if(single)throw error;}
        }
        if(!switched)break;
        // The same public ID (e.g. current-official) can belong to a different login.
        // Follow one change using an unforced read; don't chase a moving target indefinitely.
        single=null;state.error=attempt===1;this.renderHomeWallet(state);
      }
    }catch(error){if(current()){state.error=true;if(accountId)this.feedback(error.message,true);}}
    finally{if(current()){state.loading=false;state.nextRead=state.error?Date.now()+60000:nextRead;this.renderHomeWallet(state);}}
  }
  canReadHomeWallet(value,row){
    return value.capabilities?.quota!==false&&row.canReadQuota!==false&&(row.kind!=='api'||!!(row.usage||row.quota)?.balance);
  }
  clearHomeSummary(cell){
    this.homeSummaryViews?.delete(cell);
    if(cell.children.length)cell.replaceChildren();
    if(!cell.hidden)cell.hidden=true;
  }
  reuseHomeSummary(cell,binding,data,disabled){
    // Renderer-only view identity, never reused as account data or as an authorization check.
    const views=this.homeSummaryViews??=new WeakMap(),key=JSON.stringify([BridgeI18n.language(),data]),previous=views.get(cell);
    if(previous?.binding!==binding||previous.key!==key){views.set(cell,{binding,key,disabled});return false;}
    // A busy transition alone should not recreate the balance or progress bars.
    if(previous.disabled!==disabled){
      for(const button of cell.querySelectorAll('button'))button.disabled=disabled;
      previous.disabled=disabled;
    }
    return true;
  }
  renderHomeWallet(state){
    const cell=this.homeSlot(state.id);if(!cell)return;
    const value=state.value,t=BridgeI18n.t,activeIds=new Set(value?.activeIds||[value?.activeId]),showRetry=!value?.accounts&&state.error;
    const walletsByAccount=(value?.accounts||[]).filter(row=>activeIds.has(row.id)).map(row=>{
      const wallets=((row.usage||row.quota)?.balance?.wallets||[]).filter(wallet=>wallet.remaining!=null)
        .map(({currency,remaining})=>({currency,remaining:QuotaDisplay.walletAmount(remaining)}));
      return {id:row.id,wallets,canRefresh:this.canReadHomeWallet(value,row)};
    }).filter(row=>row.wallets.length||row.canRefresh);
    if(this.reuseHomeSummary(cell,state,[!!showRetry,walletsByAccount],!!state.loading))return;
    cell.replaceChildren();
    if(showRetry){
      const retry=document.createElement('button');retry.type='button';retry.className='client-usage-retry btn is-pill is-soft';
      retry.textContent=t('查看剩余额度');retry.onclick=()=>this.readHomeWallet(state);cell.append(retry);
    }
    for(const {id,wallets,canRefresh} of walletsByAccount){
      const summary=document.createElement(canRefresh?'button':'span');
      summary.className=wallets.length?'client-balance'+(canRefresh?' client-usage-summary':''):'client-usage-retry btn is-pill is-soft';
      for(const wallet of wallets){
        const amount=document.createElement('span');amount.className='is-balance';amount.textContent=[wallet.currency,wallet.remaining].filter(value=>value!=null&&value!=='').join(' ');summary.append(amount);
      }
      if(canRefresh){
        summary.type='button';summary.title=t('查看剩余额度');summary.disabled=!!state.loading;
        if(wallets.length)summary.setAttribute('aria-label',clientAccessibleList([t('账户余额'),...wallets.map(wallet=>wallet.currency+' '+wallet.remaining),summary.title]));
        else summary.textContent=summary.title;
        summary.onclick=()=>this.readHomeWallet(state,id);
      }
      cell.append(summary);
    }
    cell.hidden=!cell.children.length;
  }
  clearHomeQuota(){
    clearTimeout(this.homeQuota?.timer);this.homeQuota=null;
  }
  resumeHomeQuota(){
    const cell=this.homeSlot('codex'),scope=this.summaryScope();
    if(!cell||!this.summaryRunning()||!this.api.accounts){this.clearHomeQuota();return;}
    if(this.homeQuota?.cell===cell&&this.homeQuota.scope===scope)return;
    this.clearHomeQuota();
    this.homeQuota={cell,scope};
    void this.readHomeQuota(this.homeQuota);
  }
  async readHomeQuota(state,{force=false,rechecking=false}={}){
    const live=()=>this.homeQuota===state&&state.scope===this.summaryScope()&&this.homeVisible()&&this.summaryRunning()&&this.homeSlot('codex')===state.cell;
    const mode=force?'manual':'passive';
    if(!live()||state[mode])return;
    const token=state[mode]={},current=()=>live()&&state[mode]===token;
    const accept=value=>{
      if(!current())return false;
      const row=clientQuotaOwner(value);
      // A passive read can displace a manual refresh only when it found another login.
      if(!force&&state.manual&&clientQuotaKey(row)===clientQuotaKey(state.row))return false;
      if(force)state.passive=null;else state.manual=null;
      state.row=row;return true;
    };
    clearTimeout(state.timer);state.timer=null;state.failed=false;this.renderHomeQuota(state);
    try{
      let value;
      if(!force){
        value=await this.api.accounts({entry:'desktop',action:'list',resetForecast:false});
        if(!accept(value))return;
      }
      const row=state.row,usage=row?.details?.usage;
      if(force||row?.kind==='chatgpt'&&clientQuotaSettled(value)&&usage?.status!=='loading'&&Date.now()/1000-(usage?.checkedAt||0)>=300){
        if(!force)this.renderHomeQuota(state);
        value=await this.api.accounts({action:'details',id:row.id,section:'usage',...(force?{refresh:true}:{entry:'desktop'})});
        if(!accept(value))return;
        const changed=clientQuotaKey(state.row)!==clientQuotaKey(row);
        if(changed)state.row=null;
        if(changed||force&&state.row.details?.usage?.status==='loading'){
          // Reconfirm the login once without replaying a forced request.
          if(rechecking){state.failed=true;return;}
          state[mode]=null;
          return this.readHomeQuota(state,{rechecking:true});
        }
      }
      if(value.current?.status==='checking'||!clientQuotaSettled(value)&&value.switch?.phase!=='interrupted'
        ||state.row?.kind==='chatgpt'&&state.row.details?.usage?.status==='loading'){
        state.timer=setTimeout(()=>this.readHomeQuota(state),2000);
      }
    }catch(error){
      if(!current()||!force&&state.manual)return;
      if(force){state.passive=null;this.feedback(error.message,true);}
      state.failed=true;state.row=null;
    }finally{
      if(current()){state[mode]=null;this.renderHomeQuota(state);}
    }
  }
  renderHomeQuota(state){
    const {cell,row,failed:retry}=state;
    if(row?.kind!=='chatgpt'&&!retry){this.clearHomeSummary(cell);return;}
    const usage=row?.details?.usage,t=BridgeI18n.t,failed=usage?.status==='error';
    // A failed lookup can retain the previous limits. Show the retry reason instead of stale percentages.
    const windows=QuotaDisplay.windows(QuotaDisplay.accountWindows({visible:!failed,limits:usage?.limits}));
    const metrics=[[300,'hour',5],[10080,'day',7]].flatMap(([duration,unit,amount])=>{
      const window=windows.find(window=>window.duration===duration&&window.percent!==null);
      return window?[[unit,amount,window.percent]]:[];
    });
    const disabled=!!state.manual||usage?.status==='loading';
    let fallback='';
    if(retry||failed)fallback=t(usage?.error||'额度暂不可用');
    else if(!metrics.length)fallback=t(!usage||usage.status==='loading'?'正在读取额度…':usage.error||'暂未提供额度信息');
    if(this.reuseHomeSummary(cell,state,[clientQuotaKey(row),metrics,fallback],disabled))return;
    cell.replaceChildren();
    const summary=document.createElement('button'),description=[t('查看剩余额度')];
    summary.type='button';summary.disabled=disabled;
    summary.onclick=()=>{
      if(!summary.disabled&&cell.querySelector('button')===summary)return this.readHomeQuota(state,{force:!retry});
    };
    for(const [unit,amount,value] of metrics){
      const label=new Intl.NumberFormat(BridgeI18n.locale(),{style:'unit',unit,unitDisplay:'short'}).format(amount);
      const metric=document.createElement('span'),legend=document.createElement('span'),time=document.createElement('span'),percent=document.createElement('strong'),bar=document.createElement('progress');
      metric.className='row-quota-metric';legend.className='row-quota-label';time.textContent=label;percent.textContent=value+'%';legend.append(time,percent);
      bar.className='ui-progress'+(value<=15?' is-low':value<=35?' is-warn':'');bar.max=100;bar.value=value;bar.setAttribute('aria-label',label);
      metric.append(legend,bar);summary.append(metric);description.push(label+' '+percent.textContent);
    }
    if(summary.children.length){
      summary.className='row-quota-pill tabular client-usage-summary';summary.title=t('查看剩余额度');
      summary.setAttribute('aria-label',clientAccessibleList(description));
    }else{
      summary.className='client-usage-retry btn is-pill is-soft';
      summary.textContent=fallback;
      summary.title=t('查看剩余额度');summary.setAttribute('aria-label',clientAccessibleList([summary.textContent,summary.title]));
    }
    cell.append(summary);cell.hidden=false;
  }
  async recoverDeepseek(restart){
    if(this.busy||this.scanning||this.choosingClient||this.hasUncertain())return;this.busy=true;this.clientsRevision++;this.statusRevision++;this.renderClients();this.renderScan();let attempted=false;
    try{
      const preview=await ClientLifecycle.request(()=>this.api.desktopSessions({action:'deepseek-recovery-preview',restart}),{timeout:this.statusTimeout??10000,uncertain:false,message:'客户端状态读取超时，请重试。'});
      if(preview.busy)throw Error(preview.message||'DSH 仍有任务运行或等待确认，请先在桌面结束任务');
      if(!preview.canRecover)throw Error(preview.message||'当前 DSH 进程无法安全恢复，请在桌面检查后重新扫描');
      const t=BridgeI18n.t,prompt=preview.configurationRepair?[t(preview.sourceRepair?'将备份并更新原目录中的接入脚本，保留原凭据和绑定，然后重新打开 DSH。':'旧接入目录已不存在。将备份完整配置，仅替换失效的网关接入项，然后重新打开 DSH。'),preview.oldDirectory+' → '+preview.newDirectory].join('\n\n'):[t(restart?'将完整退出 DSH 的桌面和后台进程，更新接入后重新打开。':'将完整退出 DSH 的桌面和后台进程。'),t('桌面进程：')+(preview.guiCount||0)+' · '+t('后台进程：')+(preview.backgroundCount||0),preview.requiresUnknownConfirmation?t('部分后台进程无法核验任务状态。确认继续表示你已检查并结束任务、保存工作。'):t('请确认已保存工作。')].join('\n\n');
      if(!window.confirm(prompt))return;
      attempted=true;this.operationFailures??=new Map();this.operationFailures.delete('deepseek');
      const value=await ClientLifecycle.request(()=>this.api.desktopSessions({action:'deepseek-recovery-confirm',token:preview.token,confirmed:true,...(preview.configurationRepair?{confirmConfigurationRepair:true}:{}),...(preview.requiresUnknownConfirmation?{acknowledgeUnknown:true}:{})}),{timeout:this.lifecycleTimeout??45000});
      if(value.clients){this.clients=value.clients;this.gatewayRunning=value.gatewayRunning??this.gatewayRunning;}this.feedback(restart?(value.clients?.find(row=>row.id==='deepseek')?.connected?'DSH 已重新接入':'正在等待 Harness 连接'):'DSH 已完整退出');
    }catch(error){if(attempted)this.operationFailures.set('deepseek',{...ClientLifecycle.failure('recover',error,'desktop'),recoveryRestart:restart});this.feedback(error.message,true);}
    finally{this.busy=false;this.renderClients();this.renderScan();await this.refreshClients(true);await this.refresh();}
  }
  async quitClaude(){
    if(this.busy||this.scanning)return;this.busy=true;this.clientsRevision++;this.statusRevision++;this.renderClients();this.renderScan();
    try{
      const preview=await this.api.desktopSessions({action:'claude-quit-preview'}),t=BridgeI18n.t;
      if(!preview.canQuit)throw Error(t(preview.busy?'有任务运行或等待确认，请先结束任务再关闭或重启客户端':'Claude 进程无法确认，请在电脑端检查后重试'));
      const prompt=t(preview.requiresUnknownConfirmation?'无法核验 Claude 的任务状态，退出可能中断正在执行的任务。请确认已检查 Claude 并保存工作。':'退出 Claude 会关闭桌面应用。请确认已保存工作。')+'\n\n'+t('重新启动 Claude Desktop 后，初始化连接需要电脑处于解锁状态。是否确认退出？');
      if(!window.confirm(prompt))return;
      const value=await this.api.desktopSessions({action:'claude-quit-confirm',token:preview.token,confirmed:true,...(preview.requiresUnknownConfirmation?{acknowledgeUnknown:true}:{})});
      if(value.clients){this.clients=value.clients;this.gatewayRunning=value.gatewayRunning??this.gatewayRunning;}this.feedback('Claude 已退出');
    }catch(error){this.feedback(error.message,true);}
    finally{this.busy=false;this.renderClients();this.renderScan();await this.refreshClients(true);await this.refresh();}
  }
  async action(action){
    if(this.busy||this.scanning||this.choosingClient||this.hasUncertain())return;
    if(['export-deepseek-plugin','scan-deepseek-plugins','bind-deepseek-plugin','unbind-deepseek-plugin'].includes(action))return this.manualDeepseek(action);
    if(action==='setup-claude')return this.showClaudeSetup();
    if(action==='restart-deepseek'&&!window.confirm(BridgeI18n.t('重启 Harness 会断开当前会话。请先在 Harness 中结束所有任务并保存工作，再确认重启并接入。')))return;
    if(action==='restart-claude'&&!window.confirm(BridgeI18n.t('重启 Claude 会断开当前会话。请先结束任务并保存工作，再确认重启并接入。')))return;
    if(['connect-claude','restart-claude'].includes(action)){
      const client=this.clients?.find(row=>row.id==='claude');if(!client||(client.nativeEnabled??client.enabled)===false)return;
      this.choosingClient='claude';this.clientsRevision++;this.statusRevision++;this.renderClients();this.renderScan();let confirmed=false;
      try{confirmed=await ClientLifecycle.chooseInitialize(client);}finally{this.choosingClient=null;this.renderClients();this.renderScan();}
      if(!confirmed)return;
    }
    const provider=action.endsWith('-claude')?'claude':action.endsWith('-deepseek')?'deepseek':null,operation=['connect-claude','restart-claude'].includes(action)?'initialize':action==='connect-deepseek'?'enable':action;this.operationFailures??=new Map();if(provider)this.operationFailures.delete(provider);
    this.busy=true;this.clientsRevision++;this.statusRevision++;const buttons=this.root.querySelectorAll('button');buttons.forEach(button=>button.disabled=true);this.renderClients();this.renderScan();let rescan=false;
    try{
      const home=['install-deepseek','remove-deepseek'].includes(action)?this.deepseekHome.value.trim():null;
      const value=await ClientLifecycle.request(()=>this.api.desktopSessions({action,...(home!==null?{home}:{})}),{timeout:this.lifecycleTimeout??45000});
      if(home!==null&&home===this.deepseekHome.value.trim())this.deepseekHomeEdited=false;
      if(value.clients){this.clients=value.clients;this.gatewayRunning=value.gatewayRunning??this.gatewayRunning;this.renderClients();}
      if(['connect-deepseek','restart-deepseek'].includes(action))this.feedback('正在等待 Harness 连接');
      rescan=action==='connect-deepseek'||action==='install-deepseek';
      await this.refreshClients(true);await this.refresh();
    }catch(error){if(provider)this.operationFailures.set(provider,{...ClientLifecycle.failure(operation,error,'desktop'),desktopAction:action});this.feedback(error.message,true);}
    finally{this.busy=false;buttons.forEach(button=>button.disabled=false);this.renderClients();this.renderScan();if(provider&&this.operationFailures.has(provider))await this.refreshClients(true);}
    if(rescan)await this.scan();
  }
  renderPluginCandidates(candidates){
    const root=this.root.querySelector('[data-deepseek-candidates]');root.replaceChildren();
    if(!candidates.length){root.textContent=BridgeI18n.t('未发现接入插件，请先在此 Harness 核心中安装并加载插件。');return;}
    for(const item of candidates){
      const row=document.createElement('p'),button=document.createElement('button'),path=document.createElement('small');
      button.type='button';button.textContent=BridgeI18n.t('绑定档案：')+item.profile;
      button.onclick=()=>{if(!this.busy&&!this.scanning&&!this.hasUncertain())this.manualDeepseek('bind-deepseek-plugin',item.file);};
      path.textContent=item.file;row.append(button,path);root.append(row);
    }
  }
  async manualDeepseek(action,file){
    const exportOnly=action==='export-deepseek-plugin';
    if(!exportOnly){this.clientsRevision++;this.statusRevision++;}
    this.busy=true;this.renderClients();this.renderScan();
    const local=this.api.desktopServiceMode==='cli-only';
    let bindingChanged=false;
    try{
      const payload={action};
      if(action==='scan-deepseek-plugins'){
        payload.home=await this.api.choose(local?'dsh-scan':'folder');if(!payload.home)return;
      }else if(action==='export-deepseek-plugin'){
        payload.destination=await this.api.choose(local?'dsh-export':'folder');if(!payload.destination)return;
      }else if(action==='bind-deepseek-plugin'){
        payload.file=file||await this.api.choose(local?'dsh-binding':'file');if(!payload.file)return;
        const preview=await this.api.desktopSessions({action:'preview-deepseek-plugin',file:payload.file});
        if(!window.confirm(BridgeI18n.t('连接这个 Harness 档案？')+'\n'+preview.profile+'\n'+preview.home+'\n'+BridgeI18n.t('插件版本：')+(preview.plugin?.version||BridgeI18n.t('旧版'))+'\n'+BridgeI18n.t('仅绑定当前网关，不退出或修改原客户端。')))return;
        payload.instanceId=preview.instanceId;
        if(local)payload.ticket=preview.ticket;
      }else if(local&&action==='unbind-deepseek-plugin'){
        payload.revision=this.connectionValue?.deepseekBinding?.revision;
        if(!payload.revision)return;
      }
      const value=await this.api.desktopSessions(payload);
      if(action==='scan-deepseek-plugins'){this.renderPluginCandidates(value.candidates||[]);return;}
      if(local&&typeof value.bound==='boolean'){
        bindingChanged=true;
        this.root.querySelector('[data-deepseek-candidates]').replaceChildren();
        // Dispose pending reads and drafts before looking up the new account owner.
        const previous=this.accountPanels.deepseek;
        if(previous){
          previous.dispose();
          previous.root.remove();
          delete this.accountPanels.deepseek;
        }
        this.feedback(BridgeI18n.t(value.bound?'已绑定 Harness 档案':'已解除手动绑定'));
        return;
      }
      this.feedback(value.path?BridgeI18n.t('插件包已保存：')+value.path+(value.tarPath?' · '+value.tarPath:''):BridgeI18n.t(value.bound?'已绑定，请开启 DSH 接入':'已解除手动绑定'));
    }catch(error){this.feedback(error.message,true);}
    finally{
      this.busy=false;
      if(!exportOnly){await this.refreshClients(true);await this.refresh();}
      if(bindingChanged)this.ensureAccountPanel('deepseek')?.resume();
      this.renderClients();this.renderScan();
    }
  }
}

if(typeof module!=='undefined')module.exports={DesktopConnectionsPanel};
