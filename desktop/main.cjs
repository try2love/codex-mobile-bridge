'use strict';
const {app,BrowserWindow,ipcMain,dialog,shell,clipboard,Tray,Menu,net,nativeImage,nativeTheme}=require('electron');
const path=require('node:path');
const fs=require('node:fs');
const {pathToFileURL}=require('node:url');
const {runWorker,workerFor,createSnapshotWorker,createManagementWorker}=require('./shared/controller.cjs');
const {createDesktopEvents}=require('./shared/events.cjs');
const {pairingImage}=require('./features/connections/qr.cjs');
const {validateCloud,withWebAddressQR,advertisedWebOrigin,webOpenAllowed}=require('./features/connections/cloud.cjs');
const {createTray}=require('./shell/tray.cjs');
const {createFileAccess}=require('./shell/file-access.cjs');
const {createIconTheme}=require('./shell/icons.cjs');
const {readApplicationIdentity}=require('./shared/application-identity.cjs');
const {normalize,translate}=require('./shared/i18n.js');
const {publishLanguage}=require('./shared/gateway-language.cjs');
const {readAppearance,saveAppearance}=require('./shell/appearance.cjs');
const cloudflared=require('./features/connections/cloudflared.cjs');
const {Updater,allowedMirrorUrl,allowedCatalogueUrl,activeUpdateHandoff}=require('./features/updates/updater.cjs');
const {relaunchMacUpdate,restoreMacUpdate}=require('./features/updates/mac-handoff.cjs');
relaunchMacUpdate({app,process});
const {createLoginStartup,restoreDevelopmentEnvironment}=require('./login-startup.cjs');
restoreDevelopmentEnvironment(app);
const loginStartup=createLoginStartup(app);
const {spawn}=require('node:child_process');
const {randomUUID}=require('node:crypto');
const {interfaces}=require('./features/connections/network.cjs');
let language='zh-CN';
const t=text=>translate(text,language);
const root=path.resolve(__dirname,'..');
// An explicit data directory also keeps test caches inside the project.
if(process.env.CMB_DATA_DIR)app.setPath('userData',path.join(path.resolve(process.env.CMB_DATA_DIR),'desktop-runtime'));
let fileAccess;
let applicationIdentity;
let window,dataDir,tray,quitting=false,snapshotPending,lastSnapshot,updateQuitting=false;
const iconTheme=createIconTheme({app,nativeTheme,nativeImage,platform:process.platform,assetsDir:path.join(__dirname,'assets'),shellAssetsDir:app.isPackaged?path.join(process.resourcesPath,'icons'):path.join(__dirname,'assets'),getAppId:()=>applicationIdentity.appId,getWindow:()=>window,getTray:()=>tray});
let installPending,installStatus={},updater,workerWrites=0,officialRemote,updateConfirmation=false,updateStarting=false,cacheDeleting=false,startupCleanup=Promise.resolve();
const snapshotWorker=createSnapshotWorker();
const managementWorker=createManagementWorker();
const desktopEvents=createDesktopEvents(publishDesktopEvents);
let publishingSnapshot=false,snapshotInvalidated=false,profileRevision=0;
let connectionSecrets={},setupPending=false;
const entry=pathToFileURL(path.join(__dirname,'index.html')).href;
function releaseTray(){quitting=true;desktopEvents.close();iconTheme.dispose();officialRemote?.dispose();snapshotWorker.close();managementWorker.close();tray?.dispose();tray=null;}
function officialService(){
  if(!officialRemote){
    const {OfficialRemote}=require('./features/zcode-official/controller.cjs');
    officialRemote=new OfficialRemote({electron:require('electron'),profile:dataDir,
      localServiceWorker:workerFor({packaged:app.isPackaged,resources:process.resourcesPath,root,dataDir}),rendererPath:app.isPackaged?
      path.join(process.resourcesPath,'gateway/_internal/bridge/clients/zcode/renderer.mjs'):path.join(root,'bridge/clients/zcode/renderer.mjs')});
  }
  return officialRemote;
}
function restoreOfficialService(){
  // Saved pairings can be selected from the phone before the desktop panel is opened.
  if(!fs.existsSync(path.join(dataDir,'zcode-official-auth.enc')))return;
  const service=officialService();
  service.start({standby:true}).catch(()=>{service.serviceAvailable=false;service.reason='官方远控连接服务不可用。';});
}
function updateTarget(){return process.platform==='darwin'?path.resolve(process.execPath,'../../..'):path.dirname(process.execPath);}
let handoff=null;
function currentHandoff(){return activeUpdateHandoff(process.env,updateTarget(),app.getVersion(),process.pid);}
function readSavedDataDir(file){
  try{
    const parsed=JSON.parse(fs.readFileSync(file,'utf8'));
    const candidate=parsed?.dataDir;
    // Whitespace may be part of an existing directory name; validate without rewriting it.
    if(typeof candidate==='string'&&candidate.trim())return candidate;
    throw Error('缺少有效的 dataDir 字段');
  }catch(error){
    throw Error(`无法恢复已保存的数据目录，请检查或恢复 ${file}：${error.message}`);
  }
}
function saveDataDir(targetDir){
  const userDir=app.getPath('userData');
  fs.mkdirSync(userDir,{recursive:true});
  const file=path.join(userDir,'bridge-location.json');
  const payload=JSON.stringify({dataDir:targetDir});
  // 先写同目录临时文件再原子重命名，避免写入中途进程退出留下损坏的 JSON
  const temporary=`${file}.${process.pid||'tmp'}.tmp`;
  try{
    fs.writeFileSync(temporary,payload,{mode:0o600});
    fs.renameSync(temporary,file);
  }catch(error){
    try{fs.unlinkSync?.(temporary);}catch{}
    throw error;
  }
}
function loadDataDir(){
  handoff=currentHandoff();
  if(handoff)return handoff.dataDir;
  // Rollback explicitly launches the previous GUI without a transaction/token.
  if(!process.env.CMB_UPDATE_TRANSACTION&&!process.env.CMB_UPDATE_TOKEN&&process.env.CMB_UPDATE_DATA_DIR)
    return path.resolve(process.env.CMB_UPDATE_DATA_DIR);
  if(process.env.CMB_DATA_DIR)return path.resolve(process.env.CMB_DATA_DIR);
  const saved=path.join(app.getPath('userData'),'bridge-location.json');
  if(fs.existsSync(saved)){
    const configured=readSavedDataDir(saved);
    if(configured)return configured;
  }
  const local=path.join(process.resourcesPath,'bridge-data-dir.txt');
  if(app.isPackaged&&fs.existsSync(local)){
    try{
      const configured=fs.readFileSync(local,'utf8').trim();
      if(configured)return configured;
    }catch(error){
      if(error?.code!=='ENOENT'&&typeof console!=='undefined')console?.warn?.('无法读取随包数据目录配置，将回退默认目录：',error);
    }
  }
  return app.isPackaged?path.join(app.getPath('userData'),'gateway'):path.join(root,'.local');
}
function authorize(event){
  if(!window||event.sender!==window.webContents||event.senderFrame!==window.webContents.mainFrame||event.senderFrame.url!==entry)throw Error('不允许的界面来源');
}
function sendDesktopEvent(value){
  const target=window?.webContents;
  if(!quitting&&!updateQuitting&&target&&!target.isDestroyed?.()&&target.mainFrame?.url===entry)target.send('bridge:events',value);
}
function publishDesktopEvents(topics){
  if(quitting||updateQuitting)return;
  if(topics.includes('directory'))sendDesktopEvent({directory:true,...(topics.includes('pairing')?{pairing:true}:{})});
  if(topics.includes('clients'))sendDesktopEvent({clients:true});
  if(topics.includes('accounts'))sendDesktopEvent({accounts:true});
  if(topics.includes('update'))sendDesktopEvent({update:updater?.status()});
  if(topics.includes('cloudflared'))sendDesktopEvent({cloudflaredInstall:installStatus});
  if(topics.includes('snapshot'))void publishSnapshot();
}
async function publishSnapshot(){
  snapshotInvalidated=true;
  if(publishingSnapshot)return;
  publishingSnapshot=true;
  try{
    while(snapshotInvalidated&&!quitting&&!updateQuitting){
      snapshotInvalidated=false;
      const revision=profileRevision;
      try{
        // A status read started before the file change may contain old data.
        await snapshotPending?.catch(()=>{});
        if(revision!==profileRevision||quitting||updateQuitting)continue;
        const value=await worker('snapshot');
        if(revision!==profileRevision||quitting||updateQuitting)continue;
        desktopEvents.snapshotReady();
        tray?.observe(value);sendDesktopEvent({snapshot:value});
      }catch{if(revision===profileRevision&&!quitting&&!updateQuitting){tray?.observe(undefined);desktopEvents.retrySnapshot();}}
    }
  }finally{publishingSnapshot=false;}
}
function updateResult(){try{return JSON.parse(fs.readFileSync(path.join(dataDir,'desktop-update-result.json'),'utf8'));}catch{return null;}}
function updateManaged(){
  if(handoff){
    const current=currentHandoff();
    if(!current||current.transaction!==handoff.transaction||current.token!==handoff.token||current.dataDir!==handoff.dataDir){
      handoff=null;
      delete process.env.CMB_UPDATE_LAUNCHER_PID;
    }
  }
  return !!handoff;
}
function localWorkerOptions(){
  return workerFor({packaged:app.isPackaged,resources:process.resourcesPath,root,dataDir});
}
function worker(action,payload){
  if(action==='snapshot'&&updateQuitting)return Promise.resolve({...lastSnapshot,update:updater.status()});
  const passwordAction=action==='change-password'||action==='retry-password-start';
  const moduleSave=['auth-settings','startup-settings','notification-settings'].includes(action);
  if(setupPending&&(passwordAction||moduleSave||['save','network-settings','start','stop'].includes(action)))return Promise.reject(Error('请等待服务器操作完成。'));
  if(passwordAction||action==='start'||action==='network-settings')payload={...payload,connectionSecrets};
  const writes=passwordAction||moduleSave||(action==='cloud'&&!['status','capabilities','sponsorship','devices'].includes(payload?.action))||(action==='cli-access'&&payload?.action!=='list')||(action==='network-adaptation'&&payload?.action!=='status')||(['harness','desktop-sessions'].includes(action)&&!['status','clients','detect'].includes(payload?.action))||['server-setup','connection-credentials','save','network-settings','start','stop','devices','notification-watches','webhook-endpoint', 'transfer-settings'].includes(action);
  if(writes&&updater?.busy)return Promise.reject(Error('正在更新应用，请稍候。'));
  if(writes)workerWrites++;
  if(action==='snapshot'&&snapshotPending)return snapshotPending;
  const options=localWorkerOptions();
  const revision=profileRevision;
  const deviceList=action==='devices'&&payload?.action==='list'&&Object.keys(payload).length===1;
  function currentProfile(value){
    if(revision!==profileRevision)throw Error('网关资料目录已变化，请重新打开管理页。');
    return value;
  }
  let request;
  if(action==='snapshot'&&!updater?.busy)request=snapshotWorker.read(options);
  else if(deviceList&&lastSnapshot?.runtime?.running&&!updateQuitting){
    request=snapshotWorker.read(options,'devices').then(value=>{
      currentProfile(value);
      return value===null?runWorker(options,action,payload):value;
    });
  }else if(passwordAction||['cloud','accounts','account','cli-access','desktop-sessions','start','stop','network-settings','save'].includes(action)){
    request=managementWorker.call(options,action,payload);
  }else request=runWorker(options,action,payload);
  const result=request.then(value=>['snapshot','save'].includes(action)?{...value,networkInterfaces:value.networkInterfaces??interfaces(),cloudflaredInstall:installStatus,update:updater?.status(),updateResult:updateResult(),updateManaged:updateManaged(),loginStartup:loginStartup.status()}:value).finally(()=>{if(writes)workerWrites--;});
  if(action==='snapshot'){
    const pending=result.then(value=>{
      currentProfile(value);
      lastSnapshot=value;desktopEvents.monitor(value.runtime?.pid);return value;
    }).finally(()=>{if(snapshotPending===pending)snapshotPending=null;});
    snapshotPending=pending;
    return pending;
  }
  return deviceList||moduleSave||passwordAction||accountCommand(action,payload)?result.then(currentProfile):result;
}
function accountCommand(action,payload){
  return action==='accounts'||action==='cli-access'||action==='desktop-sessions'&&payload?.action==='accounts';
}
async function installUpdate(candidate){
  if(process.platform==='linux'||candidate.manualInstall){
    await worker('update-backup',{target:updateTarget(),version:candidate.version,transition:candidate.transition,...(candidate.manualInstall?{manualInstall:true}:{})});
    if(candidate.manualRelease){await shell.openExternal(candidate.releasePage);return {state:'manual-release'};}
    // Preserve the configured data location before an external installer replaces
    // the bundle; opening an installer is not proof that installation completed.
    saveDataDir(dataDir);
    if(/\.(AppImage|zip)$/.test(candidate.asset.name)){
      shell.showItemInFolder(candidate.archive);return {state:'downloaded'};
    }
    const error=await shell.openPath(candidate.archive);
    if(error){shell.showItemInFolder(candidate.archive);return {state:'downloaded'};}
    return {state:'installer-handoff'};
  }
  snapshotWorker.close();managementWorker.close();
  const target=updateTarget();
  const token=randomUUID();
  const prepared=await worker('update-prepare',{archive:candidate.archive,sha256:candidate.asset.sha256,version:candidate.version,
    platform:process.platform,arch:process.arch,target,parentPid:process.pid,token,transition:candidate.transition});
  // Preserve selected data location even when an old local bundle carried it inside Resources.
  saveDataDir(dataDir);
  const log=fs.openSync(path.join(dataDir,'desktop-update.log'),'a',0o600);
  // A Windows process locks its cwd. Use a stable directory outside both the
  // installation being replaced and the transaction cleaned up on a later update.
  const child=spawn(prepared.helper,['update-apply','--data-dir',dataDir,'--plan',prepared.plan],{
    cwd:path.dirname(target),detached:true,windowsHide:true,stdio:['ignore',log,log],env:{...process.env,PYINSTALLER_RESET_ENVIRONMENT:'1'}});
  fs.closeSync(log);
  try{fs.writeFileSync(path.join(path.dirname(prepared.plan),'helper.json'),JSON.stringify({pid:child.pid}),{mode:0o600});}catch{}
  let spawnError;child.on('error',error=>{spawnError=error;});child.unref();
  const ready=path.join(path.dirname(prepared.plan),'ready.json'),end=Date.now()+15000;
  while(Date.now()<end){
    if(spawnError)throw spawnError;
    if(child.exitCode!==null)throw Error('无法启动应用更新进程。');
    let readyToken;
    try{readyToken=JSON.parse(fs.readFileSync(ready,'utf8')).token;}catch{}
    if(readyToken===token){
      updateQuitting=true;desktopEvents.close();snapshotPending?.catch(()=>{});snapshotWorker.close();
      // The verified helper owns gateway shutdown and the bundle swap. Do not
      // let a pending snapshot or cancellable quit hook block the handoff.
      app.exit(0);
      return;
    }
    await new Promise(resolve=>setTimeout(resolve,100));
  }
  throw Error('无法启动应用更新进程。');
}
function appearance(theme){
  if(theme!==undefined)saveAppearance(dataDir,theme);
  nativeTheme.themeSource=readAppearance(dataDir);
  return {theme:nativeTheme.themeSource};
}
function setupUpdater(){
  const updateDirectory=path.join(app.getPath('userData'),'updates');
  const updateTools=require('./features/updates/updater.cjs');
  startupCleanup.catch(()=>{});
  // Remove incomplete downloads left by a crash. Complete verified packages
  // remain available until the user explicitly deletes them.
  const packageName=require(path.join(root,'package.json')).name;
  const supported=app.isPackaged&&['codex-mobile-bridge-desktop','codex-mobile-bridge-test'].includes(packageName)&&['darwin','win32','linux'].includes(process.platform);
  const installSupported=supported&&packageName==='codex-mobile-bridge-desktop';
  updater=new Updater({current:app.getVersion(),key:fs.readFileSync(path.join(__dirname,'features/updates/update-public-key.pem')),
    fetch:cloudflared.electronFetch(net,allowedMirrorUrl),directory:updateDirectory,
    catalogueFetch:cloudflared.electronFetch(net,allowedCatalogueUrl),
    skipFile:path.join(app.getPath('userData'),'skipped-update.json'),format:process.platform==='linux'?(process.env.APPIMAGE?'AppImage':'deb'):'zip',
    supported,installSupported,onChange:()=>desktopEvents.publish('update'),
    preflight:process.platform==='win32'?async()=>{
      await startupCleanup;
      await updateTools.cleanDownloadStaging(updateDirectory);
      await worker('update-preflight',{target:updateTarget()});
    }:undefined,install:installUpdate});
  startupCleanup=updateTools.cleanDownloadStaging(updateDirectory);
  startupCleanup.catch(()=>{});
  if(installSupported){
    setTimeout(()=>updater.check(),5000).unref();
    setInterval(()=>updater.check(),6*60*60*1000).unref();
  }
}
function showWindow(){
  if(!window)createWindow();
  if(window.isMinimized())window.restore();
  window.show();window.focus();
  if(!updateManaged())showFileAccess(true);
}
function showFileAccess(automatic=false){
  fileAccess?.show({automatic}).catch(error=>{
    if(automatic)console.warn('File access guidance: ' + error.message);
    else dialog.showErrorBox(t('网关操作未完成'),t(error.message));
  });
}
function register(){
  const webEntries=new Map();
  ipcMain.handle('bridge:appearance',(event,theme)=>{authorize(event);return appearance(theme);});
  ipcMain.handle('bridge:cloud',async(event,payload)=>{
    authorize(event);
    const request=validateCloud(payload),requestedDirectory=request.dataDir;
    if(requestedDirectory!==undefined&&requestedDirectory!==dataDir)throw Error('网关资料目录已变化，请重新打开管理页。');
    delete request.dataDir;
    const profile=dataDir,revision=profileRevision;
    const entryKey=profile+'\0'+request.origin;
    if(request.action==='open-web'){
      const entry=webEntries.get(entryKey),current=await worker('cloud',{action:'status',...(request.profile_id?{profile_id:request.profile_id}:{})});
      if(profile!==dataDir||revision!==profileRevision||entry!==webEntries.get(entryKey)||entry?.profile!==profile||!webOpenAllowed(request,current,entry))throw Error('Cloud service: web_address_unavailable');
      return shell.openExternal(entry.webOrigin);
    }
    const result=await worker('cloud',request);
    if(profile!==dataDir||revision!==profileRevision)throw Error('网关资料目录已变化，请重新打开管理页。');
    if(request.action==='capabilities'){
      const value=await withWebAddressQR(result);
      if(profile!==dataDir||revision!==profileRevision)throw Error('网关资料目录已变化，请重新打开管理页。');
      webEntries.set(entryKey,{profile,origin:request.origin,webOrigin:advertisedWebOrigin(result)});
      return value;
    }
    if(request.action==='devices')for(const device of result.devices||[]){
      const code=device.pairing_code;
      if(typeof code==='string'&&/^bridge-pair:v1:[0-9a-f-]{36}:[0-9A-F]{64}:[0-9a-f]{32}$/.test(code)){
        device.pairing_image=(await pairingImage({url:code})).image;
      }
    }
    if(profile!==dataDir||revision!==profileRevision)throw Error('网关资料目录已变化，请重新打开管理页。');
    return result;
  });
  ipcMain.handle('bridge:check-update',(event,payload)=>{authorize(event);return updater.check({manual:true,channel:payload?.channel});});
  ipcMain.handle('bridge:skip-update',event=>{authorize(event);return updater.skip();});
  ipcMain.handle('bridge:update-versions',async(event,payload)=>{
    authorize(event);
    if(payload?.action==='list')return updater.listVersions();
    if(payload?.action!=='select')throw Error('更新版本请求无效。');
    if(updater.busy||updateStarting||updateConfirmation||cacheDeleting||updateManaged())throw Error('请等待当前操作完成后再更新。');
    return updater.selectVersion(payload.id);
  });
  ipcMain.handle('bridge:download-update',async(event,payload)=>{
    authorize(event);
    if(updater.busy||updateStarting||updateConfirmation||cacheDeleting||updateManaged())throw Error('请等待当前操作完成后再更新。');
    const candidateId=payload?.candidateId;
    if(!candidateId||updater.status().candidateId!==candidateId)throw Error('请先检查更新。');
    updateStarting=true;
    try{
      await startupCleanup;
      return await updater.download({candidateId});
    }finally{updateStarting=false;}
  });
  ipcMain.handle('bridge:update-cache',async(event,payload)=>{
    authorize(event);
    const inUse=()=>updater.busy||updateStarting||updateConfirmation||updateManaged();
    const listing=()=>updater.cacheStatus({inUse:inUse()||cacheDeleting});
    if(payload?.action==='list')return listing();
    if(payload?.action!=='delete')throw Error('更新缓存请求无效。');
    if(inUse()||cacheDeleting)throw Error('请等待应用更新完成后再删除缓存。');
    cacheDeleting=true;
    try{
      await startupCleanup;
      if(inUse())throw Error('请等待应用更新完成后再删除缓存。');
      const selection=updater.cacheSelection(payload.ids),size=selection.files.reduce((total,file)=>total+file.entry.size,0);
      const answer=await dialog.showMessageBox(window,{type:'warning',title:t('更新下载缓存'),message:t('确认删除所选缓存？'),
        detail:t('将删除 {count} 个更新包，释放 {size}。').replace('{count}',String(selection.files.length)).replace('{size}',`${(size/1024/1024).toFixed(2)} MB`),
        buttons:[t('取消'),t('删除所选缓存')],defaultId:0,cancelId:0,noLink:true});
      if(answer.response!==1)return {...updater.cacheStatus({inUse:inUse()}),cancelled:true};
      if(inUse())throw Error('请等待应用更新完成后再删除缓存。');
      const deleted=updater.deleteCache(selection);
      return {...updater.cacheStatus(),deleted};
    }finally{cacheDeleting=false;}
  });
  ipcMain.handle('bridge:install-update',async(event,payload)=>{
    authorize(event);
    if(updater.status().canInstall===false)throw Error('Test 版支持下载和缓存管理，请手动安装所选版本。');
    const blocked=()=>installPending||workerWrites||setupPending||cacheDeleting||updateManaged();
    if(blocked()||updateConfirmation||updateStarting)throw Error('请等待当前操作完成后再更新。');
    const value=updater.status(),candidateId=payload?.candidateId;
    if(!candidateId||value.candidateId!==candidateId)throw Error('请先检查更新。');
    updateStarting=true;
    try{
      if(value.requiresConfirmation){
        updateConfirmation=true;
        const choosing=value.intent==='switch-version',manual=process.platform==='linux'||value.manualInstall;
        const answer=await dialog.showMessageBox(window,{type:'warning',title:t('应用更新'),
          message:t(choosing?'确认切换到所选版本？':value.intent==='return-stable'?'确认返回稳定版？':'确认安装预览版？'),
          detail:`${value.current} → ${value.version}${value.assetName?'\n'+value.assetName:''}\n\n${t(choosing?(manual?'安装包校验后会备份网关配置，并交由系统安装器或你手动完成替换。旧版可能无法识别较新的配置功能；安装完成前，当前版本继续运行。':'切换版本会备份网关配置、替换当前应用并重启，继续使用现有资料。预览版可能存在未解决的问题。'):manual?(value.manualRelease?'此版本缺少签名的 Linux 更新包信息，将打开官方发布页供你手动下载。':'下载通过签名与摘要校验后，由系统安装器或你手动完成替换。安装完成前，当前版本继续运行。'):value.intent==='return-stable'?'返回稳定版会替换当前应用并重启。已保存的配置和登录会保留。':'预览版可能存在未解决的问题。安装会替换当前应用并重启。')}`,
          buttons:[t('取消'),t(choosing?(manual?'下载并打开安装包':'切换版本并重启'):manual?(value.manualRelease?'打开官方发布页':'下载所选版本'):value.intent==='return-stable'?'返回稳定版并重启':'安装预览版并重启')],defaultId:0,cancelId:0,noLink:true});
        if(answer.response!==1)return updater.status();
        if(blocked())throw Error('请等待当前操作完成后再更新。');
        await startupCleanup;
        if(blocked())throw Error('请等待当前操作完成后再更新。');
        return await updater.install({candidateId,confirmed:true});
      }
      await startupCleanup;
      if(blocked())throw Error('请等待当前操作完成后再更新。');
      return await updater.install({candidateId});
    }finally{updateConfirmation=false;updateStarting=false;}
  });
  ipcMain.handle('bridge:language',event=>{authorize(event);return language;});
  ipcMain.handle('bridge:cloud-status',async(event,directory)=>{
    authorize(event);
    const revision=profileRevision;
    if(directory!==dataDir)throw Error('网关资料目录已变化，请重新打开管理页。');
    const value=await worker('cloud-status');
    if(revision!==profileRevision)throw Error('网关资料目录已变化，请重新打开管理页。');
    return value;
  });
  ipcMain.handle('bridge:set-language',(event,value)=>{
    authorize(event);
    if(!['zh-CN','en'].includes(value))throw Error('Unsupported language');
    const directory=app.getPath('userData');fs.mkdirSync(directory,{recursive:true});
    publishLanguage(dataDir,value);
    fs.writeFileSync(path.join(directory,'language.json'),JSON.stringify({language:value}));
    language=value;const title=t('Codex 手机网关');if(window.getTitle()!==title)window.setTitle(title);tray?.relabel();return language;
  });
  const moduleActions=['auth-settings','startup-settings','notification-settings'];
  for(const action of [...moduleActions,'change-password','retry-password-start','snapshot','network-settings','save','start','stop','logs','test-notification','webhook-endpoint','network-adaptation','check-entry','tailscale-setup','devices','account', 'accounts', 'cli-access', 'harness', 'desktop-sessions','notification-watches', 'transfer-settings'])ipcMain.handle('bridge:'+action,async(event,payload,directory)=>{
    authorize(event);
    if((moduleActions.includes(action)||accountCommand(action,payload)||['save','transfer-settings','logs','test-notification','webhook-endpoint'].includes(action)||
        action==='devices'&&(directory!==undefined||payload?.action!=='list'))&&directory!==dataDir)
      throw Error('网关资料目录已变化，请重新打开管理页。');
    if(action==='save'&&(payload?.passwordChange||payload?.auth?.password))throw Error('请在登录验证中单独修改密码。');
    if(action==='desktop-sessions'&&payload?.action==='activate-zcode-desktop')throw Error('登录方式未通过验证');
    if(action==='desktop-sessions'&&payload?.action==='accounts'&&typeof payload.operation==='string'&&payload.operation.startsWith('login-')){
      if(updater?.busy)throw Error('正在更新应用，请稍候。');
      if(payload.provider==='zcode'){
        const service=officialService();
        try{
          const result=await service.enrollment(payload,async(ticket,name)=>{
            const choice=await dialog.showMessageBox(window,{type:'question',buttons:[t('取消'),t('切换到桌面端')],
              defaultId:0,cancelId:0,message:t('切换 ZCode 桌面账号？'),detail:name+'\n'+t('将打开或刷新 ZCode 窗口，请先保存草稿。官方远控账号保持不变。')});
            if(choice.response!==1)return {cancelled:true};
            if(service!==officialRemote||service.disposed||directory!==dataDir)throw Error('官方远控配置已变化，请刷新后重试');
            return worker(action,{action:'activate-zcode-desktop',ticket});
          });
          if(service!==officialRemote||service.disposed||directory!==dataDir)throw Error('官方远控配置已变化，请刷新后重试');
          return result;
        }catch(error){
          const safe=['登录方式未通过验证','登录已过期，请重新登录','请先完成或取消正在进行的登录','官方远控配置已变化，请刷新后重试',
            '请先在连接设置中保存本机官方远控链接','请先断开官方远控并关闭登录窗口','此账号下未找到链接对应的本机设备'];
          if(payload.operation==='login-desktop'){
            safe.push('请重新授权此账号以用于桌面端','请先启动网关，再切换 ZCode 桌面账号',
              '请先正常退出 ZCode，再切换桌面账号','无法核验 ZCode 的本机连接，请检查安装后重试',
              'ZCode 有任务运行或任务状态尚未确认，请稍后重试','ZCode 登录状态有变化，请刷新后重试',
              '此 ZCode 暂不支持桌面登录切换','切换未完成，已恢复原桌面登录');
            throw Error(safe.includes(error.message)?error.message:'未能核验桌面登录，请在 ZCode 中检查当前账号');
          }
          throw Error(safe.includes(error.message)?error.message:'官方远控账号操作失败，请重试');
        }
      }
      if(payload.operation==='login-open'){
        if(payload.provider!=='deepseek')throw Error('登录方式未通过验证');
        const result=await worker(action,payload);
        if(directory!==dataDir||typeof result?.url!=='string'||result.url.length>8192||
           !/^https:\/\/platform\.deepseek\.com\/dsh\/authorize(?:\?[^\\#\s]*)?$/.test(result.url))
          throw Error('登录方式未通过验证');
        try{await shell.openExternal(result.url);}catch{throw Error('无法打开登录页，请重试');}
        return {opened:true};
      }
    }
    if(action==='desktop-sessions'&&payload?.action?.startsWith('zcode-official-')){
      if(updater?.busy)throw Error('正在更新应用，请稍候。');
      const service=officialService();
      await service.start();
      if(service!==officialRemote||service.disposed)throw Error('网关资料目录已变化，请重新打开管理页。');
      if(payload.action==='zcode-official-state')return service.status();
      if(payload.action==='zcode-official-save')return service.save(payload.link);
      if(payload.action==='zcode-official-migrate')return service.migrateLogin();
      if(payload.action==='zcode-official-login')return service.login(payload.link);
      if(payload.action==='zcode-official-browser-login')return service.login(payload.link,{external:true});
      if(payload.action==='zcode-official-login-receipt')return service.completeLoginReceipt(payload.receipt);
      if(payload.action==='zcode-official-connect'){
        if(service.localLink(payload.link).url!==service.targetLink())throw Error('远控链接已变化，请先保存连接配置。');
        await worker('desktop-sessions',{action:'toggle-client',provider:'zcode',enabled:true,connectionMode:'official-remote'});
      }else if(payload.action==='zcode-official-disconnect'){
        await service.disconnect();
      }else if(payload.action==='zcode-official-forget'){
        return service.forget();
      }else if(payload.action==='zcode-official-local'){
        await service.disconnect();
        await worker('desktop-sessions',{action:'zcode-official',enabled:false});
      }else throw Error('未知官方远控操作');
      return service.status();
    }
    if(action==='accounts'){
      if(updater?.busy&&payload?.action!=='list')throw Error('正在更新应用，请稍候。');
      if(payload?.action==='scanAuth')throw Error('请通过文件选择器导入登录');
      if(payload?.action==='chooseAuthFile'){
        const revision=profileRevision;
        const result=await dialog.showOpenDialog(window,{properties:['openFile','showHiddenFiles'],filters:[{name:'Codex auth.json',extensions:['json']}]});
        if(profileRevision!==revision)throw Error('网关资料目录已变化，请重新打开管理页。');
        const entry=payload.entry||'desktop';
        if(result.canceled||!result.filePaths[0])return worker('accounts',{action:'list',entry});
        return worker('accounts',{action:'scanAuth',entry,source:result.filePaths[0]});
      }
      if(['openLogin','copyLoginCode','copyLoginLink'].includes(payload?.action)){
        const value=await worker('accounts',{action:'list',...(payload.entry?{entry:payload.entry}:{})});
        const login=value.enrollment;
        if(login?.phase!=='waiting'||!login.authUrl||(payload.loginId&&payload.loginId!==login.id))throw Error('登录已过期，请重新登录');
        const url=new URL(login.authUrl);
        if(url.protocol!=='https:'||url.username||url.password||url.port||!['auth.openai.com','chatgpt.com','auth0.openai.com'].includes(url.hostname))throw Error('登录已过期，请重新登录');
        if(payload.action==='copyLoginCode'){
          if(login.loginMethod!=='chatgptDeviceCode'||!/^[A-Za-z0-9-]{4,32}$/.test(login.userCode||''))throw Error('登录已过期，请重新登录');
          clipboard.writeText(login.userCode);
        }else if(payload.action==='copyLoginLink')clipboard.writeText(url.href);
        else await shell.openExternal(url.href);
        return value;
      }
    }
    if(action==='desktop-sessions'&&payload?.action==='copy-claude-workspace'){const value=await worker(action,{action:'status'});clipboard.writeText(value.claudeWorkspace);return {copied:true};}
    if(action==='desktop-sessions'&&payload?.action==='prepare-claude'){const value=await worker(action,payload);clipboard.writeText(value.script);delete value.script;return value;}
    if(['network-settings','change-password','retry-password-start'].includes(action)&&payload?.dataDir!==dataDir)throw Error('网关资料目录已变化，请重新打开管理页。');
    if(action==='notification-watches'&&payload?.action==='list'&&payload.dataDir!==undefined&&payload.dataDir!==dataDir)throw Error('网关资料目录已变化，请重新打开管理页。');
    if(action==='startup-settings'&&payload?.loginStartup!==undefined){
      loginStartup.validate(payload.loginStartup);
      if(payload.loginStartup)payload={...payload,autoStart:true};
    }
    try{
      const value=await worker(action,payload);
      if(action==='network-settings'&&value.applied&&payload.setting==='connection'){
        if(payload.value===null||payload.credential?.remember)delete connectionSecrets[payload.id];
        else if(payload.credential)connectionSecrets[payload.id]={...payload.credential.secrets};
      }
      if(action==='change-password'&&value.confirmation)return value;
      if(action==='startup-settings'){
        try{
          if(payload.loginStartup!==undefined)loginStartup.set(payload.loginStartup);
          value.loginStartup=loginStartup.status();
        }finally{desktopEvents.publish('snapshot');}
      }
      if(action==='snapshot')tray?.observe(value);
      if(['save','start','stop','webhook-endpoint','change-password','retry-password-start','auth-settings','notification-settings'].includes(action)||
          action==='notification-watches'&&payload?.action!=='list'||
          action==='network-adaptation'&&payload?.action==='set')desktopEvents.publish('snapshot');
      return value;
    }catch(error){if(error.validation)return {validationError:{message:error.message,...error.validation}};throw error;}
  });
  ipcMain.handle('bridge:tailscale-authorize',async(event,value)=>{
    authorize(event);
    let address;
    if(value?.draftPort!==undefined){
      address=(await worker('tailscale-setup',{draftPort:value.draftPort})).authUrl;
    }else{
      const current=await worker('snapshot');
      if(!current.preferences.connections.some(c=>c.id===value?.id&&c.accessMode==='tailscale'))throw Error('请选择 Tailscale 连接。');
      address=current.externalStatus?.[value.id]?.authUrl||(await worker('tailscale-setup',{id:value.id})).authUrl;
    }
    let url;try{url=new URL(address);}catch{throw Error('请在 Tailscale 客户端完成登录；启动入口后如需额外授权，会在这里提示。');}
    if(url.protocol!=='https:'||url.hostname!=='login.tailscale.com'||url.username||url.password||(url.port&&url.port!=='443'))throw Error('Tailscale 授权地址无效，请重新检测。');
    await shell.openExternal(url.href);return {message:'已打开 Tailscale 授权页面。'};
  });
  ipcMain.handle('bridge:read-credentials',async(event,value={})=>{
    authorize(event);
    if(value.channel==='login'){
      const revision=profileRevision;
      if(value.dataDir!==dataDir||!value.passwordRevision||Object.keys(value).length!==3)
        throw Error('设置已变化，请关闭后重新打开。');
      const result=await worker('read-credentials',value);
      if(revision!==profileRevision)throw Error('设置已变化，请关闭后重新打开。');
      return result;
    }
    if(value.id&&connectionSecrets[value.id])return {...connectionSecrets[value.id]};
    return worker('read-credentials',value);
  });
  ipcMain.handle('bridge:connection-credentials',async(event,value)=>{
    authorize(event);
    if(updater?.busy)throw Error('正在更新应用，请稍候。');
    const current=await worker('snapshot');
    if(!current.preferences.connections.some(c=>c.id===value?.id))throw Error('请先保存连接配置。');
    if(value.migrate===true){
      if(Object.keys(value).some(key=>!['id','migrate'].includes(key)))throw Error('连接凭据迁移格式不正确');
      const previous=connectionSecrets[value.id];
      const result=await worker('connection-credentials',{id:value.id,migrate:true});
      if(connectionSecrets[value.id]===previous)delete connectionSecrets[value.id];
      return result;
    }
    const secret=value.secrets;
    if(!secret||typeof secret!=='object'||Object.keys(secret).some(key=>!['password','passphrase','tunnelToken','clear'].includes(key)))throw Error('连接凭据格式不正确');
    for(const [key,text] of Object.entries(secret))if(key!=='clear'&&(typeof text!=='string'||text.length>16384||text.includes('\0')))throw Error('连接凭据格式不正确');
    if(secret.clear){await worker('connection-credentials',{id:value.id,secrets:{clear:true}});delete connectionSecrets[value.id];}
    else if(value.remember){await worker('connection-credentials',{id:value.id,secrets:secret});delete connectionSecrets[value.id];}
    else connectionSecrets[value.id]={...connectionSecrets[value.id],...secret};
    return {message:value.remember?'连接凭据已保存。':'连接凭据仅保留在本次 App 运行内存中。'};
  });
  ipcMain.handle('bridge:copy-server-diagnostics',async(event,value)=>{
    authorize(event);const result=await worker('server-setup',{id:value.id,action:'diagnostics',language:value.language});
    clipboard.writeText(result.prompt);return {message:value.language==='en'?'Read-only server inspection prompt copied.':'服务器只读检查 Prompt 已复制。'};
  });
  ipcMain.handle('bridge:server-setup',async(event,value)=>{
    authorize(event);
    if(!['host','trust','inspect'].includes(value?.action))throw Error('App 仅支持 SSH 连接检查；服务器安装与权限配置请手动完成。');
    if(updater?.busy)throw Error('正在更新应用，请稍候。');
    if(setupPending)throw Error('请等待服务器操作完成。');
    setupPending=true;
    try{
    if(value.action==='trust'){
      const current=await worker('server-setup',{id:value.id,action:'host'});
      if(current.fingerprint!==value.fingerprint)throw Error('主机指纹已变化，请重新检查。');
      const result=await dialog.showMessageBox(window,{type:'warning',buttons:[t('取消'),t('信任此服务器')],defaultId:0,cancelId:0,
        message:t(current.changed?'服务器主机指纹已改变':'首次连接此服务器'),
        detail:current.host+':'+current.port+'\n'+current.fingerprint+'\n'+t('请与服务器管理员或控制台中的主机指纹核对。')});
      if(result.response!==1)return {cancelled:true,message:t('未保存主机指纹。')};
    }
    return await worker('server-setup',{id:value.id,action:value.action,fingerprint:value.fingerprint,secrets:connectionSecrets[value.id]});
    }finally{setupPending=false;}
  });
  ipcMain.handle('bridge:install-cloudflared',async event=>{
    authorize(event);if(updater.busy)throw Error('正在更新应用，请稍候。');if(installPending)return installPending;
    installPending=(async()=>{
      if((await worker('snapshot')).runtime.running)throw Error('请先停止网关再安装 cloudflared。');
      return cloudflared.install({dataDir,fetch:cloudflared.electronFetch(net),onProgress:value=>{installStatus=value;desktopEvents.publish('cloudflared');}});
    })().catch(error=>{installStatus={state:'error',message:error.message};desktopEvents.publish('cloudflared');throw error;}).finally(()=>{installPending=null;});
    return installPending;
  });
  ipcMain.handle('bridge:check-cloudflared',async(event,value)=>{
    authorize(event);const snapshot=await worker('snapshot');
    const executable=typeof value==='string'&&value.trim()?value.trim():snapshot.preferences.cloudflared;
    if(!executable||!path.isAbsolute(executable))throw Error('未找到 cloudflared，请点击一键安装，或选择已下载的程序。');
    return {path:executable,version:await cloudflared.probe(executable)};
  });
  ipcMain.handle('bridge:pairing',async(event,payload)=>{
    authorize(event);
    const grant=await worker('pairing',payload);
    if(payload.action!=='create')return grant;
    try{return await pairingImage(payload.purpose==='history-transfer'?{...grant,url:grant.url+'&transfer=local'}:grant);}
    catch(error){await worker('pairing',{action:'revoke',id:grant.id});throw error;}
  });
  ipcMain.handle('bridge:export-deployment',async(event,payload)=>{
    authorize(event);
    const result=await dialog.showSaveDialog(window,{defaultPath:'Codex-deployment.zip',filters:[{name:payload?.language==='en'?'Deployment ZIP':'ZIP 部署包',extensions:['zip']}]});
    if(result.canceled)return null;
    const bundle=await worker('export-deployment',payload);
    fs.copyFileSync(bundle.path,result.filePath);
    return {message:payload?.language==='en'?'Deployment ZIP exported: '+result.filePath:'部署包已导出：'+result.filePath};
  });
  ipcMain.handle('bridge:copy-deployment',async(event,payload)=>{
    authorize(event);const bundle=await worker('deployment',payload);
    const english=payload?.language==='en';
    const manual=bundle.accessMode==='server';
    const intro=manual?(english?'Manual setup reference. Review the configuration; administrative commands must be run by the user.':'手动配置参考。请检查以下配置；涉及管理员权限的命令必须由用户自行执行。'):english?'Deploy Codex Mobile Bridge using the configuration below. Check existing services first; do not overwrite existing sites.':'请按以下配置帮我部署 Codex 手机网关的固定入口。先检查已有服务，不要覆盖已有站点。';
    const text=intro+'\n\n'+Object.entries(bundle.files).filter(([name])=>name!==(english?'部署说明.md':'DEPLOYMENT_EN.md')).map(([name,content])=>'--- '+name+' ---\n'+content).join('\n');
    clipboard.writeText(text);return {message:manual?(english?'Manual setup reference copied. Administrative steps must be performed by the user.':'手动配置参考已复制；管理员操作请由用户自行完成。'):english?'Deployment instructions and configuration copied. Paste them into your server or NAS Agent.':'部署说明与配置已复制，可粘贴给服务器或 NAS 上的 Agent。'};
  });
  ipcMain.handle('bridge:choose',async(event,kind)=>{
    authorize(event);
    if(!['folder','file','data','ssh-key'].includes(kind))throw Error('未知路径类型');
    const result=await dialog.showOpenDialog(window,kind==='ssh-key'?{defaultPath:path.join(app.getPath('home'),'.ssh'),properties:['openFile','showHiddenFiles']}:{properties:[kind==='file'?'openFile':'openDirectory']});
    if(result.canceled)return null;
    const selected=result.filePaths[0];
    if(kind==='data'){
      if(workerWrites)throw Error('请等待当前操作完成。');
      if(updater.busy)throw Error('正在更新应用，请稍候。');
      if(installPending)throw Error('正在安装 cloudflared，请完成后再切换数据目录。');
      if(setupPending)throw Error('请等待服务器操作完成。');
      installStatus={};connectionSecrets={};
      const changed=selected!==dataDir;
      if(changed){officialRemote?.dispose();officialRemote=null;}
      publishLanguage(selected,language);dataDir=selected;saveDataDir(dataDir);appearance();
      if(changed){
        profileRevision++;snapshotWorker.close();snapshotPending=null;lastSnapshot=null;
        tray?.observe(undefined);desktopEvents.follow(dataDir);restoreOfficialService();
      }
    }
    return selected;
  });
  ipcMain.handle('bridge:open',async(event,target)=>{
    authorize(event);
    if(target==='releases')return shell.openExternal('https://github.com/try2love/codex-mobile-bridge/releases');
    if(target==='project-home')return shell.openExternal('https://github.com/try2love/codex-mobile-bridge');
    if(target==='https://gemini-resets.com/zh-CN?ref=gh-codex-mobile-bridge'||
       typeof target==='string'&&/^https:\/\/x\.com\/[a-zA-Z0-9_]{1,15}\/status\/[0-9]{1,20}$/.test(target))return shell.openExternal(target);
    if(target==='project-issues')return shell.openExternal('https://github.com/try2love/codex-mobile-bridge/issues');
    if(target==='project-pulls')return shell.openExternal('https://github.com/try2love/codex-mobile-bridge/pulls');
    if(target==='cloud-server-source')return shell.openExternal('https://github.com/mc373906408/codex-mobile-bridge-server');
    if(target==='data')return shell.openPath(dataDir);
    if(target==='tailscale-download')return shell.openExternal('https://tailscale.com/download');
    if(target==='tailscale-help')return shell.openExternal('https://tailscale.com/docs/how-to/quickstart');
    if(target==='cloudflare-dashboard')return shell.openExternal('https://one.dash.cloudflare.com/');
    if(['setup-lan','setup-quick','setup-cloudflare','setup-server','setup-nas','setup-external','setup-tailscale'].includes(target))return shell.openExternal('https://try2love.github.io/codex-mobile-bridge/setup.html?lang='+(language==='en'?'en':'zh')+'#'+target.slice(6));
    if(target==='cloudflare-domain-help')return shell.openExternal('https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel/');
    if(target==='server-https-help')return shell.openExternal('https://caddyserver.com/docs/running');
    if(target==='server-ssh-help')return shell.openExternal('https://man.openbsd.org/sshd_config#AllowTcpForwarding');
    if(target==='cloudflare-help')return shell.openExternal('https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/downloads/');
    if(target==='ntfy-help')return shell.openExternal('https://docs.ntfy.sh/subscribe/phone/');
    if(target==='bark-help')return shell.openExternal('https://bark.day.app/#/tutorial');
    if(target==='pushplus-home')return shell.openExternal('https://www.pushplus.plus/uc-profile.html');
    if(target==='pushplus-verify')return shell.openExternal('https://www.pushplus.plus/center/real-auth?source=push');
    if(target==='pushplus-limits')return shell.openExternal('https://www.pushplus.plus/doc/guide/use.html');
    const snapshot=await worker('snapshot');
    if(target==='harness'){
      const state=await worker('harness',{action:'status'});
      if(!state.running||!snapshot.urls.length)throw Error('请先启动网关和 Harness');
      return shell.openExternal(new URL('/harness/',snapshot.urls[0]).href);
    }
    if(!snapshot.urls.includes(target)||!/^https?:\/\//.test(target))throw Error('地址不可用');
    await shell.openExternal(target);
  });
  ipcMain.handle('bridge:copy',async(event,target)=>{
    authorize(event);const snapshot=await worker('snapshot');
    const localPort=typeof target==='string'?/^http:\/\/127\.0\.0\.1:([1-9]\d{0,4})$/.exec(target):null;
    const localTarget=localPort&&Number(localPort[1])<=65535;
    if(!snapshot.urls.includes(target)&&!localTarget)throw Error('地址不可用');
    clipboard.writeText(target);
  });
}
async function acknowledgeUpdate(){
  if(!updateManaged())return;
  try{
    if(process.platform==='darwin')await restoreMacUpdate({handoff,env:process.env,pid:process.pid,worker,stillManaged:updateManaged});
    await worker('snapshot');
    if(updateManaged()&&handoff.dataDir===dataDir){
      fs.writeFileSync(path.join(handoff.transaction,'ack.json'),JSON.stringify({token:handoff.token,version:app.getVersion(),dataDir}),{mode:0o600,flag:'wx'});
    }
  }catch(error){
    // The previous updater also reads this file. Keep its rollback decision,
    // but retain the real startup failure instead of a silent ACK timeout.
    if(updateManaged())try{
      fs.appendFileSync(path.join(handoff.transaction,'new-app.log'),
        'Update startup failed: '+String(error?.message||error).slice(0,2000)+'\n',{mode:0o600});
    }catch{}
  }
}
function createWindow(hidden=false){
  window=new BrowserWindow({show:!hidden,width:1100,height:850,minWidth:820,minHeight:640,title:t('Codex 手机网关'),icon:iconTheme.windowIcon(),backgroundColor:'#f6f7f9',webPreferences:{preload:path.join(__dirname,'preload.cjs'),nodeIntegration:false,contextIsolation:true,sandbox:true}});
  // The native title is owned by the main process, including locale changes.
  window.on('page-title-updated',event=>event.preventDefault());
  window.webContents.setWindowOpenHandler(()=>({action:'deny'}));
  window.webContents.on('will-navigate',event=>event.preventDefault());
  window.webContents.once('did-finish-load',()=>{
    void acknowledgeUpdate();
    if(!hidden&&!updateManaged())showFileAccess(true);
  });
  window.loadFile(path.join(__dirname,'index.html'));
  window.on('close',event=>{if(tray&&!quitting){event.preventDefault();window.hide();}});
  window.on('closed',()=>{window=null;});
  return window;
}
let startupReady=false;
if(!app.requestSingleInstanceLock())app.quit();
else{
  // 仅在启动初始化完成且未进入退出流程时显示窗口，防止未就绪或启动失败时拉起半残界面
  app.on('second-instance',(_event,argv)=>{if(startupReady&&!quitting&&!loginStartup.hidden(argv))showWindow();});
  // 单元测试替身只实现 app.whenReady().then(...) 而未提供 .catch()，因此必须在 async 回调内部 try/catch 兜底；
  // 一旦启动关键路径抛错，显式弹窗并清理退出，避免单实例锁被无窗口僵尸进程长期占用
  app.whenReady().then(async()=>{
    try{
      language=normalize(app.getLocale());
      try{language=normalize(JSON.parse(fs.readFileSync(path.join(app.getPath('userData'),'language.json'),'utf8')).language);}catch{}
      dataDir=loadDataDir();publishLanguage(dataDir,language);appearance();
      setupUpdater();register();
      fileAccess=createFileAccess({app,dialog,shell,getWindow:()=>window,t});
      if(process.platform==='win32'){
        applicationIdentity=readApplicationIdentity({packaged:app.isPackaged,resources:process.resourcesPath,root});
        app.setAppUserModelId(applicationIdentity.appId);
      }
      const supportsTray=['win32','darwin'].includes(process.platform);
      const hidden=supportsTray&&loginStartup.hidden(process.argv,true);
      if(!updateManaged()){
        const options=localWorkerOptions();
        snapshotWorker.prepare(options);
        if(!hidden)managementWorker.prepare(options);
      }
      createWindow(hidden);
      if(supportsTray){
        tray=createTray({Tray,Menu,icon:iconTheme.trayIcon(),show:showWindow,worker,t,
          open:url=>shell.openExternal(url),copy:url=>clipboard.writeText(url),quit:()=>app.quit(),
          fileAccess:process.platform==='darwin'?()=>{showWindow();showFileAccess();}:undefined,
          onError:error=>{showWindow();dialog.showErrorBox(t('网关操作未完成'),t(error.message));}});
      }
      startupReady=true;
      desktopEvents.follow(dataDir);
      iconTheme.start();
      restoreOfficialService();
    }catch(error){
      startupReady=false;
      if(typeof console!=='undefined')console?.error?.(error);
      try{dialog?.showErrorBox?.(t('网关操作未完成'),t(error?.message||String(error)));}catch{}
      releaseTray();
      app.quit?.();
    }
  });
  app.on('before-quit',releaseTray);
  app.on('activate',()=>{if(startupReady&&!quitting)showWindow();});
  // Closing the controller leaves the gateway running for the phone.
  app.on('window-all-closed',()=>app.quit());
}
