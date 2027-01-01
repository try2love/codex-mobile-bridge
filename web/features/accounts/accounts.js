/* Shared account selector; enrollment controls exist only in the desktop host. */
function resetCardState(value, now){
  const stale=!!value.stale||value.state==='error';
  const resetToday=!!value.lastResetAt&&new Date(value.lastResetAt*1000).toDateString()===now.toDateString();
  const status=stale?'delayed':['idle','loading'].includes(value.state)?'loading':value.officialSignal?'signal':'quiet';
  return {stale,resetToday,status,showAnnouncement:!stale&&!!value.officialSignal,
    showForecast:!stale&&value.state==='ready'&&!resetToday&&!value.officialSignal};
}
function resetUpdateHeader(panel,title,reminderEnabled,disabled,toggle){
  const header=panel.node('div',undefined,'accounts-global-heading');
  const reminder=panel.button('',toggle);
  reminder.className='accounts-global-reminder';reminder.disabled=disabled;reminder.title=panel.text(reminderEnabled?'关闭重置动态提醒':'开启重置动态提醒');reminder.setAttribute('aria-label',reminder.title);reminder.setAttribute('aria-pressed',String(reminderEnabled));reminder.setAttribute('data-enabled',String(reminderEnabled));
  reminder.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path class="accounts-global-bell" d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9Z"/><path d="M10 21h4"/></svg>';
  reminder.append(panel.node('span',reminderEnabled?'提醒已开启':'提醒已关闭'));
  header.append(panel.node('h3',title),reminder);return header;
}
function resetUpdateButton(panel,refreshing,disabled,click){
  const refresh=panel.button('',click);refresh.className='accounts-global-refresh';
  refresh.title=panel.text('刷新重置动态');refresh.setAttribute('aria-label',refresh.title);
  refresh.disabled=disabled||refreshing;refresh.setAttribute('aria-busy',String(refreshing));
  refresh.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 12a8 8 0 1 1-2.34-5.66L20 8M20 3v5h-5"/></svg>';return refresh;
}
function resetUpdateFeedback(panel,value,intent){
  const refresh=value?.refresh,now=Date.now()/1000;
  let message;
  if(refresh&&(refresh.id>intent.baseline||(intent.id!==null&&refresh.id>=intent.id))&&value.state==='ready'){
    message=panel.text(refresh.changed?'已更新':'已检查，暂无新动态');
  }else if(refresh?.retryAt>now){
    message=panel.text('暂时无法更新，{minutes} 分钟后可重试').replace('{minutes}',Math.ceil((refresh.retryAt-now)/60));
  }else if(refresh?.cooldownUntil>now){
    message=panel.text('刚刚检查过，{seconds} 秒后可刷新').replace('{seconds}',Math.ceil(refresh.cooldownUntil-now));
  }else message=panel.text(refresh?'查询失败，请稍后重试':'已读取缓存');
  return message;
}
function accountShortTime(stamp,timeOnly=false){
  const date=new Date(stamp*1000),now=new Date(Date.now()),options={hour:'2-digit',minute:'2-digit'};
  if(!timeOnly||date.toDateString()!==now.toDateString())Object.assign(options,{month:'short',day:'numeric',...(date.getFullYear()!==now.getFullYear()?{year:'numeric'}:{})});
  return date.toLocaleString(BridgeI18n.locale(),options);
}
function resetPostTime(panel,stamp){
  const date=new Date(stamp*1000),today=new Date(Date.now()),yesterday=new Date(today);yesterday.setDate(today.getDate()-1);
  const prefix=date.toDateString()===today.toDateString()?panel.text('今天 '):date.toDateString()===yesterday.toDateString()?panel.text('昨天 '):'';
  return prefix+(prefix?date.toLocaleString(BridgeI18n.locale(),{hour:'2-digit',minute:'2-digit'}):accountShortTime(stamp));
}
function resetUpdateLink(panel,label,href,openLink){
  const link=panel.node('a',label);link.href=href;link.target='_blank';link.rel='noopener noreferrer';
  if(openLink)link.onclick=event=>{event.preventDefault();openLink(href);};
  return link;
}
function resetUpdateFooter(panel,value,{label,href,openLink,refreshing,disabled,refresh}){
  const footer=panel.node('div',undefined,'accounts-global-source'),actions=panel.node('div',undefined,'accounts-global-footer-actions');
  if(value.updatedAt){
    const updated=panel.node('span',panel.text('更新于 ')+accountShortTime(value.updatedAt,true));
    if(value.checkedAt)updated.title=panel.text('本次检查于 ')+accountShortTime(value.checkedAt);
    actions.append(updated);
  }
  actions.append(resetUpdateButton(panel,refreshing,disabled,refresh));
  footer.append(resetUpdateLink(panel,label,href,openLink),actions);return footer;
}
class ResetAnnouncement {
  constructor(panel,openLink){this.panel=panel;this.openLink=openLink;}
  append(root,signal,note){
    const panel=this.panel,original=signal.text||signal.summary;
    const translation=signal.text&&signal.translation?.locale==='zh'&&typeof signal.translation.text==='string'?signal.translation.text.trim():null;
    const language=BridgeI18n.language(),key=JSON.stringify([signal.at,signal.url,original,translation,language]);
    if(this.key!==key){this.key=key;this.expanded=false;this.original=language!=='zh';}
    if(!original&&!signal.url)return;
    const section=panel.node('div',undefined,'accounts-global-announcement');
    const meta=panel.node('div',undefined,'accounts-global-announcement-meta'),label=panel.node('span');
    if(original)meta.append(label);
    if(signal.at)meta.append(panel.node('span',panel.text('发布于 ')+resetPostTime(panel,signal.at)));
    if(note)meta.append(panel.node('span',note));
    if(meta.children.length)section.append(meta);
    if(original){
      const body=panel.node('p',undefined,'accounts-global-announcement-text');
      let measurePending=false;
      const measure=()=>{
        measurePending=false;
        if(this.expanded||!body.isConnected||!body.clientHeight)return;
        body.removeAttribute('data-compact');
        expand.hidden=body.scrollHeight<=body.clientHeight+1;
        // Keep blank lines in the full post, not in a three-line preview.
        if(!expand.hidden)body.setAttribute('data-compact','');
      };
      // Restoring paragraph breaks can resize the observed text. Do that outside the observer callback.
      const scheduleMeasure=()=>{
        if(this.expanded||measurePending||!window.requestAnimationFrame)return;
        measurePending=true;
        window.requestAnimationFrame(measure);
      };
      const expand=panel.button('',()=>{this.expanded=!this.expanded;showExpansion();});
      const showExpansion=()=>{
        body.setAttribute('data-expanded',String(this.expanded));
        expand.textContent=panel.text(this.expanded?'收起全文':'展开全文');expand.setAttribute('aria-expanded',String(this.expanded));
        scheduleMeasure();
      };
      const changeLanguage=translation&&panel.button('',()=>{this.original=!this.original;this.expanded=false;showContent();});
      const showContent=()=>{
        const translated=translation&&!this.original,content=translated?translation:original;
        label.textContent=panel.text(translated?'机器翻译':signal.text?'公告原文':'来源摘要');
        if(changeLanguage)changeLanguage.textContent=panel.text(translated?'查看原文':'查看译文');
        body.textContent=content;showExpansion();
        expand.hidden=!this.expanded&&content.length<=120&&!content.includes('\n');
      };
      expand.className='accounts-global-expand';section.append(body,expand);
      if(changeLanguage){changeLanguage.className='accounts-global-language';section.append(changeLanguage);}
      showContent();
      if(window.ResizeObserver){
        const observer=new ResizeObserver(()=>{
          if(!body.isConnected)observer.disconnect();
          else scheduleMeasure();
        });
        observer.observe(body);
      }
    }
    if(signal.url)section.append(resetUpdateLink(panel,'查看原帖 ↗',signal.url,this.openLink));
    root.append(section);
  }
}
// One gateway-wide announcement, independent of per-account quota refreshes.
class GeminiResetCard {
  constructor(panel,request,openLink){
    this.panel=panel;this.request=request;this.openLink=openLink;
    this.announcement=new ResetAnnouncement(panel,openLink);
    this.root=panel.node('section',undefined,'accounts-global-reset');this.root.hidden=true;
    panel.root.insertBefore(this.root,panel.rows);
  }
  close(){clearTimeout(this.timer);this.balanceDialog?.close();}
  async load(action={}){
    if(this.panel.disposed||!this.panel.visible()||this.busy)return;
    this.close();this.busy=true;this.message='';
    if(action.check==='refresh')this.intent={baseline:this.value?.refresh?.id||0,id:null,instanceId:this.value?.refresh?.instanceId};
    if(action.check==='refresh'||'reminder' in action)this.render();
    try{
      const value=await this.request(action);
      if(this.panel.disposed)return;
      this.value=value;
      if(!value?.enabled){this.intent=null;return;}
      if(value.refresh?.checking){
        if(this.intent)this.intent.id=value.refresh.id;
        if(this.panel.visible())this.timer=setTimeout(()=>this.load(),1200);
      }else if(this.intent){
        this.message=this.intent.instanceId&&this.intent.instanceId!==value.refresh?.instanceId
          ?this.panel.text('网关已重连，请重新刷新'):resetUpdateFeedback(this.panel,value,this.intent);
        this.intent=null;
      }
    }catch{
      this.intent=null;
      if(this.value?.enabled){
        this.message=this.panel.text('查询失败，请稍后重试');
        this.value={...this.value,stale:true,refresh:{...this.value.refresh,checking:false}};
      }
    }finally{this.busy=false;if(!this.panel.disposed)this.render();}
  }
  render(){
    const {root,panel,value}=this;root.hidden=!value?.enabled;if(root.hidden){root.replaceChildren();return;}
    const item=value.announcement,checking=!!value.refresh?.checking||!!this.intent;
    const delayed=value.stale||value.state==='error';
    root.replaceChildren(resetUpdateHeader(panel,'Gemini 重置动态',!!value.reminder,this.busy,()=>this.load({reminder:!value.reminder})),
      panel.node('p','第三方收录，个人额度以账号为准。','account-muted'));
    const headline=panel.node('p',undefined,'accounts-global-state');
    headline.setAttribute('role','status');
    if(item){
      const scope={all:'所有方案',paid:'付费方案'}[item.scope]||'范围见原帖';
      headline.textContent=panel.text('已发布重置公告')+' · '+panel.text(scope);
      headline.dataset.state='signal';
    }else headline.textContent=panel.text(checking?'正在读取重置动态…':delayed?'重置动态暂时加载失败':'暂无重置公告');
    if(delayed)headline.dataset.state='delayed';
    root.append(headline);
    if(item){
      const url=typeof item.url==='string'&&/^https:\/\/x\.com\/[a-zA-Z0-9_]{1,15}\/status\/[0-9]{1,20}$/.test(item.url)?item.url:null;
      this.announcement.append(root,{at:item.at,url,text:typeof item.text==='string'?item.text.trim():null,
        translation:item.translation},item.provisional?'待人工复核':null);
      if(delayed)root.append(panel.node('p','数据延迟 · 等待更新','accounts-global-feedback'));
    }
    if(this.message)root.append(panel.node('p',this.message,'accounts-global-feedback'));
    root.append(resetUpdateFooter(panel,value,{label:'来源 Gemini Resets ↗',href:'https://gemini-resets.com/zh-CN?ref=gh-codex-mobile-bridge',
      openLink:this.openLink,refreshing:checking,disabled:this.busy,refresh:()=>this.load({check:'refresh'})}));
  }
}
class AccountsPanel {
  constructor({root,read,request,desktop=false,configurationPlaceholder='',toolbar=null,onChanged=()=>{},onUpdate=()=>{}}){
    Object.assign(this,{root,read,request,desktop,configurationPlaceholder,toolbar,onChanged,onUpdate});this.value=null;this.busy=false;this.timer=null;this.generation=0;this.visit=0;this.readFailed=false;this.resumePending=false;this.operationError=false;this.expandedModels=new Set();this.modelBoxes=new Map();this.expandedSubscriptions=new Set();
    this.build();
    this.lastVisible=this.visible();
    document.addEventListener('visibilitychange',()=>this.resume());
    if(this.desktop)document.addEventListener('bridge-client-config',()=>this.resume());
    this.root.closest('dialog')?.addEventListener('close',()=>this.resume());
  }
  attachApiAccess(panel,details){
    this.cliAccess=panel;this.apiDetails=details;this.management.insertBefore(details,this.tools);
  }
  text(value){return typeof BridgeI18n==='undefined'?value:BridgeI18n.t(value);}
  node(tag,text,className){const n=document.createElement(tag);if(text!==undefined){n.textContent=this.text(text);if(typeof BridgeI18n!=='undefined'&&Object.hasOwn(BridgeI18n.dictionary,text))n.setAttribute('data-i18n',text);}if(className)n.className=className;return n;}
  button(text,fn){const n=this.node('button',text);n.type='button';n.onclick=fn;return n;}
  field(label,type='text'){const wrap=this.node('label'),input=document.createElement('input');input.type=type;wrap.append(this.node('span',label),input);return {wrap,input};}
  build(){
    this.root.replaceChildren();this.root.classList.add('accounts-panel');
    const header=this.toolbar||this.node('div',undefined,'accounts-toolbar');
    if(this.desktop)header.append(this.node('h2','已保存的接入'));
    this.refreshButton=this.button('刷新',()=>this.refresh());this.refreshButton.className='accounts-refresh';header.append(this.refreshButton);if(!this.toolbar)this.root.append(header);
    this.switchHint=this.node('p','此电脑的 Codex Desktop 与 CLI 共用接入；桌面运行时切换会重启桌面应用。','account-muted');this.root.append(this.switchHint);
    this.status=this.node('p',undefined,'account-muted');this.status.setAttribute('role','status');
    this.managementNotice=this.node('p',undefined,'account-muted');this.root.append(this.managementNotice);
    if(this.desktop){
      const label=this.node('label','接入配置管理');this.managementMode=document.createElement('select');
      for(const [value,text] of [['auto','自动识别'],['external','由 Magpie 等外部工具管理']]){const option=this.node('option',text);option.value=value;this.managementMode.append(option);}
      this.managementMode.onchange=()=>this.perform({action:'management',mode:this.managementMode.value});label.append(this.managementMode);this.root.append(label);
    }
    this.error=this.node('p',undefined,'error');this.error.setAttribute('role','alert');
    this.announcement=new ResetAnnouncement(this);
    this.globalReset=this.node('section',undefined,'accounts-global-reset');this.globalReset.hidden=true;
    this.rows=this.node('div',undefined,'accounts-list');
    this.currentReset=this.button('查看并使用重置卡',()=>this.onReset?.());this.currentReset.hidden=true;
    this.current=this.node('p',undefined,'accounts-current');this.blocked=this.node('div',undefined,'account-muted');this.root.append(this.current,this.status,this.error,this.currentReset,this.blocked,this.globalReset,this.rows);
    this.management=ApiAccessEditor.management(this.root,this.node.bind(this));
    this.sshHosts=this.node('section');this.sshHosts.hidden=true;this.root.append(this.sshHosts);
    this.tools=this.node('details');this.toolsTitle=this.node('summary');this.tools.append(this.toolsTitle);
    this.reminders=this.node('div');this.updates=this.node('section');this.tools.append(this.reminders,this.updates);this.management.append(this.tools);
    this.desktopRuntime=this.node('section',undefined,'accounts-native-runtime');this.desktopRuntime.hidden=true;
    this.runtimeStatus=this.node('p',undefined,'account-muted');
    this.runtimeRegistration=this.node('p',undefined,'account-muted');this.runtimeRegistration.hidden=true;
    this.initializeRuntime=this.button('初始化连接',()=>{
      const prompt=this.resumeRuntime?'优先恢复当前连接，不中断任务。若没有可复用的连接，仅在确认桌面空闲后正常重启 Codex。是否继续？':'确认所有 Codex 桌面任务已结束，并初始化原生连接？正在运行的 App 会正常退出并重新启动；账号和聊天记录保持不变。';
      if(window.confirm(this.text(prompt)))return this.perform({action:'initializeDesktopRuntime',requestId:this.requestId(),confirmed:true,tasksConfirmed:true});
    });
    this.forceInitializeRuntime=this.button('强制继续初始化',()=>{
      const runtime=this.value?.desktopRuntime,review=runtime?.initializationConfirmation,local=runtime?.localDesktop===true;
      if(local&&(!review?.token||!review?.requestId))return;
      const prompt=local?review.reason:'部分任务状态无法核验。继续会正常重启 Codex App，可能中断这些任务或待确认操作；聊天记录保留，可稍后继续。是否继续？';
      if(local&&!window.confirm(this.text(prompt)))return this.perform({action:'cancelDesktopRuntimeInitialization',requestId:review.requestId,quitConfirmation:review.token});
      if(local||window.confirm(this.text(prompt)))return this.perform({action:'initializeDesktopRuntime',requestId:local?review.requestId:this.requestId(),confirmed:true,tasksConfirmed:true,acknowledgeUnavailable:true,...(local?{quitConfirmation:review.token}:{})});
    });this.forceInitializeRuntime.hidden=true;
    this.releaseRuntime=this.button('解除桌面 App 接管',()=>{if(window.confirm(this.text('解除 Codex 桌面 App 接管并停止自动准备？当前桌面任务继续运行；完全退出并重开 Codex 后恢复普通启动。')))return this.perform({action:'releaseDesktopRuntime',confirmed:true});});this.releaseRuntime.hidden=true;
    for(const button of [this.initializeRuntime,this.forceInitializeRuntime])button.classList.add('accounts-runtime-setup');
    this.desktopRuntime.append(this.node('h3','Codex 原生会话连接'),this.runtimeStatus,this.runtimeRegistration,this.initializeRuntime,this.forceInitializeRuntime,this.releaseRuntime);this.root.insertBefore(this.desktopRuntime,this.root.children[0]||null);
    if(!this.desktop){this.root.append(this.node('p','官方账号登录请在电脑端完成。','account-muted'));return;}
    this.currentLabel=this.node('span');
    this.saveCurrent=this.button('保存当前接入',()=>this.importCurrent());
    this.saveLogin=this.button('保存当前账号',()=>this.importCurrent(this.value?.loginAccount));
    this.saveCurrent.hidden=true;
    this.current.append(this.currentLabel,this.saveCurrent);
    const scanDetails=this.node('details');scanDetails.append(this.node('summary','扫描本机配置'));
    this.scanSource=this.field('Codex 配置目录');this.scanSource.input.placeholder=this.configurationPlaceholder||this.text('留空使用当前 Codex 数据目录');
    this.scanSource.input.oninput=()=>{this.clearScan();this.render();};
    this.scanChoice=document.createElement('select');this.scanChoice.setAttribute('aria-label',this.text('选择要保存的配置'));this.scanChoice.hidden=true;
    this.scanChoice.onchange=()=>{this.scanSelection=this.scanChoice.value;this.render();};
    this.scanButton=this.button('扫描配置',async()=>{
      const source=this.scanSource.input.value;
      this.clearScan();
      if(await this.perform({action:'scan',source})){
        this.scannedSource=source;
        const rows=this.scanCandidates();
        this.scanSelection=rows.length===1?rows[0].id:'';
        this.render();
      }
    });
    this.saveScanButton=this.button('保存配置',()=>{const row=this.scanCandidates().find(value=>value.id===this.scanSelection);if(row)return this.importCandidate(row);});
    const scanActions=this.node('div',undefined,'account-actions');scanActions.append(this.scanButton,this.saveScanButton);
    this.scanRows=this.node('div');scanDetails.append(this.scanSource.wrap,this.scanChoice,scanActions,this.scanRows);this.management.append(scanDetails);
    this.renameForm=this.node('form');this.renameForm.hidden=true;this.renameName=this.field('名称');this.renameName.input.maxLength=80;this.renameName.input.required=true;
    this.renameSave=this.node('button','保存名称');this.renameSave.type='submit';
    this.renameForm.append(this.renameName.wrap,this.renameSave,this.button('取消编辑',()=>{this.renameForm.hidden=true;}));
    this.renameForm.onsubmit=async event=>{event.preventDefault();if(await this.perform({action:'rename',id:this.renameId,name:this.renameName.input.value}))this.renameForm.hidden=true;};
    this.root.append(this.renameForm);
    const details=this.node('details');details.append(this.node('summary','添加账号或 API'));
    this.form=this.node('form');this.name=this.field('名称');this.name.input.maxLength=80;this.name.input.required=true;
    this.kind=document.createElement('select');this.kind.setAttribute('aria-label',this.text('接入类型'));
    for(const [value,label] of [['chatgpt','官方 ChatGPT 账号'],['api','自定义 API']]){const option=this.node('option',label);option.value=value;this.kind.append(option);}
    this.url=this.field('API 地址');this.url.input.placeholder='https://api.example.com/v1';
    this.key=this.field('API Key','password');this.key.input.autocomplete='new-password';this.key.input.maxLength=8192;
    this.model=this.field('默认模型');this.model.input.maxLength=200;
    this.modelOptions=this.node('select');this.modelOptions.setAttribute('aria-label',this.text('上游模型'));this.modelOptions.hidden=true;
    this.modelOptions.onchange=()=>{if(this.modelOptions.value)this.model.input.value=this.modelOptions.value;};
    this.modelsButton=this.button('获取上游模型',()=>ApiAccessEditor.discover(this.apiEditor));
    this.modelMessage=this.node('p',undefined,'account-muted');
    this.submit=this.node('button','继续');this.submit.type='submit';
    const panel=this,asField=value=>({label:value.wrap,input:value.input});
    this.apiEditor={t:this.text.bind(this),node:this.node.bind(this),get busy(){return panel.busy;},draftRevision:0,draftModelMode:'legacy',draftManualToggle:false,
      model:asField(this.model),baseUrl:asField(this.url),key:asField(this.key),save:this.submit,modelSelect:this.modelOptions,modelCaption:this.model.wrap,modelFeedback:this.modelMessage,fetchModels:this.modelsButton,manualModel:this.button('手动填写',()=>{}),request:payload=>this.request(payload),
      draftModelContext:()=>JSON.stringify([this.generation,this.value?.apiArchiveRevision||null,this.importId,this.editId,this.kind.value,this.url.input.value,this.key.input.value]),
      draftModelRequest:()=>{
        const revision=this.hasApiArchive()?{expectedRevision:this.value.apiArchiveRevision}:{};
        if(this.importId)return {action:'models',candidateId:this.importId,...revision};
        return {action:'models',...(this.editId?{id:this.editId}:{}),baseUrl:this.url.input.value,apiKey:this.key.input.value,...revision};
      },
      onDraftStart:()=>{this.operationError=false;this.error.textContent='';},onDraftError:error=>{this.operationError=true;this.error.textContent=this.text(String(error.message).replace(/^Error invoking remote method '[^']+': (?:Error: )?/,''));},
      draftModelSuccess:'请选择支持 Responses API 的对话模型。'};
    const clearModels=()=>ApiAccessEditor.clear(this.apiEditor);
    this.url.input.oninput=clearModels;this.key.input.oninput=clearModels;this.clearModels=clearModels;
    const fields=()=>{this.modelsButton.hidden=this.kind.value!=='api';if(this.kind.value!=='api')clearModels();for(const field of [this.url,this.key,this.model])field.wrap.hidden=this.kind.value!=='api';};this.kind.onchange=fields;fields();
    this.cancelEdit=this.button('取消编辑',()=>{this.resetForm();fields();});
    this.form.append(this.name.wrap,this.kind,this.url.wrap,this.key.wrap,this.model.wrap,this.modelsButton,this.modelOptions,this.modelMessage,this.submit,this.cancelEdit);
    this.form.onsubmit=async event=>{
      event.preventDefault();const payload={name:this.name.input.value};
      if(this.importId)Object.assign(payload,{action:'import',candidateId:this.importId,model:this.model.input.value});
      else if(this.kind.value==='api')Object.assign(payload,{action:'addApi',...(this.editId?{id:this.editId}:{}),baseUrl:this.url.input.value,apiKey:this.key.input.value,model:this.model.input.value});
      else Object.assign(payload,{action:'login',replaceId:this.editId});
      if(await this.perform(payload)){this.resetForm();fields();}
    };
    details.append(this.form,this.node('p','账号凭据仅保存在此电脑的私有目录中。自定义 API 需要兼容 Responses API。','account-muted'));
    this.loginBox=this.node('div');details.append(this.loginBox);this.management.append(details);this.addDetails=details;
    const settings=this.node('details');settings.append(this.node('summary','桌面程序与恢复'));
    this.executable=this.field('桌面程序路径');this.executable.input.placeholder=this.text('可选择 .app 应用程序包或桌面可执行文件');
    this.scanDesktop=this.button('扫描桌面程序',()=>this.perform({action:'scanDesktop'}));
    this.desktopSettings=settings;
    const desktopActions=this.node('div',undefined,'account-actions');
    this.saveDesktop=this.button('保存程序路径',()=>this.perform({action:'configure',desktopExecutable:this.executable.input.value}));
    desktopActions.append(this.scanDesktop,this.saveDesktop);
    this.recover=this.button('恢复原接入',()=>{
      if(this.canRecoverNative()){
        const prompt=this.value.nativeLiveApi?'确认所有任务已结束？共享服务仍在运行时，只核对未派发的操作；已派发的操作需先正常退出服务。':'确认所有任务已结束，核对已写入的接入并恢复未完成的更改？';
        if(window.confirm(this.text(prompt)))return this.perform({action:'recover',confirmed:true,tasksConfirmed:true});
        return;
      }
      if(window.confirm(this.text('确认恢复原接入并重启 Codex 桌面应用？')))return this.perform({action:'recover',confirmed:true});
    });
    desktopActions.append(this.recover);settings.append(this.executable.wrap,desktopActions);this.management.append(settings);
  }
  resetForm(){this.editId=null;this.importId=null;this.form.reset();if(this.hasApiArchive())this.kind.value='api';this.key.input.value='';this.kind.disabled=this.hasApiArchive();this.url.input.disabled=false;this.key.input.disabled=false;if(this.kind.onchange)this.kind.onchange();else this.clearModels();}
  hasApiArchive(snapshot=this.value){return this.desktop&&typeof snapshot?.apiArchiveRevision==='string'&&snapshot.apiArchiveRevision.length===64;}
  isEditableArchiveRow(row,snapshot=this.value){return Boolean(row&&row.apiArchive===true&&row.readOnly===false&&this.hasApiArchive(snapshot));}
  archiveRow(id,snapshot=this.value){return this.hasApiArchive(snapshot)?(snapshot?.accounts||[]).find(row=>row.id===id&&row.apiArchive===true&&row.readOnly===false)||null:null;}
  hasArchiveScan(){return this.hasApiArchive()&&this.value.apiArchiveScan===true;}
  hasNativeTicket(){
    const value=this.value;
    return this.hasApiArchive()&&value.readOnlySnapshot===true&&value.nativeCodexFiles===true&&
      !!value.nativeRequestId&&!value.management?.external&&!value.nativeSwitchBlocker;
  }
  canSelectNative(row){
    if(this.value?.nativeLiveApi){
      const drain=row?.nativeDrainTarget===true&&this.value.scope!=='profile';
      if(row?.nativeSelected||!drain)return false;
    }
    return this.hasNativeTicket()&&!this.value.switch&&!!row&&row.id!==this.value.activeId&&
      (this.isEditableArchiveRow(row)||row.nativeAccount===true||
        (this.value.scope!=='profile'&&row.savedSelectable===true&&row.readOnly===true&&row.credentialState==='verified'));
  }
  canRecoverNative(){
    return this.hasNativeTicket()&&this.value.switch?.operation==='codexFiles'&&this.value.switch.phase==='interrupted';
  }
  clearScan(){
    this.scannedSource=null;this.scanSelection='';
    if(this.hasArchiveScan()){
      if(this.importId)this.resetForm();
      this.value={...this.value,discovery:null};
    }
  }
  scanCandidates(){return this.scannedSource===this.scanSource.input.value?(this.value?.discovery?.candidates||[]).filter(row=>row.canImport&&!row.imported):[];}
  archiveCandidate(id){return this.hasArchiveScan()&&this.scanCandidates().find(row=>row.kind==='api'&&row.id===id);}
  async importCurrent(login=null){
    const button=login?this.saveLogin:this.saveCurrent;
    if(!this.value||button.hidden||button.disabled||this.addDetails.open)return;
    const {managementRevision:revision}=this.value,kind=(login||this.value.current).kind,visit=this.visit;
    const request={action:'scanCurrent',kind,revision};
    if(login)request.accountKey=login.accountKey;
    this.scannedSource=null;this.scanSelection='';
    if(!await this.perform(request)||
       this.visit!==visit||!this.visible()||this.addDetails.open||this.value?.managementRevision!==revision)return;
    const rows=this.value.discovery?.candidates;
    if(rows?.length===1&&rows[0].kind===kind&&rows[0].canImport&&!rows[0].imported)
      return this.importCandidate(rows[0]);
  }
  importCandidate(row){
    if(this.value?.readOnlySnapshot===true){
      row=this.archiveCandidate(row.id);
      if(!row)return false;
    }
    if(row.kind==='chatgpt')return this.perform({action:'import',candidateId:row.id});
    this.resetForm();this.importId=row.id;this.addDetails.open=true;this.name.input.value=row.name;this.kind.value='api';this.kind.disabled=true;this.kind.onchange();
    this.url.input.value=row.baseUrl;this.model.input.value=row.model||'';this.url.input.disabled=true;this.key.input.disabled=true;this.model.input.focus();
  }
  canRefreshReset(){
    return this.value?.readOnlySnapshot!==true||this.value?.resetDynamicEnabled===true;
  }
  canToggleResetReminder(payload){
    if(payload?.action!=='reminders'||this.value?.resetDynamicEnabled!==true)return false;
    const fields=payload.preferences;
    return typeof fields?.globalReset==='boolean'&&fields.globalReset===fields.globalResetSignal&&
      Object.keys(fields).length===2&&Object.keys(payload).length===2;
  }
  canManageRuntime(payload){
    const runtime=this.value?.desktopRuntime;
    if(!this.desktop||this.value?.scope==='profile'||runtime?.supported!==true||runtime.localDesktop!==true||runtime.canManage!==true)return false;
    if(payload?.action==='cancelDesktopRuntimeInitialization')return Object.keys(payload).length===3&&typeof payload.quitConfirmation==='string'&&
      payload.quitConfirmation===runtime.initializationConfirmation?.token&&payload.requestId===runtime.initializationConfirmation?.requestId;
    if(payload?.action==='releaseDesktopRuntime')return runtime.releaseSupported===true&&runtime.configured===true&&runtime.disabled!==true&&
      payload.confirmed===true&&Object.keys(payload).length===2;
    return payload?.action==='initializeDesktopRuntime'&&runtime.initializationSupported===true&&
      payload.confirmed===true&&payload.tasksConfirmed===true&&typeof payload.requestId==='string'&&
      /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(payload.requestId)&&
      payload.requestId!=='00000000-0000-0000-0000-000000000000'&&(Object.keys(payload).length===4||
        Object.keys(payload).length===6&&payload.acknowledgeUnavailable===true&&
        typeof payload.quitConfirmation==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(payload.quitConfirmation)&&
        payload.quitConfirmation===runtime.initializationConfirmation?.token&&payload.requestId===runtime.initializationConfirmation?.requestId);
  }
  async perform(payload){
    const archiveMutation=this.hasApiArchive()&&(payload?.action==='addApi'&&(!payload.id||!!this.archiveRow(payload.id))||(payload?.action==='rename'||payload?.action==='delete')&&!!this.archiveRow(payload.id));
    const archiveDetails=this.hasApiArchive()&&payload?.action==='details'&&payload.section==='models'&&!!this.archiveRow(payload.id);
    const archiveScan=this.hasArchiveScan()&&(payload?.action==='scan'||(payload?.action==='import'&&this.archiveCandidate(payload.candidateId)));
    const selection=payload?.action==='switch'&&this.canSelectNative(this.value?.accounts?.find(row=>row.id===payload.id));
    if(selection||payload?.action==='recover'&&this.canRecoverNative()){
      payload={...payload,requestId:this.value.nativeRequestId,expectedRevision:this.value.apiArchiveRevision};
    }else if(archiveMutation||archiveDetails||archiveScan)payload={...payload,expectedRevision:this.value.apiArchiveRevision};
    else if(this.value?.readOnlySnapshot===true&&!this.canToggleResetReminder(payload)&&!this.canManageRuntime(payload)&&(payload?.action!=='details'||!this.supportsDetails(payload.section,payload.id)))return false;
    if(this.busy)return false;const focused=[...this.modelBoxes.values()].find(box=>box.refresh===document.activeElement);clearTimeout(this.timer);this.generation++;this.loading=false;this.busy=true;this.operationError=false;this.error.textContent='';this.render();const generation=this.generation;
    try{const value=await this.request(payload);if(generation===this.generation){if(!this.desktop&&this.value?.canManageDesktop===false)value.canManageDesktop=false;this.accept(value);return true;}return false;}
    catch(error){if(generation===this.generation){this.operationError=true;this.error.textContent=this.text(String(error.message).replace(/^Error invoking remote method '[^']+': (?:Error: )?/,''));}return false;}
    finally{if(Object.hasOwn(payload,'apiKey'))payload.apiKey='';if(generation===this.generation){this.busy=false;this.render();if(this.resumePending&&this.visible()){this.resumePending=false;this.refresh();}else this.schedule();if(focused?.refresh.isConnected&&(document.activeElement===document.body||document.activeElement===focused.refresh)&&!focused.touching)focused.refresh.focus({preventScroll:true});}}
  }
  async refresh(forceReset=false){
    if(this.visible()!==this.lastVisible)return this.resume();
    if(forceReset&&!this.canRefreshReset())return;
    clearTimeout(this.timer);if(this.loading||this.busy)return;this.loading=true;const generation=this.generation,visit=this.visit;
    try{const value=await this.read(forceReset);if(generation===this.generation&&visit===this.visit){this.readFailed=false;if(forceReset)this.finishGlobalResetRefresh(value.globalReset,true);if(!this.operationError)this.error.textContent='';this.accept(value);await this.loadUsage(generation);}}
    catch(error){if(generation===this.generation&&visit===this.visit){this.readFailed=true;if(this.globalResetRefreshIntent){this.globalResetRefreshIntent=null;this.notify(this.text('连接失败，请稍后重试'));}this.error.textContent=this.text(String(error.message).replace(/^Error invoking remote method '[^']+': (?:Error: )?/,''));}}
    finally{if(generation===this.generation){this.loading=false;this.render();if(this.resumePending&&this.visible()){this.resumePending=false;this.refresh();}else this.schedule();}}
  }
  schedule(){
    clearTimeout(this.timer);this.timer=null;if(!this.visible())return;
    const value=this.value;if(!value&&!this.readFailed)return;
    const phase=value?.switch?.phase||'idle',enrollment=value?.enrollment?.phase,update=value?.desktopUpdate?.state;
    const pending=value?.sshHosts?.some(host=>host.state==='checking')||!['idle','complete','restored','failed','interrupted'].includes(phase)||['starting','waiting'].includes(enrollment)||['checking','requesting','needsDesktop'].includes(update)||value?.current?.status==='checking'||['idle','loading'].includes(value?.globalReset?.state)||value?.globalReset?.refresh?.checking||this.globalResetRefreshIntent||this.accountRows().some(row=>row.details?.usage?.status==='loading'||row.details?.models?.status==='loading');
    if(pending&&!this.readFailed)this.timer=setTimeout(()=>{if(this.visible())return this.refresh();},2000);
  }
  visible(){const dialog=this.root.closest('dialog');return !this.root.closest('[hidden],.client-config-hidden')&&!document.hidden&&(!dialog||dialog.open);}
  resume(){
    const visible=this.visible();if(visible===this.lastVisible)return;
    this.lastVisible=visible;this.visit++;clearTimeout(this.timer);this.timer=null;
    if(!visible){this.resumePending=false;this.globalResetRefreshIntent=null;clearTimeout(this.resetMidnightTimer);this.resetMidnightTimer=null;}
    if(visible){if(this.loading||this.busy)this.resumePending=true;else return this.refresh();}
  }
  accountRows(){const login=this.value?.loginAccount,rows=this.value?.accounts||[];return login?[login,...rows.filter(row=>row.id!==login.id)]:rows;}
  supportsDetails(section,id){
    const snapshot=this.value;
    if(snapshot?.readOnlySnapshot!==true)return true;
    if(section==='models'&&this.archiveRow(id,snapshot))return true;
    if(!id||id!==snapshot.activeId||!Array.isArray(snapshot.readOnlyDetails)||!snapshot.readOnlyDetails.includes(section))return false;
    return section==='models'||(section==='usage'&&id===snapshot.loginAccount?.id&&snapshot.loginAccount.kind==='chatgpt');
  }
  async loadUsage(generation){
    if(!this.visible())return;
    if(!['idle','complete','restored','failed'].includes(this.value?.switch?.phase||'idle'))return;
    const visit=this.visit,current=()=>generation===this.generation&&!this.busy&&visit===this.visit&&this.visible();
    for(const row of this.accountRows()){
      if(!current())return;
      const usage=row.details?.usage;
      if(row.kind!=='chatgpt'||!this.supportsDetails('usage',row.id)||usage?.status==='loading'||(usage&&Date.now()/1000-(usage.checkedAt||0)<300))continue;
      const value=await this.request({action:'details',id:row.id,section:'usage'});
      if(!current())return;
      this.accept(value);
    }
  }
  relative(minutes){const days=Math.floor(minutes/1440),hours=Math.floor(minutes%1440/60),rest=minutes%60;return [days?days+this.text(' 天'):'',hours?hours+this.text(' 小时'):'',rest?rest+this.text(' 分钟'):''].filter(Boolean).join(' ');}
  resetTime(stamp){const minutes=Math.ceil((stamp*1000-Date.now())/60000);return (minutes>0?this.relative(minutes)+this.text('后恢复'):this.text('等待刷新'))+' · '+new Date(stamp*1000).toLocaleString(BridgeI18n.locale());}
  shortTime(stamp,timeOnly=false){return accountShortTime(stamp,timeOnly);}
  accountUsage(card,row,title){
    if(row.kind==='chatgpt'){
      const usage=row.details?.usage,box=this.node('div',undefined,'accounts-usage');
      if(usage?.status==='loading'&&!usage.limits)box.append(this.node('span','查询中…','account-query'));
      else if(!usage)box.append(this.node('span','正在读取额度…','account-muted'));
      else if(usage.status==='error')box.append(this.node('span',usage.error,'account-muted'));
      if(usage?.limits){
        box.append(QuotaDisplay.pools(usage.limits,{stale:usage.status==='error'}));
        if(!usage.limits?.length)box.append(this.node('span','暂未提供额度信息','account-muted'));
        for(const bucket of usage.limits){
          const credit=bucket.credits;
          if(!credit?.unlimited&&!String(credit?.balance??'').trim())continue;
          const label=bucket.name||bucket.id;
          title.append(this.node('span',(label?label+' · ':'')+'Credits: '+(credit.unlimited?this.text('不限量'):credit.balance),'accounts-credit'));
        }
        if(usage.status==='error')box.append(this.node('small','保留上次结果，数据尚未更新','account-muted'));
      }
      card.append(box);
    }
  }
  accountSubscription(card,row){
    const usage=row.details?.usage;if(!usage?.limits)return;
    const period=usage.subscription?.periodEndsAt,online=usage.subscription?.source==='online',hasDate=Number.isFinite(period)&&(online||period>Date.now()/1000);
    const date=hasDate?new Date(period*1000):null,fullDate=date?.toLocaleString(BridgeI18n.locale());
    const shortDate=date?.toLocaleDateString(BridgeI18n.locale(),{month:'short',day:'numeric',...(date.getFullYear()!==new Date(Date.now()).getFullYear()?{year:'numeric'}:{})});
    const label=!hasDate?this.text('订阅有效期暂未确认'):online?this.text('订阅周期至 ')+shortDate:this.text('订阅日期 {date} · 来自登录记录').replace('{date}',shortDate);
    const detail=online?(hasDate?this.text('订阅周期截至：')+fullDate+' · ':'')+this.text('续订与扣费详情请查看 ChatGPT 订阅页。'):fullDate;
    const subscription=this.node('div',undefined,'account-subscription');card.append(subscription);
    if(detail){
      const note=this.node('p',detail,'account-muted account-subscription-note');note.hidden=!this.expandedSubscriptions.has(row.id);
      const info=this.button(label,()=>{note.hidden=!note.hidden;if(note.hidden)this.expandedSubscriptions.delete(row.id);else this.expandedSubscriptions.add(row.id);info.setAttribute('aria-expanded',String(!note.hidden));});
      info.className='account-subscription-info';info.title=note.textContent;info.setAttribute('aria-label',this.text('订阅日期说明'));info.setAttribute('aria-expanded',String(!note.hidden));
      subscription.append(info);card.append(note);
    }else subscription.append(this.node('span',label,'account-muted'));
    if(usage.subscription?.error)card.append(this.node('p',usage.subscription.error,'account-muted'));
  }
  accountReset(card,row,switching){
    const credits=row.details?.usage?.resetCredits;
    const summary=this.node('div',undefined,'accounts-reset-summary'),info=this.node('div',undefined,'accounts-reset-info'),count=credits?.availableCount;
    info.append(this.node('div',this.text('重置卡')+' · '+(count==null?this.text('暂未提供'):count+this.text(' 张可用')),'accounts-reset-count'));
    const expiry=credits?.credits?.filter(c=>c.status==='available'&&c.resetType==='codexRateLimits'&&Number.isFinite(c.expiresAt)&&c.expiresAt>Date.now()/1000).map(c=>c.expiresAt).sort((a,b)=>a-b)[0];
    if(expiry){const time=this.node('time',this.shortTime(expiry));time.title=new Date(expiry*1000).toLocaleString(BridgeI18n.locale());time.dateTime=new Date(expiry*1000).toISOString();const line=this.node('div',undefined,'accounts-reset-expiry account-muted');line.append(this.node('span','最近到期：'),time);info.append(line);}
    else if(count>0)info.append(this.node('div','未提供到期时间','accounts-reset-expiry account-muted'));
    summary.append(info);
    const reset=this.button('使用重置卡',()=>this.openReset(row));reset.className='accounts-reset';reset.disabled=this.busy||switching||this.value?.readOnlySnapshot===true;reset.setAttribute('aria-label',this.text('查看并使用所选账号的重置卡'));summary.append(reset);
    card.append(summary);
  }
  async openReset(row){
    if(this.value?.readOnlySnapshot===true||this.resetDialog?.open)return;
    const dialog=this.node('dialog',undefined,'picker account-reset-dialog'),heading=this.node('h2',this.text('重置卡')+' · '+row.name);
    const close=this.button('关闭',()=>dialog.close()),content=this.node('div'),button=this.node('button');
    const header=this.node('div',undefined,'picker-head');header.append(heading,close);dialog.append(header,content);
    const panel=new AccountPanel({root:content,button,resetOnly:true,
      read:refresh=>this.request({action:'account',id:row.id,operation:'read',refresh}),
      consume:value=>this.request({action:'account',id:row.id,operation:'consume',...value}),
      onConsumed:()=>this.perform({action:'details',id:row.id,section:'usage',refresh:true}),
      visible:()=>dialog.open&&this.visible()});
    this.resetDialog=dialog;this.resetPanel=panel;this.resetAccountId=row.id;this.resetAccountKey=row.accountKey;
    dialog.onclose=()=>{panel.clear();dialog.remove();this.resetDialog=null;this.resetPanel=null;this.resetAccountId=null;this.resetAccountKey=null;};
    document.body.append(dialog);dialog.showModal();
    const usage=row.details?.usage;
    // List snapshots display inventory; the account read supplies the identity required to use it.
    if(usage?.resetCredits)panel.accept({visible:true,email:row.email,limits:[],resetCredits:usage.resetCredits,updatedAt:usage.updatedAt,canReset:false});
    await panel.refresh(false);
  }
  accountActions(card,row,footer){
    const models=row.details?.models,opened=this.expandedModels.has(row.id);
    const show=this.button(opened?'收起模型':'查看可用模型',async()=>{
      if(opened){this.expandedModels.delete(row.id);this.render();return;}
      this.expandedModels.add(row.id);
      const loaded=await this.perform({action:'details',id:row.id,section:'models'});
      if(!loaded&&this.value?.readOnlySnapshot&&this.operationError&&!models){this.expandedModels.delete(row.id);this.render();}
    });
    show.disabled=this.busy||!this.supportsDetails('models',row.id);
    footer.append(show);
    if(opened){const identity=row.accountKey||JSON.stringify([row.kind,row.baseUrl,row.model,row.email]);let box=this.modelBoxes.get(row.id);
      if(box?.identity!==identity){this.modelBoxes.delete(row.id);box=null;}
      if(!box){box=this.node('div',undefined,'accounts-models');box.identity=identity;box.ontouchstart=()=>{box.touching=true;};box.ontouchend=box.ontouchcancel=()=>{box.touching=false;};box.controls=this.node('div',undefined,'accounts-model-controls');box.refresh=this.button('刷新模型',()=>this.perform({action:'details',id:row.id,section:'models',refresh:true}));box.updated=this.node('small',undefined,'account-muted');box.content=this.node('div');box.controls.append(box.refresh,box.updated);box.append(box.controls,box.content);this.modelBoxes.set(row.id,box);}
      box.refresh.disabled=this.busy||models?.status==='loading'||!this.supportsDetails('models',row.id);
      const updated=models?.cache?.updatedAt;box.updated.hidden=!(Number.isFinite(updated)&&updated>0);box.updated.textContent=box.updated.hidden?'':this.text('更新于：')+this.shortTime(updated);
      const key=JSON.stringify([models?.status,models?.error,models?.models,BridgeI18n.locale()]);
      if(box.modelKey!==key){box.modelKey=key;box.content.replaceChildren();
        if((!models||models.status==='loading')&&!models?.models?.length)box.content.append(this.node('p','正在读取模型…'));
        if(models?.status==='error')box.content.append(this.node('p',models.error,'error'));
        if(models?.models?.length)for(const model of models.models){const line=this.node('div');line.textContent=!model.name||model.name===model.id?model.id:model.name+' · '+model.id;if(model.efforts?.length)line.append(this.node('small',' · '+model.efforts.map(effort=>this.text(effort)).join(' / '),'account-muted'));box.content.append(line);}
        else if(models?.status==='ready')box.content.append(this.node('p','暂未提供可用模型'));
      }if(!box.parentNode)card.append(box);
    }
  }
  accountUsageControls(row){
    const controls=this.node('div',undefined,'accounts-usage-controls'),usage=row.details?.usage;
    const refresh=this.button('',()=>this.perform({action:'details',id:row.id,section:'usage',refresh:true}));refresh.className='accounts-usage-refresh';
    refresh.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M20 12a8 8 0 1 1-2.34-5.66L20 8M20 3v5h-5"/></svg>';
    refresh.title=this.text('查看剩余额度');refresh.setAttribute('aria-label',refresh.title);
    refresh.disabled=this.busy||usage?.status==='loading'||!this.supportsDetails('usage',row.id);
    if(usage?.updatedAt){const updated=this.node('small',this.text('{time} 更新').replace('{time}',this.shortTime(usage.updatedAt,true))+(usage.status==='loading'?' · '+this.text('查询中…'):''),'account-updated account-muted');updated.title=new Date(usage.updatedAt*1000).toLocaleString(BridgeI18n.locale());controls.append(updated);}
    controls.append(refresh);return controls;
  }
  accept(value){
    const old=this.value;
    if(value?.apiArchiveOnly===true&&old){
      const previousArchive=new Map((old.accounts||[]).filter(row=>row.apiArchive===true).map(row=>[row.id,row]));
      const nextArchive=(value.accounts||[]).map(row=>{
        const prev=previousArchive.get(row.id);
        if(!row.details?.models&&prev?.details?.models&&prev.baseUrl===row.baseUrl&&prev.model===row.model){
          return {...row,details:{...row.details,models:prev.details.models}};
        }
        return row;
      });
      const nonArchive=(old.accounts||[]).filter(row=>row.apiArchive!==true);
      value={...old,discovery:value.discovery,apiArchiveRevision:value.apiArchiveRevision,accounts:[...nonArchive,...nextArchive]};
      if(old.nativeCodexFiles&&old.apiArchiveRevision!==value.apiArchiveRevision){
        delete value.nativeRequestId;
        this.resumePending=true;
      }
    }else if(!this.desktop&&old?.canSwitch===false&&value.canSwitch===undefined)value={...value,canSwitch:false};
    if(this.hasArchiveScan()&&value.apiArchiveScan===true&&old.apiArchiveRevision===value.apiArchiveRevision&&!value.discovery){
      value={...value,discovery:old.discovery};
    }
    if(value.readOnlySnapshot===true){
      const previous=old?.loginAccount,login=value.loginAccount;
      const sameLogin=old?.readOnlySnapshot===true&&login?.accountKey&&previous?.accountKey===login.accountKey
        &&login.id===value.activeId&&old.activeId===value.activeId&&old.managementRevision===value.managementRevision;
      if(sameLogin){
        // Each read-only response supplies one section. A quota refresh must
        // keep an open catalog, and reading models must keep the quota bars.
        const details={...login.details};
        for(const section of ['usage','models']){
          if(!details[section]&&value.readOnlyDetails?.includes(section)&&previous.details?.[section])details[section]=previous.details[section];
        }
        value={...value,loginAccount:{...login,details}};
      }
      if(old?.accounts?.length&&Array.isArray(value.accounts)){
        const previousArchive=new Map(old.accounts.filter(row=>row.apiArchive===true&&row.details?.models).map(row=>[row.id,row]));
        if(previousArchive.size&&old.apiArchiveRevision===value.apiArchiveRevision){
          value={...value,accounts:value.accounts.map(row=>{
            const prev=previousArchive.get(row.id);
            return prev&&!row.details?.models&&prev.baseUrl===row.baseUrl&&prev.model===row.model?{...row,details:{...row.details,models:prev.details.models}}:row;
          })};
        }
      }
      const nextArchiveIds=new Set((value.accounts||[]).filter(row=>row.apiArchive===true).map(row=>row.id));
      if(old?.activeId!==value.activeId||previous?.accountKey!==login?.accountKey){
        for(const id of [...this.expandedModels])if(!nextArchiveIds.has(id))this.expandedModels.delete(id);
      }else if(!login&&this.expandedModels.has(value.activeId)&&!value.accounts?.find(row=>row.id===value.activeId)?.details?.models&&!this.busy)this.expandedModels.delete(value.activeId);
      for(const id of [...this.expandedModels])if(id!==value.activeId&&!nextArchiveIds.has(id))this.expandedModels.delete(id);
    }
    const previousRevision=old?.apiArchiveRevision;
    this.value=value;
    if(old?.apiArchiveScan&&this.importId&&!this.archiveCandidate(this.importId))this.resetForm();
    if(this.hasApiArchive(value)&&this.kind.value!=='api'&&!this.importId){this.kind.value='api';this.kind.onchange?.();}
    if(this.editId&&!this.archiveRow(this.editId,value)&&value.readOnlySnapshot===true)this.resetForm();
    else if(previousRevision&&value.apiArchiveRevision&&previousRevision!==value.apiArchiveRevision&&this.apiEditor?.draftLoading)this.clearModels?.();
    if(this.renameId&&!this.renameForm.hidden&&value.readOnlySnapshot===true&&!this.archiveRow(this.renameId,value))this.renameForm.hidden=true;
    if(!value.resetDynamicEnabled)this.globalResetRefreshIntent=null;
    this.finishGlobalResetRefresh(value.globalReset);
    if(old&&(old.activeId!==value.activeId||old.current?.kind!==value.current?.kind||old.current?.name!==value.current?.name||old.switch?.phase!==value.switch?.phase))this.onChanged(value);
    this.onUpdate(value);this.render();
  }
  clear(){clearTimeout(this.resetMidnightTimer);this.resetMidnightTimer=null;this.globalResetRefreshIntent=null;this.globalResetMessage='';this.globalResetKey=null;this.globalReset.hidden=true;this.resetDialog?.close();clearTimeout(this.timer);this.generation++;this.clearModels?.();this.value=null;this.scannedSource=null;this.scanSelection='';this.loading=false;this.busy=false;this.readFailed=false;this.resumePending=false;this.operationError=false;this.modelBoxes.clear();this.error.textContent='';this.rows.replaceChildren();this.sshHosts.replaceChildren();this.sshHosts.hidden=true;this.desktopRuntime.hidden=true;}
  requestId(){
    if(typeof crypto.randomUUID==='function')return crypto.randomUUID();
    const bytes=crypto.getRandomValues(new Uint8Array(16));bytes[6]=(bytes[6]&15)|64;bytes[8]=(bytes[8]&63)|128;
    const h=[...bytes].map(x=>x.toString(16).padStart(2,'0')).join('');return h.slice(0,8)+'-'+h.slice(8,12)+'-'+h.slice(12,16)+'-'+h.slice(16,20)+'-'+h.slice(20);
  }
  async choose(row){
    if(this.value?.nativeCodexFiles){
      if(!this.canSelectNative(row))return;
      const prompt=this.value.scope==='profile'?'确认此配置的所有任务已结束，并切换此配置的 Codex 接入？':'确认所有任务已结束，并切换此电脑的 Codex Desktop 与 CLI 共用接入？';
      const drain=this.value.nativeLiveApi&&row.nativeDrainTarget===true;
      let caution='切换完成前请保持 Codex 关闭。';
      if(drain)caution='将正常退出空闲的共享 CLI 服务，连接会断开。请等切换完成后再打开 Codex。';
      if(!window.confirm(this.text(prompt)+'\n'+this.text(caution)+'\n'+row.name))return;
      const request={action:'switch',id:row.id,confirmed:true,tasksConfirmed:true,syncLocalCli:true,sharedDaemonConfirmed:true};
      if(drain)request.drainConfirmed=true;
      if(!await this.perform(request))await this.refresh();
      return;
    }
    const receipt=this.value?.switch;
    if(receipt?.operation==='cliAuth'&&receipt.phase==='authUnknown'&&receipt.targetId===row.id){
      await this.perform({action:'switch',id:row.id,requestId:receipt.requestId,confirmed:true,tasksConfirmed:true});this.refresh();return;
    }
    if(!window.confirm(this.text(this.value?.scope==='profile'?'确认此配置中的所有任务（包括其他客户端的任务）已结束，并同步共享的 Codex 账号？切换完成前请勿从其他客户端发起任务；仅在需要时正常退出空闲服务。':'确认所有任务（包括未在网页显示的任务）已结束，并切换此电脑共享的 Codex 接入？切换时仅在需要时正常退出空闲的共享 CLI 服务，并在桌面应用运行时重启；切换完成前请勿从其他客户端发起任务。')+'\n'+row.name))return;
    try{await this.perform({action:'switch',id:row.id,requestId:this.requestId(),confirmed:true,tasksConfirmed:true,
      syncLocalCli:true,sharedDaemonConfirmed:true});this.refresh();}
    catch(error){this.operationError=true;this.error.textContent=this.text('无法创建切换请求，请刷新页面后重试');}
  }
  renderTools(){
    const value=this.value;if(!value)return;
    this.reminders.replaceChildren();
    this.desktopUpdateReminder?.replaceChildren();
    this.reminders.append(this.node('p','额度提醒通过已启用的手机和第三方通知发送。','account-muted'));
    const labels={globalReset:'重置动态提醒',lowQuota:'额度不足 10% 时提醒',quotaReset:'确认额度恢复后提醒',quotaDetails:'在锁屏和第三方通知中显示账号别名与额度明细',resetExpiry:'重置卡到期前 24 小时提醒',subscriptionExpiry:'订阅周期截止前 7／3／1 天提醒',desktopUpdate:'Codex Desktop 新版本提醒'};
    for(const [key,label] of Object.entries(labels)){if(value.scope==='profile'&&key==='desktopUpdate')continue;
      const wrap=this.node('label',undefined,'account-reminder'),input=document.createElement('input');input.type='checkbox';input.checked=!!value.reminders?.[key];input.disabled=this.busy||value.readOnlySnapshot===true;
      input.onchange=()=>this.perform({action:'reminders',preferences:{[key]:input.checked}});wrap.append(input,this.node('span',label));
      (key==='desktopUpdate'&&this.desktopUpdateReminder||this.reminders).append(wrap);
    }
    if(value.reminderError)this.reminders.append(this.node('p',value.reminderError,'error'));
    const update=value.desktopUpdate||{state:'idle'},labelsUpdate={idle:'尚未检查',checking:'正在检查官方更新渠道…',available:'官方渠道有新版本',checked:'本次未发现更高的公开版本',unsupported:'需要在电脑端检查',error:'更新检查失败',requesting:'正在打开原生更新器…',needsDesktop:'等待电脑端确认'};
    this.updates.replaceChildren(this.node('h3','Codex Desktop 更新'),this.node('p',update.failureReason?'未能打开更新器':labelsUpdate[update.state]||update.state));
    this.updates.append(this.node('p','可远程查看新版本；下载和安装仍需在电脑端确认。','account-muted'));
    if(update.currentVersion)this.updates.append(this.node('p',this.text('当前版本：')+update.currentVersion+(update.targetVersion?' → '+update.targetVersion:''),'account-muted'));
    if(update.installation?.state==='verified'){const installed=this.node('p',undefined,'account-muted');installed.textContent=this.text('已核验电脑端安装版本已更新')+' · '+update.installation.previousBuild+' → '+update.installation.currentBuild;this.updates.append(installed);}
    if(update.message)this.updates.append(this.node('p',update.message,'account-muted'));
    if(update.checkedAt)this.updates.append(this.node('small',this.text('检查于：')+new Date(update.checkedAt*1000).toLocaleString(BridgeI18n.locale()),'account-muted'));
    const checking=['checking','requesting'].includes(update.state),denied=value.readOnlySnapshot===true||!this.desktop&&(value.canManageDesktop??value.canSwitch)===false;
    const updateActions=this.node('div',undefined,'account-actions');this.updates.append(updateActions);
    const check=this.button('查看 Codex 新版本',()=>this.perform({action:'checkDesktopUpdate'}));check.disabled=this.busy||checking||denied;updateActions.append(check);
    if(update.canRequest&&update.currentBuild){const request=this.button('打开电脑端更新窗口',()=>{
      if(window.confirm(this.text('确认所有桌面任务（包括未在网页显示的任务）已结束，并在电脑上打开 Codex 的“检查更新”界面？后续检查、下载与安装由 Codex 自行处理。')))
        this.perform({action:'requestDesktopUpdate',requestId:this.requestId(),currentBuild:update.currentBuild,confirmed:true,tasksConfirmed:true});
    });request.disabled=this.busy||checking||denied;updateActions.append(request);}
  }
  reconcileRows(cards){
    const previous=new Map([...this.rows.children].filter(card=>card.accountRowId).map(card=>[card.accountRowId,card]));
    const next=cards.map(card=>{
      const old=previous.get(card.accountRowId);if(!old)return card;
      const box=this.modelBoxes.get(card.accountRowId),keep=box?.parentNode===old?box:null;
      for(const child of [...old.children])if(child!==keep)child.remove();
      for(const child of [...card.children])old.insertBefore(child,keep);
      if(keep&&!this.expandedModels.has(card.accountRowId))keep.remove();
      old.className=card.className;return old;
    });
    for(const child of [...this.rows.children])if(!next.includes(child))child.remove();
    next.forEach((card,index)=>{if(this.rows.children[index]!==card)this.rows.insertBefore(card,this.rows.children[index]||null);});
    const identities=new Map(this.accountRows().map(row=>[row.id,row.accountKey||JSON.stringify([row.kind,row.baseUrl,row.model,row.email])]));
    for(const [id,box] of this.modelBoxes)if(identities.get(id)!==box.identity)this.modelBoxes.delete(id);
  }
  notify(message){this.globalResetMessage=message;this.globalResetKey=null;this.renderGlobalReset();}
  refreshGlobalReset(){
    if(!this.canRefreshReset()||this.busy||this.loading||this.globalResetRefreshIntent||this.value?.globalReset?.refresh?.checking)return;
    this.globalResetMessage='';this.globalResetRefreshIntent={baseline:this.value?.globalReset?.refresh?.id||0,id:null,instanceId:this.value?.globalReset?.refresh?.instanceId};
    this.globalResetKey=null;this.renderGlobalReset();return this.refresh(true);
  }
  finishGlobalResetRefresh(value,acknowledged=false){
    const intent=this.globalResetRefreshIntent;if(!intent||(!acknowledged&&intent.id===null))return;
    const refresh=value?.refresh;
    if(refresh?.instanceId&&intent.instanceId&&refresh.instanceId!==intent.instanceId){
      this.globalResetRefreshIntent=null;if(this.visible())this.notify(this.text('网关已重连，请重新刷新'));return;
    }
    if(acknowledged&&refresh?.instanceId)intent.instanceId=refresh.instanceId;
    if(!acknowledged&&(!refresh||refresh.id<intent.id))return;
    if(refresh?.checking){if(acknowledged)intent.id=refresh.id;return;}
    const message=resetUpdateFeedback(this,value,intent);
    this.globalResetRefreshIntent=null;if(this.visible())this.notify(message);
  }


  renderGlobalReset(){
    const value=this.value?.globalReset;
    this.globalReset.hidden=!this.value?.resetDynamicEnabled;if(this.globalReset.hidden||!value){clearTimeout(this.resetMidnightTimer);this.resetMidnightTimer=null;return;}
    const key=JSON.stringify([value,this.value.reminders,this.busy,this.loading,!!this.refreshingGlobalReset||!!this.globalResetRefreshIntent,BridgeI18n.language(),Math.floor(Date.now()/60000)]);
    if(key===this.globalResetKey)return;this.globalResetKey=key;
    this.globalReset.replaceChildren();
    const enabled=!!(this.value.reminders?.globalReset||this.value.reminders?.globalResetSignal);
    const header=resetUpdateHeader(this,'Tibo 重置动态',enabled,this.busy,()=>this.perform({action:'reminders',preferences:{globalReset:!enabled,globalResetSignal:!enabled}}));
    this.globalReset.append(header,this.node('p','数据来自第三方统计与预测。','account-muted'));
    const today=new Date(Date.now()),now=today.getTime()/1000;
    const {stale,resetToday,status,showAnnouncement,showForecast}=resetCardState(value,today);
    clearTimeout(this.resetMidnightTimer);this.resetMidnightTimer=null;
    if(resetToday&&this.visible()){
      const midnight=new Date(today);midnight.setHours(24,0,0,0);
      this.resetMidnightTimer=setTimeout(()=>{this.resetMidnightTimer=null;this.globalResetKey=null;this.renderGlobalReset();},midnight.getTime()-today.getTime());
    }
    if(value.lastResetAt){
      const label=resetToday?'今日已全局重置':'上次全局重置';
      const time=resetToday?this.shortTime(value.lastResetAt,true):this.globalTime(value.lastResetAt);
      const last=this.node('p',this.text(label)+' · '+time,'accounts-global-state');
      last.setAttribute('data-state',resetToday&&!stale?'confirmed':'quiet');this.globalReset.append(last);
    }
    let text='',tone='quiet';
    if(status==='delayed'){text=value.updatedAt?'数据延迟 · 等待更新':'重置动态暂时加载失败';tone='delayed';}
    else if(status==='loading')text='正在读取重置动态…';
    else if(status==='signal'){
      const end=value.officialSignal.endsAt;
      text=this.text('官方已预告')+' · '+(end>now?this.globalTime(end)+this.text('前重置'):this.text(end?'等待重置完成':'即将重置'));tone='signal';
    }
    if(text){const state=this.node('p',text,'accounts-global-state');state.setAttribute('data-state',tone);state.setAttribute('role','status');this.globalReset.append(state);}
    if(showAnnouncement)this.renderGlobalAnnouncement(value.officialSignal);
    if(showForecast){
      const odds=value.probabilities||{},row=this.node('div',undefined,'accounts-global-odds');
      for(const [key,label] of [['h24','24 小时内'],['h48','48 小时内']])if(Number.isFinite(odds[key])){
        const item=this.node('span');item.append(this.node('span',label),this.node('strong',odds[key]+'%'));row.append(item);
      }
      if(row.children.length){this.globalReset.append(row);const confidence={low:'低置信度',medium:'中置信度',high:'高置信度'}[value.confidence];this.globalReset.append(this.node('p',this.text('预测重置概率')+(confidence?' · '+this.text(confidence):''),'accounts-global-confidence'));}
    }
    if(this.globalResetMessage){const feedback=this.node('p',this.globalResetMessage,'accounts-global-feedback');feedback.setAttribute('role','status');this.globalReset.append(feedback);}
    const refreshing=!!this.refreshingGlobalReset||!!this.globalResetRefreshIntent||!!value.refresh?.checking||value.state==='loading';
    this.globalReset.append(resetUpdateFooter(this,value,{label:'来源 codex-reset.com ↗',href:'https://codex-reset.com/zh/',
      refreshing,disabled:this.busy||this.loading,refresh:()=>this.refreshGlobalReset()}));
  }
  renderGlobalAnnouncement(signal){
    let url;
    try{
      const post=new URL(signal.url);
      if(post.protocol==='https:'&&['x.com','twitter.com'].includes(post.hostname))url=post.href;
    }catch{}
    this.announcement.append(this.globalReset,{...signal,url});
  }
  globalTime(stamp){return resetPostTime(this,stamp);}
  renderSshHosts(){
    const hosts=this.value?.sshHosts||[];this.sshHosts.hidden=!hosts.length;this.sshHosts.replaceChildren();
    if(!hosts.length)return;
    this.sshHosts.append(this.node('h3','SSH 连接'));
    for(const host of hosts){
      const row=this.node('div',undefined,'account-bucket'),name=this.node('strong');name.textContent=host.label;
      const status=this.node('p',undefined,'account-muted'),labels={online:'可连接',offline:'连接不可用',checking:'正在重试连接…',unknown:'尚未检查',disabled:'已关闭'};
      status.textContent=this.text(labels[host.state]||labels.unknown);
      if(host.state==='offline'&&host.nextRetryAt)status.textContent+=' · '+this.text('下次自动重试：')+this.shortTime(host.nextRetryAt,true);
      if(typeof host.enabled==='boolean'&&host.identity){
        const label=this.node('label',undefined,'account-ssh-label'),toggle=this.node('input',undefined,'account-ssh-toggle');
        toggle.type='checkbox';toggle.setAttribute('role','switch');toggle.checked=host.enabled;
        toggle.disabled=this.busy||(!this.desktop&&this.value.canManageDesktop===false)||!['idle','complete','restored','failed'].includes(this.value.switch?.phase||'idle');
        toggle.onchange=()=>this.perform({action:'setSshEnabled',host:host.host,identity:host.identity,enabled:toggle.checked});
        label.append(name,toggle);row.append(label);
      }else row.append(name);
      row.append(status);
      if(host.enabled!==false){
        const retry=this.button('重试 SSH 连接',()=>this.perform({action:'retrySsh',host:host.host}));retry.disabled=this.busy||host.state==='checking';
        row.append(retry);
      }
      this.sshHosts.append(row);
    }
  }
  render(){
    const value=this.value;if(!value)return;
    this.renderGlobalReset();
    this.renderSshHosts();
    const external=value.management?.external===true,readOnlySnapshot=value.readOnlySnapshot===true;
    this.switchHint.hidden=external;
    this.switchHint.textContent=this.text(value.scope==='profile'?'此配置的账号与默认 Codex 独立；切换仅作用于此配置。':'此电脑的 Codex Desktop 与 CLI 共用接入；桌面运行时切换会重启桌面应用。');
    if(value.nativeCodexFiles){
      const hint=value.nativeLiveApi?'切换前需确认正常退出空闲的共享 CLI 服务，连接会断开。':'切换完成前请保持 Codex 关闭。';
      this.switchHint.textContent=this.text(value.nativeSwitchBlocker||hint);
    }
    this.toolsTitle.textContent=this.text(value.scope==='profile'?'账号提醒':'提醒与 Codex Desktop 更新');
    this.updates.hidden=value.scope==='profile';
    if(this.desktopSettings)this.desktopSettings.hidden=value.scope==='profile';
    if(this.recover)this.recover.hidden=external||(!this.canRecoverNative()&&(value.scope==='profile'||value.switch?.phase!=='interrupted'));
    this.tools.hidden=value.scope==='wsl';
    this.managementNotice.textContent=[value.scopeLabel,value.scope==='profile'?value.codexHome:'',this.text(value.management?.reason||'')].filter(Boolean).join(' · ');this.managementNotice.hidden=!external&&value.scope!=='profile';
    if(this.managementMode){this.managementMode.value=value.management?.mode||'auto';this.managementMode.disabled=this.busy||readOnlySnapshot;}
    const phase=value.switch?.phase||'idle',labels={idle:'请选择已保存的接入',preparing:'正在准备账号',stopping:'正在退出 Codex 桌面应用',applying:'正在应用接入配置',starting:'正在启动 Codex 桌面应用',verifying:'正在核验账号与桌面连接',authUnknown:'账号同步结果待核验',complete:'切换完成',restoring:'正在恢复原接入',restored:'已恢复原接入',failed:'切换未完成',interrupted:'需要在桌面端恢复原接入'};
    const switching=!['idle','complete','restored','failed'].includes(phase);
    const runtime=value.desktopRuntime||{};this.desktopRuntime.hidden=runtime.supported!==true||value.scope==='profile';
    const preparation=runtime.preparation||{};
    this.resumeRuntime=runtime.disabled===true&&runtime.liveRestore===true;
    this.runtimeStatus.textContent=this.text(runtime.error||runtime.statusText||(runtime.disabled?'桌面 App 接管已解除，不会自动重新准备连接。完全退出并重开 Codex 后生效。':({ready:'原生侧聊连接已准备好',checking:'正在自动检查原生侧聊连接',preparing:'正在自动准备原生侧聊连接',waiting:'等待桌面空闲后自动准备；现有聊天可继续使用',failed:'自动准备未完成，请重新准备连接'}[preparation.state])||(runtime.configured?'已保存原生连接设置；由网关启动 App 时生效。':'网关启动时会自动准备原生侧聊连接。')))+(preparation.reason?' · '+this.text(preparation.reason):'');
    const missingLauncher=preparation.launcherMissing===true&&!runtime.disabled&&!runtime.error;
    if(missingLauncher)this.runtimeStatus.textContent=this.text('本次 Codex 未加载接入组件，请核对桌面任务后初始化连接。')+
      (preparation.reason?' '+this.text(preparation.reason):'');
    const registration=runtime.launchRegistration;
    const registrationError=registration?.error||(registration?.state==='unchecked'?registration.lastError:null)||preparation.ordinaryLaunchError;
    this.runtimeRegistration.hidden=runtime.disabled===true||!registration&&!registrationError;
    this.runtimeRegistration.className=registrationError&&registration?.state!=='ready'?'error':'account-muted';
    this.runtimeRegistration.textContent=runtime.disabled===true?'':registration?.state==='ready'
      ?this.text(runtime.currentLaunch||preparation.state==='ready'?'普通启动自动接入已登记。':'普通启动自动接入已登记；下次启动 Codex 时生效。')
      :registrationError?this.text(preparation.state==='ready'?'当前连接可用，但普通启动自动接入尚未就绪。':'普通启动自动接入尚未就绪。')+' '+this.text(registrationError)
      :this.text('正在核验普通启动自动接入。');
    if(runtime.disabled!==true&&runtime.currentLaunch&&!missingLauncher){
      const loaded=({loaded:'本次 Codex 已加载接入组件。','not-loaded':'接入组件尚未加载；下次启动 Codex 时生效。',starting:'正在加载 Codex 接入组件。',unavailable:'本次 Codex 接入尚未核验，请检查连接状态。'})[runtime.currentLaunch.state];
      if(loaded){this.runtimeRegistration.hidden=false;this.runtimeRegistration.textContent+=' '+this.text(loaded);}
    }
    const blocked=this.busy||switching||(runtime.localDesktop===true?!this.desktop||runtime.canManage!==true:readOnlySnapshot||(!this.desktop&&value.canManageDesktop===false));
    const repair=registrationError||registration?.state==='failed'||runtime.currentLaunch?.state==='not-loaded';
    this.initializeRuntime.textContent=this.text(runtime.disabled?'重新启用原生连接':repair&&preparation.state==='ready'?'修复自动接入':'重新准备连接');
    this.initializeRuntime.hidden=runtime.initializationSupported===false||!runtime.disabled&&!runtime.error&&preparation.state==='ready'&&!repair;
    this.initializeRuntime.disabled=blocked||this.initializeRuntime.hidden||(!runtime.disabled&&['preparing','checking','waiting'].includes(preparation.state));
    this.forceInitializeRuntime.hidden=runtime.initializationSupported===false||(runtime.localDesktop===true?!runtime.initializationConfirmation?.token:runtime.disabled===true||preparation.state==='ready'||!(value.switch?.operation==='desktopRuntime'&&phase==='failed'&&value.switch?.taskStateUnavailable===true||preparation.state==='waiting'&&preparation.taskStateUnavailable===true));
    this.forceInitializeRuntime.textContent=this.text(runtime.localDesktop===true?'确认正常退出并初始化':'强制继续初始化');
    this.forceInitializeRuntime.disabled=blocked||this.forceInitializeRuntime.hidden;
    this.releaseRuntime.hidden=runtime.releaseSupported!==true||runtime.disabled===true||runtime.configured!==true;
    this.releaseRuntime.disabled=blocked;
    const resetAccount=this.accountRows().find(row=>row.id===this.resetAccountId);
    if(this.resetDialog?.open&&(switching||!resetAccount||this.resetAccountKey&&this.resetAccountKey!==resetAccount.accountKey))this.resetDialog.close();
    this.status.textContent=this.text(labels[phase]||phase)+(value.switch?.error?' · '+this.text(value.switch.error):'');
    if(value.switch?.operation==='desktopRuntime'){
      const runtimeLabels={preparing:'正在准备原生连接',applying:'正在保存原生连接设置',verifying:'正在核验原生连接',complete:'原生连接初始化完成',failed:'原生连接初始化未完成'};
      this.status.textContent=this.text(runtimeLabels[phase]||labels[phase]||phase)+(value.switch.error?' · '+this.text(value.switch.error):'');
    }
    if(value.switch?.cliSync?.status==='verified')this.status.textContent+=' · '+this.text('本机 CLI 已核验');
    else if(value.switch?.cliSync?.status==='failed')this.status.textContent+=' · '+this.text('桌面已切换；本机 CLI 核验失败：')+this.text(value.switch.cliSync.error||'请检查接入');
    else if(value.switch?.cliSync?.status==='shared-config-unverified')this.status.textContent+=' · '+this.text('共享配置已变更，本机 CLI 尚未核验');
    this.status.hidden=!value.switch?.error&&(['complete','restored'].includes(phase)||(phase==='idle'&&value.current?.status==='ready'));
    const current=value.current;(this.currentLabel||this.current).textContent=this.text('当前接入：')+(current?.status==='ready'?(current.kind==='signedOut'?this.text('Codex 未登录'):current.name+(current.id||current.kind==='external'?'':this.text('（未保存到列表）'))):this.text(current?.status==='checking'?'正在识别…':'暂未识别'));
    const configured=this.hasNativeTicket()&&(value.nativeLiveApi?value.accounts.find(row=>row.nativeSelected):this.archiveRow(value.activeId));
    if(configured)(this.currentLabel||this.current).textContent=this.text('当前配置：')+configured.name;
    if(this.saveCurrent){
      const canSave=!external&&!value.readOnly&&!readOnlySnapshot&&!!value.managementRevision&&current?.status==='ready';
      this.saveCurrent.hidden=!canSave||!['api','chatgpt'].includes(current.kind)||!!current.id||!!value.activeId;
      this.saveLogin.hidden=!canSave||current.kind!=='api'||!value.loginAccount?.transient||!value.loginAccount.accountKey;
      this.saveLogin.disabled=this.saveCurrent.disabled=this.busy||switching||['starting','waiting'].includes(value.enrollment?.phase);
    }
    this.currentReset.hidden=!this.onReset||current?.kind!=='chatgpt'||!!value.activeId;this.currentReset.disabled=this.busy||switching||readOnlySnapshot;
    this.blocked.replaceChildren();for(const row of value.blockers||[]){const line=this.node('p');line.textContent=this.text(({approval:'待确认',running:'运行中',queued:'排队中',unknown:'发送结果未确认'})[row.reason]||'运行中')+' · '+row.title;if(row.reason==='unknown'&&row.submissionId){
      const ignore=this.button('忽略',()=>{if(window.confirm(this.text('忽略只会移除未确认提示，不会撤回或重发消息。请先检查聊天记录。')))return this.perform({action:'ignoreSubmission',threadId:row.id,submissionId:row.submissionId,host:row.host||'local'});});
      ignore.disabled=this.busy||switching||readOnlySnapshot;line.append(ignore);
    }this.blocked.append(line);}
    this.refreshButton.disabled=this.loading;this.renderTools();const cards=[];
    if(!this.accountRows().length&&!external)cards.push(this.node('p','尚未添加账号。请在电脑端添加官方账号或自定义 API。'));
    for(const row of [...this.accountRows()].sort((a,b)=>Number(b.id===value.loginAccount?.id)-Number(a.id===value.loginAccount?.id)||Number(b.id===value.activeId)-Number(a.id===value.activeId))){
      const card=this.node('section',undefined,'account-bucket'),active=value.nativeLiveApi?row.nativeSelected===true:value.activeId===row.id;card.accountRowId=row.id;
      if(active)card.classList.add('is-current');
      const actions=this.node('div',undefined,'accounts-card-footer');
      const identity=this.node('div',undefined,'accounts-identity'),name=this.node('div',undefined,'accounts-name');
      const heading=this.node('h3');heading.textContent=row.nativeAccount?this.text(row.name):row.name;const title=this.node('div',undefined,'accounts-name-heading');title.append(heading);
      if(row.quotaNumber)title.append(this.node('span',QuotaDisplay.accountNumber(row),'accounts-plan'));
      if(row.id===value.loginAccount?.id)title.append(this.node('span','已登录','accounts-plan'));
      if(row.kind==='chatgpt'){
        identity.classList.add('accounts-official');
        if(row.details?.usage?.planType||row.planType)title.append(this.node('span',row.details?.usage?.planType||row.planType,'accounts-plan'));
      }
      const detail=row.kind==='chatgpt'?(row.email||this.text('官方 ChatGPT 账号')):[row.baseUrl||row.provider,row.model].filter(Boolean).join(' · ');
      name.append(title,this.node('p',detail,'account-muted'));
      if(row.kind==='chatgpt')this.accountSubscription(name,row);
      identity.append(name);this.accountUsage(identity,row,title);card.append(identity);
      if(row.kind==='chatgpt')this.accountReset(card,row,switching);
      if(this.desktop&&row.transient&&this.saveLogin&&!this.saveLogin.hidden&&row.id===value.loginAccount.id)actions.append(this.saveLogin);
      if(!row.transient){
        const verifyAuth=value.switch?.operation==='cliAuth'&&phase==='authUnknown'&&value.switch.targetId===row.id;
        const choose=this.button(verifyAuth?'核验账号同步':active?'当前接入':'切换到此接入',()=>this.choose(row));
        choose.disabled=this.busy||switching&&!verifyAuth||active||external||(readOnlySnapshot&&!this.canSelectNative(row))||(!this.desktop&&value.canSwitch===false);
        actions.append(choose);
      }

      if(this.cliAccess&&row.kind==='api'&&!row.transient){
        if(!active){const edit=this.button('修改',()=>{this.apiDetails.open=true;this.cliAccess.edit('codex',row);});edit.disabled=this.busy||switching||readOnlySnapshot||this.cliAccess.busy;actions.append(edit);}
        for(const [label,action] of [['查看上游模型','models'],['测试模型接口','test']]){const probe=this.button(label,()=>{this.apiDetails.open=true;return this.cliAccess.probe(row,action);});probe.disabled=this.busy||switching||readOnlySnapshot||this.cliAccess.busy;actions.append(probe);}
      }
      if(this.desktop&&!row.transient){
        const rowWritable=!readOnlySnapshot||this.isEditableArchiveRow(row,value);
        const edit=this.button(row.kind==='chatgpt'?'重新登录':'修改',()=>{this.resetForm();this.editId=row.id;this.addDetails.open=true;this.name.input.value=row.name;this.kind.value=row.kind;this.kind.disabled=true;this.kind.onchange();this.url.input.value=row.baseUrl||'';this.model.input.value=row.model||'';this.key.input.value='';this.name.input.focus();});
        edit.hidden=active||row.kind==='api'&&!!this.cliAccess;edit.disabled=this.busy||switching||active||!rowWritable;
        const rename=this.button('重命名',()=>{this.renameId=row.id;this.renameName.input.value=row.name;this.renameForm.hidden=false;this.renameName.input.focus();});rename.disabled=this.busy||switching||!rowWritable;
        const remove=this.button('删除',()=>{if(window.confirm(this.text('删除此账号档案？')+'\n'+row.name))return this.perform({action:'delete',id:row.id});});remove.hidden=active;remove.disabled=this.busy||switching||active||!rowWritable;
        actions.append(edit,rename,remove);
      }
      card.append(actions);this.accountActions(card,row,actions);
      if(row.kind==='chatgpt')actions.append(this.accountUsageControls(row));
      if(row.kind==='api'&&value.apiBalance)actions.append(this.button('查看剩余额度',()=>{
        this.balanceDialog=QuotaDisplay.openBalance(
          refresh=>this.request({action:'account',operation:'balance',id:row.id,refresh}),()=>this.visible());
      }));
      cards.push(card);
    }
    if(!this.desktop&&!readOnlySnapshot&&value.canSwitch===false&&!external)cards.push(this.node('p','免密访问不能切换账号，请在桌面端操作'));
    this.reconcileRows(cards);
    if(this.quotaNotice&&value)QuotaDisplay.revealNotice(this,this.accountRows());
    if(this.desktop){
      const apiArchiveEditable=this.hasApiArchive(value),formReadOnly=readOnlySnapshot&&!apiArchiveEditable;
      const renameReadOnly=readOnlySnapshot&&!(apiArchiveEditable&&this.archiveRow(this.renameId,value));
      for(const option of this.kind.options||[])if(option.value==='chatgpt')option.disabled=readOnlySnapshot&&apiArchiveEditable;
      if(readOnlySnapshot&&apiArchiveEditable&&this.kind.value!=='api'){this.kind.value='api';this.kind.onchange?.();}
      const scanDisabled=this.busy||switching||(readOnlySnapshot&&!this.hasArchiveScan());
      if(this.desktopProgram)this.desktopProgram.update();
      else this.scanDesktop.disabled=this.saveDesktop.disabled=this.executable.input.disabled=this.busy||switching||readOnlySnapshot;
      this.renameSave.disabled=this.busy||switching||renameReadOnly;this.scanButton.disabled=scanDisabled;this.modelsButton.disabled=this.busy||switching||formReadOnly||!!this.apiEditor?.draftLoading;this.submit.disabled=this.busy||switching||formReadOnly||!!this.apiEditor?.draftLoading;
      this.scanSource.input.disabled=scanDisabled;this.scanChoice.disabled=scanDisabled;this.renameName.input.disabled=renameReadOnly;
      this.name.input.disabled=formReadOnly;this.kind.disabled=formReadOnly||(readOnlySnapshot&&apiArchiveEditable)||!!this.importId||this.editId!==null;this.url.input.disabled=formReadOnly||!!this.importId;this.key.input.disabled=formReadOnly||!!this.importId;this.model.input.disabled=formReadOnly;
      const candidates=this.scanCandidates();this.scanChoice.replaceChildren();this.scanChoice.hidden=candidates.length<2;
      const choose=this.node('option','选择要保存的配置');choose.value='';this.scanChoice.append(choose);
      for(const row of candidates){const option=this.node('option');option.value=row.id;option.textContent=row.name;this.scanChoice.append(option);}this.scanChoice.value=this.scanSelection||'';
      this.saveScanButton.disabled=scanDisabled||!candidates.some(row=>row.id===this.scanSelection);
      this.scanSource.input.placeholder=value.codexHome||this.configurationPlaceholder||this.text('留空使用当前 Codex 数据目录');this.scanRows.replaceChildren();
      if(value.discovery){const scan=value.discovery;const source=this.node('p',undefined,'account-muted');source.textContent=scan.source||'';this.scanRows.append(source);
        if(scan.notice)this.scanRows.append(this.node('p',scan.notice,'account-muted'));
        if(!scan.candidates.length)this.scanRows.append(this.node('p','没有发现可导入的账号或 API 配置。'));
        for(const row of scan.candidates){const card=this.node('section',undefined,'account-bucket'),heading=this.node('h3');heading.textContent=row.name;
          const detail=this.node('p',undefined,'account-muted');detail.textContent=row.email||[row.baseUrl,row.model].filter(Boolean).join(' · ');card.append(heading,detail);
          if(row.reason)card.append(this.node('p',row.reason,'account-muted'));
          const button=this.button(row.imported?'已导入':row.kind==='api'?'选择并导入':'导入账号',()=>this.importCandidate(row));button.disabled=scanDisabled||row.imported||!row.canImport||(readOnlySnapshot&&row.kind!=='api');
          card.append(button);this.scanRows.append(card);}
      }
      if(!this.desktopProgram&&document.activeElement!==this.executable.input&&!this.executable.input.value)this.executable.input.value=value.desktopExecutable||'';
      const nativeRecovery=this.canRecoverNative();
      this.recover.disabled=this.busy||external||(readOnlySnapshot&&!nativeRecovery)||phase!=='interrupted';
      this.recover.textContent=this.text(nativeRecovery?'核对上次切换':'恢复原接入');
      this.submit.disabled=this.busy||switching||formReadOnly||!!this.apiEditor?.draftLoading||['starting','waiting'].includes(value.enrollment?.phase);
      this.loginBox.replaceChildren();const login=value.enrollment;
      if(login){
        this.loginBox.append(this.node('p',({starting:'正在准备登录',waiting:'请在此电脑的浏览器完成官方登录',complete:'账号已添加',failed:'登录未完成，请重新添加'})[login.phase]||''));
        if(['starting','waiting'].includes(login.phase)){
          const actions=this.node('div',undefined,'account-actions');
          if(login.phase==='waiting'&&login.authUrl){actions.append(this.button('打开官方登录',()=>this.perform({action:'openLogin'})));}
          actions.append(this.button('取消登录',()=>this.perform({action:'cancelLogin'})));
          this.loginBox.append(actions);
        }
      }
    }
  }
}
