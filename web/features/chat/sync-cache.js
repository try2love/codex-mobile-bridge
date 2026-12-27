'use strict';
(() => {
  const id=(scope,kind,key)=>JSON.stringify([scope,kind,key]);
  const record=(scope,kind,key,value,turn='',parent='')=>({id:id(scope,kind,key),scope,kind,key,turn,parent,value});
  const query=request=>new Promise((resolve,reject)=>{
    request.onsuccess=()=>resolve(request.result);
    request.onerror=()=>reject(request.error);
  });
  // All content and its manifest share one transaction, including range invalidations.
  class SyncDisk {
    constructor(database){this.database=database;this.volatile=new Map();}
    open(){
      if(!this.database)return Promise.resolve(null);
      if(!this.ready)this.ready=new Promise(resolve=>{
        try{
          const request=this.database.open('bridge-versioned-chat',1);
          request.onupgradeneeded=()=>{
            const store=request.result.createObjectStore('records',{keyPath:'id'});
            for(const field of ['kind','turn','parent'])store.createIndex(field,['scope',field]);
            store.createIndex('category','kind');
          };
          request.onerror=request.onblocked=()=>resolve(null);
          request.onsuccess=()=>{const db=request.result;db.onversionchange=()=>{db.close();this.ready=null;};resolve(db);};
        }catch{resolve(null);}
      });
      return this.ready;
    }
    get(scope,kind,keys){return this.readRefs(scope,keys.map(key=>[kind,key]));}
    async readRefs(scope,refs,onRead){
      if(!refs.length)return [];
      const db=await this.open(),store=db?.transaction('records').objectStore('records');
      return Promise.all(refs.map(async ([kind,key],index)=>{
        const value=(store?await query(store.get(id(scope,kind,key))):this.volatile.get(id(scope,kind,key)))?.value;
        onRead?.(index,value);
        return value;
      }));
    }
    async list(kind,scope){
      const db=await this.open();
      if(!db)return [...this.volatile.values()].filter(row=>row.kind===kind&&(!scope||row.scope===scope));
      const store=db.transaction('records').objectStore('records');
      return query(scope?store.index('kind').getAll([scope,kind]):store.index('category').getAll(kind));
    }
    async change(scope,ops,revision){
      const db=await this.open(),tx=db?.transaction('records','readwrite'),store=tx?.objectStore('records');
      const done=tx?new Promise((ok,no)=>{tx.oncomplete=ok;tx.onabort=tx.onerror=()=>no(tx.error||Error('Cache transaction failed'));}):null;
      if(typeof revision==='number'){
        const marker=store?await query(store.get(id(scope,'local','revision'))):this.volatile.get(id(scope,'local','revision'));
        if((marker?.value||0)!==revision){await done;return false;}
      }
      for(const op of ops){
        if(op.id){if(store)store.put(op);else this.volatile.set(op.id,op);continue;}
        if(op.remove){if(store)store.delete(op.remove);else this.volatile.delete(op.remove);continue;}
        const keys=store?await query(store.index(op.field).getAllKeys([scope,op.value])):
          [...this.volatile.values()].filter(row=>row.scope===scope&&row[op.field]===op.value).map(row=>row.id);
        for(const key of keys){
          if(op.keepBelow){
            const [,kind,part]=JSON.parse(key);
            if(kind==='chunk'&&Object.fromEntries(JSON.parse(part).slice(1)).offset<op.keepBelow)continue;
          }
          if(store)store.delete(key);else this.volatile.delete(key);
        }
      }
      await done;return true;
    }
  }
  const blockChars=16000;
  const fields=(value,names)=>Object.fromEntries(names.filter(name=>value?.[name]!==undefined).map(name=>[name,value[name]]));
  const rowFields='key version bodyChars bodyHash id role kind turnId turnStatus order status title text timestamp phase truncated totalChars textLength byteLength attachments fileSummary activityFiles activityInputLength activityOutputOffset agentEvent toolName activityType commandActions sleep model effort turnStartedAt turnCompletedAt turnCompletionKnown turnError originalQuestion interaction hasDetail processCursor detailCursor processCount count firstKey lastKey'.split(' ');
  const safeRow=row=>fields({...row,phase:row.phase||(row.role==='assistant'&&row.forkable===true?'final_answer':undefined)},rowFields);
  // The version identifies the body, not its lifecycle. In a fresh index
  // the absence of an optional flag clears it, including a prior false.
  function indexedRow(content,item){
    const row={...content,...item};
    if(item.turnStatus!==undefined){
      // Some native apps expose precise boundaries for the latest turn only.
      // Reuse a verified pair solely on the same unchanged, still final reply.
      const sameAnswer=item.turnStatus==='completed'&&content.turnStatus==='completed'&&
        item.phase==='final_answer'&&content.phase===item.phase&&item.turnId===content.turnId&&
        item.key===content.key&&item.version===content.version&&item.timestamp!=null&&item.timestamp===content.timestamp&&
        item.turnCompletionKnown!==false&&content.turnCompletionKnown!==false&&
        content.turnStartedAt!=null&&content.turnCompletedAt!=null&&
        !('turnStartedAt' in item)&&!('turnCompletedAt' in item);
      if(!('turnCompletionKnown' in item))delete row.turnCompletionKnown;
      if(!('sleep' in item))delete row.sleep;
      if(!sameAnswer){
        if(!('turnStartedAt' in item))delete row.turnStartedAt;
        if(!('turnCompletedAt' in item))delete row.turnCompletedAt;
      }
    }
    return row;
  }
  const contextFields=['contextUsage','contextUsageStatus','lastPromptContextUsage'];
  const safePage=page=>({
    ...fields(page,['version','sourceVersion','key','group','before','after','next','hasMore','hasEarlier','hasLater','previous','range','turns','offset','limit','sequence','epoch','reset']),
    index:(page.index||[]).map(item=>safeRow(item)),
    meta:{...fields(page.meta,['title','model','effort','cwd','status','turnStatus','turnId','running','updatedAt','loadingHistory','temporary']),
      ...fields(page.session||page.meta,contextFields),requests:[]},files:[],
  });
  const dateOf=value=>{
    if(value===null||value===undefined||value==='')return 0;
    const n=Number(value),stamp=Number.isFinite(n)?(n<1e12?n*1000:n):Date.parse(value);
    return Number.isFinite(stamp)&&stamp>0?stamp:0;
  };
  const dayOf=stamp=>{if(!stamp)return '日期未知';const d=new Date(stamp);return [d.getFullYear(),String(d.getMonth()+1).padStart(2,'0'),String(d.getDate()).padStart(2,'0')].join('-');};
  const pageKey=(mode,p)=>JSON.stringify([mode,...Object.entries(p||{}).filter(([key])=>!['version','ifVersion','known','omitTurn','turnLimit','waitMs'].includes(key)).sort()]);
  // Step order is local to a process. Only the latest reader can join
  // additional contiguous rows preceding its window on the gateway.
  const processLimit=params=>params.after==='latest'?100:Math.min(params.limit||20,100);
  function processKeys(params,pages,page){
    const steps=new Map();
    for(const [key,value] of pages){
      const [mode,...pairs]=JSON.parse(key);
      if(mode!=='process'||Object.fromEntries(pairs).key!==params.key)continue;
      for(const item of value.index||[])steps.set(item.key,item.order);
    }
    const latest=params.after==='latest',backward=latest||!!params.before;
    const cursor=params.before||(!latest&&params.after),limit=processLimit(params);
    const edge=cursor?steps.get(cursor):-1,direction=backward?-1:1;
    if(edge===undefined){
      const keys=(page?.index||[]).map(item=>item.key);
      return backward?keys.reverse():keys;
    }
    return [...steps].filter(([,order])=>latest||direction*(order-edge)>0&&Math.abs(order-edge)<=limit)
      .sort((a,b)=>direction*(a[1]-b[1])).slice(0,limit).map(([key])=>key);
  }
  function processHints(out,params,rows){
    const held=new Set(out.getAll('known').map(value=>value.split(':')[0]));
    const extra=out.toString();
    let size=new URLSearchParams({mode:'process',...params}).toString().length+(extra?extra.length+1:0);
    for(const row of rows){
      if(!row||!row.version||row.textRef||held.has(row.key)||out.bans?.has(row.turnId))continue;
      const value=row.key+':'+row.version;
      size+=1+new URLSearchParams({known:value}).toString().length;
      if(size>6500||held.size===100)break;
      out.append('known',value);held.add(row.key);
    }
  }
  // The reply being read is one page, regardless of how many transport blocks
  // it takes. Keep its block references only for the active conversation.
  const runningPage=pageKey('body',{}),recentPage=pageKey('recent',{});
  const processHeader=(memory,key)=>memory?.rows.get(key)||memory?.pages.get(recentPage)?.index.find(item=>item.key===key);
  const running=row=>row?.role==='assistant'&&row.bodyHash&&['inProgress','active'].includes(row.turnStatus);
  const native=()=>window.CodexBridgeNativeOffline;
  const isPhone=()=>!!(native()||typeof BridgeHost!=='undefined'&&BridgeHost.isNativeApp());
  // Native bridges bound each message, in bytes on iOS. Large history pages
  // can include many messages from the same turn, so split within a turn too.
  function* nativeBatches(turns){
    const encoder=new TextEncoder();
    let batch=[],bytes=0;
    for(const {id,questionTime,messages} of turns){
      let part;
      for(const message of messages){
        const size=encoder.encode(JSON.stringify(message)).length+id.length*4+96;
        if(batch.length&&bytes+size>1500000){yield batch;batch=[];bytes=0;part=null;}
        if(!part){part={id,questionTime,messages:[]};batch.push(part);}
        part.messages.push(message);bytes+=size;
      }
    }
    if(batch.length)yield batch;
  }
  class SessionCache {
    deferred=new Map();
    titles=new Map();
    catalogQueue=new Map();
    constructor(disk){
      this.disk=disk;this.epoch=0;this.warm=new Map();
      if(typeof BroadcastChannel==='function'){
        this.channel=new BroadcastChannel('bridge-chat-cache-events');
        this.channel.onmessage=event=>{
          if(event.data?.turnsByScope)this.cleared(event.data.turnsByScope,false);
        };
      }
      try{this.epoch=Number(sessionStorage.getItem('bridge-cache-access-epoch'))||0;}catch{}
      this.verified=new Set();this.seeded=new Map();this.scopes=new Map();this.generation=0;this.pending=new Map();this.resident=new Map();
    }
    supported(){return !!this.owner;}
    requireValidation(){
      this.epoch++;this.warm.clear();this.verified.clear();this.runningScope=null;
      for(const memory of this.resident.values()){
        // The incremented epoch invalidates body access. Keep only the
        // capability to offer preview hashes on the next authorized read.
        // A null epoch still suppresses hints rejected by older gateways.
        delete memory.frame;delete memory.retained;delete memory.nativeReply;
        for(const key of memory.pages.keys())if(JSON.parse(key)[0]==='body')memory.pages.delete(key);
      }
      try{sessionStorage.setItem('bridge-cache-access-epoch',String(this.epoch));}catch{}
    }
    permitted(scope){
      if(this.verified.has(scope))return true;
      if(!this.login||isPhone())return false;
      try{return sessionStorage.getItem('bridge-cache-access:'+scope)===this.login+':'+this.epoch;}catch{return false;}
    }
    confirm(scope){
      this.verified.add(scope);
      if(this.login&&!isPhone())try{sessionStorage.setItem('bridge-cache-access:'+scope,this.login+':'+this.epoch);}catch{}
    }
    scope(provider,host,session,legacyScope){
      if(!this.owner||!provider||!session)return '';
      const scope=JSON.stringify([this.owner.gatewayId,this.owner.identity,provider,host||'local',session]);
      const previous=this.scopes.get(scope)||{};
      this.scopes.set(scope,{...previous,sessionId:JSON.stringify([provider,host||'local',session]),legacyScope:legacyScope||previous.legacyScope});
      return scope;
    }
    async bind(auth){
      const sync=auth?.sessionSync,valid=sync?.version===1&&/^[a-f0-9]{32}$/.test(sync.gatewayId)&&/^[a-f0-9]{64}$/.test(sync.identity);
      this.sessionEvents=valid&&auth.sessionEvents===1;
      // Old pages defer controls together with disjoint history. Negotiate
      // narrower windows again on each connection, including a downgrade.
      this.adaptiveSync=valid&&auth.adaptiveSync===1;
      this.adaptiveHistory=this.adaptiveSync&&auth.adaptiveHistory===1;
      this.processTip=this.adaptiveSync&&auth.processTip===1;
      this.processTipTail=this.processTip&&auth.processTipTail===1;
      // The v1 cache namespace predates bounded recent reads. Only the
      // gateways advertising session subscriptions support both.
      this.prefetchTurns=valid&&Array.isArray(auth.updateTopics)&&auth.updateTopics.includes('session');
      const tag=auth?.listCacheIdentity||'';
      if(this.owner?.gatewayId===sync?.gatewayId&&this.owner?.identity===sync?.identity&&tag===this.login&&valid)return;
      this.generation++;this.warm.clear();this.verified.clear();this.seeded.clear();this.scopes.clear();this.resident.clear();this.runningScope=null;
      this.deferred.clear();this.titles.clear();this.catalogQueue.clear();this.nativeReady=null;
      this.owner=valid?{gatewayId:sync.gatewayId,identity:sync.identity}:null;this.login=tag;this.name=auth?.computer?.name||'';
      window.BridgeSyncPrefetch?.reset();
      if(this.owner){this.lastOwner=this.owner;this.nativeState=null;
        void this.disk.open();
        if(!this.hasLegacy&&globalThis.indexedDB?.databases)
          this.hasLegacy=indexedDB.databases().then(names=>names.some(db=>db.name==='bridge-chat-history')).catch(()=>true);
        try{sessionStorage.setItem('bridge-last-cache-owner',JSON.stringify(this.owner));}catch{}
        if(native()){
          const owner=this.owner;
          this.nativeReady=this.event('auth',{status:'valid'}).then(state=>{if(this.owner===owner)this.nativeState=state;return state;}).catch(()=>null);
        }
      }
    }
    async suspend(status){
      const owner=this.owner||this.lastOwner||(()=>{try{return JSON.parse(sessionStorage.getItem('bridge-last-cache-owner'));}catch{return null;}})();
      this.generation++;this.requireValidation();this.seeded.clear();this.scopes.clear();this.resident.clear();this.owner=null;this.nativeState=null;
      this.deferred.clear();this.titles.clear();this.catalogQueue.clear();this.nativeReady=null;
      window.BridgeSyncPrefetch?.reset();
      if(owner&&native())await native().request({type:'auth',...owner,status}).catch(()=>{});
    }
    event(type,extra={}){return native().request({type,...this.owner,...extra});}
    updateNativeState(state){
      const changed=this.nativeState?.clearRevision!==undefined&&this.nativeState.clearRevision!==state.clearRevision;
      if(changed){
        this.deferred.clear();this.titles.clear();this.catalogQueue.clear();
        for(const memory of this.resident.values())delete memory.nativeReply;
      }
      this.nativeState=state;
      return changed;
    }
    async catalog(provider,rows){
      if(!this.owner||!native()||rows&&window.OfflineChatReader?.enabled)return;
      if(this.nativeState&&this.nativeState.sessionCatalog!==1)return;
      for(const row of rows||[]){
        if(!row.id)continue;
        const id=JSON.stringify([provider,provider==='codex'?row.host||'local':'local',row.id]);
        const title=String(row.title||'').slice(0,512).replace(/[\uD800-\uDBFF]$/,'');
        if(id.length<=4096&&this.titles.get(id)!==title)this.catalogQueue.set(id,title);
      }
      const owner=this.owner,state=this.nativeState||await this.nativeReady;
      if(state?.sessionCatalog!==1||state.clearRevision===undefined)return;
      const current=()=>owner===this.owner&&state.clearRevision===this.nativeState?.clearRevision;
      while(this.catalogQueue.size&&current()){
        const sessions=[];
        for(const [id,title] of this.catalogQueue){
          sessions.push({id,title});this.catalogQueue.delete(id);
          if(sessions.length===100)break;
        }
        try{
          await this.event('catalog',{sessions,clearRevision:state.clearRevision});
          if(current())for(const {id,title} of sessions)this.titles.set(id,title);
        }catch{
          if(current())for(const {id,title} of sessions)if(!this.catalogQueue.has(id))this.catalogQueue.set(id,title);
          break;
        }
      }
    }
    active(scope){return !!this.owner&&this.scopes.has(scope);}
    memory(scope){
      let memory=this.resident.get(scope);
      if(!memory){
        memory={rows:new Map(),pages:new Map(),bans:new Set(),revision:0};this.resident.set(scope,memory);
        if(this.resident.size>20){
          const victim=[...this.resident.keys()].find(key=>!this.isWarm(key)&&key!==this.runningScope);
          this.resident.delete(victim);
        }
      }
      return memory;
    }
    isWarm(scope){
      const view=this.warm.get(scope);
      if(!view)return false;
      if(view.until>Date.now()&&view.frame===this.resident.get(scope)?.frame?.token)return true;
      this.warm.delete(scope);return false;
    }
    rememberWindow(scope,frame,index){
      // Only pin already authorized metadata. No background fetch, owner
      // lease, CLI process or extra subscription survives a chat switch.
      this.warm.delete(scope);
      const recent=[...this.warm.keys()].filter(key=>this.isWarm(key));
      if(recent.length>=3)this.warm.delete(recent.find(key=>!this.warm.get(key).running)||recent[0]);
      this.warm.set(scope,{frame,until:Date.now()+295000,running:index.some(row=>['inProgress','active'].includes(row.turnStatus))});
    }
    onlineKnown(scope,mode,params={},source='manual'){
      const out=new URLSearchParams(),memory=this.memory(scope);
      Object.assign(out,{network:true,generation:this.generation,epoch:this.epoch,source,revision:memory.revision,
        clearRevision:this.nativeState?.clearRevision,nativeBinding:this.nativeReady,resident:new Map(memory.rows),bans:new Set(memory.bans)});
      if(!this.active(scope)){out.skip=true;return out;}
      if(source==='manual'&&(mode==='recent'||mode==='body')&&this.runningScope!==scope){
        const previous=this.resident.get(this.runningScope);
        if(previous){previous.pages.delete(runningPage);delete previous.nativeReply;}
        this.runningScope=scope;
      }
      if(mode==='process')for(const turn of this.nativeState?.tombstones?.[this.scopes.get(scope)?.sessionId]||[])out.bans.add(turn);
      if(mode==='process'&&out.bans.size){
        const group=processHeader(memory,params.key);
        if(!group||out.bans.has(group.turnId)){out.skip=true;return out;}
      }
      if(source!=='manual'&&['recent','older','range'].includes(mode))
        for(const turn of memory.bans)out.append('omitTurn',turn);
      const page=memory.pages.get(pageKey(mode,params));
      out.cold=!page;
      if(mode==='body'){out.body=page;return out;}
      out.warm=mode==='recent'&&source!=='prefetch'&&!memory.bans.size&&this.isWarm(scope);
      let hints=out.warm?memory.frame.index.map(item=>memory.rows.get(item.key)).filter(Boolean):[...memory.rows.values()].slice(-80);
      // A foreground open can overtake the archive commit. Offer only
      // row validators, never a page, file grants or local preview access.
      const pending=this.pending.get(scope)?.prefetch,check=pending?.validation;
      if(check&&mode==='recent'&&source==='manual'&&this.prefetchTurns&&!page&&!hints.length&&!memory.bans.size&&
         check.generation===this.generation&&check.epoch===this.epoch&&check.bans?.size===0&&
         check.memoryRevision===memory.revision&&check.clearRevision===out.clearRevision&&
         check.resident&&check.resident.size+pending.rows.length<=80){
        out.resident=new Map(check.resident);
        for(const row of pending.rows)if(!row.textRef)out.resident.set(row.key,safeRow(row));
        hints=[...out.resident.values()];out.prefetched=!!hints.length;out.cold=!out.prefetched;
      }
      if(page?.version&&!out.bans.size&&page.index?.every(row=>{
        const held=memory.rows.get(row.key);
        return held?.version===row.version&&!held?.textRef;
      }))out.set('ifVersion',page.version);
      if(mode==='process'){
        const rows=processKeys(params,memory.pages,page).map(key=>memory.rows.get(key));
        processHints(out,params,rows);
        return out;
      }
      for(const row of hints){
        if(source!=='manual'&&memory.bans.has(row.turnId))continue;
        out.append('known',row.key+':'+row.version);
      }
      // The next response may send a complete page if the resident hints exceed the URL budget.
      if(out.toString().length>6500){out.delete('known');out.delete('ifVersion');out.delete('omitTurn');}
      return out;
    }
    rememberPage(memory,key,value){
      memory.pages.delete(key);memory.pages.set(key,value);
      if(memory.pages.size>30){
        const victim=[...memory.pages.keys()].find(name=>name!==runningPage&&name!==recentPage);
        memory.pages.delete(victim);
      }
    }
    onlinePage(scope,mode,params,wire,validation,tipVersion){
      if(!this.active(scope)||validation.generation!==this.generation||validation.epoch!==this.epoch)return {discarded:true};
      const memory=this.memory(scope);
      if(validation.revision!==memory.revision)return {discarded:true};
      if(mode==='body'){
        if(wire.notModified)return this.residentBody(scope,params.key,params.offset)||null;
        const row=memory.rows.get(wire.key),held=memory.pages.get(runningPage);
        if(scope===this.runningScope&&validation.source!=='prefetch'&&running(row)&&row.version===wire.version){
          const parts=held?.key===row.key&&held.turnId===row.turnId?held.parts:new Map();
          parts.set(wire.offset,wire);
          this.rememberPage(memory,runningPage,{key:row.key,turnId:row.turnId,parts});
        }else{
          if(held?.key===wire.key&&wire.next===null&&row?.version===wire.version&&validation.source!=='prefetch')
            memory.pages.delete(runningPage);
          this.rememberPage(memory,pageKey(mode,params),wire);
        }
        return wire;
      }
      const prior=memory.pages.get(pageKey(mode,params)),index=wire.index||(wire.notModified?prior?.index:null);
      if(!Array.isArray(index))return wire;
      const updates=new Map((wire.rows||wire.items||[]).map(row=>[row.key,row])),rows=[],kept=[];
      for(const item of index){
        if(validation.source!=='manual'&&memory.bans.has(item.turnId))continue;
        const content=updates.get(item.key)||validation.resident.get(item.key);
        if(content?.version!==item.version||content.textRef)return null;
        const row=indexedRow(content,item);rows.push(row);kept.push(item);
      }
      for(const key of wire.deleted||[]){
        if(mode!=='older'&&mode!=='range'||memory.rows.get(key)===validation.resident.get(key))memory.rows.delete(key);
      }
      const held=memory.pages.get(runningPage);
      if(held){
        const prev=memory.rows.get(held.key),row=rows.find(item=>item.key===held.key);
        const replaced=row&&(!row.truncated||row.turnId!==held.turnId||row.role!=='assistant');
        // Keep the last running version until a changed final answer has read
        // its verified prefix. A status-only completion needs no further read.
        if(!prev||mode==='recent'&&!row||replaced||row&&row.version===prev.version&&!running(row)){
          memory.pages.delete(runningPage);
        }else if(row&&row.bodyChars<prev.bodyChars){
          for(const offset of held.parts.keys())if(offset>=row.bodyChars)held.parts.delete(offset);
        }
      }
      for(const row of rows){
        const prior=memory.rows.get(row.key);
        // A range started before a live update must not replace its newer
        // first screen in memory. The caller still checks its own read token.
        if((mode==='older'||mode==='range')&&prior&&prior!==validation.resident.get(row.key))continue;
        const saved={...safeRow(row),...fields(row,['bodyBase','baseChars','bodyTail']),
          ...(row.bodyTail?{tailFiles:row.tailFiles||wire.files||[]}:{})};
        // Several authenticated appends can land before the next paint. Join
        // their suffixes against the last held block, keeping the individual
        // wire versions for archive commits. Never splice file grants.
        if(saved.bodyTail&&prior?.bodyTail&&prior.version===saved.bodyBase&&prior.bodyChars===saved.baseChars&&
           prior.turnId===row.turnId&&prior.role===row.role&&!prior.tailFiles?.length&&!saved.tailFiles.length&&
           !prior.attachments?.length&&!row.attachments?.length&&prior.bodyTail.length+saved.bodyTail.length<=blockChars){
          const offset=Math.floor((prior.baseChars-1)/blockChars)*blockChars;
          const last=this.residentBody(scope,row.key,offset);
          if(last?.version===prior.bodyBase&&last?.next===null&&!last.attachments&&!last.files?.length)
            Object.assign(saved,{bodyBase:prior.bodyBase,baseChars:prior.baseChars,bodyTail:prior.bodyTail+saved.bodyTail});
        }
        memory.rows.delete(row.key);memory.rows.set(row.key,saved);
      }
      if(wire.bodySync===1)memory.bodyEpoch=this.epoch;
      if(mode==='recent'&&wire.frame&&kept.length===index.length){
        memory.frame={token:wire.frame,index:index.map(item=>({...item})),turns:wire.turns||[]};
        if(wire.warm===true&&validation.source!=='prefetch')this.rememberWindow(scope,wire.frame,index);
      }
      if(memory.rows.size>400){
        const recent=mode==='recent'?kept:memory.pages.get(recentPage)?.index||[];
        const pinned=new Set(recent.slice(-400).map(item=>item.key));
        for(const key of memory.rows.keys()){
          if(memory.rows.size<=400)break;
          if(!pinned.has(key))memory.rows.delete(key);
        }
      }
      if(validation.source==='manual')for(const row of rows)memory.bans.delete(row.turnId);
      const page={...wire,index:kept,rows,...(mode==='process'?{items:rows}:{})};
      const saved=safePage(page);
      if(mode==='process'&&params.after==='latest'){
        // Bind this text preview to the exact summary used for the read.
        const header=processHeader(memory,params.key);
        if(header?.kind==='processPage'&&(tipVersion||validation.resident.get(params.key)?.version)===header.version)
          saved.groupVersion=header.version;
      }
      this.rememberPage(memory,pageKey(mode,params),saved);
      return page;
    }
    async hydrateOnline(scope,wire,validation){
      const rows=await this.disk.get(scope,'row',(wire.index||[]).map(row=>row.key));
      return {...validation,resident:new Map([...validation.resident,...rows.filter(Boolean).map(row=>[row.key,row])])};
    }
    async localPreview(scope){
      if(!this.active(scope))return null;
      const owner=this.owner,gen=this.generation,epoch=this.epoch;
      const memory=this.resident.get(scope),saved=memory?.pages.get(pageKey('recent',{}));
      if((native()||this.permitted(scope))&&saved?.index?.length&&saved.index.every(item=>!memory.bans.has(item.turnId)&&memory.rows.get(item.key)?.version===item.version)){
        const previewProcesses=new Map();
        for(const turn of saved.turns||[])for(const group of turn.processes||[]){
          if(!['active','inProgress'].includes(turn.status)||!group.version||memory.bans.has(turn.id))continue;
          const last=memory.pages.get(pageKey('process',{key:group.processCursor,after:'latest'}));
          if(last?.groupVersion!==group.version)continue;
          const rows=[];
          for(const item of last.index.slice(-20)){
            const row=memory.rows.get(item.key);
            if(row?.turnId!==turn.id||row.version!==item.version||row.attachments?.length||row.textRef||row.interaction)break;
            rows.push(fields(row,['key','version','turnId','role','kind','phase','order','title','toolName','activityType','text','status','timestamp','model','effort']));
          }
          if(rows.length&&rows.length===Math.min(last.index.length,20))previewProcesses.set(group.key,rows);
        }
        return {...saved,previewProcesses,rows:saved.index.map(item=>indexedRow(memory.rows.get(item.key),item)),files:[],
          meta:{...saved.meta,requests:[]}};
      }
      if(!native())return this.read(scope,'recent',{});
      const state=await this.nativeReady;
      const current=()=>owner===this.owner&&gen===this.generation&&epoch===this.epoch&&this.active(scope);
      if(state?.recordPages!==1||!current())return null;
      for(let attempt=0;attempt<30&&current();attempt++){
        const payload=await this.event('read',{page:true,sessionId:this.scopes.get(scope)?.sessionId});
        if(!current())return null;
        const page=payload?.page;
        if(page?.recordPage!==1)return null;
        if(page.rows?.length||page.turns?.length)this.scopes.get(scope).nativeHasHistory=true;
        if(!page.migrating||page.rows?.length||page.turns?.some(turn=>turn.processes?.length))
          return window.OfflineChatReader?.projectPage(page)||null;
        await new Promise(resolve=>setTimeout(resolve,150));
      }
      return null;
    }

    async localProcessHints(scope,params,known,current){
      const limit=processLimit(params);
      if(known.getAll('known').length>=limit)return null;
      const deadline=Date.now()+50;
      const valid=()=>Date.now()<=deadline&&current()&&this.active(scope)&&known.epoch===this.epoch&&
        known.generation===this.generation&&known.revision===this.resident.get(scope)?.revision&&
        known.clearRevision===this.nativeState?.clearRevision;
      // A wider backfill can reuse up to four adjacent, older 20-step pages.
      // Follow only the saved previous cursors, never scan the entire archive.
      const entries=[];
      let request=params;
      for(let i=0;i<4&&entries.length<limit&&valid();i++){
        const keys=[pageKey('process',request)];
        if(request.limit){
          const {limit,...previous}=request;
          keys.push(pageKey('process',previous));
        }
        const page=(await this.disk.get(scope,'page',keys)).find(Boolean);
        if(!page?.index?.length)break;
        entries.push(...(params.before||params.after==='latest'?[...page.index].reverse():page.index));
        if(!params.before||!params.limit||!page.previous||page.previous===request.before)break;
        request={key:params.key,before:page.previous};
      }
      if(!entries.length||!valid())return null;
      const keys=entries.slice(0,limit).map(item=>item.key).filter(key=>!known.resident.has(key));
      if(!keys.length)return null;
      const rows=await this.disk.get(scope,'row',keys);
      if(!valid())return null;
      const resident=new Map(known.resident);
      for(const row of rows)if(row&&!known.bans.has(row.turnId))resident.set(row.key,row);
      const hints=Object.assign(new URLSearchParams(known),known,{resident});
      processHints(hints,params,entries.slice(0,limit).map(item=>resident.get(item.key)));
      return hints;
    }

    async localHints(scope,mode,params,known,preview,current=()=>true){
      // A cold WebView may have persistent rows even when the native port is
      // still starting. Only advertise their versions, never grant local access.
      if(mode==='process')return this.localProcessHints(scope,params,known,current);
      const page=(await this.disk.get(scope,'page',[pageKey(mode,params)]))[0];
      const rows=page?.index?.length?await this.disk.get(scope,'row',page.index.slice(-80).map(item=>item.key)):
        mode==='recent'?(await preview)?.rows?.slice(-80).filter(row=>/^[0-9a-f]{24}-\d+$/.test(row.key)&&
          /^[0-9a-f]{24}$/.test(row.version)&&!row.attachments?.length&&row.turnId&&['assistant','user'].includes(row.role)).map(safeRow):null;
      if(!rows?.length)return null;
      const hints=new URLSearchParams(known);
      const resident=new Map(known.resident);
      for(const row of rows){
        if(!row||resident.has(row.key)||known.bans.has(row.turnId))continue;
        resident.set(row.key,row);hints.append('known',row.key+':'+row.version);
      }
      if(hints.getAll('known').length>100||hints.toString().length>6500)return null;
      return Object.assign(hints,known,{resident});
    }

    residentBody(scope,key,offset){
      const pages=this.resident.get(scope)?.pages,held=pages?.get(runningPage);
      const part=held&&held.key===key?held.parts.get(offset):null;
      return part||pages?.get(pageKey('body',{key,offset}));
    }
    async nativePart(scope,body,source){
      const {key,version,offset}=body,memory=this.memory(scope),revision=this.nativeState?.clearRevision;
      // The preview and the online reader can advance at different rates.
      // Share only one foreground reply and drop each block once both used it.
      const preview=source==='preview';
      let reply;
      if(scope===this.runningScope&&source!=='prefetch'&&revision!==undefined){
        reply=memory.nativeReply;
        if(!reply||reply.key!==key||reply.version!==version||reply.revision!==revision){
          reply=null;
          if(preview)reply=memory.nativeReply={key,version,revision,parts:new Map()};
        }
      }
      const held=reply?.parts.get(offset);
      if(held){
        if(held.preview!==preview)reply.parts.delete(offset);
        return held.read;
      }
      const read=this.event('read',{sessionId:this.scopes.get(scope).sessionId,body}).then(seed=>{
        const part=seed?.body;
        if(revision!==this.nativeState?.clearRevision||!part||part.key!==key||part.version!==version||
           part.offset!==offset||typeof part.text!=='string')return null;
        const value=fields(part,['key','version','offset','next','text']);
        if(part.noReferences===true)value.files=[];
        return value;
      }).catch(()=>null);
      reply?.parts.set(offset,{preview,read});
      const part=await read;
      const entry=reply?.parts.get(offset);
      if(entry?.read===read){
        if(!part)reply.parts.delete(offset);
        else if(preview)entry.text=part.text;
      }
      return part;
    }
    previewHints(scope,row,offset,count){
      const memory=this.resident.get(scope),reply=memory?.nativeReply,info=this.scopes.get(scope);
      if(!info||scope!==this.runningScope||!reply||reply.key!==row.key||reply.version!==row.version||
         reply.revision!==this.nativeState?.clearRevision||memory.bans.has(row.turnId)||
         this.nativeState.tombstones?.[info.sessionId]?.includes(row.turnId))return null;
      // Never treat the preview as an authorized block or restore its file grants.
      const hints=Array.from({length:count},(_,i)=>{
        const text=reply.parts.get(offset+i*blockChars)?.text;
        return text?{text}:null;
      });
      return hints.some(Boolean)?hints.map((hint,i)=>this.residentBody(scope,row.key,offset+i*blockChars)||hint):null;
    }
    async bodyWindow(scope,row,offset,count,validation,progress){
      const memory=this.memory(scope),info=this.scopes.get(scope);
      const valid=()=>this.active(scope)&&validation.generation===this.generation&&validation.epoch===this.epoch&&
        validation.revision===memory.revision&&this.resident.get(scope)===memory&&!memory.bans.has(row.turnId);
      if(!valid())return null;
      const keys=Array.from({length:count},(_,i)=>pageKey('body',{key:row.key,offset:offset+i*blockChars}));
      const recent=keys.map((_,i)=>this.residentBody(scope,row.key,offset+i*blockChars));
      if(this.nativeState?.tombstones?.[info.sessionId]?.includes(row.turnId))
        return validation.source==='manual'?keys.map(()=>null):false;
      if(validation.source!=='prefetch'&&recent.every((part,i)=>part?.version===row.version||
         row.bodyBase&&(part?.version===row.bodyBase||row.bodyTail&&offset+i*blockChars>=row.baseChars)))return recent;
      const state=await this.state(scope);
      if(!valid()||isPhone()&&(!state||validation.source==='prefetch'&&!state.allowPrefetch))return null;
      const select=(part,i)=>part?.key===row.key&&part.offset===offset+i*blockChars&&
        (!part.turnId||part.turnId===row.turnId)?part:null;
      const parts=recent.map(select);
      const hidden=removed=>removed?.includes(row.turnId)||state?.tombstones?.[info.sessionId]?.includes(row.turnId);
      // A slow transaction can finish one block at a time. Never report even
      // a partial window before its own deletion marker has been checked.
      let visible=false;
      await this.disk.readRefs(scope,[['local','removed'],...keys.map(key=>['chunk',key])],(index,value)=>{
        if(index===0)visible=!hidden(value);
        else{
          const i=index-1;
          parts[i]=select(value?.version===row.version?value:recent[i]||value,i);
        }
        if(visible&&valid())progress?.(parts.some(Boolean)?parts:undefined);
      });
      if(!valid())return false;
      if(!visible)return validation.source==='manual'?keys.map(()=>null):false;
      // A new WebView origin can have an empty IndexedDB and an intact native archive.
      if(native()&&state.recordPages===1&&state.hasCachedSession!==false&&info.nativeHasHistory){
        progress?.(parts);
        await Promise.all(parts.map(async(part,i)=>{
          if(part||!valid())return;
          const body={key:row.key,version:row.version,offset:offset+i*blockChars};
          const value=await this.nativePart(scope,body,validation.source);
          if(!valid())return;
          parts[i]=value;
          progress?.(parts);
        }));
      }
      return valid()?parts:null;
    }

    async previewBody(scope,params){
      if(!this.active(scope))return null;
      const owner=this.owner,gen=this.generation,epoch=this.epoch,memory=this.memory(scope),revision=memory.revision;
      const current=()=>this.active(scope)&&owner===this.owner&&gen===this.generation&&epoch===this.epoch&&
        memory===this.resident.get(scope)&&revision===memory.revision;
      let body;
      if(native()){
        const state=await this.nativeReady;
        if(state?.recordPages!==1||!current())return null;
        body=await this.nativePart(scope,fields(params,['key','version','offset']),'preview');
      }else body=await this.read(scope,'body',params);
      if(!current())return null;
      if(body?.key!==params.key||body.version!==params.version||body.offset!==params.offset)return null;
      // Archive text is a read-only preview, never fresh file or action authority.
      return {...fields(body,['key','version','offset','text','next']),files:[]};
    }

    async state(scope){
      if(!isPhone())return {};
      if(!native()||!this.active(scope))return null;
      try{
        const state=await this.event('state',{sessionId:this.scopes.get(scope).sessionId});
        if(!state||!this.active(scope))return null;
        const changed=this.updateNativeState(state);
        await this.applyNativeClear(scope,state,changed);
        return state;
      }catch{return null;}
    }
    async applyNativeClear(scope,state,announce=true){
      const session=this.scopes.get(scope)?.sessionId||JSON.stringify(JSON.parse(scope).slice(2));
      const gone=state?.tombstones?.[session]||[];
      if(!gone.length)return;
      const rev=await this.revision(scope),[removed]=await this.disk.get(scope,'local',['removed']);
      const fresh=gone.filter(turn=>!removed?.includes(turn));if(!fresh.length)return;
      const ops=await this.clearTurns(scope,fresh);
      ops.push(record(scope,'local','removed',[...new Set([...(removed||[]),...fresh])]),
        record(scope,'local','revision',rev+1));
      if(await this.disk.change(scope,ops,rev)){
        if(announce)this.cleared({[scope]:fresh});
        const [catalog]=await this.disk.get(scope,'catalog',['session']);
        const legacy=this.scopes.get(scope)?.legacyScope||catalog?.legacyScope;
        if(legacy)await window.BridgeChatHistoryCache?.forget(legacy);
      }
    }
    cleared(turnsByScope,broadcast=true){
      if(!Object.keys(turnsByScope).length)return;
      for(const [scope,turns] of Object.entries(turnsByScope)){
        const memory=this.resident.get(scope);if(!memory)continue;
        memory.revision++;for(const turn of turns)memory.bans.add(turn);
        for(const [key,row] of memory.rows)if(memory.bans.has(row.turnId))memory.rows.delete(key);
        memory.pages.clear();this.warm.delete(scope);delete memory.frame;delete memory.retained;delete memory.nativeReply;
      }
      const detail={turnsByScope};
      if(broadcast)this.channel?.postMessage(detail);
      window.dispatchEvent(new CustomEvent('bridge-cache-cleared',{detail}));
    }
    async clearTurns(scope,ids){
      const turns=new Set(ids),ops=ids.map(turn=>({field:'turn',value:turn}));
      for(const page of await this.disk.list('page',scope)){
        if(!page.value.index.some(item=>turns.has(item.turnId)))continue;
        const body={...page.value,version:null,index:page.value.index.filter(item=>!turns.has(item.turnId)),
          turns:(page.value.turns||[]).filter(turn=>!turns.has(turn.id))};
        ops.push(record(scope,'page',page.key,body));
      }
      return ops;
    }
    async nativeChanged(){
      if(!this.owner||!native())return;
      // The page can bind before Android transfers its native message port.
      // A later native state publication retries that authenticated binding,
      // including when there are no cleared records to reconcile.
      const owner=this.owner,ready=this.event('state');
      this.nativeReady=ready.catch(()=>null);
      const state=await ready;
      if(!state||this.owner!==owner)return;
      const changed=this.updateNativeState(state);
      if(!changed){
        if(this.catalogQueue.size)void this.catalog();
        const queued=[...this.deferred.values()];this.deferred.clear();
        for(const retry of queued)retry();
      }
      if(!Object.values(state.tombstones||{}).some(ids=>ids.length))return;
      const catalogs=await this.disk.list('catalog');
      for(const {scope} of catalogs){
        const [gateway,identity]=JSON.parse(scope);
        if(gateway===owner.gatewayId&&identity===owner.identity)await this.applyNativeClear(scope,state,changed);
      }
    }
    legacy(scope,legacyScope){
      if(!this.active(scope))return;
      if(!this.seeded.has(scope))this.seeded.set(scope,this.importLegacy(scope,legacyScope));
      return this.seeded.get(scope);
    }
    async importLegacy(scope,legacyScope){
      const gen=this.generation;
      const ops=[];
      // Old cache keys were bound to the current gateway instance and login secret digest.
      let parts;try{parts=JSON.parse(legacyScope);}catch{}
      if(parts?.[0]===this.login&&parts.at(-1)===JSON.parse(scope).at(-1)&&(isPhone()||!this.hasLegacy||await this.hasLegacy)){
        const old=await window.BridgeChatHistoryCache?.read(legacyScope,'timeline-recent-v1');
        // Desktop snapshots contain native messages without timeline versions.
        // Offer only hashes of locally held text; the server can confirm an exact match.
        if(old?.messages&&globalThis.crypto?.subtle){
          const held=new Map();
          await Promise.all(old.messages.slice(-40).map(async row=>{
            if(!row.text||typeof row.text!=='string')return;
            const bytes=new TextEncoder().encode(row.text);
            const hash=new Uint8Array(await crypto.subtle.digest('SHA-256',bytes));
            const token=Array.from(hash.slice(0,12),b=>b.toString(16).padStart(2,'0')).join('');
            held.set(token,row.text);
          }));
          if(gen===this.generation&&this.active(scope))this.scopes.get(scope).held=held;
        }
        for(const row of old?.rows||[]){
          if(/^[a-f0-9]{24}-[0-9]+$/.test(row.key)&&/^[a-f0-9]{24}$/.test(row.version)&&row.turnId)
            ops.push(record(scope,'row',row.key,safeRow(row),row.turnId));
        }
      }
      if(native()){
        try{
          const seed=await this.event('read',{sessionId:this.scopes.get(scope).sessionId});
          if(seed?.turns?.length&&this.active(scope))this.scopes.get(scope).nativeHasHistory=true;
          for(const turn of seed?.turns||[])for(const message of turn.messages||[]){
            if(message.row?.key!==message.key||message.row?.version!==message.version)continue;
            ops.push(record(scope,'row',message.key,safeRow(message.row),turn.id));
            for(const body of message.bodyParts||[]){
              const part={...fields(body,['offset','text','next']),key:message.key,version:message.version,turnId:turn.id};
              ops.push(record(scope,'chunk',pageKey('body',{key:message.key,offset:body.offset}),part,turn.id,message.key));
            }
          }
        }catch{}
      }
      if(!ops.length||gen!==this.generation||!this.active(scope))return;
      const state=await this.state(scope),rev=await this.revision(scope),[hot]=await this.disk.get(scope,'local',['hot']);
      if(isPhone()&&!state)return;
      const bans=await this.bans(scope,state),kept=ops.filter(row=>!bans.has(row.turn));
      if(gen===this.generation&&this.active(scope))await this.disk.change(scope,[...kept,record(scope,'local','hot',
        [...new Set([...kept.filter(r=>r.kind==='row').map(r=>r.key),...(hot||[])])].slice(0,100))],rev);
    }
    async revision(scope){return (await this.disk.get(scope,'local',['revision']))[0]||0;}
    async bans(scope,state){
      const [local]=await this.disk.get(scope,'local',['removed']);
      return new Set([...(local||[]),...(state?.tombstones?.[this.scopes.get(scope)?.sessionId]||[])]);
    }
    async known(scope,mode,params={},source='manual'){
      const out=new URLSearchParams();out.generation=this.generation;out.epoch=this.epoch;out.source=source;
      if(!this.active(scope))return out;
      if(source==='prefetch'&&mode==='recent'){
        if(!this.prefetchTurns){out.skip=true;return out;}
        out.memoryRevision=this.memory(scope).revision;
      }
      if(native())await this.legacy(scope,this.scopes.get(scope).legacyScope);
      const state=await this.state(scope),key=pageKey(mode,params);
      const [rev,removed,initialHot,page]=await this.disk.readRefs(scope,[['local','revision'],['local','removed'],['local','hot'],['page',key]]);
      let hot=initialHot;
      if(!page&&!native()&&mode==='recent'&&source==='manual'&&this.scopes.get(scope)?.legacyScope&&(!this.hasLegacy||await this.hasLegacy)){
        await this.legacy(scope,this.scopes.get(scope).legacyScope);
        [hot]=await this.disk.get(scope,'local',['hot']);
      }
      out.revision=rev||0;out.clearRevision=state?.clearRevision;
      out.bans=new Set([...(removed||[]),...(state?.tombstones?.[this.scopes.get(scope)?.sessionId]||[])]);
      if(mode==='process'){
        out.process=params;
        const memory=this.resident.get(scope);
        for(const turn of memory?.bans||[])out.bans.add(turn);
        if(out.bans.size){
          const group=processHeader(memory,params.key)||(await this.disk.get(scope,'row',[params.key]))[0];
          if(!group||out.bans.has(group.turnId)){out.skip=true;return out;}
        }
      }
      if(isPhone()&&!state){out.skip=source==='prefetch';return out;}
      if(source==='prefetch'&&isPhone()&&!state?.allowPrefetch){out.skip=true;return out;}
      if(source!=='manual'&&out.bans.size&&['recent','older','range'].includes(mode)){
        if(out.bans.size>100){out.probe=true;out.append('indexOnly','1');}
        else for(const turn of out.bans)out.append('omitTurn',turn);
      }
      if(mode==='recent'&&source==='manual'){
        out.held=this.scopes.get(scope)?.held;
        for(const token of out.held?.keys()||[])out.append('heldText',token);
      }
      if(mode==='body'){
        const [part]=await this.disk.get(scope,'chunk',[key]);
        if(part&&part.version===params.version)out.set('ifVersion',part.version);
        return out;
      }
      if(native()&&!page&&(state?.hasCachedSession||this.scopes.get(scope)?.nativeHasHistory)){
        out.probe=true;out.set('indexOnly','1');out.scope=scope;out.source=source;
      }
      let keys=(page?.index||[]).map(row=>row.key);
      if(mode==='range'&&!page){
        const ranges=await this.disk.list('page',scope);
        const anchors=ranges.flatMap(r=>r.value.index||[]);
        const a=anchors.find(row=>row.key===params.start),b=anchors.find(row=>row.key===params.end);
        if(a&&b)keys=anchors.filter(row=>row.order>=a.order&&row.order<=b.order).map(row=>row.key);
      }else if(mode==='process'){
        const pages=(await this.disk.list('page',scope)).map(({key,value})=>[key,value]);
        pages.push(...(this.resident.get(scope)?.pages||[]));
        keys=processKeys(params,pages,page);
      }else if(mode!=='range')keys.push(...(hot||[]));
      keys=[...new Set(keys)];
      // Primary messages and individual steps carry text. Group headers carry only an index.
      keys=[...keys.filter(key=>!key.startsWith('process-')),...keys.filter(key=>key.startsWith('process-'))].slice(0,100);
      const rows=await this.disk.get(scope,'row',keys),versions=new Map();
      if(mode==='process'){
        const memory=this.resident.get(scope);
        for(let i=0;i<keys.length;i++)rows[i]=memory?.rows.get(keys[i])||rows[i];
      }
      out.resident=new Map(rows.filter(Boolean).map(row=>[row.key,row]));
      for(const row of rows){
        if(!row||out.bans.has(row.turnId))continue;
        versions.set(row.key,row.version);if(mode!=='process')out.append('known',row.key+':'+row.version);
      }
      if(page?.version&&!out.bans.size){
        const overflow=page.index.filter(item=>!versions.has(item.key));
        const extra=await this.disk.get(scope,'row',overflow.map(item=>item.key));
        for(const row of extra)if(row){versions.set(row.key,row.version);out.resident.set(row.key,row);}
        if(page.index.every(item=>versions.get(item.key)===item.version))out.set('ifVersion',page.version);
      }
      if(mode==='process')processHints(out,params,rows);
      else if(out.toString().length>6500&&['recent','older','range'].includes(mode)){
        out.probe=true;out.lookup=scope;out.delete('omitTurn');out.delete('known');out.delete('ifVersion');
        out.set('indexOnly','1');
      }
      return out;
    }
    async afterProbe(known,page){
      if(known.process&&page.index?.some(item=>known.bans.has(item.turnId)))
        return Object.assign(new URLSearchParams(),{skip:true});
      const scope=known.scope;
      if(scope){
        if(!this.active(scope)||known.generation!==this.generation||known.epoch!==this.epoch)return null;
        const state=await this.state(scope);
        if(!state||state.clearRevision!==known.clearRevision||await this.revision(scope)!==known.revision)return null;
        const sessionId=this.scopes.get(scope).sessionId;
        await this.event('merge',{sessionId,source:known.source,clearRevision:state.clearRevision,complete:false,
          syncedAt:Date.now(),turns:[],deletedKeys:[]});
        const keys=page.index.map(item=>item.key),rows=[];
        for(let first=0;first<keys.length;first+=100){
          const seed=await this.event('read',{sessionId,keys:keys.slice(first,first+100)});
          for(const turn of seed?.turns||[])for(const m of turn.messages||[]){
            if(m.row?.key===m.key&&m.row?.version===m.version&&!known.bans.has(turn.id))
              rows.push(record(scope,'row',m.key,safeRow(m.row),turn.id));
          }
        }
        if(!this.active(scope)||known.generation!==this.generation||!await this.disk.change(scope,rows,known.revision))return null;
      }
      const out=new URLSearchParams(known);
      out.delete('indexOnly');out.delete('ifVersion');
      for(const turn of new Set((page.index||[]).map(row=>row.turnId))){
        if(!known.process&&known.source!=='manual'&&known.bans.has(turn))out.append('omitTurn',turn);
      }
      if(scope||known.lookup){
        out.delete('known');
        const ordered=[...page.index.filter(r=>!r.key.startsWith('process-')),...page.index.filter(r=>r.key.startsWith('process-'))];
        let rows;
        if(known.restoring){
          const [removed,...saved]=await this.disk.readRefs(known.lookup,[['local','removed'],...ordered.map(row=>['row',row.key])]);
          for(const turn of removed||[])known.bans.add(turn);
          rows=saved;
        }else rows=await this.disk.get(scope||known.lookup,'row',ordered.map(row=>row.key));
        if(known.network){
          const memory=this.memory(scope||known.lookup);
          for(let i=0;i<rows.length;i++){
            const row=memory.rows.get(ordered[i].key);
            if(row?.version===ordered[i].version)rows[i]=row;
          }
        }
        out.resident=new Map(rows.filter(Boolean).map(row=>[row.key,row]));
        let held=0,offered=0;
        for(let i=0;i<rows.length;i++){
          const row=rows[i];
          if(!row||known.bans.has(row.turnId)||row.key!==ordered[i].key)continue;
          const same=row.version===ordered[i].version;
          if(same)held++;
          // A growing answer changed version, but its prefix may still match.
          if(!known.process&&(same||known.restoring&&row.bodyHash&&row.turnId===ordered[i].turnId)&&offered++<100)
            out.append('known',row.key+':'+row.version);
        }
        // Only claim a complete page after validating every stored row.
        if(held===page.index.length&&held&&!known.bans.size)out.set('ifVersion',page.version);
        if(known.process){
          const matched=rows.filter((row,i)=>row&&row.key===ordered[i].key&&row.version===ordered[i].version&&!known.bans.has(row.turnId));
          processHints(out,known.process,known.process.before||known.process.after==='latest'?matched.reverse():matched);
        }
      }
      Object.assign(out,{generation:known.generation,epoch:known.epoch,revision:known.revision,clearRevision:known.clearRevision,bans:known.bans,held:known.held});
      return out;
    }
    async read(scope,mode,params={}){
      if(!this.active(scope))return null;
      const gen=this.generation,epoch=this.epoch;
      if(!this.permitted(scope))return null;
      const state=await this.state(scope);
      if(isPhone()&&!state)return null;
      const key=pageKey(mode,params);
      const [removed,saved]=await this.disk.readRefs(scope,[['local','removed'],[mode==='body'?'chunk':'page',key]]);
      const bans=new Set([...(removed||[]),...(state?.tombstones?.[this.scopes.get(scope)?.sessionId]||[])]);
      if(mode==='body'){
        let part=saved;
        if(!part&&native()&&params.version){
          const row=(await this.disk.get(scope,'row',[params.key]))[0];
          if(row&&!bans.has(row.turnId)){
            const seed=await this.event('read',{sessionId:this.scopes.get(scope).sessionId,body:fields(params,['key','version','offset'])}).catch(()=>null);
            if(seed?.body?.key===params.key&&seed.body.version===params.version&&seed.body.offset===params.offset)
              part={...seed.body,turnId:row.turnId};
          }
        }
        return this.active(scope)&&this.generation===gen&&this.epoch===epoch&&part&&(!params.version||part.version===params.version)&&!bans.has(part.turnId)?part:null;
      }
      const page=saved;if(!page)return null;
      const rows=await this.disk.get(scope,'row',page.index.map(item=>item.key));
      if(!this.active(scope)||this.generation!==gen||this.epoch!==epoch||page.index.some((item,i)=>rows[i]?.version!==item.version||bans.has(item.turnId)))return null;
      return {...page,rows:rows.map((row,i)=>indexedRow(row,page.index[i])),items:mode==='process'?rows:undefined};
    }
    write(scope,mode,params,wire,options={}){
      const prior=this.pending.get(scope)||Promise.resolve();
      const early=mode==='recent'&&options.source!=='prefetch'&&options.validation&&!options.validation.network
        ?this.preview(scope,wire,options).then(page=>page||job):null;
      const job=prior.catch(()=>{}).then(()=>this.commit(scope,mode,params,wire,options)).finally(()=>{
        if(this.pending.get(scope)===job)this.pending.delete(scope);
      });
      if(mode==='recent'&&options.source==='prefetch'&&wire.rows?.length&&!wire.deleted?.length)
        job.prefetch={rows:wire.rows,validation:options.validation};
      this.pending.set(scope,job);
      return early?Promise.race([early,job]):job;
    }
    async preview(scope,wire,{validation,source='manual'}){
      const gen=this.generation;
      if(!this.active(scope)||validation.generation!==gen||validation.epoch!==this.epoch||wire.deleted?.length)return null;
      const state=await this.state(scope),[revision,removed]=await this.disk.get(scope,'local',['revision','removed']);
      if(validation.revision!==(revision||0)||isPhone()&&(!state||validation.clearRevision!==state.clearRevision))return null;
      const sessionId=this.scopes.get(scope)?.sessionId;
      const bans=new Set([...(removed||[]),...(state?.tombstones?.[sessionId]||[])]);
      const updated=new Map((wire.rows||wire.items||[]).map(row=>[row.key,row])),rows=[],index=[];
      for(const item of wire.index||[]){
        if(source!=='manual'&&bans.has(item.turnId))continue;
        const content=updated.get(item.key)||validation.resident?.get(item.key);
        if(content?.version!==item.version)return null;
        const row=indexedRow(content,item);
        if(row.textRef){
          if(!validation.held?.has(row.textRef))return null;
          row.text=validation.held.get(row.textRef);delete row.textRef;
        }
        rows.push(row);index.push(item);
      }
      if(!Array.isArray(wire.index)||!this.active(scope)||this.generation!==gen||validation.epoch!==this.epoch)return null;
      this.verified.add(scope);
      return {...wire,index,rows};
    }
    async commit(scope,mode,params,wire,{validation,source='manual',title,displayed=false,bodyParts}){
      const discard={discarded:true,index:[],rows:[],items:[],files:[],turns:[],meta:{}};
      // A phone can finish archiving a page it has already shown. Finishing
      // that write cannot grant preview access after a disconnect.
      const gen=this.generation,accessEpoch=validation?validation.epoch:this.epoch;
      const current=()=>this.active(scope)&&gen===this.generation&&(!validation||validation.generation===gen)&&
        (displayed||accessEpoch===this.epoch);
      if(!current())return discard;
      const retryKey=JSON.stringify([scope,pageKey(mode,params)]);
      const defer=()=>{
        if(displayed&&current()){
          this.deferred.set(retryKey,()=>this.write(scope,mode,params,wire,{validation,source,title,displayed,bodyParts}).catch(()=>{}));
          if(this.deferred.size>32)this.deferred.delete(this.deferred.keys().next().value);
        }
        return discard;
      };
      if(validation?.network&&isPhone()&&validation.clearRevision===undefined){
        const initial=await validation.nativeBinding,binding=initial||this.nativeState;
        if(binding?.clearRevision===undefined)return defer();
        // A page painted before the port opened cannot restore a cleared turn.
        if(!initial&&source==='manual')source='live';
        validation={...validation,clearRevision:binding.clearRevision};
      }
      if(!current())return discard;
      const key=pageKey(mode,params),state=await this.state(scope);
      if(!current())return discard;
      if(displayed&&!state)return defer();
      const [revision,removed]=await this.disk.get(scope,'local',['revision','removed']),rev=revision||0;
      if(!current())return discard;
      if(validation&&(validation.network?validation.revision!==this.memory(scope).revision:validation.revision!==rev))return discard;
      if(validation&&isPhone()&&(validation.clearRevision===undefined||validation.clearRevision!==state?.clearRevision))return discard;
      if(isPhone()&&!state)return wire.notModified||wire.unchanged?.length?null:wire;
      const sessionId=this.scopes.get(scope).sessionId,bans=new Set([...(removed||[]),...(state?.tombstones?.[sessionId]||[])]);
      const options={source,legacyScope:this.scopes.get(scope)?.legacyScope,title:title||wire.session?.title||wire.meta?.title||'',sessionId,clearRevision:state?.clearRevision};
      if(mode==='body'&&params.fileIndex!==undefined){
        if(!native()||state.filePatches!==1||!displayed||wire.available!==true||typeof wire.text!=='string'||!wire.text||
           wire.key!==params.key||wire.version!==params.version||wire.fileIndex!==params.fileIndex||wire.offset!==params.offset||
           !Number.isSafeInteger(wire.fileIndex)||wire.fileIndex<0||!Number.isSafeInteger(wire.offset)||wire.offset<0||wire.offset>=1e9||
           wire.fileContext!==params.fileContext||wire.fileContext!==undefined&&wire.fileContext!==1||
           wire.next!==null&&(!Number.isSafeInteger(wire.next)||wire.next<=wire.offset))return wire;
        const [owner]=await this.disk.get(scope,'row',[wire.key]);
        if(!current()||owner?.version!==wire.version||!owner?.fileSummary?.files?.[wire.fileIndex]||bans.has(owner.turnId))return wire;
        const patch={turnId:owner.turnId,...fields(wire,['key','version','fileIndex','offset','text','next','available'])};
        // Wire offsets have at most nine digits. Use a separate range for
        // omitted lines in all three native archives, keeping next on the wire scale.
        if(wire.fileContext===1){
          patch.fileContext=1;patch.offset+=1e9;
        }else if(wire.offset===0&&Array.isArray(wire.context?.gaps)&&wire.context.gaps.length<=2048&&
                 wire.context.gaps.every(n=>Number.isSafeInteger(n)&&n>=0)&&wire.context.gaps.reduce((a,b)=>a+b,0)<=50000){
          patch.context={gaps:wire.context.gaps,complete:wire.context.complete===true};
          if(['add','delete'].includes(wire.context.contentKind))patch.context.contentKind=wire.context.contentKind;
        }
        await this.event('merge',{...options,syncedAt:Date.now(),turns:[],deletedKeys:[],patch}).then(()=>this.deferred.delete(retryKey),defer);
        return wire;
      }
      if(mode==='body'){
        const memory=this.memory(scope),priorRevision=memory.revision,epoch=this.epoch;
        if(wire.notModified){
          const [part]=await this.disk.get(scope,'chunk',[key]);
          return part?.version===wire.version?part:null;
        }
        const [owner]=await this.disk.get(scope,'row',[wire.key]);
        if(!owner||bans.has(owner.turnId))return wire;
        const boundaries=fields(wire,['activityInputLength','activityOutputOffset','activityType','commandActions','sleep']);
        const parts=bodyParts||[wire];
        if(bodyParts&&owner.version!==wire.version)return discard;
        const data=parts.map(part=>({...fields(part,['key','version','offset','text','next','attachments','files']),...boundaries,turnId:owner.turnId}));
        const ops=data.map(part=>record(scope,'chunk',pageKey(mode,{...params,offset:part.offset}),part,owner.turnId,wire.key));
        if(owner.version===wire.version&&Object.keys(boundaries).length){Object.assign(owner,boundaries);ops.push(record(scope,'row',wire.key,owner,owner.turnId));}
        if(!await this.disk.change(scope,ops,rev))return discard;
        // A saved chunk may be promoted while the disk is busy. Keep the
        // confirmed version handy, without promoting a read-only preview.
        if(!validation?.network&&current()&&this.epoch===epoch&&memory.revision===priorRevision&&
           this.permitted(scope)&&wire.key===params.key&&owner.version===wire.version&&wire.offset===params.offset&&
           !memory.bans.has(owner.turnId)&&Array.isArray(data[0].files)&&!memory.pages.has(key))
          this.rememberPage(memory,key,data[0]);
        if(native()&&current()){
          // A missing receipt (including an older app) always gets every part.
          const kept=memory.retained?.get(wire.key);
          const send=bodyParts&&kept?.version===wire.version&&kept.revision===state.clearRevision
            ?parts.filter(part=>part.offset>=kept.before):parts;
          if(send.length)await this.event('merge',{...options,syncedAt:Date.now(),complete:false,
            turns:[{id:owner.turnId,questionTime:0,messages:[{key:wire.key,version:wire.version,role:owner.role,text:owner.text||'',
              order:owner.order||0,row:safeRow(owner),
              ...(bodyParts?{bodyParts:Object.fromEntries(send.map(part=>[part.offset,{...fields(part,['offset','text','next']),
                noReferences:part.files?.length===0&&!part.attachments}]))}
                :{bodyPart:fields(wire,['offset','text','next'])})}]}],deletedKeys:[]}).then(()=>this.deferred.delete(retryKey),defer);
        }
        return wire;
      }
      if(!Array.isArray(wire.index))return wire;
      const updated=new Map((wire.rows||wire.items||[]).map(row=>[row.key,row]));
      const keys=wire.index.map(item=>item.key);
      const ops=[],rows=[],turns=new Map(),turnIds=[...new Set(wire.index.map(row=>row.turnId).filter(Boolean))];
      const cursor=mode==='process'?params.key:null;
      const groupKey=cursor?.slice(cursor.indexOf('.')+1);
      const [old,[previous],oldTurns,[group]]=await Promise.all([this.disk.get(scope,'row',keys),
        this.disk.get(scope,'local',['hot']),this.disk.get(scope,'turn',turnIds),
        groupKey?this.disk.get(scope,'row',[groupKey]):[]]);
      const states=new Map((wire.turns||[]).map(turn=>[turn.id,turn]));
      const time=new Map(turnIds.map((t,i)=>[t,oldTurns[i]?.questionTime||0]));
      for(const turn of wire.turns||[]){
        if(dateOf(turn.questionTime))time.set(turn.id,dateOf(turn.questionTime));
        else if(!time.get(turn.id)&&dateOf(turn.startedAt))time.set(turn.id,dateOf(turn.startedAt));
      }
      for(let i=0;i<wire.index.length;i++){
        const item=wire.index[i],fresh=updated.get(item.key),cached=old[i];
        if(source!=='manual'&&bans.has(item.turnId))continue;
        if(!fresh&&cached?.version!==item.version)return null;
        const row=indexedRow(fresh||cached,item);
        if(fresh?.textRef){
          const held=validation?.held||this.scopes.get(scope)?.held;
          if(!held?.has(fresh.textRef))return null;
          row.text=held.get(fresh.textRef);delete row.textRef;
        }
        if(cached&&cached.version!==row.version){
          // Older text can only be used after the gateway validates its prefix or
          // individual hashes. Drop unrelated, removed and out-of-range fragments.
          const retain=row.truncated&&row.bodyHash&&cached.turnId===row.turnId&&row.role===cached.role;
          if(!retain||cached.bodyChars>row.bodyChars)
            ops.push({field:'parent',value:row.key,keepBelow:retain?row.bodyChars:0});
        }
        rows.push(row);
        const body=safeRow(row);
        const state=states.get(row.turnId);
        if(state){
          for(const [from,to] of [['status','turnStatus'],['startedAt','turnStartedAt'],['completedAt','turnCompletedAt'],['completionKnown','turnCompletionKnown']]){
            if(state[from]!=null)body[to]=state[from];
          }
        }
        // Process pages count from zero. The archive uses conversation positions
        // and an exclusive interval after the header, including on body updates.
        // Leave the wire index and the displayed process page group-relative.
        if(group?.kind==='processPage'&&group.turnId===row.turnId&&Number.isFinite(group.order)&&Number.isFinite(row.order))
          body.order=group.order+row.order+0.25;
        if(fresh||!cached||['order','model','effort','timestamp','turnStartedAt','turnCompletedAt','turnCompletionKnown','turnError','turnStatus'].some(field=>cached[field]!==body[field]))
          ops.push(record(scope,'row',row.key,body,row.turnId));
        if(!row.turnId)continue;
        const t=turns.get(row.turnId)||{id:row.turnId,questionTime:time.get(row.turnId)||0,messages:[]};
        if(row.role==='user'&&row.originalQuestion!==false&&row.interaction!=='response'&&!t.question){t.question=row.text;t.questionTime=dateOf(row.timestamp)||t.questionTime||dateOf(row.turnStartedAt);}
        const metadata={...body};delete metadata.text;
        // Keep the old final block out of the prefix, even at an exact
        // boundary. Its null continuation must change when a reply grows.
        const before=Math.floor((row.baseChars-1)/blockChars)*blockChars;
        const base=cached||validation?.resident?.get(row.key);
        const reuse=native()&&before>0&&base&&row.bodyBase===base.version&&base.turnId===row.turnId&&
          base.role===row.role&&base.bodyChars===row.baseChars&&row.bodyChars>=row.baseChars;
        t.messages.push({key:row.key,version:row.version,role:row.role,text:row.text||'',order:body.order||0,row:metadata,
          ...(reuse?{reuseBody:{version:row.bodyBase,before}}:{})});
        turns.set(row.turnId,t);
      }
      for(const turn of turns.values())ops.push(record(scope,'turn',turn.id,{questionTime:turn.questionTime,day:dayOf(turn.questionTime)},turn.id));
      const deleted=new Set(wire.deleted||[]);
      if([...deleted].some(key=>key.startsWith('process-'))){
        const candidates=new Set(),kept=new Set(keys);
        for(const manifest of await this.disk.list('page',scope)){
          const [mode,...pairs]=JSON.parse(manifest.key);
          if(mode!=='process')continue;
          if(deleted.has(Object.fromEntries(pairs).key)){
            ops.push({remove:manifest.id});
            for(const entry of manifest.value.index)candidates.add(entry.key);
          }else for(const entry of manifest.value.index)kept.add(entry.key);
        }
        for(const key of candidates)if(!kept.has(key))deleted.add(key);
      }
      for(const key of deleted)ops.push({remove:id(scope,'row',key)},{field:'parent',value:key});
      const kept=new Set(rows.map(row=>row.key));
      const liveIndex=wire.index.filter(item=>kept.has(item.key)),manifest=safePage({...wire,index:liveIndex});
      ops.push(record(scope,'page',key,manifest),
        record(scope,'local','hot',[...new Set([...rows.map(row=>row.key),...(previous||[])])].slice(0,100)),
        record(scope,'catalog','session',{name:this.name,sessionId,legacyScope:this.scopes.get(scope)?.legacyScope}));
      if(source==='manual'&&bans.size)ops.push(record(scope,'local','removed',[...bans].filter(t=>!turns.has(t))));
      if(!current())return discard;
      let saved=true;
      try{
        if(!await this.disk.change(scope,ops,rev))return discard;
      }catch(error){
        // A full browser volume cannot prevent reading an already authorized response.
        if(error.name!=='QuotaExceededError')throw error;
        saved=false;
        try{sessionStorage.removeItem('bridge-cache-access:'+scope);}catch{}
      }
      if(native()&&current()){
        // An empty authenticated response also confirms access to this one session.
        const batches=[...nativeBatches(turns.values())],syncedAt=Date.now();
        const retained=new Map();
        if(accessEpoch===this.epoch)this.memory(scope).retained=retained;
        if(!batches.length)batches.push([]);
        try{
          for(const [i,part] of batches.entries()){
            if(!current())return discard;
            const last=i===batches.length-1;
            const receipt=await this.event('merge',{...options,syncedAt,complete:last&&mode==='recent'&&!wire.hasMore,
              turns:part,deletedKeys:last?[...deleted]:[]});
            for(const turn of part)for(const item of turn.messages){
              if(item.reuseBody&&receipt?.retained?.[item.key]===item.reuseBody.before)
                retained.set(item.key,{version:item.version,before:item.reuseBody.before,revision:state.clearRevision});
            }
          }
          this.deferred.delete(retryKey);
        }catch{defer();}
      }
      if(!current()||accessEpoch!==this.epoch)return discard;
      if(mode==='recent')delete this.scopes.get(scope).held;
      if(saved)this.confirm(scope);
      return {...wire,rows,...(mode==='process'?{items:rows}:{}),index:liveIndex,deleted:[...deleted]};
    }
    async inventory(){
      await Promise.allSettled([...this.pending.values()]);
      const sessions=await this.disk.list('catalog'),groups=new Map();
      for(const {scope,value} of sessions){
        const [gateway]=JSON.parse(scope),g=groups.get(gateway)||{id:gateway,name:value.name||gateway.slice(0,8),dates:new Set(),scopes:[]};
        const turns=await this.disk.list('turn',scope);
        if(!turns.length)continue;
        for(const row of turns)g.dates.add(row.value.day);
        g.scopes.push(scope);groups.set(gateway,g);
      }
      return [...groups.values()];
    }
    async erase(gateways,days){
      const turnsByScope={};
      for(const group of await this.inventory()){
        if(!gateways.has(group.id))continue;
        for(const scope of group.scopes){
          const rows=await this.disk.list('turn',scope),ids=rows.filter(row=>days===null||days.has(row.value.day)).map(row=>row.key);
          if(!ids.length)continue;
          // Compare and retry on concurrent removals from another tab.
          for(;;){
            const rev=await this.revision(scope),[old]=await this.disk.get(scope,'local',['removed']);
            const ops=await this.clearTurns(scope,ids);
            ops.push(record(scope,'local','removed',[...new Set([...(old||[]),...ids])]),record(scope,'local','revision',rev+1));
            if(await this.disk.change(scope,ops,rev))break;
          }
          turnsByScope[scope]=ids;
          const [catalog]=await this.disk.get(scope,'catalog',['session']);
          const legacy=this.scopes.get(scope)?.legacyScope||catalog?.legacyScope;if(legacy)await window.BridgeChatHistoryCache?.forget(legacy);
        }
      }
      this.cleared(turnsByScope);
    }
  }
  const cache=new SessionCache(new SyncDisk(isPhone()?null:globalThis.indexedDB));
  cache.blockChars=blockChars;
  window.BridgeChatSyncCache=cache;
  window.addEventListener('offline',()=>cache.requireValidation());
  window.addEventListener('codexbridge-native-offline-state',()=>{void cache.nativeChanged().catch(()=>{});});
})();
