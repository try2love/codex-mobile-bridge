(() => {
  if (window !== window.top || window.BridgeNativeSession) return;
  window.BridgeNativeSession = true;
  // Diagnostics use the same checked native download entry as cloud attachments.
  document.addEventListener('click', event => {
    if (!window.BridgeCloudWorkbench || !window.BridgeMobileCapabilities?.fileDownload
        || !event.isTrusted || event.defaultPrevented || event.button !== 0
        || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const anchor = event.target.closest?.('a#session-diagnostics-export[href]');
    if (!anchor) return;
    event.preventDefault();
    window.prompt('codexbridge-download:__BRIDGE_CLIPBOARD_TOKEN__', anchor.href);
  });
  const persist = () => window.prompt('codexbridge-session:__BRIDGE_CLIPBOARD_TOKEN__', '');
  document.addEventListener('bridge-direct-binding', persist);
  document.addEventListener('bridge-authenticated', () => { if(!window.BridgeDirect?.bound)persist(); });
  document.addEventListener('bridge-logged-out', () => window.prompt('codexbridge-logout:__BRIDGE_CLIPBOARD_TOKEN__', ''));
  document.addEventListener('bridge-auth-lost', () => window.prompt('codexbridge-auth-lost:__BRIDGE_CLIPBOARD_TOKEN__', ''));
  document.addEventListener('bridge-chat-visible', event => {
    const {threadId, host} = event.detail || {};
    if (document.visibilityState !== 'visible' || typeof threadId !== 'string' || !threadId || threadId.length > 512 || typeof host !== 'string' || host.length > 256) return;
    window.prompt('codexbridge-chat-visible:__BRIDGE_CLIPBOARD_TOKEN__', JSON.stringify({threadId, host}));
  });
  const app = document.getElementById('app');
  if (app && !app.hidden) persist();
})();
