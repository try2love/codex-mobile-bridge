'use strict';
const fs=require('node:fs');

const snapshotFiles=new Set(['config.json','desktop.json','gateway-control.json','network-status.json','network-adaptation.json',
  'cloudflare-status.json','首次登录.txt','外网地址.txt','notifications.json','notification-watches.json','notification-status.json',
  'security-notifications.json','address-notifications.json','desktop-update-result.json',
  'cloud-account.json','cloud-profiles.json','cloud-entitlement.json','cloud-status.json','cloud-status-event.json',
  'cloud-access.json','cloud-bindings.json','cloud-web-access.json']);
const directoryFiles=new Set(['cloud-directory-event.json','cloud-device-proofs.json','cloud-account.json','cloud-profiles.json']);
const clientFiles=new Set(['settings.json','settings.user.json','gateway-control.json']);
const completionFiles=new Map([['client-status-event.json','clients'],['account-status-event.json','accounts']]);

function createDesktopEvents(deliver,{watch=fs.watch,delay=75,alive=pid=>{
  try{process.kill(pid,0);return true;}catch(error){return error.code!=='ESRCH';}
}}={}){
  let watcher,batch,completionBatch,retry,processTimer,snapshotRetry,snapshotDelay=1000,generation=0,watchedPid;
  const pending=new Set(),completed=new Set();
  function publish(...topics){
    for(const topic of topics)pending.add(topic);
    if(!pending.size||batch)return;
    batch=setTimeout(()=>{
      batch=null;const topics=[...pending];pending.clear();
      if(topics.length)deliver(topics);
    },delay);
    batch.unref?.();
  }
  function publishCompletion(topic){
    // A finished read can wake its waiting view without delaying for other files.
    completed.add(topic);
    completionBatch??=setTimeout(()=>{
      completionBatch=null;
      const topics=[...completed];completed.clear();
      for(const item of topics)pending.delete(item);
      deliver(topics);
    },10);
    completionBatch.unref?.();
  }
  function monitor(pid){
    if(watchedPid===pid)return;
    clearTimeout(processTimer);watchedPid=pid;
    if(!Number.isInteger(pid)||pid<=0)return;
    const check=()=>{
      if(watchedPid!==pid)return;
      // An abrupt gateway exit may leave the control file behind.
      if(!alive(pid)){watchedPid=null;publish('snapshot','clients');return;}
      processTimer=setTimeout(check,10000);processTimer.unref?.();
    };
    processTimer=setTimeout(check,10000);processTimer.unref?.();
  }
  function snapshotReady(){
    clearTimeout(snapshotRetry);snapshotRetry=null;snapshotDelay=1000;
  }
  function retrySnapshot(){
    if(snapshotRetry)return;
    snapshotRetry=setTimeout(()=>{snapshotRetry=null;publish('snapshot');},snapshotDelay);
    snapshotRetry.unref?.();snapshotDelay=Math.min(snapshotDelay*2,30000);
  }
  function close(){
    generation++;watcher?.close();watcher=null;monitor(undefined);
    clearTimeout(batch);batch=null;clearTimeout(completionBatch);completionBatch=null;completed.clear();
    clearTimeout(retry);retry=null;pending.clear();snapshotReady();
  }
  function follow(directory){
    close();const current=generation;
    function open(attempt=0){
      let handle;
      const failed=()=>{
        if(current!==generation||(handle&&watcher!==handle))return;
        watcher=null;handle?.close();
        if(!retry&&attempt<5){
          retry=setTimeout(()=>{retry=null;open(attempt+1);},250*2**attempt);
          retry.unref?.();
        }
      };
      try{
        handle=watcher=watch(directory,{persistent:false},(_event,file)=>{
          if(current!==generation||watcher!==handle)return;
          if(completionFiles.has(file))return publishCompletion(completionFiles.get(file));
          if(!file||snapshotFiles.has(file)||/^ssh-status(?:-[a-z0-9-]+)?\.json$/i.test(file))publish('snapshot');
          if(!file||clientFiles.has(file))publish('clients');
          if(!file||directoryFiles.has(file))publish('directory');
          if(!file||file==='cloud-device-proofs.json')publish('pairing');
        });
        handle.once('error',failed);handle.once('close',failed);
      }catch{failed();}
      publish('snapshot','clients');
    }
    open();
  }
  return {publish,follow,monitor,snapshotReady,retrySnapshot,close};
}

module.exports={createDesktopEvents};
