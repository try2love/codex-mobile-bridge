// A route peer is a tiny, verified top-level WebView. Only native code can arm
// one; the chat document, its origin, composer and cached timeline stay alive.
(() => {
  if (window.BridgeCloudWorkbench || window.BridgeChannelLink) return;
  const initial = window.fetch.bind(window);
  const direct = (input,options) => (window.BridgeDirect?.send || initial)(input,options);
  const apiPath = path => {
    const url = new URL(path,location.origin);
    const pathname=window.BridgeDirect?window.BridgeRelayPath(url.pathname):url.pathname;
    if (url.origin!==location.origin || !pathname.startsWith('/api/') || url.username || url.password) throw Error('Invalid gateway request');
    return pathname+url.search;
  };
  const kept = new Set(['accept','content-type','x-csrf-token','range','if-range','if-none-match']);
  function headers(input) {return [...new Headers(input)].filter(([name])=>kept.has(name));}
  function api(input) {try {return apiPath(typeof input==='string'||input instanceof URL?String(input):input.url);} catch {return null;}}
  function signalError(){return new DOMException('Channel changed','AbortError');}
  let current=null, preview=null, target=location.origin, seq=0, down=false, failures=0, cycle=0, verifying=0, lastRace=0, backoff=3000, timer=0;
  const reads=new Set(), requests=new Map(), peers=new Set();
  const native = action => window.prompt('codexbridge-channels:__BRIDGE_CLIPBOARD_TOKEN__',action);
  let confirmAt=0, trafficVersion=0, proofTrafficVersion=0;
  let nextLanCheck=0, lastProof=-Infinity, lastTraffic=-Infinity, lastReport=-Infinity;
  let knownLan=new Set(), recovery=null, retryLan=0, manualUntil=0, pendingNetwork=false, proofRoute=0, entered=false;
  const foreground=()=>!window.BridgeCloudWorkbench&&!document.hidden&&window.BridgeChatForeground!==false;
  // A slow provider and a lost route both stall fetch. Check the current
  // route first: staging a peer cancels every pending read on commit.
  const stallDelay=4000;
  let earlyProof,probedAt=-Infinity;
  function tryAlternate(version){
    const now=performance.now();
    if(version!==routeVersion||!foreground()||preview||down||now<manualUntil||
       now-probedAt<stallDelay||recovery&&now<recovery.until)return;
    const menu=menuState();
    if(menu?.mode!=='auto'||menu.settling)return;
    probedAt=now;autoRoute('retry',menu);
  }
  function watchRead(path,method,version,signal){
    if(method!=='GET'&&method!=='HEAD'||signal.aborted)return;
    const url=new URL(path,location.origin);
    if(/\/(?:events|poll|changes|updates|stream|watch)$/.test(url.pathname)||
       url.searchParams.get('mode')==='watch'||['waitMs','wait'].some(k=>Number(url.searchParams.get(k))>0))return;
    let deadline;
    const pause=()=>clearTimeout(deadline);
    const stop=()=>{pause();signal.removeEventListener('abort',stop);};
    const progress=()=>{
      clearTimeout(deadline);
      if(signal.aborted||version!==routeVersion)return;
      const since=performance.now();
      deadline=setTimeout(()=>{
        if(version!==routeVersion||!foreground()||preview||down||performance.now()<manualUntil||
           Math.max(lastTraffic,lastProof,lastEvent)>since)return;
        window.BridgeChannelLink.check('stall');
      },stallDelay);
    };
    signal.addEventListener('abort',stop,{once:true});
    progress();
    return {progress,pause,stop};
  }
  function lan(address){
    try{
      const host=new URL(address).hostname;
      return /^(?:\d{1,3}\.){3}\d{1,3}$/.test(host)&&/^(?:10\.|192\.168\.|172\.(?:1[6-9]|2\d|3[01])\.)/.test(host);
    }catch{return false;}
  }
  // Only native challenge timings are comparable. The duration of a file
  // transfer or a busy provider's response is not a network measurement.
  const samples=new Map(), retries=new Set();
  let activeAddress,routeVersion=0,lastSwitch=-Infinity,nextAdaptive=0,lastEvent=-Infinity;
  function menuState(){
    try{
      const menu=JSON.parse(native('read'));
      if(menu?.current&&Array.isArray(menu.rows)){activeAddress=menu.current;return menu;}
    }catch{}
  }
  function measure(url,ms){
    const now=performance.now();
    const recent=(samples.get(url)||[]).filter(point=>now-point.at<180000);
    if(Number.isFinite(ms)&&ms>=-1&&ms<=120000){
      recent.push({ms,at:now});if(recent.length>4)recent.shift();
      if(samples.size>=16&&!samples.has(url))samples.delete(samples.keys().next().value);
      samples.set(url,recent);
    }
    const valid=recent.filter(point=>point.ms>=0);
    if(!valid.length)return null;
    const mean=valid.reduce((sum,point)=>sum+point.ms,0)/valid.length;
    const jitter=valid.reduce((sum,point)=>sum+Math.abs(point.ms-mean),0)/valid.length;
    const cost=mean+jitter+600*(1-valid.length/recent.length);
    const last=recent[recent.length-1],previous=recent[recent.length-2];
    const slow=last.ms>=800&&previous?.ms>=800&&last.at-previous.at>=15000;
    return {cost,slow};
  }
  function stopRecovery(){
    recovery=null;manualUntil=0;retries.clear();clearTimeout(retryLan);
  }
  function retryFailed(){
    if(!retries.size)return;
    // Wait out the native duplicate guard. A new catalog may add its own
    // failures; retry the union just once, intersected with live routes.
    retryLan=setTimeout(()=>{
      if(foreground()&&!preview&&!down)autoRoute('prefer',menuState(),'retry');
    },3200);
  }
  function finishAttempt(attempt){
    if(attempt!==recovery)return;
    recovery=null;clearTimeout(retryLan);
    if(!attempt.catalog){retryFailed();return;}
    retryLan=setTimeout(()=>{
      if(foreground()&&!preview&&!down)autoRoute('prefer',menuState(),'catalog');
      if(!recovery)retryFailed();
    },0);
  }
  function improves(menu,url,candidate){
    if(!candidate||performance.now()-lastSwitch<30000)return false;
    const current=measure(menu.current);
    if(lan(menu.current)){
      // A recovered LAN must win over a late public probe. Actual loss
      // and explicit user selection bypass this optional quality gate.
      return !!current?.slow&&candidate.cost<=current.cost*0.75;
    }
    return lan(url)&&candidate.cost<=Math.max(80,(current?.cost??0)*0.8);
  }
  function sample(url,ms){
    if(!foreground()||performance.now()<manualUntil)return false;
    const menu=menuState();
    if(!menu?.rows.some(row=>row.url===url)||menu.mode!=='auto'||menu.settling||preview||recovery?.winner||url===menu.current||!menu.localNetwork)return false;
    const candidate=measure(url,ms);
    const success=Number.isFinite(ms)&&ms>=0&&ms<=120000;
    const better=success&&improves(menu,url,candidate);
    // A network can be announced before it has a working route. Allow one
    // retry after *all* local proofs failed, never a second polling loop.
    if(recovery?.pending.delete(url)){
      const attempt=recovery;
      // The first proof can be slow. Keep the other candidates in this
      // race until one qualifies. A slow reply is not a total outage.
      if(better||(attempt.restore&&success&&ms<300)){
        // Native cookie validation and peer creation happen before prepare.
        // Preserve their ticket across catalog refreshes, but only briefly.
        clearTimeout(retryLan);attempt.pending=new Set([url]);attempt.winner=url;attempt.until=performance.now()+5000;
        retryLan=setTimeout(()=>finishAttempt(attempt),5000);
        return true;
      }
      if(success)attempt.reachable=true;
      if(!attempt.pending.size){
        if(!attempt.reachable&&attempt.retry)for(const failed of attempt.retry)retries.add(failed);
        finishAttempt(attempt);
      }
    }
    return better;
  }
  function autoRoute(reason,menu=menuState(),restore){
    if(!menu||!foreground()||performance.now()<manualUntil)return;
    // Do not stage a candidate that the pending native network event
    // would invalidate, or consume its three-second duplicate guard.
    if(menu.settling&&!down){nextLanCheck=performance.now()+1000;return;}
    entered=true;
    if(lan(menu.current))knownLan=new Set(menu.rows.map(row=>row.url).filter(lan));
    if(reason==='network'){
      // A lost local network is enough to try a verified public candidate;
      // it is not proof that the gateway is offline. Keep slow confirmation.
      if(menu.localNetwork&&lan(menu.current))return;
      reason=menu.localNetwork?'prefer':'retry';
      restore='network';
    }
    const first=reason==='outage',prefer=reason==='prefer';
    if(prefer){
      if(lan(menu.current))return;
      // Only a performance-driven switch needs to finish its dwell. A new
      // path must not spend the 90 s budget on a probe that never started.
      if(!restore&&performance.now()-lastSwitch<30000){nextLanCheck=lastSwitch+30000;return;}
    }
    let targets=menu.mode==='manual'?[]:menu.rows.map(row=>row.url).filter(url=>
      url!==menu.current && (lan(url)?menu.localNetwork:!prefer&&lan(menu.current)));
    if(prefer){
      const available=new Set(targets);
      if(restore==='retry')targets=targets.filter(url=>retries.has(url));
      if(restore==='catalog'){
        targets=targets.filter(url=>!knownLan.has(url));
        if(recovery){
          for(const url of recovery.pending)if(!available.has(url))recovery.pending.delete(url);
          if(!recovery.pending.size||performance.now()>=recovery.until)recovery=null;
        }
        if(!targets.length){knownLan=available;return;}
        // A new native race invalidates the previous ticket. Let eligible
        // probes finish before trying additions to the verified catalog.
        if(recovery){
          const attempt=recovery;
          if(!attempt.winner&&!attempt.catalog)retryLan=setTimeout(()=>finishAttempt(attempt),attempt.until-performance.now());
          attempt.catalog=true;return;
        }
      }
      knownLan=available;nextLanCheck=performance.now()+90000;
    }
    if(restore==='catalog')clearTimeout(retryLan);else stopRecovery();
    if(targets.length){
      const recoveryProbe=prefer&&!!restore;
      recovery={pending:new Set(targets),until:performance.now()+12000,restore:recoveryProbe,
        retry:recoveryProbe&&restore!=='retry'?targets:null};
      native(reason+':'+JSON.stringify(targets));
    }
    else if(first)native('unreachable');
  }
  function preferLan(menu,entry=false){
    if(!foreground()||performance.now()<Math.max(nextLanCheck,manualUntil)||down||preview||lan(activeAddress||target))return;
    menu??=menuState();
    // Legacy and newly paired views may have no route catalog. Do not
    // invoke the native prompt on each response while waiting for binding.
    if(!menu){nextLanCheck=performance.now()+90000;return;}
    autoRoute('prefer',menu,entry?'entry':null);
  }
  function state(lost){
    down=lost;document.documentElement.classList.toggle('bridge-route-down',lost);
    window.dispatchEvent(new Event('bridge-channel-sample'));
  }
  function traffic(path, started){
    // Public auth/health replies do not prove that this page can use the gateway.
    if(/^\/api\/(?:auth|health|login|pair|connection\/prove)(?:[/?]|$)/.test(path))return;
    const now=performance.now(), recovered=down||failures>0;
    lastTraffic=now;trafficVersion++;failures=0;confirmAt=0;backoff=3000;lastRace=0;
    if(!verifying)clearTimeout(timer);
    if(down)state(false);
    if(recovered||now-lastReport>=30000){lastReport=now;native('traffic:'+Math.min(120000,Math.max(0,Math.round(now-started))));}
    preferLan(undefined,!entered);
  }
  function reap(peer) {
    if(!peer || peer===current || peer===preview || peer.pending)return;
    peer.port?.close();try{peer.popup?.close();}catch{}peers.delete(peer);
  }
  function finish(id,error){
    const call=requests.get(id);if(!call)return;
    call.watch?.stop();
    requests.delete(id);call.signal?.removeEventListener('abort',call.abort);call.peer.pending--;
    if(error){call.reject(error);try{call.stream?.error(error);}catch{}}
    reap(call.peer);
  }
  function receive(event){
    const m=event.data||{},call=requests.get(m.id);if(!call || call.peer.port!==event.target)return;
    if(m.type==='head'||m.type==='data')call.watch?.pause();
    if(m.type==='error'){finish(m.id,new TypeError('Gateway connection failed'));return;}
    if(m.type==='head'){
      if(call.peer===current && call.version===routeVersion && m.status>=200 && m.status<300)traffic(call.path,call.started);
      const stream=m.body?new ReadableStream({
        start(controller){call.stream=controller;},
        pull(){call.watch?.progress();call.peer.port.postMessage({type:'pull',id:m.id});},
        cancel(){call.abort();}
      }):null;
      call.resolve(new Response(stream,{status:m.status,headers:m.headers}));
      if(!m.body)finish(m.id);
    }else if(m.type==='data')call.stream?.enqueue(new Uint8Array(m.bytes));
    else if(m.type==='end'){call.stream?.close();finish(m.id);}
  }
  async function routed(input, options){
    const path=api(input);if(!path)return direct(input,options);
    const req=new Request(input,options),method=req.method,started=performance.now(),version=routeVersion;
    if(!['GET','HEAD','POST'].includes(method))throw new TypeError('Unsupported gateway method');
    if(!current){
      if(method==='POST'){const response=await direct(input,options);if(response.ok&&!response.redirected&&version===routeVersion)traffic(path,started);return response;}
      const abort=new AbortController(), cancel=()=>abort.abort();reads.add(abort);
      const watch=watchRead(path,method,version,abort.signal);
      let stopBody;
      const release=()=>{
        watch?.stop();reads.delete(abort);req.signal.removeEventListener('abort',cancel);
        if(abort.signal.aborted)stopBody?.();
        stopBody=null;
      };
      abort.signal.addEventListener('abort',release,{once:true});
      req.signal.addEventListener('abort',cancel,{once:true});if(req.signal.aborted)cancel();
      try{const response=await direct(input,{...options,signal:abort.signal});
        if(abort.signal.aborted){response.body?.cancel().catch(()=>{});throw signalError();}
        if(response.ok && !response.redirected && version===routeVersion)traffic(path,started);
        if(!response.body){release();return response;}
        // Fetch resolves at the headers. Keep this read cancellable until its
        // body ends, otherwise a half-read old response blocks fresh updates.
        const reader=response.body.getReader();void reader.closed.then(release,release);
        const body=new ReadableStream({
          start(controller){
            stopBody=()=>{
              controller.error(signalError());
              reader.cancel().catch(()=>{});
            };
          },
          async pull(controller){
            watch?.progress();
            try{
              const {done,value}=await reader.read();
              if(!abort.signal.aborted){if(done)controller.close();else controller.enqueue(value);}
            }catch(error){controller.error(error);}
            finally{watch?.pause();}
          },
          cancel(reason){release();return reader.cancel(reason);}
        });
        const result=new Response(body,{status:response.status,statusText:response.statusText,headers:response.headers});
        for(const key of ['url','redirected','type'])Object.defineProperty(result,key,{value:response[key]});
        return result;}
      catch(error){release();throw error;}
    }
    const peer=current,id=++seq,body=method==='POST'?await req.arrayBuffer():null;
    if(req.signal.aborted || peer!==current)throw signalError();
    return new Promise((resolve,reject)=>{
      const abort=()=>{try{peer.port.postMessage({type:'abort',id});}catch{}finish(id,signalError());};
      const watch=watchRead(path,method,version,req.signal);
      requests.set(id,{resolve,reject,abort,peer,method,path,started,version,signal:req.signal,watch});peer.pending++;
      req.signal.addEventListener('abort',abort,{once:true});
      try{peer.port.postMessage({type:'fetch',id,path,method,headers:headers(req.headers),body},body?[body]:[]);}
      catch(e){finish(id,e);}
    });
  }
  function worker(parent,nonce,device) {
    if(location.pathname!=='/mobile-channel' || !window.opener)return;
    const pair=new MessageChannel(),port=pair.port1,active=new Map();
    port.onmessage=async ({data:m})=>{
      if(!m || !Number.isSafeInteger(m.id))return;
      const id=m.id,call=active.get(id);
      try{
        if(m.type==='abort'){call?.abort.abort();active.delete(id);return;}
        if(m.type==='pull'){
          if(!call?.reader || call.pulling)return;
          call.pulling=true;const {done,value}=await call.reader.read();call.pulling=false;
          if(done){port.postMessage({type:'end',id});active.delete(id);}
          else {const buf=value.buffer.slice(value.byteOffset,value.byteOffset+value.byteLength);port.postMessage({type:'data',id,bytes:buf},[buf]);}
          return;
        }
        if(m.type!=='fetch'||call||!['GET','HEAD','POST'].includes(m.method))return;
        const abort=new AbortController();active.set(id,{abort});
        const res=await direct(apiPath(m.path),{method:m.method,headers:headers(m.headers),body:m.body??undefined,credentials:'same-origin',redirect:'error',cache:'no-store',signal:abort.signal});
        const row=active.get(id);if(!row)return;
        row.reader=res.body?.getReader();port.postMessage({type:'head',id,status:res.status,headers:[...res.headers],body:!!row.reader});
        if(!row.reader)active.delete(id);
      }catch{active.delete(id);port.postMessage({type:'error',id});}
    };
    direct('/api/auth',{credentials:'same-origin',cache:'no-store',redirect:'error'}).then(r=>r.json()).then(a=>{
      if(a.authenticated && a.trustedDevice && a.mobileRoutes?.deviceId===device){
        window.opener.postMessage({kind:'bridge-route-ready',nonce,csrf:a.csrf},parent,[pair.port2]);
      }
    }).catch(()=>{});
  }
  window.BridgeChannelLink={
    worker,sample,
    activity(){
      if(!document.hidden&&!window.BridgeCloudWorkbench&&window.BridgeChatForeground!==false)lastEvent=performance.now();
    },
    get address(){return target;},
    get alternate(){return !!current;},
    get down(){return down;},
    get switching(){return !!recovery&&foreground()&&performance.now()<recovery.until;},
    start(){
      // ArkWeb injects this script before the cloud host establishes its authenticated fetch.
      if(window.BridgeCloudWorkbench||window.fetch===routed)return;
      window.fetch=routed;
      const resume=()=>{if(pendingNetwork&&foreground())this.check('network');};
      window.addEventListener('bridge-chat-foreground',resume);
      document.addEventListener('visibilitychange',resume);
      document.addEventListener('bridge-authenticated',()=>this.check('bound'));
      if(typeof csrf==='string'&&csrf&&document.getElementById?.('app')?.hidden===false)this.check('bound');
      document.addEventListener('error', event=>{
        const img=event.target;
        if(!current||!(img instanceof HTMLImageElement)||!api(img.src))return;
        event.stopImmediatePropagation();
        const original=img.src;
        routed(original).then(async response=>{
          if(!response.ok)throw Error();const blob=await response.blob();
          const reader=new FileReader();
          reader.onload=()=>{if(img.src===original)img.src=reader.result;};reader.readAsDataURL(blob);
        }).catch(()=>{if(img.src===original)img.onerror?.(event);});
      },true);
    },
    check(reason){
      if(window.BridgeCloudWorkbench)return;
      if(reason==='manual'){preview?.cancel();stopRecovery();manualUntil=performance.now()+12000;return;}
      const renew=reason==='network'||reason==='foreground';
      if(!foreground()){if(renew||reason==='bound')pendingNetwork=true;return;}
      if(renew){
        pendingNetwork=false;preview?.cancel();stopRecovery();
        ++routeVersion;probedAt=-Infinity;samples.clear();nextAdaptive=0;lastProof=lastTraffic=lastEvent=-Infinity;
        nextLanCheck=0;confirmAt=0;backoff=3000;lastRace=0;failures=0;
        autoRoute('network');
      }
      if(preview){if(reason==='bound'&&recovery)recovery.catalog=true;return;}
      if(reason==='bound'){
        // First verified public entry may win the cold-start race. Restore
        // LAN in place as soon as the authenticated document is ready.
        if(!entered){nextLanCheck=0;preferLan(undefined,true);}
        else if(!down&&!lan(activeAddress||target))autoRoute('prefer',menuState(),'catalog');
        return;
      }
      if(verifying)return;
      if(reason==='tick' && !failures && performance.now()-Math.max(lastTraffic,lastEvent)<30000 && performance.now()-lastProof<90000){preferLan();return;}
      if(performance.now()<confirmAt)return;
      const id=++cycle;verifying=id;proofTrafficVersion=trafficVersion;proofRoute=routeVersion;
      const eventAt=lastEvent;
      clearTimeout(earlyProof);
      earlyProof=setTimeout(()=>{
        if(id===verifying&&trafficVersion===proofTrafficVersion&&lastEvent===eventAt)tryAlternate(proofRoute);
      },stallDelay);
      clearTimeout(timer);timer=setTimeout(()=>this.result(id,false),12000);
      if(native('verify:'+id)!=='started'){clearTimeout(timer);clearTimeout(earlyProof);verifying=0;}
    },
    result(id,ok,ms){
      if(!verifying||id!==verifying)return;
      clearTimeout(timer);clearTimeout(earlyProof);verifying=0;
      if(proofRoute!==routeVersion){this.check();return;}
      if(!ok && trafficVersion>proofTrafficVersion)return;
      // The WebView's location can be a loopback proxy. Reuse the current
      // menu identity until the native host confirms another route.
      const measured=Number.isFinite(ms)||!ok;
      const menu=measured&&!activeAddress?menuState():undefined;
      const quality=measured&&activeAddress&&measure(activeAddress,ok?ms:-1);
      if(ok){
        failures=0;backoff=3000;lastRace=0;lastProof=performance.now();if(down)state(false);
        if(quality?.slow&&lan(activeAddress)&&lastProof>=nextAdaptive&&lastProof-lastSwitch>=30000&&!preview){
          const latest=menu||menuState();
          if(latest?.localNetwork&&latest.mode==='auto'&&lan(latest.current)){
            nextAdaptive=lastProof+90000;
            autoRoute('adaptive',latest);
          }
        }
        preferLan(menu);return;
      }
      if(++failures===1){
        confirmAt=performance.now()+1150;timer=setTimeout(()=>this.check(),1200);return;
      }
      const first=!down;if(first)state(true);
      const now=performance.now();if(first || now-lastRace>=backoff){
        lastRace=now;autoRoute(first?'outage':'retry');backoff=Math.min(60000,backoff*2);
      }
      timer=setTimeout(()=>this.check(),backoff);
    },
    prepare(next,nonce,device){
      if(window.BridgeCloudWorkbench)return;
      if(preview){preview.cancel();preview=null;}
      if(recovery?.pending.has(next)){
        clearTimeout(retryLan);recovery.until=performance.now()+10000;
      }else stopRecovery();
      const peer={pending:0,next,nonce};preview=peer;peers.add(peer);
      const matches=a=>typeof csrf!=='undefined'&&csrf&&a.csrf===csrf;
      let deadline;const detach=()=>{clearTimeout(deadline);window.removeEventListener('message',ready);};
      const reject=()=>{if(preview!==peer)return;detach();preview=null;reap(peer);native('failed:'+nonce);if(recovery)finishAttempt(recovery);};
      const commit=()=>{
        if(preview!==peer)return;
        if(native('ready:'+nonce)!=='accepted'){reject();return;}
        if(window.BridgeDirect)window.BridgeDirect.select(nonce);
        stopRecovery();entered=true;
        detach();const prev=current;current=peer.port?peer:null;preview=null;activeAddress=target=next;
        ++routeVersion;clearTimeout(earlyProof);probedAt=-Infinity;lastSwitch=performance.now();lastEvent=-Infinity;lastReport=-Infinity;
        ++cycle;verifying=0;clearTimeout(timer);failures=0;backoff=3000;lastRace=0;lastTraffic=-Infinity;lastProof=performance.now();nextLanCheck=0;
        for(const a of reads)a.abort();
        for(const c of [...requests.values()])if(c.peer===prev && c.method!=='POST')c.abort();
        reap(prev);if(!current)reap(peer);state(false);
        window.dispatchEvent(new Event('bridge-channel-changed'));
      };
      function ready(e){
        if(e.source!==peer.popup||e.origin!==next||e.data?.kind!=='bridge-route-ready'||e.data.nonce!==nonce||!e.ports[0])return;
        if(!matches(e.data)){reject();return;}
        peer.port=e.ports[0];peer.port.onmessage=receive;commit();
      }
      peer.cancel=()=>{detach();if(preview===peer)preview=null;reap(peer);};
      deadline=setTimeout(reject,10000);
      if(window.BridgeDirect){
        window.BridgeDirect.send('/api/auth',{cache:'no-store',redirect:'error'},nonce).then(r=>r.json()).then(a=>{
          if(a.authenticated&&a.trustedDevice&&a.mobileRoutes?.deviceId===device&&matches(a))commit();else reject();
        }).catch(reject);return;
      }
      if(next===location.origin){
        direct('/api/auth',{credentials:'same-origin',cache:'no-store',redirect:'error'}).then(r=>r.json()).then(a=>{
          if(a.authenticated&&a.mobileRoutes?.deviceId===device&&matches(a))commit();else reject();
        }).catch(reject);return;
      }
      window.addEventListener('message',ready);
      peer.popup=window.open(next+'/mobile-channel#'+nonce,'_blank');
      if(!peer.popup)reject();
    }
  };
})();
