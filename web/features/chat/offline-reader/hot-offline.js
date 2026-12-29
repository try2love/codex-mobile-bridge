'use strict';
(() => {
  const reader=window.OfflineChatReader;
  if(!reader||reader.cold)return;
  let visit,opening,proof,retry,networkAvailable,health,routeRevision=0;
  const foreground=()=>!document.hidden&&window.BridgeChatForeground!==false;
  // A WebView can keep reporting offline after the phone has regained a route.
  // Only allow a read attempt. The gateway still validates the session and owner.
  const nativeNetwork=()=>networkAvailable??window.BridgeChatSyncCache?.nativeState?.networkAvailable;
  const nativeRoute=()=>!!window.CodexBridgeNativeOffline&&nativeNetwork()===true;
  const canReadOnline=()=>nativeNetwork()!==false&&(navigator.onLine!==false||nativeRoute());
  let stateCheck;
  function invalidateProbe(){routeRevision++;health=null;stateCheck=null;}
  function refreshReadState(){
    // Ask the same document's native port for a fresh observation. A tap,
    // focus event or visible document alone never grants foreground access.
    const bridge=window.CodexBridgeNativeOffline,owner=window.BridgeChatSyncCache?.owner;
    const visible=()=>!document.hidden&&window.BridgePageLifecycle?.canRead()!==false;
    if(!bridge?.request||!owner||!visible()||visit||(foreground()&&canReadOnline())||stateCheck?.owner===owner)return;
    const check=stateCheck={owner};
    const note=label=>window.BridgeReadDiagnostics?.record(label);
    note('state-check');
    void (async()=>{
      try{
        const value=await bridge.request({type:'state',gatewayId:owner.gatewayId,identity:owner.identity});
        if(stateCheck!==check||!visible()||visit||window.BridgeChatSyncCache?.owner!==owner||
           bridge!==window.CodexBridgeNativeOffline)return;
        if(value?.foreground!==true){note('inactive');return;}
        if(typeof value.networkAvailable==='boolean')networkAvailable=value.networkAvailable;
        window.BridgeChatForeground=true;
        note('state-confirmed');
        window.dispatchEvent(new CustomEvent('bridge-chat-foreground',{detail:{foreground:true}}));
      }catch{if(stateCheck===check)note('state-unavailable');}
      finally{if(stateCheck===check)stateCheck=null;}
    })();
  }

  function route(){return typeof browserNavigation==='undefined'?null:browserNavigation.read();}
  function timeline(selected){
    if(!selected)return null;
    return selected.provider==='codex'?chatTimeline:desktopSessions.syncTimeline;
  }
  function sessionPath(selected){
    if(selected.provider==='codex')return sessionUrl(selected.id,'sync',selected.host);
    return desktopSessions.path('sync',selected.id,selected.provider);
  }
  const query=(path,params)=>path+(path.includes('?')?'&':'?')+new URLSearchParams(params);
  const stillHere=v=>visit===v&&(v.preview||window.BridgeChatSyncCache?.owner===v.owner);
  function keepReadingLayout(selected){
    if(!selected)return;
    const codex=selected.provider==='codex';
    const form=codex?document.getElementById('composer'):desktopSessions.form;
    const notice=codex?document.getElementById('notice'):desktopSessions.notice;
    if(!form||!notice)return;
    const hidden=notice.hidden;
    notice.classList.add('offline-readonly-notice');
    const reconnect=codex?document.getElementById('reconnect'):null;
    const reconnectHidden=reconnect?.hidden;
    if(reconnect)reconnect.hidden=false;
    return (restoreNotice=true)=>{
      notice.classList.remove('offline-readonly-notice');
      if(restoreNotice){
        notice.hidden=hidden;
        if(reconnect)reconnect.hidden=reconnectHidden;
      }
    };
  }
  async function transport(v,action,fields){
    if(!stillHere(v))throw Error('Offline identity changed');
    if(action==='reconnect')return reconnect();
    if(action==='close'){window.BridgeNavigation?.back();return Promise.resolve({});}
    if(!v.native)throw Error('Offline history unavailable');
    const type={attachment:'transferAttachment',attachmentOpen:'transferAttachmentOpen',list:'list',session:'session'}[action];
    if(!type)throw Error('Offline history is read only');
    if(v.preview&&action==='list')return v.catalog;
    const value=await window.CodexBridgeNativeOffline.request({...fields,...(v.preview?{type:'preview',action:type}:{type}),gatewayId:v.owner.gatewayId,identity:v.owner.identity});
    if(!stillHere(v))throw Error('Offline identity changed');
    return value;
  }
  function finished(){
    clearTimeout(retry);retry=null;
    visit?.release?.();
    visit=null;reader.disableHot();
    document.dispatchEvent(new CustomEvent('bridge-hot-offline',{detail:{active:false}}));
  }
  function leaveLayout(){
    if(!visit?.release)return;
    visit.release(false);visit.release=null;
  }
  function schedule(){
    clearTimeout(retry);
    if(visit&&foreground()&&canReadOnline())
      retry=setTimeout(()=>{void reconnect().catch(()=>{});},8000);
  }
  async function enterOffline(){
    if(opening)return opening;
    if(visit)return true;
    const owner=window.BridgeChatSyncCache?.owner;
    if(!owner||document.getElementById('app')?.hidden!==false)return false;
    const v=visit={owner,native:!!window.CodexBridgeNativeOffline};
    const selected=route(),view=timeline(selected);
    v.route=selected;v.release=keepReadingLayout(selected);
    window.BridgeChatSyncCache.requireValidation();
    reader.enableHot((action,fields)=>transport(v,action,fields));
    view?.cancelWatch();
    document.dispatchEvent(new CustomEvent('bridge-hot-offline',{detail:{active:true}}));
    if(selected)reader.showStatus?.();
    if(!v.native){schedule();return true;}
    const start=async()=>{
      try{
        const list=await reader.refreshList();
        if(!stillHere(v))return false;
        let syncedAt;
        if(selected&&view?.syncTarget&&view===timeline(route())){
          const target=view.syncTarget;
          target.offline=true;
          // Prime offline pagination without replacing the messages already on screen.
          const page=await reader.request(query(sessionPath(selected),{mode:'recent'})).catch(()=>null);
          if(stillHere(v)&&view===timeline(route())){
            const before=page?.before||null,hasMore=!!before;
            v.original={view,before:view.before,hasMore:view.hasMore,offlineBefore:before};
            const anchor=view.capture(),following=view.following&&view.atBottom();
            view.before=before;view.hasMore=hasMore;view.retryCount=0;
            view.offlineGaps=!page||!!page.meta?.offlineGaps;
            if(view.sync){view.sync.before=before;view.sync.hasMore=hasMore;}
            view.historyStatus();
            view.following=following;view.restore(anchor,following);
            syncedAt=page?.meta?.offlineSync;
          }
        }
        if(!stillHere(v))return false;
        syncedAt??=(list.sessions||[]).reduce((latest,s)=>Math.max(latest,Number(s.syncedAt)||0),0);
        reader.showStatus?.(syncedAt);
        document.dispatchEvent(new CustomEvent('bridge-hot-offline',{detail:{active:true,syncedAt}}));
        schedule();return true;
      }catch{
        if(stillHere(v)){schedule();return true;}
        return false;
      }
    };
    opening=start().finally(()=>{opening=null;});
    return opening;
  }
  function gatewayResponds(owner){
    if(health?.owner===owner)return health.task;
    const controller=new AbortController(),deadline=setTimeout(()=>controller.abort(),3000);
    const check={owner},revision=routeRevision;
    check.task=api('/api/auth',undefined,controller.signal,()=>revision===routeRevision&&window.BridgeChatSyncCache?.owner===owner,true)
      .then(auth=>typeof auth.authenticated==='boolean'&&auth.online!==false)
      .catch(error=>error.status===401||error.status===403)
      .finally(()=>{clearTimeout(deadline);if(health===check)health=null;});
    health=check;
    return check.task;
  }
  async function fallback(path,body,signal,error){
    if(signal?.aborted)throw error;
    const owner=window.BridgeChatSyncCache?.owner;
    const gatewayError=[502,503,504,522,523,524,530].includes(error.status);
    if(!visit && owner && canReadOnline() && gatewayError && path!=='/api/auth'){
      const revision=routeRevision,reachable=await gatewayResponds(owner);
      if(signal?.aborted||revision!==routeRevision||window.BridgeChatSyncCache?.owner!==owner||reachable&&!visit)throw error;
    }
    if(gatewayError)window.BridgeMobileHandoff?.unreachable();
    if(!await enterOffline()||signal?.aborted||body!==undefined)throw error;
    return reader.request(path);
  }
  async function reconnect(){
    if(proof)return proof.promise;
    const v=visit;
    if(!v||!foreground()||window.BridgePageLifecycle?.canRead()===false)return false;
    const pending={abort:new AbortController()};proof=pending;
    const attempt=async()=>{
      const selected=route(),view=timeline(selected);
      const current=()=>proof===pending&&!pending.abort.signal.aborted&&stillHere(v)&&foreground()&&(v.preview||JSON.stringify(route())===JSON.stringify(selected));
      const abort=pending.abort,deadline=setTimeout(()=>abort.abort(),7000);
      try{
        const auth=await api('/api/auth',undefined,abort.signal,current,true);
        if(!current())return false;
        if(!auth.authenticated){finished();authLost(auth.authStatus);return false;}
        if(auth.online===false)return false;
        if(auth.sessionSync?.version!==1||auth.sessionSync.gatewayId!==v.owner.gatewayId||auth.sessionSync.identity!==v.owner.identity){
          const preview=v.preview;finished();if(preview)clearListSnapshot();showLogin();csrf=auth.csrf;await enter(auth);return false;
        }
        if(auth.csrf&&csrf!==auth.csrf){csrf=auth.csrf;window.BridgeUpdates?.bind(csrf,authLost,auth.updateTopics,auth.initialUpdates);}
        if(v.preview){
          finished();csrf=auth.csrf;await enter(auth);return true;
        }
        if(selected){
          const page=await api(query(sessionPath(selected),{mode:'recent',indexOnly:1,limit:1}),undefined,abort.signal,current,true);
          if(!current()||!Array.isArray(page.index))return false;
        }
        finished();
        if(view&&view===timeline(route())&&view.syncTarget){
          view.syncTarget.offline=false;
          view.offlineGaps=false;view.retryCount=0;
          // Online proof and reading the transcript are separate requests.
          // Once the archive is closed, even a failed body needs its watcher.
          const sameView=()=>!visit&&window.BridgeChatSyncCache.owner===v.owner&&!view.abort.signal.aborted&&
            view===timeline(route())&&view.syncTarget?.authorized?.()!==false;
          let merged=false,cursor;
          try{
            // Install the authorized listener alongside the read. Buffer its
            // first notification until the fresh page has been merged.
            if(auth.initialUpdates===1)view.sync?.prepareRecovery?.();
            const fresh=await view.syncRead('recent',{},'manual');
            if(!fresh||!sameView())return false;
            // The archive and the gateway issue different history cursors.
            // Restore the online boundary if the reader stayed in the original window.
            const original=v.original;
            const stayed=original?.view===view&&view.before===original.offlineBefore;
            view.before=stayed?original.before:fresh.before;
            view.hasMore=stayed?original.hasMore:fresh.hasMore;
            await view.mergeSyncRecent(fresh,'manual');
            merged=true;
            if(auth.initialUpdates===1)cursor=fresh.updateCursor;
          }finally{
            if(sameView()){
              if(!merged)view.readFeedback?.fail();
              if(!view.syncLoop)void view.syncUpdates();
            }
          }
          if(!sameView())return false;
          view.wakeSync?.(cursor);
        }else if(!selected){
          if(isCodexClient(clientNavigation.provider))await loadList(true);else await desktopSessions.refresh();
        }
        void window.BridgeOfflineComposer?.flush();
        return true;
      }catch{return false;}finally{clearTimeout(deadline);if(proof===pending&&visit===v)schedule();}
    };
    pending.promise=attempt().finally(()=>{if(proof===pending)proof=null;});
    return pending.promise;
  }
  function change(available,native=false){
    const wasOnline=canReadOnline();
    invalidateProbe();
    if(native)networkAvailable=available;
    if(!foreground()||window.BridgePageLifecycle?.canRead()===false)return;
    if(!available||!canReadOnline()){clearTimeout(retry);void enterOffline();}
    else if(visit)void reconnect();
    else if(!wasOnline)window.BridgeUpdates?.sync();
  }
  window.addEventListener('offline',async()=>{
    const owner=window.BridgeChatSyncCache?.owner;
    if(!owner||!nativeRoute())return change(false);
    if(visit||!foreground()||window.BridgePageLifecycle?.canRead()===false)return;
    // An offline event can arrive after the native route was restored.
    // Check that gateway only, without replaying the interrupted operation.
    const revision=routeRevision,reachable=await gatewayResponds(owner);
    if(!reachable&&revision===routeRevision&&foreground()&&window.BridgePageLifecycle?.canRead()!==false&&
       window.BridgeChatSyncCache?.owner===owner&&nativeRoute()&&navigator.onLine===false)void enterOffline();
  });
  window.addEventListener('online',()=>change(true));
  window.addEventListener('codexbridge-native-offline-state',event=>{
    const available=event.detail?.networkAvailable;
    if(typeof available==='boolean')change(available,true);
  });
  function resume(event){
    if(!foreground()){
      invalidateProbe();
      if(event.type!=='bridge-chat-foreground')refreshReadState();
      clearTimeout(retry);retry=null;
      const previous=proof;proof=null;previous?.abort.abort();return;
    }
    if(window.BridgePageLifecycle?.canRead()===false)return;
    if(!canReadOnline())void enterOffline();
    else if(visit)void reconnect();
  }
  document.addEventListener('visibilitychange',resume);
  for(const name of ['pagehide','bridge-channel-changed','beforeunload'])window.addEventListener(name,invalidateProbe);
  for(const name of ['bridge-chat-foreground','pageshow'])window.addEventListener(name,resume);
  document.addEventListener('bridge-auth-lost',()=>{if(visit)finished();});
  document.addEventListener('bridge-offline-leave',leaveLayout);
  document.addEventListener('bridge-chat-visible',()=>{
    if(visit?.release&&JSON.stringify(route())!==JSON.stringify(visit.route))leaveLayout();
  });
  const cloudOwnerKey='cloud-list-owner-v1';
  function cloudScope(owner){return owner?.version===1&&/^[a-f0-9]{32}$/.test(owner.gatewayId||'')&&/^[a-f0-9]{64}$/.test(owner.identity||'');}
  function rememberCloud(auth){
    if(!window.BridgeCloudWorkbench||!auth.authenticated||!cloudScope(auth.sessionSync))return;
    // Display metadata only. The live CSRF token and authenticated state are never saved.
    try{window.BridgeLocalStateStorage?.setItem(cloudOwnerKey,JSON.stringify({owner:{version:1,gatewayId:auth.sessionSync.gatewayId,identity:auth.sessionSync.identity},name:auth.computer?.name,lang:auth.uiLanguage}));}catch{}
  }
  function forgetCloud(){try{window.BridgeLocalStateStorage?.removeItem(cloudOwnerKey);}catch{}}
  function cloudCatalog(saved,archive){
    const rows=new Map((archive.sessions||[]).map(row=>[row.id,row])),storage=window.BridgeLocalStateStorage;
    const codex='codex-list-v1:'+saved.owner.identity+':',desktop='desktop-list-v1:'+saved.owner.identity+':'+encodeURIComponent(saved.owner.gatewayId)+':';
    for(let i=0;i<storage.length;i++){
      const key=storage.key(i);if(!key?.startsWith(codex)&&!key?.startsWith(desktop))continue;
      try{
        const snapshot=JSON.parse(storage.getItem(key));
        if(!Array.isArray(snapshot.rows)||snapshot.rows.length>200)continue;
        const provider=key.startsWith(codex)?JSON.parse(key.slice(codex.length))[4]||'codex':key.slice(desktop.length);
        for(const row of snapshot.rows){
          if(typeof row.id!=='string'||!row.id)continue;
          const id=JSON.stringify([provider,row.host||'local',row.id]);
          rows.set(id,{...row,id,syncedAt:rows.get(id)?.syncedAt||0});
        }
      }catch{}
    }
    return {...archive,name:saved.name||archive.name,lang:saved.lang||archive.lang,sessions:[...rows.values()],composerWritable:false};
  }
  async function startCloud(){
    if(!window.BridgeCloudWorkbench||!/(?:^|\s)BridgeMobile\/[\w.-]+-(?:Android|iOS|HarmonyOS)(?:\s|$)/.test(navigator.userAgent||''))return false;
    let saved;try{saved=JSON.parse(window.BridgeLocalStateStorage?.getItem(cloudOwnerKey)||'null');}catch{}
    if(!cloudScope(saved?.owner))return false;
    let stopped=false,wake,rendering;
    const ready=new Promise(resolve=>{
      let timer;
      const done=()=>{clearTimeout(timer);window.removeEventListener('codexbridge-native-offline-state',available);resolve();};
      const available=()=>{if(!document.hidden&&window.BridgeChatForeground&&window.CodexBridgeNativeOffline)done();};
      wake=done;timer=setTimeout(done,8000);
      window.addEventListener('codexbridge-native-offline-state',available);available();
    });
    const preview=ready.then(async()=>{
      if(stopped||document.hidden||!window.BridgeChatForeground||!window.CodexBridgeNativeOffline)return;
      const snapshot=cloudCatalog(saved,{});
      // A thread link needs the native catalog. A cached list only needs native owner validation.
      const snapshotOnly=!route()&&snapshot.sessions.length>0;
      const archive=await window.CodexBridgeNativeOffline.request({type:'preview',action:'list',snapshotOnly,gatewayId:saved.owner.gatewayId,identity:saved.owner.identity});
      if(stopped||!foreground()||!Array.isArray(archive?.sessions))return;
      const catalog=archive.sessions.length?cloudCatalog(saved,archive):snapshot;
      if(!catalog.sessions.length)return;
      const v=visit={owner:saved.owner,native:true,preview:true,catalog};
      reader.enableHot((action,fields)=>transport(v,action,fields));
      document.dispatchEvent(new CustomEvent('bridge-hot-offline',{detail:{active:true}}));
      const display=await reader.request('/api/auth');
      if(stopped||!foreground()||visit!==v){if(visit===v)finished();return;}
      rendering=enter({...display,sessionSync:saved.owner},{preview:true});
      await rendering;
    }).catch(()=>{});
    const abort=new AbortController(),deadline=setTimeout(()=>abort.abort(),30000);
    try{
      // Start the real connection concurrently; showing a cache must not cancel it.
      const auth=await api('/api/auth',undefined,abort.signal,()=>!stopped,true);
      stopped=true;wake();await rendering?.catch(()=>{});
      if(visit?.preview)finished();
      if(auth.authenticated&&(auth.sessionSync?.gatewayId!==saved.owner.gatewayId||auth.sessionSync?.identity!==saved.owner.identity)){clearListSnapshot();showLogin();}
      if(!auth.authenticated){authLost(auth.authStatus);return true;}
      csrf=auth.csrf;await enter(auth);return true;
    }catch(error){
      if(error.status===401||error.status===403){
        stopped=true;wake();await rendering?.catch(()=>{});
        if(visit?.preview){finished();showLogin();}
        throw error;
      }
      await preview;
      if(visit?.preview){schedule();return true;}
      throw error;
    }finally{stopped=true;wake();clearTimeout(deadline);}
  }
  window.BridgeHotOffline={canReadOnline,nativeNetwork,refreshReadState,fallback,reconnect,startCloud,rememberCloud,forgetCloud,get cloudPreview(){return visit?.preview===true;}};
})();
