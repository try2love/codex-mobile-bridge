'use strict';

// Read the scope first. A local history command must never become a model prompt.
const DesktopReview=(()=>{
  const t=key=>BridgeI18n.t(key);
  const count=(key,n)=>t(key).replace('{count}',n);
  const summary=msg=>String(msg.text||'').trim().replace(/\s+/g,' ').slice(0,180)||t('无文本消息');
  function panel(view,title){
    view.reviewDialog?.close();
    const dialog=view.reviewDialog=view.dialog(title);
    dialog.addEventListener('close',()=>{
      if(view.reviewDialog===dialog)view.reviewDialog=null;
      dialog.remove();
    });
    return dialog;
  }
  function points(view,undo){
    return (view.lastMessages||[]).filter(msg=>undo
      ?msg.role==='user'&&Number.isInteger(msg.revertStepIndex)&&msg.revertStepIndex>=0&&msg.revertMessageId
      :msg.role==='assistant'&&msg.forkMessageId).reverse();
  }
  function choosePoint(view,undo){
    const scope=view.writeScope(),messages=points(view,undo);
    if(!view.canChangeHistory()||!messages.length)return;
    const dialog=panel(view,undo?'选择要保留的提问':'选择分支起点');
    const list=view.node('div','ds-review-list');
    dialog.append(view.translated('p',undo?'保留所选提问，撤销它之后的内容。':'选择一条回复，在新会话中继续。','muted'),list);
    for(const message of messages){
      const row=view.button('',()=>{
        dialog.close();
        if(scope!==view.writeScope()||!view.canChangeHistory())return;
        const present=points(view,undo).some(m=>undo?m.revertMessageId===message.revertMessageId:
          m.forkMessageId===message.forkMessageId&&m.text===message.text&&m.version===message.version);
        if(!present){view.notify(t('原消息已变化或不属于该会话，请刷新后重新选择'));return;}
        return undo?view.revert(message):view.fork(message.forkMessageId);
      });
      row.className='ds-review-point';
      row.append(view.node('span','',summary(message)));
      if(message.timestamp){
        const time=new Date(message.timestamp);
        if(!Number.isNaN(time.getTime()))row.append(view.node('small','muted',time.toLocaleString()));
      }
      list.append(row);
    }
    dialog.showModal();
  }
  function commands(view){
    const caps=view.state?.capabilities||{},ready=view.canChangeHistory();
    return [
      {id:'undo',aliases:['rewind'],label:'撤销到指定提问',enabled:ready&&caps.revert===true&&!!points(view,true).length,
       run:()=>choosePoint(view,true)},
      {id:'fork',label:'从指定回复创建分支',enabled:ready&&caps.fork===true&&!!points(view,false).length,
       run:()=>choosePoint(view,false)},
      {id:'artifacts',label:'会话文档',enabled:!!view.chatDocuments().length,run:()=>documents(view)},
    ];
  }
  function showScope(view,area,preview){
    const {laterPrompts,files,fileCount,complete}=preview;
    area.replaceChildren();
    if(laterPrompts)area.append(view.node('p','',count('还将移除之后的 {count} 条提问及回复。',laterPrompts)));
    if(fileCount){
      area.append(view.node('strong','',count('记录到 {count} 个文件有改动',fileCount)));
      const list=view.node('ul','ds-revert-files');
      for(const item of files){
        const row=view.node('li');
        row.append(view.node('span','',item.name),view.node('span','ds-added','+'+item.added),view.node('span','ds-removed','−'+item.removed));
        list.append(row);
      }
      area.append(list);
      if(files.length<fileCount)area.append(view.node('small','muted',count('另有 {count} 个文件',fileCount-files.length)));
    }
    if(!complete)area.append(view.translated('p','无法列出全部文件改动，请在电脑上核对。','muted'));
    else if(!fileCount)area.append(view.translated('p','未记录到文件改动。','muted'));
  }
  async function revert(view,message){
    const sid=view.sid,stepIndex=message?.revertStepIndex,messageId=message?.revertMessageId,scope=view.writeScope();
    const caps=view.state?.capabilities||{};
    if(!view.canChangeHistory()||caps.revert!==true||!Number.isInteger(stepIndex)||stepIndex<0||!messageId)return;
    const dialog=panel(view,'撤销到这条提问'),form=view.node('form','ds-model-form ds-undo');
    const area=view.node('div','ds-revert-scope'),option=view.node('label','notification-option'),check=view.node('input');
    area.setAttribute('aria-live','polite');
    check.type='checkbox';check.checked=false;option.append(check,view.translated('span','同时回退文件改动'));
    const warning=view.translated('p','原客户端将回退这条提问之后的文件改动。请先备份需要保留的内容。','ds-revert-warning');
    warning.hidden=true;check.onchange=()=>{warning.hidden=!check.checked;};
    const footer=view.node('div','ds-model-actions'),cancel=view.button('取消',()=>dialog.close()),confirm=view.button('确认撤销',()=>{});
    let revision;
    const current=()=>scope===view.writeScope()&&view.canChangeHistory()&&view.state?.capabilities?.revert===true;
    confirm.type='submit';confirm.className='primary';footer.append(cancel,confirm);
    form.append(view.node('blockquote','ds-undo-target',summary(message)),view.translated('p','保留这条提问，撤销之后的回复和对话。'),area,option,warning,footer);
    dialog.append(form);
    async function preview(){
      area.replaceChildren(view.translated('p','正在核对撤销范围…','muted'));
      confirm.disabled=check.disabled=true;
      try{
        const value=await view.request(view.path('revert-preview',sid,view.provider,{stepIndex,messageId}));
        if(!dialog.open||!current())return dialog.close();
        if(value?.messageId!==messageId||value.stepIndex!==stepIndex||!/^[0-9a-f]{64}$/.test(value.revision||'')||!Array.isArray(value.files))
          throw Error('对话已变化，请重新查看撤销范围。');
        showScope(view,area,value);
        revision=value.revision;confirm.disabled=false;
        option.hidden=check.disabled=value.complete===true&&value.fileCount===0;
      }catch(error){
        if(!dialog.open||!current())return dialog.close();
        area.replaceChildren(view.node('p','error',t(error.message||'无法核对撤销范围')),view.button('重试',preview));
      }
    }
    form.onsubmit=async event=>{
      event.preventDefault();
      if(!dialog.open||confirm.disabled||caps.revertPreview===true&&!revision)return;
      confirm.disabled=true;
      const conversationOnly=!check.checked||check.disabled===true;
      dialog.close();
      if(!current())return;
      let draft=message.truncated?'':message.text;
      if(!view.input.value&&message.truncated&&message.detailCursor&&view.syncTimeline){
        try{draft=await view.syncMessageText(message);}catch{}
        if(!current())return;
      }
      const result=await view.mutate('revert',{stepIndex,messageId,conversationOnly,...(revision?{revision}:{})},sid);
      if(!result||scope!==view.writeScope())return;
      const affected=result.revertedUris?.length;
      view.notify(!result.verified?t('原客户端已接收撤销请求，请核对会话。')
        :!conversationOnly&&affected?count('已撤销对话并回退 {count} 个文件',affected):t('已撤销到所选提问'));
      if(result.verified!==false&&!view.input.value&&typeof draft==='string'&&draft.trim()){
        view.restoringDraft=true;view.input.value=draft;view.restoringDraft=false;
        view.draftTouched=true;view.saveDraft();view.resizeInput();view.updateComposer();
      }
    };
    dialog.showModal();
    if(caps.revertPreview===true)await preview();
  }
  function documents(view,id){
    const items=view.chatDocuments(),scope=view.writeScope();
    if(!items.length)return;
    const names={plan:'实施计划',tasks:'任务清单',walkthrough:'完成说明'};
    const label=doc=>t(names[doc.id]||doc.name);
    const dialog=panel(view,'会话文档'),tabs=view.node('div','ds-document-tabs');
    dialog.classList.add('ds-documents-dialog');
    const article=view.node('article','ds-document-body'),footer=view.node('div','ds-document-footer');
    article.tabIndex=0;article.setAttribute('aria-live','polite');
    const current=()=>scope===view.writeScope()&&dialog.open;
    let active,sequence=0;
    const draft=new Map(),buttons=new Map();
    function feedback(doc){
      if(!view.canMutate()||view.state.capabilities.send!==true)return;
      const input=view.node('textarea'),add=view.button('加入草稿',()=>{
        if(!current()||active!==doc||!view.canMutate()||!input.value.trim())return;
        if(!view.chatDocuments().some(row=>row.id===doc.id&&row.version===doc.version)){
          view.notify(t('会话文档已更新或不可用，请刷新后重试。'));return;
        }
        const title=t('关于《{name}》的反馈').replace('{name}',label(doc));
        view.input.value+=(view.input.value?'\n\n':'')+title+'\n'+input.value.trim();
        view.input.dispatchEvent(new Event('input',{bubbles:true}));
        view.draftTouched=true;view.saveDraft();view.resizeInput();view.updateComposer();
        dialog.close();view.input.focus();view.notify(t('已加入草稿，尚未发送'));
      });
      input.value=draft.get(doc.id)||'';input.rows=2;
      input.placeholder=t(doc.needsFeedback?'待审阅，写下修改建议…':'写下对文档的反馈…');
      view.label(input,'文档反馈');add.className='primary';add.disabled=!input.value.trim();
      input.oninput=()=>{draft.set(doc.id,input.value);add.disabled=!input.value.trim();};
      footer.append(input,add);
    }
    async function open(doc){
      if(!current())return;
      const ticket=++sequence;
      active=doc;footer.replaceChildren();
      for(const [item,button] of buttons)button.setAttribute('aria-pressed',String(item===doc));
      article.replaceChildren(view.translated('p','正在读取…','muted'));
      article.scrollTop=0;
      try{
        const response=await view.request(view.path('artifact',view.sid,view.provider,{id:doc.id,version:doc.version}));
        if(!current()||ticket!==sequence)return;
        if(response?.id!==doc.id||response.version!==doc.version||typeof response.text!=='string'
            ||!view.chatDocuments().some(row=>row.id===doc.id&&row.version===doc.version))
          throw Error('会话文档已更新或不可用，请刷新后重试。');
        article.replaceChildren();
        renderMarkdown(article,response.text,[],()=>'',{documents:items,onDocument:open});
        feedback(doc);
      }catch(error){
        if(current()&&ticket===sequence)article.replaceChildren(view.node('p','error',t(error.message)),view.button('重试',()=>open(doc)));
      }
    }
    for(const doc of items){
      const button=view.button('',()=>open(doc));
      button.append(view.node('span','',label(doc)));
      buttons.set(doc,button);tabs.append(button);
    }
    dialog.append(tabs,article,footer);dialog.showModal();
    return open(items.find(row=>row.id===id)||items[0]);
  }
  return {commands,revert,documents};
})();
