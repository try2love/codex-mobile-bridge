'use strict';

// Controllers supply the authenticated chat scope and perform all writes.
const ChatApprovalUI=(()=>{
  // Ignore object insertion order only. Question order, choices, permissions,
  // and the type of the native request ID are all part of the decision.
  const identity=value=>JSON.stringify(value,(_,v)=>v&&typeof v==='object'&&!Array.isArray(v)
    ?Object.fromEntries(Object.keys(v).sort().map(k=>[k,v[k]])):v);
  class Receipts{
    constructor(){this.records=new Map();}
    clear(){this.records.clear();}
    reconcile(scope,identities){
      for(const [key,record] of this.records){
        if(record.scope===scope&&!identities.has(record.identity))this.records.delete(key);
      }
    }
    bind(card,scope,identity,check){
      card.receiptKey=JSON.stringify([scope,identity]);
      card.receiptScope=scope;card.requestIdentity=identity;
      card.setReplyState=status=>{
        replyState(card,status,async()=>{
          const token=this.records.get(card.receiptKey);
          if(!token||!await check()||token!==this.records.get(card.receiptKey))return false;
          this.records.delete(card.receiptKey);
          return true;
        });
        card.updateActions?.();
      };
      const status=this.records.get(card.receiptKey)?.status;
      if(status)card.setReplyState(status);
      else card.replyStatus=null;
    }
    begin(card){
      if(card.replyStatus||this.records.has(card.receiptKey))return null;
      const token={scope:card.receiptScope,identity:card.requestIdentity,key:card.receiptKey,status:'sending'};
      this.records.set(token.key,token);
      card.setReplyState('sending');
      return token;
    }
    finish(token,status,container){
      if(this.records.get(token.key)!==token)return null;
      if(status)token.status=status;
      else this.records.delete(token.key);
      const card=[...container.children].find(n=>n.receiptKey===token.key);
      card?.setReplyState(status);
      return card;
    }
  }
  const node=(tag,cls,text)=>{const n=document.createElement(tag);if(cls)n.className=cls;if(text!==undefined)n.textContent=text;return n;};
  function heading(card,label,question=false){
    const head=node('h3','approval-heading'),icon=window.BridgeProcessIcons.create(question?'question':'permission');
    head.append(icon,node('span','',BridgeI18n.t(label)));card.append(head);return head;
  }
  function questionActions({skip,cancel,send=true}={}){
    const actions=node('div','actions');
    if(cancel)actions.append(cancel);
    if(skip){
      const button=node('button','secondary',BridgeI18n.t('跳过'));
      button.type='button';button.dataset.action='skip-question';button.onclick=skip;actions.append(button);
    }
    if(send){
      const submit=node('button','primary',BridgeI18n.t('发送'));submit.type='submit';submit.dataset.action='send-answer';actions.append(submit);
    }
    return actions;
  }
  function question(value,{exclusiveWriteIn=true,stageSkip=false}={}){
    const field=node('fieldset','approval-question');field.dataset.question=value.id;
    field.append(node('legend','',value.question||value.header||value.id));
    const custom=node('textarea','approval-reply');custom.rows=2;custom.placeholder=BridgeI18n.t('回复…');custom.setAttribute('aria-label',BridgeI18n.t('输入你的回复'));
    const options=value.options||[],multiple=value.multiSelect===true,allowCustom=value.allowCustom!==false;
    let select,skip,region,toggle,skipped=false;const checks=[];
    const setReply=open=>{if(region){region.classList.toggle('is-open',open);region.inert=!open;}if(toggle)toggle.setAttribute('aria-expanded',String(open));};
    const setSkipped=value=>{
      if(!skip)return;
      skipped=value;field.classList.toggle('is-skipped',value);
      skip.setAttribute('aria-pressed',String(value));skip.textContent=BridgeI18n.t(value?'撤销跳过':'跳过');
    };
    if(options.length){
      if(multiple){
        const choices=node('div','approval-options');
        for(const option of options){
          const line=node('label','approval-option'),check=node('input');check.type='checkbox';check.value=option.label;
          line.append(check,node('span','',option.label+(option.description?' — '+option.description:'')));choices.append(line);checks.push(check);
        }
        field.append(choices);
      }else{
        select=node('select','approval-select');select.setAttribute('aria-label',value.question||value.header||value.id);
        select.append(new Option(BridgeI18n.t('请选择…'),''));
        for(const option of options)select.append(new Option(option.label+(option.description?' — '+option.description:''),option.label));
        if(allowCustom&&exclusiveWriteIn)select.append(new Option(BridgeI18n.t('自行填写'),'__custom__'));
        select.onchange=()=>{if(exclusiveWriteIn){setReply(select.value==='__custom__');if(select.value!=='__custom__')custom.value='';}};
        const choice=node('div','approval-choice');choice.append(select);field.append(choice);
      }
      if(allowCustom){
        region=node('div','approval-reply-region');const inner=node('div');inner.append(custom);region.append(inner);region.inert=true;
        if(multiple||!exclusiveWriteIn){
          toggle=node('button','plain approval-add-reply',BridgeI18n.t('补充回答'));toggle.type='button';toggle.setAttribute('aria-expanded','false');toggle.onclick=()=>setReply(region.inert);field.append(toggle);
        }
        field.append(region);
      }
    }else if(allowCustom){custom.required=!value.canSkip;field.append(custom);}
    custom.oninput=()=>{if(custom.value.trim()&&select&&exclusiveWriteIn){select.value='__custom__';setReply(true);}};
    if(stageSkip&&value.canSkip===true){
      // Some native forms require one complete response. Keep edits for Undo until Send.
      const actions=questionActions({skip:()=>setSkipped(!skipped),send:false});
      skip=actions.firstElementChild;field.append(actions);setSkipped(false);
    }
    field.answer=()=>select?(select.value==='__custom__'?custom.value:select.value):custom.value;
    field.read=()=>{
      if(skipped)return {answers:[],skipped:true};
      const answers=select&&select.value&&select.value!=='__custom__'?[select.value]:checks.filter(check=>check.checked).map(check=>check.value);
      if(allowCustom&&custom.value.trim()&&(!select||!exclusiveWriteIn||select.value==='__custom__'))answers.push(custom.value.trim());
      return {answers};
    };
    field.snapshot=()=>({choice:select?.value,checked:checks.filter(check=>check.checked).map(check=>check.value),custom:custom.value,skipped,replyOpen:region?!region.inert:false});
    field.restore=saved=>{
      if(!saved)return;
      if(select)select.value=[...select.options].some(option=>option.value===saved.choice)?saved.choice:'';
      for(const check of checks)check.checked=saved.checked?.includes(check.value)||false;
      if(allowCustom)custom.value=saved.custom||'';
      setSkipped(!!saved.skipped);
      setReply(select&&exclusiveWriteIn?select.value==='__custom__':!!saved.replyOpen);
    };
    return field;
  }

  function replyState(card,status,check){
    card.replyNotice?.remove();card.replyNotice=null;card.replyStatus=status;
    for(const control of card.querySelectorAll('button,input,select,textarea')){
      control.disabled=!!status;
      if(control.dataset.action==='send-answer'){
        control.textContent=BridgeI18n.t(({sending:'正在发送…',accepted:'已发送',received:'已发送',queued:'已排队'})[status]||'发送');
        control.setAttribute('aria-busy',String(status==='sending'));
      }
    }
    if(!status)return;
    const message=status==='sending'?'正在发送…':status==='received'?'桌面已收到回复':
      status==='accepted'?'已发送，等待桌面确认…':status==='queued'?'已加入待发送队列':
      status==='ignored'?'这条未确认记录已忽略，请刷新后重新编辑消息。':'发送结果尚未确认，请查看会话后再操作。';
    const notice=node('p','muted',BridgeI18n.t(message));
    notice.setAttribute('role','status');card.replyNotice=notice;card.append(notice);
    if(['accepted','received','sending','queued'].includes(status))return;
    const button=node('button','plain',BridgeI18n.t('核对结果'));
    const error=node('span','error');
    button.type='button';button.dataset.action='check-reply';notice.append(button,error);
    button.onclick=async()=>{
      if(button.disabled||notice!==card.replyNotice)return;
      button.disabled=true;button.textContent=BridgeI18n.t('正在核对结果');error.textContent='';
      try{
        // A check only reads current requests. An unchanged card can be
        // edited again, but only a new user action may submit the form.
        if(await check().catch(()=>false)&&notice===card.replyNotice)card.setReplyState(null);
      }finally{
        if(notice===card.replyNotice)error.textContent=BridgeI18n.t('查询失败，请稍后重试');
        button.disabled=false;button.textContent=BridgeI18n.t('核对结果');
      }
    };
  }
  function uncertain(error){
    return ['TypeError','AbortError','SyntaxError'].includes(error?.name)||error?.code==='device_proof_changed'||
      error?.status===408||error?.status>=500;
  }
  return {heading,question,questionActions,replyState,uncertain,identity,Receipts};
})();
