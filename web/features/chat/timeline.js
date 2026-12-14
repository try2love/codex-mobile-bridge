'use strict';
const timelineText=source=>typeof BridgeI18n==='undefined'?source:BridgeI18n.t(source);
const fileChangeLabel=row=>timelineText('已编辑 {count} 个文件').replace('{count}',row.fileSummary?.count||0);
const recentTimelinePages=new Map();
function timelineFilePath(path,cwd){
  if(typeof path!=='string'||!path||typeof cwd!=='string'||!cwd||/[\0\r\n]/.test(path))throw Error(timelineText('文件路径无法定位'));
  const windows=/^(?:[A-Za-z]:[\\/]|\\\\|\/\/)/.test(cwd);
  const normalize=value=>windows?value.replace(/\\/g,'/'):value;
  path=normalize(path);cwd=normalize(cwd).replace(/\/+$/,'');
  const absolute=/^(?:\/|[A-Za-z]:\/)/.test(path);
  if(absolute){
    const prefix=cwd+'/',match=windows?path.toLowerCase().startsWith(prefix.toLowerCase()):path.startsWith(prefix);
    if(!match)throw Error(timelineText('此文件位于聊天项目之外，无法在当前文件标签页中定位。'));
    path=path.slice(prefix.length);
  }
  const parts=[];
  for(const part of path.split('/')){
    if(!part||part==='.')continue;
    if(part==='..'){if(!parts.length)throw Error(timelineText('文件路径无法定位'));parts.pop();}
    else parts.push(part);
  }
  if(!parts.length||parts.some(part=>part.includes('\\')||part.includes(':')))throw Error(timelineText('文件路径无法定位'));
  return parts.join('/');
}

// History and live changes share stable keys, but never share a request queue.
class ChatTimeline {
  static clearCache(key){if(key)recentTimelinePages.delete(key);else recentTimelinePages.clear();window.BridgeChatHistoryCache?.forget(key);}
  constructor({url, request, renderMeta, renderCachedContext, renderText, status, onAction, onFile, onAgent, onReady, canEdit = () => true, elements = {}, active = () => true, cacheKey = '', syncTarget, initialSync, updates}) {
    Object.assign(this,{url,request,renderMeta,renderCachedContext,renderText,status,onAction,onFile,onAgent,onReady,active,cacheKey,syncTarget,updateSpec:updates});
    this.canEdit=()=>!this.cached&&canEdit();
    this.viewport=elements.viewport||document.getElementById('timeline');
    this.container=elements.container||document.getElementById('messages');
    this.older=elements.older||document.getElementById('older');
    this.newer=elements.newer||document.getElementById('newer');
    this.abort=new AbortController();this.rows=new Map();this.nodes=new Map();this.details=new Map();
    this.mermaidScope=window.BridgeMermaidCards?.createScope();
    this.files=new Map();this.sequence=-1;this.epoch='';this.before=null;this.hasMore=false;
    this.busy=false;this.generation=0;this.windowRevision=0;this.following=true;this.lastTop=0;this.retryCount=0;
    this.userScrollUntil=0;this.scrollbarDragging=false;this.touchDragging=false;this.touchMoved=false;this.userScrollTimer=null;this.deferredScrollWork=new Map();
    this.readFeedback=window.BridgeChatReading?.feedback({viewport:this.viewport,hasContent:()=>this.rows.size>0,retry:()=>this.start()});
    if(syncTarget)this.sync=new ChatTimelineSync({target:syncTarget,initial:initialSync,host:this});
    this.showReasoning=document.documentElement.dataset.showReasoning!=='false';
    this.showProcess=document.documentElement.dataset.showProcess!=='false';
    this.showToolImages=document.documentElement.dataset.showToolImages!=='false';
    this.lastViewportHeight=this.viewport.clientHeight;
    this.onScroll=()=>{
      if(this.suppress||!this.viewport.clientHeight)return;
      const top=this.viewport.scrollTop,moved=Math.abs(top-this.lastTop)>0.5,upward=top<this.lastTop;
      // A viewport resize can clamp scrollTop upward while it remains at bottom.
      const resized=this.viewport.clientHeight!==this.lastViewportHeight;this.lastViewportHeight=this.viewport.clientHeight;
      this.lastTop=top;this.following=resized&&this.following&&this.atBottom()||!upward&&this.atBottom();
      if(this.following&&this.turnRetained()){this.collapseRetained();this.jumpBottom();}
      this.anchor=this.capture();
      if(this.following&&!this.sync?.deferred&&!this.sync?.needsRefill)this.newer.hidden=true;
      else if(this.sync&&upward&&!this.turnRetained())this.syncNotice();
      if(upward&&this.nearTop()&&!this.retryCount)this.loadOlder(100);
      if(moved)this.noteUserScroll();
    };
    this.viewport.addEventListener('scroll',this.onScroll,{passive:true});
    this.onPointerDown=event=>{if(event?.target===this.viewport&&(event.button??0)===0&&typeof event.offsetX==='number'&&event.offsetX>=this.viewport.clientWidth)this.scrollbarDragging=true;};
    this.onPointerEnd=()=>{if(this.scrollbarDragging){this.scrollbarDragging=false;this.userScrollUntil=0;clearTimeout(this.userScrollTimer);this.userScrollTimer=null;this.flushUserScroll();}};
    this.onPointerMove=event=>{if(this.scrollbarDragging&&event?.buttons===0)this.onPointerEnd();};
    this.onVisibilityChange=()=>{if(globalThis.document?.hidden)this.onPointerEnd();};
    this.viewport.addEventListener?.('pointerdown',this.onPointerDown,{passive:true});
    globalThis.window?.addEventListener?.('pointerup',this.onPointerEnd,{passive:true});
    globalThis.window?.addEventListener?.('pointercancel',this.onPointerEnd,{passive:true});
    globalThis.window?.addEventListener?.('pointermove',this.onPointerMove,{passive:true});
    globalThis.window?.addEventListener?.('blur',this.onPointerEnd,{passive:true});
    globalThis.document?.addEventListener?.('visibilitychange',this.onVisibilityChange,{passive:true});
    this.onActivityClick=event=>{
      const control=event.target?.closest?.('.chat-turn-completion:not(:disabled)');
      const activity=event.target?.closest?.('summary')?.closest?.('.activity');
      const row=control||activity?.closest?.('[data-key]');
      if(!row||this.findNode(row.dataset.key)!==row)return;
      this.following=false;
      this.anchor={key:row.dataset.key,offset:row.getBoundingClientRect().top-this.viewport.getBoundingClientRect().top};
      if(control)this.syncNotice();
    };
    this.viewport.addEventListener('click',this.onActivityClick,true);
    // At the scroll boundary wheel/touch intent produces no scroll event.
    this.atHistoryEdge=()=>!this.suppress&&this.viewport.clientHeight&&this.viewport.scrollTop<=1&&!this.retryCount;
    this.onWheel=event=>{if(event.deltaY<0&&!event.target?.closest?.('.activity-body,.chat-process-group-body')&&this.atHistoryEdge())this.loadOlder(100);};
    this.onTouchStart=event=>{
      const touchInside=event?.target?.closest?.('.activity-body,.chat-process-group-body');
      if(!touchInside){this.touchDragging=true;this.touchMoved=false;}
      this.touchY=event?.touches?.length===1&&!touchInside?event.touches[0].clientY:null;
    };
    this.onTouchEnd=event=>{
      if(event?.touches?.length>0)return;
      if(this.touchDragging){
        this.touchDragging=false;
        const moved=this.touchMoved;this.touchMoved=false;
        if(moved)this.noteUserScroll();else this.flushUserScroll();
      }
    };
    this.onTouchMove=event=>{if(this.touchDragging)this.touchMoved=true;if(this.touchY===null||event?.touches?.length!==1||event.target?.closest?.('.activity-body,.chat-process-group-body'))return;const y=event.touches[0].clientY;if(y-this.touchY>12&&this.atHistoryEdge()){this.touchY=y;this.loadOlder(100);}};
    this.viewport.addEventListener('wheel',this.onWheel,{passive:true});
    this.viewport.addEventListener('touchstart',this.onTouchStart,{passive:true});
    this.viewport.addEventListener('touchmove',this.onTouchMove,{passive:true});
    this.viewport.addEventListener?.('touchend',this.onTouchEnd,{passive:true});
    this.viewport.addEventListener?.('touchcancel',this.onTouchEnd,{passive:true});
    this.older.onclick=()=>this.sequence<0||this.cached?this.start():this.loadOlder(this.retryCount||100);
    this.newer.onclick=()=>{
      const kept=this.turnRetained(),answer=kept?.__chatTurn.answerKey;
      this.following=true;this.sync?.latest();this.collapseRetained();this.jumpBottom();
      if(answer)this.findNode(answer)?.scrollIntoView({block:'start'});
      this.anchor=this.capture();
    };
    this.compact=this.compactLayout();
    this.resize=new ResizeObserver(()=>{
      const compact=this.compactLayout();
      if(this.viewport.clientWidth&&compact!==this.compact){
        this.compact=compact;const ordered=[...this.rows.values()].map(value=>value.row).sort((a,b)=>a.order-b.order);
        syncChatMessageNodes(this.container,chatNodesWithTurnCompletions(this.container,ordered.map(row=>this.nodes.get(row.key).node),ordered,this.foldOptions()));
        this.sync?.refreshRunning();
      }
      if(this.scrollbarDragging)this.deferWhileScrolling('resize-restore',()=>this.restore(this.anchor,this.following));
      else this.restore(this.anchor,this.following);
    });
    this.resize.observe(this.container);
    // The keyboard and composer can resize the viewport without changing message content.
    this.resize.observe(this.viewport);
  }
  get scrolling(){return !!(this.scrollbarDragging||this.touchDragging||Date.now()<(this.userScrollUntil||0));}
  noteUserScroll(){
    this.userScrollUntil=Date.now()+200;
    clearTimeout(this.userScrollTimer);
    this.userScrollTimer=setTimeout(()=>{this.userScrollTimer=null;this.flushUserScroll();},210);
  }
  deferWhileScrolling(key,fn){(this.deferredScrollWork||=new Map()).set(key,fn);}
  flushUserScroll(){
    if(this.scrolling)return;
    if(this.deferredScrollWork?.size){
      const tasks=[...this.deferredScrollWork.values()];
      this.deferredScrollWork.clear();
      for(const task of tasks)task();
    }
    this.sync?.flushDeferredProcessPaint?.();
  }
  dispose(){clearTimeout(this.userScrollTimer);this.userScrollTimer=null;this.userScrollUntil=0;this.scrollbarDragging=false;this.touchDragging=false;this.touchMoved=false;this.deferredScrollWork?.clear();this.abort.abort();this.readFeedback?.dispose();this.unlisten?.();this.sync?.dispose();window.BridgeMermaidCards?.clearScope(this.mermaidScope);this.resize.disconnect();this.viewport.removeEventListener('scroll',this.onScroll);this.viewport.removeEventListener('click',this.onActivityClick,true);this.viewport.removeEventListener('wheel',this.onWheel);this.viewport.removeEventListener('touchstart',this.onTouchStart);this.viewport.removeEventListener('touchmove',this.onTouchMove);this.viewport.removeEventListener?.('pointerdown',this.onPointerDown);this.viewport.removeEventListener?.('touchend',this.onTouchEnd);this.viewport.removeEventListener?.('touchcancel',this.onTouchEnd);globalThis.window?.removeEventListener?.('pointerup',this.onPointerEnd);globalThis.window?.removeEventListener?.('pointercancel',this.onPointerEnd);globalThis.window?.removeEventListener?.('pointermove',this.onPointerMove);globalThis.window?.removeEventListener?.('blur',this.onPointerEnd);globalThis.document?.removeEventListener?.('visibilitychange',this.onVisibilityChange);this.newer.hidden=true;}
  atBottom(){return chatFollowsLatest(this.viewport);}
  compactLayout(){return (this.viewport.closest?.('.chat')?.clientWidth||this.viewport.clientWidth)<=720;}
  nearTop(){return this.viewport.scrollTop<=160;}
  capture(accept){return this.viewport.clientHeight?captureChatScrollAnchor(this.viewport,this.container,accept):this.anchor;}
  findNode(key){return this.nodes.get(key)?.node||[...this.container.children].find(node=>node.dataset.key===key);}
  turnRetained(){return [...this.container.children].findLast(node=>node.__chatRetained);}
  rowVisible(row){
    if(row.kind==='syncProcessPage')return row.pageVisible&&(this.showProcess||this.showReasoning);
    if(row.kind==='imageGeneration'&&row.attachments?.length)return this.showToolImages;
    if(row.role==='user')return row.interaction!=='response'||this.showProcess;
    if(row.role==='error')return true;
    if(chatActivityKind(row)==='reasoning')return this.showReasoning;
    if(row.role==='activity'||row.phase==='commentary')return this.showProcess;
    return true;
  }
  rowAttachments(row){
    const detail=this.details.get(row.key);
    return (detail&&detail.version===row.version?detail.attachments:undefined)??row.attachments;
  }
  rowHasProcessImages(row){
    return this.rowAttachments(row)?.some(item=>item.type==='toolImage'||(row.role==='activity'||row.kind==='imageGeneration')&&['localImage','image'].includes(item.type));
  }
  setVisibility({showReasoning=this.showReasoning,showProcess=this.showProcess,showToolImages=this.showToolImages}){
    if(this.showReasoning===showReasoning&&this.showProcess===showProcess&&this.showToolImages===showToolImages)return;
    const imagesChanged=this.showToolImages!==showToolImages;
    this.showToolImages=showToolImages;
    this.showReasoning=showReasoning;this.showProcess=showProcess;
    const anchor=this.capture(node=>this.rowVisible(this.rows.get(node.dataset.key)?.row||{})),bottom=this.following;
    for(const [key,entry] of this.nodes){
      const row=this.rows.get(key).row;
      if(imagesChanged&&this.rowHasProcessImages(row)){
        const reading=captureChatActivityState(entry.node);
        const node=this.renderRow(row,reading?.open);node.dataset.key=key;
        entry.node.replaceWith(node);entry.node=node;restoreChatActivityState(node,reading);
      }
      entry.node.hidden=!this.rowVisible(row);
      if(entry.node.hidden)entry.node.__cancelProcessReads?.();
    }
    const ordered=[...this.rows.values()].map(value=>value.row).sort((a,b)=>a.order-b.order);
    syncChatMessageNodes(this.container,chatNodesWithTurnCompletions(this.container,ordered.map(row=>this.nodes.get(row.key).node),ordered,this.foldOptions(bottom)));
    this.refreshActions();
    this.restore(anchor,bottom);
  }
  foldOptions(following=this.following){return {viewport:this.viewport,following,responsive:true,compact:this.compact,live:!this.cached&&this.active()&&!globalThis.window?.OfflineChatReader?.enabled,onDisclosure:(id,open,meta)=>this.sync?.disclosure(id,open,meta)};}
  collapseRetained(){
    for(const control of this.container.children)if(control.__chatRetained)control.__chatCollapse();
  }
  jumpBottom(){
    this.viewport.scrollTop=this.viewport.scrollHeight;this.following=true;
    this.newer.hidden=!this.sync?.deferred&&!this.sync?.needsRefill;
  }
  syncNotice(){this.newer.textContent=timelineText(this.turnRetained()?'查看最终答复':'回到最新');this.newer.hidden=false;}
  get syncEnabled(){return !!this.sync?.enabled;}
  get syncLoop(){return !!this.sync?.loop;}
  wakeSync(){this.sync?.resume();}
  cancelWatch(){this.sync?.cancelWatch();}
  syncRead(...args){return this.sync?.read(...args);}
  mergeSyncRecent(...args){
    if(!this.sync)return;
    this.sync.before=this.before;this.sync.hasMore=this.hasMore;
    return this.sync.mergeRecent(...args);
  }
  syncUpdates(){return this.sync?.updates();}
  syncUnavailable(){
    this.sync?.dispose();this.sync=null;this.syncTarget=null;this.sequence=-1;
    return this.start();
  }
  renderSync({rows,files,before,hasMore,value,cached,history,process}){
    const retained=new Set(rows.map(row=>row.key));
    for(const key of this.rows.keys())if(!retained.has(key)){this.rows.delete(key);this.nodes.delete(key);this.details.delete(key);}
    const meta=value?.meta||{requests:[]};
    if(process){before=this.before;hasMore=this.hasMore;}
    this.apply({rows,files,before,hasMore,epoch:'sync',sequence:this.sequence+1,meta},this.epoch!=='sync',history||process,cached??this.cached??!value);
    if(this.turnRetained())this.syncNotice();
  }
  restore(anchor,bottom=false){
    if(this.abort.signal.aborted||!this.viewport.clientHeight)return;
    const reading=window.BridgeMobileHandoff?.readingAnchor?.(this);
    if(reading && this.nodes.has(reading.key)){anchor=reading;bottom=false;this.following=false;}
    this.suppress=true;
    const node=anchor&&this.findNode(anchor.key);
    if(bottom)this.jumpBottom();
    else restoreChatScrollAnchor(this.viewport,node,anchor);
    this.lastTop=this.viewport.scrollTop;this.lastViewportHeight=this.viewport.clientHeight;
    this.anchor=this.capture();
    requestAnimationFrame(()=>this.suppress=false);
  }
  read(action,params={}){return this.request(this.url(action)+'&'+new URLSearchParams(params),undefined,this.abort.signal);}
  async start(){
    if(this.sync){
      const sync=this.sync;this.historyStatus();
      try{await sync.start();}catch(error){if(sync.unavailable(error))return this.syncUnavailable();if(!window.BridgePageLifecycle?.cancelled(error))this.status(error.message);}
      if(!this.abort.signal.aborted&&this.sync===sync&&!this.syncTarget.offline)this.syncUpdates();
      return;
    }
    if(this.starting||this.abort.signal.aborted)return;
    this.starting=true;
    this.readFeedback?.begin();
    if(this.sequence<0&&this.cacheKey&&recentTimelinePages.has(this.cacheKey)){
      this.apply(recentTimelinePages.get(this.cacheKey),true,false,true);
    }
    if(this.sequence<0&&this.cacheKey)window.BridgeChatHistoryCache?.read(this.cacheKey,'timeline-recent-v1').then(page=>{
      if(page&&!this.receivedFreshPage&&!this.rows.size&&!this.abort.signal.aborted&&this.active())this.apply(page,true,false,true);
    });
    this.historyStatus();
    try{
      const page=await this.read('timeline',{limit:20});
      if(this.abort.signal.aborted)return;
      this.apply(page,true);this.updates();
      if(this.hasMore&&page.rows.length&&page.rows.every(row=>chatActivityKind(row)))this.loadOlder(100);
    }catch(e){if(this.abort.signal.aborted)return;if(!window.BridgePageLifecycle?.cancelled(e)){this.readFeedback?.fail();this.status(e.message);}this.updates();}
    finally{this.starting=false;}
  }
  historyStatus(){this.older.hidden=!this.hasMore||!!this.cached;this.older.disabled=this.busy;this.older.textContent=this.busy?timelineText('正在读取更早内容…'):this.retryCount?timelineText('历史加载失败，点击重试'):timelineText('查看更早内容');}
  async loadOlder(count){
    if(this.cached||this.busy||!this.hasMore||this.abort.signal.aborted)return;
    this.busy=true;this.retryCount=0;this.historyStatus();
    try{
      if(this.sync){await this.sync.readOlder(this.before,count);return;}
      // Keep the user's history intent across a concurrent live reset. A page
      // of hidden tool activity may otherwise leave scrollTop stuck at zero.
      for(let attempt=0;attempt<3;attempt++){
        const generation=this.generation,before=this.before;
        const result=await readChatHistoryBatch(cursor=>this.read('timeline',{before:cursor,limit:count}),before,{
          known:new Set(this.rows.keys()),current:()=>!this.abort.signal.aborted&&generation===this.generation});
        if(this.abort.signal.aborted)return;
        if(result.cancelled)continue;
        const reset=result.reset||result.pages.find(page=>page.epoch!==this.epoch);
        if(reset){this.apply(reset,true);if(!this.hasMore)return;continue;}
        if(result.pages.length){
          const pages=result.pages,last=pages.at(-1),rows=new Map(),files=new Map();
          for(const page of [...pages].reverse()){
            for(const row of page.rows)rows.set(row.key,row);
            for(const file of page.files||[])files.set(file.id,file);
          }
          // Commit one visual change for one history intent, even when several
          // native pages contained only intermediate activity records.
          this.apply({...last,sequence:Math.min(...pages.map(page=>page.sequence)),rows:[...rows.values()],files:[...files.values()]},false,true);
        }
        if(result.error||result.stalled)this.retryCount=count;
        return;
      }
    }catch(e){if(this.abort.signal.aborted)return;this.retryCount=count;}
    finally{this.busy=false;if(!this.abort.signal.aborted)this.historyStatus();}
  }
  apply(page,reset=false,history=false,cached=false){
    if(!history&&!this.sync){
      if(cached)this.renderCachedContext?.(chatSyncContextPreview(page.meta));
      else page={...page,meta:carryChatSyncContext(page.meta,this.meta)};
    }
    if(!cached&&!history&&!page.meta.loadingHistory)this.receivedFreshPage=true;
    if(!this.sync&&this.cached&&!cached){
      // An empty owner-discovery response is not an empty conversation.
      if(!page.rows.length&&page.meta.loadingHistory){
        this.sequence=page.sequence;this.epoch=page.epoch;this.meta=page.meta;
        this.renderMeta({...page.meta,files:page.files||[]});return;
      }
      reset=true;
    }
    // Retain only disclosure controls from this cached view. The renderer resets
    // them when the fresh turn or final-answer key differs; stale rows are cleared.
    const controls=!this.sync&&this.cached&&!cached?[...this.container.children].filter(node=>node.classList.contains('chat-turn-completion')):[];
    this.cached=cached;
    const anchor=this.capture(),bottom=this.following;
    if(reset){this.generation++;window.BridgeMermaidCards?.clearScope(this.mermaidScope);this.mermaidScope=window.BridgeMermaidCards?.createScope();this.rows.clear();this.nodes.clear();this.details.clear();this.files.clear();this.container.replaceChildren(...controls);this.container.__chatGroups=new Map();this.container.__chatControls=new Map(controls.map(node=>[node.dataset.key,node]));this.epoch=page.epoch;this.retryCount=0;}
    let filesChanged=false;
    for(const file of page.files||[]){
      filesChanged||=JSON.stringify(this.files.get(file.id))!==JSON.stringify(file);
      this.files.set(file.id,file);
    }
    if((!history&&page.sequence>=this.sequence)||reset){this.sequence=page.sequence;this.meta=page.meta;if(!cached)this.renderMeta({...page.meta,files:[...this.files.values()]});}
    if(!history)this.pendingRequests=!cached&&!!page.meta.requests?.length;
    let changed=false;
    for(const row of page.rows){
      const previous=this.rows.get(row.key);
      if(previous&&previous.sequence>page.sequence)continue;
      this.rows.set(row.key,{row,sequence:page.sequence});
      const {order,turnStatus,turnError,turnStartedAt,turnCompletedAt,turnCompletionKnown,...presentation}=row;
      const stamp=JSON.stringify(this.sync?[presentation,!!cached&&!!row.attachments?.length]:row),old=this.nodes.get(row.key);
      if(old?.stamp===stamp){old.node.__chatMessage=row;if(filesChanged)old.node.__refreshFileLinks?.();if(!cached&&!history)old.node.__loadReply?.();continue;}
      if(old&&previous&&previous.row.timestamp!==row.timestamp){
        const {timestamp:priorTime,...before}=previous.row,{timestamp,...after}=row;
        const actions=old.node.querySelector('.message-actions');
        if(actions&&JSON.stringify(before)===JSON.stringify(after)){
          // Late native clocks must not replace text selection or a player.
          actions.querySelector('.message-time')?.remove();renderChatMessageTime(actions,timestamp);
          old.node.__chatMessage=row;old.stamp=stamp;continue;
        }
      }
      const node=this.renderRow(row);node.dataset.key=row.key;
      node.hidden=!this.rowVisible(row);changed=changed||!node.hidden;
      this.nodes.set(row.key,{node,stamp});
    }
    let ordered=[...this.rows.values()].map(x=>x.row).sort((a,b)=>a.order-b.order);
    if(!this.sync&&!reset&&!history&&!this.busy&&chatShouldSlideHistory(ordered.length,bottom)){
      // The original epoch/cursor can still fetch omitted rows on demand.
      // Do not move a reader's history window or an in-flight backfill.
      for(const row of ordered.slice(0,-160)){this.rows.delete(row.key);this.nodes.delete(row.key);this.details.delete(row.key);}
      ordered=ordered.slice(-160);this.before=this.epoch+'.'+ordered[0].key;this.hasMore=true;this.windowRevision++;
    }
    syncChatMessageNodes(this.container,chatNodesWithTurnCompletions(this.container,ordered.map(row=>this.nodes.get(row.key).node),ordered,this.foldOptions(bottom)));
    if(reset||history||this.sync){this.before=page.before;this.hasMore=page.hasMore;this.windowRevision++;}
    this.refreshActions();this.historyStatus();this.restore(anchor,bottom);
    this.readFeedback?.contentChanged();
    if(!cached&&!history&&!page.meta.loadingHistory)this.readFeedback?.finish();
    if(!history&&!bottom&&(changed||page.meta.requests?.length)){this.newer.textContent=page.meta.requests?.length?timelineText('有待确认请求 ↓'):timelineText('有新内容 ↓');this.newer.hidden=false;}
    if(!this.sync&&!cached&&!history&&this.cacheKey){
      const rows=ordered.slice(-20);
      // Bounded and gateway/auth/host/thread scoped by the caller.
      // Cached approvals and access permissions never become actionable state.
      recentTimelinePages.delete(this.cacheKey);
      if(rows.length)recentTimelinePages.set(this.cacheKey,JSON.parse(JSON.stringify({rows,sequence:this.sequence,epoch:this.epoch,
        before:this.epoch+'.'+rows[0].key,hasMore:this.hasMore||ordered.length>20,meta:{...chatSyncContextPreview(page.meta),requests:[]},files:page.files||[]})));
      if(!page.meta.temporary&&!page.meta.loadingHistory)window.BridgeChatHistoryCache?.write(this.cacheKey,'timeline-recent-v1',recentTimelinePages.get(this.cacheKey)||{rows:[],sequence:this.sequence,epoch:this.epoch,before:null,hasMore:false,meta:{requests:[]},files:[]});
      while(recentTimelinePages.size>8)recentTimelinePages.delete(recentTimelinePages.keys().next().value);
    }
    if(!cached&&!history&&!this.abort.signal.aborted&&!page.meta.loadingHistory)this.onReady?.();
  }
  readDetails(row,offset){
    if(this.sync&&row.detailCursor)return this.sync.read('body',{key:row.detailCursor,offset,version:row.version});
    return this.read('detail',{key:this.epoch+'.'+row.key,offset,version:row.version});
  }
  async readPatch(row,fileIndex,offset=0){
    if(this.rows.get(row.key)?.row.version!==row.version)throw Error(timelineText('文件变更已更新，请重新打开'));
    if(!this.sync||!row.detailCursor)throw Error(timelineText('请重新连接以读取本轮补丁'));
    const page=await this.sync.read('body',{key:row.detailCursor,version:row.version,fileIndex,offset});
    if(!page||this.abort.signal.aborted||this.rows.get(row.key)?.row.version!==row.version||page.fileIndex!==fileIndex||page.offset!==offset)throw Error(timelineText('文件变更已更新，请重新打开'));
    return page;
  }
  renderRow(row,open){
    const presentation=createChatMessagePresentation(row,{open,agentName:'CODEX',onProcess:(...args)=>this.sync.processAction(...args),onAgent:this.onAgent,onFile:(path,value,index)=>this.onFile?.(path,value,index,this),toolImages:this.rowHasProcessImages(row)});
    const {node,content,body,activity,toolImages}=presentation;
    if(presentation.complete)return node;
    body.__mermaidScope=this.mermaidScope;body.__mermaidIdentity=row.key;
    body.__visualizeAssistant=row.role==='assistant';
    body.__visualizeContext={key:JSON.stringify([this.cacheKey,this.url('visualizations'),row.key]),url:id=>this.url('visualizations/'+id),signal:this.abort.signal,canCompose:()=>!this.cached&&!this.abort.signal.aborted&&this.active()};
    const more=document.createElement('button');more.className='plain detail-more';more.type='button';
    const automatic=row.role==='assistant'&&!activity;
    let bodyFailed=false;
    const cached=this.details.get(row.key);
    if(cached&&cached.version!==row.version)this.details.delete(row.key);
    const paintAttachments=()=>{
      node.querySelector('.timeline-attachments')?.remove();
    renderChatAttachments(node,this.rowAttachments(row),{offlineTurnId:row.turnId,showToolImages:this.showToolImages||row.role==='user',deferOriginals:!!this.cached&&!!this.syncTarget&&!this.syncTarget.offline,fileUrl:item=>{
      const file=[...this.files.values()].find(file=>file.reference===item.path||file.references?.includes(item.path));
      return file?this.fileUrl(file):null;
    },url:item=>{
      if(activity&&!this.showToolImages)return null;
      if(this.syncTarget?.offline)return item.offlineImage?{preview:item.offlineImage,original:item.offlineImage}:null;
      if(!item.uploadId&&!item.desktopId)return null;
      const source=item.uploadId?this.url('uploads/'+encodeURIComponent(item.uploadId)+'/preview'):this.url('desktop-images/'+encodeURIComponent(item.desktopId));
      return {preview:source,original:item.uploadId?source+'&variant=original':source};
    }});
    };
    const paint=()=>{
      const reading=captureChatActivityState(node);
      const detail=this.details.get(row.key),text=detail&&(!automatic||detail.next===null||detail.text.length>=(row.text||'').length)?detail.text:row.text;
      if(activity)renderChatActivityBody(body,text,{...row,...detail},()=>this.fullText(row),this.container);
      else{body.replaceChildren();body.__chatAttachments=this.rowAttachments(row);this.renderText(body,text,[...this.files.values()],()=>this.fullText(row));}
      if(activity)body.hidden=!text;
      more.hidden=automatic?!bodyFailed:detail?detail.next===null:!row.truncated||this.syncTarget?.offline&&row.offlinePartial===true;
      more.textContent=detail?timelineText('继续加载正文'):timelineText('展开完整内容');
      restoreChatActivityState(node,reading);paintAttachments();
    };
    if(!activity)node.__refreshFileLinks=paint;
    const load=async()=>{
      if(more.disabled||this.abort.signal.aborted)return;
      if(automatic&&(this.cached&&!this.syncTarget?.offline||!this.active()||row.offlinePartial))return;
      const prior=this.details.get(row.key);if(prior?.next===null)return;
      bodyFailed=false;more.disabled=true;more.textContent=timelineText('正在读取…');if(automatic)more.hidden=true;
      try{
        if(automatic){
          await window.BridgeChatReading.complete({row,initial:prior,read:offset=>this.readDetails(row,offset),
            current:()=>!this.abort.signal.aborted&&this.active()&&node.isConnected&&this.rows.get(row.key)?.row.version===row.version,
            onPart:(detail,part)=>{
              for(const file of part.files||[])this.files.set(file.id,file);
              this.details.set(row.key,detail);
              const commit=()=>{
                if(this.abort.signal.aborted||!node.isConnected)return;
                const anchor=this.capture(),bottom=this.following;
                paint();this.restore(anchor,bottom);
              };
              if(this.scrolling)this.deferWhileScrolling('reply:'+row.key,commit);
              else commit();
            }});
          return;
        }
        const detail=await this.readDetails(row,prior?.next||0);
        if(!detail||this.abort.signal.aborted||!node.isConnected||this.rows.get(row.key)?.row.version!==detail.version)return;
        for(const file of detail.files||[])this.files.set(file.id,file);
        this.details.set(row.key,{version:detail.version,text:(detail.offset?prior?.text||'':'')+detail.text,next:detail.next,attachments:detail.attachments??prior?.attachments,activityInputLength:detail.activityInputLength??prior?.activityInputLength,activityOutputOffset:detail.activityOutputOffset??prior?.activityOutputOffset});
        if(activity&&!toolImages&&this.rowHasProcessImages(row)){
          const reading=captureChatActivityState(node),replacement=this.renderRow(row,reading?.open);
          replacement.dataset.key=row.key;replacement.hidden=node.hidden;
          replacement.classList.toggle('chat-process-collapsed',node.classList.contains('chat-process-collapsed'));
          replacement.__chatProcessGroup=node.__chatProcessGroup;replacement.__chatTurnControl=node.__chatTurnControl;
          node.replaceWith(replacement);this.nodes.get(row.key).node=replacement;restoreChatActivityState(replacement,reading);
        }else paint();
      }catch(e){if(!this.abort.signal.aborted&&node.isConnected){bodyFailed=true;more.hidden=false;more.textContent=timelineText('读取失败，点击重试');}}
      finally{more.disabled=false;}
    };
    more.onclick=load;content.append(body,more);paint();
    if(automatic&&row.truncated){node.__loadReply=()=>{void load();};queueMicrotask(()=>{if(node.isConnected)node.__loadReply();});}
    if(row.offlinePartial)content.append(renderChatPartialOfflineNote());
    if(!activity&&['user','assistant'].includes(row.role))renderChatMessageActions(node,row,{readText:()=>this.fullText(row)});

    if(activity){content.open=!!open;content.ontoggle=()=>{if(content.open&&!this.details.has(row.key)&&(!this.sync||row.truncated))load();};animateChatDisclosure(content);}
    return node;
  }
  fileUrl(file){
    return file.scope==='host'?this.url('workspace/download')+'&scope=host&path='+encodeURIComponent(file.path):this.url('files/'+file.id);
  }
  fullText(row){
    const valid=()=>!this.abort.signal.aborted&&this.rows.get(row.key)?.row.version===row.version;
    if(!valid())return Promise.reject(Error(timelineText('消息内容已变化，请重新打开编辑')));
    const held=this.details.get(row.key);if(held?.version===row.version&&held.next===null)return held.text;
    if(!row.truncated)return row.text;
    return (async()=>{
      let text='',offset=0;
      do{
        const detail=await this.readDetails(row,offset);
        if(!detail||!valid()||detail.version!==row.version||detail.offset!==offset||detail.key!==row.key)throw Error(timelineText('消息内容已变化，请重新打开编辑'));
        text+=detail.text;
        if(detail.next===null)return text;
        if(detail.next<=offset)throw Error(timelineText('读取完整正文失败，请重试'));
        offset=detail.next;
      }while(true);
    })();
  }
  refreshActions(){
    for(const [key,{node}] of this.nodes){
      const row=this.rows.get(key)?.row,bar=node.querySelector('.message-actions');if(!bar||!row)continue;
      if(!this.onAction)continue;
      const add=(action,label,disabled)=>setChatMessageAction(bar,{className:action==='fork'?'message-fork':'message-edit',label,disabled,onClick:()=>this.onAction(action,row,this)});
      for(const action of bar.querySelectorAll('.message-edit,.message-fork'))action.hidden=!this.canEdit();
      if(row.editable&&this.canEdit()){const latest=this.meta?.latestUserTurnId===row.turnId;add(latest?'edit':'edit-fork',latest?'编辑并重新发送':'编辑并新建分支',row.turnStatus==='inProgress'||latest&&this.meta?.status==='active');}
      if(row.forkable&&this.canEdit())add('fork','从这里分支',false);
      window.BridgeMessageUI?.label(node);
    }
  }
  relabel(){
    this.refreshActions();
    this.container.querySelectorAll('.message-copy').forEach(n=>n.textContent=timelineText('复制'));
    this.container.querySelectorAll('.message-quote').forEach(n=>n.textContent=timelineText('引用'));
    this.container.querySelectorAll('.message').forEach(node=>window.BridgeMessageUI?.label(node));
    this.container.querySelectorAll('.code-copy:not(.chat-process-copy)').forEach(n=>n.textContent=timelineText('复制代码'));
    this.historyStatus();
    for(const [key,entry] of this.nodes){
      const row=this.rows.get(key)?.row;if(!row)continue;
      if(row.kind==='syncProcessPage'){entry.node.textContent=chatProcessPagerLabel(row);continue;}
      if(row.kind==='contextCompaction'){entry.node.replaceChildren(chatProcessIcon('compact'),timelineText(row.title||'上下文已自动压缩'));continue;}
      if(row.agentEvent){const statuses=entry.node.querySelectorAll('.chat-agent-status');row.agentEvent.agents.forEach((agent,index)=>{if(statuses[index])statuses[index].textContent=chatAgentLabel(row.agentEvent,agent);});continue;}
      const node=entry.node,activity=chatActivityKind(row)==='reasoning'||row.role==='activity'||row.role==='fileChanges',heading=activity?(node.tagName==='DETAILS'?node.firstElementChild:node.querySelector('details.activity > summary')):node.firstElementChild;
      if(row.fileSummary){const label=node.querySelector('.edited-files-label');if(label)label.textContent=fileChangeLabel(row);const basis=node.querySelector('.edited-files-basis');if(basis)basis.textContent=timelineText('累计修改');}
      else if(heading){if(activity)renderChatActivityLabel(heading,row);else heading.textContent=chatMessageHeading(row,'CODEX');}
      const more=node.querySelector('.detail-more');
      if(more&&!more.disabled)more.textContent=timelineText(this.details.has(key)?'继续加载正文':'展开完整内容');
      const attachment=node.querySelector('.attachment-caption-prefix');
      if(attachment)attachment.textContent=timelineText('附件：');
    }
    this.newer.textContent=timelineText(this.pendingRequests?'有待确认请求 ↓':'有新内容 ↓');
    const ordered=[...this.rows.values()].map(value=>value.row).sort((a,b)=>a.order-b.order);
    syncChatMessageNodes(this.container,chatNodesWithTurnCompletions(this.container,ordered.map(row=>this.nodes.get(row.key).node),ordered,this.foldOptions()));
  }
  updates(){
    if(this.unlisten||!this.updateSpec)return;
    this.unlisten=window.BridgeUpdates?.listen(this.updateSpec,async()=>{
      let after=this.updateAfter??this.sequence,through='',snapshot=null;
      this.readFeedback?.begin('live');
      try{
        do{
          const generation=this.generation,windowRevision=this.windowRevision;
          const page=await this.read('changes',{after,epoch:this.epoch,start:this.before||'',paged:1,through});
          if(this.abort.signal.aborted||!this.active())return;
          if(generation!==this.generation||windowRevision!==this.windowRevision){after=-1;through='';snapshot=null;continue;}
          this.apply(page,!!page.reset);
          if(page.reset){this.updateAfter=this.sequence;return;}
          snapshot=snapshot===null?page.sequence:Math.min(snapshot,page.sequence);
          through=page.next||'';
          if(!through){this.updateAfter=snapshot;return;}
        }while(!this.abort.signal.aborted);
      }catch(e){if(!this.abort.signal.aborted){this.readFeedback?.fail();this.status(timelineText('重新连接中'));return false;}}
    },{active:()=>this.active()&&!this.abort.signal.aborted});
  }
}
