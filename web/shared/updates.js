'use strict';

// A new stream starts a new session cursor. Keep the page's subscription
// intact while the foreground project panel changes its watch handle.
window.BridgeUpdates=(stream=>{
  const page=stream(false),panel=stream(true);
  const both=method=>(...args)=>{page[method](...args);panel[method](...args);};
  return {
    listen(spec,...args){return (spec.kind==='workspace'?panel:page).listen(spec,...args);},
    sync:both('sync'),bind:both('bind'),suspend:both('suspend'),
    beforeRead:page.beforeRead,canFollow:page.canFollow,canObserveWorkspace:panel.canObserveWorkspace,
  };
})(function stream(passive){
  const listeners=new Set(),path='/api/updates';
  const legacyTopics=['clients','notifications','activity','list','session','queue','agents','terminal'];
  let context,connection,timer,leaving=false,desired='',failures=0,hidden=false,preferStream=false,unsupported=false;
  const visible=()=>context&&!hidden&&!document.hidden&&window.BridgeChatForeground!==false&&window.BridgePageLifecycle?.canRead()!==false&&
    !window.OfflineChatReader?.enabled&&(window.BridgeHotOffline?.canReadOnline?.()??navigator.onLine!==false);
  let networkEpoch,pathRecovery;
  const switching=()=>!window.BridgeCloudWorkbench&&!window.BridgeSharedRelay&&window.BridgeChannelLink?.switching===true;
  const waitingForRoute=()=>pathRecovery&&(pathRecovery.waiting||switching());
  function cancelPathRecovery(){
    if(!pathRecovery)return;
    clearTimeout(pathRecovery.timer);pathRecovery=null;
  }
  function stop(){
    cancelPathRecovery();clearTimeout(timer);timer=null;
    for(const listener of listeners){clearTimeout(listener.retry);listener.retry=null;}
    const previous=connection;connection=null;
    clearTimeout(previous?.pollTimer);clearTimeout(previous?.catchUpTimer);
    previous?.abort.abort();previous?.socket?.close();
  }
  function dispatch(listener,head){
    // A resume or local write always requires a fresh read. Coalesce stream
    // hints only when they cannot erase that stronger invalidation.
    if(!listener.dirty||listener.head)listener.head=head;
    listener.dirty=true;
    if(listener.busy||listener.retry)return;
    const current=context;
    listener.busy=true;
    void (async()=>{
      try{
        while(listener.dirty&&context===current&&listeners.has(listener)&&visible()&&listener.active()){
          listener.dirty=false;
          const pending=listener.head;listener.head=undefined;
          let error,retry=false;
          try{retry=await listener.changed(pending)===false;}catch(value){error=value;retry=![400,401,403,404,405,410,422].includes(value?.status);}
          if(context!==current||!listeners.has(listener))return;
          if(!visible()||!listener.active()){listener.dirty=true;return;}
          if(error&&!window.BridgePageLifecycle?.cancelled(error))listener.failed?.(error);
          if(retry){
            if(listener.dirty)continue; // A newer revision arrived during this read.
            listener.dirty=true;
            listener.retry=setTimeout(()=>{listener.retry=null;if(context===current&&listeners.has(listener)&&visible()&&listener.active())dispatch(listener);},Math.min(30000,1000*2**Math.min(listener.failures||0,5)));
            listener.failures=(listener.failures||0)+1;break;
          }
          listener.failures=0;
        }
      }finally{listener.busy=false;if(context!==current&&listener.dirty&&listeners.has(listener)&&visible()&&listener.active())dispatch(listener);}
    })();
  }
  function invalidate(listener,head){
    // A newer gateway revision is fresh evidence, not another retry of the
    // failed read. Do not hold it behind an older exponential backoff.
    clearTimeout(listener.retry);listener.retry=null;listener.failures=0;
    dispatch(listener,head);
  }
  function listen(spec,changed,{active=()=>true,failed,catchUp=false,immediate=false}={}){
    const listener={key:JSON.stringify(spec),changed,active,failed,catchUp,follow:!!spec.follow};
    listeners.add(listener);sync(null,immediate);
    return ()=>{clearTimeout(listener.retry);listeners.delete(listener);sync();};
  }
  function sync(event,immediate=false){
    const ready=visible(),keys=new Set(),returning=[];
    if(window.BridgePageLifecycle?.phase==='leaving')leaving=true;
    for(const item of listeners){
      const resume=item.paused;
      item.paused=!!context&&!ready;
      if(!ready)continue;
      const selected=item.active();
      if(item.follow&&item.selected===false&&selected&&!resume&&!item.resume&&!context.legacySession&&
         !unsupported&&!context.rejectedSpecs.has(item.key))returning.push(item);
      item.selected=selected;
      if(!selected)continue;
      keys.add(item.key);
      // A new subscription can start at the latest revision without ever
      // announcing changes that happened while its reader was suspended.
      // Workspace subscriptions compare the just-authorized baseline on
      // every reconnect. A visibility event alone is not a file change.
      if(!passive&&(item.catchUp?resume:event?.type==='bridge-page-read-state')&&!context.rejectedSpecs.has(item.key)){
        if(item.catchUp)window.BridgeReadDiagnostics?.record('resume');
        // A reload can paint the outgoing document once between beforeunload
        // and pagehide. Wait for the new foreground stream in that document.
        if(resume&&(item.follow||context.initial))item.resume=true;
        else invalidate(item);
      }
    }
    const sorted=[...keys].sort();
    const key=sorted.join('\n');
    if(key===desired&&(timer||connection?.key===key))return;
    // A quick trip into a subfolder and back can settle on the very
    // same checked handle. Keep the watch unless we missed a hint.
    const retained=passive&&timer&&connection&&!connection.gap&&connection.key===key;
    clearTimeout(timer);timer=null;desired=key;
    if(retained&&!immediate&&!returning.length)return;
    if(!sorted.length){stop();preferStream=false;return;}
    if(immediate||returning.length){
      stop();void open(key,sorted);
      // A retained timeline already has its rows. Revalidate when the user
      // selects it, in parallel with the new stream, just like a fresh open.
      for(const item of returning)invalidate(item);
      return;
    }
    // Hold the active stream until layout and provider changes settle.
    // An outgoing document may still paint during a network reload. Only a
    // cancelled navigation needs its own stream back. Ordinary foregrounding
    // and a BFCache pageshow keep their regular schedule.
    // Give rapid folder navigation time to settle on a single watch.
    const moving=passive&&connection;
    timer=setTimeout(()=>{stop();void open(key,sorted);},leaving?300:moving?240:80);
  }
  async function open(key,allKeys){
    leaving=false;
    const current=context,stream=connection={key,abort:new AbortController()};
    const missing=new Set();
    for(const item of listeners)if(item.resume&&allKeys.includes(item.key)){
      item.resume=false;
      if(!item.active()||current.rejectedSpecs.has(item.key))continue;
      if(!current.initial)invalidate(item);
      else if(!unsupported)missing.add(item.key);
    }
    const activeKeys=allKeys.filter(value=>!current.rejectedSpecs.has(value));
    // The gateway accepts 16 specs per stream; excess topics use the same
    // scoped polling as undeclared topics until subscriptions are removed.
    const keys=activeKeys.filter(value=>{
      const {kind,pollOnly}=JSON.parse(value);
      return !pollOnly&&current.topics.has(kind);
    }).slice(0,16);
    const legacy=activeKeys.filter(value=>!keys.includes(value));
    const specs=keys.map(value=>JSON.parse(value));
    if(current.legacySession)for(const spec of specs)delete spec.follow;
    const body=JSON.stringify({specs});
    const downgrade=()=>{
      if(!specs.some(spec=>spec.follow))return false;
      current.legacySession=true;reopen=true;
      return true;
    };
    const matches=()=>connection===stream&&context===current&&!stream.abort.signal.aborted;
    const poll=pollKeys=>{
      if(!matches()||!visible())return;
      clearTimeout(stream.pollTimer);
      // A passive workspace hint never opts the user into polling files or Git.
      if(passive)return;
      for(const listener of listeners)if(pollKeys.includes(listener.key)&&listener.active())dispatch(listener);
      stream.pollTimer=setTimeout(()=>poll(pollKeys),3000);
    };
    const pollLegacy=()=>{if(legacy.length&&!stream.pollTimer)poll(legacy);};
    if(unsupported){if(activeKeys.length)poll(activeKeys);return;}
    if(!keys.length){if(legacy.length)poll(legacy);return;}
    // A negotiated stream announces the current revision of every active
    // topic. Only read ahead of it when that first announcement stalls.
    for(const key of legacy)missing.delete(key);
    const catchUp=()=>{
      if(!missing.size||!matches()||!visible())return;
      for(const item of listeners)if(missing.has(item.key)&&item.active())invalidate(item);
      missing.clear();
    };
    if(missing.size)stream.catchUpTimer=setTimeout(catchUp,1200);
    let watchdog,reader,terminal=false,fallbackOnly=false,reopen=false,received=false;
    // Losing an established subscription need not change the phone's network.
    // Let the existing throttled handoff check verify the route. A dropped
    // stream alone cannot declare an outage or authorize a different address.
    const transportLost=()=>{
      const link=window.BridgeChannelLink,state=window.CodexBridgeNativeOffline;
      if(!received||passive||!matches()||key!==desired||leaving||!visible()||pathRecovery||
         window.BridgeCloudWorkbench||window.BridgeSharedRelay||state?.foreground===false||
         state?.networkAvailable===false||!link||link.down||link.switching)return;
      window.BridgeMobileHandoff?.unreachable?.();
    };
    stream.abort.signal.addEventListener('abort',()=>clearTimeout(watchdog),{once:true});
    const watch=()=>{clearTimeout(watchdog);watchdog=setTimeout(()=>{
      transportLost();
      stream.abort.abort('timeout');stream.socket?.close();
    },40000);};
    const visit=(index,call)=>{
      if(!Number.isInteger(index)||!keys[index])throw Error('Invalid update index');
      if(missing.delete(keys[index])&&!missing.size)clearTimeout(stream.catchUpTimer);
      let handled=false;
      for(const listener of listeners)if(listener.key===keys[index]&&listener.active()){handled=true;call(listener);}
      if(!handled)stream.gap=true;
    };
    const receive=text=>{
      if(text.length>4096)throw Error('Update frame too large');
      const event=JSON.parse(text);
      const {changed,unavailable}=event;
      if(event.heartbeat!==true&&(!Array.isArray(changed)||!Array.isArray(unavailable)))throw Error('Invalid update event');
      cancelPathRecovery();window.BridgeChannelLink?.activity?.();
      if(event.heartbeat===true){pollLegacy();return;}
      if(changed.length)failures=0;
      for(const index of changed)visit(index,listener=>{
        const head=specs[index]?.follow&&event.heads?.[index];
        invalidate(listener,/^[0-9a-f]{16}\.[1-9]\d{0,15}$/.test(head?.cursor)?head:undefined);
      });
      for(const index of unavailable)visit(index,item=>item.failed?.(Object.assign(Error('Update source unavailable'),{code:'source_unavailable'})));
      pollLegacy();
    };
    const isolate=async(subset,probe)=>{
      const rejected=[],healthy=[];
      const split=async list=>{
        if(!matches()||!list.length)return true;
        const outcome=await probe(list);
        if(!matches())return false;
        if(outcome==='ok'){healthy.push(...list);return true;}
        if(outcome==='rejected'){
          if(list.length===1){rejected.push(list[0]);return true;}
          const mid=Math.ceil(list.length/2);
          return await split(list.slice(0,mid))&&await split(list.slice(mid));
        }
        return false;
      };
      const mid=Math.ceil(subset.length/2);
      if(!await split(subset.slice(0,mid))||!await split(subset.slice(mid)))return null;
      return {rejected,healthy};
    };
    const probeWs=async subset=>{
      const address=new URL(path,location.href);
      address.protocol=address.protocol==='https:'?'wss:':'ws:';
      let protocols=['bridge.updates.v1',current.csrf];
      if(window.BridgeDevice?.protocols)protocols=await window.BridgeDevice.protocols(address,protocols);
      if(!matches())return 'abort';
      return new Promise(resolve=>{
        let settled=false;
        const done=(outcome,socket)=>{if(settled)return;settled=true;clearTimeout(probeTimer);socket?.close();resolve(outcome);};
        const socket=new WebSocket(address.href,protocols);
        const probeTimer=setTimeout(()=>done('error',socket),10000);
        stream.abort.signal.addEventListener('abort',()=>done('abort',socket),{once:true});
        socket.onopen=()=>{if(matches()&&!settled)socket.send(JSON.stringify({specs:subset.map(value=>JSON.parse(value))}));else done('abort',socket);};
        socket.onmessage=()=>done('ok',socket);
        socket.onclose=event=>done(event.code===1008?'rejected':'error',socket);
        socket.onerror=()=>done('error',socket);
      });
    };
    const probeHttp=async subset=>{
      const controller=new AbortController(),onAbort=()=>controller.abort();
      stream.abort.signal.addEventListener('abort',onAbort,{once:true});
      try{
        const res=await fetch(window.BridgeRelayURL?.(path)||path,{
          method:'POST',cache:'no-store',credentials:'same-origin',redirect:'error',signal:controller.signal,
          headers:{'Content-Type':'application/json','X-CSRF-Token':current.csrf},
          body:JSON.stringify({specs:subset.map(value=>JSON.parse(value))}),
        });
        if(res.status===400)return 'rejected';
        if(res.ok&&res.body&&res.headers.get('Content-Type')?.startsWith('text/event-stream')){
          controller.abort();void res.body.cancel().catch(()=>{});return 'ok';
        }
        return 'error';
      }catch{return 'error';}
      finally{stream.abort.signal.removeEventListener('abort',onAbort);controller.abort();}
    };
    const rejectIsolated=(isolated,error)=>{
      for(const bad of isolated.rejected){
        if(current.rejectedSpecs.size>=64)current.rejectedSpecs.delete(current.rejectedSpecs.values().next().value);
        current.rejectedSpecs.add(bad);
        for(const item of listeners)if(item.key===bad&&item.active())item.failed?.(error);
      }
      reopen=true;
    };
    try{
      if(!window.BridgeDirect&&!window.BridgeCloudWorkbench&&!window.BridgeSharedRelay&&
          !window.BridgeChannelLink?.alternate&&!preferStream&&typeof WebSocket==='function'){
        // The ordinary gateway gives the browser an upgrade; proxies that
        // cannot upgrade can deliver the same invalidations as a stream.
        let posted;
        stream.follow=specs.find(spec=>spec.follow)?.follow;
        if(stream.follow)stream.posted=new Promise(resolve=>{posted=resolve;});
        try{
          const address=new URL(path,location.href);
          address.protocol=address.protocol==='https:'?'wss:':'ws:';
          let protocols=['bridge.updates.v1',current.csrf];
          if(window.BridgeDevice?.protocols)protocols=await window.BridgeDevice.protocols(address,protocols);
          if(!matches())return;
          await new Promise((resolve,reject)=>{
            const socket=stream.socket=new WebSocket(address.href,protocols);
            watch();
            socket.onopen=()=>{
              if(matches())socket.send(body);
              posted?.();stream.posted=null;
            };
            socket.onmessage=event=>{
              if(!matches())return;
              try{receive(event.data);received=true;watch();}
              catch(error){reject(error);socket.close();}
            };
            socket.onclose=event=>reject(Object.assign(Error('Update socket closed'),{code:event.code}));
            socket.onerror=()=>reject(Object.assign(Error('Update socket unavailable'),{socketError:true}));
            stream.abort.signal.addEventListener('abort',resolve,{once:true});
          });
        }catch(error){
          if(!matches())return;
          if(received&&error.code!==4401){
            if(error.code===1006||error.socketError)transportLost();
            throw error;
          }
          if(!received&&error.code===1008){
            if(downgrade())return;
            clearTimeout(watchdog);stream.socket?.close();stream.socket=null;
            if(keys.length>1){
              const isolated=await isolate(keys,probeWs);
              if(!matches())return;
              if(isolated&&isolated.rejected.length&&isolated.healthy.length){rejectIsolated(isolated,error);return;}
              if(isolated&&isolated.rejected.length&&!isolated.healthy.length){terminal=true;throw error;}
            }else{
              terminal=true;throw error;
            }
          }
          preferStream=true;
        }finally{
          posted?.();stream.posted=null;
          if(!received&&stream.abort.signal.reason==='timeout')preferStream=true;
          clearTimeout(watchdog);stream.socket?.close();stream.socket=null;
        }
        if(!matches())return;
      }
      received=false;
      watch();
      const response=await fetch(window.BridgeRelayURL?.(path)||path,{
        method:'POST',cache:'no-store',credentials:'same-origin',redirect:'error',signal:stream.abort.signal,
        headers:{'Content-Type':'application/json','X-CSRF-Token':current.csrf},body,
      });
      if(!matches())return;
      if([404,405,501].includes(response.status)){
        unsupported=true;terminal=true;fallbackOnly=true;clearTimeout(watchdog);poll(activeKeys);return;
      }
      if(response.status===401||response.status===403){
        terminal=true;
        const value=await response.json().catch(()=>null);
        if(matches()&&(response.status===401||value?.authStatus==='revoked'))current.rejected(value?.authStatus);
      }
      if(response.status===400&&downgrade())return;
      if(response.status===400&&keys.length>1){
        clearTimeout(watchdog);
        const isolated=await isolate(keys,probeHttp);
        if(!matches())return;
        if(isolated&&isolated.rejected.length&&isolated.healthy.length){
          rejectIsolated(isolated,Object.assign(Error('Update stream unavailable'),{status:400}));
          return;
        }
      }
      if(!response.ok||!response.body||!response.headers.get('Content-Type')?.startsWith('text/event-stream')){
        terminal||=[400,404,405,501].includes(response.status)||response.ok;
        throw Object.assign(Error('Update stream unavailable'),{status:response.status});
      }
      pollLegacy();
      reader=response.body.getReader();
      const decoder=new TextDecoder();
      let buffer='';
      while(matches()){
        watch();
        let chunk;
        try{chunk=await reader.read();}
        catch(error){
          if(!error?.status&&(error?.name==='TypeError'||error?.name==='NetworkError'))transportLost();
          throw error;
        }
        if(!matches())return;
        const {value,done}=chunk;
        if(done){transportLost();throw Error('Update stream closed');}
        buffer+=decoder.decode(value,{stream:true});
        let end;
        while((end=buffer.indexOf('\n\n'))>=0){
          const line=buffer.slice(0,end);buffer=buffer.slice(end+2);
          if(line.startsWith(':')){
            if(line===': heartbeat')received=true;
            cancelPathRecovery();window.BridgeChannelLink?.activity?.();continue;
          }
          if(!line.startsWith('data: '))throw Error('Invalid update event');
          receive(line.slice(6));received=true;
        }
        if(buffer.length>4096)throw Error('Update frame too large');
      }
    }catch(error){
      if(connection===stream&&context===current&&(!stream.abort.signal.aborted||stream.abort.signal.reason==='timeout')){
        if(!terminal&&!error.code&&(!error.status||error.status>=500))catchUp();
        for(const item of listeners)if(activeKeys.includes(item.key)&&item.active())item.failed?.(error);
      }
    }finally{
      clearTimeout(stream.catchUpTimer);clearTimeout(watchdog);if(reader)void reader.cancel().catch(()=>{});
      if(!fallbackOnly)clearTimeout(stream.pollTimer);
      if(connection===stream&&reopen){
        connection=null;
        if(context===current&&visible())void open(key,allKeys);
      }else if(connection===stream&&!terminal){
        connection=null;
        if(visible()&&!timer)timer=setTimeout(()=>{
          timer=null;
          // A pending handoff or its bounded fallback will reopen the stream.
          if(!waitingForRoute())sync();
        },Math.min(30000,1000*2**Math.min(failures++,5))+Math.random()*500);
      }
    }
  }
  for(const name of ['online','offline','bridge-chat-foreground','pagehide','pageshow']){
    window.addEventListener(name,event=>{
      if(event.type==='pagehide'){hidden=true;leaving=false;}
      if(event.type==='pageshow')hidden=false;
      sync();
    });
  }
  function reconnect(){
    // The native peer has authenticated the new route. An old socket can stay
    // silent after a network change; do not wait for its watchdog or backoff.
    stop();failures=0;preferStream=false;
    if(visible())for(const listener of listeners){
      if(listener.active()&&!context.rejectedSpecs.has(listener.key)){
        listener.paused=false;
        if(!passive&&(listener.follow||context.initial))listener.resume=true;
        else if(!passive)invalidate(listener);
      }
    }
    sync(null,context?.initial===true);
  }
  window.addEventListener('bridge-channel-changed',reconnect);
  // The same HTTPS endpoint can survive a Wi-Fi / cellular transition
  // while its previous transport silently stops delivering events. Give
  // native route selection a chance to commit, and keep a responsive stream.
  window.addEventListener('codexbridge-native-offline-state',event=>{
    const state=event.detail,epoch=state?.networkEpoch;
    if(!window.CodexBridgeNativeOffline||typeof epoch!=='string'||!epoch)return;
    const previous=networkEpoch;networkEpoch=epoch;
    if(state.foreground!==true||state.networkAvailable!==true||!visible()){
      cancelPathRecovery();return;
    }
    if(!previous||previous===epoch||(!connection&&!failures)||unsupported)return;
    const pending=!passive&&window.BridgePageLifecycle?.pendingChatReads?.();
    // A later path may replace the snapshot, never extend an active handoff.
    if(waitingForRoute()){pathRecovery.epoch=epoch;pathRecovery.pending=pending;return;}
    cancelPathRecovery();
    const attempt=pathRecovery={epoch,pending};
    const recover=()=>{
      if(pathRecovery!==attempt)return;
      cancelPathRecovery();
      if(attempt.epoch!==networkEpoch||!visible())return;
      if(attempt.pending?.length)window.BridgePageLifecycle.cancelChatReads(attempt.pending);
      reconnect();
    };
    attempt.timer=setTimeout(()=>{
      if(pathRecovery!==attempt)return;
      // Native selection can start 400 ms after connectivity returns. Give
      // an actual candidate one bounded chance to commit before reopening
      // the old address. A heartbeat or accepted handoff cancels the wait.
      if(visible()&&switching()){
        attempt.waiting=true;
        attempt.timer=setTimeout(recover,750);
      }else recover();
    },450);
  });
  window.addEventListener('bridge-page-read-state',sync);
  document.addEventListener('bridge-hot-offline',sync);
  document.addEventListener('visibilitychange',sync);
  // A cached first screen can overlap the WebSocket upgrade. Wait only for
  // the subscribe frame to leave this page, never for a reply or reconnect.
  function beforeRead(follow){
    if(!follow||connection?.follow!==follow||!connection.posted)return;
    const sent=connection.posted;
    return new Promise(resolve=>{
      const timer=setTimeout(resolve,120);
      sent.then(()=>{clearTimeout(timer);resolve();});
    });
  }
  const canObserveWorkspace=()=>!!context?.topics.has('workspace')&&!unsupported&&
    !window.BridgeCloudWorkbench&&!window.BridgeSharedRelay;
  return {listen,sync,beforeRead,canObserveWorkspace,canFollow:()=>context?.topics.has('session')&&!context.legacySession&&!unsupported,
    bind(csrf,rejected,topics,initial){
      stop();networkEpoch=window.CodexBridgeNativeOffline?.networkEpoch||networkEpoch;
      // Old two-argument callers predate negotiation. A current auth response
      // without topics is different: older gateways return 404 without reading
      // a subscription body, which can break the next request on that socket.
      const advertised=arguments.length<3?legacyTopics:Array.isArray(topics)?topics:[];
      context={csrf,rejected,initial:initial===1,topics:new Set(advertised),rejectedSpecs:new Set()};
      failures=0;preferStream=false;unsupported=false;
      for(const listener of listeners){listener.resume=listener.dirty=false;listener.head=undefined;listener.failures=0;}
      sync();
    },
    suspend(){
      context=null;
      for(const item of listeners){item.resume=item.dirty=item.paused=false;item.head=undefined;}
      if(!passive)window.BridgePageLifecycle?.cancelChatReads?.();
      stop();
    }};
});
