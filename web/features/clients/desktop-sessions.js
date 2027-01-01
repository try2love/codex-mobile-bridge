'use strict';
// Desktop providers use the same conversation, composer and workspace presentation as Codex.
class DesktopSessionsView {
  constructor({root,select,request,notify,onSelect,csrf,onUnauthorized,manageUpdate,pinPreferences=null,onSessionMenu=null,onOpenSessionMenu=null}) {
    Object.assign(this,{root,select,request,notify,onSelect,csrf,onUnauthorized,manageUpdate,pinPreferences,onSessionMenu,onOpenSessionMenu});this.provider='codex';this.generation=0;this.detailRevision=0;this.modelSelectionRevision=0;this.drafts=new Map();this.provisionalDrafts=new Map();this.accountDrafts=new Map();this.skillSelections=new Map();this.composerDrafts=typeof ComposerDrafts==='function'?new ComposerDrafts():null;this.draftGateway='';this.draftScope=null;this.draftTouched=false;this.restoringDraft=false;this.pending=new Map();this.rows=[];this.messageNodes=new Map();this.providerViews=new Map();this.detailCache=new Map();this.activity=new SessionActivity({key:'bridge-desktop-session-activity'});try{this.collapsedGroups=new Set(JSON.parse(localStorage.getItem('bridge-desktop-session-groups')||'[]'));}catch{this.collapsedGroups=new Set();}
    this.readTasks=new Map();this.readEpoch=0;this.providerReadEpochs=new Map();this.listPrefetchAt=new Map();this.detailCacheSizes=new Map();this.detailCacheBytes=0;this.modelDialog=null;this.pendingWrites=new Set();this.busy=false;this.stopping=false;this.queued=[];this.queuedStamp='';this.statusKey='';this.mermaidScope=window.BridgeMermaidCards?.createScope();
    this.listCacheIdentity='';this.listCacheHost='';this.modelCatalogs=new Map();this.quotaHistory=QuotaDisplay.cache();this.nativeCommands=new Map();this.nativeCommandsLoading=new Map();
    this.liveVisits=new Map();
    this.approvalReceipts=new ChatApprovalUI.Receipts();
    this.container=this.node('section','desktop-sessions');root.append(this.container);this.container.hidden=true;
    this.list=this.node('aside','ds-list');this.main=this.node('main','ds-main');this.container.append(this.list,this.main);
    this.search=this.node('input','search');this.search.placeholder=BridgeI18n.t('搜索');this.label(this.search,'搜索聊天或项目');this.search.oninput=()=>this.renderList();
    const filters=this.node('div','list-filters');const display=this.node('label','list-mode');display.append(this.translated('span','显示方式'));this.listMode=this.node('select');this.label(this.listMode,'聊天列表显示方式');for(const [id,title] of [['recent','最近交互'],['project','按项目']])this.listMode.add(new Option(BridgeI18n.t(title),id));this.listMode.onchange=()=>{window.BridgeDisplayPreferences?.saveList(this.provider,'mode',this.listMode.value);this.renderList();};display.append(this.listMode);
    this.surface=this.node('select','ds-surface');this.label(this.surface,'会话类型');this.surface.add(new Option(BridgeI18n.t('全部会话'),'all'));this.surface.value='all';this.surfaceSelection='all';this.surface.hidden=true;this.surface.onchange=()=>{this.surfaceSelection=this.surface.value;window.BridgeDisplayPreferences?.saveList(this.provider,'source',this.surfaceSelection);this.renderList();};const archive=this.node('label','archive');this.archived=this.node('input');this.archived.type='checkbox';this.archived.onchange=()=>this.renderList();archive.append(this.archived,this.translated('span','已归档'));filters.append(this.surface,display,archive);
    this.listStatus=this.node('p','muted ds-list-status');this.listStatus.setAttribute('role','status');this.connectionRetry=this.button('重试连接',async()=>{const provider=this.provider;if(this.retryingClient||!this.retryClient)return;this.retryingClient=provider;this.renderConnectionStatus();try{await this.retryClient(provider);}finally{this.retryingClient=null;this.renderConnectionStatus();}});this.connectionRetry.hidden=true;
    this.connectionInitialize=this.button('初始化连接',async()=>{const provider=this.provider;if(this.initializingClient||!this.initializeClient)return;this.initializingClient=provider;this.renderConnectionStatus();try{await this.initializeClient(provider);}finally{this.initializingClient=null;this.renderConnectionStatus();}});this.connectionInitialize.hidden=true;
    this.connectionReconnect=this.button('重新连接',async()=>{const provider=this.provider;if(this.reconnectingClient||!this.reconnectClient)return;this.reconnectingClient=provider;this.renderConnectionStatus();try{await this.reconnectClient(provider);}finally{this.reconnectingClient=null;this.renderConnectionStatus();}});this.connectionReconnect.hidden=true;
    this.connectionNotice=this.node('p','muted');this.connectionNotice.hidden=true;this.connectionRefresh=this.button('刷新状态',async()=>{if(this.refreshingClient||!this.refreshClients)return;this.refreshingClient=true;this.renderConnectionStatus();try{await this.refreshClients();}finally{this.refreshingClient=false;this.renderConnectionStatus();}});this.connectionRefresh.hidden=true;this.rowsRoot=this.node('div','sessions');const toolbar=this.node('div','chat-list-toolbar');toolbar.append(this.search,filters);this.list.append(toolbar,this.listStatus,this.connectionNotice,this.connectionRetry,this.connectionReconnect,this.connectionInitialize,this.connectionRefresh,this.rowsRoot);if(typeof bindChatListToolbar==='function')bindChatListToolbar(toolbar);
    this.welcome=this.node('div','welcome ds-welcome');const logo=this.node('img','mark large');logo.src=(window.BridgeRelayBase||'')+'/icon-ui.png';logo.dataset.iconLight=(window.BridgeRelayBase||'')+'/icon-ui.png';logo.dataset.iconDark=(window.BridgeRelayBase||'')+'/icon-ui-dark.png';window.BridgeBrandIcons?.apply(logo);logo.alt='';logo.width=72;logo.height=72;this.welcome.append(logo,this.translated('h1','从一条聊天继续'),this.translated('p','选择电脑上的聊天，查看进度或发送消息。','muted'));
    this.conversation=this.node('section','ds-conversation chat');this.conversation.hidden=true;this.main.append(this.welcome,this.conversation);
    this.back=this.iconButton('返回聊天列表','m15 5-7 7 7 7',()=>this.state?.sideChatParent&&this.workbench.back()||this.backToList());this.back.classList.add('ds-back');
    this.clientIcon=this.node('span','client-icon');const info=this.node('div','chat-info');this.title=this.node('span','ds-title');this.titleButton=this.button('',()=>this.chatDetails());this.titleButton.className='chat-title-button';this.label(this.titleButton,'查看聊天详情');this.titleButton.append(this.title);info.append(this.titleButton);
    this.status=this.node('span','status');this.status.setAttribute('role','status');this.activeTasksButton=this.button('',()=>this.workbench?.agents?.());this.activeTasksButton.className='tool-button ds-active-tasks';this.activeTasksButton.hidden=true;const settings=this.iconButton('设置','M5 12h.01M12 12h.01M19 12h.01',()=>{document.getElementById('appearance-dialog')?.showModal();window.loadNotificationDefaults?.();});settings.className='ds-settings appearance-button';settings.setAttribute('data-open-appearance','');
    this.documentsButton=this.iconButton('会话文档','M6 3h8l5 5v13H5V3h1M14 3v6h5M9 13h6M9 17h4',()=>DesktopReview.documents(this));
    this.documentsButton.classList.add('ds-documents');this.documentsButton.hidden=true;
    const head=this.node('header','ds-head chat-head');
    this.messages=this.node('div','ds-messages timeline');this.messages.tabIndex=-1;this.progress=this.node('div','working');this.progress.hidden=true;this.requests=this.node('div','ds-requests');this.notice=this.node('p','notice');this.notice.hidden=true;dismissibleChatNotice(this.notice,()=>this.writeScope());this.resumeButton=this.button('继续会话',()=>this.continueChat());this.resumeButton.hidden=true;
    head.append(this.back,this.clientIcon,info,this.status,this.resumeButton,this.activeTasksButton,this.documentsButton,settings);
    this.messageList=this.node('div');this.messages.append(this.messageList);
    this.messages.addEventListener('click',event=>{
      const control=event.target?.closest?.('.chat-turn-completion:not(:disabled)');
      const activity=control||event.target?.closest?.('summary')?.closest?.('.activity');
      if(!activity||this.messageNode(activity.dataset.key)!==activity)return;
      this.reading={top:this.messages.scrollTop,following:false,anchor:{key:activity.dataset.key,offset:activity.getBoundingClientRect().top-this.messages.getBoundingClientRect().top}};
      const target=this.readingTarget();if(target)target.reading=this.reading;
    },true);
    observeChatViewport(this.messages,this.messageList,()=>this.rememberReading(),()=>{
      const compact=(this.conversation.clientWidth||this.messages.clientWidth)<=720;
      if(this.messages.clientWidth&&compact!==this.compact){this.compact=compact;this.renderMessages(this.lastMessages||[]);this.syncTimeline?.sync.refreshRunning?.();}
      this.restoreReading();
      if(this.resumeAttempt&&!this.resumeAttempt.timer&&!this.workbench?.isFileVisible)this.checkResume(this.resumeAttempt);
    });
    this.readRetry=this.button('重试读取',async()=>{
      if(this.readRetry.disabled||!this.sid)return;
      this.readRetry.disabled=true;
      try{await this.open(this.sid);}finally{this.readRetry.disabled=false;}
    });
    this.form=this.node('form','ds-composer composer');this.tools=this.node('div','composer-tools');this.modelButton=this.button('',()=>this.models());this.modelButton.className='tool-button ds-model';this.modelName=this.translated('span','模型','ds-model-name');this.modelEffort=this.node('span','ds-model-effort');this.modelButton.append(this.modelName,this.modelEffort);this.quotaButton=QuotaDisplay.tool(()=>this.quota());
    this.skillsButton=this.button('Skill',()=>this.skills());this.skillsButton.className='tool-button';this.skillsButton.hidden=true;this.permissionsButton=this.button('权限',()=>this.permissions());this.permissionsButton.className='tool-button ds-permissions';this.permissionsButton.hidden=true;
    this.contextUsage=new ContextUsageControl({onCompact:async()=>{const result=await this.mutate('compact',{});if(result)this.notify(BridgeI18n.t(result.message||'已提交上下文压缩'));return !!result;}});this.contextButton=this.contextUsage.button;this.contextButton.classList.add('ds-context');this.contextRing=this.contextUsage.ring;this.tools.append(this.modelButton,this.skillsButton,this.permissionsButton,this.contextButton);
    this.composerBody=this.node('div','ds-composer-body');this.skillPills=this.node('div','skill-pills');this.attachmentList=this.node('div','attachment-list');this.attachmentList.hidden=true;this.attachmentInput=this.node('input');this.attachmentInput.type='file';this.attachmentInput.multiple=true;this.attachmentInput.accept='image/png,image/jpeg,image/gif,image/webp';this.attachmentInput.hidden=true;this.attachButton=this.iconButton('添加文件或图片','m8 12 6-6a3.5 3.5 0 0 1 5 5l-8 8a5 5 0 0 1-7-7l8-8m-6 10 7-7',()=>{});this.attachButton.className='attach-button';this.error=this.node('div','error');this.error.setAttribute('role','alert');this.manageMessages=this.button('消息管理',()=>this.onManageMessages?.());this.manageMessages.className='plain';this.manageMessages.hidden=true;this.input=this.node('textarea');this.input.rows=1;this.input.maxLength=100000;this.input.placeholder=BridgeI18n.t('继续这条聊天…');this.label(this.input,'消息内容');this.input.oninput=()=>{this.draftTouched=true;this.saveDraft();this.syncDraftSend();};this.input.addEventListener('keyup',()=>this.saveDraft());this.input.addEventListener('click',()=>this.saveDraft());
    this.mode=this.node('select');this.label(this.mode,'发送方式');for(const [id,title] of [['send','发送新消息'],['queue','完成后发送'],['steer','补充当前任务']])this.mode.add(new Option(BridgeI18n.t(title),id));
    this.workMode=this.node('select','work-mode-select');this.label(this.workMode,'工作模式');for(const [id,title] of [['default','普通模式'],['plan','计划模式'],['goal','目标模式']])this.workMode.add(new Option(BridgeI18n.t(title),id));
    this.modeHint=this.node('p','muted work-mode-hint');this.goalRoot=this.node('section','goal-card');this.goalToggle=this.button('目标状态',()=>{});this.goalToggle.hidden=true;this.tools.append(this.goalToggle);
    this.workModes=new WorkModes({select:this.workMode,hint:this.modeHint,goalRoot:this.goalRoot,goalToggle:this.goalToggle,newId:()=>this.requestId(),onCancel:payload=>this.goalAction('clear',payload),onStatus:payload=>this.goalAction(payload.status==='paused'?'pause':'resume',payload),onEdit:payload=>this.goalAction('edit',payload)});
    this.send=this.button('发送 ↑',()=>{});this.send.className='primary';this.send.type='submit';this.stop=this.button('■ 停止',()=>this.mutate('stop',this.state?.stopTarget||{}));this.stop.className='stop';this.stop.hidden=true;
    const actions=this.node('div','ds-actions compose-bottom'),sendActions=this.node('div','compose-actions');sendActions.append(this.stop,this.send);actions.append(this.attachButton,this.attachmentInput,this.mode,this.workMode,sendActions);this.composerBody.append(this.skillPills,this.attachmentList,this.error,this.manageMessages,this.input,this.modeHint,actions);this.queuedStrip=this.node('div','queue-card ds-queued-strip');this.queuedStrip.hidden=true;this.liveProgressStrip=this.node('section','ds-live-progress');this.liveProgressStrip.hidden=true;this.liveProgressStamp='';this.form.append(this.tools,this.queuedStrip,this.composerBody);this.form.onsubmit=e=>{e.preventDefault();return this.submit();};
    this.quotes=typeof ComposerQuotes==='function'?new ComposerQuotes({messages:this.messages,input:this.input,container:this.composerBody,canQuote:()=>!!this.state,scope:()=>this.sid&&this.provider!=='codex'&&this.draftScope?.gateway===this.draftGateway&&this.draftScope?.provider===this.provider&&this.draftScope?.session===this.sid?this.draftScope:null,onChange:()=>{this.draftTouched=true;this.saveDraft();this.toolbar?.saveOfflineDraft?.();this.syncDraftSend();},onError:text=>{this.error.textContent=text;},onPrompt:text=>{const start=this.input.selectionStart,end=this.input.selectionEnd;this.input.value+=(this.input.value?'\n\n':'')+text;this.input.setSelectionRange(start,end);this.input.oninput();this.toolbar.setCollapsed(false);this.resizeInput();},translate:text=>BridgeI18n.t(text)}):null;
    this.attachments=new ChatAttachments({root:this.attachmentList,button:this.attachButton,anchor:()=>this.toolbar.anchor('attachments'),menuChoices:()=>this.toolbar.addChoices(),canReference:()=>this.canReference(),input:this.attachmentInput,canUpload:()=>this.state?.capabilities?.attachments===true,chooseReference:()=>this.state?.capabilities?.projectReferences===true&&window.BridgeFileActions.pickReference(this.workbench),paste:this.input,drop:this.form,onChange:()=>this.updateComposer(),upload:(key,id,file)=>this.uploadAttachment(key,id,file),preview:(key,id)=>this.attachmentUrl(key,id,'preview'),thumbnail:async(key,id,file)=>{const image=await this.attachments.thumbnailBlob(file);return this.uploadBinary(this.attachmentUrl(key,id,'thumb')+'&width='+image.width+'&height='+image.height,image.data,image.mime);}});
    const addAttachments=this.attachments.add.bind(this.attachments);this.attachments.add=files=>{if(!this.attachments.key||this.attachments.locked)return;if(this.overRequestLimit([...this.attachments.rows,...files])){this.attachments.error=this.requestLimitMessage();this.attachments.render();return;}if(this.state?.capabilities?.uploadFiles!==true&&(ClientIdentity.family(this.provider)!=='claude'||this.state?.backend!=='cli')){if(files.some(file=>!file.type?.startsWith('image/'))){this.attachments.error='此应用的消息附件仅支持图片；其他文件请使用文件传输。';this.attachments.render();return;}}addAttachments(files);};
    this.conversation.append(head,this.notice,this.messages,this.requests,this.goalRoot,this.liveProgressStrip,this.form);this.workbench=new Workbench({chat:this.conversation,request,csrf,notify,onUnauthorized,composer:this.input,onReference:()=>this.resizeInput()});
    this.workbench.openChat=(...args)=>this.openWorkbenchChat(...args);
    this.workbench.createSideQuestion=(...args)=>this.createSideQuestion(...args);
    this.workbench.quoteMessage=(text,source,target)=>{if(target.provider===this.provider&&target.id===this.sid&&target.host==='local')this.quotes?.add(text,source);};select.onchange=()=>this.choose(select.value);this.workbench.attachReference=info=>this.state?.capabilities?.projectReferences===true&&this.attachments.addReference(info);
    document.addEventListener('bridge-language',()=>this.relabel());
    const resume=()=>{if(document.hidden)this.listSync.reset();else this.prefetchLists();};
    const wakeResume=()=>{
      if(this.launch)this.checkRuntime(this.launch);
      const attempt=this.resumeAttempt;if(!attempt)return;
      clearTimeout(attempt.timer);attempt.timer=null;
      if(attempt.controller){attempt.wake=true;attempt.controller.abort();}
      else this.checkResume(attempt);
    };
    document.addEventListener('visibilitychange',()=>{wakeResume();resume();});
    window.addEventListener('focus',resume);
    for(const event of ['offline','online','bridge-channel-changed','pageshow'])window.addEventListener(event,wakeResume);
    window.addEventListener('bridge-chat-foreground',()=>{if(this.launch)this.checkRuntime(this.launch);});
    window.addEventListener('pagehide',()=>this.saveDraft());
    this.workbench.stopTask=(session,taskId)=>session.provider===this.provider&&session.id===this.sid?this.mutate('stop-task',{taskId}):null;
    this.appearanceObserver=new MutationObserver(()=>{this.renderMessages(this.lastMessages||[]);this.workbench.setThumbnails(document.documentElement.dataset.showFileThumbnails==='true');});this.appearanceObserver.observe(document.documentElement,{attributes:true,attributeFilter:['data-show-reasoning','data-show-process','data-show-tool-images','data-show-file-thumbnails']});
    const listRegion=this.node('div','session-list-region');this.listHint=this.button('',()=>{});this.listHint.className='list-sync';this.listHint.hidden=true;this.listHint.setAttribute('aria-live','polite');listRegion.append(this.rowsRoot,this.listHint);this.list.append(listRegion);
    this.listSync=new ListSync({root:this.rowsRoot,status:this.listHint,refresh:()=>this.refreshList(),visible:()=>!this.root.hidden&&!this.container.hidden&&this.list.getBoundingClientRect().width>0,ready:()=>document.activeElement!==this.search});
    this.rowsRoot.addEventListener('scroll',()=>this.saveListSnapshot(this.provider),{passive:true});
    this.commands=typeof ComposerCommands==='function'?new ComposerCommands({input:this.input,
      scope:()=>this.isChatOpen&&this.sid?JSON.stringify([this.provider,this.sid,this.generation,this.draftGateway,this.draftScope?.account]):null,
      actions:name=>this.buildCommandActions(name),
      onQuery:()=>{if(this.state?.capabilities?.slashCommands===true)this.ensureNativeCommands();},
      lookup:async()=>{
        const key=this.nativeCommandKey();
        if(!key||this.nativeCommands.has(key)||!this.canMutate()||this.busy||this.toolbar.localCompose)return true;
        const catalog=await this.ensureNativeCommands();
        return !!catalog&&key===this.nativeCommandKey()&&this.canMutate()&&!this.toolbar.localCompose;
      },
      onError:text=>this.notify(text)}):null;
    this.toolbar=new ComposerToolbar({form:this.form,tools:this.tools,bottom:actions,actions:sendActions,input:this.input,body:this.composerBody,hint:this.modeHint,onPreferenceChange:()=>this.syncWorkModes(),sendState:()=>({running:this.state?.status==='active'||this.state?.capabilities?.stop===true&&this.hasPendingWrite('send'),hasDraft:!!this.input.value.trim()||this.attachments.rows.length>0||!!this.quotes?.quotes.length,pending:!!this.busy,sending:this.sendingHere()}),workMode:this.workMode,controls:{model:this.modelButton,quota:this.quotaButton,skills:this.skillsButton,permissions:this.permissionsButton,context:this.contextButton,attachments:this.attachButton,sendMode:this.mode}});
    this.toolbar.bindPredictions?.({
      context:settings=>this.suggestionContext(settings),
      catalog:()=>this.suggestionModels(),
      readPrompt:(body,signal,current)=>this.request('/api/suggestion-prompt',body,signal,current,true,undefined,{optional:true}),
      request:({path,turn,token,generate,options},signal)=>this.request(path,
        {sessionId:this.sid,sourceTurnId:turn,predictionId:token,generate,...(options?{options}:{})},signal,
        ()=>!signal.aborted&&this.state?.composerPrediction?.id===token,true,undefined,{optional:true}),
      notify:text=>this.notify(text),
    });
    this.offlineDraft={read:()=>this.draftFields(),restore:fields=>this.restoreOfflineDraft(fields)};
    this.attachments.onDraftChange=()=>this.toolbar.saveOfflineDraft?.();
    this.workModes.onRender=()=>this.toolbar.requestSync();
    const updateOfflineReads=event=>{
      const reads=window.BridgeOfflineReads;reads?.draw?.();
      if(!reads||!this.isChatOpen)return;
      const route=this.offlineRoute();
      // 自己写回的上下文也会派发 bridge-offline-composer-change：内容没变（同路由同快照）就不重渲染。
      if(event?.type==='bridge-offline-composer-change'){
        const snapshot=JSON.stringify([route,reads.snapshot(route,this.contextAccount)]);
        if(!reads.sameRoute(route,event.detail?.route)||snapshot===this.offlineReadSnapshot)return;
        this.offlineReadSnapshot=snapshot;
      }
      if(reads.active()){
        this.modelDialog?.close();this.quotaDialog?.close();
      }else if(this.contextUsage.state?.readOnlyPreview)this.contextUsage.dialog?.close();
      this.modelButton.disabled=!reads.active()&&(!this.canMutate()||!!this.busy||this.state?.capabilities?.models!==true);
      this.renderContext();this.renderQuotaTool();this.toolbar?.requestSync();
    };
    const connectionChanged=()=>{updateOfflineReads();if(window.BridgeOfflineReads?.active())void window.BridgeOfflineReads.load(this.offlineRoute());};
    window.addEventListener('bridge-offline-composer-change',updateOfflineReads);
    window.addEventListener('offline',connectionChanged);
    window.addEventListener('online',connectionChanged);
    document.addEventListener('bridge-hot-offline',connectionChanged);
    this.updateComposer();
  }
  node(tag,cls='',text){const n=document.createElement(tag);n.className=cls;if(text!==undefined)n.textContent=text;return n;}
  resetMermaidScope(){window.BridgeMermaidCards?.clearScope(this.mermaidScope);this.mermaidScope=window.BridgeMermaidCards?.createScope();}
  translated(tag,text,cls=''){const node=this.node(tag,cls,BridgeI18n.t(text));node.dataset.i18n=text;return node;}
  label(node,text){node.dataset.i18nAriaLabel=text;node.setAttribute('aria-label',BridgeI18n.t(text));}
  button(text,fn){const n=this.translated('button',text,'plain');n.type='button';n.onclick=async()=>{try{return await fn();}catch(e){this.notify(BridgeI18n.t(e.message));}};return n;}
  iconButton(text,path,fn){const button=this.button('',fn);button.className='icon-button';this.label(button,text);button.title=BridgeI18n.t(text);const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');svg.setAttribute('class','header-icon');svg.setAttribute('viewBox','0 0 24 24');svg.setAttribute('aria-hidden','true');const shape=document.createElementNS(svg.namespaceURI,'path');shape.setAttribute('d',path);svg.append(shape);button.append(svg);return button;}
  path(action,sid=this.sid,provider=this.provider,query={}){const path=ClientIdentity.path(provider,action,sid,query);return window.BridgeRelayURL?.(path)||path;}
  listSnapshotKey(provider){return this.listCacheIdentity&&this.listCacheHost&&ClientIdentity.desktop(provider)?'desktop-list-v1:'+this.listCacheIdentity+':'+encodeURIComponent(this.listCacheHost)+':'+provider:'';}
  setStatus(text){this.statusKey=text||'';this.status.textContent=text?BridgeI18n.t(text):'';}
  bindListCache(identity,host){
    if(this.listCacheIdentity!==identity||this.listCacheHost!==host){this.quotaHistory.clear();this.providerViews.clear();this.liveVisits.clear();for(const key of this.detailCache.keys())this.forgetDetail(key);}
    this.listCacheIdentity=identity;this.listCacheHost=host;
    if(identity&&host)for(const storage of [(window.BridgeLocalStateStorage||localStorage),sessionStorage])for(let i=storage.length-1;i>=0;i--){const key=storage.key(i);if(key?.startsWith('desktop-list-v1:')&&!key.startsWith('desktop-list-v1:'+identity+':')&&['claude','deepseek','zcode','antigravity'].some(provider=>key.endsWith(':'+encodeURIComponent(host)+':'+provider)))storage.removeItem(key);}
    this.restoreListSnapshots(['claude','deepseek','zcode','antigravity',...(this.clientStates||[]).map(row=>row.id)]);
  }
  restoreListSnapshots(providers){
    for(const provider of providers){
      const key=this.listSnapshotKey(provider);if(!key||this.providerViews.has(provider))continue;
      let saved;try{const snapshot=(window.BridgeLocalStateStorage||localStorage).getItem(key)||sessionStorage.getItem(key);if(snapshot?.length>512*1024)continue;saved=JSON.parse(snapshot||'null');}catch{continue;}
      if(saved&&Array.isArray(saved.rows)&&saved.rows.length<=200)this.providerViews.set(provider,{...saved,cachedAt:0,snapshotReady:true});
    }
  }
  previewCachedList(provider){
    if(!this.providerViews.get(provider)?.snapshotReady)return false;
    this.choose(provider,{previewOnly:true}).catch(error=>this.notify(error.message));
    return true;
  }
  confirmCachedList(){
    if(!this.previewOnly)return;
    this.previewOnly=false;this.listStamp='';this.renderList();window.BridgeUpdates?.sync();this.refresh().catch(error=>this.notify(error.message));
  }
  saveListSnapshot(provider){
    if(window.BridgeCloudWorkbench&&window.OfflineChatReader?.enabled)return;
    const key=this.listSnapshotKey(provider),view=this.providerViews.get(provider);if(!key||!view?.snapshotReady)return;
    const current=provider===this.provider?{query:this.search.value,archived:this.archived.checked,listMode:this.listMode.value,surface:this.surfaceSelection,scroll:this.rowsRoot.scrollTop}:view;
    const savedRows=(view.rows||[]).filter(row=>!(row.runtime==='ssh'&&row.id?.startsWith('claude:remote-')));
    const rows=savedRows.slice(0,200).map(row=>({id:row.id,nativeId:row.nativeId,title:row.title,cwd:row.cwd,backend:row.backend,surfaceDirKey:row.surfaceDirKey,runtime:row.runtime,host:row.host,hostLabel:row.hostLabel,projectId:row.projectId,projectName:row.projectName,sectionId:row.sectionId,sectionName:row.sectionName,updatedAt:row.updatedAt,lastUserInputAt:row.lastUserInputAt,archived:row.archived,model:row.model,modelDisplayName:row.modelDisplayName,effort:row.effort,composerCapabilities:row.composerCapabilities}));
    try{const snapshot=JSON.stringify({rows,query:current.query||'',archived:current.archived===true,listMode:current.listMode||'recent',surface:current.surface||'all',scroll:current.scroll||0});if(snapshot.length<=512*1024){(window.BridgeLocalStateStorage||localStorage).setItem(key,snapshot);sessionStorage.removeItem(key);}}catch{}
  }
  sharedRead(provider,action,sid=null){
    const epoch=this.readEpoch,version=this.providerReadEpochs.get(provider)||0,key=JSON.stringify([provider,action,sid,epoch,version]);
    if(this.readTasks.has(key))return this.readTasks.get(key);
    const task={current:()=>epoch===this.readEpoch&&version===(this.providerReadEpochs.get(provider)||0),pinRead:action==='list'?this.pinPreferences?.capture():null};
    const read=action==='detail'?{mode:'detail'}:undefined;
    task.promise=(async()=>{const value=await this.request(this.path(action,sid,provider),undefined,undefined,undefined,false,read);if(task.current()){
      if(action==='list'){
        const complete=value.connected!==false&&value.complete!==false&&!value.unavailableHosts?.length;
        this.providerViews.set(provider,{...this.providerViews.get(provider),rows:value.sessions||[],cachedAt:Date.now(),snapshotReady:complete});
        if(complete)this.saveListSnapshot(provider);
      }
      else if(action==='detail'&&value.session)this.cacheDetail(JSON.stringify([provider,sid]),value);
    }return value;})();this.readTasks.set(key,task);
    const done=()=>{if(this.readTasks.get(key)===task)this.readTasks.delete(key);};task.promise.then(done,done);return task;
  }
  forgetDetail(key){this.detailCache.delete(key);this.detailCacheBytes-=this.detailCacheSizes.get(key)||0;this.detailCacheSizes.delete(key);}
  cacheDetail(key,value){
    const bytes=JSON.stringify(value).length*2,limit=8*1024*1024;this.forgetDetail(key);if(bytes>limit)return;
    this.detailCache.set(key,value);this.detailCacheSizes.set(key,bytes);this.detailCacheBytes+=bytes;
    while(this.detailCache.size>12||this.detailCacheBytes>limit)this.forgetDetail(this.detailCache.keys().next().value);
  }
  visitKey(){
    return JSON.stringify([this.provider,this.sid,this.draftGateway,this.listCacheIdentity,this.listCacheHost]);
  }
  warmVisit(){
    const client=this.clientStates?.find(item=>item.id===this.provider);
    return !!this.sid&&client?.connected===true&&client.enabled!==false&&!client.operationUncertain&&
      !window.OfflineChatReader?.enabled&&navigator.onLine!==false&&window.BridgeChatSync?.foreground?.()!==false&&
      Date.now()-this.liveVisits.get(this.visitKey())<90000;
  }
  rememberLiveVisit(){
    const key=this.visitKey();
    this.liveVisits.delete(key);
    if(this.state.connectionState!=='ready'||!this.canMutate())return;
    this.liveVisits.set(key,Date.now());
    if(this.liveVisits.size>24)this.liveVisits.delete(this.liveVisits.keys().next().value);
  }
  invalidateReads(provider,{keepChat=false}={}){
    this.providerReadEpochs.set(provider,(this.providerReadEpochs.get(provider)||0)+1);for(const key of this.readTasks.keys())if(JSON.parse(key)[0]===provider)this.readTasks.delete(key);
    this.listPrefetchAt.delete(provider);const saved=this.providerViews.get(provider);if(saved)saved.cachedAt=0;
    if(!keepChat)for(const key of this.liveVisits.keys())if(JSON.parse(key)[0]===provider)this.liveVisits.delete(key);
    if(provider===this.provider){
      if(!keepChat){this.stopSync();this.detailRevision++;}
      if(!keepChat||!this.syncTimeline)this.freshDetail=false;
      this.loading=null;this.listSync.reset();
    }
  }
  prefetchLists(){
    if(document.hidden||this.root.hidden||this.resumeAttempt)return;
    const now=Date.now();for(const client of this.clientStates||[]){
      if(!ClientIdentity.desktop(client.id)||client.id===this.provider||!client.enabled||!this.sourceReadable(client)||client.operationUncertain)continue;
      if(now-Math.max(this.providerViews.get(client.id)?.cachedAt||0,this.listPrefetchAt.get(client.id)||0)<30000)continue;
      this.listPrefetchAt.set(client.id,now);this.sharedRead(client.id,'list').promise.catch(()=>{});
    }
  }
  setClientStates(clients,retry,initialize,refresh,reconnect){
    let modeChanged=false;
    const connected=new Set(clients.filter(row=>row.connected===true&&row.enabled!==false&&!row.operationUncertain).map(row=>row.id));
    for(const key of this.liveVisits.keys())if(!connected.has(JSON.parse(key)[0]))this.liveVisits.delete(key);
    for(const client of clients){const old=this.clientStates?.find(row=>row.id===client.id),changed=old?.connectionMode&&client.connectionMode&&old.connectionMode!==client.connectionMode;if(old&&(changed||old.enabled!==false&&client.enabled===false||this.sourceReadable(old)&&!this.sourceReadable(client)))this.invalidateReads(client.id);if(changed){this.forgetResumes(client.id);if(client.id===this.provider){modeChanged=true;this.staleDetail();if(this.sid)this.setStatus('正在连接…');}}}
    const before=this.clientStates?.find(client=>client.id===this.provider);this.clientStates=clients;this.restoreListSnapshots(clients.map(row=>row.id));this.retryClient=retry;this.initializeClient=initialize;this.refreshClients=refresh;this.reconnectClient=reconnect;
    const selected=clients.find(client=>client.id===this.provider),cliReadable=ClientIdentity.family(this.provider)==='claude'&&this.state?.backend==='cli'&&selected?.enabled!==false&&this.sourceReadable(selected);
    if(selected?.enabled===false&&this.resumeAttempt)this.resetResume(true);
    const restoring=!this.freshDetail&&this.warmVisit();
    if(this.state&&!restoring&&!this.canMutate(true)&&!cliReadable&&!(this.sourceReadable(selected)&&this.canResume()))this.staleDetail();else this.updateComposer();
    const wasWaiting=before&&ClientLifecycle.connection(before).waiting;
    const sessionReady=client=>client?.pipeReady===true||client?.setupStatus==='session-access'||client?.id==='claude'&&client.connected===true;
    if(this.sid&&selected?.id==='claude'&&!cliReadable&&selected.connected!==before?.connected)this.renderNotice();
    if(this.launch){
      const launch=this.launch,ready=client=>client?.runtimes?.some(row=>row.id===launch.surface&&row.connected);
      if(!selected?.enabled||modeChanged)this.endRuntimeCheck(launch);
      else if(!ready(before)&&ready(selected)){launch.ready=true;this.checkRuntime(launch);}
    }
    this.prefetchLists();
    if(!this.renderConnectionStatus()&&before&&(modeChanged||wasWaiting||!sessionReady(before)&&sessionReady(selected)||!this.sourceReadable(before)&&this.sourceReadable(selected))){this.listStatusKind=this.rows.length?'list':'loading';this.listStatus.textContent=this.rows.length?'':BridgeI18n.t('正在读取聊天…');return this.refresh();}
  }
  sourceReadable(client){return !!client&&(client.connected===true||client.historyAvailable===true||ClientIdentity.family(client.id)==='claude'&&client.cliAvailable===true);}
  renderConnectionStatus(){
    const client=this.clientStates?.find(client=>client.id===this.provider),state=client&&ClientLifecycle.connection(client);
    const failure=client?.operationFailure,uncertain=!!(client?.operationUncertain||failure?.uncertain),blocked=!!state&&!client.connected&&(state.waiting||state.action||state.retryable||state.canReconnect||state.canInitialize||!!failure);
    this.listStatus.setAttribute('aria-busy',String(!!state?.waiting));this.listStatus.classList.toggle('client-connection-waiting',!!state?.waiting);
    this.connectionRetry.hidden=!blocked||!state.retryable||uncertain;this.connectionRetry.disabled=!!this.retryingClient;
    this.connectionInitialize.hidden=!blocked||!state.canInitialize||uncertain;this.connectionInitialize.disabled=!!this.initializingClient;
    this.connectionReconnect.hidden=!blocked||!state.canReconnect||uncertain;this.connectionReconnect.disabled=!!this.reconnectingClient;this.connectionReconnect.textContent=BridgeI18n.t('重新连接');
    this.connectionInitialize.textContent=BridgeI18n.t(state?.initializeLabel||'初始化连接');
    this.connectionNotice.hidden=!failure;this.connectionNotice.textContent=failure?BridgeI18n.t(ClientLifecycle.failureMessage(failure)):'';this.connectionRefresh.hidden=!uncertain;this.connectionRefresh.disabled=!!this.refreshingClient;
    if(blocked){this.listStatusKind='connection';this.listStatus.textContent=BridgeI18n.t(state.label)+(state.modeLabel?' · '+BridgeI18n.t(state.modeLabel):'')+(state.reason&&state.reason!==state.label?' · '+BridgeI18n.t(state.reason):'');}
    else if(state?.ready&&state.modeLabel&&!failure&&this.listStatusKind==='connection'){this.listStatusKind='';this.listStatus.textContent='';}
    return blocked&&!(client?.enabled!==false&&this.sourceReadable(client));
  }
  get isChatOpen(){return this.provider!=='codex'&&!!this.sid&&!this.conversation.hidden;}
  bindDraftGateway(identity){if(this.draftGateway&&this.draftGateway!==identity){this.liveVisits.clear();for(const key of this.detailCache.keys())this.forgetDetail(key);this.forgetResumes();this.provisionalDrafts.clear();this.drafts.clear();for(let i=sessionStorage.length-1;i>=0;i--){const key=sessionStorage.key(i);if(key?.startsWith('desktop-draft:'))sessionStorage.removeItem(key);}}this.draftGateway=identity||'';}
  offlineRoute(){return this.isChatOpen?{provider:this.provider,host:'local',session:this.sid}:null;}
  draftFields(){
    return {quotes:this.quotes?.quotes.map(quote=>({...quote}))||[],text:this.input.value,selectionStart:this.input.selectionStart,
      selectionEnd:this.input.selectionEnd,skills:[...this.selectedSkills().keys()],workMode:this.workModes.selection,attachmentDrafts:this.attachments.draftRows?.()};
  }
  restoreOfflineDraft(fields){
    this.restoringDraft=true;
    this.input.value=fields.text||'';this.input.setSelectionRange(fields.selectionStart||0,fields.selectionEnd||0);
    this.quotes?.restore(fields.quotes);const skills=this.selectedSkills();skills.clear();
    for(const id of fields.skills||[])skills.set(id,{id,name:id});
    this.workModes.selection=fields.workMode||null;
    this.attachments.restoreDraftRows?.(fields.attachmentDrafts);
    this.restoringDraft=false;this.renderSkillPills();this.resizeInput();
  }
  saveDraft(){
    if(!this.sid||this.restoringDraft||window.OfflineChatReader?.enabled)return null;
    const key=this.provider+':'+this.sid,fields=this.draftFields();
    if(!this.draftScope||!this.composerDrafts){if(this.draftGateway&&this.composerDrafts){if(this.draftTouched)this.provisionalDrafts.set(key,{gateway:this.draftGateway,account:'',...fields});}else this.drafts.set(key,fields.text);return null;}
    const saved=this.composerDrafts.save(this.draftScope,fields);
    if(saved){this.provisionalDrafts.delete(key);this.drafts.delete(key);sessionStorage.removeItem('desktop-draft:'+key);}
    else{this.provisionalDrafts.set(key,{gateway:this.draftGateway,account:this.draftScope.account,...fields});this.drafts.set(key,fields.text);}
    return saved;
  }
  continueWslAccountDrafts(result){
    if(result?.provider!=='claude'||!/^wsl-claude:[0-9a-f]{32}$/.test(result.entry||'')||
       result.continuationPending||!Array.isArray(result.draftContinuations)||!this.draftGateway||!this.composerDrafts)return 0;
    if(this.provider==='claude'&&this.sid)this.saveDraft();
    let copied=0;
    for(const row of result.draftContinuations){
      if(typeof row.id!=='string'||!row.id||!/^[a-f0-9]{64}$/.test(row.previousAccountIdentity||'')||
         !/^[a-f0-9]{64}$/.test(row.accountIdentity||''))continue;
      const known=this.rows.find(item=>item.id===row.id);
      if(known&&(known.host!==result.entry||known.runtime!=='wsl'))continue;
      if([...this.pending.keys()].some(key=>key.startsWith('claude:'+row.id+':send:')))continue;
      const previous={gateway:this.draftGateway,provider:'claude',account:row.previousAccountIdentity,host:'local',session:row.id},next={...previous,account:row.accountIdentity};
      const draft=this.composerDrafts.continueAccount(previous,next);if(!draft)continue;copied++;
      // Attachments already use the unchanged provider/session key; retain the
      // same upload references rather than copying or resubmitting uploads.
      if(this.provider==='claude'&&this.sid===row.id&&this.composerDrafts.key(this.draftScope)===this.composerDrafts.key(previous)){
        this.invalidateReads('claude');this.bindDraftScope({draftAccountIdentity:row.accountIdentity});
      }
    }
    return copied;
  }
  bindDraftScope(value){
    const account=value?.draftAccountIdentity??value?.session?.draftAccountIdentity??'';
    if(!account&&this.draftScope){this.saveDraft();this.drafts.delete(this.provider+':'+this.sid);this.draftScope=null;this.draftTouched=false;this.quotes?.reset();this.input.value='';this.selectedSkills().clear();this.updateComposer();return;}
    if(!this.draftGateway||!account||!this.sid||!this.composerDrafts)return;
    const scope={gateway:this.draftGateway,provider:this.provider,account,host:'local',session:this.sid};
    const continuation=value?.draftContinuation,session=value?.session;
    if(this.provider==='claude'&&session?.id===this.sid&&session.runtime==='wsl'&&
       /^wsl-claude:[0-9a-f]{32}$/.test(continuation?.entry||'')&&session.host===continuation.entry&&
       continuation.id===this.sid&&continuation.accountIdentity===account&&/^[a-f0-9]{64}$/.test(account)&&
       Array.isArray(continuation.previousAccountIdentities)&&continuation.previousAccountIdentities.length<=32&&
       ![...this.pending.keys()].some(key=>key.startsWith('claude:'+this.sid+':send:'))){
      if(this.draftScope&&this.draftScope.account!==account)this.saveDraft();
      for(const previousAccount of [...continuation.previousAccountIdentities].reverse()){
        if(!/^[a-f0-9]{64}$/.test(previousAccount)||previousAccount===account)continue;
        const previous={...scope,account:previousAccount},draft=this.composerDrafts.load(previous);
        if(!draft||!(draft.text||draft.quotes?.length))continue;
        if(this.composerDrafts.continueAccount(previous,scope))break;
      }
    }
    if(this.composerDrafts.key(scope)===this.composerDrafts.key(this.draftScope))return;
    const switching=!!this.draftScope;if(switching){this.saveDraft();this.drafts.delete(this.provider+':'+this.sid);for(const key of this.pending.keys())if(key.startsWith(this.provider+':'+this.sid+':send:')&&key.endsWith(':'+this.draftGateway+':'))this.pending.delete(key);}this.draftScope=scope;
    const key=this.provider+':'+this.sid,pending=this.provisionalDrafts.get(key);
    if(pending&&(pending.gateway!==this.draftGateway||pending.account&&pending.account!==account)){this.provisionalDrafts.delete(key);this.drafts.delete(key);sessionStorage.removeItem('desktop-draft:'+key);}
    const provisional=this.provisionalDrafts.get(key),promoted=provisional&&this.composerDrafts.save(scope,provisional);
    if(promoted){this.provisionalDrafts.delete(key);this.drafts.delete(key);sessionStorage.removeItem('desktop-draft:'+key);}
    const stored=this.composerDrafts.load(scope),legacy=(stored||provisional)?null:this.composerDrafts.migrate(scope,sessionStorage,{text:'desktop-draft:'+this.provider+':'+this.sid});
    const draft=promoted||provisional||stored||legacy;
    if(draft&&(switching||!this.draftTouched)){
      this.restoringDraft=true;this.input.value=draft.text;this.quotes?.restore(draft.quotes);this.input.setSelectionRange(draft.selectionStart,draft.selectionEnd);
      const selected=this.selectedSkills();selected.clear();for(const id of draft.skills)selected.set(id,{id,name:id});
      this.restoringDraft=false;this.renderSkillPills();this.resizeInput();this.updateComposer();
    }else if(switching||!this.draftTouched){this.quotes?.reset();this.input.value='';this.selectedSkills().clear();this.updateComposer();}
    if(this.draftTouched&&!switching)this.saveDraft();this.draftTouched=false;
  }
  showSelection(open){this.conversation.hidden=!open;this.welcome.hidden=open;this.container.classList.toggle('ds-open',open);this.root.classList.toggle('chat-open',open);document.body.classList.toggle('chat-detail',open);}
  rememberView(){
    if(this.provider==='codex')return;this.rememberReading();this.saveDraft();this.workbench.rememberScroll();this.providerViews.set(this.provider,{...this.providerViews.get(this.provider),rows:this.rows,sid:this.sid,query:this.search.value,archived:this.archived.checked,listMode:this.listMode.value,surface:this.surfaceSelection,scroll:this.rowsRoot.scrollTop});this.saveListSnapshot(this.provider);
  }
  restoreListFilters(saved){
    const preferences=window.BridgeDisplayPreferences;
    this.listMode.value=preferences?.getList(this.provider,'mode')||(saved?.listMode==='project'?'project':'recent');
    this.surfaceSelection=preferences?.getList(this.provider,'source')||saved?.surface||'all';
  }
  async choose(provider,{previewOnly=false,loadList=true}={}){
    if(provider===this.provider)return;
    this.resetResume();this.resetMermaidScope();
    this.stopSync();this.modelDialog?.close();this.quotaDialog?.close();this.rememberView();this.quotes?.reset();this.listSync.reset();this.generation++;this.detailRevision++;this.provider=provider;this.previewOnly=previewOnly;this.select.value=provider;this.workbench.provider=provider;this.workbench.current=null;this.workbench.panel.hidden=true;this.workbench.tabs.replaceChildren();this.conversation.classList.remove('workbench-active','wb-split');this.sid=null;this.state=null;this.queued=[];this.freshDetail=false;const saved=this.providerViews.get(provider);this.rows=saved?.rows||[];this.listStamp='';this.search.value=saved?.query||'';this.archived.checked=saved?.archived||false;this.restoreListFilters(saved);this.showSelection(false);
    this.container.hidden=provider==='codex';this.root.classList.toggle('desktop-mode',provider!=='codex');this.clientIcon.replaceChildren();if(provider!=='codex'){const img=this.node('img');img.src=(globalThis.BridgeRelayBase||'')+'/client-icons/'+ClientIdentity.family(provider)+'.png';img.alt='';this.clientIcon.append(img);}this.clientIcon.className='client-icon client-'+provider;this.listStatusKind=this.rows.length?'list':'loading';this.listStatus.textContent=this.rows.length?'':BridgeI18n.t('正在读取聊天…');this.renderList();this.rowsRoot.scrollTop=saved?.scroll||0;this.saveListSnapshot(provider);this.updateComposer();if(saved?.sid&&!previewOnly&&loadList)this.prepareChat(saved.sid);if(!previewOnly)this.onSelect(provider);
    this.watchList();this.renderConnectionStatus();if(provider!=='codex'&&!previewOnly&&loadList)await this.refresh();
  }
  backToList(){if(!this.isChatOpen)return false;this.stopSync();this.resetResume();this.rememberReading();this.modelDialog?.close();this.quotaDialog?.close();this.saveDraft();this.quotes?.reset();this.workbench.cancelLocate();this.workbench.rememberScroll();this.workbench.stopThumbnails();this.sid=null;this.state=null;this.queued=[];this.notificationPolicy=null;this.freshDetail=false;this.detailRevision++;this.showSelection(false);this.renderList();this.updateComposer();this.rememberView();this.onNavigation?.();this.onListEnter?.();return true;}
  async accountChanged(provider,previous={},next={}){
    this.quotaHistory.clear();
    this.historyCachePending=null;
    if(this.listCacheIdentity&&this.listCacheHost)window.BridgeChatHistoryCache?.forgetNamespace(JSON.stringify([this.listCacheIdentity,this.listCacheHost,provider]));
    window.BridgeModelCatalogCache.forget(this.modelCatalogs,[this.listCacheIdentity,this.listCacheHost||'local',provider]);
    this.forgetResumes(provider);this.onHistoryInvalidated?.();
    if(provider===this.provider)this.resetMermaidScope();
    if(provider===this.provider){
      this.modelDialog?.close();this.quotaDialog?.close();this.contextUsage.update(null);
      this.quotaSnapshot=null;this.quotaReadError=null;this.contextAccount=null;this.contextPreview=null;
      window.BridgeOfflineReads?.current?.close();
    }
    this.invalidateReads(provider);
    const identity=value=>JSON.stringify([provider,[...(value.activeIds||[value.activeId].filter(Boolean))].sort()]);
    if(provider===this.provider)this.saveDraft();
    const invalidation=window.BridgeOfflineComposer?.invalidate?.(provider,'local');
    const drafts=new Map([...this.drafts].filter(([key])=>key.startsWith(provider+':')));this.accountDrafts.set(identity(previous),drafts);
    if(provider===this.provider){this.stopSync();this.generation++;this.detailRevision++;this.sid=null;this.state=null;this.queued=[];this.draftScope=null;this.draftTouched=false;this.quotes?.reset();this.freshDetail=false;this.input.value='';}
    const jsonKey=key=>{try{return JSON.parse(key)[0]===provider;}catch{return false;}};
    this.providerViews.delete(provider);for(const key of this.drafts.keys())if(key.startsWith(provider+':'))this.drafts.delete(key);for(const key of this.provisionalDrafts.keys())if(key.startsWith(provider+':'))this.provisionalDrafts.delete(key);for(let i=sessionStorage.length-1;i>=0;i--){const key=sessionStorage.key(i);if(key?.startsWith('desktop-draft:'+provider+':'))sessionStorage.removeItem(key);}
    const snapshotKey=this.listSnapshotKey(provider);if(snapshotKey){(window.BridgeLocalStateStorage||localStorage).removeItem(snapshotKey);sessionStorage.removeItem(snapshotKey);}
    if(!this.draftGateway||!this.composerDrafts)for(const [key,text] of this.accountDrafts.get(identity(next))||[])this.drafts.set(key,text);
    for(const key of this.detailCache.keys())if(jsonKey(key))this.forgetDetail(key);for(const key of this.skillSelections.keys())if(jsonKey(key))this.skillSelections.delete(key);
    for(const cache of [this.nativeCommands,this.nativeCommandsLoading])for(const key of cache.keys()){try{if(JSON.parse(key)[1]===provider)cache.delete(key);}catch{}}
    for(const key of this.pending.keys())if(key.startsWith(provider+':'))this.pending.delete(key);
    for(const key of Object.keys(this.activity.rows))if(key.startsWith(provider+'|'))delete this.activity.rows[key];this.activity.save();
    this.workbench.reset(provider);this.attachments.forget(jsonKey);
    if(invalidation)await invalidation.catch(()=>{});
    if(provider!==this.provider)return;
    this.rows=[];this.listStamp='';this.lastMessages=[];this.requestStamp='';this.resetMessageRows();this.messageList.replaceChildren();this.requests.replaceChildren();this.showSelection(false);this.renderList();this.updateComposer();await this.refresh();
  }
  clear(){this.approvalReceipts.clear();this.stopSync();this.liveVisits.clear();this.quotaSnapshot=null;this.quotaHistory.clear();this.modelCatalogs.clear();this.nativeCommands.clear();this.nativeCommandsLoading.clear();this.forgetResumes();this.sendingTarget=null;this.queued=[];this.renderQueuedStrip();this.quotes?.reset();this.resetMermaidScope();this.modelDialog?.close();this.quotaDialog?.close();this.listSync.reset();this.readEpoch++;this.readTasks.clear();this.providerReadEpochs.clear();this.listPrefetchAt.clear();this.detailCacheSizes.clear();this.detailCacheBytes=0;this.clientStates=[];this.workbench.reset();this.generation++;this.detailRevision++;this.provider='codex';this.previewOnly=false;this.watchList();this.select.value='codex';this.select.hidden=true;this.container.hidden=true;this.root.classList.remove('desktop-mode');this.sid=null;this.state=null;this.showSelection(false);this.drafts.clear();this.provisionalDrafts.clear();for(let i=sessionStorage.length-1;i>=0;i--){const key=sessionStorage.key(i);if(key?.startsWith('desktop-draft:'))sessionStorage.removeItem(key);}this.accountDrafts.clear();this.skillSelections.clear();this.providerViews.clear();this.listCacheIdentity='';this.listCacheHost='';this.draftGateway='';this.draftScope=null;this.detailCache.clear();this.historyMessages=[];this.historyPage=null;this.historyRetry=false;this.historyBusy=false;this.activity.clear();this.freshDetail=false;this.rows=[];this.listStamp='';this.rowsRoot.replaceChildren();this.lastMessages=[];this.requestStamp='';this.pending.clear();this.attachments.reset();this.messageList.replaceChildren();this.requests.replaceChildren();this.resetMessageRows();this.renderLiveProgress();}
  async refresh(){
    const generation=this.generation,provider=this.provider;if(this.previewOnly||provider==='codex'||document.hidden||this.root.hidden)return;
    if(this.resumeAttempt){if(!this.resumeAttempt.timer&&!this.resumeAttempt.controller)this.checkResume(this.resumeAttempt);return;}
    if(this.renderConnectionStatus()){this.updateActivity(this.rows,false);this.renderIndicators();this.freshDetail=false;this.updateComposer();return;}
    if(this.loading?.generation===generation)return this.loading.promise;const loading={generation};this.loading=loading;
    const sid=this.sid;if(sid)this.detail(generation).catch(error=>{if(generation===this.generation&&sid===this.sid)this.showReadFailure(error);});
    loading.promise=this.refreshList().catch(()=>{}).finally(()=>{if(this.loading===loading)this.loading=null;});
    return loading.promise;
  }
  watchList(){
    this.unlistenList?.();this.unlistenList=null;
    const provider=this.provider;
    if(provider==='codex')return;
    const family=ClientIdentity.family(provider),entry=provider===family?'':provider;
    this.unlistenList=window.BridgeUpdates?.listen({kind:'list',provider:family,entry},async()=>{
      while(this.listRead?.promise)await this.listRead.promise.catch(()=>{});
      if(provider===this.provider)return this.listSync.invalidate();
    },{active:()=>!this.previewOnly&&provider===this.provider&&!this.root.hidden,
      failed:error=>{if(provider===this.provider)this.listSync.reportFailure(error);}});
  }
  async readClaudeHosts(hosts,task,generation){
    const current=()=>task===this.remoteListRead&&task.current()&&generation===this.generation&&
      this.provider==='claude'&&!this.previewOnly&&!window.OfflineChatReader?.enabled&&!document.hidden&&!this.root.hidden;
    const pending=hosts.slice(),unavailable=[];
    const readHost=async()=>{
      while(current()&&pending.length){
        const {hostId,displayName}=pending.shift();
        let page;
        // An unavailable host must not switch the whole workbench to offline mode.
        try{page=await this.request(this.path('list',null,'claude',{host:hostId}),undefined,undefined,current,true);}
        catch{unavailable.push(displayName||hostId);continue;}
        if(!current())return;
        if(page?.hostId!==hostId||!Array.isArray(page.sessions)){
          unavailable.push(displayName||hostId);
          continue;
        }
        if(!page.sessions.length)continue;
        const rows=page.sessions.filter(row=>row.host===hostId&&row.runtime==='ssh'&&row.access?.readOnly===true);
        for(const row of rows)this.pinPreferences?.observe({provider:'claude',host:hostId,id:row.id},row.bridgePinned,task.pinRead);
        this.rows=this.rows.concat(rows);
        this.updateActivity(this.rows,true);
        this.renderList();
        this.rememberView();
      }
    };
    await Promise.all(Array.from({length:Math.min(4,hosts.length)},readHost));
    if(current()&&unavailable.length){
      this.listStatus.textContent=BridgeI18n.t('无法读取 SSH 历史')+' · '+unavailable.join('、');
    }
  }
  refreshList(){
    const generation=this.generation,provider=this.provider;if(this.previewOnly||provider==='codex'||document.hidden||this.root.hidden||this.renderConnectionStatus())return Promise.resolve(false);
    const task=this.sharedRead(provider,'list');if(this.listRead?.task===task&&this.listRead.generation===generation)return this.listRead.promise;
    const reading={task,generation};this.listRead=reading;
    this.remoteListRead=task;
    reading.promise=(async()=>{
      try{const value=await task.promise;if(!task.current()||generation!==this.generation)return false;this.rows=value.sessions||[];for(const row of this.rows)this.pinPreferences?.observe({provider,host:row.host||'local',id:row.id},row.bridgePinned,task.pinRead);this.updateActivity(this.rows,value.connected!==false);this.listStatusKind=value.sessionAccess?'connection':'list';this.listStatus.textContent=value.sessionAccess?BridgeI18n.t('可在聊天中继续原生会话。'):value.readOnly?BridgeI18n.t(value.remoteHosts?.length?'只读':'本机历史（只读）'):value.connected===false?BridgeI18n.t('尚未连接'):this.rows.length?'':BridgeI18n.t('电脑上还没有聊天');this.renderConnectionStatus();this.renderList();this.rememberView();this.onListReady?.(provider,value);if(value.connected===false&&!value.readOnly)throw Error(BridgeI18n.t('尚未连接'));this.listSync.acknowledgeSuccess();
        if(provider==='claude'&&Array.isArray(value.remoteHosts)&&value.remoteHosts.length){
          void this.readClaudeHosts(value.remoteHosts,task,generation);
        }
        return true;}
      catch(error){if(!task.current()||generation!==this.generation)return false;this.updateActivity(this.rows,false);this.renderIndicators();if(!this.renderConnectionStatus()){this.listStatusKind='error';this.listStatus.textContent=this.rows.length?'':BridgeI18n.t(error.message);if(!this.listSync.busy)this.listSync.reportFailure(error);}if(this.sid&&!this.state)this.error.textContent=BridgeI18n.t(error.message);throw error;}
      finally{if(this.listRead===reading)this.listRead=null;}
    })();return reading.promise;
  }
  visibleActivity(){return this.isChatOpen&&!document.hidden&&!this.workbench.isFileVisible?this.provider+'|'+this.sid:null;}
  updateActivity(rows,connected=true){this.activity.update(rows.map(row=>({id:row.id,host:this.provider,connected,status:row.status,turnId:row.turnId,turnStatus:row.turnStatus})),this.visibleActivity());}
  renderIndicators(){
    const rows=new Map(this.rows.map(row=>[row.id,row]));
    for(const button of this.rowsRoot.querySelectorAll('.session')){
      button.querySelector('.session-indicator')?.remove();
      const row=this.freshDetail&&button.dataset.id===this.sid?this.state:rows.get(button.dataset.id);
      const indicator=this.activity.indicator(this.provider+'|'+button.dataset.id,!!row?.requests?.length);
      if(indicator){const dot=this.node('span','session-indicator '+indicator.kind);dot.title=BridgeI18n.t(indicator.label);dot.setAttribute('aria-label',BridgeI18n.t(indicator.label));button.querySelector('strong')?.prepend(dot);}
    }
    this.onIndicatorsChanged?.();
  }
  renderList(){
    const family=ClientIdentity.family(this.provider),labels=family==='claude'?{code:'Code',cowork:'Cowork',cli:'CLI'}:family==='antigravity'?{app:'APP',cli:'CLI',ide:'IDE'}:{},types=new Set((this.rows||[]).map(row=>row.backend).filter(kind=>Object.hasOwn(labels,kind))),showTypes=types.size>1,selected=showTypes&&types.has(this.surfaceSelection)?this.surfaceSelection:'all';const optionStamp=JSON.stringify([BridgeI18n.language(),family,...Object.keys(labels).filter(kind=>types.has(kind))]);if(optionStamp!==this.surfaceOptionsStamp){this.surface.replaceChildren(new Option(BridgeI18n.t('全部会话'),'all'),...Object.keys(labels).filter(kind=>types.has(kind)).map(kind=>new Option(labels[kind],kind)));this.surfaceOptionsStamp=optionStamp;}if(this.surface.value!==selected)this.surface.value=selected;this.surface.hidden=!showTypes;
    const displayedRows=(this.rows||[]).map(row=>{const identity={provider:this.provider,id:row.id,host:row.host||'local'};return {...row,bridgePinned:this.pinPreferences?this.pinPreferences.value(identity,row.bridgePinned):!!row.bridgePinned,pinPending:this.pinPreferences?.pending(identity)||false};});
    const query=this.search.value.trim().toLowerCase();const stamp=JSON.stringify([this.provider,this.listCacheIdentity,this.sid,query,this.archived.checked,this.listMode.value,selected,showTypes,displayedRows,BridgeI18n.language()]);if(stamp===this.listStamp){this.renderIndicators();return;}this.listStamp=stamp;const scroll=this.rowsRoot.scrollTop,top=this.rowsRoot.getBoundingClientRect().top,anchor=scroll>0?[...this.rowsRoot.querySelectorAll('.session')].find(node=>node.getBoundingClientRect().bottom>top):null,offset=anchor?anchor.getBoundingClientRect().top-top:0;this.rowsRoot.replaceChildren();
    const timestamp=value=>{const raw=Number(value||0);return raw<1e12?raw*1000:raw;};
    const rows=displayedRows.filter(row=>(selected==='all'||row.backend===selected)&&(this.archived.checked||!row.archived)&&((row.title||'')+' '+(row.cwd||'')).toLowerCase().includes(query)).sort((a,b)=>(this.listMode.value==='recent'?Number(b.bridgePinned)-Number(a.bridgePinned):0)||timestamp(b.updatedAt)-timestamp(a.updatedAt));
    const groups=new Map();for(const row of rows){const project=Object.hasOwn(row,'projectId')?(row.projectName||BridgeI18n.t('未分配项目')):(row.cwd||BridgeI18n.t('电脑上的聊天'));const key=this.listMode.value==='project'?desktopProjectKey(row,project):'';if(!groups.has(key))groups.set(key,[]);groups.get(key).push(row);}
    const hasPins=this.listMode.value==='recent'&&rows.some(row=>row.bridgePinned);let pinSection=null;
    for(const [name,items] of groups){let target=this.rowsRoot;const first=items[0],project=Object.hasOwn(first,'projectId')?(first.projectName||BridgeI18n.t('未分配项目')):(first.cwd||BridgeI18n.t('电脑上的聊天'));if(name){const group=this.node('details','project-group ds-session-group'),key=JSON.stringify([this.provider,this.listMode.value,name]);group.open=!this.collapsedGroups.has(key);group.ontoggle=()=>{if(!group.isConnected)return;if(group.open)this.collapsedGroups.delete(key);else this.collapsedGroups.add(key);try{localStorage.setItem('bridge-desktop-session-groups',JSON.stringify([...this.collapsedGroups]));}catch{}};group.dataset.project=name;group.append(chatProjectSummary(this.node.bind(this),[project,first.sectionName].filter(Boolean).join(' · '),first));this.rowsRoot.append(group);target=group;}
      for(const row of items){if(hasPins&&pinSection!==row.bridgePinned){pinSection=row.bridgePinned;target.append(this.translated('h3',pinSection?'置顶聊天':'最近聊天','muted'));}const button=this.button('',()=>this.open(row.id,{continueSelected:true}));button.disabled=this.previewOnly===true;button.className='session ds-session-row'+(name?' project-session':'')+(row.id===this.sid?' selected':'');button.dataset.id=row.id;button.dataset.provider=this.provider;const location=['wsl','ssh'].includes(row.runtime)?[row.hostLabel||row.host,row.cwd].filter(Boolean).join(' · '):row.cwd||'',time=chatListTime(row.lastUserInputAt);button.append(this.node('strong','',row.title||BridgeI18n.t('新会话')));if(!name){const kind=this.node('span','ds-session-type',labels[row.backend]?(row.runtime==='wsl'&&row.backend==='cli'?'CLI · WSL':labels[row.backend]):Object.keys(labels).length?BridgeI18n.t('其他来源'):'APP');kind.setAttribute('aria-label',BridgeI18n.t('会话类型')+': '+kind.textContent);button.append(kind);}if(!name&&row.sectionName)button.append(this.node('span','session-source',row.sectionName));if(!name&&row.pinPending)button.append(this.translated('span','置顶设置待同步','session-source'));if(!name&&(location||time)){const meta=this.node('small');if(location)meta.append(this.node('span','',location));if(time)meta.append(this.node('time','',time));button.append(meta);}if(name){button.title=[row.title,location,row.pinPending?BridgeI18n.t('置顶设置待同步'):''].filter(Boolean).join(' · ');button.setAttribute('aria-label',button.title);}this.onSessionMenu?.(button,row,this.provider);target.append(button);}
    }
    if(this.listMode.value==='project'&&groups.size>1)arrangeChatProjects(this.rowsRoot,this.listCacheIdentity,this.provider);
    if(!rows.length&&this.rows.length)this.rowsRoot.append(this.translated('p','没有匹配的聊天','muted ds-list-empty'));this.rowsRoot.scrollTop=scroll;if(anchor){const next=[...this.rowsRoot.querySelectorAll('.session')].find(node=>node.dataset.id===anchor.dataset.id);if(next)this.rowsRoot.scrollTop+=next.getBoundingClientRect().top-this.rowsRoot.getBoundingClientRect().top-offset;}this.renderIndicators();this.saveListSnapshot(this.provider);
  }
  resetMessageRows(){this.messageNodes.clear();delete this.messageList.__chatGroups;delete this.messageList.__chatControls;}
  messageNode(key){return this.messageNodes.get(key)?.node||[...this.messageList.children].find(node=>node.dataset.key===key);}
  rememberReading(){
    if(!this.isChatOpen||!this.lastMessages?.length||!this.messages.clientHeight||!this.workbench.current)return;
    const top=this.messages.scrollTop;
    if(this.reading?.top!==top){
      const following=chatFollowsLatest(this.messages,this.reading?.top);
      this.reading={top,following,anchor:following?null:captureChatScrollAnchor(this.messages,this.messageList)};
    }
    const target=this.readingTarget();if(target)target.reading=this.reading;
  }
  restoreReading(){
    if(!this.reading||!this.isChatOpen||!this.lastMessages?.length||!this.messages.clientHeight)return;
    const {following,anchor,top}=this.reading;
    const restored=!following&&restoreChatScrollAnchor(this.messages,this.messageNode(anchor?.key),anchor);
    if(following)this.messages.scrollTop=this.messages.scrollHeight;
    else if(!restored)this.messages.scrollTop=top;
    this.reading={following,top:this.messages.scrollTop,
      anchor:following?null:restored==='pending'?anchor:captureChatScrollAnchor(this.messages,this.messageList)};
  }
  readingTarget(){
    const current=this.workbench.current;
    return current?.id===this.sid?current:current?.files.find(tab=>tab.chatId===this.sid);
  }
  openWorkbenchChat(sid,host,title){
    const session=this.workbench.current;
    if(!session||this.provider!==session.provider||host!==session.host)return;
    return this.open(sid,{workbenchChat:{rootId:session.id,title,cwd:this.state?.cwd}});
  }
  prepareChat(sid,workbenchChat){
    this.manageMessages.hidden=true;
    this.unconfirmedScope=null;
    this.toolbar.setCollapsed(false);
    this.stopSync();this.resetResume();this.rememberReading();this.detailFailure='';this.resetMermaidScope();
    this.modelDialog?.close();this.quotaDialog?.close();this.saveDraft();this.sid=sid;this.queued=[];this.notificationRead=null;this.contextOffline=false;this.contextPreview=null;this.contextAccount=null;this.workModes.open(JSON.stringify([this.draftGateway,this.provider,sid]));this.historyPage=null;this.historyMessages=[];this.deferredHistory=null;this.initialHistoryExpanded=false;this.historyBusy=false;this.historyRetry=false;this.draftScope=null;this.draftTouched=false;this.quotes?.reset();this.state=null;this.notificationPolicy=null;this.freshDetail=false;this.detailRevision++;this.modelSelectionRevision++;const row=this.rows.find(r=>r.id===sid);if(row)this.state={...row,readOnly:true,capabilities:{send:false,stop:false}};this.title.textContent=row?.title||BridgeI18n.t('正在读取聊天…');this.setStatus(this.warmVisit()?'已连接':'正在连接…');this.input.value=this.draftGateway&&this.composerDrafts?'':this.drafts.get(this.provider+':'+sid)||'';this.requestStamp='';this.error.textContent='';this.notice.hidden=true;this.messageList.replaceChildren();this.resetMessageRows();this.lastMessages=[];this.requests.replaceChildren();this.showSelection(true);this.attachments.open(JSON.stringify([this.provider,sid]));this.workbench.open(sid,'local',workbenchChat);this.reading=this.readingTarget().reading||{top:0,following:true};const cached=this.detailCache.get(JSON.stringify([this.provider,sid]));if(cached&&typeof renderMarkdown==='function'){this.applyDetail(cached,true);}this.activity.read(this.provider+'|'+sid);this.updateComposer();this.renderList();this.resizeInput();this.rememberView();this.onNavigation?.();
    const scope=this.historyCacheScope(),revision=this.detailRevision,token={};this.historyCachePending=token;
    if(!cached&&scope)window.BridgeChatHistoryCache?.read(scope,'timeline-recent-v1').then(value=>{
      if(value&&this.historyCachePending===token&&revision===this.detailRevision&&scope===this.historyCacheScope()&&typeof renderMarkdown==='function')this.applyDetail(value,true);
    });
  }
  historyCacheScope(){return this.listCacheIdentity&&this.listCacheHost&&this.sid?JSON.stringify([this.listCacheIdentity,this.listCacheHost,this.provider,this.sid]):'';}
  async open(sid,{continueSelected=false,workbenchChat}={}){
    if(this.previewOnly)return;
    const generation=this.generation;
    if(this.sid===sid&&this.isChatOpen){
      const tab=this.workbench.current?.id===sid?'chat':'child:'+sid;
      if(this.workbench.current?.active!==tab)this.workbench.select(tab);
      this.activity.read(this.provider+'|'+sid);this.renderIndicators();this.onNavigation?.();
    }else this.prepareChat(sid,workbenchChat);
    if(this.resumeAttempt)return;
    if(continueSelected)this.resumeSelected=sid;
    try{
      await this.detail(generation);
      if(generation!==this.generation||sid!==this.sid)return;
      this.loadNotificationPolicy();
      const client=this.clientStates?.find(row=>row.id===this.provider);
      if(continueSelected&&this.resumeSelected===sid&&this.provider==='zcode'&&client?.pipeReady===true&&this.canResume()){this.resumeSelected=null;await this.continueChat();}
      else if(ClientIdentity.family(this.provider)==='deepseek'&&this.state?.access?.gateway!=='rust'&&this.isChatOpen&&!this.root.hidden&&!document.hidden&&
              window.BridgeChatForeground!==false&&navigator.onLine!==false&&!this.workbench.isFileVisible&&this.canResume())await this.continueChat();
    }catch(error){if(generation===this.generation&&sid===this.sid)this.showReadFailure(error);}
  }
  async detail(generation,{refresh=false,source='manual'}={}){
    const sid=this.sid,provider=this.provider,revision=this.detailRevision;
    if(this.syncTimeline)return refresh?this.syncTimeline.sync.start():this.syncTimeline.sync.starting;
    if(!this.readFeedback)this.readFeedback=window.BridgeChatReading?.feedback({viewport:this.messages,
      hasContent:()=>!!this.historyMessages?.length,retry:()=>this.detail(this.generation,{refresh:true}).catch(error=>{
        if(provider===this.provider&&sid===this.sid&&revision===this.detailRevision)this.showReadFailure(error);
      })});
    this.readFeedback?.begin(source);
    const active=()=>generation===this.generation&&revision===this.detailRevision&&provider===this.provider&&sid===this.sid&&this.isChatOpen&&!this.root.hidden;
    const legacyScope=this.historyCacheScope(),offline=window.OfflineChatReader?.enabled;
    const scope=window.BridgeChatSync?.scope(provider,'local',sid,legacyScope);
    const family=ClientIdentity.family(provider);
    const updates={kind:'session',provider:family,entry:provider===family?'':provider,host:'local',id:sid};
    // Remote saved logs have no local file watcher. Use the existing scoped polling path.
    if(provider==='claude'&&sid.startsWith('claude:remote-'))updates.pollOnly=true;
    if(source==='manual')window.BridgeReadDiagnostics?.record('open',{provider:family});
    const target=this.syncUnavailableRevision!==revision&&(offline||scope)&&window.BridgeChatSync
      ?{scope,offline,legacyScope,provider,updates,title:this.state?.title,url:this.path('sync',sid,provider),request:this.request,
        authorized:()=>active()&&legacyScope===this.historyCacheScope()}:null;
    const initial=target&&window.BridgeChatSync.begin(target,active);
    window.BridgeReadDiagnostics?.record('prepare');
    try{if(window.BridgeFeatures)await window.BridgeFeatures.load('chat');}
    catch(error){window.BridgeReadDiagnostics?.record('assets-failed');initial?.cancel();throw error;}
    window.BridgeReadDiagnostics?.record('ready');
    if(target&&active()){
      if(this.syncTimeline){initial?.cancel();return this.syncTimeline.sync.starting;}
      return this.startHistorySync(target,initial,active,generation,revision);
    }
    initial?.cancel();
    if(generation!==this.generation||provider!==this.provider||sid!==this.sid||revision!==this.detailRevision)return;
    if(!this.mermaidScope)this.resetMermaidScope();
    if(active()&&!offline&&!this.unlistenDetail)this.unlistenDetail=window.BridgeUpdates?.listen(updates,()=>this.detail(generation,{source:'live'}),{active,catchUp:true});
    const task=this.sharedRead(provider,'detail',sid),current=()=>task.current()&&generation===this.generation&&provider===this.provider&&sid===this.sid&&revision===this.detailRevision;let value;
    try{value=await task.promise;}catch(error){if(current()){if(!window.BridgePageLifecycle?.cancelled(error))this.staleDetail();throw error;}return;}if(!current())return;this.applyDetail(value);
    if(!this.initialHistoryExpanded&&this.historyPage?.hasMore&&this.historyMessages.length&&this.historyMessages.every(row=>chatActivityKind(row))){
      this.initialHistoryExpanded=true;this.loadOlderHistory();
    }
  }
  stopSync(){
    if(this.launch)this.endRuntimeCheck(this.launch);
    window.BridgeReadAloud?.reset(this.messages);
    if(this.messageList?.__chatControls)stopChatTurnClocks(this.messageList);
    this.reviewDialog?.close();
    this.readFeedback?.dispose();this.readFeedback=null;
    this.unlistenDetail?.();this.unlistenDetail=null;
    const timeline=this.syncTimeline;if(!timeline)return;
    this.syncTimeline=null;timeline.abort.abort();timeline.sync.dispose();
  }
  async startHistorySync(target,initial,active,generation,revision){
    const viewport=this.messages,view=this;
    const timeline={abort:new AbortController(),active,syncTarget:target,viewport,readFeedback:this.readFeedback,
      get compact(){return (view.conversation.clientWidth||viewport.clientWidth)<=720;},
      get following(){return view.reading?.following!==false;},
      set following(value){view.reading={...view.reading,following:value};},
      get before(){return view.historyPage?.before;},
      set before(value){view.historyPage={...view.historyPage,before:value};},
      get hasMore(){return !!view.historyPage?.hasMore;},
      set hasMore(value){view.historyPage={...view.historyPage,hasMore:value};},
      capture:()=>captureChatScrollAnchor(viewport,this.messageList),atBottom:()=>chatFollowsLatest(viewport),
      restore:(anchor,following)=>{this.reading={anchor,following,top:viewport.scrollTop};this.restoreReading();},
      historyStatus:()=>this.renderMessages(this.historyMessages),
      status:text=>{this.staleDetail();this.setStatus(text);},
      renderCachedContext:usage=>{
        if(active()&&!this.freshDetail){
          this.contextPreview=usage;this.renderContext();this.toolbar?.requestSync();
        }
      },
      syncNotice:()=>this.renderMessages(this.historyMessages),
      syncUnavailable:()=>{if(this.syncTimeline===timeline){this.stopSync();this.syncUnavailableRevision=revision;return this.detail(generation);}},
      renderSync:({rows,files,before,hasMore,value,cached,history,process})=>{
        if(!active())return;
        if(cached!==undefined)timeline.cached=cached;
        this.historyMessages=rows;if(!process)this.historyPage={before,hasMore};this.sessionFiles=files;
        if(value&&!history&&!process){
          this.applyDetail(value,!!cached);
          if(window.OfflineChatReader?.enabled)window.OfflineChatReader.showStatus?.(value.session?.offlineSync,value.session?.offlineGaps);
        }
        this.renderMessages(rows);
        if(!cached&&!history&&!process){
          for(const entry of this.messageNodes.values())entry.node.__loadReply?.();
          this.observeReplies(rows);
        }
      },
    };
    const sync=timeline.sync=new ChatTimelineSync({target,initial,host:timeline});
    timeline.syncRead=(...args)=>sync.read(...args);
    timeline.mergeSyncRecent=(...args)=>{sync.before=timeline.before;sync.hasMore=timeline.hasMore;return sync.mergeRecent(...args);};
    timeline.syncUpdates=()=>sync.updates();timeline.wakeSync=cursor=>sync.resume(cursor);timeline.cancelWatch=()=>sync.cancelWatch();
    Object.defineProperties(timeline,{syncLoop:{get:()=>sync.loop},syncEnabled:{get:()=>sync.enabled},receivedFreshPage:{get:()=>!!sync.value&&!timeline.cached}});
    this.syncTimeline=timeline;
    try{await sync.start();}catch(error){
      if(sync.unavailable(error))return timeline.syncUnavailable();
      if(active()&&!window.BridgePageLifecycle?.cancelled(error))timeline.status(error.message);
    }
    if(active()&&!target.offline)void sync.updates();
  }
  writeScope(sid=this.sid){return JSON.stringify([this.provider,sid,this.draftGateway,this.draftScope?.account||'',this.generation]);}
  hasPendingWrite(action=null){const scope=this.writeScope();return [...this.pendingWrites].some(write=>write.scope===scope&&(!action||write.action===action));}
  canStop(){const caps=this.state?.capabilities||{};return !this.stopping&&this.canMutate(true)&&caps.stop!==false&&(this.state?.status==='active'||caps.stop===true&&this.hasPendingWrite('send'));}
  canMutate(allowInFlightWrite=false){const client=this.clientStates?.find(row=>row.id===this.provider);if(globalThis.window?.OfflineChatReader?.enabled||!allowInFlightWrite&&this.stopping||this.resumeAttempt||!this.state||this.state.readOnly||!this.freshDetail&&!(allowInFlightWrite&&this.hasPendingWrite())||client?.enabled===false||this.state.connectionState==='detached'&&this.state.capabilities?.resume===true)return false;if(ClientIdentity.family(this.provider)==='claude'&&this.state.backend==='cli')return ['ready','active','awaiting'].includes(this.state.connectionState);return !client||client.connected===true||this.state.controlScope==='session'&&this.state.connectionState==='ready'&&client.historyAvailable===true;}
  canResume(){const client=this.clientStates?.find(row=>row.id===this.provider);return !globalThis.window?.OfflineChatReader?.enabled&&this.freshDetail&&client?.enabled!==false&&this.state?.capabilities?.resume===true&&(this.state.connectionState==='detached'||ClientIdentity.family(this.provider)==='claude'&&this.state.backend==='cli');}
  trackRuntime({operation,surface}){
    if(this.provider!=='antigravity'||!this.sid||this.state?.surfaceDirKey!==surface)return;
    if(this.launch)this.endRuntimeCheck(this.launch);
    if(operation!=='start'||!this.state.readOnly)return;
    this.launch={surface,key:this.visitKey(),generation:this.generation,pending:true,since:Date.now()};
    this.renderNotice();
    return this.launch;
  }
  endRuntimeCheck(launch){
    if(this.launch!==launch)return;
    this.launch=null;clearTimeout(launch.timer);launch.controller?.abort();
    this.renderNotice();
  }
  runtimeStarted(launch,connected){
    if(this.launch!==launch)return;
    launch.pending=false;launch.ready||=connected;launch.delay=1000;launch.until=Date.now()+45000;
    window.BridgeReadDiagnostics?.record('runtime-started',{provider:this.provider,since:launch.since});
    return this.checkRuntime(launch);
  }
  async checkRuntime(launch){
    const current=()=>this.launch===launch&&launch.generation===this.generation&&launch.key===this.visitKey()&&
      this.state?.surfaceDirKey===launch.surface&&!window.OfflineChatReader?.enabled;
    const foreground=()=>!document.hidden&&window.BridgeChatForeground!==false&&navigator.onLine!==false;
    if(!current())return this.endRuntimeCheck(launch);
    clearTimeout(launch.timer);
    if(!foreground()){launch.controller?.abort();return;}
    if(launch.pending||launch.busy||launch.expired)return;
    launch.busy=true;this.renderNotice();
    try{
      if(!launch.ready){
        launch.controller=new AbortController();
        const payload={action:'antigravity-runtime',operation:'status',surface:launch.surface};
        const result=await ClientLifecycle.request(signal=>this.request('/api/clients',payload,signal,current),
          {signal:launch.controller.signal,timeout:5000,uncertain:false});
        launch.ready||=result.connected===true;
      }
      if(launch.ready&&current()&&foreground()){
        if(!launch.reported){
          launch.reported=true;this.renderNotice();
          window.BridgeReadDiagnostics?.record('runtime-ready',{provider:this.provider,since:launch.since});
          this.refreshClients?.();
        }
        // An in-flight snapshot can still describe the history-only runtime.
        await this.syncTimeline?.sync.starting;
        if(current()&&foreground())await this.detail(launch.generation,{refresh:true});
      }
    }catch{ /* Retry reads only. Never repeat a launch. */ }
    finally{launch.controller=null;launch.busy=false;}
    if(!current())return this.endRuntimeCheck(launch);
    if(!foreground())return;
    if(Date.now()>=launch.until){
      launch.expired=true;this.renderNotice();
      window.BridgeReadDiagnostics?.record('runtime-timeout',{provider:this.provider,since:launch.since});
      return;
    }
    launch.timer=setTimeout(()=>this.checkRuntime(launch),launch.delay);
    launch.delay=Math.min(6000,launch.delay*2);
  }
  resumeStorageKey(){
    return this.draftGateway&&this.sid?'desktop-resume:'+this.provider+':'+JSON.stringify([this.draftGateway,this.sid]):'';
  }
  savedResumeId(){
    const key=this.resumeStorageKey();if(!key)return null;
    const id=sessionStorage.getItem(key);
    return typeof id==='string'&&/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(id)?id:null;
  }
  resetResume(finished=false){
    const attempt=this.resumeAttempt;this.resumeAttempt=null;this.resumeSelected=null;
    if(attempt){clearTimeout(attempt.timer);attempt.controller?.abort();}
    if(finished){const key=attempt?.key||this.resumeStorageKey();if(key)sessionStorage.removeItem(key);}
  }
  forgetResumes(provider){
    if(!provider||provider===this.provider)this.resetResume();
    const prefix='desktop-resume:'+(provider?provider+':':'');
    for(let i=sessionStorage.length-1;i>=0;i--){const key=sessionStorage.key(i);if(key?.startsWith(prefix))sessionStorage.removeItem(key);}
  }
  continueChat(){
    if(!this.canResume())return;
    if(this.state?.capabilities?.progressiveResume!==true)return this.mutate('resume',{});
    if(this.resumeAttempt)return;
    this.resumeSelected=null;
    const key=this.resumeStorageKey(),id=this.savedResumeId()||this.requestId();
    if(key)sessionStorage.setItem(key,id);
    this.invalidateReads(this.provider);this.resumeAttempt={id,sid:this.sid,key,delay:1000,timeout:12000};
    this.error.textContent='';this.renderNotice();
    return this.checkResume(this.resumeAttempt);
  }
  async checkResume(attempt){
    if(!attempt||attempt!==this.resumeAttempt||attempt.controller)return;
    clearTimeout(attempt.timer);attempt.timer=null;
    if(document.hidden||this.root.hidden||!this.isChatOpen||this.previewOnly||this.sid!==attempt.sid)return;
    if(this.workbench.isFileVisible)return;
    if(navigator.onLine===false){attempt.waitingNetwork=true;this.renderNotice();return;}
    const controller=new AbortController(),started=Date.now();attempt.controller=controller;attempt.wake=false;
    const timeout=setTimeout(()=>controller.abort(),attempt.timeout);
    try{
      const result=await this.request(this.path('resume',null),{sessionId:attempt.sid,id:attempt.id,progressive:true},controller.signal,()=>this.resumeAttempt===attempt);
      if(attempt!==this.resumeAttempt||document.hidden||this.root.hidden||this.workbench.isFileVisible)return;
      const elapsed=Date.now()-started;
      attempt.timeout=Math.min(90000,Math.max(12000,attempt.timeout*.8,elapsed*2));
      if(result.status==='ready'){
        this.resetResume(true);this.invalidateReads(this.provider);this.renderNotice();this.updateComposer();
        const generation=this.generation,sid=this.sid,current=()=>this.generation===generation&&this.sid===sid;
        try{await this.detail(generation);}catch(error){if(current())this.showReadFailure(error);}
        return;
      }
      if(result.status!=='pending')throw Error(result.message||'未能接续原会话，请重试');
      attempt.waitingNetwork=false;
      if(Number.isInteger(result.progress)&&result.progress!==attempt.progress){attempt.delay=1000;attempt.progress=result.progress;}
      attempt.delay=Math.max(attempt.delay,Math.min(12000,elapsed));
    }catch(error){
      if(attempt!==this.resumeAttempt)return;
      if(error.name==='AbortError'||error.name==='TypeError'||error.name==='SyntaxError'&&error.status===200||[408,429,500,502,503,504,520,521,522,523,524,530].includes(error.status)){
        attempt.waitingNetwork=true;
        if(controller.signal.aborted&&!attempt.wake)attempt.timeout=Math.min(90000,attempt.timeout*2);
      }else{
        this.resetResume(true);this.error.textContent=BridgeI18n.t(error.message);this.setStatus('连接失败');this.renderNotice();this.updateComposer();this.refresh();return;
      }
    }finally{clearTimeout(timeout);attempt.controller=null;}
    if(attempt!==this.resumeAttempt)return;
    this.renderNotice();
    if(!document.hidden&&!this.root.hidden&&navigator.onLine!==false){
      attempt.timer=setTimeout(()=>this.checkResume(attempt),attempt.wake?0:attempt.delay);
      attempt.delay=Math.min(12000,attempt.delay*2);
    }
  }
  staleDetail(){this.liveVisits.delete(this.visitKey());this.freshDetail=false;this.queued=[];this.notificationRead=null;this.renderRequests([]);this.requestStamp='';this.updateComposer();}
  showReadFailure(error){
    if(window.BridgePageLifecycle?.cancelled(error))return;
    this.readFeedback?.fail();
    this.staleDetail();
    this.detailFailure=error.message;
    if(!this.state){
      this.title.textContent=this.rows.find(row=>row.id===this.sid)?.title||BridgeI18n.t('聊天');
      this.messageList.replaceChildren();
    }
    this.setStatus('连接失败');this.renderNotice();
  }
  applyDetail(value,cached=false){
    if(!cached){this.detailFailure='';this.historyCachePending=null;this.contextPreview=null;this.contextAccount=value.draftAccountIdentity??value.session?.draftAccountIdentity;}
    if(!value.session){this.showReadFailure(Error('尚未连接'));return;}
    this.contextOffline=!cached&&value.connected===false;
    const offline=globalThis.window?.OfflineChatReader?.enabled;
    this.freshDetail=!cached&&!offline&&value.connected!==false;
    this.notificationRead=this.freshDetail&&!value.loadingHistory&&!value.session.loadingHistory?value.notificationRead:null;
    if(!cached&&!offline)this.bindDraftScope(value);
    this.state={...value.session,modelCatalogIdentity:value.modelCatalogIdentity??value.session.modelCatalogIdentity??'',capabilities:value.capabilities||value.session.capabilities||{},maxRequestBytes:value.maxRequestBytes||value.session.maxRequestBytes||0};
    if(!cached&&this.workbench.current&&this.state.access?.gateway==='rust'){
      this.workbench.current.access=this.state.access;
      this.workbench.current.cwd=this.state.cwd;
    }
    if(this.launch&&this.state.connectionState==='ready'&&this.canMutate(true)){
      window.BridgeReadDiagnostics?.record('runtime-confirmed',{provider:this.provider,since:this.launch.since});
      this.endRuntimeCheck(this.launch);
    }
    if(this.freshDetail)this.syncQuotaHistory();
    this.queued=!cached&&!offline&&(Array.isArray(value.queued)?value.queued:Array.isArray(value.submissions)?value.submissions:[])||[];
    if(!cached)this.rememberLiveVisit();
    if(this.freshDetail&&value.draftAccountIdentity&&this.sid){
      void window.BridgeOfflineComposer?.observe({provider:this.provider,host:'local',session:this.sid},{
        gateway:this.draftGateway||window.BridgeChatSyncCache?.owner?.gatewayId,account:value.draftAccountIdentity,canSend:this.canMutate()&&this.state.capabilities.send===true,title:this.state.title,
      }).catch(()=>{});
    }
    // Capture the old viewport before changing the header, composer or approvals.
    // Restore it once the new controls and messages share their final layout.
    const refreshHistory=!this.syncTimeline&&!(value.loadingHistory&&!value.messages?.length&&this.historyMessages?.length);
    const compact=refreshHistory?this.measureMessageLayout():undefined;
    this.title.textContent=this.state.title;
    this.setStatus(cached?(this.warmVisit()?'已连接':'正在连接…'):value.readOnly?(this.state.runtime==='ssh'?'只读':'本机历史（只读）'):
      this.state.backend==='cli'&&this.canResume()?'可继续':!this.canMutate(true)?(this.state.backend==='cli'?'历史记录':'尚未连接'):
      this.state.requests?.length?'等待回应':this.state.status==='active'?'运行中':'已连接');
    this.updateComposer();
    const actionable=this.canMutate(),requests=actionable?this.state.requests||[]:[];
    const stamp=ChatApprovalUI.identity([requests,BridgeI18n.language(),this.writeScope(),actionable]);
    if(stamp!==this.requestStamp){this.renderRequests(requests,actionable);this.requestStamp=stamp;}
    const parent=this.state.sideChatParent?.id;
    this.label(this.back,parent?'返回主聊天':'返回聊天列表');
    if(!cached&&parent&&parent!==this.sid&&this.workbench.current?.id!==parent){
      this.workbench.open(this.sid,'local',{rootId:parent,title:this.state.title,cwd:this.state.cwd});
    }
    if(this.workbench.current){
      if(this.freshDetail&&this.workbench.current.id===this.sid)this.workbench.bindWorkspace?.(this.state.cwd,this.contextAccount,this.draftGateway);
      const active=this.workbench.current,tab=active.files.find(row=>row.chatId===this.sid);
      if(tab&&this.state.title&&tab.name!==this.state.title){tab.name=this.state.title;this.workbench.paint();}
      active.capabilities={...active.capabilities,referenceDelivery:this.state.capabilities.referenceDelivery,tasks:this.state.capabilities.tasks===true,sideChat:!cached&&this.state.capabilities.sideChat===true};
    }
    this.detailNotice=value.notice||'';this.renderNotice();if(!cached)this.updateActivity([this.state]);this.renderIndicators();
    if(refreshHistory)this.applyHistory(value,cached,compact);
    this.readFeedback?.contentChanged();
    if(!cached&&!this.syncTimeline){
      if(value.loadingHistory||value.session.loadingHistory)this.readFeedback?.pending?.();
      else this.readFeedback?.finish();
    }
    if(!cached){
      const reads=window.BridgeOfflineReads,route=this.offlineRoute();
      if(reads?.active())void reads.load(route);
      else if(this.freshDetail&&this.state.quotaWindows?.length)
        reads?.save(route,this.contextAccount,'quota',{value:this.quotaValue()},this.state.quotaUpdatedAt);
      const scope=this.historyCacheScope();
      if(scope&&Array.isArray(value.messages)&&!value.loadingHistory){
        const {id,title,cwd,model,effort,backend}=value.session;
        window.BridgeChatHistoryCache?.write(scope,'timeline-recent-v1',{session:{id,title,cwd,model,effort,backend,readOnly:true,requests:[],capabilities:{}},messages:value.messages.slice(-40),files:value.files||[],connected:false});
      }
      if(this.canMutate()&&this.savedResumeId()){
        this.resetResume(true);
      }else if(this.canResume()&&this.state.capabilities.progressiveResume===true&&!this.resumeAttempt&&
               (this.resumeSelected===this.sid||this.savedResumeId())){
        this.continueChat();
      }
      if(this.canMutate()&&this.state.capabilities.slashCommands===true)this.ensureNativeCommands();
      this.onDetailReady?.();
    }
  }
  nativeCommandKey(sid=this.sid,state=this.state,provider=this.provider){
    const caps=state?.capabilities;
    if(!sid||!caps||caps.slashCommands!==true&&caps.skills!==true)return '';
    return JSON.stringify([this.draftGateway||'',provider,sid,state.cwd||'',this.draftScope?.account||'',state.model||'',state.effort||'',state.modelCatalogIdentity||'',state.skillCatalogRevision||'',state.backend||'',caps.slashCommands===true]);
  }
  rememberCommands(key,value){
    if(!key||value?.pluginError)return;
    const native=this.state?.capabilities?.slashCommands===true;
    if(native&&Array.isArray(value?.commands)){
      const commands=[],shortcuts=new Map();
      for(const row of value.commands){
        if(row.category==='skill')shortcuts.set(row.id,row);
        else commands.push(row);
      }
      this.nativeCommands.set(key,{commands,shortcuts});
    }
    if(!native&&Array.isArray(value?.skills)){
      const legacy=ClientIdentity.family(this.provider)==='deepseek'&&value.nativeSkillCommands!==true;
      const skills=legacy||value.capabilities?.skills===false?[]:value.skills.filter(row=>row?.id&&row.kind!=='plugin'&&row.selectable!==false&&row.enabled!==false)
        .map(({id,name})=>({id,name}));
      this.nativeCommands.set(key,{skills});
    }
    if(this.nativeCommands.size>32)this.nativeCommands.delete(this.nativeCommands.keys().next().value);
  }
  async ensureNativeCommands(force=false){
    const sid=this.sid,provider=this.provider,state=this.state,generation=this.generation;
    const key=this.nativeCommandKey(sid,state,provider);
    const epoch=this.readEpoch,providerEpoch=this.providerReadEpochs.get(provider)||0,current=()=>generation===this.generation&&epoch===this.readEpoch&&providerEpoch===(this.providerReadEpochs.get(provider)||0)&&key===this.nativeCommandKey();
    if(!key||!this.canMutate()||this.busy||this.toolbar?.localCompose)return null;
    if(!force&&this.nativeCommands.has(key))return this.nativeCommands.get(key);
    if(!force&&this.nativeCommandsLoading.has(key))return this.nativeCommandsLoading.get(key);
    const task=(async()=>{
      try{
        const query={section:state.capabilities.slashCommands===true?'commands':'skills',...(force?{refresh:'true'}:{})};
        const value=await this.request(this.path('catalog',sid,provider,query));
        if(!current())return null;
        this.rememberCommands(key,value);
        this.commands?.refresh();
        return this.nativeCommands.get(key)||null;
      }catch{
        return null;
      }finally{
        if(this.nativeCommandsLoading.get(key)===task)this.nativeCommandsLoading.delete(key);
      }
    })();
    this.nativeCommandsLoading.set(key,task);
    return task;
  }
  nativeCommandActions(name){
    if(this.state?.capabilities?.slashCommands!==true)return [];
    const cached=this.nativeCommands.get(this.nativeCommandKey());
    const ready=this.canMutate()&&!this.busy&&!this.toolbar.localCompose&&this.state?.capabilities?.send===true;
    const active=this.state?.status==='active';
    const disabledReason=active?'原会话运行中，排队或插话暂不支持 /指令 与 Skill，请等待当前回复结束后直接发送':!ready?'此指令当前不可用，请使用菜单中的可用选项。':'';
    const enabled=ready&&!active;
    const rows=cached?.commands||[],shortcut=name&&cached?.shortcuts?.get(name);
    const result=(shortcut?[...rows,shortcut]:rows).map(cmd=>({
      id:cmd.id,
      label:typeof ComposerCommands==='function'?ComposerCommands.nativeLabel(cmd):cmd.description||cmd.name||cmd.id,
      description:cmd.description,
      category:cmd.category,
      enabled,
      disabledReason,
      native:true,
      args:true,
    }));
    const compact=result.find(row=>row.id==='compact');
    if(compact){
      const action=this.contextUsage.compactAction();
      if(!action)return result.filter(row=>row!==compact);
      if(!action.enabled)Object.assign(compact,action);
    }
    return result;
  }
  async createSideQuestion(session,text,fromInput=false){
    if(!session||this.workbench.current!==session||session.id!==this.sid||!this.canMutate()||this.busy||
      !this.state?.capabilities?.sideChat||this.toolbar.localCompose){
      this.notify(BridgeI18n.t('请在在线主聊天中发起侧边提问'));return false;
    }
    if(fromInput&&(this.attachments.rows?.length||this.selectedSkills().size||this.quotes?.quotes?.length)){
      this.notify(BridgeI18n.t('侧边问题仅支持纯文本，请先移除附件、引用和 Skill'));return false;
    }
    const scope=this.writeScope(),raw=this.input.value,active=session.active;
    const body={text:text.trim()};
    if(this.state.access?.gateway==='rust')body.expectedState=this.state.sideChatTarget;
    const result=await this.mutate('create-side-chat',body);
    if(!result?.sessionId||scope!==this.writeScope()||this.workbench.current!==session)return false;
    if(fromInput&&this.input.value===raw){this.input.value='';this.input.dispatchEvent(new Event('input',{bubbles:true}));}
    if(result.notice)this.notify(BridgeI18n.t(result.notice));
    if(session.active!==active||!this.isChatOpen)return true;
    await this.openWorkbenchChat(result.sessionId,session.host,text.trim().slice(0,60));
    return true;
  }
  buildCommandActions(name){
    const agy=ClientIdentity.family(this.provider)==='antigravity';
    const review=agy?DesktopReview.commands(this):[];
    if(agy&&this.state?.capabilities?.sideChat===true){
      review.push({id:'btw',aliases:['side'],label:'侧边聊天',args:true,enabled:this.canMutate()&&!this.busy&&!this.toolbar.localCompose,
        handle:question=>{
          const session=this.workbench.current;
          if(question.trim())return this.createSideQuestion(session,question,true);
          this.input.value='';this.input.dispatchEvent(new Event('input',{bubbles:true}));
          this.workbench.sideChat();
        }});
    }
    const reserved=new Set(review.flatMap(row=>[row.id,...(row.aliases||[])]));
    if(agy){reserved.add('side');reserved.add('btw');}
    const native=[...review,...this.nativeCommandActions(name).filter(row=>!reserved.has(row.id)&&
      (row.category==='system'||!ComposerCommands.known.has(row.id)))];
    const nativeIds=new Set(native.map(row=>row.id));
    const controls=ComposerCommands.controls({model:this.modelButton,skills:this.skillsButton,permissions:this.permissionsButton,context:this.contextUsage,workMode:this.workMode})
      .filter(row=>!nativeIds.has(row.id)&&!(this.state?.capabilities?.slashCommands===true&&['plan','goal'].includes(row.id)));
    const extra=(this.commandActions?.()||[]).filter(row=>!nativeIds.has(row.id));
    if(!name||nativeIds.has(name)||reserved.has(name))return [...native,...controls,...extra];
    const skills=this.nativeCommands.get(this.nativeCommandKey())?.skills;
    const picks=ComposerCommands.skillActions(skills,{
      name,
      enabled:this.canMutate()&&!this.busy&&!this.toolbar.localCompose&&this.state?.capabilities?.send===true,
      select:skill=>this.selectSkill(skill,true),
    });
    return [...native,...controls,...extra,...picks];
  }
  renderNotice(){
    if(this.resumeAttempt){const message=this.resumeAttempt.waitingNetwork?'正在等待网络恢复…':'正在接续原会话…';this.setStatus(message);this.notice.textContent=BridgeI18n.t(message);this.notice.hidden=false;return;}
    if(this.launch){
      const launch=this.launch;
      this.notice.textContent=BridgeI18n.t(launch.expired?'原会话尚未连接':launch.ready?'正在确认原会话…':'正在启动 {name}…')
        .replace('{name}',launch.surface==='app'?'App':launch.surface.toUpperCase());
      if(launch.expired)this.notice.append(this.button('重新检查',()=>{
        launch.expired=false;launch.ready=false;launch.reported=false;launch.since=Date.now();
        return this.runtimeStarted(launch,false);
      }));
      this.notice.hidden=false;return;
    }
    const backend=this.state?.backend||this.rows.find(row=>row.id===this.sid)?.backend;
    if(this.provider==='claude'&&['code','cowork'].includes(backend)&&!window.OfflineChatReader?.enabled){
      const client=this.clientStates?.find(row=>row.id===this.provider);
      if(client?.enabled&&!client.connected&&!client.operationUncertain&&!client.operationFailure?.uncertain){
        const state=ClientLifecycle.connection(client);
        const action=state.canReconnect&&this.reconnectClient?this.connectionReconnect:
          state.canInitialize&&this.initializeClient?this.connectionInitialize:null;
        if(action){
          this.notice.textContent=BridgeI18n.t(state.label);
          this.notice.append(this.button(action.textContent,()=>action.click()));
          this.notice.hidden=false;return;
        }
      }
    }
    if(this.detailFailure){this.notice.textContent=BridgeI18n.t(this.detailFailure);this.notice.append(this.readRetry);this.notice.hidden=false;return;}
    if(this.provider==='antigravity'&&this.state?.readOnly&&this.startAntigravity&&!this.previewOnly&&!window.OfflineChatReader?.enabled){
      const surface=this.state.surfaceDirKey,client=this.clientStates?.find(c=>c.id===this.provider);
      const control=ClientLifecycle.antigravityControl(client,surface);
      if(control?.payload.operation==='start'){
        this.notice.textContent=BridgeI18n.t('本机历史（只读）');
        const button=this.button(control.label,()=>this.startAntigravity(surface));
        this.notice.append(button);this.notice.hidden=false;return;
      }
    }
    const showResume=this.canResume()&&this.state?.backend!=='cli';
    this.notice.textContent=BridgeI18n.t(this.detailNotice||(showResume?'可先阅读聊天历史；继续时将恢复原会话。':''));
    this.notice.hidden=!this.detailNotice&&!showResume;
    if(showResume)this.notice.append(this.resumeButton);
  }
  sendingHere(target=this.sendingTarget){return !!target&&target.provider===this.provider&&target.sid===this.sid&&target.gateway===this.draftGateway&&target.account===(this.draftScope?.account||'');}
  canReference(){
    const caps=this.state?.capabilities;
    return caps?.projectReferences===true&&(!!this.state.cwd||caps.hostReferences===true);
  }
  updateComposer(){
    const draft=this.draftScope;
    const unresolved=draft?.gateway===this.draftGateway&&draft?.provider===this.provider&&draft?.session===this.sid&&
      !this.sendingHere()&&this.composerDrafts?.pending(draft);
    this.manageMessages.hidden=!unresolved&&(!this.unconfirmedScope||this.unconfirmedScope!==this.writeScope());
    const reader=globalThis.window?.OfflineChatReader;
    this.toolbar?.setOfflineRoute?.(this.offlineRoute(),!!reader?.enabled,this.offlineDraft,this.draftScope?.account||this.contextAccount,!reader?.enabled||reader.composerWritable!==false);
    this.renderLiveProgress();
    this.documentsButton.hidden=!this.chatDocuments().length;
    if(this.state&&(this.freshDetail||!this.warmVisit())){renderChatProgress(this.progress,{liveProgress:this.liveProgressStrip.hidden?this.state.liveProgress:null,agentName:this.clientStates?.find(row=>row.id===this.provider)?.name||this.provider,active:this.state.status==='active',compacting:this.state.contextCompacting,waiting:!!this.state.requests?.length,blocked:['blocked','failed','error'].includes(this.state.turnStatus||this.state.status),connected:this.canMutate(true),fresh:this.freshDetail});}else this.progress.hidden=true;
    this.renderQueuedStrip();

    const state=this.state,caps=state?.capabilities||{},active=state?.status==='active',ready=this.canMutate(),activeTasks=caps.tasks===true&&ready&&Number.isInteger(state?.activeTaskCount)&&state.activeTaskCount>0?state.activeTaskCount:0;this.activeTasksButton.hidden=!activeTasks;if(activeTasks){const taskLabel=BridgeI18n.t('子任务 ({count})').replace('{count}',activeTasks);if(this.activeTasksButton.textContent!==taskLabel)this.activeTasksButton.textContent=taskLabel;this.activeTasksButton.title=BridgeI18n.t('查看运行中的子代理和后台任务');this.activeTasksButton.setAttribute('aria-label',taskLabel);}else{if(this.activeTasksButton.textContent)this.activeTasksButton.textContent='';this.activeTasksButton.removeAttribute('title');this.activeTasksButton.removeAttribute('aria-label');}this.modelName.textContent=(state?.modelDisplayName??state?.model)||BridgeI18n.t('模型');delete this.modelName.dataset.i18n;this.modelEffort.textContent=state?.effort?'· '+state.effort:'';this.modelEffort.hidden=!state?.effort;this.modelButton.title=[this.modelName.textContent,state?.effort,typeof FastModeControl!=='undefined'&&FastModeControl.mark?.(this.modelButton,state)&&BridgeI18n.t('Fast 模式')].filter(Boolean).join(' · ');this.modelButton.disabled=!this.sid||!window.BridgeOfflineReads?.active()&&(!ready||!!this.busy||caps.models!==true);
    const permission=state?.permissionLabel||({'default':'默认权限','acceptEdits':'允许文件编辑','plan':'计划模式','bypassPermissions':'完全访问'}[state?.permissionMode])||state?.permissionMode||'权限';this.permissionsButton.dataset.permissionMode=state?.permissionMode||'';permissionLabel(this.permissionsButton,state?.permissionMode,permission);this.renderContext();
    const resumable=this.canResume(),cliResume=resumable&&state?.backend==='cli';
    if(cliResume&&this.resumeButton.parentElement!==this.status.parentElement)this.status.parentElement.insertBefore(this.resumeButton,this.status);
    this.status.hidden=cliResume;
    this.resumeButton.classList.toggle('status',cliResume);
    this.resumeButton.textContent=BridgeI18n.t('继续会话');this.resumeButton.hidden=!resumable;this.resumeButton.disabled=!!this.busy||!resumable;
    const canAttach=caps.attachments===true,canReference=this.canReference();this.attachmentInput.accept=(caps.uploadFiles===true||ClientIdentity.family(this.provider)==='claude'&&state?.backend==='cli')?'':'image/png,image/jpeg,image/gif,image/webp';this.attachButton.hidden=false;this.form.classList.add('ds-has-attachments');if(this.attachments){const locked=!ready||!!this.busy||!canAttach&&!canReference&&caps.skills!==true;if(this.attachments.locked!==locked)this.attachments.setLocked(locked);this.attachmentList.hidden=!this.attachments.rows.length&&!this.attachments.error;}
    this.attachButton.title=BridgeI18n.t('添加文件或图片')+(state?.maxRequestBytes?' · '+BridgeI18n.t('消息和图片编码后合计最多 10 MiB'):'');this.skillsButton.hidden=false;this.skillsButton.disabled=!ready||!!this.busy||caps.skills!==true;this.renderSkillPills();
    this.syncDraftSend(ready);this.stop.disabled=!this.canStop();this.stop.hidden=!(active||caps.stop===true&&this.hasPendingWrite('send'))||caps.stop===false;this.permissionsButton.hidden=false;this.permissionsButton.disabled=!ready||!!this.busy||caps.permissions!==true;this.mode.disabled=!ready||!!this.busy||caps.send!==true;
    this.mode.options[0].disabled=caps.sendModes?.send===false;this.mode.options[1].disabled=caps.queue!==true||caps.sendModes?.queue===false;const steer=this.mode.options[2];steer.disabled=caps.steer!==true||caps.sendModes?.steer===false;
    this.syncWorkModes(ready);
    this.renderQuotaTool();
    for(const [control,values] of [[this.modelButton,[caps.models]],[this.skillsButton,[caps.skills]],[this.permissionsButton,[caps.permissions]],[this.attachButton,[caps.attachments,caps.projectReferences,caps.skills]],[this.workMode,[caps.plan,caps.goal]]]){const capabilityState=values.some(value=>value===true)?'supported':values.every(value=>value===false)?'unsupported':'unknown';control.dataset.capabilityState=capabilityState;if(capabilityState!=='supported')control.title=BridgeI18n.t(capabilityState==='unsupported'?'当前接入不支持此功能':'正在确认可用功能…');else if(control===this.skillsButton||control===this.permissionsButton)control.title='';}
    this.toolbar?.sync();this.commands?.refresh();
  }
  renderQueuedStrip(){
    const items=ClientIdentity.family(this.provider)==='antigravity'&&this.sid&&!globalThis.window?.OfflineChatReader?.enabled&&Array.isArray(this.queued)?this.queued:[];
    const stamp=JSON.stringify([items,BridgeI18n.language(),this.provider,this.sid]);
    if(this.queuedStamp===stamp)return;
    this.queuedStamp=stamp;
    this.queuedStrip.hidden=!items.length;
    if(!items.length){this.queuedStrip.replaceChildren();return;}
    const first=items[0],info=this.node('div','ds-queued-info'),summary=this.node('strong','',BridgeI18n.t('待发送队列（{count}）').replace('{count}',items.length));
    const preview=this.node('span','ds-queued-preview',BridgeI18n.t(first.mode==='steer'?'插话':'排队')+' · '+(first.text||''));
    info.append(summary,preview);
    const manage=this.button('管理队列',()=>this.onManageMessages?.());manage.className='plain';
    this.queuedStrip.replaceChildren(info,manage);
  }
  renderLiveProgress(){
    const live=ClientIdentity.family(this.provider)==='antigravity'&&this.state?.status==='active'&&!this.state.requests?.length&&this.canMutate()?this.state.liveProgress:null;
    const focus=typeof live?.focus==='string'?live.focus.trim():'';
    const steps=Array.isArray(live?.steps)?live.steps.filter(step=>step&&typeof step.title==='string'&&step.title.trim()):[];
    if(!focus&&!steps.length){
      this.liveProgressStrip.hidden=true;this.liveProgressStamp='';
      if(this.liveProgressStrip.children.length)this.liveProgressStrip.replaceChildren();
      return;
    }
    const stamp=JSON.stringify([this.provider,this.sid,focus,steps,BridgeI18n.language()]);
    if(this.liveProgressStamp===stamp&&!this.liveProgressStrip.hidden)return;
    const wasOpen=!!this.liveProgressStrip.querySelector?.('.ds-live-progress-details')?.open;
    this.liveProgressStamp=stamp;
    const activeStep=steps.find(step=>step.status==='in_progress');
    const titleText=focus||activeStep?.title||BridgeI18n.t('当前进度');
    const done=steps.filter(step=>step.status==='done').length;
    const head=this.node(steps.length?'summary':'div','ds-live-progress-head');
    const dot=this.node('i','ds-live-progress-dot');dot.setAttribute('aria-hidden','true');
    const label=this.node('span','ds-live-progress-focus',titleText);label.title=titleText;
    head.append(dot,label);
    if(steps.length){
      const count=this.node('span','ds-live-progress-count',done+'/'+steps.length);
      count.setAttribute('aria-label',BridgeI18n.t('已完成步骤')+' '+done+'/'+steps.length);
      head.append(count);
      const details=this.node('details','ds-live-progress-details');details.open=wasOpen;
      const list=this.node('ul','ds-live-progress-steps');
      const marks={done:'✓',in_progress:'•',pending:'○',skipped:'–',failed:'!'};
      for(const step of steps){
        const item=this.node('li','ds-live-progress-step is-'+(step.status||'pending'));
        const mark=this.node('span','ds-live-progress-mark',marks[step.status]||'○');mark.setAttribute('aria-hidden','true');
        item.append(mark,this.node('span','ds-live-progress-title',step.title.trim()));
        list.append(item);
      }
      details.append(head,list);
      this.liveProgressStrip.replaceChildren(details);
    }else{
      this.liveProgressStrip.replaceChildren(head);
    }
    this.liveProgressStrip.hidden=false;
  }
  loadQueuedDraft(text){
    if(typeof text!=='string'||!text||!this.draftScope||!this.composerDrafts)return false;
    const next=this.input.value.trim()?this.input.value+'\n\n'+text:text;
    if(next.length>100000)return false;
    const saved=this.composerDrafts.save(this.draftScope,{...this.draftFields(),text:next,selectionStart:next.length,selectionEnd:next.length});
    if(!saved)return false;
    this.restoringDraft=true;this.input.value=next;this.restoringDraft=false;
    this.draftTouched=true;this.toolbar?.setCollapsed(false);this.resizeInput();this.updateComposer();this.input.focus();
    return true;
  }
  syncWorkModes(ready=this.canMutate()){
    const caps=this.state?.capabilities||{},mode=this.toolbar?.actionMode()||'send';
    this.workMode.hidden=false;
    this.workModes.render(this.state,mode,!!this.busy||!ready);
    this.workMode.disabled=this.workMode.disabled||mode!=='send'||caps.plan!==true&&caps.goal!==true;
  }
  syncDraftSend(ready=this.canMutate()){
    const caps=this.state?.capabilities||{},rows=this.attachments.rows;
    const disabled=!ready||!!this.busy||caps.send!==true||caps.projectReferences!==true&&rows.some(row=>row.reference)||
      !this.attachments.ready()||this.overRequestLimit(rows)||[...this.selectedSkills().values()].some(skill=>skill.invalid);
    if(this.send.disabled!==disabled)this.send.disabled=disabled;
    this.toolbar?.requestSync();
  }
  openOfflineRead(kind){
    const route=this.offlineRoute();
    return window.BridgeOfflineReads?.open(route,kind,()=>this.isChatOpen&&this.sid===route.session&&this.provider===route.provider,()=>this.contextAccount);
  }
  renderContext(){
    const reads=window.BridgeOfflineReads,route=this.offlineRoute();
    if(reads?.active()&&route){
      this.contextUsage.update({...reads.snapshot(route,this.contextAccount)?.usage,id:this.sid,
        scope:this.historyCacheScope()||JSON.stringify([this.draftGateway,this.provider,this.sid]),offline:true,readOnlyPreview:true});
      return;
    }
    if(this.freshDetail)reads?.saveUsage(route,this.contextAccount,this.state);
    const preview=this.contextPreview;
    this.contextUsage.update(this.sid&&(preview||this.state)?{
      ...this.state,...preview,id:this.sid,
      scope:this.historyCacheScope()||JSON.stringify([this.draftGateway,this.provider,this.sid]),
      account:this.contextAccount,
      capabilities:preview||this.state?.readOnly?undefined:this.state?.capabilities,
      connected:!preview&&this.freshDetail&&this.canMutate()||undefined,
      offline:!!window.OfflineChatReader?.enabled||this.contextOffline===true,
      preview:!!preview||!this.freshDetail,busy:!!this.busy
    }:null);
  }
  contextDetails(){this.contextUsage.open();}
  resizeInput(){this.toolbar?.resizeInput();}
  observeReplies(rows){
    if(!this.freshDetail||!this.state)return;
    const scope=JSON.stringify([this.provider,this.sid,this.contextAccount]);
    window.BridgeReadAloud?.fresh(this.messages,rows,scope,this.state,row=>this.syncMessageText(row));
  }
  applyHistory(value,cached=false,compact){
    const incoming=value.messages||[],previous=this.historyMessages||[];
    if(!cached&&this.reading?.following===false&&previous.length&&incoming.length&&value.history?.hasMore&&
       !incoming.some(row=>previous.some(old=>old.id!=null&&old.id===row.id))){
      // A bounded recent page can outrun a reader's old window. Keep it until
      // the reader chooses latest; lack of overlap is not evidence of deletion.
      this.deferredHistory=value;this.renderMessages(previous,compact);return;
    }
    this.deferredHistory=null;
    const overlap=incoming.length?previous.findIndex(message=>message.id!=null&&message.id===incoming[0].id):-1;
    // Keep a previously loaded prefix only when the newest page overlaps it.
    // Rollback/replacement without an overlap explicitly replaces the display.
    let prefix=overlap>0?previous.slice(0,overlap):[];
    // Use the current native page's cursor rather than inventing one from an ID.
    if(!cached&&!this.historyBusy&&value.history?.before&&chatShouldSlideHistory(prefix.length+incoming.length,this.reading?.following!==false))prefix=[];
    this.historyMessages=[...prefix,...incoming];
    this.sessionFiles=prefix.length?Array.from(new Map([...(this.sessionFiles||[]),...(value.files||[])].map(file=>[file.id,file])).values()):value.files||[];
    if(!prefix.length||!this.historyPage)this.historyPage=cached?null:value.history||null;
    this.renderMessages(this.historyMessages,compact);
    if(!cached&&!value.loadingHistory)this.observeReplies(incoming);
  }
  async loadOlderHistory(){
    if(this.historyBusy||!this.historyPage?.hasMore)return;
    const generation=this.generation,sid=this.sid,provider=this.provider,revision=this.detailRevision;
    this.historyRetry=false;
    const before=this.historyPage.before;
    this.historyBusy=true;this.renderMessages(this.historyMessages||[]);
    try{
      if(this.syncTimeline){await this.syncTimeline.sync.readOlder(before,100);return;}
      const result=await readChatHistoryBatch(async cursor=>{
        const value=await this.request(this.path('detail',sid,provider)+'&'+new URLSearchParams({historyBefore:cursor,historyLimit:100}));
        return {...value,rows:value.messages||[],before:value.history?.before,hasMore:value.history?.hasMore};
      },before,{known:new Set((this.historyMessages||[]).map(row=>row.id)),
        current:()=>generation===this.generation&&sid===this.sid&&provider===this.provider&&revision===this.detailRevision});
      if(result.cancelled)return;
      // Historical pages never replace current requests, access or status.
      const existing=this.historyMessages||[],ids=new Set(existing.map(message=>message.id)),older=new Map(),files=new Map();
      for(const value of [...result.pages].reverse()){
        for(const row of value.rows)if(!ids.has(row.id))older.set(row.id,row);
        for(const file of value.files||[])files.set(file.id,file);
      }
      this.reading={following:false,top:this.messages.scrollTop,anchor:captureChatScrollAnchor(this.messages,this.messageList)};
      this.historyMessages=[...older.values(),...existing];
      if(result.pages.length)this.historyPage=result.pages.at(-1).history||null;
      this.sessionFiles=Array.from(new Map([...files.values(),...(this.sessionFiles||[])].map(file=>[file.id,file])).values());
      this.historyRetry=!!(result.error||result.stalled);
      if(result.error)this.notify(result.error.message);
    }catch(error){
      if(generation===this.generation&&sid===this.sid&&!window.BridgePageLifecycle?.cancelled(error)){
        this.historyRetry=true;this.notify(error.message);
      }
    }
    finally{if(generation===this.generation&&sid===this.sid){this.historyBusy=false;this.renderMessages(this.historyMessages||[]);}}
  }
  async syncMessageText(message){
    const timeline=this.syncTimeline;
    if(!timeline||!message.truncated||!message.detailCursor)return message.text||'';
    const key=String(message.id),valid=()=>this.syncTimeline===timeline&&this.messageNodes.get(key)?.version===message.version;
    const node=this.messageNodes.get(key)?.node;
    if(node?.__completeText!==undefined)return node.__completeText;
    if(node?.__replyPending){
      const complete=await node.__replyPending;
      if(!valid()||!complete||complete.next!==null)throw Error(BridgeI18n.t('读取完整正文失败，请重试'));
      return complete.text;
    }
    let offset=0,text='';
    do{
      const detail=await timeline.sync.read('body',{key:message.detailCursor,version:message.version,offset});
      if(!valid()||!detail||detail.key!==message.key||detail.version!==message.version||detail.offset!==offset||detail.next!==null&&detail.next<=offset)
        throw Error(BridgeI18n.t('读取完整正文失败，请重试'));
      text+=detail.text;offset=detail.next;
    }while(offset!==null);
    return text;
  }
  bindSyncMessageDetails(node,message){
    const timeline=this.syncTimeline;
    if(message.offlinePartial){node.append(renderChatPartialOfflineNote());return;}
    if(!timeline||!message.truncated||!message.detailCursor)return;
    const output=node.querySelector('.message-body,.chat-activity-detail');
    if(!output)return;
    const automatic=message.role==='assistant'&&!chatActivityKind(message);
    const current=()=>node.isConnected&&timeline===this.syncTimeline&&!timeline.abort.signal.aborted&&timeline.active()&&this.messageNodes.get(String(message.id))?.version===message.version;
    let offset=0,text='';
    const more=this.button('展开完整内容',async()=>{
      if(more.disabled||offset===null||automatic&&timeline.cached&&!timeline.syncTarget.offline)return;
      more.disabled=true;more.textContent=BridgeI18n.t('正在读取…');
      try{
        if(automatic){
          more.hidden=true;
          await window.BridgeChatReading.complete({node,row:message,read:offset=>timeline.sync.read('body',{key:message.detailCursor,version:message.version,offset}),current,
            initial:offset?{version:message.version,text,next:offset}:null,
            onPart:(detail,part,repaint)=>{
              text=detail.text;offset=detail.next;
              if(!repaint)return;
              if(offset===null)node.__completeText=text;
              if(!node.__replyDisplay.advance(detail)&&!part.files?.length)return;
              this.rememberReading();
              for(const file of part.files||[])timeline.sync.files.set(file.id,file);
              this.sessionFiles=Array.from(new Map([...(this.sessionFiles||[]),...(part.files||[])].map(file=>[file.id,file])).values());
              node.__paintMessageBody(node.__replyDisplay.text);node.__refreshAttachmentLinks?.();this.restoreReading();
            }});
          return;
        }
        const detail=await timeline.sync.read('body',{key:message.detailCursor,version:message.version,offset});
        if(!node.isConnected||timeline!==this.syncTimeline)return;
        if(!detail||detail.key!==message.key||detail.version!==message.version||detail.offset!==offset||detail.next!==null&&detail.next<=offset)
          throw Error('Invalid body page');
        text+=detail.text;offset=detail.next;
        for(const file of detail.files||[])timeline.sync.files.set(file.id,file);
        this.sessionFiles=Array.from(new Map([...(this.sessionFiles||[]),...(detail.files||[])].map(file=>[file.id,file])).values());
        node.__paintMessageBody(text,{...message,...detail});
        node.__refreshAttachmentLinks?.();
        more.hidden=offset===null;more.textContent=BridgeI18n.t('继续加载正文');
      }catch(error){
        if(!current())return;
        if(window.BridgePageLifecycle?.cancelled(error)||error.refreshing){
          more.textContent=BridgeI18n.t(offset?'继续加载正文':'展开完整内容');return;
        }
        more.hidden=false;more.textContent=BridgeI18n.t('读取失败，点击重试');
      }
      finally{more.disabled=false;}
    });
    more.className='plain detail-more';output.after(more);
    if(automatic){more.hidden=true;node.__loadReply=()=>{if(current())more.click();};queueMicrotask(node.__loadReply);}
    const activity=node.tagName==='DETAILS'?node:node.querySelector('details.activity');
    if(activity)activity.addEventListener('toggle',()=>{if(activity.open&&offset===0)more.click();});
  }
  renderMessage(message,previous){
    const toolImages=message.attachments?.some(item=>item.type==='toolImage'||message.role==='activity'&&['localImage','image'].includes(item.type));
    const timeline=this.syncTimeline,session=this.workbench.current;
    const presentation=createChatMessagePresentation(message,{provider:ClientIdentity.family(this.provider),agentName:this.clientStates?.find(client=>client.id===this.provider)?.name||this.provider,
      onProcess:(...args)=>this.syncTimeline?.sync.processAction(...args),toolImages,
      onFile:timeline&&message.detailCursor?(path,row,index)=>{
        if(this.syncTimeline!==timeline||this.workbench.current!==session)return;
        this.workbench.reviewTurn({row,index,readPatch:async(value,fileIndex,offset=0,fileContext)=>{
          const valid=()=>this.syncTimeline===timeline&&this.messageNodes.get(String(value.id))?.version===value.version;
          if(!valid())throw Error(BridgeI18n.t('文件变更已更新，请重新打开'));
          const page=await timeline.sync.read('body',{key:value.detailCursor,version:value.version,fileIndex,offset,...(fileContext?{fileContext}:{})});
          if(!valid()||!page||page.key!==value.key||page.version!==value.version||page.fileIndex!==fileIndex||page.offset!==offset||page.fileContext!==fileContext)throw Error(BridgeI18n.t('文件变更已更新，请重新打开'));
          return page;
        }});
      }:undefined});
    const {node,content,activity}=presentation;if(presentation.complete)return node;
    const readText=()=>this.syncMessageText(message);
    const docs=message.role==='assistant'?this.chatDocuments():[];
    const hasFiles=this.sessionFiles?.length||docs.length;
    const display=!activity&&message.role==='assistant'&&timeline&&window.BridgeChatReading?.reply(presentation,previous,timeline,readText,hasFiles);
    const body=display?.body||presentation.body;
    body.__mermaidScope=this.mermaidScope;body.__mermaidIdentity=String(message.id);body.__visualizeAssistant=message.role==='assistant';
    node.__paintMessageBody=(text,meta=message)=>{
      const reading=captureChatActivityState(node);
      if(activity)renderChatActivityBody(body,text,meta,readText,this.messageList);
      else{
        body.replaceChildren();body.__chatAttachments=message.attachments;
        const fullText=display?display.reader(hasFiles):readText;
        const options={fullText};
        if(docs.length){
          const scope=this.writeScope();
          options.documents=docs;
          options.onDocument=doc=>{if(this.writeScope()===scope)DesktopReview.documents(this,doc.id);};
        }
        renderMarkdown(body,text,this.sessionFiles||[],file=>this.workbench.url(this.workbench.current,'download',file.path),options);
      }
      if(activity)body.hidden=!text;
      restoreChatActivityState(node,reading);
    };
    content.append(body);
    if(activity){
      // Cold history may contain large tool output. Mount it only when opened;
      // the same command/output cards are used by live and restored histories.
      content.__loadActivityBody=()=>{if(!body.__painted){body.__painted=true;node.__paintMessageBody(message.text||'');}};
      content.addEventListener('toggle',()=>{if(content.open)content.__loadActivityBody();});
      animateChatDisclosure(content);
    }else{
      if(!display?.reused)node.__paintMessageBody(display?display.text:message.text||'');
      const actions=[],disabled=!this.freshDetail||!this.canMutate()||!!this.busy;
      if(message.role==='assistant'&&message.forkMessageId&&this.state?.capabilities?.fork===true)actions.push({className:'message-fork',label:'从这里分支',onClick:()=>this.fork(message.forkMessageId),disabled:!this.canChangeHistory()});
      if(message.role==='user'&&message.editMessageId&&this.state?.capabilities?.editMessage===true)actions.push({className:'message-edit',label:'编辑并重新发送',onClick:()=>this.editMessage(message,readText),disabled});
      if(message.role==='user'&&Number.isInteger(message.revertStepIndex)&&message.revertMessageId&&this.state?.capabilities?.revert===true)actions.push({className:'message-revert',label:'撤销',onClick:()=>this.revert(message),disabled:!this.canChangeHistory()});
      renderChatMessageActions(node,message,{readText,actions,onQuote:()=>{this.quotes?.quoteMessage(readText,message.id,node);this.resizeInput();}});
    }
    return node;
  }
  measureMessageLayout(){
    this.rememberReading();
    return (this.conversation.clientWidth||this.messages.clientWidth)<=720;
  }
  renderMessages(messages,compact=this.measureMessageLayout()){
    this.lastMessages=messages;this.compact=compact;const nodes=[],next=new Map();
    for(const [index,message] of messages.entries()){
      const hasMutableAction=!!(message.role==='assistant'&&message.forkMessageId&&this.state?.capabilities?.fork===true||message.role==='user'&&message.editMessageId&&this.state?.capabilities?.editMessage===true||message.role==='user'&&Number.isInteger(message.revertStepIndex)&&this.state?.capabilities?.revert===true);
      const key=String(message.id??index),stamp=JSON.stringify([message,BridgeI18n.language(),this.sessionFiles,message.role==='assistant'&&this.chatDocuments(),this.state?.capabilities?.fork,this.state?.capabilities?.editMessage,this.state?.capabilities?.revert,this.freshDetail,hasMutableAction&&this.canMutate(),hasMutableAction&&this.canChangeHistory(),this.syncTimeline?.cached,document.documentElement.dataset.showToolImages]);const prior=this.messageNodes.get(key);let node=prior?.stamp===stamp?prior.node:null;
      if(!node)node=this.renderMessage(message,prior?.node);
      if(!prior||prior.node!==node)this.bindSyncMessageDetails(node,message);
      if(!prior||prior.node!==node)renderChatAttachments(node,message.attachments,{offlineTurnId:message.turnId,showToolImages:document.documentElement.dataset.showToolImages!=='false'||message.role==='user',deferOriginals:!!this.syncTimeline?.cached&&!this.syncTimeline.syncTarget.offline,fileUrl:item=>{const file=(this.sessionFiles||[]).find(file=>file.reference===item.path||file.references?.includes(item.path));return file?this.workbench.url(this.workbench.current,'download',file.path):null;},url:item=>{if(message.role==='activity'&&document.documentElement.dataset.showToolImages==='false')return null;if(this.syncTimeline?.syncTarget.offline)return item.offlineImage?{preview:item.offlineImage,original:item.offlineImage}:null;if(!/^[0-9a-f]{64}$/.test(item.desktopId||''))return null;const source=this.path('images/'+item.desktopId,this.sid,this.provider);return {preview:source,original:source};}});
      node.dataset.key=key;
      node.hidden=message.kind==='syncProcessPage'?(!message.pageVisible||document.documentElement.dataset.showReasoning==='false'&&document.documentElement.dataset.showProcess==='false'):message.role==='reasoning'||message.kind==='reasoning'
        ? document.documentElement.dataset.showReasoning==='false'||!chatHasReasoning(message)
        : (message.role==='activity'||message.phase==='commentary')&&document.documentElement.dataset.showProcess==='false';
      next.set(key,{stamp,node,version:message.version});nodes.push(node);
    }
    nodes.splice(0,nodes.length,...chatNodesWithTurnCompletions(this.messageList,nodes,messages,{viewport:this.messages,responsive:true,compact:this.compact,following:this.reading?.following,
      live:this.freshDetail&&!window.OfflineChatReader?.enabled,offline:!!this.syncTimeline?.syncTarget.offline,
      onDisclosure:(id,open,manual)=>this.syncTimeline?.sync.disclosure(id,open,manual)}));
    if(this.historyPage?.hasMore&&!this.syncTimeline?.cached){const older=this.button(chatOlderLabel(this.historyBusy,this.historyRetry),()=>this.loadOlderHistory());older.classList.add('plain','ds-history-older');older.disabled=!!this.historyBusy;nodes.unshift(older);}this.messageNodes=next;if(!nodes.length&&this.state)nodes.push(this.translated('p','这条聊天还没有消息','muted ds-history-empty'));nodes.push(this.progress);
    const kept=nodes.findLast(node=>node.__chatRetained);
    if(this.deferredHistory||this.syncTimeline?.sync.deferred||this.syncTimeline?.sync.needsRefill||kept){
      if(!this.historyNewer){this.historyNewer=this.button('',()=>{});this.historyNewer.classList.add('ds-history-newer');}
      this.historyNewer.textContent=BridgeI18n.t(kept?'查看最终答复':this.syncTimeline?'回到最新':'有新内容 ↓');
      this.historyNewer.onclick=()=>this.showLatest();
      nodes.push(this.historyNewer);
    }
    syncChatMessageNodes(this.messageList,nodes);this.restoreReading();
  }
  showLatest(){
    const kept=[...this.messageList.children].findLast(node=>node.__chatRetained);
    this.reading={following:true,top:this.messages.scrollTop};kept?.__chatCollapse();
    const sync=this.syncTimeline?.sync;
    if(sync&&(kept||sync.deferred||sync.needsRefill)){sync.latest();this.renderMessages(this.historyMessages);}
    else if(!sync&&this.deferredHistory)this.applyHistory(this.deferredHistory);
    this.messages.scrollTop=this.messages.scrollHeight;
    this.rememberReading();
  }
  canChangeHistory(){
    if(!this.sid||!this.freshDetail||!this.canMutate()||this.busy)return false;
    return ClientIdentity.family(this.provider)!=='antigravity'||
      (this.state.status!=='active'&&!this.state.requests?.length&&!this.queued?.length&&!this.state.queuedCount);
  }
  revert(message){return DesktopReview.revert(this,message);}
  chatDocuments(){
    if(this.provider!=='antigravity'||!this.freshDetail||this.state?.capabilities?.artifacts!==true
        ||!Array.isArray(this.state.artifacts)||window.OfflineChatReader?.enabled)return [];
    return this.state.artifacts;
  }
  editMessage(message,loadFullText=()=>this.syncMessageText(message)){
    if(!this.messageActions||!this.freshDetail||!this.canMutate()||this.state?.capabilities?.editMessage!==true||this.busy)return;
    const sid=this.sid,provider=this.provider,generation=this.generation,current=()=>sid===this.sid&&provider===this.provider&&generation===this.generation;
    const timeline={epoch:sid,abort:{signal:{get aborted(){return !current();}}},url:()=>this.path('edit-message',sid,provider),fullText:()=>Promise.resolve(loadFullText())};
    this.messageActions.open('edit',{key:message.editMessageId,version:message.editMessageId},timeline,{
      request:async(_url,attempt)=>{
        if(!current())throw Error('聊天已切换，请重新选择消息');
        const result=await this.mutate('edit-message',{messageId:message.editMessageId,text:attempt.text},sid,attempt.id);
        if(!result)throw Error(this.error.textContent||'结果待核对，请检查桌面原会话');
        return {status:result.status,id:result.result?.id||sid,source:{id:sid}};
      },refresh:()=>{if(current())this.refresh();},
    });
  }
  async fork(messageId){
    if(!this.canChangeHistory()||this.state?.capabilities?.fork!==true)return;
    const sid=this.sid,provider=this.provider,generation=this.generation;this.saveDraft();
    const result=await this.mutate('fork',{messageId},sid);
    if(result?.result?.id&&provider===this.provider&&sid===this.sid&&generation===this.generation){
      if(result.result.warning)this.notify(BridgeI18n.t(result.result.warning));
      await this.open(result.result.id);
    }
  }
  renderRequests(requests,authoritative=false){
    const receipts=this.approvalReceipts;
    const owner=JSON.stringify([this.draftGateway,this.listCacheIdentity,this.provider,this.sid,this.draftScope?.account||'']);
    if(authoritative)receipts.reconcile(owner,new Set(requests.map(ChatApprovalUI.identity)));
    const previous=new Map([...this.requests.children].map(form=>[form.dataset.requestKey,form])),forms=[];
    for(const request of requests){
      const generation=this.generation,scope=this.writeScope(),key=JSON.stringify([this.provider,this.sid,request.id]);
      const identity=ChatApprovalUI.identity(request),language=BridgeI18n.language(),old=previous.get(key);
      const prior=old?.requestScope===scope&&old.receiptScope===owner?old:null;
      if(prior?.requestIdentity===identity&&prior.requestLanguage===language){forms.push(prior);continue;}
      const saved=new Map((prior?.requestIdentity===identity?prior.answerInputs:[]).map(({key,field})=>[key,field.snapshot()]));
      const form=this.node('form','approval'),inputs=[];form.dataset.requestKey=key;form.answerInputs=inputs;
      form.requestScope=scope;form.requestIdentity=identity;form.requestLanguage=language;
      ChatApprovalUI.heading(form,request.needsInput?'问题':request.tool||'等待确认',!!request.needsInput);
      const questions=request.input?.questions||[];
      if(request.needsInput){
        for(const [index,question] of questions.entries()){
          const key=String(question.id||question.question||index),field=ChatApprovalUI.question({...question,id:key},{exclusiveWriteIn:request.exclusiveWriteIn===true,stageSkip:questions.length>1});
          field.restore(saved.get(key));form.append(field);inputs.push({key,field});
        }
      }else form.append(this.node('pre','',JSON.stringify(request.input||{},null,2)));
      let actions=this.node('div','actions ds-request-actions');
      const mounted=()=>scope===this.writeScope()&&form.parentElement===this.requests;
      const current=()=>this.freshDetail&&mounted();
      const check=async()=>{
        if(!mounted()||this.busy)return false;
        const sync=this.syncTimeline?.sync;
        if(sync?.watching?.()===false||sync?.reading)return false;
        const result=sync?await (sync.recheckRequests?.()??sync.readChange()):await this.detail(generation,{refresh:true});
        return result!==false&&sync?.watching?.()!==false&&current()&&this.canMutate();
      };
      const respond=async body=>{
        if(!current()||this.busy||form.replyStatus)return;
        const token=receipts.begin(form);
        if(!token)return;
        const result=await this.mutate('respond',{requestId:request.id,...body});
        receipts.finish(token,result?.status==='ready'?'accepted':result?.status||null,this.requests);
      };
      if(Array.isArray(request.decisions)){
        for(const choice of request.decisions){const button=this.button(choice.label,()=>respond({decision:choice.id}));button.className=choice.id==='accept'||choice.id==='accept_once'?'primary':'secondary';actions.append(button);}
      }else{
        // A missing native denial vocabulary must not become a new cancel action.
        const canCancel=!request.needsInput||ClientIdentity.family(this.provider)==='claude'||request.canCancel===true;
        const cancel=canCancel?this.button(request.cancelLabel||'拒绝',()=>respond({decision:'decline'})):null;
        if(cancel)cancel.className='secondary';
        if(request.needsInput){
          const skip=questions.length===1&&questions[0].canSkip===true
            ?()=>respond({decision:'accept',answers:{[inputs[0].key]:{answers:[],skipped:true}}}):null;
          actions=ChatApprovalUI.questionActions({skip,cancel});actions.classList.add('ds-request-actions');
        }else{
          const accept=this.button('允许本次',()=>{});accept.type='submit';accept.className='primary';actions.append(accept,cancel);
        }
        form.onsubmit=event=>{
          event.preventDefault();if(!current())return;
          const answers={};
          for(const {key,field} of inputs){const answer=field.read();if(!answer.skipped&&!answer.answers.length){this.notify(BridgeI18n.t('请回答每一项问题'));return;}answers[key]=answer;}
          return respond({decision:'accept',answers});
        };
      }
      form.append(actions);
      receipts.bind(form,owner,identity,check);
      forms.push(form);
    }
    // Keep unchanged cards mounted so polling cannot take focus or discard drafts.
    syncChatMessageNodes(this.requests,forms);
  }
  requestId(){if(typeof uuid==='function')return uuid();if(typeof crypto.randomUUID==='function')return crypto.randomUUID();const bytes=crypto.getRandomValues(new Uint8Array(16));bytes[6]=(bytes[6]&15)|64;bytes[8]=(bytes[8]&63)|128;const h=[...bytes].map(x=>x.toString(16).padStart(2,'0')).join('');return h.slice(0,8)+'-'+h.slice(8,12)+'-'+h.slice(12,16)+'-'+h.slice(16,20)+'-'+h.slice(20);}
  pendingKey(action,body,sessionId,provider=this.provider,account=''){
    if(action==='create'&&window.BridgeCreationModelPicker)body=window.BridgeCreationModelPicker.intent(body);
    const context=action==='respond'?JSON.stringify([this.draftGateway,this.draftScope?.account||'']):action==='send'?':'+this.draftGateway+':'+account:'';
    return provider+':'+sessionId+':'+action+':'+JSON.stringify(body)+context;
  }
  async mutate(action,body,sessionId=action==='create'?null:this.sid,requestId=null,draftScope=null){
    const stopping=action==='stop'||action==='stop-task';
    if(this.stopping||!stopping&&this.busy||sessionId&&(!(action==='resume'?this.canResume():action==='stop'?this.canStop():action==='stop-task'?this.canMutate(true):this.canMutate())||sessionId!==this.sid))return null;
    const provider=this.provider,generation=this.generation,write={scope:this.writeScope(sessionId),action},key=this.pendingKey(action,body,sessionId,provider,draftScope?.account||'');
    const keepChat=!!sessionId&&action!=='resume'&&(!this.syncTimeline||this.syncTimeline.sync.enabled===true);
    this.invalidateReads(provider,{keepChat});
    const epoch=this.readEpoch,providerEpoch=this.providerReadEpochs.get(provider),currentWrite=()=>epoch===this.readEpoch&&providerEpoch===this.providerReadEpochs.get(provider);if(stopping)this.stopping=true;else{this.pendingWrites.add(write);this.busy=true;}this.error.textContent='';this.updateComposer();
    try{
      const id=requestId||this.pending.get(key)||this.requestId();
      if(action==='send'||!requestId)this.pending.set(key,id);
      const target=['send','compact'].includes(action)&&provider==='antigravity'&&this.state?.access?.gateway==='rust'?this.state.sendTarget:null;
      const expected=sessionId&&(provider==='deepseek'||provider==='claude')&&this.state?.access?.gateway==='rust'&&this.state.controlRevision;
      const result=await this.request(this.path(action,null,provider),{...body,...(target?{expectedTurnId:target.expectedTurnId,modelRevision:target.modelRevision}:{}),...(expected?{expectedState:expected}:{}),id,sessionId});
      if(action==='respond'&&['unknown','uncertain','ignored'].includes(result?.status))return result;
      if(result.status==='blocked'){
        if(action==='send'){
          // Only the gateway receipt for this exact write can retire its saved send ID.
          if(result.id===id){
            if(this.pending.get(key)===id)this.pending.delete(key);
            if(draftScope)this.composerDrafts?.discardPending(draftScope,id);
          }else if(!draftScope&&write.scope===this.writeScope())this.unconfirmedScope=write.scope;
        }else{
          this.pending.delete(key);
          if(action==='create')return result;
        }
      }
      if(!['accepted','queued','ready'].includes(result.status)){
        if(action==='send'&&!draftScope&&['unknown','uncertain'].includes(result.status)&&write.scope===this.writeScope())this.unconfirmedScope=write.scope;
        throw Error(result.message||'结果待核对，请检查桌面原会话');
      }
      if(action==='send'&&this.unconfirmedScope===write.scope)this.unconfirmedScope=null;
      this.pending.delete(key);if(action==='access'&&result.mode&&!result.approvalOnly&&provider===this.provider&&sessionId===this.sid&&generation===this.generation&&currentWrite()&&this.state){this.state.permissionMode=result.mode;const option=result.options?.find(row=>(row.value??row.id)===result.mode);this.state.permissionLabel=result.label||option?.label||option?.name||null;}return result;
    }
    catch(error){
      if(action==='respond'&&ChatApprovalUI.uncertain(error))return {status:'unknown'};
      const currentChat=generation===this.generation&&provider===this.provider&&sessionId===this.sid;
      if(action==='send'){
        if(currentChat&&this.sendingHere())this.error.textContent=BridgeI18n.t(error.message);
      }else{
        if(currentChat)this.error.textContent=BridgeI18n.t(error.message);
        this.notify(BridgeI18n.t(error.message));
      }
      return null;
    }
    finally{
      const current=currentWrite();
      if(current)this.invalidateReads(provider,{keepChat});
      if(stopping)this.stopping=false;
      else{this.pendingWrites.delete(write);this.busy=this.pendingWrites.size>0;}
      this.updateComposer();
      if(current&&provider===this.provider){
        if(keepChat&&sessionId===this.sid&&generation===this.generation)this.syncTimeline?.sync.afterWrite();
        this.refresh();
      }
    }
  }
  attachmentUrl(key,id,action){const [provider,sid]=JSON.parse(key);return this.path('uploads/'+encodeURIComponent(id)+'/'+action,sid,provider);}
  async uploadBinary(url,data,type){
    return ChatAttachments.uploadBinary(url,data,type,this.csrf(),()=>this.onUnauthorized());
  }
  uploadAttachment(key,id,file){const [provider,sid]=JSON.parse(key);return this.uploadBinary(this.path('uploads',sid,provider)+'&id='+encodeURIComponent(id)+'&name='+encodeURIComponent(file.name),file,'application/octet-stream');}
  requestLimitMessage(){return 'Claude 单次消息与图片编码后不能超过 10 MiB，请减少附件';}
  overRequestLimit(rows){
    const limit=this.state?.maxRequestBytes;if(!limit)return false;
    const remaining=limit-rows.reduce((total,row)=>row.reference?total:total+Math.ceil(row.size/3)*4,0);
    const text=this.input.value;
    // JSON strings need at most six UTF-8 bytes per UTF-16 unit, plus the quotes.
    if(text.length*6+2<=remaining)return false;
    if(text.length+2>remaining)return true;
    return new TextEncoder().encode(JSON.stringify(text)).length>remaining;
  }
  selectedSkills(){const key=JSON.stringify([this.provider,this.sid]);if(!this.skillSelections.has(key))this.skillSelections.set(key,new Map());return this.skillSelections.get(key);}
  renderSkillPills(){
    const selected=this.selectedSkills();
    const label=selected.size?'Skill ('+selected.size+')':'Skill';
    if(this.skillsButton.textContent!==label)this.skillsButton.textContent=label;
    delete this.skillsButton.dataset.i18n;
    const pills=this.skillPillNodes??=new Map();
    for(const [id,pill] of pills)if(!selected.has(id)){pill.remove();pills.delete(id);}
    let index=0;
    for(const [id,skill] of selected){
      const text=(skill.name||id)+' ×';
      let pill=pills.get(id);
      if(!pill){
        pill=this.button(text,()=>{this.selectedSkills().delete(id);this.updateComposer();this.saveDraft();this.toolbar.saveOfflineDraft?.();});
        pill.className='skill-pill';pills.set(id,pill);
      }
      if(pill.textContent!==text)pill.textContent=text;
      pill.classList.toggle('invalid',!!skill.invalid);
      if(pill.disabled!==!!this.busy)pill.disabled=!!this.busy;
      const at=this.skillPills.children[index++];
      if(pill!==at)this.skillPills.insertBefore(pill,at||null);
    }
    const hidden=this.state?.capabilities?.skills!==true&&this.state?.composerCapabilities?.skills!==true||!selected.size;
    if(this.skillPills.hidden!==hidden)this.skillPills.hidden=hidden;
  }
  singleSkillOnly(){
    const caps=this.state?.capabilities;
    return caps?.multiSkills===false||this.state?.backend==='cli'&&caps?.multiSkills!==true;
  }
  selectSkill(skill,checked){
    if(!this.canMutate()||this.busy||this.state?.capabilities?.skills!==true)return false;
    const selected=this.selectedSkills();
    if(checked&&this.singleSkillOnly())selected.clear();
    else if(checked&&!selected.has(skill.id)&&selected.size>=8){this.notify(BridgeI18n.t('最多选择 8 个 Skill'));return false;}
    if(checked)selected.set(skill.id,{id:skill.id,name:skill.name||skill.id});
    else selected.delete(skill.id);
    this.updateComposer();this.saveDraft();this.toolbar.saveOfflineDraft?.();
    return true;
  }
  async skills(){
    if(!this.sid||this.state?.capabilities?.skills!==true)return;const sid=this.sid,provider=this.provider,generation=this.generation,nativeKey=this.nativeCommandKey(),epoch=this.readEpoch,providerEpoch=this.providerReadEpochs.get(provider)||0,selected=this.selectedSkills(),dialog=this.dialog('Skill'),loading=this.translated('p','正在读取已安装 Skill…','muted');dialog.append(loading);dialog.showModal();
    const current=()=>sid===this.sid&&provider===this.provider&&generation===this.generation&&epoch===this.readEpoch&&providerEpoch===(this.providerReadEpochs.get(provider)||0)&&nativeKey===this.nativeCommandKey()&&dialog.open;
    const query=provider==='claude'&&this.state.access?.gateway==='rust'?{section:'skills'}:{};
    try{const catalog=await this.request(this.path('catalog',sid,provider,query));if(!current())return dialog.close();loading.remove();this.rememberCommands(nativeKey,catalog);this.commands?.refresh();const rows=catalog.skills||[],offered=new Set(rows.filter(s=>s.selectable!==false&&s.enabled!==false&&catalog.capabilities?.skills!==false).map(s=>s.id));for(const [id,skill] of selected)skill.invalid=!offered.has(id);this.updateComposer();
      const singleSkillOnly=this.singleSkillOnly();
      const search=this.node('input','search'),list=this.node('div','skill-list');search.placeholder=BridgeI18n.t('搜索 Skill');this.label(search,'搜索 Skill');const render=()=>{list.replaceChildren();const query=search.value.trim().toLocaleLowerCase();for(const skill of rows.filter(s=>[s.name,s.description].join(' ').toLocaleLowerCase().includes(query))){const label=this.node('label','skill-option'),check=this.node('input'),info=this.node('span');check.type='checkbox';check.checked=selected.has(skill.id);check.disabled=!offered.has(skill.id);check.onchange=()=>{if(!current())return dialog.close();if(!this.selectSkill(skill,check.checked))check.checked=selected.has(skill.id);if(singleSkillOnly)render();};info.append(this.node('strong','',skill.name||skill.id),this.node('small','',skill.description||''));if(skill.kind==='plugin')info.append(this.node('small','',BridgeI18n.t('插件')+' · '+BridgeI18n.t(skill.status||'只读')));label.append(check,info);list.append(label);}if(!list.children.length)list.append(this.translated('p','没有匹配的 Skill','muted'));};search.oninput=render;render();dialog.append(search,list);if(catalog.pluginError)dialog.append(this.node('p','error',BridgeI18n.t(catalog.pluginError)));
    }catch(error){if(!current())return dialog.close();loading.textContent=BridgeI18n.t(error.message);loading.className='error';}
  }
  async goalAction(operation,payload){
    const {id,...body}=payload;const result=await this.mutate('goal',{...body,operation},this.sid,id);
    if(!result)throw Error(this.error.textContent||'目标操作尚未确认');
    return result;
  }
  composerText(raw){
    const command=this.commands?.nativeIntent;
    if(!command||!this.quotes?.quotes.length)return this.quotes?.serialize(raw)??raw;
    // The native command must remain the first token. Quotes belong to its arguments.
    const prefix='/'+command.id;
    return prefix+' '+this.quotes.serialize(raw.slice(prefix.length).trimStart());
  }
  async submit(){
    const consumed=this.commands?.consume();
    if(consumed&&await consumed)return;
    if(this.toolbar.localCompose){
      if(this.busy||this.composerDrafts?.pending(this.draftScope)||[...this.pending.keys()].some(key=>key.startsWith(this.provider+':'+this.sid+':send:'))){
        this.error.textContent=BridgeI18n.t('上次发送结果尚未确认，请检查聊天记录或先处理未确认记录。');return;
      }
      if(!this.attachments.ready()||['plan','goal'].includes(this.workModes.selection)){
        this.error.textContent=BridgeI18n.t(!this.attachments.ready()?'仍有附件需要联网后上传。草稿已保留。':'特殊工作模式需联网发送。草稿已保留。');return;
      }
      const selected=this.selectedSkills();
      if([...selected.values()].some(skill=>skill.invalid)){this.error.textContent=BridgeI18n.t('已选 Skill 已失效，请刷新列表后重新选择');return;}
      const text=this.quotes?.serialize(this.input.value)??this.input.value;
      if(text.length>100000){this.error.textContent=BridgeI18n.t('消息含引用超过 100000 字符，请缩短后发送');return;}
      this.error.textContent='';
      const key=this.attachments.key,ids=this.attachments.ids(),references=this.attachments.references(),plugins=[...selected.keys()].sort();
      if(this.overRequestLimit(this.attachments.rows)){this.error.textContent=BridgeI18n.t(this.requestLimitMessage());return;}
      return this.toolbar.enqueueOffline({text,mode:'send',
        ...(ids.length?{attachments:ids}:{}),...(references.length?{references}:{}),...(plugins.length?{plugins}:{})
      },(content,sameView)=>{
        this.attachments.clear(key,[...content.attachments]);
        for(const id of content.skills)selected.delete(id);
        if(sameView){
          this.quotes?.restore(this.quotes.quotes.filter(quote=>!content.quotes.has(JSON.stringify(quote))));
          this.renderSkillPills();
        }
      });
    }
    const mode=this.toolbar.actionMode();
    if(this.provider==='antigravity'&&this.attachments.rows.length&&(mode!=='send'||this.state?.capabilities?.attachments!==true)){
      this.error.textContent=BridgeI18n.t('请等待当前回复结束后直接发送附件');return;
    }
    const raw=this.input.value,submittedQuotes=JSON.stringify(this.quotes?.quotes||[]),text=this.composerText(raw).trim(),ids=this.state?.capabilities?.attachments===true?this.attachments.ids():[],references=this.attachments.references(),submittedAttachmentIds=this.attachments.rows.map(row=>row.id),selected=this.selectedSkills();
    const skillOnly=this.provider==='claude'&&this.state?.capabilities?.skills===true&&selected.size===1;
    if((!text&&!ids.length&&!references.length&&!skillOnly)||!this.sid||!this.state||!this.freshDetail||this.busy||this.stopping||this.state.capabilities.send!==true||this.state.capabilities.sendModes?.[mode]===false||mode==='queue'&&this.state.capabilities.queue!==true||mode==='steer'&&(this.state.status!=='active'||this.state.capabilities.steer!==true)||references.length&&this.state.capabilities.projectReferences!==true||ids.length&&!this.attachments.ready())return;
    if(text.length>100000){this.error.textContent=BridgeI18n.t('消息含引用超过 100000 字符，请缩短后发送');return;}
    if(this.overRequestLimit(ids.length?this.attachments.rows:[])){this.error.textContent=BridgeI18n.t(this.requestLimitMessage());return;}
    if([...selected.values()].some(s=>s.invalid)){this.error.textContent=BridgeI18n.t('已选 Skill 已失效，请刷新列表后重新选择');return;}
    const sid=this.sid,provider=this.provider,key=JSON.stringify([provider,sid]),scope=this.draftScope;
    if(provider==='antigravity'&&mode!=='send'&&(selected.size||/^\/[a-z0-9_-]+(?:\s|$)/i.test(text))){
      this.error.textContent=BridgeI18n.t('原会话运行中，排队或插话暂不支持 /指令 与 Skill，请等待当前回复结束后直接发送');return;
    }
    const body={text,mode},skills=this.state.capabilities.skills===true?[...selected.keys()].sort():[];
    if(this.commands?.nativeIntent){
      if(this.state.access?.gateway!=='rust')body.nativeCommand=this.commands.nativeIntent;
    }else if(!this.workMode.hidden&&!this.workMode.disabled&&mode==='send')body.workMode=this.workModes.value('send');
    if(body.workMode==='goal'&&(ids.length||references.length||skills.length)){this.error.textContent=BridgeI18n.t('请先发送附件和 Skill，再单独设定目标');return;}
    if(ids.length)body.attachments=ids;if(references.length)body.references=references;if(skills.length)body.plugins=skills;
    const transientKey=this.pendingKey('send',body,sid,provider),scopedKey=this.pendingKey('send',body,sid,provider,scope?.account||''),fallbackId=this.pending.get(scopedKey)||this.pending.get(transientKey);
    const revision=this.saveDraft()?.revision,provisional=this.provisionalDrafts.get(provider+':'+sid),pending=scope&&this.composerDrafts?this.composerDrafts.begin(scope,body,fallbackId||this.requestId()):null;
    if(pending?.blocked){this.error.textContent=BridgeI18n.t('上次发送结果尚未确认，请检查聊天记录或先处理未确认记录。');this.updateComposer();return;}
    const target={provider,sid,gateway:this.draftGateway,account:scope?.account||''};this.sendingTarget=target;this.updateComposer();
    const visit=this.writeScope(),reading=window.BridgeChatReading?.trackSend?.(this.messages);
    let result;try{
      result=await this.mutate('send',body,sid,pending?.id||fallbackId,scope);
      if(result&&this.sendingTarget===target&&this.sendingHere(target)){
        if(reading?.accepted(result)&&visit===this.writeScope()&&this.visibleActivity())this.showLatest();
        if(result.status==='queued')this.notify(BridgeI18n.t('已加入待发送队列'));
      }
    }finally{reading?.cancel();if(this.sendingTarget===target)this.sendingTarget=null;this.updateComposer();}
    if(scope&&(pending||this.pending.has(scopedKey)||result))this.pending.delete(transientKey);
    if(result){
      this.workModes.submitted(JSON.stringify([this.draftGateway,provider,sid]),body.workMode);
      const sameRevision=pending?this.composerDrafts.load(scope)?.revision===revision:this.input.value===raw&&JSON.stringify(this.quotes?.quotes||[])===submittedQuotes;
      const confirmed=pending?this.composerDrafts.confirm(scope,pending.id,revision):true;
      if(confirmed&&provisional&&JSON.stringify(this.provisionalDrafts.get(provider+':'+sid))===JSON.stringify(provisional)){this.provisionalDrafts.delete(provider+':'+sid);this.drafts.delete(provider+':'+sid);sessionStorage.removeItem('desktop-draft:'+provider+':'+sid);}
      if(confirmed)this.attachments.clear(key,submittedAttachmentIds);
      if(confirmed&&sameRevision){for(const id of skills)selected.delete(id);
        if(!pending)this.drafts.delete(provider+':'+sid);
        if(sid===this.sid&&provider===this.provider&&(!this.composerDrafts||this.composerDrafts.key(scope)===this.composerDrafts.key(this.draftScope))){
          this.restoringDraft=true;this.input.value='';this.quotes?.reset();this.restoringDraft=false;this.resizeInput();
          this.toolbar.saveOfflineDraft?.(this.draftFields());
        }
      }
      this.updateComposer();
    }
  }
  dialog(title){const dialog=this.node('dialog','picker ds-picker'),head=this.node('div','picker-head');head.append(this.translated('h2',title));const close=this.button('×',()=>dialog.close());close.className='icon-button';this.label(close,'关闭');head.append(close);dialog.append(head);dialog.addEventListener('close',()=>dialog.remove());document.body.append(dialog);return dialog;}
  quotaScope(){return this.sid&&this.state?JSON.stringify([this.listCacheIdentity,this.listCacheHost,this.provider,this.sid,this.generation,this.state.modelCatalogIdentity||'',this.contextAccount,this.state.apiBalance]):null;}
  quotaCacheKey(){
    if(!this.listCacheIdentity||!this.contextAccount||!this.state?.model)return null;
    return JSON.stringify([this.listCacheIdentity,this.listCacheHost||'local',this.provider,this.contextAccount,this.state.modelCatalogIdentity||'',this.state.model]);
  }
  syncQuotaHistory(){
    const key=this.quotaCacheKey(),scope=this.quotaScope(),state=this.state;
    if(!key)return;
    if(state.quotaAvailable===false){
      this.quotaHistory.put(key,null);this.quotaSnapshot=null;return;
    }
    const saved=this.quotaHistory.get(key);
    if(state.quotaWindows?.length){
      if(saved?.full&&state.quotaUpdatedAt&&state.quotaUpdatedAt<=saved.value.checkedAt){
        this.quotaSnapshot={...saved,key:scope};return;
      }
      const value={groups:[{name:state.modelDisplayName||state.model,windows:state.quotaWindows}],checkedAt:state.quotaUpdatedAt,status:state.quotaStatus};
      this.quotaHistory.put(key,{at:Date.now(),value,models:[{id:state.model,quotaWindows:state.quotaWindows}]});
      this.quotaSnapshot=null;
    }else if(saved&&Date.now()-saved.at<300000){
      this.quotaSnapshot={...saved,key:scope};
    }else if(this.quotaSnapshot?.key===scope)this.quotaSnapshot=null;
  }
  quotaValue(){
    if(this.quotaSnapshot?.key===this.quotaScope())return this.quotaSnapshot.value;
    return {groups:this.state?.quotaWindows?.length?[{name:this.state.modelDisplayName||this.state.model||BridgeI18n.t('剩余额度'),windows:this.state.quotaWindows}]:[]};
  }
  renderQuotaTool(){
    if(this.sid&&window.BridgeOfflineReads?.active()){
      const value=window.BridgeOfflineReads.snapshot(this.offlineRoute(),this.contextAccount)?.quota?.value;
      const groups=value?.groups||[];
      const rows=groups.find(group=>group.name===this.state?.modelDisplayName||group.name===this.state?.model)?.windows||groups[0]?.windows||[];
      this.quotaButton.hidden=this.quotaButton.disabled=!QuotaDisplay.hasReadings(rows,value);
      QuotaDisplay.renderTool(this.quotaButton,rows,{stale:!!rows.length});
      return;
    }
    const snapshot=this.quotaSnapshot?.key===this.quotaScope()?this.quotaSnapshot:null;
    const rows=snapshot?snapshot.models.find(row=>row.id===this.state?.model)?.quotaWindows||[]:this.state?.quotaWindows||[];
    this.quotaButton.hidden=!this.state||!this.state.apiBalance&&this.state.quotaAvailable!==true&&!QuotaDisplay.hasReadings(rows,snapshot?.value);
    this.quotaButton.disabled=this.quotaButton.hidden;
    QuotaDisplay.renderTool(this.quotaButton,rows,{stale:this.state?.quotaStatus==='stale'||snapshot?.value?.status==='stale'||this.quotaReadError?.key===this.quotaScope()});
    if(this.quotaDialog?.scope!==this.quotaScope())this.quotaDialog?.close();
  }
  recordQuota(catalog){
    const reads=window.BridgeOfflineReads,route=this.offlineRoute();
    const value=catalog.usageSummary||this.quotaValue();
    reads?.saveModels(route,this.contextAccount,catalog);
    if(value?.groups?.length||value?.items?.length||value?.credits)
      reads?.save(route,this.contextAccount,'quota',{value},value.checkedAt||catalog.cache?.updatedAt);
    this.quotaReadError=null;this.quotaSnapshot=catalog.usageSummary?{key:this.quotaScope(),value:catalog.usageSummary,models:catalog.models||[]}:null;
    const saved=this.quotaSnapshot;
    this.quotaHistory.put(this.quotaCacheKey(),saved&&{...saved,at:Date.now(),full:true,
      models:saved.models.map(({id,name,quotaWindows})=>({id,name,quotaWindows}))});
    this.renderQuotaTool();this.toolbar?.requestSync();
  }
  suggestionContext(settings=false){
    if(this.provider==='codex'||this.root.hidden||window.OfflineChatReader?.enabled)return null;
    const hasSession=!!(this.isChatOpen&&this.state?.id===this.sid);
    if(!settings&&!hasSession)return null;
    const view=hasSession?this.state:{},account=hasSession?this.contextAccount:'';
    const family=ClientIdentity.family(this.provider);
    const client=this.clientStates?.find(row=>row.id===this.provider);
    const name=client?.name||({deepseek:'DeepSeek Harness',claude:'Claude',antigravity:'Antigravity',zcode:'ZCode'})[family]||this.provider;
    return {view,account,hasSession,name,independent:true,fresh:this.freshDetail,
      updatePending:this.freshDetail&&!!client?.componentUpdate,manageUpdate:this.manageUpdate,
      hasHistory:!!this.historyMessages?.length||!!this.lastMessages?.length,
      identity:[this.listCacheIdentity,this.provider,this.sid],path:this.path('prediction',null),
      preferenceScope:[this.listCacheIdentity,this.draftGateway,this.listCacheHost||'local',this.provider],
      modelRoute:['deepseek','zcode'].includes(family),
      reuseNative:family==='claude',
      supportsEffort:(family==='deepseek'||family==='antigravity'||view.composerPrediction?.source?.startsWith('claude-code'))&&view.capabilities?.effort!==false,
      reason:!this.freshDetail?'当前仅能浏览历史，连接后可使用接入提供的建议':
        family==='claude'?'Claude 暂无原生建议。手动生成需要已登录的本机 Claude Code 或当前接入已保存的 API。':
        family==='antigravity'?'手动生成需要就绪的会话和已登录同一 Google 账号的 Antigravity CLI。':
        family==='zcode'?'当前 ZCode 未提供原生预测。请检查版本和账号，或使用已保存的 API 接入。':
        '当前接入暂不支持单独生成建议',
      draft:this.attachments.rows.length||this.quotes?.quotes.length||hasSession&&this.selectedSkills().size,
      busy:this.busy||this.hasPendingWrite('send')};
  }
  async suggestionModels(){
    const {sid,provider,state}=this;
    const identity=state?.modelCatalogIdentity;
    const namespace=[this.listCacheIdentity,this.listCacheHost||'local',provider];
    const cached=window.BridgeModelCatalogCache?.read(this.modelCatalogs,namespace,identity);
    if(cached?.models?.length)return cached;
    if(!sid||!this.freshDetail||!state?.capabilities?.models)return null;
    const result=await this.readModelCatalog(sid,provider);
    if(this.provider!==provider||this.sid!==sid||identity!==this.state?.modelCatalogIdentity)return null;
    if(identity&&result?.cache?.identity===identity)window.BridgeModelCatalogCache?.write(this.modelCatalogs,namespace,result);
    return result;
  }
  readModelCatalog(sid,provider,refresh=false){return this.request(this.path('catalog',sid,provider)+'&section=models'+(refresh?'&refresh=true':''));}
  quota(){
    if(window.BridgeOfflineReads?.active())return this.openOfflineRead('quota');
    if(this.quotaButton.hidden||this.quotaDialog?.root.open)return;
    const key=this.quotaScope(),sid=this.sid,provider=this.provider,identity=this.state.modelCatalogIdentity||'';
    const id=this.state.apiBalance;
    if(id){
      this.quotaDialog=QuotaDisplay.openBalance(
        refresh=>this.request(this.path('accounts',null,provider),{action:'balance',id,refresh}),
        ()=>!window.BridgeOfflineReads?.active()&&this.quotaScope()===key&&this.state?.apiBalance===id);
      this.quotaDialog.scope=key;return;
    }
    let loading=false,error='';
    const active=()=>!window.BridgeOfflineReads?.active()&&dialog.root.open&&this.quotaScope()===key;
    const draw=()=>dialog.render({...this.quotaValue(),...(error?{status:'stale'}:{})},{loading,error,models:this.quotaSnapshot?.key===key?this.quotaSnapshot.models:[]});
    const load=async(refresh=false)=>{
      if(loading||!active()||document.hidden)return;
      loading=true;error='';draw();
      try{
        const catalog=await this.readModelCatalog(sid,provider,refresh);if(!active())return;
        if(identity&&catalog.cache?.identity!==identity){dialog.close();return;}
        this.recordQuota(catalog);draw();
      }catch(failure){if(active()){error=BridgeI18n.t(failure.message);this.quotaReadError={key,message:error};this.renderQuotaTool();draw();}}
      finally{loading=false;if(active())draw();}
    };
    const dialog=new QuotaDetailsDialog({refresh:()=>load(true),onClose:()=>{if(this.quotaDialog===dialog)this.quotaDialog=null;dialog.root.remove();}});dialog.scope=key;this.quotaDialog=dialog;draw();dialog.show();
    const saved=this.quotaHistory.get(this.quotaCacheKey());
    if(!saved?.full||saved.value.status==='stale'||Date.now()-saved.at>=60000)void load();
  }
  async models(){
    if(window.BridgeOfflineReads?.active())return this.openOfflineRead('models');
    const sid=this.sid,provider=this.provider,generation=this.generation,revision=this.modelSelectionRevision,account=this.contextAccount;if(!sid||!this.state||!this.canMutate()||this.state.capabilities.models===false||this.state.composerCapabilities?.models===true&&this.state.capabilities.models!==true)return;
    this.modelDialog?.close();this.quotaDialog?.close();const dialog=this.dialog('模型设置'),head=dialog.querySelector('.picker-head'),close=head.querySelector('.icon-button'),actions=this.node('div','picker-head-actions'),refresh=this.button('刷新',()=>load(true));
    this.modelDialog=dialog;dialog.addEventListener('close',()=>{if(this.modelDialog===dialog)this.modelDialog=null;});dialog.classList.add('ds-model-dialog');refresh.className='tool-button ds-model-refresh';this.label(refresh,'从上游刷新可用模型');refresh.title=BridgeI18n.t('从上游刷新可用模型');const icon=document.createElementNS('http://www.w3.org/2000/svg','svg'),path=document.createElementNS('http://www.w3.org/2000/svg','path');icon.setAttribute('viewBox','0 0 24 24');icon.setAttribute('aria-hidden','true');path.setAttribute('d','M20 12a8 8 0 1 1-2.34-5.66L20 8M20 3v5h-5');icon.append(path);refresh.prepend(icon);close.remove();actions.append(refresh,close);head.append(actions);
    const form=this.node('form','ds-model-form'),modelField=this.node('div','model-field'),modelTitle=this.translated('div','模型','model-section-title'),model=this.node('select'),modelOptions=this.node('div','model-options'),effortField=this.node('div','model-field'),effortTitle=this.translated('div','思考强度','model-section-title'),effort=this.node('select'),effortOptions=this.node('div','effort-options'),effortError=this.node('p','error ds-effort-error'),notice=this.node('div','muted'),updated=this.node('small','muted'),error=this.node('p','error'),footer=this.node('div','ds-model-actions'),cancel=this.button('取消',()=>dialog.close()),save=this.button('应用到此聊天',()=>{});
    model.hidden=true;effort.hidden=true;model.tabIndex=-1;effort.tabIndex=-1;model.setAttribute('aria-hidden','true');effort.setAttribute('aria-hidden','true');modelOptions.setAttribute('role','radiogroup');effortOptions.setAttribute('role','radiogroup');modelOptions.setAttribute('aria-label',BridgeI18n.t('模型'));effortOptions.setAttribute('aria-label',BridgeI18n.t('思考强度'));save.type='submit';save.className='primary';cancel.type='button';save.disabled=true;modelField.append(modelTitle,model,modelOptions);effortError.setAttribute('role','status');effortField.append(effortTitle,effort,effortOptions,effortError);footer.append(cancel,save);form.append(modelField,effortField,notice,updated,error,footer);dialog.append(form);dialog.showModal();
    const manualModel=this.node('input','ds-manual-model'),manualEffort=this.node('input','ds-manual-effort');manualModel.type='text';manualEffort.type='text';manualModel.placeholder=BridgeI18n.t(ClientIdentity.family(provider)==='deepseek'?'输入 provider/model':'输入模型名称');manualEffort.placeholder=BridgeI18n.t('输入思考强度，例如 high');this.label(manualModel,'手动输入模型名称');this.label(manualEffort,'手动输入思考强度');modelField.append(manualModel);effortField.append(manualEffort);
    const identity=this.state.modelCatalogIdentity||'',namespace=[this.listCacheIdentity,this.listCacheHost||'local',provider],cached=window.BridgeModelCatalogCache.read(this.modelCatalogs,namespace,identity);
    let rows=[],capabilities={...this.state.capabilities},current=this.state.model||'',currentEffort=this.state.effort||'',request=0,saving=false,loadingCatalog=false,needsReload=false,selectedModel='',selectedEffort='',edited=false;
    const active=()=>!window.BridgeOfflineReads?.active()&&dialog.open&&sid===this.sid&&provider===this.provider&&generation===this.generation&&revision===this.modelSelectionRevision&&account===this.contextAccount&&(this.state?.modelCatalogIdentity||'')===identity;
    const effortNames={auto:'自动（模型默认）',none:'无',minimal:'最低',low:'低',medium:'中',high:'高',xhigh:'极高',max:'Max',ultra:'Ultra'};
    const choices=(host,values,selected,kind,disabled=false)=>{
      const focused=host.contains(document.activeElement)?document.activeElement.value:null;
      const restoreFocus=()=>{if(focused!==null)[...host.querySelectorAll('input')].find(input=>input.value===focused)?.focus();};
      host.replaceChildren();
      const isGroupedModel=kind==='model'&&rows.some(row=>row.orchestrator===true);
      if(kind==='model')host.classList.toggle('is-grouped',isGroupedModel);
      const slots=kind==='model'?QuotaDisplay.columns(rows.map(row=>row.quotaWindows)):null;
      const appendChoice=(container,value)=>{
        const choice=this.node('label',kind+'-choice'+(kind==='model'&&value.orchestrator===true?' is-orchestrator':'')),input=this.node('input'),id=value.id;
        const labelText=kind==='model'?(value.orchestrator===true?(value.plannerName||value.name||id):(value.name||id)):BridgeI18n.t(value.name&&value.name!==id?value.name:Object.hasOwn(effortNames,id)?effortNames[id]:id);
        const name=this.node('span',kind==='model'?'model-choice-name':'',labelText);
        input.type='radio';input.name='ds-'+kind+'-choice';input.value=id;input.checked=id===selected;input.disabled=disabled&&(saving||id!=='__custom__');
        input.onchange=()=>{if(!input.checked||input.disabled||!active())return;edited=true;if(kind==='model'){selectedModel=id;selectedEffort='';render();}else{selectedEffort=id;renderEffort();}};
        choice.append(input,name);
        if(kind==='model'){
          if(value.quotaWindows?.length)choice.append(QuotaDisplay.badges(value.quotaWindows,{slots}));
          else if(value.quotaTag){const badge=this.node('span','model-choice-badge',value.quotaTag);badge.title=value.resetNote||value.quotaTag;if(value.quotaStatus)badge.classList.add('badge-'+value.quotaStatus);choice.append(badge);}
          choice.title=id;const check=this.node('span','model-choice-check','✓');check.setAttribute('aria-hidden','true');choice.append(check);
        }
        container.append(choice);
      };
      if(!isGroupedModel){for(const value of values)appendChoice(host,value);restoreFocus();return;}
      for(const value of values)if(value.orchestrator!==true&&value.id!=='__custom__')appendChoice(host,value);
      const group=this.node('div','ds-model-group');group.setAttribute('role','group');group.setAttribute('aria-label','Orchestrator');
      const head=this.node('div','ds-model-group-head');head.append(this.node('span','ds-model-group-title','Orchestrator'),this.translated('span','规划 + 执行','ds-model-group-subtitle'));group.append(head);
      for(const value of values)if(value.orchestrator===true)appendChoice(group,value);
      host.append(group);
      for(const value of values)if(value.id==='__custom__')appendChoice(host,value);
      restoreFocus();
    };
    const renderEffort=()=>{const row=rows.find(item=>item.id===selectedModel),options=capabilities.effort===false?[]:(row?.efforts||[]).map(item=>typeof item==='string'?{id:item,name:item}:item).filter(item=>item?.id),custom=!options.length&&capabilities.manualEffort===true&&row?.supportsEffort!==false;
      if(selectedEffort==='__custom__'&&!custom)selectedEffort=manualEffort.value.trim();
      effort.replaceChildren(...options.map(item=>new Option(item.name||item.id,item.id)));if(selectedEffort!=='__custom__'&&!(edited&&selectedEffort)&&!options.some(item=>item.id===selectedEffort))selectedEffort=options.some(item=>item.id===(selectedModel===current?currentEffort:row?.defaultEffort))?(selectedModel===current?currentEffort:row.defaultEffort):options[0]?.id||'';const unavailable=!!selectedEffort&&selectedEffort!=='__custom__'&&!options.some(item=>item.id===selectedEffort);effortField.hidden=!options.length&&!custom&&!unavailable;effortError.hidden=!unavailable;effortError.textContent=unavailable?BridgeI18n.t('所选思考强度已不可用，请重新选择模型或思考强度。'):'';effort.value=selectedEffort;effortOptions.style.setProperty('--effort-columns',options.length<=4?Math.max(1,options.length):options.length<=6?3:4);choices(effortOptions,[...options,...custom?[{id:'__custom__',name:BridgeI18n.t('手动输入')}]:[]],selectedEffort,'effort',saving);
      manualEffort.hidden=selectedEffort!=='__custom__';manualEffort.disabled=saving;manualModel.hidden=selectedModel!=='__custom__';manualModel.disabled=saving;save.disabled=saving||(loadingCatalog&&!identity)||needsReload||!selectedModel||(selectedModel!=='__custom__'&&!rows.some(row=>row.id===selectedModel))||capabilities.models===false||(selectedModel==='__custom__'&&!manualModel.value.trim())||(selectedEffort==='__custom__'&&!manualEffort.value.trim())||(selectedEffort!=='__custom__'&&(!!options.length||!!selectedEffort)&&!options.some(item=>item.id===selectedEffort));};
    const render=()=>{model.value=selectedModel;choices(modelOptions,[...rows,...capabilities.manualModels===true?[{id:'__custom__',name:BridgeI18n.t('手动输入模型名称')}]:[]],selectedModel,'model',saving);renderEffort();};
    manualModel.oninput=manualEffort.oninput=()=>{if(active()){edited=true;renderEffort();}};
    const populateSelect=items=>{
      if(!items.some(row=>row.orchestrator===true)){model.replaceChildren(...items.map(row=>new Option(row.name||row.id,row.id)));return;}
      const regular=items.filter(row=>row.orchestrator!==true),orchestrators=items.filter(row=>row.orchestrator===true),group=document.createElement('optgroup');
      group.label='Orchestrator';group.setAttribute('label','Orchestrator');
      group.append(...orchestrators.map(row=>new Option(row.plannerName||row.name||row.id,row.id)));
      model.replaceChildren(...regular.map(row=>new Option(row.name||row.id,row.id)),group);
    };
    let selectionIdentity=identity;
    const showCatalog=(catalog,preserve=false,fromCache=false)=>{
      if(provider==='claude'&&this.state.access?.gateway==='rust'&&!fromCache)selectionIdentity=catalog.cache?.identity||'';
      const offered=Array.isArray(catalog.models)?catalog.models.filter(row=>row&&typeof row.id==='string'&&row.id):[];rows=offered;capabilities={...this.state.capabilities,...catalog.capabilities};for(const key of ['manualModels','manualEffort'])if(ClientIdentity.family(provider)==='deepseek'||typeof this.state.capabilities[key]==='boolean')capabilities[key]=this.state.capabilities[key]===true;
      const nativeModel=offered.some(row=>row.id===this.state.model)?this.state.model:(this.state.model&&(fromCache||!catalog.currentModel)?this.state.model:catalog.currentModel||this.state.model||'');
      const alias=this.state.modelCatalogAlias;
      current=alias&&alias.source===nativeModel&&!offered.some(row=>row.id===nativeModel)&&offered.some(row=>row.id===alias.id)?alias.id:nativeModel;
      currentEffort=this.state.effort||catalog.currentEffort||'';const draft=preserve||edited;selectedModel=draft?selectedModel:offered.some(row=>row.id===current)?current:capabilities.manualModels===true?'__custom__':'';if(!draft)manualModel.value=nativeModel;selectedEffort=draft?selectedEffort:'';populateSelect(rows);needsReload=false;render();const stamp=catalog.cache?.updatedAt;updated.textContent=Number.isFinite(stamp)&&stamp>0?BridgeI18n.t('更新于：')+new Date(stamp*1000).toLocaleString(BridgeI18n.locale()):'';notice.replaceChildren();if(fromCache)window.BridgeOfflineReads?.saveModels(this.offlineRoute(),this.contextAccount,catalog);else this.recordQuota(catalog);if(catalog.usageSummary||this.quotaSnapshot?.key===this.quotaScope()){QuotaDisplay.summary(notice,this.quotaValue(),{slots:QuotaDisplay.columns(rows.map(row=>row.quotaWindows)),models:rows});}else{notice.className='muted';notice.textContent=(catalog.notice||(ClientIdentity.family(provider)==='deepseek'&&capabilities.manualModels!==true?'更新 DSH 接入插件后可使用手动输入模型和思考强度':!rows.length?'暂未提供可用模型':current&&!selectedModel?'当前聊天模型不在可用列表中，请选择模型后应用。':'')).split('\n').map(line=>BridgeI18n.t(line)).join('\n');}if(draft&&selectedModel&&selectedModel!=='__custom__'&&!rows.some(row=>row.id===selectedModel))notice.append(this.node('p','error',BridgeI18n.t('所选模型已不在目录中，请重新选择后应用。')));};
    if(cached?.models?.length)showCatalog(cached,false,true);
    const load=async(preserve,forceRefresh=preserve)=>{if(saving||!active())return;const ticket=++request,prevUpdated=updated.textContent;loadingCatalog=true;refresh.disabled=true;error.textContent='';render();if(!rows.length)notice.textContent=BridgeI18n.t('正在读取模型…');else if(forceRefresh)updated.textContent=BridgeI18n.t('正在刷新模型与额度…');try{let catalog=await this.readModelCatalog(sid,provider,forceRefresh);if(ticket!==request||!active()){if(!active())dialog.close();return;}if(identity&&catalog.cache?.identity!==identity){needsReload=true;throw Error(BridgeI18n.t('账号已切换，请重新打开模型设置'));}catalog={...catalog,...window.BridgeModelCatalogCache.write(this.modelCatalogs,namespace,catalog)};showCatalog(catalog,preserve);}catch(failure){if(ticket===request){if(active()){if(updated.textContent===BridgeI18n.t('正在刷新模型与额度…'))updated.textContent=prevUpdated;if(needsReload)error.textContent=BridgeI18n.t(failure.message);else{this.quotaReadError={key:this.quotaScope(),message:BridgeI18n.t(failure.message)};this.renderQuotaTool();if(this.quotaSnapshot?.key===this.quotaScope()){QuotaDisplay.summary(notice,{...this.quotaValue(),status:'stale'},{models:rows});notice.append(this.node('p','error',BridgeI18n.t(failure.message)));}else notice.textContent=BridgeI18n.t(failure.message);}}else dialog.close();}}finally{if(ticket===request&&active()){loadingCatalog=false;refresh.disabled=false;render();}}};
    form.onsubmit=async event=>{event.preventDefault();if(!active()||saving||save.disabled)return;request++;saving=true;const body={model:selectedModel==='__custom__'?manualModel.value.trim():selectedModel};if(selectionIdentity)body.modelCatalogIdentity=selectionIdentity;if(selectedModel==='__custom__')body.manualModel=true;if(!effortField.hidden&&selectedEffort){body.effort=selectedEffort==='__custom__'?manualEffort.value.trim():selectedEffort;if(selectedEffort==='__custom__')body.manualEffort=true;}refresh.disabled=true;cancel.disabled=true;close.disabled=true;render();error.textContent='';try{const result=await this.mutate('settings',body,sid);if(result&&active())dialog.close();else if(active()&&!result){needsReload=true;error.textContent=this.error.textContent||BridgeI18n.t('结果待核对，请检查桌面原会话');}}finally{saving=false;if(active()){refresh.disabled=false;cancel.disabled=false;close.disabled=false;render();}}};
    if(!cached?.models?.length&&capabilities.manualModels===true){selectedModel='__custom__';manualModel.value=current;}
    const staleAntigravity=ClientIdentity.family(provider)==='antigravity'&&(!cached?.models?.length||!Number.isFinite(cached?.cache?.updatedAt)||cached.cache.updatedAt<=0||(Date.now()/1000-cached.cache.updatedAt)>=60);
    await load(false,staleAntigravity);
  }
  async permissions(){
    if(!this.sid||!this.canMutate()||!this.state?.capabilities?.permissions)return;
    const scope=this.writeScope(),value=await this.request(this.path('access'));
    const current=()=>scope===this.writeScope()&&this.state?.capabilities?.permissions;
    if(!current())return;
    const dialog=this.dialog(value.title||'权限');
    if(value.notice)dialog.append(this.translated('p',value.notice,'muted'));
    for(const option of value.options||[]){
      const mode=option.value??option.id;
      const selected=mode===value.mode;
      const commit=async confirmed=>{
        if(!current()||!dialog.open||!this.canMutate()||this.busy||option.disabled)return;
        const bindRevision=this.provider==='deepseek'||this.provider==='antigravity'&&this.state?.access?.gateway==='rust';
        const binding=bindRevision?{accessRevision:value.accessRevision}:{};
        if(await this.mutate('access',{mode,...binding,...(confirmed?{confirmed:true}:{})}))dialog.close();
      };
      const button=this.button('',()=>{
        if(!current())return dialog.close();
        if(option.disabled)return;
        if(selected&&value.title)return dialog.close();
        if(!option.requiresConfirmation||selected)return commit(mode==='bypassPermissions'||option.requiresConfirmation===true);
        const label=document.createElement('label'),check=document.createElement('input');
        const question=({'native-auto':'我同意由 Antigravity 判断是否允许运行命令',
          'native-turbo':'我了解 Turbo 会不受限制地运行此会话的命令',
          'native-inherit':'我了解项目或本机设置可能允许更多操作',
          'auto-allow':'我同意自动允许发送给网关的审批请求'})[mode];
        check.type='checkbox';label.append(check,BridgeI18n.t(question||'我了解完全访问允许直接修改文件和执行命令'));
        const submit=this.button('确认启用',()=>check.checked&&commit(true));submit.disabled=true;
        check.onchange=()=>{submit.disabled=!check.checked;};
        dialog.querySelectorAll('.permission-option').forEach(row=>row.remove());dialog.append(label,submit);
      });
      permissionOption(button,mode,option.label||option.name||mode,option.description||'',selected);
      button.disabled=option.disabled===true;
      if(selected&&value.inherited){
        const origin=this.translated('span','来自设置','permission-origin');
        if(value.originHint)origin.title=BridgeI18n.t(value.originHint);
        button.querySelector('strong').append(origin);
      }
      dialog.append(button);
    }
    dialog.showModal();
  }
  chatDetails(){
    if(!this.state||!this.sid)return;
    this.onOpenSessionMenu?.({...this.rows.find(row=>row.id===this.sid),...this.state,id:this.sid},this.provider,this.titleButton);
  }

  async loadNotificationPolicy(){
    const sid=this.sid,provider=this.provider,generation=this.generation;if(!sid||this.state?.capabilities?.notifications===false)return;
    try{const value=await this.request(this.path('notifications',sid,provider));if(sid===this.sid&&provider===this.provider&&generation===this.generation){this.notificationPolicy=value;this.updateComposer();}}catch{}
  }
  async notifications(){
    const sid=this.sid,provider=this.provider,generation=this.generation;if(!sid||!this.state)return;
    const dialog=this.dialog('聊天通知设置'),loading=this.translated('p','正在读取…','muted'),current=()=>sid===this.sid&&provider===this.provider&&generation===this.generation&&dialog.open;
    dialog.append(loading);dialog.showModal();
    try{
      const value=await this.request(this.path('notifications',sid,provider));if(!current())return dialog.close();loading.remove();this.notificationPolicy=value;this.updateComposer();
      const form=this.node('form'),fields={};
      for(const [key,title] of [['requests','请求处理通知'],['completion','运行完毕通知']]){
        const label=this.node('label'),select=this.node('select');this.label(select,title);label.append(this.translated('span',title),select);
        for(const [id,text] of [['inherit','跟随全局设置'],['on','开启'],['off','未开启']]){const option=this.translated('option',text);option.value=id;select.add(option);}select.value=value[key]||'inherit';fields[key]=select;form.append(label);
      }
      const error=this.node('p','error');error.setAttribute('role','alert');const save=this.button('保存配置',()=>{});save.type='submit';save.className='primary';
      form.append(this.translated('p',value.available?'通知通道已开启':'尚未配置通知通道，请在第三方通知中配置。','muted'),error,save);
      form.onsubmit=async event=>{event.preventDefault();if(!current())return dialog.close();if(save.disabled)return;save.disabled=true;error.textContent='';try{const policy=await this.request(this.path('notifications',sid,provider),{requests:fields.requests.value,completion:fields.completion.value});if(current()){this.notificationPolicy=policy;this.updateComposer();dialog.close();this.notify(BridgeI18n.t('聊天提醒设置已保存'));}}catch(failure){if(current())error.textContent=BridgeI18n.t(failure.message);}finally{save.disabled=false;}};
      dialog.append(form);
    }catch(error){if(current()){loading.textContent=BridgeI18n.t(error.message);loading.className='error';}}
  }
  async create(){
    if(this.previewOnly)return;
    const generation=this.generation,provider=this.provider,dialog=this.dialog('新建聊天'),loading=this.translated('p','正在读取…','muted');
    dialog.classList.add('project-picker');const heading=dialog.querySelector('h2');heading.classList.add('dialog-content-start');heading.tabIndex=-1;heading.autofocus=true;
    const clientLabel=this.node('p','project-picker-client',this.clientStates?.find(row=>row.id===provider)?.name||provider);dialog.append(clientLabel,loading);dialog.showModal();
    const current=()=>generation===this.generation&&provider===this.provider&&dialog.open;
    try{
      const value=await this.request(this.path('projects',null));if(!current())return dialog.close();loading.remove();
      const projects=value.projects||[],canBrowse=Array.isArray(value.environments)&&value.browseDirectories!==false,environments=Array.isArray(value.environments)?value.environments:ClientIdentity.family(provider)==='claude'?['code','cowork','cli'].filter(kind=>projects.some(row=>row.surface===kind)).map(kind=>({key:kind,surface:kind,name:kind==='code'?'Claude · Code':kind==='cowork'?'Claude · Cowork':'Claude Code CLI'})):[{key:'desktop',surface:'desktop',name:'DeepSeek Harness'}];
      if(environments.length===1){const env=environments[0];clientLabel.textContent=env.host==='local'?(env.name||env.hostLabel||'此电脑').replace('此电脑',BridgeI18n.t('此电脑')):env.name||clientLabel.textContent;}
      const form=this.node('form'),surface=this.node('select'),project=this.node('select'),title=this.node('input'),message=this.node('textarea'),error=this.node('p','error'),workspace=this.node('section','project-picker-workspace'),location=this.node('details','project-picker-location'),summary=this.node('summary'),fullPath=this.node('p','muted'),browse=this.button('选择目录',()=>chooseDirectory());
      this.label(surface,'运行环境');this.label(project,'项目');title.maxLength=120;title.placeholder=BridgeI18n.t('留空将由Agent自行命名');this.label(title,'聊天名称');message.rows=3;message.maxLength=100000;this.label(message,'首条消息');error.setAttribute('role','alert');browse.className='plain project-picker-browse';location.append(summary,fullPath);workspace.append(location,browse);
      const field=(label,input,parent=form)=>{const node=this.node('label');node.append(this.translated('span',label),input);parent.append(node);return node;};
      for(const row of environments)surface.add(new Option(row.host==='local'?(row.name||row.hostLabel||row.key).replace('此电脑',BridgeI18n.t('此电脑')):row.name||row.hostLabel||row.key,row.key));
      const preferred=environments.find(row=>row.surface===(this.state?.surfaceDirKey||this.state?.backend)&&(!this.state?.host||row.host===this.state.host));if(preferred)surface.value=preferred.key;
      const environmentField=field('运行环境',surface);environmentField.hidden=environments.length<2;field('项目',project,workspace);workspace.append(location,browse);form.append(workspace);const titleField=field('聊天名称',title),messageField=field('首条消息',message),actions=this.node('div','project-picker-actions'),cancel=this.button('取消',()=>dialog.close()),create=this.button('创建并打开',()=>{});create.type='submit';create.className='primary';actions.append(cancel,create);form.append(error,actions);dialog.append(form);
      let directory=null,saving=false,trustTarget=null,modelPicker=null;
      const trust=this.button('确认工作区信任…',async()=>{
        const target=trustTarget;if(!target||saving||!current())return;
        saving=true;trust.disabled=true;create.disabled=true;
        try{
          const registered=await this.request(this.path('projects/register',null,provider),{environment:target.environment,path:target.path,createDirectory:false});
          const active=()=>current()&&trustTarget===target&&environment()?.key===target.environment&&path()===target.path;
          if(!active())return;
          const row=registered.project,state=await this.request(this.path('projects/trust',null,provider),{projectKey:row.key,confirmed:false});
          if(!active())return;
          if(!state.trusted){
            if(!await window.BridgeProjectPicker.confirmTrust({path:row.cwd,environment:environment()?.name,isCurrent:active})||!active())return;
            await this.request(this.path('projects/trust',null,provider),{projectKey:row.key,confirmed:true});
          }
          if(active()){trustTarget=null;trust.hidden=true;error.textContent=BridgeI18n.t('已信任工作区，请再次点击创建并发送。');}
        }catch(failure){if(current())error.textContent=BridgeI18n.t(failure.message);}
        finally{saving=false;if(current()){trust.disabled=false;update();}}
      });trust.className='plain';trust.hidden=true;error.after(trust);
      const environment=()=>environments.find(row=>row.key===surface.value),matches=row=>Array.isArray(value.environments)?row.environment===surface.value||!row.environment&&row.surface===environment()?.surface&&(!row.host||row.host===environment()?.host):ClientIdentity.family(provider)!=='claude'||row.surface===surface.value;
      const selected=()=>projects.find(row=>row.key===project.value),path=()=>project.value==='__directory__'?directory?.path:selected()?.cwd;
      const update=()=>{
        if(trustTarget&&(trustTarget.environment!==environment()?.key||trustTarget.path!==path())){trustTarget=null;trust.hidden=true;}
        const env=environment(),cli=env?.surface==='cli',requiresMessage=env?.createRequiresMessage??(ClientIdentity.family(provider)==='claude'||value.createRequiresMessage===true),cwd=path()||'';
        titleField.hidden=cli||env?.createTitle===false;message.required=requiresMessage;messageField.hidden=!requiresMessage;
        create.dataset.i18n=requiresMessage?'创建并发送':'创建并打开';create.textContent=BridgeI18n.t(create.dataset.i18n);create.disabled=saving||!env||!project.value||project.value==='__directory__'&&!directory||!!modelPicker&&!modelPicker.valid();
        location.hidden=!cwd;summary.textContent=cwd.split(/[\\/]/).filter(Boolean).slice(-2).join(' / ')||cwd;fullPath.textContent=cwd;location.open=false;browse.hidden=!canBrowse||!env;browse.dataset.i18n=cwd?'更换目录':'选择目录';browse.textContent=BridgeI18n.t(browse.dataset.i18n);
      };
      const refreshModels=()=>{
        if(value.createModels!==true)return;
        if(!modelPicker){const root=this.node('section');form.insertBefore(root,titleField);modelPicker=new window.BridgeCreationModelPicker({root,cache:this.modelCatalogs,namespace:()=>[this.listCacheIdentity,this.listCacheHost||'local',provider],isCurrent:current,onChange:update,...(ClientIdentity.family(provider)==='antigravity'?{fallbackCapabilities:{manualModels:true,manualEffort:false,effort:true}}:{})});dialog.addEventListener('close',()=>modelPicker.dispose(),{once:true});}
        const env=environment();if(!env||!project.value||project.value==='__directory__'&&!directory){modelPicker.clear();return;}
        const query=new URLSearchParams({environment:env.key,...(project.value==='__directory__'?{path:directory.path}:{projectKey:project.value})});
        const scope=JSON.stringify([this.listCacheIdentity,this.listCacheHost,provider,query.toString()]);
        modelPicker.load(scope,refresh=>this.request(this.path('create-models',null,provider,{...Object.fromEntries(query),...(refresh?{refresh:'true'}:{})})));
      };
      const sync=()=>{directory=null;error.textContent='';project.replaceChildren();for(const row of projects.filter(matches))project.add(new Option(row.name,row.key));if(canBrowse&&environment())project.add(new Option(BridgeI18n.t('选择其他目录…'),'__directory__'));update();refreshModels();};
      const chooseDirectory=()=>{
        const env=environment();if(!env||saving)return;
        return window.BridgeProjectPicker.choose({environment:env.host==='local'?(env.name||env.hostLabel||'此电脑').replace('此电脑',BridgeI18n.t('此电脑')):env.name,path:path()||null,isCurrent:()=>current()&&environment()?.key===env.key,
          request:body=>this.request(this.path('projects/browse',null,provider),{environment:env.key,...body}),
          onSelect:chosen=>{directory=chosen;project.value='__directory__';update();refreshModels();}});
      };
      surface.onchange=sync;project.onchange=()=>{update();refreshModels();};sync();heading.focus({preventScroll:true});
      if(!environments.length||!projects.length&&!canBrowse)error.textContent=BridgeI18n.t('请先在客户端创建一个项目会话');
      form.onsubmit=async event=>{
        event.preventDefault();if(!current())return dialog.close();if(saving||create.disabled)return;
        const env=environment(),cli=env?.surface==='cli';
        if(message.required&&!message.value.trim()){error.textContent=BridgeI18n.t('请输入首条消息');return;}
        saving=true;modelPicker?.setBusy(true);error.textContent='';form.querySelectorAll('input,textarea,select,button').forEach(node=>node.disabled=true);
        try{
          const selection=modelPicker?{environment:env.key,...modelPicker.selection()}:{};
          let projectKey=project.value;
          if(projectKey==='__directory__'){
            const registered=await this.request(this.path('projects/register',null,provider),{environment:env.key,path:directory.path,createDirectory:false});
            if(!current())return;const row=registered.project;projects.push(row);project.add(new Option(row.name,row.key));project.value=row.key;projectKey=row.key;
          }
          const body={projectKey,...selection};if(!cli&&env?.createTitle!==false&&title.value.trim())body.title=title.value.trim();if(message.required)body.firstMessage=message.value.trim();
          const result=await this.mutate('create',body,null);
          if(current()&&result?.code==='workspace-trust-required'&&result.canConfirmTrust&&canBrowse&&result.workspace===path()){
            trustTarget={environment:env.key,path:result.workspace};trust.hidden=false;
          }
          if(result?.result?.id&&current()){
            const warning=result.notice||result.result.notice||result.result.warning||(result.titleStatus==='unconfirmed'||result.result.titleStatus==='unconfirmed'?'会话已创建，标题结果待核对；请在原客户端检查':'');
            if(warning)this.notify(BridgeI18n.t(warning));
            dialog.close();await this.open(result.result.id);
          }else if(current())error.textContent=BridgeI18n.t(result?.status==='blocked'?result.message:'结果待核对，请检查原会话列表');
        }catch(failure){if(current())error.textContent=BridgeI18n.t(failure.message);}
        finally{saving=false;if(current()){modelPicker?.setBusy(false);form.querySelectorAll('input,textarea,select,button').forEach(node=>node.disabled=false);update();}}
      };
    }catch(error){if(current()){loading.textContent=BridgeI18n.t(error.message);loading.className='error';}}
  }
  relabel(){this.renderConnectionStatus();this.listStamp='';this.requestStamp='';this.search.placeholder=BridgeI18n.t('搜索');this.input.placeholder=BridgeI18n.t('继续这条聊天…');[...this.mode.options].forEach((option,i)=>option.textContent=BridgeI18n.t(['发送新消息','完成后发送','补充当前任务'][i]));[...this.workMode.options].forEach((option,i)=>option.textContent=BridgeI18n.t(['普通模式','计划模式','目标模式'][i]));this.listMode.options[0].textContent=BridgeI18n.t('最近交互');this.listMode.options[1].textContent=BridgeI18n.t('按项目');if(this.statusKey&&!globalThis.window?.OfflineChatReader?.enabled)this.status.textContent=BridgeI18n.t(this.statusKey);this.renderList();this.attachments.render();this.updateComposer();this.renderMessages(this.lastMessages||[]);this.resizeInput();this.workbench.relabel();if(this.sid)this.renderNotice();if(this.sid)this.renderRequests(this.freshDetail?this.state?.requests||[]:[]);}
}
if(typeof module!=='undefined')module.exports={DesktopSessionsView};
