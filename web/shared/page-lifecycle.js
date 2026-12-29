'use strict';

// A navigation attempt can be cancelled without a pageshow. A later paint of
// this same, visible document proves it survived; pagehide invalidates that
// proof. Native foreground/route events alone never revive a hidden document.
// Load before other startup scripts: pagehide listeners can settle promises
// between callbacks, so reads must be cancelled before their rejection runs.
window.BridgePageLifecycle=(()=>{
  let phase='active',generation=0,frame=null;
  const reads=new Map();
  // Give a burst of chat actions one bounded turn before reading the next
  // file block. No polling, and no timer unless a transfer actually competes.
  let actions;
  function prioritize(){
    const turn=actions??={pending:0,until:Date.now()+200,waiting:new Set()};
    turn.pending++;
    return ()=>{
      if(--turn.pending)return;
      if(actions===turn)actions=null;
      for(const done of turn.waiting)done();
    };
  }
  function beforeTransfer(signal){
    const turn=actions;
    if(!turn||signal?.aborted)return;
    const remaining=Math.min(200,turn.until-Date.now());
    if(remaining<=0)return;
    return new Promise(resolve=>{
      const done=()=>{
        clearTimeout(timer);signal?.removeEventListener('abort',done);turn.waiting.delete(done);resolve();
      };
      const timer=setTimeout(done,remaining);
      turn.waiting.add(done);signal?.addEventListener('abort',done,{once:true});
    });
  }
  const cancelled=error=>error?.code==='page_read_cancelled';
  const cancellation=()=>Object.assign(Error('Page read cancelled'),{name:'AbortError',code:'page_read_cancelled'});
  const visible=()=>!document.hidden&&window.BridgeChatForeground!==false;
  function publish(){window.dispatchEvent(new Event('bridge-page-read-state'));}
  function clearFrame(){if(frame!==null)window.cancelAnimationFrame(frame);frame=null;}
  function pause(next){
    clearFrame();phase=next;generation++;
    for(const read of reads.keys())read.abort(cancellation());
    publish();
  }
  function survived(){
    if(phase!=='leaving'||frame!==null||!visible())return;
    const revision=generation;
    frame=window.requestAnimationFrame(()=>{
      frame=null;
      if(revision!==generation||phase!=='leaving'||!visible())return;
      phase='active';publish();
    });
  }
  window.addEventListener('beforeunload',()=>{pause('leaving');survived();});
  window.addEventListener('pagehide',()=>pause('hidden'));
  window.addEventListener('pageshow',()=>{clearFrame();phase='active';publish();});
  window.addEventListener('bridge-channel-changed',()=>window.BridgePageLifecycle.cancelChatReads());
  for(const name of ['bridge-chat-foreground','bridge-channel-changed','focus'])window.addEventListener(name,survived);
  document.addEventListener('visibilitychange',survived);
  return {
    prioritize,beforeTransfer,
    canRead:()=>phase==='active',cancelled,get phase(){return phase;},
    // Capture only operations that started before a native path change.
    // A delayed recovery must not cancel a new request made on that path.
    pendingChatReads(){return [...reads.keys()].filter(read=>reads.get(read));},
    cancelChatReads(pending=reads.keys()){
      for(const read of pending)if(reads.get(read))read.abort(cancellation());
    },
    read(upstream,chatRead=false){
      if(phase!=='active')throw cancellation();
      const revision=generation,controller=new AbortController();
      const abort=()=>controller.abort(upstream.reason);
      if(upstream?.aborted)abort();else upstream?.addEventListener('abort',abort,{once:true});
      reads.set(controller,chatRead);
      // One selected transcript request, including its response body. A new
      // scan page gets its own budget. Streams, posts and uploads never use it.
      const timer=chatRead?setTimeout(()=>controller.abort(Object.assign(
        Error(BridgeI18n.t('读取超时，请重试')),{code:'chat_read_timeout',name:'TimeoutError'})),30000):null;
      const clear=()=>{if(timer!==null)clearTimeout(timer);};
      if(chatRead)controller.signal.addEventListener('abort',clear,{once:true});
      return {
        signal:controller.signal,
        // A native bridge can acknowledge cancellation while leaving either
        // fetch or the body promise pending. Detach the consumer immediately.
        wait(operation){
          if(!chatRead)return operation;
          const signal=controller.signal;
          return new Promise((resolve,reject)=>{
            const cancel=()=>reject(signal.reason);
            if(signal.aborted)cancel();
            else signal.addEventListener('abort',cancel,{once:true});
            Promise.resolve(operation).then(value=>{
              signal.removeEventListener('abort',cancel);
              if(signal.aborted)value?.body?.cancel?.()?.catch?.(()=>{});
              else resolve(value);
            },error=>{
              signal.removeEventListener('abort',cancel);
              reject(error);
            });
          });
        },
        check(){
          if(controller.signal.aborted)throw controller.signal.reason;
          if(revision!==generation)throw cancellation();
        },
        release(){
          clear();controller.signal.removeEventListener('abort',clear);
          reads.delete(controller);upstream?.removeEventListener('abort',abort);
        },
      };
    },
  };
})();
