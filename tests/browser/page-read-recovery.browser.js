// Isolated bootstrap fixture only. Uses the production API and submit handler;
// synthetic fetch responses never contact a native Agent or a real gateway.
async function runPageReadRecoveryChecks(){
  if(!window.__startupTest)throw Error('Synthetic gateway required');
  await BridgeFeatures.load('chat');
  const checks=[],check=(value,label)=>{if(!value)throw Error(label);checks.push(label);};
  const paint=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
  const originalFetch=window.fetch,sid='77777777-7777-4777-8777-777777777777';
  const old={id:currentId,host:currentHost,gateway:draftGateway,scope:codexDraftScope,state,text:$('message').value,foreground:window.BridgeChatForeground,timeline:chatTimeline};
  let bodySignal,sendCount=0,acceptSend,bodyStarted=false;
  BridgeUpdates.suspend();
  try{
    dispatchEvent(new Event('beforeunload'));
    await api('/api/auth').then(()=>check(false,'navigation read must pause'),error=>check(BridgePageLifecycle.cancelled(error),'navigation has a typed cancellation'));
    await paint();
    await api('/api/auth');check(BridgePageLifecycle.canRead(),'surviving document can check auth without pageshow');

    window.fetch=(url,options)=>{
      if(String(url)==='/__body-check'){
        bodySignal=options.signal;
        return Promise.resolve(new Response(new ReadableStream({start(controller){
          bodyStarted=true;controller.enqueue(new TextEncoder().encode('{"partial":'));
          options.signal.addEventListener('abort',()=>controller.error(options.signal.reason),{once:true});
        }}),{headers:{'Content-Type':'application/json'}}));
      }
      if(String(url).includes('/api/sessions/'+sid+'/send')){
        sendCount++;return new Promise(resolve=>acceptSend=()=>resolve(new Response('{"status":"accepted"}',{headers:{'Content-Type':'application/json'}})));
      }
      return originalFetch.call(window,url,options);
    };
    const read=api('/__body-check').then(()=>check(false,'cancelled body must not return'),error=>{
      check(BridgePageLifecycle.cancelled(error),'body cancellation remains a lifecycle result');
      $('toast').hidden=true;toast(error);check($('toast').hidden,'internal cancellation does not show a toast');
    });
    await paint();check(bodyStarted,'response body started before pagehide');
    dispatchEvent(new Event('pagehide'));await read;
    check(bodySignal.aborted,'pagehide cancels the response body');
    dispatchEvent(new Event('bridge-channel-changed'));dispatchEvent(new Event('bridge-chat-foreground'));await paint();
    check(!BridgePageLifecycle.canRead(),'late route and native events cannot revive pagehide');
    dispatchEvent(new Event('pageshow'));await api('/api/auth');

    currentId=sid;currentHost='local';draftGateway='lifecycle-fixture-'+crypto.randomUUID();codexDraftScope=null;codexDraftTouched=false;chatTimeline=null;
    bindCodexDraft({draftAccountIdentity:'fixture-account'});
    state={status:'idle',connected:true,access:{source:'desktop',canSend:true}};
    $('message').value='single accepted message';$('message').dispatchEvent(new Event('input',{bubbles:true}));
    const pending=$('composer').onsubmit({preventDefault(){}});
    const deadline=performance.now()+3000;
    while(!acceptSend&&performance.now()<deadline)await new Promise(resolve=>setTimeout(resolve,10));
    check(!!acceptSend,'production submit handler sent its request');
    $('message').value='keep the later draft';$('message').dispatchEvent(new Event('input',{bubbles:true}));
    dispatchEvent(new Event('pagehide'));acceptSend();await pending;
    check(sendCount===1,'navigation never repeats the message write');
    check(!composerDrafts.pendingSend(codexDraftScope),'accepted receipt settles its pending identity');
    check($('message').value==='keep the later draft','late acknowledgement preserves the new draft');
    check(!$('send-error').textContent,'read cancellation is not a send failure');
    window.BridgeChatForeground=false;dispatchEvent(new Event('pageshow'));
    check(!BridgeChatSync.foreground()&&BridgeChatSync.visible()===false,'native background still pauses page sync');
    window.BridgeChatForeground=true;dispatchEvent(new Event('bridge-chat-foreground'));
    check(BridgeChatSync.foreground(),'native foreground restores sync eligibility');
    return {passed:checks.length,checks};
  }finally{
    window.fetch=originalFetch;window.BridgeChatForeground=old.foreground;dispatchEvent(new Event('pageshow'));
    currentId=old.id;currentHost=old.host;draftGateway=old.gateway;codexDraftScope=old.scope;state=old.state;chatTimeline=old.timeline;$('message').value=old.text;
  }
}
