'use strict';

// Page-local only. Accept fixed labels and numbers, never URLs, identifiers,
// content, user agent strings, headers, exception text or native event payloads.
window.BridgeReadDiagnostics=(()=>{
  const labels=new Set([
    'start','pagehide','pageshow','visibilitychange','beforeunload','bridge-page-read-state',
    'bridge-chat-foreground','bridge-channel-changed','online','offline','native','archive',
    'open','prepare','ready','assets-failed','retry','resume','read','busy','inactive','unauthorized',
    'cancelled','timeout','failed','decode-failed','http-error','fetch','headers','decoded',
    'skipped','discarded','no-page','scan','preview','pending','empty','render','offline-read',
    'state-check','state-confirmed','state-unavailable','history-timeout','cache-hit','auth-lost','fallback',
    'runtime-started','runtime-ready','runtime-confirmed','runtime-timeout',
    'release-check','release-failed',
  ]);
  const modes=new Set(['recent','body','older','range','process','timeline','detail','changes','route']);
  const sources=new Set(['manual','live']);
  const providers=new Set(['codex','claude','deepseek','antigravity','zcode']);
  const flag=value=>value===true?'1':value===false?'0':'?';
  let sequence=0;
  const events=[];
  function snapshot(){
    const phase=window.BridgePageLifecycle?.phase;
    const network=window.BridgeHotOffline?.nativeNetwork?.()??window.BridgeChatSyncCache?.nativeState?.networkAvailable;
    return [
      ['active','leaving','hidden'].includes(phase)?phase:'?',
      'hidden='+flag(document.hidden),'fg='+flag(window.BridgeChatForeground),
      'web='+flag(navigator.onLine),'native='+flag(network),
      'offline='+flag(!!window.OfflineChatReader?.enabled),'readable='+flag(window.BridgeChatSync?.foreground?.()),
    ].join(' ');
  }
  function record(label,{mode,source,provider,id,status,since}={}){
    if(!labels.has(label))return;
    const now=Date.now(),parts=[new Date(now).toISOString().slice(11,23),label];
    if(providers.has(provider))parts.push(provider);
    if(modes.has(mode))parts.push(mode);
    if(sources.has(source))parts.push(source);
    if(Number.isSafeInteger(id)&&id>0&&id<=sequence)parts.push('#'+id);
    if(Number.isInteger(status)&&status>=100&&status<=599)parts.push('HTTP '+status);
    if(Number.isFinite(since))parts.push(Math.min(999999,Math.max(0,Math.round(now-since)))+'ms');
    parts.push(snapshot());
    events.push(parts.join(' '));
    if(events.length>64)events.shift();
  }
  function request({mode,source}){
    const info={mode,source,id:++sequence,since:Date.now()};
    return (label,status)=>record(label,{...info,status});
  }
  for(const name of ['beforeunload','pagehide','pageshow','bridge-page-read-state','bridge-chat-foreground',
    'bridge-channel-changed','online','offline'])window.addEventListener(name,()=>record(name));
  document.addEventListener('visibilitychange',()=>record('visibilitychange'));
  document.addEventListener('bridge-hot-offline',()=>record('archive'));
  document.addEventListener('bridge-auth-lost',()=>record('auth-lost'));
  let lastNative;
  window.addEventListener('codexbridge-native-offline-state',event=>{
    const value=event.detail?.networkAvailable;
    if(typeof value==='boolean'&&lastNative!==value){
      lastNative=value;
      queueMicrotask(()=>record('native'));
    }
  });
  record('start');
  return {record,request,clear(){events.length=0;},
    summary:()=>['Read v1 · UTC · 1=yes 0=no ?=unknown',snapshot(),...events].join('\n')};
})();
