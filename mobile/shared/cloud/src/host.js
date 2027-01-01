// This document has a fresh, app-owned loopback origin. Never forward the
// per-view capability to another origin, to a redirect or to an asset URL.
(()=>{
  'use strict';
  const local=/^\/d\/([a-f0-9]{32})\/$/.exec(location.pathname);
  if(!local)window.BridgeCloudWorkbench=true;
  const prefix='#cmb-cloud=';
  let grant='';
  if(local){
    grant=local[1];
    const base='/d/'+grant;
    window.BridgeRelayBase=base;
    window.BridgeRelayURL=path=>typeof path==='string'&&/^\/api(?:\/|\?|$)/.test(path)?base+path:path;
    window.BridgeRelayPath=path=>typeof path==='string'&&path.startsWith(base+'/')?path.slice(base.length):path;
  }
  else if(location.hash.startsWith(prefix)){
    const entry=/^([a-f0-9]{32})(?:&chat=([^&]+))?$/.exec(location.hash.slice(prefix.length));
    let chat='',valid=!!entry;
    if(entry?.[2]){
      try{chat=decodeURIComponent(entry[2]);}catch{valid=false;}
      valid=valid&&/^[A-Za-z0-9%._*-]{1,4608}~[A-Za-z0-9%._*-]{1,2304}$/.test(chat);
    }
    history.replaceState(null,'',location.pathname+location.search+(valid&&chat?'#'+chat:''));
    if(valid){grant=entry[1];sessionStorage.setItem('cmb-cloud-view',grant);}
    else sessionStorage.removeItem('cmb-cloud-view');
  }else grant=sessionStorage.getItem('cmb-cloud-view')||'';
  // The loopback port changes on every entry. Persist drafts and read markers in
  // the app sandbox, scoped by the verified cloud account and desktop identity.
  // A synchronous local acknowledgement preserves the existing save/begin-send contract.
  function storageCall(value){
    const xhr=new XMLHttpRequest();
    xhr.open(value===undefined?'GET':'POST','/cmb-cloud-state',false);
    xhr.setRequestHeader('X-CMB-Cloud-View',grant);
    xhr.send(value===undefined?null:JSON.stringify(value));
    if(xhr.status!==200)throw new Error('Cloud draft storage unavailable');
    return JSON.parse(xhr.responseText);
  }
  let saved;
  const snapshot=()=>saved??(saved=storageCall());
  window.BridgeLocalStateStorage={
    get length(){return Object.keys(snapshot()).length;},
    key:index=>Object.keys(snapshot())[index]??null,
    getItem:key=>snapshot()[key]??null,
    setItem(key,value){if(snapshot()[key]===value)return;storageCall({key,value});saved[key]=value;},
    removeItem(key){if(!(key in snapshot()))return;storageCall({key,value:null});delete saved[key];}
  };
  const images=new WeakMap(), activeImages=new Set();
  let imageWatch,nearby;
  function releaseImage(image){
    const state=images.get(image);if(!state)return;
    images.delete(image);activeImages.delete(image);nearby?.unobserve(image);
    if(--state.resource.users===0)state.resource.abort.abort();
    if(state.url)URL.revokeObjectURL(state.url);
  }
  function watchImages(){
    if(imageWatch)return;
    imageWatch=new MutationObserver(()=>{for(const image of activeImages)if(!image.isConnected)releaseImage(image);});
    imageWatch.observe(document,{childList:true,subtree:true});
    window.addEventListener('pagehide',()=>{for(const image of activeImages)releaseImage(image);});
  }
  // Image elements cannot attach the view header. Keep the capability out of
  // image URLs and load only this loopback's API images through the same fetch.
  const gateway=url=>url.origin===location.origin&&(local?window.BridgeRelayPath(url.pathname):url.pathname).startsWith('/api/');
  window.BridgeCloudImageSource=(image,source,original)=>{
    releaseImage(image);
    let url;try{url=new URL(source,location.href);}catch{image.src=source;return;}
    if(!gateway(url)){image.src=source;return;}
    watchImages();
    // A viewer may borrow this exact authenticated request while its source is
    // still mounted. Each element owns its own URL and can close independently.
    const other=images.get(original);
    const resource=other?.resource.href===url.href&&original.isConnected&&
      original.getAttribute('src')===(other.url??other.before)
      ? other.resource : {href:url.href,abort:new AbortController(),users:0};
    resource.users++;
    const state={resource,before:image.getAttribute('src'),url:null};
    images.set(image,state);activeImages.add(image);
    const current=()=>images.get(image)===state&&!resource.abort.signal.aborted;
    state.load=()=>{
      state.load=null;
      resource.request??=Promise.resolve().then(async()=>{
        const options={signal:resource.abort.signal,redirect:'error',credentials:'omit'};
        let response;
        try{response=await window.fetch(url.href,options);}
        catch(error){if(error.name!=='AbortError'||options.signal.aborted)throw error;}
        if(!options.signal.aborted&&(!response||[502,503,504].includes(response.status))){
          await response?.body?.cancel();
          response=await window.fetch(url.href,options);
        }
        if(!response?.ok)throw new Error('Cloud image unavailable');
        return response.blob();
      });
      resource.request.then(blob=>{
        if(!current())return;
        if(!image.isConnected||image.getAttribute('src')!==state.before){releaseImage(image);return;}
        state.url=URL.createObjectURL(blob);image.src=state.url;
      }).catch(()=>{
        if(!current())return;
        const connected=image.isConnected&&image.getAttribute('src')===state.before;releaseImage(image);
        if(connected)image.dispatchEvent(new Event('error'));
      });
    };
    if(!other&&image.loading==='lazy'&&typeof IntersectionObserver==='function'){
      nearby??=new IntersectionObserver(entries=>{
        for(const {target,isIntersecting} of entries)if(isIntersecting){
          nearby.unobserve(target);images.get(target)?.load?.();
        }
      },{rootMargin:'800px 0px'});
      nearby.observe(image);
    }else state.load();
  };
  window.BridgeCloudImageSource.release=releaseImage;
  const request=window.fetch.bind(window);
  let selected='';
  // No path, origin or cookies cross the voice bridge. Only the original
  // app-owned workbench can resolve this short-lived view grant.
  window.BridgeVoiceRoute=()=>grant?{grant,channel:selected}:null;
  const send=(input,options,channel=selected)=>{
    const outgoing=new Request(input,options), url=new URL(outgoing.url);
    if(!gateway(url))return request(outgoing);
    const headers=new Headers(outgoing.headers);headers.set('X-CMB-Cloud-View',grant);
    if(local&&channel)headers.set('X-CMB-Channel',channel);
    return request(new Request(outgoing,{headers,redirect:'error',credentials:'omit'}));
  };
  if(local){
    let finish;
    window.BridgeDirect={
      send,select:nonce=>{selected=nonce;},bound:false,
      beforeBind(){
        saved=undefined; // Reload this authenticated gateway's persisted drafts.
        this.bound=false;
        return new Promise(resolve=>{
          // Native code stores the verified cookie before offline sync asks
          // for its own proof. Old hosts may only listen after page load.
          const done=()=>{clearTimeout(timer);if(finish===done)finish=null;resolve();};
          const timer=setTimeout(done,1500);
          finish=done;document.dispatchEvent(new Event('bridge-direct-binding'));
        });
      },
      saved(){this.bound=true;finish?.();}
    };
  }
  window.fetch=send;
})();
