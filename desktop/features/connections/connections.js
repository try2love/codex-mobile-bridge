'use strict';
const connectionSetupState=new Map();
let quickSetupDataDir=null;
function connectionEdited(row){
  return connectionSecretDraft.get(row.id)?.changed||JSON.stringify(row)!==JSON.stringify(snapshot?.preferences.connections.find(c=>c.id===row.id));
}
function connectionLabel(mode){return t({quick:'临时 HTTPS · Cloudflare',cloudflare:'Cloudflare 固定隧道',server:'自有服务器 + SSH',external:'已有穿透 / 反向代理',nas:'已有穿透 / 反向代理',tailscale:'Tailscale'}[mode]);}
function normalizeExternalUrl(value){
  const trimmed=value.trim();
  if (/^\[[0-9a-f:.]*:[0-9a-f:.]*\](?::\d+)?$/i.test(trimmed)) return 'https://'+trimmed;
  if (trimmed.startsWith('[')) return trimmed;
  if (/^[0-9a-f:.]+$/i.test(trimmed) && (trimmed.match(/:/g)||[]).length>=2) return 'https://['+trimmed+']';
  return /^[^\s/:?#@]+(?::\d+)?$/.test(trimmed)?'https://'+trimmed:trimmed;
}
function connectionCheckIdentity(row){return JSON.stringify([snapshot?.dataDir,snapshot?.runtime.instanceId,snapshot?.runtime.running,row]);}
function isLoopbackAddress(url){
  return ['127.0.0.1','localhost','[::1]'].includes(new URL(url).hostname);
}
function isLanAddress(url,value){
  return !isLoopbackAddress(url)&&(value?.lanUrls?.includes(url)||url.startsWith('http://'));
}
function connectionEntrances(urls,connections=[],value=typeof snapshot==='undefined'?null:snapshot){
  const tailscale=new Set(connections.filter(row=>row.enabled&&row.accessMode==='tailscale').map(row=>row.publicUrl.replace(/\/$/,'')));
  const entries={remote:[],lan:[],local:[]};
  for(const url of urls){
    const kind=isLoopbackAddress(url)?'local':isLanAddress(url,value)?'lan':'remote';
    const label=kind==='remote'?(tailscale.has(url.replace(/\/$/,''))?'Tailscale':'远程 HTTPS'):kind==='lan'?'局域网':'本机网页';
    entries[kind].push({url,kind,label});
  }
  return [...entries.remote,...entries.lan,...entries.local];
}
function bindPairingAction(button,url){
  button.setAttribute('aria-haspopup','dialog');
  button.setAttribute('aria-controls','network-pairing');
  button.onclick=()=>openNetworkPairing(url);
}
function addressAction(icon,label,callback){
  const button=document.createElement('button');button.type='button';button.className='network-address-action';
  button.title=label;button.setAttribute('aria-label',label);button.onclick=callback;
  const symbol=document.createElement('span');symbol.className='network-icon network-'+icon+'-icon';
  symbol.setAttribute('aria-hidden','true');button.append(symbol);
  return button;
}
function renderAddresses(node,urls,{status='',statusAction,interactive=false}={}){
  const signature=JSON.stringify([urls,status,statusAction?.label,interactive,BridgeI18n.language()]);
  if(node.dataset.addresses===signature)return;
  node.dataset.addresses=signature;
  node.hidden=!urls.length&&!status;
  if(!urls.length){
    node.textContent=status;
    if(statusAction){
      const button=document.createElement('button');button.type='button';button.className='network-status-action';
      button.textContent=statusAction.label;button.onclick=statusAction.open;node.append(button);
    }
    return;
  }
  node.replaceChildren(...urls.map(url=>{
    const line=document.createElement('div');line.className='network-address-line';
    const address=document.createElement(interactive?'a':'span');
    address.textContent=url.replace(/\/$/,'');
    line.append(address);
    if(!interactive)return line;
    address.href=url;address.className='connection-address';
    address.onclick=event=>{event.preventDefault();return api.open(url).catch(showError);};
    const actions=document.createElement('span');actions.className='network-address-actions';
    actions.append(addressAction('copy',t('复制地址'),()=>api.copy(url).then(()=>feedback(t('已复制'))).catch(showError)));
    if(!isLoopbackAddress(url)){
      const qr=addressAction('qr',t('手机配对二维码'));
      bindPairingAction(qr,url);
      actions.append(qr);
    }
    line.append(actions);
    return line;
  }));
}
function renderLocalAddresses(value){
  const {preferences,runtime}=value;
  const urls=runtime.running?value.urls.filter(url=>isLoopbackAddress(url)||isLanAddress(url,value)):[];
  const localUrl=urls.find(isLoopbackAddress);
  const lanUrls=urls.filter(url=>!isLoopbackAddress(url));
  const status=t(runtime.running?'暂无可用地址':'网关未启动');
  for(const [id,enabled,addresses] of [
    ['local-access-address',preferences.localAccess!==false,localUrl?[localUrl]:[]],
    ['lan-address',preferences.lan,lanUrls],
  ]){
    renderAddresses($(id),enabled?addresses:[],{status:enabled?status:'',interactive:true});
  }
}
function updateFixedEntry(node,row){
  const address=row.publicUrl||'';
  const published=snapshot?.urls.find(url=>url===address||url===address+'/');
  renderAddresses(node,address?[published||address]:[],{interactive:!!(row.enabled&&published&&snapshot.runtime.running)});
}
function updateQuickEntry(node,enabled){
  const running=snapshot?.runtime.running;
  const fixed=new Set(snapshot?.preferences.connections.filter(row=>row.enabled).map(row=>row.publicUrl));
  const address=enabled&&running&&snapshot?.quickTunnel?.state==='ready'
    ? snapshot.urls.find(url=>/^https:\/\/[a-z0-9-]+\.trycloudflare\.com\/?$/i.test(url)&&!fixed.has(url.replace(/\/$/,''))) : '';
  const missingComponent=!address&&snapshot?.cloudflared?.available===false
    && (enabled||quickSetupDataDir===snapshot.dataDir);
  const status=t(missingComponent?'未找到 Cloudflare 组件'
    : !enabled?'由 Cloudflare 提供，重新连接后网址可能变化。'
    : !running?'等待网关启动'
    : '正在获取网址…');
  const explanation=!missingComponent&&enabled&&running&&snapshot.quickTunnel?.state!=='ready'&&snapshot.quickTunnel?.message
    ? quickTunnelMessage() : status;
  const statusAction=missingComponent?{label:t('检查 Cloudflare'),open:openCloudflareSetup}:undefined;
  renderAddresses(node,address?[address]:[],{status:explanation,statusAction,interactive:!!address});
}
function renderConnections(connections=snapshot.preferences.connections){
  $('connections').replaceChildren();
  const rows=connections.some(row=>row.accessMode==='quick')?connections:[...connections,{accessMode:'quick',enabled:false}];
  for(const row of rows){
    const isQuick=row.accessMode==='quick';
    const head=document.createElement('div');head.className='gateway-setting-row network-row';
    $('connections').append(head);
    const heading=document.createElement(row.id?'h3':'label');
    heading.textContent=isQuick?t('临时公网网址'):row.name||connectionLabel(row.accessMode);
    const summary=document.createElement('div');summary.className='connection-summary';
    if(isQuick){summary.dataset.quickEntry=row.id||'off';if(row.id)summary.setAttribute('role','status');updateQuickEntry(summary,row.enabled);}
    else{summary.dataset.fixedEntry=row.id;updateFixedEntry(summary,row);}
    const title=document.createElement('div');title.className='connection-title';title.append(heading,summary);
    const enabled=document.createElement('input');enabled.type='checkbox';enabled.checked=row.enabled;
    enabled.className='gateway-switch network-toggle';enabled.setAttribute('role','switch');
    if(!row.id){
      head.classList.add('quick-default');heading.htmlFor=enabled.id='quick-default';
      enabled.disabled=busyActions.size>0;enabled.onchange=()=>addConnection('quick',false);
      head.append(title,enabled);continue;
    }
    head.classList.add('connection-card');if(isQuick)head.classList.add('quick-card');head.dataset.connectionId=row.id;
    const settings=document.createElement('button');settings.type='button';settings.className='network-gear';const icon=document.createElement('span');icon.className='network-icon network-settings-icon';icon.setAttribute('aria-hidden','true');settings.append(icon);settings.setAttribute('aria-label',heading.textContent+' · '+t('设置'));settings.setAttribute('aria-haspopup','dialog');
    settings.onclick=()=>openConnectionEditor(row);
    enabled.dataset.connectionField='enabled';enabled.id='connection-'+row.id+'-enabled';enabled.onchange=()=>{
      void commitConnection(row,{...row,enabled:enabled.checked});
    };enabled.setAttribute('aria-label',heading.textContent);head.append(title,settings,enabled);
  }
  BridgeI18n.apply();
}
function addConnection(mode,openSettings=true){
  if(networkApplying)return;
  const row={id:crypto.randomUUID(),name:'',enabled:true,accessMode:mode,publicUrl:'',sshTarget:'',sshRemotePort:18787,proxyUpstream:'',sshAuth:'password',sshHost:'',sshUser:'',sshPort:22,sshKeyPath:'',tailscaleMode:'funnel',tailscalePort:443,tailscaleNodeId:''};
  if(openSettings)openConnectionEditor(row);
  else{renderConnections([...snapshot.preferences.connections,row]);updateDirty();void commitConnection(row,row);}
}

function refreshConnectionControls(){
  document.querySelectorAll('#connections input,.network-connection-editor input,.network-connection-editor select,[data-remove-connection]').forEach(node=>node.disabled=busyActions.size>0);
  for(const button of document.querySelectorAll('[data-connection-action]'))button.refreshAvailability();
  for(const dialog of document.querySelectorAll('.tailscale-editor'))dialog.refreshControls();
}
