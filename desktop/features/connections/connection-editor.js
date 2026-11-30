'use strict';
function setupGuide(link,mode){
  link.className='setup-guide';link.textContent=t('在线指引');
  const guideMode=mode==='nas'?'external':mode;
  link.href='https://try2love.github.io/codex-mobile-bridge/setup.html?lang='+(BridgeI18n.language()==='en'?'en':'zh')+'#'+guideMode;
  link.onclick=event=>{event.preventDefault();api.open('setup-'+guideMode).catch(e=>feedback(e.message,true));};
}
let editedConnection=null;
const connectionAdvancedExpanded=new Map();
function openConnectionEditor(row){
  editedConnection={...row};
  if(row.accessMode==='tailscale')return detectTailscale(editedConnection);
  renderConnectionEditor(editedConnection);
}
function renderConnectionEditor(row){
  if(row!==editedConnection)return;
  const host=$('connection-editor-host'),advanced=host.querySelector('details.connection-advanced');
  if(advanced)connectionAdvancedExpanded.set(row.id,advanced.open);
  const saved=snapshot?.preferences.connections.some(item=>item.id===row.id);
  const dialog=document.createElement('dialog');dialog.className='network-dialog network-connection-editor';dialog.setAttribute('aria-label',connectionLabel(row.accessMode));
  const card=document.createElement('div');card.className='connection-body';
  const dialogTitle=document.createElement('h2');dialogTitle.textContent=connectionLabel(row.accessMode);
  const guideLink=document.createElement('a');setupGuide(guideLink,row.accessMode);
  const remove=gatewayButton('删除',()=>commitConnection(row,null,dialog));remove.dataset.removeConnection=row.id;remove.hidden=!saved;remove.disabled=busyActions.size>0;
  dialog.onclose=()=>{
    if(host.children[0]!==dialog)return;
    const advanced=dialog.querySelector('details.connection-advanced');
    if(advanced)connectionAdvancedExpanded.set(row.id,advanced.open);
    editedConnection=null;host.replaceChildren();
    if(row.accessMode==='tailscale')connectionSetupState.delete(row.id);
    connectionSecretDraft.delete(row.id);syncNetwork(snapshot);
  };
  const cancel=gatewayButton('取消',()=>dialog.close());
  const done=gatewayButton(saved?'保存':'添加连接',()=>commitConnection(row,row,dialog));
  done.classList.add('primary');
  const footer=document.createElement('div');footer.className='actions';footer.append(remove,cancel,done);
  dialog.onkeydown=event=>{
    if(event.key==='Enter'&&event.target.tagName==='INPUT'&&!event.isComposing){
      event.preventDefault();done.click();
    }
  };
  const editorHead=document.createElement('header');editorHead.className='network-editor-header';editorHead.append(dialogTitle,guideLink);
  dialog.append(editorHead,card,footer);
  function field(key,label,type='text',placeholder='',parent=card){
    const wrap=document.createElement('label'),text=document.createElement('span'),node=document.createElement('input');text.textContent=t(label);node.type=type;node.dataset.connectionField=key;
    node.id='connection-'+row.id+'-'+key;node.placeholder=t(placeholder);node.disabled=busyActions.size>0;
    node.value=row[key]??'';
    if(type==='number'){node.min=key==='sshPort'?1:1024;node.max=65535;}
    if(key==='name')node.maxLength=100;
    if(key==='publicUrl'){node.onfocus=()=>{if(!node.value&&row.accessMode!=='external'&&row.accessMode!=='nas')node.value='https://';};node.onblur=()=>{node.value=row.accessMode==='external'||row.accessMode==='nas'?normalizeExternalUrl(node.value):node.value==='https://'?'':node.value;row[key]=node.value;updateDirty();};}
    node.oninput=()=>{connectionSetupState.delete(row.id);row[key]=type==='number'?Number(node.value):node.value;updateDirty();};
    node.onchange=node.oninput;
    wrap.append(text,node);parent.append(wrap);return node;
  }
  function note(text,parent=card){const node=document.createElement('p');node.className='hint';node.textContent=t(text);parent.append(node);return node;}
  function selectField(parent,key,label,options,value){
    const wrap=document.createElement('label'),caption=document.createElement('span'),select=document.createElement('select');
    caption.textContent=t(label);select.dataset.connectionField=key;
    for(const [value,text] of options){
      const option=document.createElement('option');option.value=value;option.textContent=t(text);select.append(option);
    }
    select.value=value;select.disabled=busyActions.size>0;
    wrap.append(caption,select);parent.append(wrap);return select;
  }
  function action(label,method,callback){
    const button=gatewayButton(label);button.dataset.connectionAction=method;
    const key=row.id+':'+method;
    button.refreshAvailability=()=>{
      const requiresEnabled=!['inspect','diagnostics','clearCredentials','migrateCredentials','tailscaleAuthorize'].includes(method);
      button.disabled=busyActions.size>0||(method!=='tailscaleAuthorize'&&connectionEdited(row))||(requiresEnabled&&!row.enabled);
    };
    button.onclick=async()=>{
      button.refreshAvailability();
      if(button.disabled)return;
      const target=method==='checkEntry'?connectionCheckIdentity(row):null;
      const current=()=>target===null||(editedConnection===row&&target===connectionCheckIdentity(row));
      busyActions.add(key);updateDirty();
      try{const result=await callback();if(!current())return;if(method==='checkEntry')connectionSetupState.set(row.id,result?.message||'');if(result?.message)feedback(result.message);}
      catch(e){if(current()){e.message=e.message.replace(/^Error invoking remote method '[^']+': (?:Error: )?/,'');showError(e);connectionSetupState.set(row.id,e.message);}}
      finally{busyActions.delete(key);if(editedConnection===row)renderConnectionEditor(row);else updateDirty();}
    };return button;
  }
  function deploymentActions(parent){
    const server=row.accessMode==='server';
    const actions=actionGroup(parent);
    for(const [label,method] of [[server?'导出手动配置参考…':'导出部署包…','exportDeployment'],[server?'复制手动配置说明':'复制给部署 Agent','copyDeployment']]){
      actions.append(action(label,method,()=>api[method]({id:row.id,language:BridgeI18n.language()})));
    }
    return actions;
  }
  const form={card,field,selectField,note,action,deploymentActions,secretField:(key,label)=>renderSecretField(row,key,label,card,note,action)};
  if(row.accessMode!=='tailscale')field('name','连接名称','text',t('可选')).autofocus=true;
  if(row.accessMode==='quick'){
    note(snapshot?.cloudflared?.available?'已准备好 Cloudflare 程序。保存配置后启动网关，即可获取临时 HTTPS 地址。':'当前源码环境尚未准备 Cloudflare 程序，请在运行配置中安装。');
    note(quickTunnelMessage()).dataset.quickStatus='true';
    note('无需账号或域名；地址会随隧道重建变化。可在手机通知中配置入口通知。');
  }else if(row.accessMode==='tailscale'){
    renderTailscaleEditor(row,{...form,dialog,dialogTitle,guideLink,done,saved});
  }else{
    switch(row.accessMode){
      case 'external': case 'nas': renderExternalFields(row,form);break;
      case 'server': renderServerFields(row,form);break;
      case 'cloudflare': renderCloudflareFields(form);break;
      default: field('publicUrl','手机访问地址','text','https://codex.try2love.com');
    }
    const actions=['external','nas','cloudflare'].includes(row.accessMode)?actionGroup(card):deploymentActions(card);
    actions.append(action('检测固定入口','checkEntry',()=>api.checkEntry({id:row.id})));
    const status=note('');status.dataset.connectionStatus=row.id;
    status.refreshStatus=(value,initial=false)=>{
      const message=[connectionSetupState.get(row.id),value?.externalStatus?.[row.id]?.message].filter(Boolean).map(t).join(' ');
      let fallback='保存并启动网关后可检测入口。';
      if(!initial&&value.runtime.running)fallback='网关正在运行；固定入口是否可用，请点击检测。';
      else if(!initial&&row.accessMode!=='external')fallback='网关未启动。可先保存配置并导出部署包。';
      status.textContent=t(!initial&&!row.enabled?'已配置但未启用':message||fallback);
    };
    status.refreshStatus(snapshot,!saved);
  }
  host.replaceChildren(dialog);dialog.showModal();updateDirty();
}

function renderExternalFields(row,{card,field,selectField,note,deploymentActions}){
  const address=field('publicUrl','手机访问地址（HTTPS）','text','https://bridge.example.com');
  address.required=true;
  note('先在你的穿透或反向代理中配置 HTTPS，再将手机访问地址粘贴到这里。地址只填写域名或 IP 与可选端口，不含路径。');
  if(row.accessMode==='external'){
    const target=document.createElement('div');target.className='connection-target';card.append(target);
    note('穿透或反向代理的 HTTP 目标地址',target);
    const loopback=document.createElement('code');loopback.className='mono';loopback.dataset.loopbackTarget='true';loopback.textContent='http://127.0.0.1:'+($('port').value||8787);target.append(loopback);
    target.append(gatewayButton('复制目标地址',()=>api.copy('http://127.0.0.1:'+($('port').value||8787)).then(()=>feedback(t('目标地址已复制。'))).catch(showError)));
  }
  const advanced=document.createElement('details');advanced.className='guide-more connection-advanced';advanced.open=connectionAdvancedExpanded.get(row.id)??(row.accessMode==='nas');
  const advancedHead=document.createElement('summary');advancedHead.textContent=t('高级：目标所在位置');advanced.append(advancedHead);card.append(advanced);
  const location=selectField(advanced,'targetLocation','穿透或反向代理运行在',[['external','这台电脑'],['nas','NAS 或另一台设备']],row.accessMode);
  location.id='connection-'+row.id+'-accessMode';
  location.onchange=()=>{row.accessMode=location.value;advanced.open=true;connectionSetupState.delete(row.id);renderConnectionEditor(row);};
  if(row.accessMode==='nas'){
    field('proxyUpstream','另一台设备可访问的电脑地址','text','http://192.168.1.10:'+($('port').value||8787),advanced);
    note('需要开启局域网访问，填写另一台设备能访问的电脑 HTTP 地址，端口与网关一致。',advanced);
    deploymentActions(advanced);
  }
}

function renderServerFields(row,{card,field,selectField,note,action,secretField}){
  field('publicUrl','手机访问地址（可选）','text','留空使用服务器公网 IP').onfocus=null;
  note('留空时使用服务器公网 IP。无论填写域名还是 IP，都要在服务器配置 HTTPS 证书和反向代理。');
  const select=selectField(card,'sshAuth','SSH 认证方式',[['password','账号密码'],['key','本地 SSH 私钥'],['agent','本地 SSH Agent'],['config','已有 SSH 别名 / 配置']],row.sshAuth||'config');
  select.id='connection-'+row.id+'-sshAuth';
  select.onchange=()=>{connectionSetupState.delete(row.id);row.sshAuth=select.value;renderConnectionEditor(row);};
  if(select.value==='config')field('sshTarget','服务器 SSH 目标','text','已有 SSH 别名，或 try2love@server.try2love.com');
  else{
    const fields=document.createElement('div');fields.className='network-ssh-fields';card.append(fields);
    field('sshHost','服务器地址','text','203.0.113.10',fields);field('sshUser','SSH 用户名','text','try2love',fields);field('sshPort','SSH 端口','number','',fields);
    if(select.value==='key'){
      const key=field('sshKeyPath','本地私钥文件');const pick=gatewayButton('选择私钥文件');pick.disabled=busyActions.size>0;
      pick.onclick=async()=>{try{const value=await api.choose('ssh-key');if(value){connectionSetupState.delete(row.id);row.sshKeyPath=value;key.value=value;updateDirty();}}catch(e){feedback(e.message,true);}};card.append(pick);
      secretField('passphrase','私钥口令（可选）');
    }
    if(select.value==='password')secretField('password','SSH 密码');
  }
  const advanced=document.createElement('details'),summary=document.createElement('summary');summary.textContent=t('服务器高级设置');advanced.append(summary);card.append(advanced);
  field('sshRemotePort','服务器回环端口','number','',advanced);
  note('SSH 端口用于连接服务器；回环端口仅供服务器反向代理访问，通常无需修改。',advanced);
  const guide=document.createElement('details'),guideTitle=document.createElement('summary');guide.className='guide-more';guideTitle.textContent=t('1. 手动准备服务器（首次配置）');guide.append(guideTitle);
  note('使用域名时，需要自行将域名解析到服务器公网 IP，并配置 HTTPS 证书和反向代理；填写完整地址，例如 https://bridge.example.com。',guide);
  note('留空时，保存后自动填入 https://服务器公网IP；SSH 服务器地址或别名的 HostName 必须是公网 IP。服务器仍需配置匹配该 IP 的受信任 HTTPS 证书及反向代理，仅有 SSH 不能直接访问。',guide);
  note('安装服务、修改防火墙和 SSH 权限等管理员操作，请由你或服务器管理员在终端手动完成。App 不接收 sudo 密码，也不执行服务器安装命令。',guide);
  appendSetupSteps(guide,['使用域名时先解析到服务器公网 IP；直接使用 IP 时准备受信任的 IP 证书。两种方式都需配置 HTTPS 反向代理、防火墙和安全组。','准备普通 SSH 用户，允许远程端口转发；保持 GatewayPorts no，回环端口不要向公网开放。','手动安装并配置 HTTPS 反向代理，或接入已有站点。上游使用下方地址并保留访问域名的 Host；已有网站不要覆盖。']);
  note('服务器 HTTPS 反向代理上游（仅服务器内部访问）：',guide);
  const upstream=document.createElement('p');upstream.className='mono';upstream.textContent='http://127.0.0.1:'+row.sshRemotePort;guide.append(upstream);
  const links=actionGroup(guide);
  appendSetupLinks(links,[['HTTPS 服务配置参考','server-https-help'],['SSH 转发权限参考','server-ssh-help']]);
  links.append(action('复制服务器检查 Prompt','diagnostics',()=>api.copyServerDiagnostics({id:row.id,language:BridgeI18n.language()})));
  card.append(guide);
  note('2. 保存上方配置，再检查 SSH 登录。检查通过仅代表账号能登录，不代表转发或公网入口可用。');
  const actions=actionGroup(card);
  async function checkHost(){
    const host=await api.serverSetup({id:row.id,action:'host'});
    if(!host.trusted){const result=await api.serverSetup({id:row.id,action:'trust',fingerprint:host.fingerprint});if(result.cancelled)throw Error(t('未保存主机指纹。'));}
  }
  actions.append(action('检查 SSH 登录','inspect',async()=>{await checkHost();const result=await api.serverSetup({id:row.id,action:'inspect'});connectionSetupState.set(row.id,result.message+(result.dnsReady?'':' '+t('尚未解析到域名地址，请先添加 DNS 记录。')));return result;}));
  note('3. 完成手动配置后启动连接，再点击“检测固定入口”，最后用手机蜂窝网络验证登录与聊天。');
  const connectActions=actionGroup(card);
  connectActions.append(action('启动 SSH 连接','connect',async()=>{
    await checkHost();unwrapValidation(await api.start());await refresh();
    return {message:t('网关已启动，SSH 正在连接。请查看连接状态，再检测固定入口；启动网关会同时启动其他已启用的连接。')};
  }));
}

function renderCloudflareFields({card,field,note,secretField}){
  field('publicUrl','手机访问地址','text','https://codex.try2love.com');
  note('没有服务器也可以使用私人域名。先在 Cloudflare 创建固定隧道并配置公开主机名，再填写该隧道的 Token。');
  note('Cloudflare Tunnel 的访问链路可能经过境外节点，中国大陆直连可能较慢或超时；稳定的代理线路可能改善访问体验，实际速度以当前网络为准。');
  const guide=document.createElement('details'),summary=document.createElement('summary');guide.className='guide-more';summary.textContent=t('首次配置：从购买域名到手机访问');guide.append(summary);
  appendSetupSteps(guide,['在 Cloudflare 添加根域名，例如 try2love.com，取得分配给你的两条名称服务器（NS）地址。','在阿里云等域名注册商修改“DNS 服务器”为这两条 NS，等待 Cloudflare 显示 Active。域名仍在原注册商续费；已有网站和邮箱需保留原解析记录。','在 Cloudflare 的 Tunnels / 隧道中创建 Cloudflared 隧道，复制安装命令中的 Tunnel Token。这里只需要 Token，不需要整条命令或 API Key；App 已内置程序，无需重复安装服务。','在本卡片填写 https://codex.try2love.com 和 Token，启用并保存，启动网关；回到 Cloudflare 确认连接器已连接。','在隧道 Routes / 路由中添加 Published application / 公开主机名：子域名 codex，选择自己的域名，路径留空；服务类型 HTTP，服务地址使用下方电脑网关地址。保存时会创建对应 DNS 记录。','点击“检测固定入口”，再用手机关闭 Wi-Fi 后访问域名，验证登录和聊天。隧道显示 Healthy 不代表网页已经可用；电脑、Codex 和网关需要保持在线。']);
  note('找不到域名：检查 NS、Active 状态和 DNS 缓存；1033：检查 Token 与隧道连接；502：检查电脑网关、HTTP 服务类型和端口。',guide);card.append(guide);
  note('Cloudflare 路由的服务地址（HTTP）：');
  const upstream=document.createElement('p');upstream.className='mono';upstream.textContent='http://localhost:'+($('port').value||8787);card.append(upstream);
  secretField('tunnelToken','Cloudflare Tunnel Token');
  note('Tunnel Token 用于运行已配置的隧道，不会自动创建 DNS 或修改 Cloudflare 账号。电脑和网关需保持在线。');
  const links=actionGroup(card);
  appendSetupLinks(links,[['打开 Cloudflare 控制台','cloudflare-dashboard'],['固定隧道配置教程','cloudflare-domain-help']]);
}

function appendSetupSteps(guide,items){
  const steps=document.createElement('ol');steps.className='setup-steps';
  for(const text of items){const li=document.createElement('li');li.textContent=t(text);steps.append(li);}
  guide.append(steps);
}
function appendSetupLinks(links,items){
  for(const [label,target] of items){
    links.append(gatewayButton(label,()=>api.open(target).catch(e=>feedback(e.message,true))));
  }
}
