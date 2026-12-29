'use strict';

// Native display storage is bound to the verified computer. Keep private prompts off display sync.
window.BridgeLocalChatSettings = (() => {
  const pending = new Map();
  const finished = new Set(), unavailable = new Set();
  // A previous shell may not implement these keys. Retry only after a binding change.
  for (const name of ['bridge-mobile-storage', 'bridge-authenticated', 'bridge-display-identity']) {
    document.addEventListener(name, () => unavailable.clear());
  }
  function native() { return window.BridgeMobileStorage; }
  function restore(key) {
    const store = native();
    if (!key || !store || finished.has(key) || unavailable.has(key)) return;
    if (pending.has(key)) return pending.get(key);
    const task = (async () => {
      const prior = localStorage.getItem(key);
      const saved = await store.request('read', key);
      if (store !== native() || finished.has(key) || prior !== localStorage.getItem(key)) return;
      if (saved === undefined) { unavailable.add(key); return; }
      finished.add(key);
      if (saved?.version !== 1 || (saved.value !== null && typeof saved.value !== 'string')) return;
      if (saved.value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, saved.value);
      document.dispatchEvent(new CustomEvent('bridge-local-chat-setting', {detail:key}));
    })().catch(() => unavailable.add(key)).finally(() => pending.delete(key));
    pending.set(key, task);
    return task;
  }
  function save(...keys) {
    for (const key of keys) {
      if (!key || !native()) continue;
      finished.add(key);
      try {
        const value = localStorage.getItem(key);
        void native().request('write', key, {version:1, value}).catch(() => {});
      } catch {}
    }
  }
  return {restore, save};
})();
