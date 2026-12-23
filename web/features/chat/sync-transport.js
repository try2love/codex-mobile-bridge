'use strict';
const chatSyncVisible=()=>!globalThis.document?.hidden&&globalThis.window?.BridgeChatForeground!==false;
const chatSyncForeground=()=>chatSyncVisible()&&
  globalThis.window?.BridgePageLifecycle?.canRead()!==false&&
  (!!globalThis.window?.OfflineChatReader?.enabled||
    (globalThis.window?.BridgeHotOffline?.canReadOnline?.()??globalThis.navigator?.onLine!==false));
function chatSyncScope(provider,host,id,legacyScope){
  return window.BridgeChatSyncCache?.scope(provider,host,id,legacyScope)||'';
}
async function chatSyncWithin(lookup){
  let timer;
  try{return await Promise.race([lookup.catch(()=>null),new Promise(resolve=>{timer=setTimeout(()=>resolve(null),50);})]);}
  finally{clearTimeout(timer);}
}
async function chatSyncSaved(cache,scope,mode,params,source,legacyScope){
  const lookup=(async()=>{
    if(mode==='body'){
      const body=await cache.read(scope,mode,params);
      if(body?.version===params.version&&body.offset===params.offset&&Array.isArray(body.files))return {body};
      return null;
    }
    return {known:await cache.known(scope,mode,params,source,{legacyScope})};
  })();
  // Bound cache work for a manual read or a process not yet opened in this page.
  return chatSyncWithin(lookup);
}
async function readChatSync(target,mode,params={},source='manual',active=chatSyncForeground,signal){
  const reader=window.OfflineChatReader;
  const selected=source!=='prefetch'&&mode!=='watch'?{mode,source}:undefined;
  const note=label=>{if(selected)window.BridgeReadDiagnostics?.record(label,selected);return null;};
  const blocked=()=>note(signal?.aborted?'cancelled':target.authorized?.()===false?'unauthorized':'inactive');
  if(selected)note('read');
  const patch=mode==='body'&&params.fileIndex!==undefined;
  const fetchPage=async known=>{
    let scan='',restarted=false;
    while(!signal?.aborted&&active()&&(!target.authorized||target.authorized())){
      const query=new URLSearchParams({mode,...params});
      for(const [key,value] of known||[])query.append(key,value);
      if(scan)query.set('scan',scan);
      const value=await target.request(target.url+(target.url.includes('?')?'&':'?')+query,undefined,signal,target.authorized,false,selected);
      if(value)target.onTransfer?.(new TextEncoder().encode(JSON.stringify(value)).byteLength);
      if(patch){
        if(signal?.aborted||target.authorized?.()===false)return blocked();
        if(window.OfflineChatReader?.enabled)throw Error(BridgeI18n.t('此补丁尚未保存在离线记录中'));
        if(!active())return blocked();
      }
      if(!value?.pending)return value;
      note('scan');
      if(value.scanReset&&!restarted){scan='';restarted=true;continue;}
      if(!value.scan||value.scan===scan)throw Error(BridgeI18n.t('读取失败，点击重试'));
      scan=value.scan;
    }
    return blocked();
  };
  if(reader?.enabled){
    if(source!=='manual'||mode==='watch'||signal?.aborted||!active()||target.authorized?.()===false)return blocked();
    if(patch&&!reader.request)throw Error(BridgeI18n.t('此补丁尚未保存在离线记录中'));
    const query=new URLSearchParams({mode,...params});
    note('offline-read');
    return reader.request(target.url+(target.url.includes('?')?'&':'?')+query);
  }
  if(mode==='watch'){
    if(signal?.aborted||!active()||target.authorized&&!target.authorized())return null;
    const query=new URLSearchParams({mode,...params});
    return target.request(target.url+(target.url.includes('?')?'&':'?')+query,undefined,signal,target.authorized);
  }
  const cache=window.BridgeChatSyncCache;
  // File patches have their own cursor and storage. Keep normal body lookups,
  // validators and background prefetch away from this explicitly viewed file.
  if(patch){
    const validation=source==='manual'&&target.scope&&window.CodexBridgeNativeOffline&&cache?.onlineKnown?.(target.scope,mode,params,source);
    const wire=await fetchPage();
    if(validation&&!validation.skip&&wire&&active()&&target.authorized?.()!==false&&!signal?.aborted&&!window.OfflineChatReader?.enabled)
      void cache.write(target.scope,mode,params,wire,{source,validation,displayed:true}).catch(()=>{});
    return wire;
  }
  const independent=source!=='prefetch'&&cache?.onlineKnown;
  let known=independent&&target.scope?cache.onlineKnown(target.scope,mode,params,source):undefined;
  const saved=independent&&target.scope&&(mode==='body'||!window.CodexBridgeNativeOffline&&(source==='manual'||mode==='process'&&known.cold))
    ?await chatSyncSaved(cache,target.scope,mode,params,source,target.legacyScope):null;
  if(saved?.known)known=Object.assign(saved.known,{network:true,revision:known.revision,body:known.body});
  const cached=mode==='body'&&target.scope?(independent?saved?.body||known?.body:await cache?.read(target.scope,mode,params)):null;
  if(!active()||target.authorized&&!target.authorized())return blocked();
  if(mode==='body'&&cached?.version===params.version&&cached.offset===params.offset&&Array.isArray(cached.files)){
    const page=independent?cache.onlinePage(target.scope,mode,params,cached,known):cached;
    if(page&&!page.discarded)note('cache-hit');
    return page?.discarded?note('discarded'):page;
  }
  if(target.scope){
    if(!independent)known=await cache?.known(target.scope,mode,params,source,{legacyScope:target.legacyScope});
    if(known?.skip)return note('skipped');
  }
  if(!active())return blocked();
  let wire=await fetchPage(known);
  if(!wire)return null;
  // A body edit resets the server's chunk offset/version. Let the renderer
  // refresh its row, but never persist that reply against the old row preview.
  if(mode==='body'&&(wire.key!==params.key||wire.version!==params.version||wire.offset!==params.offset))return wire;
  // A network read can finish from the offline archive when its connection drops.
  if(window.OfflineChatReader?.enabled)return source==='manual'?wire:null;
  if(known?.probe){
    if(!active()||target.authorized&&!target.authorized())return blocked();
    const validation=known;
    known=independent?await chatSyncWithin(cache.afterProbe(known,wire)):await cache.afterProbe(known,wire);
    if(!known&&independent){
      if(validation.generation!==cache.generation||validation.epoch!==cache.epoch)return note('discarded');
      known=cache.onlineKnown(target.scope,mode,params,source);
    }
    if(!active())return blocked();
    if(!known||known.skip)return note('skipped');
    if(independent)Object.assign(known,{network:true,source:validation.source,nativeBinding:validation.nativeBinding});
    wire=await fetchPage(known);
    if(!wire)return null;
  }
  if(target.authorized&&!target.authorized())return note('unauthorized');
  // Owner/history discovery is not an authoritative empty conversation. Keep
  // the previous first screen in memory and on disk until real history arrives.
  if(mode==='recent'&&wire.index?.length===0&&(wire.session||wire.meta)?.loadingHistory)return wire;
  if(!target.scope||!cache)return wire;
  if(independent){
    let page=cache.onlinePage(target.scope,mode,params,wire,known);
    if(page?.discarded)return note('discarded');
    if(!page&&!window.CodexBridgeNativeOffline){
      const hydrated=await chatSyncWithin(cache.hydrateOnline(target.scope,wire,known));
      if(hydrated){known=hydrated;page=cache.onlinePage(target.scope,mode,params,wire,known);}
      if(page?.discarded)return note('discarded');
    }
    if(!page){
      wire=await fetchPage();
      if(!wire||!active()||target.authorized?.()===false)return null;
      page=cache.onlinePage(target.scope,mode,params,wire,known);
      if(page?.discarded)return note('discarded');
    }
    // Persistence is a separate lane. It cannot delay an authenticated response.
    // Persist the same resolved rows that were accepted for display. A delta or
    // not-modified reply alone cannot repair a missing native first page.
    const displayed=!!(page&&window.CodexBridgeNativeOffline);
    void cache.write(target.scope,mode,params,displayed?page:wire,{source,title:target.title,validation:known,displayed}).catch(()=>{});
    return page||wire;
  }
  const page=await cache.write(target.scope,mode,params,wire,{
    source,title:target.title,legacyScope:target.legacyScope,validation:known
  });
  if(page?.discarded)return note('discarded');
  if(page)return {...wire,...page,meta:wire.meta,session:wire.session};
  if(!wire.notModified&&!wire.unchanged?.length)return wire;
  if(source!=='manual'||!active())return null;
  // A cache record may have been evicted between conditional request and commit.
  const full=await fetchPage();
  if(!full)return null;
  if(target.authorized&&!target.authorized())return null;
  const written=await cache.write(target.scope,mode,params,full,{source,title:target.title,legacyScope:target.legacyScope,validation:known});
  return written?.discarded?note('discarded'):full;
}
function beginSelectedChatSync(target,active){
  const token=target.focusToken=Symbol();
  let removedTurns,cancelled=false;
  const cleared=event=>{
    const affected=event.detail?.turnsByScope?.[target.scope];
    if(affected?.length)removedTurns=affected;
  };
  if(target.scope)window.addEventListener('bridge-cache-cleared',cleared);
  const close=()=>{if(target.scope)window.removeEventListener('bridge-cache-cleared',cleared);};
  window.BridgeSyncPrefetch?.focus(target.scope,token);
  const valid=()=>!cancelled&&!removedTurns&&(!target.authorized||target.authorized());
  const promise=readChatSync(target,'recent',{},'manual',()=>valid()&&active()&&chatSyncForeground())
    .then(page=>({page}),error=>({error}));
  const cache=window.BridgeChatSyncCache,epoch=cache?.epoch,generation=cache?.generation;
  // An already authorized tab can read its local preview while loading the renderer.
  const mayPreview=()=>valid()&&chatSyncVisible()&&cache?.active(target.scope)&&cache.epoch===epoch&&
    cache.generation===generation;
  const preview=target.scope&&active()&&mayPreview()
    ?cache.localPreview(target.scope).catch(()=>null):null;
  return {
    promise,preview,mayPreview,close,get removedTurns(){return removedTurns;},
    valid,
    cancel(){cancelled=true;close();window.BridgeSyncPrefetch?.settled(target.scope,token);}
  };
}
async function prefetchChatSync(target){
  const active=target.active||chatSyncForeground;
  const page=await readChatSync(target,'recent',{turnLimit:2},'prefetch',active,target.signal);
  // Warm the two turns' visible replies, never their collapsed tool output.
  for(const row of page?.rows||[]){
    if(!active())break;
    if(!row.truncated||row.role!=='assistant'||row.phase==='commentary')continue;
    let offset=0;
    do{
      const body=await readChatSync(target,'body',{key:row.key,version:row.version,offset},'prefetch',active,target.signal);
      if(!body||body.key!==row.key||body.version!==row.version||body.offset!==offset||body.next!==null&&body.next<=offset)break;
      offset=body.next;
    }while(offset!==null&&active());
  }
  return page;
}
window.BridgeChatSync={visible:chatSyncVisible,foreground:chatSyncForeground,scope:chatSyncScope,read:readChatSync,begin:beginSelectedChatSync,prefetch:prefetchChatSync};
