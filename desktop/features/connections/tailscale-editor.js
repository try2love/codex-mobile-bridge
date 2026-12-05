'use strict';
const tailscaleHints=new WeakMap();
const tailscaleGuide={
  checking:['正在检测本机 Tailscale…'],
  missing:['在这台电脑上安装 Tailscale','下载并安装客户端，登录后回到这里重新检测。'],
  login:['登录电脑上的 Tailscale','打开电脑上的 Tailscale，登录后重新检测。'],
  offline:['连接电脑上的 Tailscale','在电脑的 Tailscale 客户端开启连接，然后重新检测。'],
  auth:['需要 Tailscale 授权','请完成设备授权，再回到这里重新检测。'],
  'funnel-auth':['公网访问需要授权','完成 Tailscale Funnel 授权后，手机才能从公网访问。'],
  error:['未能检测本机状态'],
  ready:['本机 Tailscale 已连接'],
  changed:['检测到不同的设备或地址','原连接仍使用已保存的地址。确认使用检测结果后，点击保存。'],
};
function showTailscaleResult(row,result){
  if(result.state==='ready'){row.publicUrl=result.url;row.tailscaleNodeId=result.nodeId;}
  tailscaleHints.set(row,result);
  renderConnectionEditor(row);
}
async function detectTailscale(row){
  if(editedConnection!==row||tailscaleHints.get(row)?.state==='checking')return;
  const pending={state:'checking'};
  connectionSetupState.delete(row.id);
  showTailscaleResult(row,pending);
  let result;
  try{result=await api.tailscaleSetup({draftPort:row.tailscalePort??443});}
  catch(error){result={state:'error',message:error.message.replace(/^Error invoking remote method '[^']+': (?:Error: )?/,'')};}
  if(editedConnection!==row||tailscaleHints.get(row)!==pending||!$('connection-editor-host').children[0]?.open)return;
  const saved=snapshot?.preferences.connections.find(c=>c.id===row.id);
  if(result.state==='ready'&&saved?.publicUrl&&(row.publicUrl!==result.url||row.tailscaleNodeId!==result.nodeId))result={...result,state:'changed'};
  else if(result.state!=='ready'&&!saved?.publicUrl){row.publicUrl='';row.tailscaleNodeId='';}
  showTailscaleResult(row,result);
}
function renderTailscaleEditor(row,{dialog,dialogTitle,guideLink,card,done,saved,field,selectField,note,action}){
  dialog.classList.add('tailscale-editor');
  dialogTitle.tabIndex=-1;dialogTitle.autofocus=true;
  guideLink.textContent=t('配置指南');
  const hint=tailscaleHints.get(row);
  const guide=document.createElement('section');guide.className='tailscale-onboarding';card.append(guide);
  const guideTitle=document.createElement('h3');guideTitle.setAttribute('role','status');
  guide.append(guideTitle);
  const instruction=note('',guide);
  if(hint.state==='changed')note(hint.url,guide).classList.add('connection-address');
  const guideActions=actionGroup(guide);
  function primary(label,onclick){
    const button=gatewayButton(label,onclick);button.classList.add('primary');guideActions.append(button);
  }
  if(hint.state==='missing')primary('下载 Tailscale',()=>api.open('tailscale-download').catch(showError));
  if(hint.state==='changed')primary('使用检测结果',()=>showTailscaleResult(row,{...hint,state:'ready'}));
  let authorization;
  const authorize=action('继续授权','tailscaleAuthorize',()=>api.tailscaleAuthorize(authorization));
  authorize.dataset.tailscaleAuth=row.id;guideActions.append(authorize);
  guide.dataset.tailscaleGuide=row.id;
  const retry=gatewayButton('重新检测',()=>detectTailscale(row));
  retry.dataset.tailscaleRetry=row.id;guideActions.append(retry);
  const scope=document.createElement('fieldset'),legend=document.createElement('legend');
  legend.textContent=t('访问范围');scope.className='tailscale-scope';scope.append(legend);card.append(scope);
  const scopeHint=note('');
  for(const [mode,title,description] of [['funnel','公网访问','手机无需安装 Tailscale'],['serve','私有访问','仅限同一 Tailscale 网络']]){
    const label=document.createElement('label'),radio=document.createElement('input'),text=document.createElement('span'),hint=document.createElement('small');
    radio.type='radio';radio.name='tailscale-scope-'+row.id;radio.checked=row.tailscaleMode===mode;
    text.textContent=t(title);hint.textContent=t(description);text.append(hint);label.append(radio,text);scope.append(label);
    radio.onchange=()=>{row.tailscaleMode=mode;connectionSetupState.delete(row.id);updateDirty();};
  }
  const addressLine=document.createElement('div');addressLine.className='tailscale-address-line';card.append(addressLine);
  const address=field('publicUrl','固定访问地址','text','连接 Tailscale 后自动读取',addressLine);
  address.readOnly=true;address.onfocus=null;address.onblur=null;
  const verify=action('验证入口','checkEntry',()=>api.checkEntry({id:row.id}));verify.dataset.tailscaleVerify=row.id;actionGroup(card).append(verify);
  const status=note('');status.dataset.tailscaleStatus=row.id;status.setAttribute('role','status');
  const more=document.createElement('details'),summary=document.createElement('summary');
  more.className='connection-advanced';more.open=!!connectionAdvancedExpanded.get(row.id);
  summary.textContent=t('更多设置');more.append(summary);card.append(more);
  field('name','连接名称','text','Tailscale',more);
  const select=selectField(more,'tailscalePort','HTTPS 端口',[['443','443（默认）'],['8443','8443'],['10000','10000']],String(row.tailscalePort??443));
  select.onchange=()=>{row.tailscalePort=Number(select.value);if(!saved){row.publicUrl='';row.tailscaleNodeId='';}tailscaleHints.delete(row);void detectTailscale(row);};
  done.dataset.tailscaleSave=row.id;

  dialog.refreshControls=()=>{
    scopeHint.textContent=t(row.tailscaleMode==='serve'?'手机也要登录 Tailscale，并有权访问这台电脑。':'公网访问需要开启网关登录验证。');
    const edited=connectionEdited(row),runtime=snapshot?.externalStatus?.[row.id];
    const stored=snapshot?.preferences.connections.find(c=>c.id===row.id);
    const pending=runtime?.state==='authorization'&&runtime.authUrl&&snapshot.runtime.running&&row.enabled&&stored?.enabled&&
      row.tailscaleMode==='funnel'&&['tailscaleMode','publicUrl','tailscalePort','tailscaleNodeId'].every(key=>stored[key]===row[key]);
    if(pending)authorization={id:row.id};
    else if(hint.authUrl)authorization={draftPort:row.tailscalePort??443};
    else authorization=row.tailscaleMode==='serve'&&runtime?.authUrl&&!edited?{id:row.id}:null;
    const needsAuth=pending&&['ready','checking'].includes(hint.state);
    const state=needsAuth?'funnel-auth':hint.state;
    if(guide.dataset.state!==state){
      guide.dataset.state=state;
      const [title,description]=tailscaleGuide[state];
      guideTitle.textContent=t(title);
      instruction.textContent=t(description||(state==='error'?hint.message:''));
      instruction.hidden=!instruction.textContent;
    }
    authorize.classList.toggle('primary',needsAuth);
    authorize.hidden=!authorization;
    retry.disabled=busyActions.size>0||hint.state==='checking';
    done.disabled=busyActions.size>0||hint.state!=='ready'||!row.publicUrl||!row.tailscaleNodeId;
    verify.hidden=hint.state!=='ready'||!snapshot?.runtime.running||!row.enabled||!row.publicUrl||edited||pending;
    status.textContent=t(connectionSetupState.get(row.id)||(!needsAuth&&!edited&&runtime?.message)||'');
    status.hidden=!status.textContent;
  };
}
