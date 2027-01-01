'use strict';
const qrEntries=new Map();
let networkPairing=null;
let qrPolling=false,qrTick=null,qrPoll=null,pairingCopyTimer;
function pairingLabel(tag,text,cls=''){
  const node=document.createElement(tag);node.textContent=text;if(cls)node.className=cls;return node;
}
function appendPairing(card,url,running,{dialog=false,transfer=!dialog}={}){
  const key=(dialog?(transfer?'transfer-dialog:':'dialog:'):'transfer:')+url;
  let entry=qrEntries.get(key);
  if(!entry){
    const node=document.createElement(dialog?'div':'details'),image=document.createElement('img');
    node.className=dialog?'qr-frame squircle':'qr-entry';
    image.width=image.height=320;image.hidden=true;
    const status=pairingLabel('p','',dialog?'qr-message':'qr-status');
    const error=pairingLabel('p','',dialog?'qr-message':'error');
    const refresh=pairingLabel('button','',dialog?'btn is-secondary squircle':'primary');
    status.setAttribute('role','status');error.setAttribute('role','alert');refresh.type='button';
    entry={url,dialog,transfer,node,image,status,error,refresh,grant:null,generation:0,busy:false,running};
    if(dialog){
      entry.countdown=pairingLabel('p','','qr-meta tabular');
      node.append(image,status,error);
    }else{
      const summary=pairingLabel('summary',''),body=pairingLabel('div','','qr-body');
      const hint=pairingLabel('p','','hint'),privacy=pairingLabel('p','','hint');
      Object.assign(entry,{summary,hint,privacy});
      body.append(image,status,error,hint,privacy,refresh);node.append(summary,body);
      summary.onclick=event=>{if(!entry.running)event.preventDefault();};
      node.ontoggle=()=>{if(node.open&&entry.running)refreshPairing(entry);else clearPairing(entry);};
    }
    refresh.onclick=()=>refreshPairing(entry);
    qrEntries.set(key,entry);
  }
  entry.running=running;
  if(!running&&entry.node.open)entry.node.open=false;
  if(dialog)card.prepend(entry.node,entry.countdown);
  else{
    entry.summary.setAttribute('aria-disabled',String(!running));
    card.append(entry.node);
  }
  renderPairingEntry(entry);
  return entry;
}
function renderTransferEntries(value){
  const container=$('local-transfer-entries');
  if(!container)return;
  if(api.capabilities?.historyTransfer===false){container.textContent=t('此桌面版本尚未提供会话传输。');return;}
  const {runtime}=value;
  const urls=value.urls.filter(url=>!isLoopbackAddress(url));
  const signature=JSON.stringify([value.dataDir,runtime.instanceId,runtime.running,urls,BridgeI18n.language()]);
  if(container.dataset.addresses===signature&&urls.every(url=>qrEntries.has('transfer:'+url)))return;
  container.dataset.addresses=signature;
  container.replaceChildren();
  for(const url of urls)appendPairing(container,url,runtime.running);
  if(!urls.length)container.textContent=t('开启局域网或外网访问后，可扫码传输。');
}
function bindNetworkPairing(){
  $('pairing-download').onclick=()=>api.open('releases').catch(showError);
  $('pairing-copy').onclick=async()=>{
    const entry=networkPairing;
    if(!entry)return;
    try{
      await api.copy(entry.url);
      if(networkPairing!==entry)return;
      const button=$('pairing-copy');
      button.textContent='✓ '+t('已复制');
      clearTimeout(pairingCopyTimer);
      pairingCopyTimer=setTimeout(()=>button.textContent=t('复制地址'),1500);
    }catch(error){showError(error);}
  };
}
function openNetworkPairing(url,{transfer=false}={}){
  const dialog=$('network-pairing');
  if(dialog.open||!snapshot?.runtime.running||!snapshot.urls.includes(url))return;
  if(transfer&&(!snapshot.preferences.lan||!isLanAddress(url,snapshot)))return;
  closeNetworkPairing();
  $('network-pairing-address').textContent=url;
  const entry=appendPairing($('network-pairing-content'),url,true,{dialog:true,transfer});
  entry.overview=activeTab==='overview';
  entry.label=transfer?'局域网直传':connectionEntrances([url],snapshot.preferences.connections)[0].label;
  networkPairing=entry;
  $('pairing-download').before(entry.refresh);
  dialog.onclose=()=>{if(!dialog.open&&networkPairing===entry)closeNetworkPairing();};
  dialog.showModal();
  entry.node.open=true;
  return refreshPairing(entry);
}
function closeNetworkPairing(){
  if(!networkPairing)return;
  const entry=networkPairing;
  networkPairing=null;
  entry.node.open=false;
  clearPairing(entry);
  entry.refresh.remove();
  entry.node.remove();
  entry.countdown.remove();
  clearTimeout(pairingCopyTimer);
  $('pairing-copy').textContent=t('复制地址');
  const dialog=$('network-pairing');
  if(dialog.open)dialog.close();
}

function pairingSessionHint(hours){
  if(!Number.isInteger(hours)||hours<0)return '';
  return hours===0?t('手机 App 登录后长期有效。'):t('手机 App 登录后 {duration}内有效。').replace('{duration}',BridgeI18n.loginDuration(hours));
}
function renderPairingEntry(entry){
  const {grant}=entry;
  const remaining=grant?Math.max(0,Math.ceil(grant.expires-Date.now()/1000)):0;
  const state=grant?.state==='active'&&!remaining?'expired':grant?.state;
  const active=entry.node.open&&state==='active';
  entry.image.alt=t(entry.transfer?'扫码选择会话':'扫码登录');entry.image.hidden=!active;
  if(active&&entry.image.src!==grant.image)entry.image.src=grant.image;
  if(!active)entry.image.removeAttribute('src');
  const message=entry.busy?'正在检查连接并生成二维码…':state==='used'?'手机已登录，此二维码已失效。':state==='expired'?'二维码已过期，请刷新。':'';
  const time=Math.floor(remaining/60)+':'+String(remaining%60).padStart(2,'0');
  const countdown=active?t('二维码剩余时间 {time}').replace('{time}',time):'';
  const session=active?pairingSessionHint(grant.mobileHours):'';
  const hint=t(entry.transfer?'使用新版手机 App 扫码，选择要保存到手机的会话，核对下载量后开始传输。':isLanAddress(entry.url,snapshot)?'使用 Bridge App 扫码，安全直连这台电脑。':'使用 Bridge App 或手机相机扫码登录。');
  entry.error.textContent=t(entry.errorMessage||'');entry.error.hidden=!entry.errorMessage;
  entry.refresh.textContent=t('刷新二维码');entry.refresh.disabled=entry.busy||!entry.running;
  if(entry.dialog){
    entry.status.textContent=t(message);
    entry.countdown.hidden=!active;
    entry.countdown.textContent=countdown;
    if(networkPairing===entry){
      $('network-pairing-title').textContent=t(entry.transfer?'本地数据传输':'扫码连接');
      $('network-pairing-kind').textContent=t(entry.label);
      $('network-pairing-note').textContent=[hint,session].filter(Boolean).join(' ');
      const refresh=!entry.overview||!!entry.errorMessage||state==='expired'||state==='used';
      entry.refresh.hidden=!refresh;
      $('pairing-download').hidden=refresh;
    }
    return;
  }
  entry.summary.textContent=t('扫码选择会话')+' '+new URL(entry.url).host+(entry.running?'':' ('+t('网关未启动')+')');
  entry.status.textContent=message?t(message):countdown;
  entry.hint.textContent=hint;
  const privacy=t('二维码 5 分钟内有效，仅可使用一次。持有码即可登录，请勿分享截图。收起或刷新会撤销旧码。');
  entry.privacy.textContent=[privacy,session].filter(Boolean).join(' ');
}
function renderPairing(){for(const entry of qrEntries.values())renderPairingEntry(entry);}
function refreshPairing(entry){
  for(const other of qrEntries.values())if(other!==entry&&other.url===entry.url&&other.node.open){clearPairing(other);other.node.open=false;}
  const generation=++entry.generation;
  const preceding=entry.grant;entry.busy=true;entry.grant=null;entry.errorMessage='';renderPairingEntry(entry);
  // Rapid collapse/reopen must not let an older probe revoke a newer code.
  const previous=Promise.all([...qrEntries.values()].filter(other=>other.url===entry.url&&other.task).map(other=>other.task));
  entry.task=(async()=>{
    await previous;
    if(generation!==entry.generation)return;
    try{
      if(preceding)await api.pairing({action:'revoke',id:preceding.id});
      const grant=await api.pairing({action:'create',url:entry.url,...(entry.transfer?{purpose:'history-transfer'}:{})});
      if(generation!==entry.generation){await api.pairing({action:'revoke',id:grant.id});return;}
      entry.grant=grant;
    }catch(error){if(generation===entry.generation)entry.errorMessage=error.message.replace(/^Error invoking remote method '[^']+': (?:Error: )?/,'');}
    finally{if(generation===entry.generation){entry.busy=false;renderPairingEntry(entry);syncPairingClocks();}}
  })();
  return entry.task;
}
function clearPairing(entry){
  const grant=entry.grant;entry.generation++;entry.grant=null;entry.busy=false;
  entry.image.removeAttribute('src');entry.image.hidden=true;
  if(grant)api.pairing({action:'revoke',id:grant.id}).catch(()=>{});
  syncPairingClocks();
}
function resetPairing(){closeNetworkPairing();for(const entry of qrEntries.values()){clearPairing(entry);entry.node.open=false;}qrEntries.clear();}
function prunePairing(urls){
  const available=new Set(urls);
  if(networkPairing&&!available.has(networkPairing.url))closeNetworkPairing();
  for(const [key,entry] of qrEntries)if(!available.has(entry.url)){qrEntries.delete(key);clearPairing(entry);entry.node.open=false;}
}
function openPairings(){
  return document.hidden?[]:[...qrEntries.values()].filter(e=>e.node.open&&e.grant?.state==='active');
}
function syncPairingClocks(){
  if(openPairings().some(e=>e.grant.expires>Date.now()/1000)){
    if(qrTick===null)qrTick=setInterval(tickPairing,1000);
    if(qrPoll===null)qrPoll=setInterval(pollPairing,3000);
  }else{
    if(qrTick!==null)clearInterval(qrTick);
    if(qrPoll!==null)clearInterval(qrPoll);
    qrTick=qrPoll=null;
  }
}
function tickPairing(){
  for(const entry of openPairings())renderPairingEntry(entry);
  syncPairingClocks();
}
function pollPairing(){
  const entries=openPairings().filter(e=>e.grant.expires>Date.now()/1000);
  if(qrPolling||!entries.length)return;
  const grants=entries.map(e=>e.grant);qrPolling=true;
  api.pairing({action:'status',ids:grants.map(g=>g.id)}).then(value=>{
    entries.forEach((entry,i)=>{if(entry.grant===grants[i])entry.grant.state=value.states[grants[i].id]||'expired';});
  }).catch(()=>entries.forEach((entry,i)=>{if(entry.grant===grants[i])entry.grant.state='expired';})).finally(()=>{
    qrPolling=false;
    for(const entry of entries)if(entry.node.open&&!document.hidden)renderPairingEntry(entry);
    syncPairingClocks();
  });
}
document.addEventListener('visibilitychange',()=>{
  if(!document.hidden){for(const entry of qrEntries.values())if(entry.node.open)renderPairingEntry(entry);}
  syncPairingClocks();
});
