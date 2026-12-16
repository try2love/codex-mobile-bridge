'use strict';

// Authenticated gateway storage joins origins; local/native storage remains an
// offline cache. Only committed display settings cross this boundary.
window.BridgeDisplayPreferences=(()=>{
  const fields={appearance:{local:'bridge-appearance',events:document,changed:'bridge-appearance-change',restored:'bridge-appearance-restored'},
    'composer-preferences':{local:'bridge-composer-preferences',events:window,changed:'bridge-composer-preferences-change',restored:'bridge-composer-preferences-restored'}};
  const identityKey='bridge-display-gateway',prefix='bridge-display-preferences:';
  let current=null,unsubscribe=null,lists=null;
  const object=value=>value&&typeof value==='object'&&!Array.isArray(value);
  function read(key){try{return JSON.parse(localStorage.getItem(key));}catch{return null;}}
  function write(key,value){try{localStorage.setItem(key,JSON.stringify(value));}catch{}}
  function persist(context){write(prefix+context.id,{values:context.values,pending:context.pending});}
  const sources={codex:['all','desktop','cli','ide','wsl'],claude:['all','code','cowork','cli'],antigravity:['all','app','cli','ide']};
  function listValue(key,item){
    const match=/^list-(source|mode):((?:codex|claude|deepseek)(?::[a-f0-9]{32})?|antigravity|zcode)$/.exec(key);
    if(!match||!object(item)||Object.keys(item).length!==1)return;
    const choices=match[1]==='mode'?['recent','project']:sources[match[2].split(':')[0]];
    if(choices?.includes(item.value))return item.value;
  }
  function getList(client,field){
    const key='list-'+field+':'+client;
    return listValue(key,lists?.pending[key]?.value||lists?.values[key]||lists?.legacy[key]);
  }
  function saveList(client,field,value){
    const key='list-'+field+':'+client;
    if(!lists||!listValue(key,{value}))return;
    if(lists.syncLists)lists.pending[key]={value:{value}};
    else {lists.values[key]={value};delete lists.pending[key];}
    persist(lists);
    if(lists.syncLists)void flush(lists);
  }
  function restoreLists(){document.dispatchEvent(new CustomEvent('bridge-session-lists-restored'));}
  function apply(key,value){
    const field=fields[key];write(field.local,value);
    field.events.dispatchEvent(new CustomEvent(field.restored,{detail:value}));
    // Keep the existing verified native/offline cache useful on the next launch.
    void window.BridgeMobileStorage?.request('write',key,value,true);
    if(key==='composer-preferences')void window.BridgeOfflineComposer?.savePreferences(value)?.catch(()=>{});
  }
  function receive(context,snapshot){
    if(current!==context||snapshot?.gatewayId!==context.id||!object(snapshot.values)||
      !Number.isSafeInteger(snapshot.revision)||snapshot.revision<context.revision)return false;
    context.revision=snapshot.revision;
    for(const key of Object.keys(fields)){
      const value=snapshot.values[key];
      if(!object(value)||context.pending[key])continue;
      const changed=JSON.stringify(context.values[key])!==JSON.stringify(value);
      context.values[key]=value;
      if(changed||!context.applied.has(key)){apply(key,value);context.applied.add(key);}
    }
    let changedLists=false;
    if(context.syncLists)for(const [key,item] of Object.entries(snapshot.values)){
      const value=listValue(key,item);
      if(!value||context.pending[key]||context.values[key]?.value===value)continue;
      context.values[key]={value};changedLists=true;
    }
    persist(context);
    if(changedLists)restoreLists();
    return true;
  }
  async function flush(context){
    if(current!==context||context.saving||!context.loaded||navigator.onLine===false)return;
    context.saving=true;
    try{
      while(current===context){
        const key=Object.keys(context.pending).find(key=>Object.hasOwn(fields,key)||
          (context.syncLists&&listValue(key,context.pending[key]?.value)));
        if(!key)break;
        const item=context.pending[key];
        const snapshot=await context.request('/api/display-preferences',{key,value:item.value,...(item.ifAbsent?{ifAbsent:true}:{})});
        if(current!==context||snapshot?.gatewayId!==context.id)break;
        if(context.pending[key]===item){delete context.pending[key];persist(context);}
        // Another entry may have saved after this POST but before its response.
        // Acknowledged edits must not remain queued or replace the newer state.
        if(!receive(context,snapshot))await refresh();
      }
    }catch{
      // Keep explicit offline edits durable. A later foreground/update reconnect
      // retries the same preference, never a message or a native operation.
    }finally{context.saving=false;}
  }
  async function refresh(){
    const context=current;
    if(!context||navigator.onLine===false)return;
    if(context.reading){context.dirty=true;return;}
    context.reading=true;
    try{
      const snapshot=await context.request('/api/display-preferences');
      if(!receive(context,snapshot))return;
      if(!context.loaded){
        context.loaded=true;
        if(context.syncLists)for(const [key,value] of Object.entries({...context.legacy,...context.values})){
          if(listValue(key,value)&&!snapshot.values[key]&&!context.pending[key])context.pending[key]={value,ifAbsent:true};
        }
        for(const key of Object.keys(fields)){
          if(object(snapshot.values[key])||context.pending[key])continue;
          const legacy=context.legacy[key]||await window.BridgeMobileStorage?.request('read',key);
          if(current!==context)return;
          if(object(legacy)&&!context.pending[key])context.pending[key]={value:legacy,ifAbsent:true};
        }
        persist(context);
      }
      await flush(context);
    }catch{return false;}finally{
      context.reading=false;
      if(current===context&&context.dirty){context.dirty=false;void refresh();}
    }
  }
  function suspend(){unsubscribe?.();unsubscribe=null;current=null;lists=null;}
  function bind(auth,request){
    const proof=auth?.authenticated&&auth.displayPreferences;
    if(!auth?.authenticated){suspend();return Promise.resolve();}
    const verified=proof?.version===1&&typeof proof.gatewayId==='string'&&!!proof.gatewayId;
    const id=verified?proof.gatewayId:auth.sessionSync?.gatewayId||auth.instanceId||'local';
    const sync=verified&&proof.sync===true,syncLists=sync&&proof.sessionLists===true;
    if(sync&&current?.id===id&&current.syncLists===syncLists){current.request=request;return refresh();}
    suspend();
    const previous=read(identityKey),cache=read(prefix+id);
    const context=lists={id,request,syncLists,values:object(cache?.values)?cache.values:{},
      pending:object(cache?.pending)?cache.pending:{},legacy:{},applied:new Set(),revision:-1,loaded:false,reading:false,saving:false};
    if(!previous||previous===id)for(const [field,old] of [['source','codex-source-filter'],['mode','list-mode']]){
      const key='list-'+field+':codex';
      try{
        const value=localStorage.getItem(old);
        if(listValue(key,{value}))context.legacy[key]={value};
      }catch{}
    }
    restoreLists();
    if(!sync){
      if(verified)write(identityKey,id);
      return Promise.resolve();
    }
    current=context;
    for(const [key,field] of Object.entries(fields)){
      // A new gateway on a reused origin must not inherit the previous one's UI.
      if(!previous||previous===context.id)context.legacy[key]=read(field.local);
      const value=context.pending[key]?.value||context.values[key];
      if(object(value)){apply(key,value);context.applied.add(key);}
      else if(previous&&previous!==context.id)apply(key,{});
    }
    write(identityKey,context.id);
    unsubscribe=window.BridgeUpdates?.listen({kind:'display-preferences'},refresh);
    return refresh();
  }
  for(const [key,field] of Object.entries(fields))field.events.addEventListener(field.changed,event=>{
    if(!current||!object(event.detail))return;
    current.pending[key]={value:structuredClone(event.detail)};persist(current);void flush(current);
  });
  for(const event of ['bridge-logged-out','bridge-auth-lost'])document.addEventListener(event,suspend);
  window.addEventListener('online',()=>void refresh());
  window.addEventListener('focus',()=>void refresh());
  document.addEventListener('visibilitychange',()=>{if(!document.hidden)void refresh();});
  document.addEventListener('bridge-mobile-storage',()=>{
    if(current)for(const [key,value] of Object.entries(current.values))if(Object.hasOwn(fields,key))void window.BridgeMobileStorage?.request('write',key,value,true);
  });
  return {bind,refresh,getList,saveList,active:()=>!!current};
})();
