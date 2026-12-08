'use strict';

// Presentation only. Request IDs, decision scopes, submission and replay guards
// stay with the owning chat controller.
const ChatApprovalUI=(()=>{
  let serial=0;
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
    const options=node('div','approval-options'),name='approval-choice-'+(++serial),inputs=[];
    const custom=node('textarea','approval-reply');custom.rows=2;custom.placeholder=BridgeI18n.t('回复…');custom.setAttribute('aria-label',BridgeI18n.t('输入你的回复'));
    for(const [index,option] of (value.options||[]).entries()){
      const label=node('label','approval-option'),input=node('input');input.type='radio';input.name=name;input.value=option.label;input.checked=index===0;
      const text=node('span','approval-option-text');text.append(node('span','',option.label));if(option.description)text.append(node('small','',option.description));
      input.onchange=()=>{custom.value='';};inputs.push(input);label.append(input,text);options.append(label);
    }
    custom.oninput=()=>{if(custom.value.length)for(const input of inputs)input.checked=false;};
    if(!inputs.length)custom.required=true;
    field.append(options,custom);field.answer=()=>custom.value.trim()?custom.value:inputs.find(input=>input.checked)?.value||'';
    return field;
  }
  return {heading,question};
})();
