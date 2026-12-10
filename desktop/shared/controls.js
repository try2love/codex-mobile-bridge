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
