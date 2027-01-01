'use strict';
const chatSyncVisible=()=>!globalThis.document?.hidden&&globalThis.window?.BridgeChatForeground!==false;
const chatSyncForeground=()=>chatSyncVisible()&&
  globalThis.window?.BridgePageLifecycle?.canRead()!==false&&
  (!!globalThis.window?.OfflineChatReader?.enabled||
    (globalThis.window?.BridgeHotOffline?.canReadOnline?.()??globalThis.navigator?.onLine!==false));
function chatSyncScope(provider,host,id,legacyScope){
  return window.BridgeChatSyncCache?.scope(provider,host,id,legacyScope)||'';
}
// Only a foreground archive or the continuation of a local hit gets the
// longer inactivity budget. A missing block ends the local run.
const chatArchiveWait=350;
const chatLocalNext=new WeakMap();
async function chatSyncWithin(lookup,budget=50,preview,canContinue){
  let timer,progress,extended=false;
  const timeout=new Promise(resolve=>{
    progress=parts=>{
      clearTimeout(timer);
      // Disk and native reads can return one block at a time. Snapshot only
      // the completed neighbours if the next block stops making progress.
      timer=setTimeout(()=>{
        // The preview can finish native reads while this reader is still
        // checking the deletion revision. Give that same lookup one more
        // interval, then offer only the remaining bytes for hash validation.
        const held=!parts&&preview?.();
        // A serialized native reader can be busy with the previous preview.
        // Allow one more interval only while this window has returned nothing.
        if(!extended&&(held||canContinue?.()&&!parts?.some(Boolean))){
          extended=true;progress(parts);return;
        }
        resolve(parts?.slice()||held||null);
      },budget);
    };
    progress();
  });
  try{return await Promise.race([lookup(parts=>progress?.(parts)).catch(()=>null),timeout]);}
  finally{progress=null;clearTimeout(timer);}
}
async function chatSyncSaved(cache,scope,mode,params,source,legacyScope){
  return chatSyncWithin(async()=>{
    if(mode==='body'){
      const body=await cache.read(scope,mode,params);
      if(body?.version===params.version&&body.offset===params.offset&&Array.isArray(body.files))return {body};
      return null;
    }
    return {known:await cache.known(scope,mode,params,source,{legacyScope})};
  });
}
// A network window contains independent 16,000 Unicode character archive
// records. An unmodified page or a verified prefix never authorizes a write.
const chatBodyChars=window.BridgeChatSyncCache?.blockChars||16000;
const chatScalarLength=text=>/[\uD800-\uDBFF]/.test(text)?Array.from(text).length:text.length;
async function chatTextHash(text){
  const hash=new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(text)));
  return [...hash.subarray(0,12)].map(b=>b.toString(16).padStart(2,'0')).join('');
}
// A proof follows one resident row, never a lookup by arbitrary text. The
// gateway still checks the hash and supplies fresh permissions on every read.
const chatPrefixProofs=new WeakMap();
async function chatPrefixHints(known,cache,scope){
  if(!known?.resident||known.probe||!globalThis.crypto?.subtle||known.toString().length>6300)return;
  const candidates=known.getAll('known').map(pair=>known.resident.get(pair.split(':')[0]))
    .filter(row=>row?.bodyHash&&row.text&&row.bodyChars&&!known.bans?.has(row.turnId))
    .sort((a,b)=>Number(['inProgress','active'].includes(a.turnStatus))-Number(['inProgress','active'].includes(b.turnStatus)));
  const {generation,epoch,revision,clearRevision}=known;
  const hints=await Promise.all(candidates.slice(-4).map(async row=>{
    const {key,version,turnId,text}=row,prior=chatPrefixProofs.get(row);
    const match=prior&&prior.scope===scope&&prior.generation===generation&&prior.epoch===epoch&&
      prior.revision===revision&&prior.clearRevision===clearRevision&&prior.key===key&&
      prior.version===version&&prior.turnId===turnId&&prior.text===text;
    const count=match?prior.count:chatScalarLength(text);
    if(count>chatBodyChars||count>row.bodyChars||!Number.isSafeInteger(row.bodyChars)||!/^[0-9a-f]{24}$/.test(row.bodyHash))return;
    if(match)return prior;
    // Optional hashes share the subscribe window. A stalled one cannot hold its neighbours.
    const hash=await chatSyncWithin(()=>chatTextHash(text),120);
    if(hash)return {scope,generation,epoch,revision,clearRevision,key,version,turnId,text,count,hash};
  }));
  // Preserve selection order and URL budget regardless of digest completion order.
  const offered=[];
  for(const proof of hints){
    if(!proof)continue;
    if(known.toString().length>6300)break;
    const row=known.resident.get(proof.key);
    if(!row||row.version!==proof.version||row.turnId!==proof.turnId||row.text!==proof.text)continue;
    const hint=[row.key,proof.count,proof.hash,row.bodyChars,row.bodyHash];
    const offset=Math.floor((row.bodyChars-1)/chatBodyChars)*chatBodyChars;
    const last=cache.residentBody(scope,row.key,offset);
    if(row.truncated&&last?.version===row.version&&last.next===null&&!last.attachments&&
       chatScalarLength(last.text)===row.bodyChars-offset)hint.push(1);
    known.append('prefix',hint.join(':'));
    if(known.network)offered.push(proof);
  }
  return offered;
}
function chatRestoreFrame(wire,known){
  if(!wire.baseFrame)return true;
  const prior=known?.frame;
  if(prior?.token!==wire.baseFrame||!Array.isArray(wire.rows))return false;
  const edits=new Map(wire.rows.map(row=>[row.key,row.version]));
  if(edits.size!==wire.rows.length||wire.rows.some(row=>!prior.index.some(item=>item.key===row.key)))return false;
  wire.index=prior.index.map(item=>edits.has(item.key)?{...item,version:edits.get(item.key)}:item);
  wire.turns=prior.turns;
  wire.unchanged=wire.index.filter(item=>!edits.has(item.key)).map(item=>item.key);
  return true;
}
function chatRestorePrefixes(wire,known){
  for(const row of wire.rows||[]){
    if(row.textOffset===undefined)continue;
    const prior=known?.resident?.get(row.key);
    if(!prior||prior.turnId!==row.turnId||prior.role!==row.role||!prior.text||
       chatScalarLength(prior.text)!==row.textOffset||typeof row.text!=='string')return false;
    row.text=prior.text+row.text;delete row.textOffset;
    if(row.bodyBase===prior.version&&row.bodyChars>=prior.bodyChars){
      row.baseChars=prior.bodyChars;
      if(row.bodyTail!==undefined&&(typeof row.bodyTail!=='string'||chatScalarLength(row.bodyTail)!==row.bodyChars-row.baseChars))
        return false;
    }else{delete row.bodyBase;delete row.bodyTail;}
  }
  return true;
}
function chatBodyWindowSize(memory,offset,source){
  if(source==='prefetch')return 1;
  const net=globalThis.navigator?.connection;
  if(['slow-2g','2g'].includes(net?.effectiveType))return 2;
  // Save-Data already suppresses speculative reads. Once the user opens a
  // reply, smaller batches would only increase signed round trips.
  return offset?memory.bodyBlocks||16:4;
}
async function chatReadWindow(cache,target,params,source,known,fetchPage,allowed,note){
  const {scope}=target,{key,version,offset}=params,memory=cache.memory(scope);
  const row=known.resident?.get(key);
  if(memory.bodyEpoch!==cache.epoch||!row?.bodyHash||row.version!==version||!row.truncated||
     !Number.isSafeInteger(row.bodyChars)||!Number.isSafeInteger(offset)||offset<0||offset%chatBodyChars||
     offset>=row.bodyChars||memory.bans.has(row.turnId))return;
  const valid=()=>allowed()&&cache.generation===known.generation&&cache.epoch===known.epoch&&
    memory===cache.resident.get(scope)&&memory.revision===known.revision&&memory.rows.get(key)?.version===version;
  const count=Math.min(chatBodyWindowSize(memory,offset,source),Math.ceil((row.bodyChars-offset)/chatBodyChars));
  const archive=source!=='prefetch'&&cache.nativeState?.recordPages===1&&cache.scopes.get(scope)?.nativeHasHistory;
  const continuing=source!=='prefetch'&&chatLocalNext.get(row)===offset;
  const saved=await chatSyncWithin(report=>cache.bodyWindow(scope,row,offset,count,known,source==='prefetch'?null:report),
    archive||continuing?chatArchiveWait:200,archive?()=>cache.previewHints?.(scope,row,offset,count):null,
    archive&&continuing?()=>scope===cache.runningScope&&chatSyncForeground()&&valid():null);
  if(!valid())return null;
  if(saved===false||!saved&&source==='prefetch')return null;
  const pieces=saved||Array.from({length:count},(_,i)=>cache.residentBody(scope,key,offset+i*chatBodyChars)),parts=[];
  const end=i=>Math.min(row.bodyChars,offset+(i+1)*chatBodyChars);
  const size=i=>end(i)-offset-i*chatBodyChars;
  const complete=(part,i)=>part&&typeof part.text==='string'&&Array.isArray(part.files)&&
    (part.version===version||part.version===row.bodyBase&&end(i)<=row.baseChars&&!part.files.length&&!part.attachments)&&
    chatScalarLength(part.text)===size(i);
  let changed=false;
  // A small verified append can arrive on the page itself. Rebuild only the
  // affected end blocks and keep their archive boundaries in Unicode scalars.
  if(row.bodyTail&&offset+count*chatBodyChars>row.baseChars){
    const tail=Array.from(row.bodyTail);
    for(let i=0;i<count;i++){
      const part=pieces[i],start=offset+i*chatBodyChars,prior=row.baseChars-start;
      if(end(i)<=row.baseChars||part?.version===version)continue;
      if(prior>0&&(part?.version!==row.bodyBase||part.next!==null||
         part.attachments||chatScalarLength(part.text)!==prior))continue;
      const text=(prior>0?part.text:'')+tail.slice(Math.max(0,-prior),end(i)-row.baseChars).join('');
      pieces[i]={key,version,offset:start,text,files:row.tailFiles||[]};
      changed=true;
    }
  }
  for(const [i,part] of pieces.entries()){
    if(!complete(part,i))break;
    if(part.version!==version)changed=true;
    parts.push({...part,version,next:end(i)===row.bodyChars?null:end(i)});
  }
  if(source!=='prefetch'){
    if(parts.at(-1)?.next)chatLocalNext.set(row,parts.at(-1).next);
    else chatLocalNext.delete(row);
  }
  if(parts.length)note('cache-hit');
  else{
    const hit=pieces.findIndex(complete),blocks=hit<0?count:hit;
    const hints=new URLSearchParams({blocks}),offered=[];
    if(globalThis.crypto?.subtle){
      for(let i=0;i<blocks;i++){
        let text=pieces[i]?.text;
        if(!i&&!offset&&row.text&&(!text||!text.startsWith(row.text)))text=row.text;
        if(!text||typeof text!=='string')continue;
        let length=chatScalarLength(text);
        if(length>size(i)){text=Array.from(text).slice(0,size(i)).join('');length=size(i);}
        offered[i]={text,length};
        hints.append('reuse',[i,length,await chatTextHash(text)].join(':'));
      }
    }
    if(!valid())return null;
    const started=Date.now();
    let wire;
    try{wire=await fetchPage(hints);}
    catch(error){
      // A rolling downgrade can leave a newer document talking to an older gateway.
      if(error.status!==400)throw error;
      memory.bodyEpoch=null;return;
    }
    if(!valid()||!wire)return null;
    if(wire.key!==key||wire.version!==version||wire.offset!==offset)return wire;
    const last=end(blocks-1);
    const fail=()=>{throw Error(BridgeI18n.t('读取完整正文失败，请重试'));};
    if(wire.next!==(last===row.bodyChars?null:last)||typeof wire.text!=='string'||
       wire.kept!==undefined&&(!Array.isArray(wire.kept)||wire.kept.length!==blocks))fail();
    const unicode=/[\uD800-\uDBFF]/.test(wire.text),text=unicode?Array.from(wire.text):wire.text;
    let cursor=0;
    for(let i=0;i<blocks;i++){
      const skip=wire.kept?.[i]??0;
      if(skip!==0&&(!offered[i]||offered[i].length!==skip))fail();
      const suffix=text.slice(cursor,cursor+size(i)-skip);
      if(suffix.length!==size(i)-skip)fail();
      cursor+=suffix.length;
      parts.push({key,version,offset:offset+i*chatBodyChars,next:end(i)===row.bodyChars?null:end(i),
        text:(skip?offered[i].text:'')+(unicode?suffix.join(''):suffix),files:wire.files||[],
        ...(wire.attachments?{attachments:wire.attachments}:{})});
    }
    if(cursor!==text.length)fail();
    if(source!=='prefetch'&&blocks===count&&last<row.bodyChars){
      const elapsed=Date.now()-started;
      memory.bodyBlocks=elapsed>2000?Math.max(2,Math.floor(count/2)):elapsed<650?Math.min(16,count*2):count;
    }
    changed=true;
  }
  const files=new Map();
  for(const part of parts){
    for(const file of part.files)files.set(file.id,file);
    cache.onlinePage(scope,'body',{key,offset:part.offset,version},part,known);
  }
  const value={...parts[0],text:parts.map(part=>part.text).join(''),next:parts.at(-1).next,files:[...files.values()]};
  if(changed){
    // Persistence already has the individual blocks. Don't retain a second,
    // joined copy of every window while an earlier write is still pending.
    const job=cache.write(scope,'body',params,parts[0],
      {source,validation:known,displayed:!!window.CodexBridgeNativeOffline,bodyParts:parts});
    if(source==='prefetch')await job;
    else void job.catch(()=>{});
  }
  return valid()?value:null;
}
const chatTipVersion=value=>typeof value==='string'&&/^[a-f0-9]{24}$/.test(value);
const chatTipFields=new Set(('key version id role kind turnId turnStatus order status title text timestamp phase truncated '+
  'detailCursor model effort turnStartedAt turnCompletedAt turnCompletionKnown hasDetail bodyChars bodyHash').split(' '));
function chatTipAllowed(cache,scope,known,offer){
  if(!cache?.processTip||!known?.network||known.source!=='live'||known.probe||known.bans?.size||
     !offer?.current?.()||!/^process-[a-f0-9]{24}$/.test(offer.key)||!chatTipVersion(offer.base))return false;
  const memory=cache.resident.get(scope);
  return cache.active(scope)&&cache.generation===known.generation&&cache.epoch===known.epoch&&
    memory?.revision===known.revision&&cache.nativeState?.clearRevision===known.clearRevision&&
    known.resident.get(offer.key)?.version===offer.base&&offer.group.rows.slice(-19).every(row=>
      !row.attachments?.length&&known.resident.get(row.key)?.version===row.version);
}

// An inline process page is optional. Only the same open group may consume
// it; any mismatch leaves the ordinary after=latest read in charge.
function chatTipPage(target,offer,tip,known,params,active,extended){
  const {scope}=target,cache=window.BridgeChatSyncCache,memory=cache?.resident.get(scope);
  if(!active()||target.authorized?.()===false||target.offline||window.OfflineChatReader?.enabled||
     !cache?.processTip||!cache.active(scope)||known.generation!==cache.generation||known.epoch!==cache.epoch||
     memory?.revision!==known.revision||memory.bans.size||known.clearRevision!==cache.nativeState?.clearRevision||
     params.key!==tip.key||params.after!=='latest'||memory.rows.get(tip.key)?.version!==tip.version)return;
  const page=tip.page,index=page?.index,rows=offer.group.rows;
  if(page?.bodySync!==1||page.notModified!==false||page.next!==null||page.hasMore!==false||
     !Array.isArray(page.files)||page.files.length||!Array.isArray(page.deleted)||page.deleted.length||
     !Array.isArray(index)||!index.length||index.length>20||!Array.isArray(page.rows)||
     !Array.isArray(page.unchanged)||!chatTipVersion(page.version))return;
  const lastOrder=rows.at(-1).order,end=index.at(-1)?.order;
  if(!Number.isSafeInteger(lastOrder)||lastOrder<0||!Number.isSafeInteger(end)||end<=lastOrder)return;
  const advance=end-lastOrder,added=Math.min(20,advance);
  if(advance>1&&(!extended||!cache.processTipTail||lastOrder!==offer.lastOrder))return;
  // The latest page ends at the authenticated head. Its left edge is
  // either known overlap, a contiguous append, or a gap to backfill.
  const overlap=Math.min(rows.length,20-added),tail=rows.slice(rows.length-overlap);
  if(index.length!==tail.length+added||page.rows.length!==added||page.unchanged.length!==tail.length||
     new Set(index.map(row=>row.key)).size!==index.length)return;
  const earlier=advance>20||rows.length>tail.length||offer.group.previous;
  if(page.previous!==(earlier?index[0].key:null)||page.hasEarlier!==!!earlier)return;
  for(let i=0;i<tail.length;i++){
    const item=index[i],old=tail[i];
    if(item?.key!==old.key||item.version!==old.version||item.turnId!==offer.turnId||item.order!==old.order||
       item.role!==old.role||item.kind!==old.kind||item.attachments||item.text!==undefined||
       Object.keys(item).some(k=>item[k]!==old[k]&&JSON.stringify(item[k])!==JSON.stringify(old[k]))||
       page.unchanged[i]!==old.key||memory.rows.get(old.key)?.version!==old.version)return;
  }
  for(let i=0;i<added;i++){
    const row=page.rows[i],item=index[tail.length+i];
    if(row?.role!=='assistant'||row.turnId!==offer.turnId||row.turnStatus!=='inProgress'||row.phase!=='commentary'||
       added>1&&row.kind!=null&&!['agentMessage','assistantMessage','text'].includes(row.kind)||
       row.truncated!==false||Object.keys(row).some(k=>!chatTipFields.has(k))||row.order!==end-added+1+i||
       typeof row.key!=='string'||!/^[0-9a-f]{24}-[0-9]+$/.test(row.key)||row.id!==row.key||row.detailCursor!==row.key||
       known.resident.has(row.key)||!chatTipVersion(row.version)||
       !item||item.key!==row.key||item.version!==row.version||Object.keys(item).some(key=>item[key]!==row[key])||
       typeof row.text!=='string'||!row.text||row.text.length>1200||row.bodyChars!==chatScalarLength(row.text)||
       !chatTipVersion(row.bodyHash)||new TextEncoder().encode(row.text).length>1200)return;
  }
  if(new TextEncoder().encode(JSON.stringify(page)).length>(added>1?32768:16384))return;
  // The inline tail belongs to the just-validated summary, not the summary
  // we offered when starting the recent read.
  const resolved=cache.onlinePage(scope,'process',params,page,known,tip.version);
  if(!resolved?.rows?.length||resolved.discarded)return;
  const displayed=!!window.CodexBridgeNativeOffline;
  void cache.write(scope,'process',params,displayed?resolved:page,{source:'live',title:target.title,validation:known,displayed}).catch(()=>{});
  return resolved;
}
async function readChatSync(target,mode,params={},source='manual',active=chatSyncForeground,signal,preview,offer){
  const reader=window.OfflineChatReader,scope=target.scope;
  const selected=source!=='prefetch'&&mode!=='watch'?{mode,source}:undefined;
  const note=label=>{if(selected)window.BridgeReadDiagnostics?.record(label,selected);return null;};
  const blocked=()=>note(signal?.aborted?'cancelled':target.authorized?.()===false?'unauthorized':'inactive');
  if(selected)note('read');
  const patch=mode==='body'&&params.fileIndex!==undefined;
  const cache=window.BridgeChatSyncCache;
  let bundled;
  const fetchPage=async known=>{
    const generation=cache?.generation,epoch=cache?.epoch;
    const current=()=>cache?.generation===generation&&cache?.epoch===epoch&&
      (!known?.network||cache.resident.get(target.scope)?.revision===known.revision);
    let rendererReady=true;
    // Selection already starts the shared, time-bounded chat loader, local
    // preview and subscription in parallel. Only a cold foreground request
    // needs to wait for the renderer to confirm support for narrower pages.
    if(mode==='recent'&&source==='manual'&&target.focusToken&&cache?.adaptiveSync&&
       typeof ChatTimelineSync==='undefined'&&window.BridgeFeatures?.load){
      try{await window.BridgeFeatures.load('chat');}catch{rendererReady=false;}
      if(!current()||window.OfflineChatReader?.enabled)return blocked();
    }
    let scan='',restarted=false,expanded=false;
    while(!signal?.aborted&&active()&&(!target.authorized||target.authorized())){
      const query=new URLSearchParams({mode,...params});
      if((mode==='recent'||mode==='watch'||mode==='older'&&cache?.adaptiveHistory)&&rendererReady&&cache?.adaptiveSync&&
         typeof ChatTimelineSync!=='undefined'&&ChatTimelineSync.adaptiveSync===1)query.set('adaptive','1');
      const tail=cache?.processTipTail&&Number.isSafeInteger(offer?.lastOrder)&&offer.lastOrder>=0;
      if(query.has('adaptive')&&mode==='recent'&&source==='live'&&chatTipAllowed(cache,target.scope,known,offer))
        query.set('tip',offer.key+':'+offer.base+(tail?':'+offer.lastOrder:''));
      for(const [key,value] of known||[])query.append(key,value);
      if(scan){query.set('scan',scan);query.delete('waitMs');}
      if(mode==='recent'&&target.follow&&window.BridgeUpdates?.canFollow?.()){
        query.set('follow',target.follow);
        if(!expanded&&known?.warm&&known.frame&&query.has('ifVersion')){
          // The gateway has this exact window's version map. Keep only
          // explicit validators for the reply prefixes supplied below.
          const keys=new Set(query.getAll('prefix').map(value=>value.split(':')[0]));
          query.delete('known');query.set('resume','1');
          for(const item of known.getAll('known'))if(keys.has(item.split(':')[0]))query.append('known',item);
        }
      }
      let value;
      try{value=await target.request(target.url+(target.url.includes('?')?'&':'?')+query,undefined,signal,target.authorized,false,selected);}
      catch(error){
        if(error.status===400&&(!current()||!active()||target.authorized?.()===false||
           signal?.aborted||window.OfflineChatReader?.enabled))return blocked();
        if(error.status===400&&query.has('tip')){
          cache.processTip=false;scan='';continue;
        }
        if(error.status===400&&query.has('adaptive')){
          if(mode==='older')cache.adaptiveHistory=false;
          else cache.adaptiveSync=false;
          scan='';continue;
        }
        if(error.status!==400||!query.has('follow'))throw error;
        target.follow=null;continue; // Gateway downgraded during this login.
      }
      if(signal?.aborted||scope!==target.scope)return blocked();
      if(value)target.onTransfer?.(new TextEncoder().encode(JSON.stringify(value)).byteLength);
      if(value?.processTip!==undefined){
        const {processTip,...recent}=value;
        value=recent;
        if(query.has('tip'))bundled={recent,processTip,tail};
      }
      if(patch){
        if(signal?.aborted||target.authorized?.()===false)return blocked();
        if(window.OfflineChatReader?.enabled)throw Error(BridgeI18n.t('此补丁尚未保存在离线记录中'));
        if(!active())return blocked();
      }
      if(value?.needKnown&&query.has('resume')){
        expanded=true;scan='';continue;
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
  if(mode==='watch')return fetchPage();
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
  if(mode==='body'&&target.scope&&cache?.bodyWindow&&cache.active(target.scope)){
    const allowed=()=>!signal?.aborted&&active()&&target.authorized?.()!==false&&!window.OfflineChatReader?.enabled;
    if(!allowed())return blocked();
    const validation=known||cache.onlineKnown(target.scope,mode,params,source);
    const page=await chatReadWindow(cache,target,params,source,validation,fetchPage,allowed,note);
    if(page!==undefined)return page;
  }
  const held=mode==='recent'&&known?.network&&(known.prefetched||known.has('ifVersion'))&&!known.bans?.size;
  const saved=independent&&target.scope&&!held&&(mode==='body'||!window.CodexBridgeNativeOffline&&(source==='manual'||mode==='process'&&known.cold))
    ?await chatSyncSaved(cache,target.scope,mode,params,source,target.legacyScope):null;
  if(saved?.known)known=Object.assign(saved.known,{network:true,revision:known.revision,body:known.body});
  else if(mode==='recent'&&source==='manual'&&known?.cold&&target.follow&&preview&&
      !window.CodexBridgeNativeOffline&&!known.bans.size&&!known.has('known')&&cache.permitted(target.scope)){
    // A trusted browser reload can outpace its manifest. Ask for the current
    // index and permissions first, then look up those exact row keys directly.
    known.set('indexOnly','1');
    Object.assign(known,{probe:true,restoring:true,lookup:target.scope});
  }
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
  // Automatic history reads may reuse local validators too. Never wait
  // for the phone archive on the foreground after=latest request.
  const backfill=source==='live'&&mode==='process'&&params.before;
  if(mode!=='body'&&known?.network&&known.cold&&(source==='manual'||backfill)&&window.CodexBridgeNativeOffline&&cache.localHints){
    const current=()=>!signal?.aborted&&active()&&scope===target.scope&&target.authorized?.()!==false;
    known=await chatSyncWithin(()=>cache.localHints(scope,mode,params,known,preview,current),
      preview&&known.nativeBinding?chatArchiveWait:50)||known;
    if(!current())return blocked();
  }
  const posting=mode==='recent'&&target.follow&&known?.has('ifVersion')&&!known.bans?.size&&
    window.BridgeUpdates?.beforeRead?.(target.follow);
  const hints=mode!=='body'&&known?.resident&&cache?.resident?.get(target.scope)?.bodyEpoch!==null&&
    [...known.resident.values()].some(row=>row.bodyHash)&&chatPrefixHints(known,cache,target.scope);
  const [,offered]=posting||hints?await Promise.all([posting,hints]):[];
  if(mode!=='body'&&known?.resident){
    if(scope!==target.scope||known.generation!==cache.generation||known.epoch!==cache.epoch||!cache.active(target.scope)||
       known.network&&(known.revision!==cache.resident.get(target.scope)?.revision||
         known.clearRevision!==undefined&&known.clearRevision!==cache.nativeState?.clearRevision))return note('discarded');
  }
  if(mode==='recent'&&known?.network&&!known.probe&&!known.bans?.size){
    const frame=cache?.resident?.get(target.scope)?.frame;
    if(frame&&frame.index.every(item=>known.resident?.get(item.key)?.version===item.version)){
      known.frame=frame;known.set('frame',frame.token);
    }
  }
  let wire;
  try{wire=await fetchPage(known);}
  catch(error){
    if(error.status!==400||!known?.has('prefix')&&!known?.has('frame'))throw error;
    known.delete('prefix');known.delete('frame');
    const memory=cache.memory(target.scope);memory.bodyEpoch=null;delete memory.frame;
    wire=await fetchPage(known);
  }
  if(!wire)return null;
  // recent 长轮询到期且索引没变：服务端只回版本号与会话元数据（紧凑响应），不重建页面、不写缓存。
  if(mode==='recent'&&wire.waited&&wire.notModified&&!Array.isArray(wire.index))return wire;
  if(mode!=='body'&&(!chatRestoreFrame(wire,known)||!chatRestorePrefixes(wire,known))){
    if(!active()||target.authorized?.()===false)return null;
    wire=await fetchPage();
    if(!wire||!chatRestorePrefixes(wire,null))return null;
  }
  // A body edit resets the server's chunk offset/version. Let the renderer
  // refresh its row, but never persist that reply against the old row preview.
  if(mode==='body'&&(wire.key!==params.key||wire.version!==params.version||wire.offset!==params.offset))return wire;
  // A network read can finish from the offline archive when its connection drops.
  if(window.OfflineChatReader?.enabled)return source==='manual'?wire:null;
  if(known?.probe){
    if(!active()||target.authorized&&!target.authorized())return blocked();
    const validation=known;
    known=independent?await chatSyncWithin(()=>cache.afterProbe(known,wire),validation.restoring?200:50):await cache.afterProbe(known,wire);
    if(validation.restoring&&(validation.epoch!==cache.epoch||validation.generation!==cache.generation||
        validation.revision!==cache.resident.get(target.scope)?.revision))return note('discarded');
    if(!known&&independent){
      if(validation.generation!==cache.generation||validation.epoch!==cache.epoch)return note('discarded');
      known=cache.onlineKnown(target.scope,mode,params,source);
    }
    if(!active())return blocked();
    if(!known||known.skip)return note('skipped');
    if(independent)Object.assign(known,{network:true,source:validation.source,nativeBinding:validation.nativeBinding});
    const complete=validation.restoring&&wire.indexOnly&&wire.bodySync===1&&wire.frame&&
      wire.version&&known.get('ifVersion')===wire.version;
    if(!complete){
      if(validation.restoring){
        await chatPrefixHints(known,cache,target.scope);
        if(!active()||target.authorized?.()===false||validation.epoch!==cache.epoch||
           validation.generation!==cache.generation||validation.revision!==cache.resident.get(target.scope)?.revision)
          return note('discarded');
      }
      wire=await fetchPage(known);
      if(!wire)return null;
      if(validation.restoring&&!chatRestorePrefixes(wire,known))wire=await fetchPage();
      if(!wire)return null;
    }
  }
  if(signal?.aborted||scope!==target.scope)return blocked();
  if(target.authorized&&!target.authorized())return note('unauthorized');
  // Owner/history discovery is not an authoritative empty conversation. Keep
  // the previous first screen in memory and on disk until real history arrives.
  if(mode==='recent'&&wire.index?.length===0&&(wire.session||wire.meta)?.loadingHistory)return wire;
  if(!target.scope||!cache)return wire;
  if(independent){
    let page=cache.onlinePage(target.scope,mode,params,wire,known);
    if(page?.discarded)return note('discarded');
    if(!page&&!window.CodexBridgeNativeOffline){
      const hydrated=await chatSyncWithin(()=>cache.hydrateOnline(target.scope,wire,known));
      if(signal?.aborted||scope!==target.scope||!active()||target.authorized&&!target.authorized())return blocked();
      if(hydrated){known=hydrated;page=cache.onlinePage(target.scope,mode,params,wire,known);}
      if(page?.discarded)return note('discarded');
    }
    if(!page){
      wire=await fetchPage();
      if(!wire||signal?.aborted||!active()||target.authorized?.()===false)return null;
      page=cache.onlinePage(target.scope,mode,params,wire,known);
      if(page?.discarded)return note('discarded');
    }
    // onlinePage replaces even unchanged rows with sanitized copies. Keep
    // their proofs weakly attached only while that exact content survives.
    for(const proof of offered||[]){
      const row=cache.resident.get(scope)?.rows.get(proof.key);
      if(row&&row.version===proof.version&&row.turnId===proof.turnId&&row.text===proof.text)chatPrefixProofs.set(row,proof);
    }
    // Persistence is a separate lane. It cannot delay an authenticated response.
    // Persist the same resolved rows that were accepted for display. A delta or
    // not-modified reply alone cannot repair a missing native first page.
    const displayed=!!(page&&window.CodexBridgeNativeOffline);
    void cache.write(target.scope,mode,params,displayed?page:wire,{source,title:target.title,validation:known,displayed}).catch(()=>{});
    const tip=bundled?.processTip;
    if(page&&offer&&tip&&bundled.recent===wire&&tip.key===offer.key&&tip.base===offer.base&&
       tip.version!==offer.base&&chatTipVersion(tip.version)&&chatTipAllowed(cache,target.scope,known,offer)){
      offer.version=tip.version;
      offer.read=query=>{
        try{return chatTipPage(target,offer,tip,known,query,active,bundled.tail);}
        catch{return null;} // The optional read never suppresses a normal process request.
      };
    }
    return page||wire;
  }
  const page=await cache.write(target.scope,mode,params,wire,{
    source,title:target.title,legacyScope:target.legacyScope,validation:known
  });
  if(page?.discarded)return note('discarded');
  if(page){
    if(source==='prefetch'&&mode==='recent'&&Array.isArray(page.index)&&active()&&!signal?.aborted&&target.authorized?.()!==false){
      const validation=cache.onlineKnown(target.scope,mode,params,source);
      if(!validation.skip&&validation.generation===known.generation&&validation.epoch===known.epoch&&
         validation.revision===known.memoryRevision&&validation.clearRevision===known.clearRevision)
        cache.onlinePage(target.scope,mode,params,page,validation);
    }
    return {...wire,...page,meta:wire.meta,session:wire.session};
  }
  if(!wire.notModified&&!wire.unchanged?.length)return wire;
  if(source!=='manual'||!active())return null;
  // A cache record may have been evicted between conditional request and commit.
  const full=await fetchPage();
  if(!full)return null;
  if(target.authorized&&!target.authorized())return null;
  const written=await cache.write(target.scope,mode,params,full,{source,title:target.title,legacyScope:target.legacyScope,validation:known});
  return written?.discarded?note('discarded'):full;
}
// Reconstruct only a proved assistant edit. All controls come from the
// preceding authorized page, which the server compared in full. A mismatch
// (including an evicted body or a skipped frame) falls back to a normal read.
function applyChatUpdate(target,base,update){
  const cache=window.BridgeChatSyncCache,delta=update?.delta,edit=delta?.edit,scope=target.scope;
  if(!edit||!target.follow||!base?.updateCursor||base.updateCursor!==delta.from||
     base.version!==delta.baseVersion||base.sourceVersion!==delta.baseSource||
     base.frame!==delta.baseFrame||!cache?.active(scope)||!chatSyncForeground()||
     target.offline||window.OfflineChatReader?.enabled||target.authorized?.()===false)return;
  const version=value=>typeof value==='string'&&/^[0-9a-f]{24}$/.test(value);
  const cursor=/^([0-9a-f]{16})\.([1-9]\d{0,15})$/;
  const before=cursor.exec(delta.from),after=cursor.exec(update.cursor);
  if(!before||!after||before[1]!==after[1]||Number(before[2])>=Number(after[2]))return;
  if(![delta.baseFrame,delta.baseVersion,delta.baseSource,delta.version,delta.sourceVersion,delta.frame,
       edit.version,edit.bodyHash].every(version)||typeof edit.text!=='string'||typeof edit.truncated!=='boolean'||
     !Number.isSafeInteger(edit.bodyChars)||edit.bodyChars<0||
     delta.sequence!==undefined&&!Number.isSafeInteger(delta.sequence))return;
  const memory=cache.resident.get(scope),frame=memory?.frame;
  if(frame?.token!==base.frame||memory.bodyEpoch!==cache.epoch||memory.bans.size||
     !frame.index.every(item=>memory.rows.get(item.key)?.version===item.version))return;
  const prior=base.rows?.find(row=>row.key===edit.key);
  if(prior?.role!=='assistant'||prior.turnId!==edit.turnId||!['inProgress','active'].includes(prior.turnStatus)||
     prior.version===edit.version||prior.version!==memory.rows.get(edit.key)?.version||prior.attachments?.length||prior.interaction||
     edit.bodyBase!==undefined&&(edit.bodyBase!==prior.version||!edit.textOffset)||
     edit.bodyTail!==undefined&&(!edit.truncated||typeof edit.bodyTail!=='string'||edit.bodyBase!==prior.version))return;
  const known=cache.onlineKnown(scope,'recent',{},'live');
  if(known.skip)return;
  known.frame=frame;
  const row={...prior};
  for(const name of ['bodyBase','bodyTail','baseChars','tailFiles','textOffset','totalChars','textLength','byteLength'])
    delete row[name];
  for(const name of ['text','version','truncated','bodyHash','bodyChars','textOffset','bodyBase','bodyTail',
    'totalChars','textLength','byteLength'])if(edit[name]!==undefined)row[name]=edit[name];
  const wire={...base,version:delta.version,sourceVersion:delta.sourceVersion,updateCursor:update.cursor,
    frame:delta.frame,baseFrame:delta.baseFrame,rows:[row],reusedBytes:delta.reusedBytes,notModified:false};
  if(delta.sequence!==undefined)wire.meta={...base.meta,sequence:delta.sequence};
  if(!chatRestoreFrame(wire,known)||!chatRestorePrefixes(wire,known))return;
  if(row.truncated?row.bodyBase!==prior.version||!row.bodyTail||row.baseChars===undefined:
     row.bodyChars!==chatScalarLength(row.text)||row.bodyTail!==undefined)return;
  const page=cache.onlinePage(scope,'recent',{},wire,known);
  if(!page||page.discarded)return;
  const displayed=!!window.CodexBridgeNativeOffline;
  void cache.write(scope,'recent',{},displayed?page:wire,{source:'live',title:target.title,validation:known,displayed}).catch(()=>{});
  return page;
}

// Open the foreground subscription alongside cache lookup and renderer load.
// Retain at most the latest notification until the selected timeline takes it.
function beginChatUpdates(target,active){
  const updates=window.BridgeUpdates;
  if(!target.updates||target.offline||!window.BridgeChatSyncCache?.sessionEvents||
     !updates?.canFollow?.()||!globalThis.crypto?.getRandomValues||
     window.BridgeCloudWorkbench||window.BridgeSharedRelay||!active()||!chatSyncForeground())return;
  const follow=Array.from(crypto.getRandomValues(new Uint8Array(12)),b=>b.toString(16).padStart(2,'0')).join('');
  target.follow=follow;
  let consumer,resolve;
  const ready=new Promise(done=>{resolve=done;});
  const stop=updates.listen({...target.updates,follow},async head=>{
    const current=consumer||await ready;
    if(current?.active())return current.changed(head);
  },{catchUp:true,immediate:true,active:()=>consumer?consumer.active():active(),failed:error=>consumer?.failed(error)});
  return {
    take(reader){consumer=reader;resolve(reader);return stop;},
    cancel(){if(!consumer){resolve(null);stop();}}
  };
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
  const cache=window.BridgeChatSyncCache,epoch=cache?.epoch,generation=cache?.generation;
  // An already authorized tab can read its local preview while loading the renderer.
  const mayPreview=()=>valid()&&chatSyncVisible()&&cache?.active(target.scope)&&cache.epoch===epoch&&
    cache.generation===generation;
  const watch=beginChatUpdates(target,()=>valid()&&active());
  const preview=target.scope&&active()&&mayPreview()
    ?cache.localPreview(target.scope).catch(()=>null):null;
  const promise=readChatSync(target,'recent',{},'manual',()=>valid()&&active()&&chatSyncForeground(),undefined,preview)
    .then(page=>({page}),error=>({error}));
  return {
    promise,preview,mayPreview,close,watch,get removedTurns(){return removedTurns;},
    valid,
    cancel(){cancelled=true;watch?.cancel();close();window.BridgeSyncPrefetch?.settled(target.scope,token);}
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
window.BridgeChatSync={visible:chatSyncVisible,foreground:chatSyncForeground,scope:chatSyncScope,read:readChatSync,change:applyChatUpdate,watch:beginChatUpdates,begin:beginSelectedChatSync,prefetch:prefetchChatSync};
