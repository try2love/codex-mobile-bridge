'use strict';
const qrEntries=new Map();
let networkPairing=null;
let qrPolling=false,qrTick=null,qrPoll=null;
function pairingLabel(tag,text,cls=''){
  const node=document.createElement(tag);node.textContent=text;if(cls)node.className=cls;return node;
}
function appendPairing(card,url,running,{transfer=false,dialog=false}={}){
  const key=dialog?'dialog:'+url:transfer?'transfer:'+url:url;
  let entry=qrEntries.get(key);
  if(!entry){
    const node=document.createElement('details');node.className='qr-entry';
    const summary=pairingLabel('summary',''),body=document.createElement('div'),image=document.createElement('img');
    image.width=image.height=320;image.hidden=true;
    const status=pairingLabel('p','','qr-status'),error=pairingLabel('p','','error'),hint=pairingLabel('p','','hint'),privacy=pairingLabel('p','','hint'),refresh=pairingLabel('button','',dialog?'gateway-button primary':'primary');
    status.setAttribute('role','status');error.setAttribute('role','alert');refresh.type='button';
    body.className='qr-body';body.append(image,status,error,hint,privacy,refresh);node.append(summary,body);
    entry={url,transfer,node,summary,image,status,error,hint,privacy,refresh,grant:null,generation:0,busy:false,running};qrEntries.set(key,entry);
    summary.onclick=event=>{if(!entry.running)event.preventDefault();};
    if(!dialog)node.ontoggle=()=>{if(node.open&&entry.running)refreshPairing(entry);else clearPairing(entry);};
    refresh.onclick=()=>refreshPairing(entry);
  }
  entry.running=running;
  if(!running&&entry.node.open)entry.node.open=false;
  entry.summary.setAttribute('aria-disabled',String(!running));card.append(entry.node);renderPairingEntry(entry);
  return entry;
}
function openNetworkPairing(url){
  const dialog=$('network-pairing');
  if(dialog.open)return;
  closeNetworkPairing();
  $('network-pairing-address').textContent=url.replace(/\/$/,'');
  networkPairing=appendPairing($('network-pairing-content'),url,true,{dialog:true});
  dialog.querySelector('.actions').prepend(networkPairing.refresh);
  dialog.onclose=()=>{if(!dialog.open)closeNetworkPairing();};
  dialog.showModal();
  networkPairing.node.open=true;
  return refreshPairing(networkPairing);
}
function closeNetworkPairing(){
  if(!networkPairing)return;
  const entry=networkPairing;
  networkPairing=null;
  entry.node.open=false;
  clearPairing(entry);
  entry.refresh.remove();
  const dialog=$('network-pairing');
  if(dialog.open)dialog.close();
  $('network-pairing-content').replaceChildren();
}

function renderPairingEntry(entry){
  const {grant}=entry;
  const remaining=grant?Math.max(0,Math.ceil(grant.expires-Date.now()/1000)):0;
  const state=grant?.state==='active'&&!remaining?'expired':grant?.state;
  const active=entry.node.open&&state==='active';
  entry.summary.textContent=t(entry.transfer?'扫码选择会话':'扫码登录')+(entry.transfer?' · '+new URL(entry.url).host:'')+(entry.running?'':t(' · 网关未启动'));
  entry.image.alt=t(entry.transfer?'扫码选择会话':'扫码登录');entry.image.hidden=!active;
  if(active&&entry.image.src!==grant.image)entry.image.src=grant.image;
  if(!active)entry.image.removeAttribute('src');
  entry.status.textContent=entry.busy?t('正在检查连接并生成二维码…'):state==='used'?t('手机已登录，此二维码已失效。'):state==='expired'?t('二维码已过期，请刷新。'):active?t('剩余有效时间：')+Math.floor(remaining/60)+':'+String(remaining%60).padStart(2,'0'):'';
  entry.error.textContent=t(entry.errorMessage||'');entry.error.hidden=!entry.errorMessage;
  entry.hint.textContent=t(entry.transfer?'使用新版手机 App 扫码，选择要保存到手机的会话，核对下载量后开始传输。':'使用手机 App 的“扫码连接电脑”扫描后即可登录，无需输入网关密码。也可以使用手机相机在浏览器中打开。手机需要能访问此地址。');
  entry.privacy.textContent=t('二维码 5 分钟内有效，仅可使用一次。持有码即可登录，请勿分享截图；收起或刷新会撤销旧码。手机 App 绑定后可持续使用，直到退出登录或在“登录设备”中撤销；浏览器遵循登录有效期设置。');
  entry.refresh.textContent=t('刷新二维码');entry.refresh.disabled=entry.busy||!entry.running;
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
