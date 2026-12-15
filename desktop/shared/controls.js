'use strict';
function gatewayButton(label,onclick){
  const button=document.createElement('button');
  button.type='button';
  button.className='gateway-button';
  button.textContent=t(label);
  button.onclick=onclick;
  return button;
}
function actionGroup(parent){
  const group=document.createElement('div');
  group.className='actions';
  parent.append(group);
  return group;
}

const DesktopUI=(()=>{
  function node(tag,cls='',key){
    const element=document.createElement(tag);
    element.className=cls;
    if(key!==undefined)element.textContent=BridgeI18n.t(key);
    return element;
  }
  function button(key,variant,type='button'){
    return Object.assign(node('button','btn squircle '+variant,key),{type});
  }
  function field(id,label,attrs={},input=document.createElement('input')){
    const block=node('div','ui-field-block'),caption=node('label','ui-field-label',label);
    Object.assign(input,{id,className:'ui-textfield squircle'},attrs);
    caption.htmlFor=id;
    block.append(caption,input);
    return {block,caption,input};
  }
  function formActions(form,ok,secondary,danger=false){
    const error=node('p','error'),actions=node('div','dialog-actions');
    error.setAttribute('role','alert');
    const cancel=secondary && button(secondary,'is-surface');
    if(cancel){
      cancel.autofocus=danger;
      actions.append(cancel);
    }
    const save=button(ok,danger?'is-danger':'is-primary','submit');
    actions.append(save);
    form.append(error,actions);
    return {error,cancel,save};
  }
  return {node,button,field,formActions};
})();
