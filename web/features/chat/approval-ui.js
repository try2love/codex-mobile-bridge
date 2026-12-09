'use strict';

// Presentation only. Request IDs, decision scopes, submission and replay guards
// stay with the owning chat controller.
const ChatApprovalUI=(()=>{
  const node=(tag,cls,text)=>{const n=document.createElement(tag);if(cls)n.className=cls;if(text!==undefined)n.textContent=text;return n;};
  function heading(card,label,question=false){
    const head=node('h3','approval-heading'),icon=document.createElementNS('http://www.w3.org/2000/svg','svg');
    icon.setAttribute('viewBox','0 0 24 24');icon.setAttribute('aria-hidden','true');
    const path=document.createElementNS(icon.namespaceURI,'path');
    path.setAttribute('d',question?'M9 9a3 3 0 0 1 6 0c0 2-3 2-3 4m0 3h.01M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18':'M12 3 4 6v6c0 5 8 9 8 9s8-4 8-9V6zM8 12l3 3 5-6');
    icon.append(path);head.append(icon,node('span','',BridgeI18n.t(label)));card.append(head);return head;
  }
  function question(value,{exclusiveWriteIn=true}={}){
    const field=node('fieldset','approval-question');field.dataset.question=value.id;
    field.append(node('legend','',value.question||value.header||value.id));
    const custom=node('textarea','approval-reply');custom.rows=2;custom.placeholder=BridgeI18n.t('回复…');custom.setAttribute('aria-label',BridgeI18n.t('输入你的回复'));
    const options=value.options||[],multiple=value.multiSelect===true,allowCustom=value.allowCustom!==false;
    let select,skip,region,toggle;const checks=[];
    const setReply=open=>{if(region){region.classList.toggle('is-open',open);region.inert=!open;}if(toggle)toggle.setAttribute('aria-expanded',String(open));};
    const clearSkip=()=>{if(skip)skip.checked=false;};
    if(options.length){
      if(multiple){
        const choices=node('div','approval-options');
        for(const option of options){
          const line=node('label','approval-option'),check=node('input');check.type='checkbox';check.value=option.label;check.onchange=clearSkip;
          line.append(check,node('span','',option.label+(option.description?' — '+option.description:'')));choices.append(line);checks.push(check);
        }
        field.append(choices);
      }else{
        select=node('select','approval-select');select.setAttribute('aria-label',value.question||value.header||value.id);
        select.append(new Option(BridgeI18n.t('请选择…'),''));
        for(const option of options)select.append(new Option(option.label+(option.description?' — '+option.description:''),option.label));
        if(allowCustom&&exclusiveWriteIn)select.append(new Option(BridgeI18n.t('自行填写'),'__custom__'));
        select.onchange=()=>{clearSkip();if(exclusiveWriteIn){setReply(select.value==='__custom__');if(select.value!=='__custom__')custom.value='';}};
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
    custom.oninput=()=>{if(custom.value.trim()){clearSkip();if(select&&exclusiveWriteIn){select.value='__custom__';setReply(true);}}};
    if(value.canSkip){
      const line=node('label','approval-option approval-skip');skip=node('input');skip.type='checkbox';
      skip.onchange=()=>{if(skip.checked){if(select)select.value='';for(const check of checks)check.checked=false;custom.value='';setReply(false);}};
      line.append(skip,node('span','',BridgeI18n.t('跳过此题')));field.append(line);
    }
    field.answer=()=>select?(select.value==='__custom__'?custom.value:select.value):custom.value;
    field.read=()=>{
      if(skip?.checked)return {answers:[],skipped:true};
      const answers=select&&select.value&&select.value!=='__custom__'?[select.value]:checks.filter(check=>check.checked).map(check=>check.value);
      if(allowCustom&&custom.value.trim()&&(!select||!exclusiveWriteIn||select.value==='__custom__'))answers.push(custom.value.trim());
      return {answers};
    };
    field.snapshot=()=>({choice:select?.value,checked:checks.filter(check=>check.checked).map(check=>check.value),custom:custom.value,skipped:!!skip?.checked,replyOpen:region?!region.inert:false});
    field.restore=saved=>{
      if(!saved)return;
      if(select)select.value=[...select.options].some(option=>option.value===saved.choice)?saved.choice:'';
      for(const check of checks)check.checked=saved.checked?.includes(check.value)||false;
      if(allowCustom)custom.value=saved.custom||'';
      if(skip)skip.checked=!!saved.skipped;
      setReply(select&&exclusiveWriteIn?select.value==='__custom__':!!saved.replyOpen);
    };
    return field;
  }

  return {heading,question};
})();
