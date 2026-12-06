'use strict';
const fs=require('node:fs'),path=require('node:path');

// This records only whether guidance was shown, never an OS permission grant.
function createFileAccess({app,dialog,shell,getWindow,t=text=>text,platform=process.platform,execPath=process.execPath}){
  const enabled=platform==='darwin'&&app.isPackaged;
  let pending;
  function show({automatic=false}={}){
    if(!enabled)return Promise.resolve();
    if(pending)return pending;
    const marker=path.join(app.getPath('userData'),'file-access-guidance.json');
    if(automatic&&fs.existsSync(marker))return Promise.resolve();
    pending=(async()=>{
      const result=await dialog.showMessageBox(getWindow(),{type:'info',
        buttons:[t('打开系统设置'),t('稍后')],defaultId:0,cancelId:1,
        message:t('设置宿主机文件访问'),
        detail:t('浏览文件和选择新会话目录需要访问宿主机文件。你可以按需授权文件夹；如需跨目录访问，可在“隐私与安全性 → 完整磁盘访问权限”中添加并启用下方应用。授权后请在菜单栏选择“停止网关并退出”，再重新打开此应用。稍后也可从菜单栏的“文件访问权限…”重新打开。')+'\n\n'+path.resolve(execPath,'../../..')});
      if(result.response===0)await shell.openExternal('x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles');
      fs.mkdirSync(path.dirname(marker),{recursive:true});
      fs.writeFileSync(marker,JSON.stringify({version:1}),{mode:0o600});
    })().finally(()=>{pending=null;});
    return pending;
  }
  return {show};
}
module.exports={createFileAccess};
