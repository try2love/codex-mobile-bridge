'use strict';
let savedConnections,lanDraft=[];
function renderLan(){
  const rows=[...(snapshot?.networkInterfaces||[])];
  for(const id of lanDraft)if(!rows.some(row=>row.id===id))rows.push({id,name:t('当前不可用'),addresses:[]});
  $('lan-addresses').replaceChildren();
  const choosing=$('lan-scope').value==='selected';
  $('lan-addresses').hidden=!choosing;
  for(const row of rows){
    const label=document.createElement('label'),box=document.createElement('input'),text=document.createElement('span');
    label.className='check lan-address';box.type='checkbox';box.dataset.lanInterface=row.id;
    box.checked=!choosing||lanDraft.includes(row.id);
    box.disabled=!choosing;
    text.textContent=row.name+' · '+(row.addresses?.length?row.addresses.join(', '):t('当前不可用'));
    box.onchange=()=>{lanDraft=box.checked?[...lanDraft,row.id]:lanDraft.filter(id=>id!==row.id);updateDirty();};
    label.append(box,text);$('lan-addresses').append(label);
  }
  if(!rows.length){const note=document.createElement('p');note.className='hint';note.textContent=t('未发现可用的局域网网卡');$('lan-addresses').append(note);}
  $('lan-scope').disabled=false;
}
let networkApplying=false;
function renderNetworkAddresses(value){
  const {connections}=value.preferences;
  renderLocalAddresses(value);
  for(const node of $('connections').querySelectorAll('[data-fixed-entry]')){
    const row=connections.find(item=>item.id===node.dataset.fixedEntry);
    if(row)updateFixedEntry(node,row);
  }
  for(const node of $('connections').querySelectorAll('[data-quick-entry]')){
    updateQuickEntry(node,connections.some(row=>row.id===node.dataset.quickEntry&&row.enabled));
  }
}
function renderConnectionStatus(value){
  for(const node of document.querySelectorAll('[data-connection-status]'))node.refreshStatus(value);
}
function syncNetwork(value){
  if(!value||networkApplying)return;
  const p=value.preferences;
  if(value.cloudflared?.available||quickSetupDataDir!==value.dataDir)quickSetupDataDir=null;
  $('local-access').checked=p.localAccess!==false;
  $('lan').checked=p.lan;
  if(!$('port-dialog').open)input('port',p.port);
  if(!$('lan-dialog').open){
    input('lan-scope',p.lanInterfaces==null?'all':'selected');
    lanDraft=p.lanInterfaces==null?(value.networkInterfaces||[]).map(row=>row.id):[...p.lanInterfaces];
    renderLan();
  }
  if(!editedConnection){
    const signature=JSON.stringify(p.connections||[]);
    if(signature!==savedConnections)renderConnections(p.connections||[]);
    savedConnections=signature;
  }
  renderNetworkAddresses(value);
  $('port-value').textContent=String(p.port);
  renderConnectionStatus(value);
  const fixed=new Set(p.connections.filter(row=>row.enabled).map(row=>row.publicUrl));
  const origins=value.origins.filter(url=>!fixed.has(url)).join('\n');
  for(const [id,saved] of [['cloudflared',p.cloudflared],['origins',origins]]){
    const node=$(id);
    if(node.dataset.saved!==saved||node.value===node.dataset.saved){
      input(id,saved);node.dataset.saved=saved;
    }
  }
}
async function commitConnection(row,value,dialog){
  const previous=JSON.parse(savedConnections||'[]').find(item=>item.id===row.id)||null;
  if(!previous&&!value){dialog.close();return;}
  if(value&&['external','nas'].includes(value.accessMode))value={...value,publicUrl:normalizeExternalUrl(value.publicUrl||'')};
  if(row.accessMode==='quick'){
    quickSetupDataDir=value?.enabled&&snapshot?.cloudflared?.available===false?snapshot.dataDir:null;
  }
  const draft=connectionSecretDraft.get(row.id);
  const credential=value&&draft?.changed?{remember:draft.remember,secrets:{...draft.secrets}}:null;
  await applyNetwork({setting:'connection',id:row.id,previous,value,credential},dialog);
}
async function applyNetwork(edit,dialog){
  if(networkApplying||saving||busyActions.size||startPending||stopPending)return;
  networkApplying=true;renderGatewayActions();
  const page=document.querySelector('.network-page'),status=$('network-lock');
  page.inert=true;$('port-trigger').disabled=true;
  const submit=dialog?.querySelector(':scope > .actions .primary');
  const label=submit?.textContent;
  if(dialog){dialog.inert=true;if(submit)submit.textContent=t('正在应用网络设置…');}
  status.textContent=t('正在应用网络设置…');status.hidden=false;
  try{
    let result=unwrapValidation(await api.networkSettings({...edit,dataDir:snapshot.dataDir}));
    while(result.confirmation){
      if(!window.confirm(t('重启网关将中断以下任务。现在重启吗？')+'\n'+result.impact.map(t).join('、')))return;
      result=unwrapValidation(await api.networkSettings({...edit,dataDir:snapshot.dataDir,confirmation:result.confirmation}));
    }
    if(!result.applied)throw Error(t('未能确认设置是否生效，请刷新后检查。'));
    if(edit.setting==='connection'){connectionSecretDraft.delete(edit.id);connectionSetupState.delete(edit.id);editedConnection=null;}
    if(dialog)dialog.close();
    if(['origins','cloudflared'].includes(edit.setting))delete $(edit.setting).dataset.saved;
    snapshot=await api.snapshot();
  }catch(error){
    showError(error);
    try{snapshot=await api.snapshot();}catch{/* Keep the last verified snapshot until polling resumes. */}
  }finally{
    networkApplying=false;page.inert=false;$('port-trigger').disabled=false;if(dialog)dialog.inert=false;if(submit)submit.textContent=label;
    if(edit.setting==='connection'&&!editedConnection)savedConnections=undefined;
    status.hidden=true;render(snapshot);
  }
}

function bindNetworkSettings(){
  for(const [id,setting] of [['lan','lan'],['local-access','localAccess']])$(id).onchange=()=>applyNetwork({setting,value:$(id).checked});
  $('lan-scope').onchange=()=>{renderLan();updateDirty();};
  for(const trigger of document.querySelectorAll('[data-network-open]')){
    trigger.onclick=()=>$(trigger.dataset.networkOpen).showModal();
  }
  for(const close of document.querySelectorAll('[data-network-close]'))close.onclick=()=>close.closest('dialog').close();
  const readSetting={
    port:()=>Number($('port').value),
    cloudflared:()=>$('cloudflared').value.trim(),
    origins:()=>$('origins').value.split('\n').map(url=>url.trim()).filter(Boolean),
    lanInterfaces:()=>$('lan-scope').value==='all'?null:[...lanDraft],
  };
  for(const button of document.querySelectorAll('[data-network-save]')){
    button.onclick=()=>{
      const setting=button.dataset.networkSave;
      if(setting==='port'&&!$('port').reportValidity())return;
      const value=readSetting[setting]();
      if(setting==='lanInterfaces'&&value&&!value.length){feedback(t('请至少选择一张网卡'),true);return;}
      void applyNetwork({setting,value},button.closest('dialog'));
    };
  }
  $('port').onkeydown=event=>{
    if(event.key==='Enter'){event.preventDefault();$('port-dialog').querySelector('[data-network-save]').click();}
  };
  for(const id of ['lan-dialog','port-dialog'])$(id).onclose=()=>syncNetwork(snapshot);

  for(const button of $('network-methods').querySelectorAll('[data-method]')){
    button.onclick=()=>{$('connection-picker').close();addConnection(button.dataset.method);};
  }
  $('port').addEventListener('input',()=>{for(const target of document.querySelectorAll('[data-loopback-target]'))target.textContent='http://127.0.0.1:'+($('port').value||8787);});
}
