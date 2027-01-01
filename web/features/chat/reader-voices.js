'use strict';

// Selection belongs to the local device and the verified login, independent
// of which transport reaches that computer. Audio never enters display sync.
window.BridgeReaderVoices = (() => {
  const routes = new WeakMap();
  const temporary = new WeakMap();
  const owner = () => window.BridgeChatSyncCache?.owner;
  const key = scope => scope?.gatewayId && scope.identity ?
    'bridge-reading:voices:' + JSON.stringify([scope.gatewayId,scope.identity]) : '';
  const cold = () => !!window.BridgeOfflineReading;
  const native = () => !!window.BridgeVoiceDevice?.voiceFiles;
  const browser = () => !window.BridgeDeviceReading && window.speechSynthesis &&
    !!window.SpeechSynthesisUtterance;
  const available = () => native() || cold() || !!browser();
  function library(system = false) {
    if (cold()) return window.BridgeOfflineReading.library(system);
    if (!native()) {
      const voices = window.speechSynthesis.getVoices().filter(v=>v.localService === true)
        .map(v=>({id:v.voiceURI,name:v.name,lang:v.lang}));
      return Promise.resolve({state:'available',bases:[],users:[],speakers:[],system:voices});
    }
    return new Promise((resolve,reject) => {
      const job = window.BridgeVoiceDevice?.start('library',{system},(kind,raw) => {
        try { resolve(JSON.parse(raw)); } catch { reject(Error('library')); }
      });
      if (!job) reject(Error('library'));
    });
  }
  function route(container, target) {
    const root = container?.closest?.('.timeline') || container;
    if (!root || !target?.id || !target.provider) return;
    const id = JSON.stringify([target.provider,target.host || 'local',target.id]);
    if (id !== routes.get(root)?.chat) temporary.delete(root);
    routes.set(root,{chat:id,agent:JSON.stringify([target.provider])});
  }
  function preferences(scope = owner()) {
    if (cold()) return window.BridgeOfflineReading.preferences?.choices || {};
    try {
      const raw = JSON.parse(localStorage.getItem(key(scope)));
      if (raw && typeof raw === 'object' && !Array.isArray(raw)) return raw;
    } catch {}
    return {};
  }
  function snapshot(scope) {
    if (!scope || !available() || cold()) return;
    const choices = preferences(scope);
    const rate = window.BridgeReadAloud?.speed;
    if (Object.keys(choices).length || rate !== 1) return {choices,rate};
  }
  function resolve(root) {
    const {chat,agent} = routes.get(root) || {};
    const choices = preferences();
    return temporary.get(root) ?? choices[chat] ?? choices[agent] ?? choices.default ?? '';
  }
  function store(root, level, value) {
    const target = routes.get(root)?.[level] || 'default';
    const storage = key(owner());
    if (level === 'once') temporary.set(root,value);
    else {
      if (!storage || cold()) return false;
      const choices = preferences();
      delete choices[target];
      if (value !== null) choices[target] = value;
      try {
        const data = JSON.stringify(choices);
        if (new TextEncoder().encode(data).length > 2450) return false;
        localStorage.setItem(storage,data);
        window.BridgeLocalChatSettings?.save(storage);
        temporary.delete(root);
      } catch { return false; }
    }
    return true;
  }
  function installed(data,voice) {
    if (!voice) return true;
    if (voice.startsWith('system:')) return data.system?.some(v=>'system:'+v.id === voice);
    const [type,id,user] = voice.split(':');
    if (type !== 'pack') return false;
    const base = id === 'user' ? data.users.find(item => item.id === user)?.base : id;
    return data.bases.some(pack => pack.id === base && pack.ready) &&
      (id !== 'kokoro' || !!data.speakers[Number(user)]);
  }
  function selected(root, data) {
    if (!available()) return;
    const voice = resolve(root);
    if (!voice) return;
    if (voice.startsWith('system:')) return {voice};
    const choose = library => ({
      voice:installed(library,voice) ? voice : '',
      english:library.speakers?.length ? 'pack:kokoro:0' : '',
      missing:!installed(library,voice)
    });
    return data ? choose(data) : library().then(choose).catch(()=>({missing:true}));
  }
  function restore() {
    if (!available() || cold()) return;
    const name = key(owner());
    if (name) window.BridgeLocalChatSettings?.restore(name);
  }
  function bind() {
    const button = document.getElementById('reader-voices');
    if (button) {
      button.hidden = !available() || cold();
      button.onclick = () => open();
    }
    restore();
  }
  for (const event of ['bridge-voice-ready','bridge-mobile-storage','bridge-display-identity','bridge-authenticated'])
    document.addEventListener(event,bind);
  document.addEventListener('bridge-local-chat-setting',event=>{
    if (event.detail === key(owner()) || event.detail === 'bridge-reading:rate')
      document.dispatchEvent(new Event('bridge-reader-saved'));
  });
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded',bind,{once:true});
  else bind();
  function open(root,apply) {
    if (!available() || isOpen()) return;
    if (!root) window.BridgeReadAloud.reset();
    openReaderLibrary({root,apply,library,route:routes.get(root),current:resolve(root),
      choices:preferences(),owner:owner(),online:!cold() && !window.OfflineChatReader?.enabled,
      save:store,selected,installed});
  }
  const isOpen = () => !!document.querySelector?.('dialog.reader-library[open]');
  return {route,selected,snapshot,open,available,isOpen,resolve,endPlayback:root=>temporary.delete(root)};
})();
