// This document has a fresh, app-owned loopback origin. Never forward the
// per-view capability to another origin, to a redirect or to an asset URL.
(()=>{
  'use strict';
  window.BridgeCloudWorkbench=true;
  const prefix='#cmb-cloud=';
  let grant='';
  if(location.hash.startsWith(prefix)){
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
  let imageWatch;
  function releaseImage(image){
    const state=images.get(image);if(!state)return;
    images.delete(image);activeImages.delete(image);state.abort.abort();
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
  window.BridgeCloudImageSource=(image,source)=>{
    releaseImage(image);
    let url;try{url=new URL(source,location.href);}catch{image.src=source;return;}
    if(url.origin!==location.origin||!url.pathname.startsWith('/api/')){image.src=source;return;}
    watchImages();
    const state={abort:new AbortController(),before:image.getAttribute('src'),url:null};
    images.set(image,state);activeImages.add(image);
    const current=()=>images.get(image)===state&&!state.abort.signal.aborted;
    Promise.resolve().then(()=>window.fetch(url.href,{signal:state.abort.signal,redirect:'error',credentials:'omit'}))
      .then(response=>{if(!response.ok)throw new Error('Cloud image unavailable');return response.blob();})
      .then(blob=>{
        if(!current())return;
        if(!image.isConnected||image.getAttribute('src')!==state.before){releaseImage(image);return;}
        state.url=URL.createObjectURL(blob);image.src=state.url;
      }).catch(()=>{
        if(!current())return;
        const connected=image.isConnected&&image.getAttribute('src')===state.before;releaseImage(image);
        if(connected)image.dispatchEvent(new Event('error'));
      });
  };
  window.BridgeCloudImageSource.release=releaseImage;
  const request=window.fetch.bind(window);
  window.fetch=(input,options)=>{
    const outgoing=new Request(input,options), url=new URL(outgoing.url);
    if(url.origin!==location.origin||!url.pathname.startsWith('/api/'))return request(outgoing);
    const headers=new Headers(outgoing.headers);headers.set('X-CMB-Cloud-View',grant);
    return request(new Request(outgoing,{headers,redirect:'error',credentials:'omit'}));
  };
})();
