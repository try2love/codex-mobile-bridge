'use strict';

// Sync pages have native order within one window. Rejoin windows by stable row
// identity so a changed process length cannot move older rows past a live turn.
function mergeChatSyncRows(loaded,incoming,{older=false,range=false}={}){
  const positions=new Map(loaded.map((row,index)=>[row.key,index]));
  const keys=new Set(incoming.map(row=>row.key));
  const retained=(start,end)=>loaded.slice(start,end).filter(row=>!keys.has(row.key));
  const merged=[];
  let boundary=0,pending=[];
  for(const row of incoming){
    const position=positions.get(row.key);
    if(position===undefined){pending.push(row);continue;}
    if(position>=boundary){
      merged.push(...retained(boundary,position));boundary=position+1;
    }
    merged.push(...pending,row);pending=[];
  }
  if(!boundary&&range&&loaded.length)return loaded;
  if(!boundary&&!older)merged.push(...loaded,...pending);
  else merged.push(...pending,...retained(boundary));
  // Archive pages and newly loaded native windows can have different numeric
  // positions. The explicit original-input marker is a stronger turn boundary;
  // never let a retained process precede it while history is being hydrated.
  const originals=new Map();
  for(const row of merged)if(row.turnId&&row.role==='user'&&row.originalQuestion===true&&row.interaction!=='response')
    originals.set(row.turnId,originals.has(row.turnId)?null:row);
  const ordered=[],seen=new Set();
  for(const row of merged){
    const original=originals.get(row.turnId);
    if(original&&!seen.has(row.turnId)){ordered.push(original);seen.add(row.turnId);}
    if(row!==original)ordered.push(row);
  }
  return ordered;
}

const chatSyncContextFields=['contextUsage','contextUsageStatus','lastPromptContextUsage'];

function chatSyncContextPreview(meta){
  return Object.fromEntries(chatSyncContextFields.filter(key=>Object.hasOwn(meta||{},key)).map(key=>[key,meta[key]]));
}

function carryChatSyncContext(current,previous){
  if(current.contextUsageStatus==='unsupported')return {...current,contextUsage:null};
  if(!previous||current.draftAccountIdentity&&previous.draftAccountIdentity&&current.draftAccountIdentity!==previous.draftAccountIdentity)return current;
  const next={...current};
  for(const key of chatSyncContextFields){
    if(key==='contextUsageStatus'&&current.contextUsage)continue;
    if(!Object.hasOwn(next,key)&&Object.hasOwn(previous,key))next[key]=previous[key];
  }
  if(next.contextUsageStatus==='unsupported')next.contextUsage=null;
  else if(!current.contextUsage&&previous.contextUsage&&(!Object.hasOwn(current,'contextUsage')||next.contextUsageStatus==='unavailable'||current.loadingHistory===true))
    next.contextUsage={...previous.contextUsage,cached:true};
  return next;
}

// Older gateways publish complete pages. Only batch version changes on
// already-running reply rows when the turn and control state are unchanged.
function chatOnlyReplyText(before,page){
  if(!before?.sourceVersion||!page.sourceVersion||!before.index?.length||page.index?.length!==before.index.length||
     page.reset||page.deleted?.length||page.requests?.length||page.meta?.requests?.length||page.session?.requests?.length)return false;
  let changed=false;
  for(let i=0;i<page.index.length;i++){
    const row=page.index[i],previous=before.index[i];
    if(row.key!==previous.key||row.turnId!==previous.turnId||row.turnStatus!==previous.turnStatus)return false;
    if(row.version===previous.version)continue;
    if(row.role!=='assistant'||!['inProgress','active'].includes(row.turnStatus))return false;
    changed=true;
  }
  if(!changed)return false;
  const controls=({rows,index,meta,version,sourceVersion,frame,baseFrame,notModified,unchanged,reusedBytes,updateCursor,warm,...rest})=>
    JSON.stringify([meta&&{...meta,sequence:undefined},rest]);
  return controls(before)===controls(page);
}

// A shorter first page can leave earlier turns in a retained range. Only
// coalesce its checks when a live reply or process actually advanced. A
// notification with an unchanged tail may describe an edit to an older turn.
function runningTailAdvanced(before,page){
  const prior=before?.index,next=page.index,last=prior?.at(-1);
  if(!last?.turnId||!['inProgress','active'].includes(last.turnStatus)||!next?.length||
     page.reset||page.deleted?.length||page.requests?.length||page.meta?.requests?.length||page.session?.requests?.length||
     before.draftAccountIdentity!==page.draftAccountIdentity)return false;
  const offset=prior.findIndex(row=>row.key===next[0].key);
  if(offset<0||prior.length-offset>next.length||offset&&(!page.hasMore||prior[offset-1].turnId===last.turnId))return false;
  let changed=false;
  for(let i=0;i<next.length;i++){
    const row=next[i],old=prior[i+offset];
    if(old&&(old.key!==row.key||old.turnId!==row.turnId||old.turnStatus!==row.turnStatus||old.role!==row.role))return false;
    if(old&&old.version===row.version)continue;
    if(row.turnId!==last.turnId||row.turnStatus!==last.turnStatus||row.role!=='assistant'&&row.kind!=='processPage')return false;
    changed=true;
  }
  return changed;
}

function chatTipRow(page){
  const row=page?.index?.at(-1),turn=page?.turns?.at(-1),descriptor=turn?.processes?.at(-1);
  if(!row?.turnId||!descriptor||row.kind!=='processPage'||row.turnStatus!=='inProgress'||row.sleep?.running||
     turn?.id!==row.turnId||turn?.status!=='inProgress'||descriptor?.key!==row.key||
     descriptor?.version!==row.version||descriptor.processCursor!==row.key||descriptor.sleep?.running||
     page.reset||page.deleted?.length||page.connected===false||[page,page.meta,page.session].some(state=>
       state?.requests?.length||state?.status==='waiting'||state?.loadingHistory))return;
  return row;
}

function cancelChatBackfill(group){
  const controller=group.loading?.backfill;
  if(!controller)return;
  group.loading=null;group.filling=null;
  controller.abort();
}

// 长轮询紧凑响应只带会话元数据：签名一致说明标题、状态、审批请求、上下文用量都没变，不必重画。
function chatSyncMetaSignature(page){
  return JSON.stringify([page?.version||null,page?.sourceVersion||null,page?.session||null,page?.meta||null,
    page?.draftAccountIdentity||null,page?.notificationRead||null]);
}

class ChatTimelineSync {
  // New transport code can be paired with an older cached renderer.
  static get adaptiveSync(){return 1;}
  constructor({target,initial,host}){
    Object.assign(this,{target,initial,host});
    this.earlyUpdates=initial?.watch;
    this.abort=host.abort;this.rows=[];this.turns=new Map();this.processes=new Map();this.files=new Map();this.ranges=new Map();
    this.clearRevision=0;this.bodyReads=new Map();this.previewBodies=new Map();
    this.onClear=event=>{
      const turns=event.detail?.turnsByScope?.[target.scope];
      if(turns?.length)this.invalidate(turns);
    };
    this.listeners=[];
    const listen=(node,type,handler)=>{
      if(!node?.addEventListener)return;
      node.addEventListener(type,handler);
      this.listeners.push(()=>node.removeEventListener(type,handler));
    };
    listen(window,'bridge-cache-cleared',this.onClear);
    listen(globalThis.document,'bridge-appearance-change',()=>{
      if(this.hideSteps())this.cancelBackfills();
      else this.restoreProcesses();
    });
    // Hold incremental tool and reply paints only during scrollbar drags.
    // Touch, message actions and incoming approvals remain immediate.
    listen(host.viewport,'pointerdown',event=>{
      if(event.target===host.viewport&&event.isPrimary!==false&&(event.button??0)===0&&event.offsetX>=host.viewport.clientWidth)this.dragging=true;
    });
    const release=()=>{
      if(!this.dragging)return;
      this.dragging=false;
      if(this.processDirty)this.paintProcess();
    };
    listen(window,'pointerup',release);
    listen(window,'pointercancel',release);
    listen(window,'blur',release);
    listen(window,'pointermove',event=>{if(event.buttons===0)release();});
    listen(host.viewport,'scroll',()=>{
      if(!this.rangeCheck||this.checkScroll)return;
      // Let the host distinguish a real scroll from a viewport being restored.
      this.checkScroll=true;
      window.requestAnimationFrame(()=>{
        this.checkScroll=false;
        if(this.rangeCheck&&this.watching()&&!host.following)void this.reconcile();
      });
    });
    listen(this.abort.signal,'abort',()=>this.cancelBackfills());
    listen(globalThis.document,'visibilitychange',()=>{
      if(document.hidden){this.dragging=false;this.processFrame=null;this.cancelBackfills();}
      else this.restoreProcesses();
    });
  }
  active(){return !this.disposed&&!this.abort.signal.aborted&&!this.pageHidden&&this.host.active()&&window.BridgeChatSync.foreground()&&this.target.authorized?.()!==false;}
  previewActive(){return !this.abort.signal.aborted&&!this.pageHidden&&this.host.active()&&window.BridgeChatSync.visible()&&this.target.authorized?.()!==false;}
  cancelBackfills(){for(const group of this.processes.values())cancelChatBackfill(group);}
  dispose(){
    this.disposed=true;this.cancelHeadRead?.();this.cancelBackfills();this.processQueue?.clear();this.processFrame=null;
    for(const remove of this.listeners.splice(0))remove();
    this.initial?.cancel();window.BridgeSyncPrefetch?.settled(this.target.scope,this.target.focusToken);this.cancelWatch();
  }
  unavailable(error){return [404,405,501].includes(error.status);}
  invalidate(turnIds){
    this.clearRevision++;this.replyDirty=false;
    this.cancelHistory();
    this.previewBodies?.clear();
    const removed=new Set(turnIds);
    this.rows=this.rows.filter(row=>!removed.has(row.turnId));
    for(const key of removed)this.turns.delete(key);
    for(const [key,group] of this.processes)if(removed.has(group.turnId)){cancelChatBackfill(group);this.processes.delete(key);}
    this.ranges.clear();this.deferred=null;this.recent=[];this.recentRange=null;this.version=null;
    this.needsRefill=true;this.hasMore=false;this.before=null;
    this.paint({history:true});this.host.syncNotice?.();
  }
  async read(mode,params={},source='manual',signal){
    const revision=this.clearRevision;
    // A repaint may replace a reply while its chunk is still being read. Share
    // only that ordinary body read, never file patches or cancellable requests.
    const key=mode==='body'&&params.fileIndex===undefined&&!signal&&this.active()
      ?JSON.stringify([revision,source,Object.entries(params).sort(([a],[b])=>a.localeCompare(b))]):null;
    if(key&&this.bodyReads.has(key))return this.bodyReads.get(key);
    const request=this.readPage(mode,params,source,signal,revision);
    if(!key)return request;
    this.bodyReads.set(key,request);
    try{return await request;}
    finally{this.bodyReads.delete(key);}
  }
  async readPage(mode,params,source,signal,revision){
    const active=()=>!signal?.aborted&&this.active()&&revision===this.clearRevision;
    try{
      const tip=mode==='recent'&&source==='live'&&window.BridgeChatSyncCache?.processTip&&this.offerTip();
      const read=()=>window.BridgeChatSync.read(this.target,mode,params,source,active,signal,undefined,tip);
      let page;
      try{page=await read();}
      catch(error){
        // A channel handoff retires requests, not the visible transcript.
        // Retry one passive read only while its original binding is active.
        if(!window.BridgePageLifecycle?.cancelled(error)||!active()||this.target.offline||
           window.OfflineChatReader?.enabled||mode==='recent'||mode==='watch')throw error;
        page=await read();
      }
      if(revision!==this.clearRevision)return null;
      if(page&&tip?.read)(this.tips??=new WeakMap()).set(page,tip);
      if(mode==='body'&&page&&page.version!==params.version&&this.active())
        throw Object.assign(Error(timelineText('消息内容已变化，请重试')),{code:'sync_cursor_changed'});
      return page;
    }catch(error){
      if(mode==='body'&&error.code==='sync_cursor_changed'&&active()){
        // An obsolete response cannot restart the newer reply's refresh.
        const matches=item=>item.key===params.key&&item.version===params.version;
        if(this.rows.some(matches)||[...this.processes.values()].some(group=>group.rows.some(matches))){
          this.resume();
          if(this.loop)error.refreshing=true;
        }
      }
      throw error;
    }
  }
  offerTip(){
    const row=chatTipRow(this.value);
    if(!row)return;
    const {key,turnId,version:base}=row,group=this.processes.get(key),rows=group?.rows,write=this.writeRevision;
    if(!rows?.length)return;
    const closed=group.closeRevision,filling=group.filling;
    // A backfill can replace overlapping cached pages even at the same length.
    // Only the 19 records offered for the 20-row append must stay identical.
    const tail=rows.slice(-19);
    const unchanged=()=>(group.rows===rows||filling&&group.rows.length>=rows.length)&&
      tail.every((step,i)=>group.rows.at(i-tail.length)===step);
    const current=()=>this.watching()&&!this.host.cached&&!this.deferred&&!this.needsRefill&&
      this.host.following!==false&&this.host.showProcess!==false&&this.host.viewport?.clientHeight!==0&&
      !this.host.pendingRequests&&this.acceptedWrite===write&&write===this.writeRevision&&
      this.value?.index?.at(-1)===row&&this.processes.get(key)===group&&unchanged()&&
      group.turnId===turnId&&group.cursor===key&&group.open&&group.closeRevision===closed&&group.runningWindow&&
      (!group.loading&&!group.filling||filling&&group.filling===filling&&group.loading?.backfill)&&
      !group.recovering&&!group.error&&!group.next&&
      group.loadedVersion===base&&group.version===base&&(!group.previous||rows.length>=19);
    if(current())return {key,turnId,group,base,current,lastOrder:rows.at(-1).order};
  }
  async start(source='manual'){
    const note=label=>window.BridgeReadDiagnostics?.record(label,{source,mode:'recent'});
    if(this.starting||this.abort.signal.aborted){note(this.starting?'busy':'cancelled');return this.starting;}
    this.host.readFeedback?.begin(source);
    const {scope}=this.target,initial=this.initial,revision=this.clearRevision,write=this.writeRevision;
    let wire=false;
    if(this.previewActive()&&scope&&(!this.value||(this.value.session||this.value.meta)?.loadingHistory)&&!this.rows.length){
      const preview=initial?.preview||window.BridgeChatSyncCache?.localPreview(scope);
      preview?.then(page=>{
        const current=this.value?.session||this.value?.meta;
        if(page&&!wire&&(!this.value||current?.loadingHistory)&&this.previewActive()&&revision===this.clearRevision&&(!initial?.preview||initial.mayPreview())){
          this.accept(page,{cached:true});this.recent=page.index||[];this.recentRange=page.range;
          void this.restorePreviewBodies(page);
        }
      }).catch(()=>{});
    }
    this.starting=(async()=>{
      if(!this.active()){
        note(this.target.authorized?.()===false?'unauthorized':'inactive');
        if(!this.disposed&&!this.pageHidden&&this.host.active()&&this.target.authorized?.()!==false&&!globalThis.document?.hidden){
          this.host.readFeedback?.fail();
          // On first open install the listener before asking the native port:
          // its answer may arrive before start() returns to the renderer.
          if(source==='manual'&&this.loop&&!this.target.offline)window.BridgeHotOffline?.refreshReadState?.();
        }
        return;
      }
      const receipt=initial?await initial.promise:null,result=initial?.valid()?receipt:null;
      initial?.close();this.initial=null;
      if(initial?.removedTurns&&!this.abort.signal.aborted){
        wire=true;this.invalidate(initial.removedTurns);
        // Opening the chat explicitly requests its first screen. Reconcile the
        // cleanup before reading it again with the current deletion revision.
        this.needsRefill=false;
      }
      // The early read can belong to a navigation abandoned before the
      // renderer subscribed. Only a surviving, authorized page may try again.
      if(result?.error&&!(window.BridgePageLifecycle?.cancelled(result.error)&&this.active()))throw result.error;
      const page=result?.page||await this.read('recent',{},source);
      if(write!==this.writeRevision)return;
      if(!page||!this.active()){
        note(!this.active()?'inactive':'no-page');
        if(this.previewActive()&&revision===this.clearRevision)this.host.readFeedback?.fail();
        return;
      }
      if(!Array.isArray(page.index))throw Object.assign(Error('Session sync is unavailable'),{status:404});
      wire=page.index.length>0||!(page.meta||page.session)?.loadingHistory;this.enabled=true;
      await this.mergeRecent(page,source);
    })().catch(error=>{if(this.previewActive()&&!window.BridgePageLifecycle?.cancelled(error))this.host.readFeedback?.fail();throw error;})
      .finally(()=>{this.starting=null;});
    return this.starting;
  }
  async restorePreviewBodies(page){
    const cache=window.BridgeChatSyncCache,revision=this.clearRevision;
    if(!cache?.previewBody||!window.BridgeChatReading)return;
    for(const row of page.rows||[]){
      if(row.role!=='assistant'||row.phase==='commentary'||!row.truncated)continue;
      const current=()=>this.previewActive()&&revision===this.clearRevision&&this.rows.some(item=>item.key===row.key&&item.version===row.version);
      if(!current())return;
      try{
        await window.BridgeChatReading.complete({row,current,read:offset=>cache.previewBody(this.target.scope,{key:row.key,version:row.version,offset}),
          onPart:(detail,part,repaint)=>{this.previewBodies.set(row.key,detail);if(repaint)this.paint({history:true});}});
      }catch{/* Missing local chunks are completed only after a fresh authorized page. */}
    }
  }
  async mergeRecent(page,source,verifiedEdit=false){
    const write=this.writeRevision;
    const index=page.index||[],recent=this.recent||[];
    const keys=new Set(index.map(row=>row.key));
    const changedAccount=this.value&&this.value.draftAccountIdentity!==page.draftAccountIdentity;
    const fresh=this.host.cached&&(index.length||!(page.session||page.meta)?.loadingHistory);
    // A rollback can make a previously paged turn the current one again.
    const gap=!this.host.cached&&recent.length&&index.length&&!recent.some(row=>keys.has(row.key))&&
      !this.rows.some(row=>keys.has(row.key));
    if(page.reset||page.deleted?.length)this.cancelHistory();
    let openProcesses,held;
    if(changedAccount){
      this.previewBodies?.clear();this.previewContext=null;this.deferred=null;this.value=null;
      this.clearWindow();this.recent=[];
    }else if(fresh||gap&&this.host.following){
      // Carry only read-only process text with a matching live summary.
      openProcesses=new Map([...this.processes].filter(([,group])=>group.open||group.preview)
        .map(([key,group])=>[key,{turnId:group.turnId,open:group.open,manualOpen:!!group.manualOpen,
          version:group.version,preview:fresh&&!page.reset&&!page.deleted?.length&&group.preview}]));
      if(!fresh&&!page.reset&&!page.deleted?.length)held=new Map(this.processes);
      this.clearWindow();this.recent=[];this.deferred=null;
    }else if(gap){
      // Keep the reader's anchor, never the old approval or send controls.
      this.deferred=page;
      this.accept(page,{controlsOnly:true});
      if(page.before)void this.joinHistory(page.before,source);
      else if(!this.host.pendingRequests)this.host.syncNotice?.();
      return;
    }
    if(this.recentRange&&recent.some(row=>!keys.has(row.key)))this.keepRange(this.recentRange);
    const batch=source==='live'&&!openProcesses&&!this.host.cached&&!this.deferred&&write===this.acceptedWrite&&
      (verifiedEdit||chatOnlyReplyText(this.value,page));
    this.acceptedWrite=write;this.deferred=null;this.joining=null;
    this.accept(page,{openProcesses,batch});this.recent=index;this.recentRange=page.range;
    if(index.length&&(!recent.length||fresh||gap||changedAccount))this.fillViewport(held);
  }
  async joinHistory(before,source){
    if(this.joining?.before===before)return;
    const ticket=this.joining={before},write=this.writeRevision;
    try{
      const bridge=await this.read('older',{before,limit:21},source),page=this.deferred;
      if(this.joining!==ticket)return;
      if(!bridge||!this.active()||page?.before!==before||write!==this.writeRevision||
         source==='live'&&!this.watching()||bridge.draftAccountIdentity&&bridge.draftAccountIdentity!==page.draftAccountIdentity){
        this.joining=null;return;
      }
      const keys=new Set(bridge.index?.map(row=>row.key));
      if(!this.rows.some(row=>keys.has(row.key))){
        if(!this.host.pendingRequests)this.host.syncNotice?.();
        return;
      }
      this.deferred=null;this.joining=null;
      this.accept(bridge,{history:true,range:true});this.keepRange(bridge.range);this.keepRange(this.recentRange);
      this.accept(page,{joined:true});this.recent=page.index;this.recentRange=page.range;
    }catch(error){
      if(this.joining!==ticket)return;
      this.joining=null;
      if(this.active()&&!this.host.pendingRequests&&!window.BridgePageLifecycle?.cancelled(error))this.host.syncNotice?.();
    }
  }
  clearWindow(){this.cancelBackfills();this.cancelHistory();this.processQueue?.clear();this.rows=[];this.turns.clear();this.processes.clear();this.files.clear();this.ranges.clear();this.recentRange=null;this.before=null;this.hasMore=false;}
  keepRange(range){if(range?.start&&range?.end)this.ranges.set(range.start,range);}
  // A bounded recent window may contain only the latest question. Show it
  // before asking for history, and never splice an unverified cached prefix.
  fillViewport(held){
    const {viewport}=this.host;
    if(!this.before||!this.hasMore||!this.host.following||!viewport?.clientHeight||!this.watching()||!window.requestAnimationFrame)return;
    const fill=this.fill={before:this.before};
    const run=async()=>{
      if(this.fill!==fill)return;
      if(this.liveProcessReads){fill.resume=()=>{fill.resume=null;window.requestAnimationFrame(run);};return;}
      if(this.processFrame){window.requestAnimationFrame(run);return;}
      try{
        // Fit short bubbles too, but never walk all history when rows are hidden.
        for(let n=0;n<3;n++){
          if(this.fill!==fill||this.older||!this.hasMore||!fill.before||this.before!==fill.before||
             !this.watching()||!this.host.following||this.host.cached||!viewport.clientHeight||
             viewport.scrollHeight>viewport.clientHeight+1)return;
          // Keep the last line at the same edge when the verified prefix arrives.
          if(viewport.style&&!viewport.style.alignContent){
            viewport.style.alignContent='safe end';
            fill.restore=()=>{if(viewport.style.alignContent==='safe end')viewport.style.alignContent='';};
          }
          await this.readOlder(fill.before,6,'live',held);
          if(this.before===fill.before||this.liveProcessReads)return;
          fill.before=this.before;
        }
      }catch(error){
        if(this.fill===fill&&this.watching()&&!window.BridgePageLifecycle?.cancelled(error))this.host.syncNotice?.();
      }finally{
        if(this.fill===fill){fill.restore?.();this.fill=null;}
      }
    };
    window.requestAnimationFrame(run);
  }
  // 长轮询到期且索引没变时的紧凑响应：只合并会话元数据，不动行、回合与分页游标；有变化才重画。
  applyMeta(page){
    if(!page||(!page.session&&!page.meta))return false;
    const signature=chatSyncMetaSignature(page);
    if(signature===this.metaSignature)return false;
    const field=page.session?'session':'meta';
    const meta=page[field]||{};
    const account=page.draftAccountIdentity,previous=this.value?.[field];
    const context=previous?.loadingHistory?carryChatSyncContext(previous,this.previewContext):previous||this.previewContext;
    const previousAccount=this.value?.draftAccountIdentity;
    const value={...this.value};
    for(const key of ['connected','notice','capabilities','maxRequestBytes','modelCatalogIdentity','draftAccountIdentity','version','meta','sourceVersion','notificationRead','readOnly'])
      if(Object.hasOwn(page,key))value[key]=page[key];
    value[field]=carryChatSyncContext(meta,account&&previousAccount&&account!==previousAccount?null:context);
    this.value=value;
    this.version=page.sourceVersion||this.version;
    this.metaSignature=signature;
    this.paint();
    return true;
  }
  async readOlder(before,limit,source='manual',held){
    const write=this.writeRevision;
    if(this.older&&this.older.before===before&&this.older.write===write)return this.older.request;
    const token=this.older={before,write};
    token.request=(async()=>{
      const page=await this.read('older',{before,limit},source);
      if(!page||!this.active()||this.older!==token||this.before!==before||write!==this.writeRevision||
         source==='live'&&!this.watching()||page.draftAccountIdentity&&page.draftAccountIdentity!==this.value?.draftAccountIdentity)return;
      // A fresh history page authenticates the exact process version. Reuse
      // only complete text groups, never attachment grants or tool actions.
      if(held&&!page.reset&&!page.deleted?.length)for(const turn of page.turns||[])for(const item of turn.processes||[]){
        const old=held.get(item.key);
        if(!item.version||old?.turnId!==turn.id||old.loadedVersion!==item.version||old.loading||old.previous||old.next||
           this.processes.has(item.key)||!old.rows.every(row=>row.role==='assistant'&&!row.attachments?.length&&
             !row.files?.length&&!row.source&&!row.interaction&&!row.toolName&&!row.activityType))continue;
        this.processes.set(item.key,{rows:old.rows,turnId:turn.id,loadedVersion:item.version,open:old.open,manualOpen:old.manualOpen});
      }
      this.accept(page,{history:true});this.keepRange(page.range);
    })();
    try{return await token.request;}
    finally{if(this.older===token)this.older=null;}
  }
  cancelHistory(){
    this.fill?.restore?.();this.fill=null;this.older=null;this.joining=null;this.cancelRangeCheck();
  }
  cancelRangeCheck(){
    if(this.rangeCheck)window.clearTimeout(this.rangeCheck.timer);
    this.rangeCheck=null;this.recheck=false;
  }
  async reconcile(defer=false){
    // A previously opened history range must not hold the update listener
    // while an approval arrives. Keep just one reader and discard stale pages.
    if(!this.ranges.size)return;
    if(defer&&this.host.following&&!this.recheck){
      const now=window.performance.now();
      const check=this.rangeCheck??={deadline:now+5000};
      window.clearTimeout(check.timer);
      if(now<check.deadline){
        check.timer=window.setTimeout(()=>{
          if(this.reading){check.timer=null;return;}
          void this.reconcile();
        },Math.min(1200,check.deadline-now));
        return;
      }
    }
    this.cancelRangeCheck();
    if(!this.watching())return;
    if(this.reconciling){this.recheck=true;return;}
    this.reconciling=true;
    try{
      for(const [key,range] of this.ranges){
        if(this.recheck||this.rangeCheck)break;
        const recent=this.recent,write=this.writeRevision;
        const page=await this.read('range',{start:range.start,end:range.end,limit:100},'live');
        if(!page||!this.watching())return;
        if(this.ranges.get(key)!==range||this.recent!==recent||this.writeRevision!==write)continue;
        this.accept(page,{history:true,range:true});
        if(page.reset)this.ranges.delete(key);
      }
    }catch(error){
      if(this.watching()&&!window.BridgePageLifecycle?.cancelled(error))this.host.syncNotice?.();
    }finally{
      this.reconciling=false;
      if(this.recheck)void this.reconcile();
    }
  }
  accept(page,{cached=false,history=false,range=false,joined=false,openProcesses,batch=false,controlsOnly=false}={}){
    const offer=this.tips?.get(page);
    const tip=offer&&offer.current()&&chatTipRow(page)?.version===offer.version?offer:null;
    if(offer)this.tips.delete(page);
    const pending=!cached&&!history&&page.index?.length===0&&(page.session||page.meta)?.loadingHistory;
    if(cached&&!history){
      const current=this.value?.session||this.value?.meta;
      if(!current||current.loadingHistory&&!current.contextUsage&&current.contextUsageStatus!=='unsupported'){
        this.previewContext=chatSyncContextPreview(page.session||page.meta);
        if(this.previewContext.contextUsage||this.previewContext.lastPromptContextUsage)
          this.host.renderCachedContext?.(this.previewContext);
      }
    }
    if(!cached&&!history){
      if(this.host.pendingRequests&&!this.host.following&&!page.meta?.requests?.length)this.host.syncNotice?.();
      const field=page.session?'session':'meta';
      const meta=page[field]||{};
      const account=page.draftAccountIdentity;
      const previous=this.value?.[field];
      const context=previous?.loadingHistory?carryChatSyncContext(previous,this.previewContext):previous||this.previewContext;
      const previousAccount=this.value?.draftAccountIdentity;
      this.value={...page,[field]:carryChatSyncContext(meta,account&&previousAccount&&account!==previousAccount?null:context)};
      this.version=page.sourceVersion||this.version;
      this.metaSignature=chatSyncMetaSignature(page);
    }
    if(controlsOnly){
      this.paint({cached:false});this.host.readFeedback?.finish();return;
    }
    const deleted=new Set(page.deleted||[]);
    // A local archive has its own range cursors. Its rows may still have the
    // same native identities, which are sufficient to preserve on-screen order.
    const input=(page.rows||[]).filter(row=>!deleted.has(row.key));
    if(this.target.offline||cached&&page.recordPage===1){
      // The local reader supplies process positions separately from its rows.
      const keys=new Set(input.map(row=>row.key));
      for(const turn of page.turns||[])for(const group of turn.processes||[]){
        if(!keys.has(group.key)&&!deleted.has(group.key)){
          input.push({...group,role:'activity',kind:'processPage',turnId:turn.id});keys.add(group.key);
        }
      }
      input.sort((a,b)=>a.order-b.order);
    }
    const prior=this.rows.filter(row=>!deleted.has(row.key));
    const priorKeys=new Set(prior.map(row=>row.key));
    const overlap=input.some(row=>priorKeys.has(row.key));
    this.rows=mergeChatSyncRows(prior,input,{older:history,range});
    const activeKeys=new Set(this.rows.map(row=>row.key));
    for(const [key,group] of this.processes)if(!activeKeys.has(key)){cancelChatBackfill(group);this.processes.delete(key);}
    for(const turn of page.turns||[]){
      const previous=this.turns.get(turn.id);
      if(!history||!previous){
        const unknown=turn.completionKnown===false||input.some(row=>row.turnId===turn.id&&row.turnCompletionKnown===false);
        // Reconcile retained process pages too. A previously open step can
        // still carry the old turn flag when only the head was refreshed.
        // Older connectors can spell the same running state "active".
        this.turns.set(turn.id,{...previous,...turn,...(turn.status==='active'?{status:'inProgress'}:{}),
          startedAt:turn.startedAt,completedAt:turn.completedAt,
          completionKnown:unknown?false:turn.completionKnown??(turn.status==='completed'?true:undefined)});
      }
      for(const descriptor of turn.processes||[]){
        if(!activeKeys.has(descriptor.key))continue;
        const group=this.processes.get(descriptor.key)||{rows:[],turnId:turn.id};
        const priorOpen=openProcesses?.get(descriptor.key);
        if(priorOpen&&priorOpen.turnId===turn.id){
          if(priorOpen.open){group.open=true;group.manualOpen=priorOpen.manualOpen;}
          if(priorOpen.version===descriptor.version)group.preview=priorOpen.preview;
        }
        if(cached)group.preview=page.previewProcesses?.get(descriptor.key);
        else if(group.version&&group.version!==descriptor.version)delete group.preview;
        // Range refresh does not supersede a process on the current recent page.
        if(!history||!group.cursor||!this.recent?.some(row=>row.key===descriptor.key)){
          group.cursor=descriptor.processCursor;
          group.version=descriptor.version;
        }
        if(!cached&&!history&&group.recovering&&group.recoveredAt!==(page.sourceVersion||descriptor.version)){
          group.recoveredAt=page.sourceVersion||descriptor.version;
          group.recovering=false;group.error=null;
        }
        this.processes.set(descriptor.key,group);
      }
    }
    for(const file of page.files||[])this.files.set(file.id,file);
    if(!pending&&!range&&!joined&&(history||!this.before||!overlap)){
      this.before=page.before;this.hasMore=!!page.hasMore;
    }
    // Consume the verified tail before projecting its new summary.
    // Rejected tips still use the normal asynchronous process read.
    if(tip&&!cached&&!pending)this.refreshRunning(tip);
    if(batch){
      this.replyDirty=true;this.paintProcess();
    }else{
      this.paint({cached:cached||!!pending&&!!this.host.cached,history});
      if(!history)window.BridgeReadDiagnostics?.record(cached?'preview':pending?'pending':page.index?.length?'render':'empty');
    }
    this.host.readFeedback?.contentChanged();
    if(pending)this.host.readFeedback?.pending?.();
    if(!cached&&!history&&!pending)this.host.readFeedback?.finish();
    if(!cached&&!pending){
      if(!tip)this.refreshRunning();
      for(const [key,group] of this.processes)if(group.open)this.queueProcess(key,group);
    }
  }
  project(cached=this.host.cached){
    const rows=[];
    const append=row=>{
      const body=this.previewBodies?.get(row.key);
      if(body&&body.version===row.version&&body.text.length>=(row.text||'').length)
        row={...row,text:body.text,truncated:body.next!==null||!cached&&!!row.truncated};
      const turn=this.turns.get(row.turnId);
      rows.push({...row,id:row.id??row.key,order:rows.length,truncated:row.truncated??row.hasDetail,
        turnStatus:turn?.status??row.turnStatus,turnStartedAt:turn?.startedAt??row.turnStartedAt,
        turnCompletedAt:turn?.status==='inProgress'?undefined:turn?.completedAt??row.turnCompletedAt,turnError:turn?.error??row.turnError,
        turnCompletionKnown:turn?.completionKnown??row.turnCompletionKnown});
    };
    for(const row of this.rows){
      if(row.kind!=='processPage'){append(row);continue;}
      const group=this.processes.get(row.key);
      if(!group)continue;
      const marker={...row,role:'activity',kind:'syncProcessPage',id:undefined,processKey:row.key};
      const filling=group.open&&!group.error&&(group.loading||group.filling)&&!!(group.previous||group.next);
      // A running turn is read newest-first. Keep the pager on the edge
      // being filled so it never displaces the last visible commentary.
      // A latest-page refresh can point back into rows we still display.
      // Revalidate those pages without inserting a line above the reader.
      const refreshing=filling&&group.previous&&group.rows.findIndex(step=>step.key===group.previous)>0;
      const earlier=!!group.previous&&!refreshing||group.error==='earlier';
      append({...marker,key:'process-earlier:'+row.key,pageDirection:'earlier',pageVisible:earlier,
        pageLoading:!!filling&&earlier,pageError:group.error==='earlier'});
      for(const step of group.preview||group.rows){
        // A newer summary may have ended the wait before the open page
        // catches up. Keep its readable body without reviving the old clock.
        if(step.sleep?.running&&group.loadedVersion!==group.version&&
           (row.sleep?.startedAt!==step.sleep.startedAt||row.sleep.durationMs!==step.sleep.durationMs))
          append({...step,sleep:{...step.sleep,running:false}});
        else append(step);
      }
      const laterError=!!group.error&&group.error!=='earlier';
      append({...marker,key:'process-later:'+row.key,pageDirection:'later',pageVisible:!!group.next||laterError,
        pageLoading:!!filling&&!earlier,pageError:laterError});
    }
    return rows;
  }
  paintProcess(){
    // Many tool cursors and reply fragments can advance within a single
    // frame. The host captures the reading anchor at paint time.
    this.processDirty=true;
    if(this.processFrame||this.dragging||!this.active())return;
    if(!window.requestAnimationFrame)return this.paint({process:true});
    const frame=this.processFrame={};
    window.requestAnimationFrame(()=>{
      if(frame!==this.processFrame)return;
      this.processFrame=null;
      if(!this.dragging&&this.active())this.paint({process:true});
    });
  }
  paint(options={}){
    const reply=this.replyDirty&&(options.process||options.history);
    if(reply)options={cached:false,history:false};
    this.processFrame=null;this.processDirty=false;this.replyDirty=false;
    this.host.renderSync({rows:this.project(options.cached),files:[...this.files.values()],before:this.before,hasMore:this.hasMore,value:this.value,...options});
    if(reply)window.BridgeReadDiagnostics?.record('render');
  }
  hideSteps(){
    const settings=globalThis.document?.documentElement?.dataset;
    return settings?.showProcess==='false'&&settings.showReasoning==='false';
  }
  refreshRunning(tip){
    const background=[];
    for(const [key,group] of this.processes){
      const turn=this.turns.get(group.turnId),status=turn?.completionKnown===false&&turn.status==='completed'?undefined:turn?.status;
      // A disclosure from the rendered turn wins over the live-page default.
      if(group.open===false&&(status==='inProgress'||status==='completed'||chatTurnStopped(status)))continue;
      if(status==='inProgress')group.open=true;
      if(this.hideSteps())continue;
      if((status==='inProgress'||chatTurnStopped(status)&&group.runningWindow)&&group.loadedVersion!==group.version){
        const joined=status==='inProgress'&&tip?.group===group&&tip.version===group.version&&
          group.loadedVersion===tip.base&&this.watching()&&tip.read({key:group.cursor,after:'latest'});
        if(joined){
          // A disjoint tail introduces a new gap. Fill from its first key
          // after painting. Contiguous appends keep the existing backfill.
          if(joined.rows[0].order>group.rows.at(-1).order+1){
            cancelChatBackfill(group);
            group.previous=joined.previous;
          }
          group.rows=mergeChatSyncRows(group.rows,joined.rows);
          group.loadedVersion=group.version;
          if(group.loading?.backfill)group.loading.version=group.version;
        }else this.readProcess(key,'recent',this.target.offline?'manual':'live');
      }else if(status!=='inProgress'&&!group.loadedVersion&&(!this.host.compact||status!=='completed'||!this.rows.some(row=>
        row.turnId===group.turnId&&chatFinalAnswer(row)))){
        background.push([key,group]);
      }
    }
    for(const [key,group] of background)this.queueProcess(key,group);
  }
  queueProcess(key,group){
    if(this.hideSteps()||group.open===false||group.error||group.filling||group.loading)return;
    if(group.manualOpen||this.turns.get(group.turnId)?.status==='inProgress'){
      this.processQueue?.delete(key);
      void this.fillProcess(key);
      return;
    }
    if(group.loadedVersion===group.version&&!group.previous&&!group.next)return;
    (this.processQueue??=new Map()).set(key,group);
    this.drainProcesses();
  }
  restoreProcesses(){
    if(!this.active())return;
    if(this.processDirty)this.paintProcess();
    if(this.host.cached&&!this.target.offline)return;
    for(const [key,group] of this.processes){
      if(group.open&&(group.loadedVersion!==group.version||group.previous||group.next))this.queueProcess(key,group);
    }
    this.drainProcesses();
  }
  drainProcesses(){
    if(this.liveProcessReads||!this.active()||this.hideSteps())return;
    while(this.processQueue?.size&&(this.backgroundReads||0)<2){
      const [key,group]=this.processQueue.entries().next().value;
      this.processQueue.delete(key);
      if(this.processes.get(key)!==group||group.open===false||group.loading||group.filling||group.error)continue;
      this.backgroundReads=(this.backgroundReads||0)+1;
      const pending=group.open?this.fillProcess(key):this.readProcess(key,'recent','manual');
      Promise.resolve(pending).finally(()=>{this.backgroundReads--;this.drainProcesses();});
    }
  }
  async readProcess(key,direction,source='manual'){
    const group=this.processes.get(key);
    if(!group?.cursor||group.recovering&&group.error||this.host.cached&&!this.target.offline||!this.active())return;
    // Only supersede an automatic older page whose version can no longer
    // be applied. A slow connection must not put it ahead of the live tail.
    if(source==='live'&&direction==='recent'&&group.loading?.version!==group.version)cancelChatBackfill(group);
    if(group.loading)return;
    const version=group.version,backfill=direction==='earlier'&&group.runningWindow&&group.filling&&!this.target.offline;
    const loading=group.loading={version,backfill:backfill?new AbortController():null};
    const status=this.turns.get(group.turnId)?.status;
    const live=direction==='recent'&&status==='inProgress';
    if(live)this.liveProcessReads=(this.liveProcessReads||0)+1;
    const query={key:group.cursor,...(direction==='earlier'?{before:group.previous}:direction==='later'?{after:group.next}:
      status==='inProgress'||chatTurnStopped(status)&&group.runningWindow?{after:'latest'}:{})};
    // Leave the latest window small. Earlier pages follow the server's
    // cursor even when its byte budget or an older gateway returns less.
    if(backfill)query.limit=80;
    try{
      const page=await this.read('process',query,source,loading.backfill?.signal);
      if(!page||!this.active()||group.loading!==loading||group.version!==loading.version||this.processes.get(key)!==group)return;
      const deleted=new Set(page.deleted||[]);
      let incoming=page.rows||[];
      delete group.preview;
      if(this.target.offline){
        const retained=new Map(group.rows.map(row=>[row.key,row]));
        incoming=incoming.map(row=>{
          const current=retained.get(row.key);
          return current&&current.version!==row.version?current:row;
        });
      }
      // A refreshed live tail often starts inside the loaded window. Keep
      // its older cursor on the true edge, not inside already visible rows.
      const first=incoming[0];
      const overlaps=direction==='recent'&&Number.isSafeInteger(first?.order)&&page.previous===first.key&&group.rows.some(
        row=>row.key===first.key&&row.order===first.order&&!deleted.has(row.key));
      group.rows=mergeChatSyncRows(group.rows.filter(row=>!deleted.has(row.key)),incoming,{older:direction==='earlier'});
      if(direction==='earlier'||direction==='recent'&&!overlaps)group.previous=page.previous;
      if(direction==='recent'||direction==='later')group.next=page.next;
      for(const file of page.files||[])this.files.set(file.id,file);
      group.loadedVersion=loading.version;group.runningWindow||=query.after==='latest';group.error=null;
      this.paintProcess();
    }catch(error){
      if(this.active()&&group.loading===loading&&group.version===loading.version&&this.processes.get(key)===group){
        if(window.BridgePageLifecycle?.cancelled(error)){loading.cancelled=true;return;}
        group.error=direction;
        if(error.code==='sync_cursor_changed'){
          group.previous=null;group.next=null;group.loadedVersion=null;group.recovering=true;
          if(group.recoveredAt!==(this.version||group.version)){
            this.resume();
          }
        }
        this.paintProcess();
      }
    }finally{
      if(group.loading===loading){
        group.loading=null;
        if(!loading.cancelled&&this.processes.get(key)===group&&group.open&&!group.filling&&!group.error)this.queueProcess(key,group);
      }
      if(live&&--this.liveProcessReads===0){
        this.fill?.resume?.();
        this.drainProcesses();
      }
    }
  }
  async fillProcess(key){
    const group=this.processes.get(key);
    if(!group||group.filling||group.loading||group.error)return;
    const filling=group.filling={};
    try{
      while(group.open&&group.filling===filling&&this.processes.get(key)===group&&this.active()&&!this.hideSteps()&&(!this.host.cached||this.target.offline)){
        const direction=group.loadedVersion!==group.version?'recent':group.previous?'earlier':group.next?'later':null;
        if(!direction||group.error||group.loading)break;
        // The newest 20 and one 80-step page cover the automatic window.
        // Finish gaps and a short last page. Keep deeper history on its pager.
        if(direction!=='recent'&&!group.manualOpen&&!this.target.offline&&group.rows.length>=100&&
           (direction==='later'||group.previous===group.rows[0].key&&group.rows[0].order>=20))break;
        const version=group.version,before=JSON.stringify([group.loadedVersion,group.previous,group.next]);
        const follow=group.runningWindow&&!group.manualOpen&&!this.target.offline;
        await this.readProcess(key,direction,follow?'live':'manual');
        if(group.version!==version)continue; // An invalidated page did not satisfy the newer live read.
        if(before===JSON.stringify([group.loadedVersion,group.previous,group.next]))break;
      }
    }finally{if(group.filling===filling)group.filling=null;}
  }
  processAction(key,direction){const group=this.processes.get(key);if(group){group.open=true;group.recovering=false;group.recoveredAt=null;this.readProcess(key,group.error||direction);}}
  disclosure(turnId,open,manual=true){
    for(const [key,group] of this.processes){
      if(group.turnId!==turnId)continue;
      group.open=open;
      if(manual)group.manualOpen=open;
      if(!open){cancelChatBackfill(group);group.filling=null;group.manualOpen=false;group.closeRevision=(group.closeRevision||0)+1;this.processQueue?.delete(key);}
      // Closing a turn preserves its loaded rows, nested disclosures and scroll.
      // Their version is reconciled when the user opens the process again.
      if(open)this.queueProcess(key,group);
    }
  }
  latest(){
    if(this.needsRefill){
      this.needsRefill=false;
      this.start('manual').catch(error=>{if(this.active()){this.needsRefill=true;this.host.syncNotice?.();if(!window.BridgePageLifecycle?.cancelled(error))this.host.status(error.message);}});
    }
    if(this.deferred&&this.active()){
      const page=this.deferred;this.deferred=null;this.clearWindow();this.accept(page);
      this.recent=page.index||[];this.recentRange=page.range;
      this.fillViewport();
    }
  }
  cancelWatch(){this.cancelHistory();this.earlyUpdates?.cancel();this.earlyUpdates=null;this.unlisten?.();this.unlisten=null;this.loop=false;}
  prepareRecovery(){
    if(!this.loop&&!this.earlyUpdates)this.earlyUpdates=window.BridgeChatSync.watch?.(this.target,()=>this.watching());
  }
  matchesCursor(cursor){
    return cursor&&this.enabled&&!this.needsRefresh&&!this.deferred&&!this.host.cached&&
      cursor===this.value?.updateCursor&&!(this.value.session||this.value.meta)?.loadingHistory;
  }
  resume(restoredCursor){
    this.restoreProcesses();
    for(const group of this.processes.values())if(group.open&&group.error){
      group.error=null;group.loadedVersion=null;group.previous=null;group.next=null;group.recoveredAt=null;
      this.needsRefresh=true;
    }
    // The first subscription cursor covers any changes since a freshly
    // merged page, including a turn that advanced during offline recovery.
    if(this.loop&&this.matchesCursor(restoredCursor)){
      // The confirmed page only covers recent rows. Recheck already open history separately.
      if(this.ranges?.size&&this.watching())void this.reconcile();
      return;
    }
    this.needsRefresh=true;
    if(!this.loop)this.updates();else void this.readChange();
  }
  watching(){return this.active()&&!this.target.offline&&!window.OfflineChatReader?.enabled;}
  async recoverConnection(){
    const meta=this.value?.session||this.value?.meta,access=meta?.access;
    if(!this.watching()||this.host.cached||!this.target.reconnectUrl||meta?.connected!==false||access?.source!=='desktop'||access.canReconnect===false||access.readOnly)return true;
    if(meta.connecting||meta.activating||this.host.openingConnection)return false;
    const now=Date.now();
    if(this.recoveryAt!==undefined&&now-this.recoveryAt<15000)return false;
    this.recoveryAt=now;
    // Rejoin the current owner. Foreground recovery must never activate a
    // different desktop chat, launch a CLI, rebuild transport or replay a send.
    await this.target.request(this.target.reconnectUrl,{progressive:true},this.abort.signal,this.target.authorized);
    return false;
  }
  updates(){
    if(this.loop||!this.target?.updates||this.abort.signal.aborted)return;
    const reader={changed:head=>this.readChange(head),catchUp:true,active:()=>this.watching(),
      failed:()=>{if(this.watching())this.host.status(timelineText('重新连接中'));}};
    const spec=this.target.follow?{...this.target.updates,follow:this.target.follow}:this.target.updates;
    this.unlisten=this.earlyUpdates?.take(reader)||window.BridgeUpdates?.listen(spec,reader.changed,reader);
    this.earlyUpdates=null;
    this.loop=!!this.unlisten;
    if(this.loop&&!this.target.offline&&window.BridgeHotOffline?.refreshReadState&&
       this.host.active()&&this.target.authorized?.()!==false&&!this.active())window.BridgeHotOffline.refreshReadState();
  }
  afterWrite(){
    // Preserve the watch, open processes and scroll anchor. A page requested
    // before the receipt can't restore the old model or an answered approval.
    this.writeRevision=(this.writeRevision||0)+1;
    this.cancelHeadRead?.();
    this.cancelHistory();this.deferred=null;
    if(this.value?.updateCursor)this.value={...this.value,updateCursor:null};
    if(this.watching()&&!this.needsRefill)return this.readChange();
    if(this.needsRefill&&this.watching())return this.latest();
    this.needsRefresh=true;
  }
  async recheckRequests(){
    if(!this.watching()||this.reading||this.needsRefill)return false;
    const before=this.value;
    if(await this.readChange()===false||!this.watching()||this.value===before)return false;
    const meta=this.value?.session||this.value?.meta;
    return !!meta&&!meta.loadingHistory&&!this.host.cached&&!this.deferred;
  }
  async readLiveHead(params={}){
    // A receipt makes a pre-write head obsolete. Release the one reader
    // even on mobile transports that take time to settle an aborted fetch.
    const controller=new AbortController();
    const superseded=new Promise(resolve=>{
      this.cancelHeadRead=()=>{resolve(null);controller.abort();};
    });
    try{return await Promise.race([this.read('recent',params,'live',controller.signal),superseded]);}
    finally{this.cancelHeadRead=null;}
  }
  async readChange(head){
    if(!this.dirty||this.nextHead)this.nextHead=head;
    this.dirty=true;
    if(this.reading)return;
    this.reading=true;
    try{
      while(this.dirty&&this.watching()&&!this.needsRefill){
        this.dirty=false;
        const update=this.nextHead;this.nextHead=undefined;
        const write=this.writeRevision;
        try{
          if(this.starting)await this.starting;
          if(!this.watching())return;
          if(write!==this.writeRevision)continue;
          if(this.matchesCursor(update?.cursor)){
            if(await this.recoverConnection()===false)return false;
            if(this.enabled&&this.waitPoll!==false)this.dirty=true;
            continue;
          }
          let deferHistory=false;
          let polling=false,quiet=false;
          if(!this.enabled||this.needsRefresh){
            this.needsRefresh=false;await this.start('live');
            polling=this.enabled&&this.waitPoll!==false;
          }else{
            this.host.readFeedback?.begin('live');
            const edit=update?.delta&&!this.deferred&&!this.host.cached&&
              window.BridgeChatSync.change?.(this.target,this.value,update);
            if(!edit&&update?.delta)window.BridgeChatSyncCache?.warm?.delete(this.target.scope);
            let page=edit,transient=0;
            if(!page){
              for(;;){
                // 带 waitMs 的长轮询：服务端盯转写文件，变化时直接把新页放在响应里，省掉「推送帧 + 再 GET」一次往返。
                const params=this.waitPoll===false?{}:{waitMs:8000};
                try{page=await this.readLiveHead(params);break;}
                catch(error){
                  if(params.waitMs&&error?.status===400&&this.watching()){
                    // 旧网关不认识 recent 的 waitMs：退回推送帧驱动的普通读取。
                    if(/无效同步参数|无效参数/.test(error.message||'')){this.waitPoll=false;continue;}
                    // 活跃会话读取期间转写又变了：稍等重读，不关掉长轮询。
                    if(++transient<=3){await new Promise(resolve=>setTimeout(resolve,150));continue;}
                  }
                  throw error;
                }
              }
            }
            if(write!==this.writeRevision)continue;
            if(page&&this.watching()){
              if(page.notModified&&!Array.isArray(page.index)){
                // 长轮询到期且索引没变：紧凑响应只带会话元数据，有变化才轻量更新。
                quiet=true;polling=!!page.waited;
                if(this.processes)this.refreshRunning();
                this.applyMeta(page);
              }else{
                // A successful read also refreshes connection metadata and clears
                // transient transport notices when the transcript is unchanged.
                polling=!!page.waited||(!!edit&&this.waitPoll!==false);
                deferHistory=!this.host.cached&&!this.deferred&&this.acceptedWrite===write&&runningTailAdvanced(this.value,page);
                await this.mergeRecent(page,'live',!!edit);
              }
            }else if(!page&&this.watching())this.host.readFeedback?.fail();
          }
          if(this.watching()){
            if(await this.recoverConnection()===false)return false;
            // 长轮询到期没有变化时索引与回合都没变，不必重读已加载的历史区间。
            if(!quiet)void this.reconcile(deferHistory);
          }
          // 服务端支持长轮询：马上挂下一轮等待，不再等推送帧来敲门。
          if(polling&&this.watching()&&!this.needsRefill)this.dirty=true;
        }catch(error){
          if(write!==this.writeRevision)continue;
          if(!this.watching())return;
          if(window.BridgePageLifecycle?.cancelled(error))return false;
          if(this.unavailable(error)){this.host.syncUnavailable?.();return;}
          this.host.status?.(timelineText('重新连接中'));
          this.host.readFeedback?.fail();
          return false;
        }
      }
    }finally{
      this.reading=false;
      if(this.rangeCheck?.timer===null)void this.reconcile();
    }
  }
}
