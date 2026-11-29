'use strict';
const connectionSecretDraft=new Map();
let credentialMigrationBusy=false,credentialMigrationError='';
function renderCredentialMigration(){
  const pending=snapshot?.credentialMigrations||[];
  $('credential-migration').hidden=!pending.length&&!credentialMigrationBusy;
  $('credential-migration-text').textContent=t('部分连接仍使用旧凭据。迁移后可继续使用，无需重新配对。');
  $('credential-migration-state').textContent=credentialMigrationBusy?t('正在迁移凭据，请完成可能出现的 macOS 钥匙串授权。'):credentialMigrationError||t('点击后读取旧钥匙串并保存到当前网关，原凭据会保留。');
  const button=$('migrate-all-credentials');
  button.textContent=t(credentialMigrationBusy?'正在迁移…':'一键迁移凭据');
  button.disabled=dirty||busyActions.size>0||!pending.length;
  button.setAttribute('aria-busy',String(credentialMigrationBusy));
}
async function migrateAllCredentials(){
  if(dirty||busyActions.size||!(snapshot?.credentialMigrations||[]).length)return;
  const directory=snapshot.dataDir,key='migrate-all-credentials';
  credentialMigrationBusy=true;credentialMigrationError='';busyActions.add(key);updateDirty();
  try{
    const current=await api.snapshot();
    if(current.dataDir!==directory||snapshot?.dataDir!==directory)return;
    const ids=current.credentialMigrations||[];
    if(ids.some(id=>connectionSecretDraft.get(id)?.changed))throw Error(t('请先保存已填写的凭据，再迁移旧凭据。'));
    for(const id of ids){
      if(snapshot?.dataDir!==directory)return;
      await api.connectionCredentials({id,migrate:true});
      const draft=connectionSecretDraft.get(id);
      if(draft){draft.migrationRequired=false;draft.loaded=false;draft.revision++;}
    }
    feedback(t(current.runtime.running?'连接凭据已迁移。请重启网关以恢复相关连接。':'连接凭据已迁移。现在可以启动网关。'));
  }catch(error){
    if(snapshot?.dataDir===directory){credentialMigrationError=t(error.message.replace(/^Error invoking remote method '[^']+': (?:Error: )?/,''));feedback(credentialMigrationError,true);}
  }finally{
    try{const current=await api.snapshot();if(current.dataDir===directory&&snapshot?.dataDir===directory)render(current);}
    catch(error){if(snapshot?.dataDir===directory){credentialMigrationError=t(error.message);feedback(error.message,true);}}
    credentialMigrationBusy=false;busyActions.delete(key);updateDirty();
  }
}

function renderSecretField(row,key,label,card,note,action){
  let draft=connectionSecretDraft.get(row.id);
  if(!draft){draft={remember:true,secrets:{},changed:false,revision:0};connectionSecretDraft.set(row.id,draft);}
  const wrap=document.createElement('label'),caption=document.createElement('span'),input=document.createElement('input');
  caption.textContent=t(label);input.type='password';input.autocomplete='new-password';input.dataset.connectionSecret=key;
  input.id='connection-'+row.id+'-'+key;input.value=draft.secrets[key]||'';input.placeholder=t('尚未填写');input.disabled=busyActions.size>0;
  function markChanged(){draft.changed=true;draft.revision++;updateDirty();}
  input.oninput=()=>{draft.secrets[key]=input.value;markChanged();};wrap.append(caption,input);card.append(wrap);secretControl(input);
  const remember=document.createElement('label'),check=document.createElement('input'),text=document.createElement('span');remember.className='check';check.type='checkbox';check.checked=draft.remember;
  text.textContent=t('保存连接凭据，重启后自动连接');check.onchange=()=>{draft.remember=check.checked;markChanged();};remember.append(check,text);card.append(remember);
  if(!draft.loaded&&snapshot?.preferences.connections.some(c=>c.id===row.id)){
    draft.loaded=true;const revision=draft.revision;
    api.readCredentials({id:row.id}).then(values=>{
      if(connectionSecretDraft.get(row.id)!==draft||draft.changed||draft.revision!==revision)return;
      draft.migrationRequired=values.migrationRequired===true;
      draft.secrets=typeof values[key]==='string'?{[key]:values[key]}:{};
      if(draft.migrationRequired)renderConnectionEditor(row);
      const current=$(input.id);
      if(current)current.value=values[key]||'';
    }).catch(error=>{draft.loaded=false;feedback(error.message,true);});
  }
  note('取消勾选时，新凭据仅本次有效；旧凭据可通过下方按钮清除。');
  const actions=actionGroup(card);
  if(draft.migrationRequired)actions.append(action('迁移旧连接凭据','migrateCredentials',async()=>{if(draft.changed)throw Error(t('请先保存已填写的凭据，再迁移旧凭据。'));const result=await api.connectionCredentials({id:row.id,migrate:true});draft.migrationRequired=false;draft.loaded=false;draft.revision++;return result;}));
  actions.append(action('清除已保存凭据','clearCredentials',async()=>{const result=await api.connectionCredentials({id:row.id,secrets:{clear:true}});draft.secrets={};draft.changed=false;draft.migrationRequired=false;draft.revision++;return result;}));
}
