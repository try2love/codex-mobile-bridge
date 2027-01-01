'use strict';

// The Windows host owns program selection separately from account credentials.
// Only the default Codex program pane requests paths. Keep the original pin
// until the user saves, so a concurrent change cannot overwrite another edit.
class CodexDesktopProgram {
  constructor(panel,connections){
    this.panel=panel;
    this.connections=connections;
    this.input=panel.executable.input;
    this.input.oninput=()=>this.update();
    panel.scanDesktop.onclick=()=>this.change(true);
    panel.saveDesktop.onclick=()=>this.change(false);
    this.reset();
  }
  reset(){
    this.visit=null;
    this.input.value='';
    this.update();
  }
  update(){
    const {value,busy,scanDesktop,saveDesktop}=this.panel;
    const ready=this.visit?.ready&&this.connections.activeClientId==='codex'&&
      !busy&&value?.scope!=='profile'&&clientQuotaSettled(value||{});
    this.input.disabled=scanDesktop.disabled=!ready;
    saveDesktop.disabled=!ready||!this.input.value.trim()||this.input.value.trim()===this.visit.previous;
  }
  async load(){
    if(this.visit||this.connections.applicationsButton?.hidden!==false)return;
    const visit=this.visit={ready:false};
    this.update();
    try{
      const {applications}=await this.connections.api.desktopSessions({action:'client-profiles',operation:'applications'});
      if(visit!==this.visit)return;
      const row=applications.find(item=>item.family==='codex'&&item.surface==='');
      if(typeof row?.application!=='string')throw Error('程序路径设置无效');
      visit.previous=row.application;
      this.input.value=row.application||row.detected||'';
      visit.ready=true;
      if(row.missing)this.connections.feedback(BridgeI18n.t('原路径已不可用，请重新选择或恢复自动识别。'),true);
    }catch(error){
      if(visit===this.visit){this.reset();this.connections.feedback(BridgeI18n.t(error.message),true);}
    }finally{if(visit===this.visit)this.update();}
  }
  async change(scan){
    const visit=this.visit;
    if(!visit?.ready||(scan?this.panel.scanDesktop:this.panel.saveDesktop).disabled)return;
    visit.ready=false;
    this.update();
    const request=scan?{operation:'scan-codex'}:
      {operation:'set-application',family:'codex',surface:'',application:this.input.value.trim()};
    try{
      await this.connections.api.desktopSessions({action:'client-profiles',previous:visit.previous,...request});
    }catch(error){
      if(visit===this.visit){visit.ready=true;this.update();this.connections.feedback(BridgeI18n.t(error.message),true);}
      return;
    }
    if(visit===this.visit){
      this.connections.feedback(BridgeI18n.t('配置已保存'));
      this.reset();
      await this.load();
    }
    await this.connections.refreshClients(true);
  }
}

// A tab changes presentation only. The account panels own drafts, capability
// checks and commands, including the confirmation before switching a provider.
class ClientSettings {
  constructor(header) {
    this.header=header;
    header.innerHTML=`
      <div class="client-identity">
        <h2><img alt=""><span></span></h2>
        <span class="client-access-state"></span>
        <p></p>
      </div>
      <div class="client-settings-bar">
        <div class="ui-segment" role="group" data-i18n-aria-label="客户端设置"></div>
        <div class="ui-small-title-actions">
          <button type="button" class="btn is-pill is-surface" data-client-refresh data-i18n="刷新"></button>
          <button type="button" class="btn is-pill is-soft" data-client-add>
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
            <span data-i18n="添加接入"></span>
          </button>
        </div>
      </div>
      <button type="button" data-client-alert hidden></button>`;
    this.tabs=header.querySelector('.ui-segment');
    this.refresh=header.querySelector('[data-client-refresh]');
    this.add=header.querySelector('[data-client-add]');
    this.alert=header.querySelector('[data-client-alert]');
    this.tabs.onkeydown=event=>{
      const buttons=[...this.tabs.children],i=buttons.indexOf(event.target),n=buttons.length;
      const next={ArrowLeft:(i+n-1)%n,ArrowRight:(i+1)%n,Home:0,End:n-1}[event.key];
      if(i<0||next===undefined||event.altKey||event.ctrlKey||event.metaKey)return;
      event.preventDefault();buttons[next].click();buttons[next].focus();
    };
    this.refresh.onclick=()=>this.refreshTarget?.click();
    this.add.onclick=()=>this.openEditor();
    this.alert.onclick=()=>this.show(this.alert.dataset.target,true);
    // Only the live detail is observed. A panel can finish a read or enter
    // read-only mode independently of a new client inventory snapshot.
    this.observer=new MutationObserver(()=>this.syncActions());
    for(const section of document.querySelectorAll('#desktop-connections .client-auto-setup>.actions')){
      this.mountConnectionAction(section);
    }
    this.select(null);
    BridgeI18n.apply(header);
  }
  select(id) {
    this.observer.disconnect();
    this.codex?.desktopProgram?.reset();
    if(this.id!==id)this.resetEditors();
    this.id=id;this.client=null;this.current='';this.wsl=null;this.sections=[];
    this.refreshTarget=null;this.tabs.replaceChildren();this.header.hidden=!id;
    this.alert.hidden=this.refresh.hidden=this.add.hidden=true;
    this.header.querySelector('.client-identity').hidden=true;
  }
  resetEditors(){
    for(const section of this.sections||[]){
      for(const editor of section.querySelectorAll('[data-client-editor]'))editor.enrollment?.reset();
    }
  }
  mountCodex(panel,continuation,connections) {
    if(!panel)return;
    this.codex=panel;
    if(connections?.api.desktopServiceMode==='cli-only'&&connections.api.platform==='win32'){
      panel.desktopProgram=new CodexDesktopProgram(panel,connections);
    }
    const pane=(key,...nodes)=>{for(const node of nodes)node.dataset.clientPane=key;};
    const {root,tools,reminders,updates,desktopSettings,desktopRuntime,recover,sshHosts,globalReset}=panel;
    this.mountAccounts(panel);
    // Keep the status, blockers and errors common to all four operations.
    pane('accounts',root.querySelector('.accounts-toolbar'),panel.switchHint,panel.managementNotice,
      panel.managementMode.parentElement,panel.current,panel.currentReset,panel.rows,panel.management,panel.renameForm);
    const connection=document.createElement('section');
    connection.append(desktopRuntime);
    this.mountConnectionAction(connection);
    panel.status.after(recover);
    connection.append(sshHosts);
    const quota=document.createElement('section');
    const heading=document.createElement('h3');heading.dataset.i18n='账号提醒';heading.textContent=BridgeI18n.t('账号提醒');
    quota.append(globalReset,heading,reminders,continuation);
    const program=document.createElement('section');
    panel.desktopUpdateReminder=document.createElement('div');
    desktopSettings.open=true;desktopSettings.querySelector('summary').hidden=true;
    program.append(updates,panel.desktopUpdateReminder,desktopSettings);
    tools.remove();
    pane('connection',connection);pane('quota',quota);pane('program',program);
    root.append(connection,quota,program);
  }
  mountAccounts(panel) {
    ClientEnrollment.mount(panel);
    panel.refreshButton.dataset.clientRefreshSource='';
  }
  mountClaudeCli(panel) {
    if(!panel)return;
    panel.root.querySelector(':scope > button').dataset.clientRefreshSource='';
    const editor=document.createElement('details');
    editor.dataset.clientEditor='';
    const summary=document.createElement('summary');summary.dataset.i18n='添加 API 接入';
    summary.textContent=BridgeI18n.t(summary.dataset.i18n);
    panel.form.before(editor);editor.append(summary,panel.form);
    panel.editorDetails=editor;
    ClientEnrollment.mount(panel);
  }
  mountConnectionAction(root) {
    const button=document.createElement('button');
    button.type='button';button.dataset.clientInitialize='';button.hidden=true;
    root.append(button);
  }
  setEnvironment(provider,panel) {
    if(provider!==this.id)return;
    if(provider==='codex'&&panel!==this.wsl)this.codex?.desktopProgram?.reset();
    if(panel!==this.wsl)this.resetEditors();
    this.wsl=panel;this.current='';
  }
  update(client,entry,access,state,actions) {
    Object.assign(this,{client,entry,access,state,actions});
    this.render();
  }
  groups() {
    const c=this.client,accounts=['accounts','账号与 API'],connection=['connection','连接'],quota=['quota','额度与提醒'];
    if(this.isWsl)return [accounts,['environment','运行环境']];
    if(c.kind==='codex-local')return [accounts,quota];
    if(c.kind==='desktop-profile')return [['accounts',c.family==='claude'?'桌面账号':'账号与 API']];
    switch(c.id){
      case 'codex':{
        const data=this.codex?.value;
        const needsConnection=!this.cliOnly||data?.sshHosts?.length;
        return [accounts,...(needsConnection?[connection]:[]),quota,['program','程序与路径']];
      }
      case 'claude':return this.cliOnly?[['cli','CLI 账号']]:[['accounts','桌面账号'],['cli','CLI 账号'],['connection','桌面连接']];
      case 'deepseek':return [accounts,['connection','连接与插件'],['manual','手动绑定'],['web','官方 Web']];
      case 'zcode':return [['connection','连接方式'],...(c.capabilities?.accounts?[accounts]:[])];
      case 'antigravity':return [
        ...(c.capabilities?.accounts?[['accounts','账号与额度']]:[]),
        ...(c.capabilities?.management?[['sessions','会话设置']]:[]),
      ];
      default:return [accounts];
    }
  }
  render() {
    const {client:c,entry,header,access,state}=this,t=BridgeI18n.t;
    this.isWsl=!!this.wsl||['wsl-cli','wsl-claude-cli'].includes(c.kind);
    this.cliOnly=c.installed===false&&(c.id==='claude'?c.localCliAvailable===true:c.id==='codex'&&c.cliAvailable===true);
    const config=c.kind==='codex-local'?'codex':c.id;
    this.sections=[...document.querySelectorAll('[data-client-config]')].filter(n=>n.dataset.clientConfig===config);
    const logo=header.querySelector('img'),src='../web/client-icons/'+(c.icon||c.family||c.id)+'.png';
    if(logo.getAttribute('src')!==src)logo.src=src;
    header.querySelector('.client-identity').hidden=false;
    header.querySelector('h2 span').textContent=entry.name;
    const badge=header.querySelector('.client-access-state');
    badge.hidden=entry.enabled===undefined||!!this.wsl&&entry===c;
    badge.textContent=t('手机接入')+' · '+t(entry.enabled?'已启用':'未启用')+(entry.enabled?'  /  '+t(state.label):'');
    badge.classList.toggle('is-ready',!!entry.enabled&&state.ready);
    const routes=this.wsl&&entry===c?['WSL',c.id==='codex'?'Codex CLI':'Claude Code']:[access.scope,...access.routes];
    if(!this.isWsl&&c.id==='codex'&&c.enabled!==undefined)routes.push('VS Code');
    const caption=header.querySelector('p');
    caption.textContent=routes.join(' · ');
    caption.title=!this.isWsl&&c.id==='codex'?t('使用同一配置目录的 VS Code 会话共用此开关。'):'';
    const groups=this.groups();
    this.tabs.hidden=groups.length<2;
    // Reuse the same nodes across inventory updates, including pointer down/up.
    if([...this.tabs.children].map(b=>b.dataset.clientTab).join()!==groups.map(([id])=>id).join()){
      this.tabs.replaceChildren(...groups.map(([id])=>{
        const b=document.createElement('button');b.type='button';b.dataset.clientTab=id;b.onclick=()=>this.show(id);return b;
      }));
    }
    groups.forEach(([id,label],index)=>{
      const b=this.tabs.children[index];
      const title=label==='连接'&&BridgeI18n.language()==='en'?t('连接状态'):t(label);
      if(title!==b.textContent)b.textContent=title;
    });
    this.observer.disconnect();
    for(const section of this.sections)this.observer.observe(section,{subtree:true,childList:true,attributes:true,attributeFilter:['hidden','disabled','open']});
    this.show(groups.some(([id])=>id===this.current)?this.current:groups[0]?.[0]||'accounts');
  }
  show(key,focus=false) {
    if(!key||!this.client)return;
    const target=[...this.tabs.children].find(b=>b.dataset.clientTab===key);
    if(!target&&this.tabs.childElementCount)return;
    this.current=key;
    if(key==='program'&&this.id==='codex'&&!this.isWsl)void this.codex?.desktopProgram?.load();
    for(const b of this.tabs.children)b.setAttribute('aria-pressed',String(b===target));
    for(const section of this.sections){
      section.dataset.clientView=key;
      section.classList.toggle('codex-cli-only',this.id==='codex'&&this.cliOnly&&!this.isWsl);
      const panes=[...section.querySelectorAll('[data-client-pane]')];
      if(section.dataset.clientPane)panes.push(section);
      for(const node of panes)node.classList.toggle('client-pane-hidden',node.dataset.clientPane!==key);
      const initialize=section.querySelector('[data-client-initialize]');
      if(initialize){
        const action=this.actions.find(a=>['initialize','connect-claude','cancel-claude','restart-claude','connect-deepseek','restart-deepseek','reconnect'].includes(a.id));
        initialize.hidden=!action||this.isWsl||this.cliOnly||!this.client.enabled;
        if(action){
          if(initialize.textContent!==action.text)initialize.textContent=action.text;
          initialize.disabled=action.disabled;initialize.onclick=action.run;
        }
      }
    }
    this.syncActions();
    if(focus&&target)target.focus();
  }
  find(selector) {
    for(const section of this.sections){
      if(section.classList.contains('client-pane-hidden'))continue;
      for(const el of section.querySelectorAll(selector)){
        if(!el.closest('[hidden],.client-pane-hidden,.client-config-hidden'))return el;
      }
    }
    return null;
  }
  syncActions() {
    if(!this.client)return;
    const {current:key,client:c,header}=this;
    const wsl=this.isWsl?this.find('.wsl-accounts-panel'):null;
    if(wsl?.accountPanel)ClientEnrollment.mountWsl(wsl.accountPanel);
    for(const section of this.sections){
      for(const details of section.querySelectorAll('[data-client-editor]'))details.enrollment?.sync?.();
    }
    const refresh=wsl?wsl.querySelector('.wsl-account-heading button'):c.id==='codex'||c.kind==='codex-local'?this.codex?.refreshButton:this.find(
      '[data-client-refresh-source], [data-antigravity-management] .accounts-toolbar button, [data-zcode-official] .account-heading button, [data-harness-action="status"]'
    );
    this.refreshTarget=refresh;
    this.refresh.hidden=!refresh;
    this.refresh.disabled=!!refresh?.disabled;
    const editor=this.editor=this.find('[data-client-editor]');
    const source=editor?.querySelector('summary');
    this.add.hidden=!editor||!['accounts','cli'].includes(key)||!!editor.open;
    this.add.disabled=!!source?.disabled||!!refresh?.disabled;
    header.querySelector('.ui-small-title-actions').hidden=this.add.hidden&&this.refresh.hidden;
    const codex=c.id==='codex'&&!this.isWsl&&!this.cliOnly?this.codex:null;
    const registration=codex&&!codex.desktopRuntime.hidden&&codex.runtimeRegistration;
    const needsEnvironment=!!wsl?.querySelector('.wsl-account-attention');
    const text=needsEnvironment?BridgeI18n.t('查看运行环境')
      :registration&&!registration.hidden&&registration.classList.contains('error')?registration.textContent
      :!this.isWsl&&c.enabled&&(this.state.error||this.state.action)?BridgeI18n.t(this.state.reason||this.state.label):'';
    const target=needsEnvironment?'environment':'connection';
    this.alert.hidden=!text||target===key||!this.tabs.querySelector('[data-client-tab="'+target+'"]');
    this.alert.dataset.target=target;
    const label=text+(text&&!needsEnvironment?' · '+BridgeI18n.t('查看连接'):'');
    if(this.alert.textContent!==label)this.alert.textContent=label;
  }
  openEditor() {
    const editor=this.editor;
    if(!editor||this.add.disabled||this.add.hidden)return;
    if(!editor.open)editor.querySelector('summary').click();
    if(editor.open){
      editor.enrollment?.sync?.();
      [...editor.querySelectorAll('input:not(:disabled)')].find(el=>el.getClientRects().length)?.focus({preventScroll:true});
      editor.scrollIntoView({block:'start'});
    }
  }
}
