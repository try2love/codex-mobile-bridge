'use strict';
const savedSecretValues=new Map();
let credentialDirectory='',credentialLoad,credentialRevision=0;
function secretControl(input){
  const wrap=document.createElement('div');wrap.className='secret-control';
  input.parentNode.insertBefore(wrap,input);wrap.append(input);
  const eye=document.createElement('button');eye.type='button';eye.className='secret-eye';
  eye.innerHTML='<svg viewBox="0 0 24 24" width="19" height="19" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/></svg>';
  function label(){
    const key=input.type==='password'?'显示凭据':'隐藏凭据';
    eye.dataset.i18nAriaLabel=eye.dataset.i18nTitle=key;
    eye.title=BridgeI18n.t(key);
    eye.setAttribute('aria-label',eye.title);
    eye.setAttribute('aria-pressed',String(input.type!=='password'));
  }
  eye.onclick=()=>{input.type=input.type==='password'?'text':'password';label();};label();wrap.append(eye);
}
function submittedSecret(id){return $(id).value===savedSecretValues.get(id)?'':$(id).value;}
async function loadSavedSecrets(){
  if(!api.readCredentials||!snapshot)return;
  if(credentialDirectory===snapshot.dataDir)return credentialLoad;
  const directory=snapshot.dataDir,revision=++credentialRevision;credentialDirectory=directory;
  const ids={'ntfy-token':'token','bark-key':'barkKey','pushplus-token':'pushplusToken'};
  const before=Object.fromEntries(Object.keys(ids).map(id=>[id,$(id).value]));
  credentialLoad=(async()=>{
    try{
      const values=await api.readCredentials({});
      if(revision!==credentialRevision||snapshot.dataDir!==directory)return;
      for(const [id,key] of Object.entries(ids)){
        const value=values[key]||'';
        savedSecretValues.set(id,value);
        if($(id).value===before[id])$(id).value=value;
      }
    }catch(error){
      if(revision!==credentialRevision||snapshot.dataDir!==directory)return;
      credentialDirectory='';
      feedback(error.message,true);
    }
  })();return credentialLoad;
}
function clearNotificationSecrets(){
  credentialRevision++;credentialDirectory='';credentialLoad=undefined;
  savedSecretValues.clear();
  for(const id of ['ntfy-token','bark-key','pushplus-token']){$(id).value='';$(id).type='password';}
}
function resetSecretFields(){
  clearNotificationSecrets();
  connectionSecretDraft.clear();
  connectionSetupState.clear();
}
