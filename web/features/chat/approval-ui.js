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
  function question(value){
    const field=node('fieldset','approval-question');field.dataset.question=value.id;
    field.append(node('legend','',value.question||value.header||value.id));
    const custom=node('textarea','approval-reply');custom.rows=2;custom.placeholder=BridgeI18n.t('回复…');custom.setAttribute('aria-label',BridgeI18n.t('输入你的回复'));
    if(value.options?.length){
      const select=node('select','approval-select');select.setAttribute('aria-label',value.question||value.header||value.id);
      select.append(new Option(BridgeI18n.t('请选择…'),''));
      for(const option of value.options)select.append(new Option(option.label+(option.description?' — '+option.description:''),option.label));
      select.append(new Option(BridgeI18n.t('自行填写'),'__custom__'));
      const region=node('div','approval-reply-region'),inner=node('div');inner.append(custom);region.append(inner);region.inert=true;
      select.onchange=()=>{const open=select.value==='__custom__';region.classList.toggle('is-open',open);region.inert=!open;};
      const choice=node('div','approval-choice');choice.append(select);
      field.append(choice,region);field.answer=()=>select.value==='__custom__'?custom.value:select.value;
    }else{custom.required=true;field.append(custom);field.answer=()=>custom.value;}
    return field;
  }
  return {heading,question};
})();
