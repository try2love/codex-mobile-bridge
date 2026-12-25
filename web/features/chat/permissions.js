'use strict';
// Shared presentation only; callers retain their own permission/confirmation flow.
function permissionIcon(preset){
  const names={ask:'permissions',default:'permissions','auto-review':'permission-review','full-access':'permission-full',
    bypassPermissions:'permission-full',acceptEdits:'edit',plan:'plan',desktop:'permission-desktop',
    'mobile-ask':'permission-mobile','auto-allow':'permission-full',build:'permissions',guarded:'permission-review',yolo:'permission-full',
    'native-request-review':'permission-lock','native-auto':'permission-shield','native-turbo':'permission-full','native-inherit':'permission-custom'};
  return ComposerIcons.create(Object.hasOwn(names,preset)?names[preset]:'permission-custom');
}

// A preset name such as Auto is also an ordinary translated UI string.
function permissionLabel(node,preset,label){
  if(['native-request-review','native-auto','native-turbo'].includes(preset)){
    delete node.dataset.i18n;
    if(node.textContent!==label)node.textContent=label;
  }else{
    node.dataset.i18n=label;
    const translated=BridgeI18n.t(label);
    if(node.textContent!==translated)node.textContent=translated;
  }
}

function permissionOption(button,preset,label,help,selected){
  button.className='permission-option';button.type='button';
  button.setAttribute('aria-pressed',String(selected));
  const svg=permissionIcon(preset);
  const copy=document.createElement('span'),title=document.createElement('strong'),description=document.createElement('small');
  permissionLabel(title,preset,label);
  description.dataset.i18n=help;description.textContent=BridgeI18n.t(help);copy.append(title,description);
  const check=document.createElement('span');check.className='permission-check';if(selected)check.append(ComposerIcons.create('check'));check.setAttribute('aria-hidden','true');
  button.append(svg,copy,check);return button;
}

// Offline inspection shares the durable, account-bound route used by the composer.
const OfflineComposerReads={
  active(){return !!window.OfflineChatReader?.enabled||globalThis.navigator?.onLine===false;},
  snapshot(route,account){
    const record=route&&window.BridgeOfflineComposer?.peek(route);
    return !account||record?.account===account?record?.context:undefined;
  },
  sameRoute(a,b){return a?.provider===b?.provider&&a?.host===b?.host&&a?.session===b?.session;},
  load(route){return route&&window.BridgeOfflineComposer?.get(route)?.catch(()=>null);},
  stamp(value){
    const stamp=typeof value==='string'?Date.parse(value):value;
    return Number.isFinite(stamp)&&stamp>0?(stamp<1e12?stamp*1000:stamp):Date.now();
  },
  status(stamp){
    const t=BridgeI18n.t;
    return Number.isFinite(stamp)&&stamp>0
      ?t('最后同步')+' · '+new Date(stamp).toLocaleString(BridgeI18n.locale())
      :t('本机暂无记录');
  },
  // 原生离线存储往返会重排对象 key 顺序，判重不能用裸 JSON.stringify（键序不同会永远判定为「变了」，
  // 导致 saveContext → bridge-offline-composer-change → renderContext → saveUsage → saveContext 死循环）。
  stable(value){
    if(Array.isArray(value))return value.map(item=>this.stable(item));
    if(!value||typeof value!=='object')return value;
    const out={};
    for(const key of Object.keys(value).sort())if(value[key]!==undefined)out[key]=this.stable(value[key]);
    return out;
  },
  same(a,b){return JSON.stringify(this.stable(a))===JSON.stringify(this.stable(b));},
  save(route,account,key,value,stamp){
    if(!route||!account||this.active())return;
    const previous=window.BridgeOfflineComposer?.peek(route);
    const reading=previous?.account===account?previous.context?.[key]:undefined,syncedAt=this.stamp(stamp);
    if(reading&&(stamp&&reading.syncedAt>syncedAt||
       this.same({...reading,syncedAt:undefined},value)&&(!stamp||reading.syncedAt===syncedAt)))return;
    void window.BridgeOfflineComposer?.saveContext(route,{[key]:{...value,syncedAt}},account)?.catch(()=>{});
  },
  saveUsage(route,account,view){
    const {contextUsage,contextUsageStatus,lastPromptContextUsage}=view||{};
    if(contextUsage||contextUsageStatus==='unsupported'||lastPromptContextUsage)
      this.save(route,account,'usage',{contextUsage,contextUsageStatus,lastPromptContextUsage},
        contextUsage?.updatedAt||lastPromptContextUsage?.updatedAt);
  },
  saveModels(route,account,catalog){
    if(!Array.isArray(catalog?.models)||catalog.modelError||catalog.cache?.state==='legacy')return;
    const rows=catalog.models.filter(row=>typeof row?.id==='string'&&row.id).map(({id,name})=>({id,name:name||id}));
    this.save(route,account,'models',{rows},catalog.cache?.updatedAt);
  },
  open(route,kind,isCurrent,account=()=>null){
    if(!route||!this.active())return;
    this.current?.close();
    const t=BridgeI18n.t,dialog=document.createElement('dialog'),head=document.createElement('div'),title=document.createElement('h2');
    const titleCopy=t(kind==='models'?'可用模型':'剩余额度');
    dialog.className='picker';dialog.setAttribute('aria-label',titleCopy);head.className='picker-head';title.textContent=titleCopy;
    const close=document.createElement('button');close.type='button';close.className='icon-button';close.setAttribute('aria-label',t('关闭'));close.append(ComposerIcons.create('close'));close.onclick=()=>dialog.close();
    head.append(title,close);
    const content=document.createElement('div'),status=document.createElement('p');status.className='muted';
    dialog.append(head,content,status);document.body.append(dialog);
    let rendered;
    const draw=()=>{
      if(!dialog.open)return;
      if(!this.active()||!isCurrent()){dialog.close();return;}
      const saved=this.snapshot(route,account())?.[kind],signature=JSON.stringify(saved);
      if(signature===rendered&&status.textContent)return;
      rendered=signature;
      status.textContent=this.status(saved?.syncedAt);
      if(kind==='quota')QuotaDisplay.summary(content,saved?.value);
      else{
        const list=document.createElement('ul');
        for(const row of saved?.rows||[]){
          const item=document.createElement('li');item.textContent=row.name||row.id;list.append(item);
        }
        content.replaceChildren(...(list.children.length?[list]:[]));
        if(saved&&!list.children.length)content.textContent=t('暂未提供可用模型');
      }
    };
    this.current=dialog;this.draw=draw;
    dialog.addEventListener('close',()=>{if(this.current===dialog){this.current=null;this.draw=null;}dialog.remove();},{once:true});
    dialog.showModal();draw();
    void Promise.resolve(this.load(route)).then(draw,()=>{});
    return dialog;
  }
};
if(typeof window!=='undefined')window.BridgeOfflineReads=OfflineComposerReads;

// All clients and side chats share native context usage and last-prompt semantics.
class ContextUsageControl {
  compactAction(){
    const state=this.state,caps=state?.capabilities;
    if(!this.onCompact||state?.readOnlyPreview||state?.readOnly||state?.access?.readOnly||
       !(caps?.compactSupported===true||caps?.compact===true))return null;
    const reason=state.offline||!state.connected||globalThis.navigator?.onLine===false?'请先连接原会话后再压缩上下文':
      state.requests?.length||state.status==='waiting'?'原会话正在等待交互确认，请先回应后再压缩上下文':
      ['active','running','busy'].includes(state.status)?'任务运行中，结束后可压缩上下文。':
      state.submissions?.length||state.queuedCount||Array.isArray(state.queue)&&state.queue.length?'请先处理待发送的消息，再压缩上下文。':
      state.busy||this.inFlight?'此指令当前不可用，请使用菜单中的可用选项。':
      caps.compact!==true?'暂时无法确认会话空闲，请稍后再试。':'';
    return {enabled:!reason,disabledReason:reason};
  }
  constructor({onCompact}={}){
    this.onCompact=onCompact;this.button=document.createElement('button');this.button.type='button';this.button.className='tool-button context-usage';this.button.hidden=true;
    this.ring=document.createElement('span');this.ring.className='context-usage-ring';this.ring.setAttribute('aria-hidden','true');this.button.append(this.ring);
    this.button.onclick=()=>this.open();
  }
  update(state){
    const sameSession=state&&state.id===this.state?.id&&state.scope===this.state?.scope;
    if(!sameSession||state.account&&this.account&&state.account!==this.account){
      this.dialog?.close();this.account=null;
    }
    if(state?.account)this.account=state.account;
    this.state=state;
    if(this.dialog?.open)this.renderDetails();
    if(this.button.hidden!==!state)this.button.hidden=!state;
    const usage=state?.contextUsage;
    const known=usage?.measurement!=='lastPrompt'&&Number.isFinite(usage?.usedTokens)&&usage.usedTokens>=0&&Number.isFinite(usage.contextWindow)&&usage.contextWindow>0;
    const percent=known?Math.round(usage.usedTokens/usage.contextWindow*100):null;
    const ringPercent=known?Math.min(percent,100)+'%':'0%';
    if(this.ringPercent!==ringPercent){
      this.ring.style.setProperty('--context-percent',ringPercent);
      this.ringPercent=ringPercent;
    }
    if(this.ring.classList.contains('unknown')===known)this.ring.classList.toggle('unknown',!known);
    const label=BridgeI18n.t('上下文')+(known?percent+'%':' · '+BridgeI18n.t('暂未提供'));
    if(this.button.title!==label){
      this.button.title=label;
      this.button.setAttribute('aria-label',label);
    }
  }
  open(){
    if(!this.state||this.dialog?.open)return;
    const dialog=this.dialog=document.createElement('dialog');dialog.className='picker';
    const title=document.createElement('h2');title.textContent=BridgeI18n.t('上下文使用量');dialog.setAttribute('aria-label',title.textContent);
    const close=document.createElement('button');close.type='button';close.className='icon-button';close.append(ComposerIcons.create('close'));close.setAttribute('aria-label',BridgeI18n.t('关闭'));close.onclick=()=>dialog.close();const head=document.createElement('div');head.className='picker-head';head.append(title,close);
    this.details=document.createElement('div');
    dialog.append(head,this.details);
    if(this.onCompact){
      const button=this.compactButton=document.createElement('button');button.type='button';button.textContent=BridgeI18n.t('压缩上下文');
      button.onclick=async()=>{
        if(this.dialog!==dialog||!dialog.open||button.hidden||button.disabled||!this.compactAction()?.enabled)return;
        this.inFlight=dialog;this.renderDetails();
        try{if(await this.onCompact())dialog.close();}
        finally{
          if(this.inFlight===dialog)this.inFlight=null;
          if(this.dialog===dialog&&dialog.open)this.renderDetails();
        }
      };
      dialog.append(button);
    }
    const connectionChanged=()=>{if(this.dialog===dialog&&dialog.open)this.renderDetails();};
    window.addEventListener('offline',connectionChanged);window.addEventListener('online',connectionChanged);
    dialog.addEventListener('close',()=>{
      window.removeEventListener('offline',connectionChanged);window.removeEventListener('online',connectionChanged);
      if(this.dialog===dialog){this.dialog=null;this.details=null;this.compactButton=null;}
      dialog.remove();
    },{once:true});
    this.renderDetails();document.body.append(dialog);dialog.showModal();
  }
  renderDetails(){
    const lines=[],line=(label,value)=>lines.push(BridgeI18n.t(label)+(value===undefined?'':' · '+value));
    const offline=this.state.offline===true||this.state.connected===false||navigator.onLine===false;
    const usage=this.state.contextUsage,previous=this.state.lastPromptContextUsage,number=value=>Number.isFinite(value)&&value>=0?value.toLocaleString(BridgeI18n.locale()):BridgeI18n.t('暂未提供');
    if(!usage&&(!this.state.readOnlyPreview||this.state.contextUsageStatus==='unsupported'))line(this.state.contextUsageStatus==='unsupported'?'当前客户端或会话模式未提供上下文用量接口。':this.state.contextUsageStatus==='unavailable'?'当前会话尚未提供上下文用量；有可用数据时会自动更新。':'当前客户端尚未提供此会话的上下文用量。');
    else if(usage){
      line(usage.measurement==='lastPrompt'?'最近一次模型输入':'已用 Token',number(usage.usedTokens));line('上下文容量',number(usage.contextWindow));
      if(usage.measurement!=='lastPrompt'&&usage.contextWindow>0&&Number.isFinite(usage.usedTokens)&&usage.usedTokens>=0)line('使用占比',(usage.usedTokens/usage.contextWindow*100).toFixed(1)+'%');
      if(usage.model)line('模型',usage.model);
      if(Number.isFinite(usage.autoCompactThresholdTokens))line('自动压缩阈值',number(usage.autoCompactThresholdTokens));
      if(Number.isFinite(usage.pressureTokens)&&usage.pressureTokens!==usage.usedTokens)line('已确认上下文 Token',number(usage.pressureTokens));
      for(const [key,label] of [['inputTokens','最近输入 Token'],['cacheReadTokens','缓存读取 Token'],['cacheWriteTokens','缓存写入 Token']])if(Number.isFinite(usage.cache?.[key]))line(label,number(usage.cache[key]));
      if(usage.compacted)line('最近一次压缩后统计。');
      if(usage.measurement==='lastPrompt')line('统计最近一次请求的输入与缓存 Token；不包含尚未发送的内容。');
      if(usage.estimated)line('包含客户端对尚未发送内容的估算。');
    }
    if(previous&&!usage){line('最近一次模型输入',number(previous.usedTokens));line('统计最近一次请求的输入与缓存 Token；不包含尚未发送的内容。');}
    if(this.state.readOnlyPreview)lines.push(OfflineComposerReads.status(this.state.syncedAt));
    else if(usage||previous){
      if(offline)line('当前为缓存数据，连接恢复后更新。');
      else if(this.state.preview||usage?.cached||!usage)line('显示最近一次可用的上下文读数。');
    }
    const compact=this.compactAction();
    if(compact?.disabledReason&&!offline&&!this.inFlight&&!this.state.busy)line(compact.disabledReason);
    for(const [index,copy] of lines.entries()){
      let row=this.details.children[index];
      if(!row){row=document.createElement('p');this.details.append(row);}
      if(row.textContent!==copy)row.textContent=copy;
    }
    while(this.details.children.length>lines.length)this.details.children[this.details.children.length-1].remove();
    if(this.compactButton){
      const hidden=!compact,disabled=!compact?.enabled;
      if(disabled&&document.activeElement===this.compactButton)this.dialog.querySelector('.picker-head button')?.focus();
      if(this.compactButton.hidden!==hidden)this.compactButton.hidden=hidden;
      if(this.compactButton.disabled!==disabled)this.compactButton.disabled=disabled;
    }
  }
  dispose(){this.dialog?.close();this.button.remove();}
}

// Linux Desktop and native CLI capability picker; other sessions keep their existing flow.
async function permissionPicker(dialog,{load,save,isCurrent,onSaved,nativeCli=false}){
  const t=BridgeI18n.t,options=document.createElement('div'),status=document.createElement('p'),refresh=document.createElement('button');
  status.className='muted';status.setAttribute('role','status');refresh.type='button';refresh.textContent=t('刷新');
  dialog.append(options,status,refresh);
  let busy=false,revision=0,buttons=[];
  const valid=()=>dialog.open&&isCurrent();
  const setBusy=value=>{busy=value;refresh.disabled=value;for(const [button,available] of buttons)button.disabled=value||!available;};
  const labels={ask:['请求批准','需要额外权限时询问你。'],'auto-review':['帮我批准','由 Codex 审核需要额外权限的操作。'],'full-access':['完全访问权限','允许访问工作区外的文件和网络，无需逐次批准。']};
  const unknown=nativeCli?'无法确认当前 CLI 的权限能力，请检查 CLI 运行时与策略后刷新。':'无法确认当前权限能力，请在桌面检查设置后重新打开此面板。';
  const reload=async()=>{
    if(busy||!valid())return;
    const version=++revision;options.replaceChildren();buttons=[];setBusy(true);status.textContent=t('正在读取权限选项…');
    try{
      const result=await load();if(version!==revision||!valid())return;
      options.replaceChildren();buttons=[];
      for(const option of result.options||[]){
        const preset=option.preset;if(!Object.hasOwn(labels,preset))continue;
        const [label,help]=labels[preset],available=option.available===true;
        const button=permissionOption(document.createElement('button'),preset,label,available?help:option.reason||unknown,result.current===preset);
        buttons.push([button,available]);button.disabled=!available;
        button.onclick=async()=>{
          if(busy||!available||!valid())return;
          if(preset==='full-access'&&!confirm(t('允许此会话完全访问电脑文件和网络？请仅在信任任务内容时开启。')))return;
          setBusy(true);status.textContent='';
          try{
            const response=await save(preset);if(!valid())return;
            if(response.confirmed===true){onSaved(response);dialog.close();}
            else status.textContent=t(nativeCli?'已提交权限设置，等待 CLI 运行时确认。':'已提交权限设置，等待桌面确认。');
          }catch(e){if(valid())status.textContent=t(e.message);}
          finally{setBusy(false);}
        };options.append(button);
      }
      status.textContent=buttons.length?'':t(unknown);
    }catch(e){if(valid())status.textContent=t(e.message);}
    finally{setBusy(false);}
  };
  refresh.onclick=reload;dialog.addEventListener('close',()=>{revision++;});
  await reload();
}
