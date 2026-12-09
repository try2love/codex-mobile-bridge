'use strict';
/* Loaded by the live desktop only when serving through the account-Web tunnel. */
(()=>{
  const script=document.currentScript,base=script?.dataset.base||'',account=script?.dataset.account||'';
  if(!/^\/d\/[0-9a-f-]{36}$/.test(base)||!/^[0-9a-f-]{36}$/.test(account))throw Error('Invalid cloud Web scope');
  window.BridgeCloudWeb=true;window.BridgeSharedRelay=true;window.BridgeRelayBase=base;
  window.BridgeRelayURL=path=>typeof path==='string'&&/^\/api(?:\/|\?|$)/.test(path)?base+path:path;
  window.BridgeRelayPath=path=>typeof path==='string'&&path.startsWith(base+'/')?path.slice(base.length):'';
  // The cloud allows eight streams per Web session. Keep display reads below
  // that limit, including their bodies, so updates and writes can still pass.
  let reading=0;
  const waiting=[];
  const aborted=signal=>signal?.reason||new DOMException('Aborted','AbortError');
  function admit(signal){
    return new Promise((resolve,reject)=>{
      const entry={start(){
        signal?.removeEventListener('abort',cancel);reading++;
        let released=false;
        resolve(()=>{if(released)return;released=true;reading--;drain();});
      }};
      const cancel=()=>{const index=waiting.indexOf(entry);if(index>=0)waiting.splice(index,1);reject(aborted(signal));};
      if(signal?.aborted){cancel();return;}
      signal?.addEventListener('abort',cancel,{once:true});waiting.push(entry);drain();
    });
  }
  function drain(){while(reading<4&&waiting.length)waiting.shift().start();}
  window.BridgeCloudRead=async(read,signal)=>{
    const release=await admit(signal);try{return await read();}finally{release();}
  };
  const nativeFetch=window.fetch.bind(window);
  window.fetch=async(input,options)=>{
    const url=new URL(input instanceof Request?input.url:input,location.href);
    const method=options?.method||(input instanceof Request?input.method:'GET');
    const signal=options?.signal||(input instanceof Request?input.signal:null);
    const read=method.toUpperCase()==='GET'&&url.origin===location.origin&&url.pathname.startsWith(base+'/api/');
    for(let attempt=0;;attempt++){
      const response=await nativeFetch(input,options);
      if(!read||response.status!==429||attempt===3)return response;
      let data;try{data=await response.clone().json();}catch{return response;}
      if(data.code!=='web_capacity')return response;
      // The cloud rejected this read before dispatch. Never replay writes or ambiguous failures.
      await new Promise((resolve,reject)=>{
        let timer;
        const stop=()=>{clearTimeout(timer);signal?.removeEventListener('abort',stop);reject(signal?.reason||new DOMException('Aborted','AbortError'));};
        if(signal?.aborted){stop();return;}
        signal?.addEventListener('abort',stop,{once:true});
        timer=setTimeout(()=>{signal?.removeEventListener('abort',stop);resolve();},150*2**attempt);
      });
    }
  };
  const prefix='bridge-cloud-web:'+account+':'+base+':';
  const proto=Storage.prototype,get=proto.getItem,set=proto.setItem,remove=proto.removeItem;
  const key=proto.key,length=Object.getOwnPropertyDescriptor(proto,'length').get;
  const keys=storage=>Array.from({length:length.call(storage)},(_,i)=>key.call(storage,i)).filter(value=>value?.startsWith(prefix));
  proto.key=function(index){return keys(this)[index]?.slice(prefix.length)??null;};
  Object.defineProperty(proto,'length',{configurable:true,get(){return keys(this).length;}});
  proto.clear=function(){for(const value of keys(this))remove.call(this,value);};
  proto.getItem=function(key){return get.call(this,prefix+key);};
  proto.setItem=function(key,value){return set.call(this,prefix+key,value);};
  proto.removeItem=function(key){return remove.call(this,prefix+key);};
  // Keep existing preference listeners working between tabs of this computer,
  // without delivering another account/computer's storage events to them.
  window.addEventListener('storage',event=>{
    if(typeof event.key==='string'&&event.key.startsWith(prefix))Object.defineProperty(event,'key',{value:event.key.slice(prefix.length)});
    else event.stopImmediatePropagation();
  },true);
  document.addEventListener('DOMContentLoaded',()=>{
    for(const id of ['settings-accounts','harness-open']){
      const node=document.getElementById(id);if(node)node.hidden=true;
    }
    document.getElementById('notification-requests')?.closest('fieldset')?.setAttribute('hidden','');
  });
})();
