'use strict';
const {contextBridge,ipcRenderer}=require('electron');

contextBridge.exposeInMainWorld('bridgeDesktop',{
  platform:process.platform,
  onEvents:callback=>{
    const listener=(_event,value)=>callback(value);
    ipcRenderer.on('bridge:events',listener);
    return ()=>ipcRenderer.removeListener('bridge:events',listener);
  },
  checkUpdate:value=>ipcRenderer.invoke('bridge:check-update',value),
  skipUpdate:()=>ipcRenderer.invoke('bridge:skip-update'),
  installUpdate:value=>ipcRenderer.invoke('bridge:install-update',value),
  updateVersions:value=>ipcRenderer.invoke('bridge:update-versions',value),
  downloadUpdate:value=>ipcRenderer.invoke('bridge:download-update',value),
  updateCache:value=>ipcRenderer.invoke('bridge:update-cache',value),
  appearance:theme=>ipcRenderer.invoke('bridge:appearance',theme),
  language:()=>ipcRenderer.invoke('bridge:language'),
  setLanguage:value=>ipcRenderer.invoke('bridge:set-language',value),
  notificationWatches:value=>ipcRenderer.invoke('bridge:notification-watches',value),
  transferSettings:value=>ipcRenderer.invoke('bridge:transfer-settings',value),
  devices:value=>ipcRenderer.invoke('bridge:devices',value),
  pairing:value=>ipcRenderer.invoke('bridge:pairing',value),
  cloud:value=>ipcRenderer.invoke('bridge:cloud',value),
  cloudStatus:dataDir=>ipcRenderer.invoke('bridge:cloud-status',dataDir),
  installCloudflared:()=>ipcRenderer.invoke('bridge:install-cloudflared'),
  checkCloudflared:value=>ipcRenderer.invoke('bridge:check-cloudflared',value),
  copyServerDiagnostics:value=>ipcRenderer.invoke('bridge:copy-server-diagnostics',value),
  serverSetup:value=>ipcRenderer.invoke('bridge:server-setup',value),
  tailscaleSetup:value=>ipcRenderer.invoke('bridge:tailscale-setup',value),
  tailscaleAuthorize:value=>ipcRenderer.invoke('bridge:tailscale-authorize',value),
  connectionCredentials:value=>ipcRenderer.invoke('bridge:connection-credentials',value),
  readCredentials:value=>ipcRenderer.invoke('bridge:read-credentials',value),
  webhookEndpoint:value=>ipcRenderer.invoke('bridge:webhook-endpoint',value),
  networkSettings:value=>ipcRenderer.invoke('bridge:network-settings',value),
  networkAdaptation:value=>ipcRenderer.invoke('bridge:network-adaptation',value),
  snapshot:()=>ipcRenderer.invoke('bridge:snapshot'),
  accounts:value=>ipcRenderer.invoke('bridge:accounts',value),
  cliAccess:value=>ipcRenderer.invoke('bridge:cli-access',value),
  desktopSessions:value=>ipcRenderer.invoke('bridge:desktop-sessions',value?.action==='list'?{...value,action:'clients'}:value),
  harness:value=>ipcRenderer.invoke('bridge:harness',value),
  account:value=>ipcRenderer.invoke('bridge:account',value),
  save:value=>ipcRenderer.invoke('bridge:save',value),
  start:()=>ipcRenderer.invoke('bridge:start'),
  stop:()=>ipcRenderer.invoke('bridge:stop'),
  logs:()=>ipcRenderer.invoke('bridge:logs'),
  testNotification:value=>ipcRenderer.invoke('bridge:test-notification',value),
  exportDeployment:value=>ipcRenderer.invoke('bridge:export-deployment',value),
  copyDeployment:value=>ipcRenderer.invoke('bridge:copy-deployment',value),
  checkEntry:value=>ipcRenderer.invoke('bridge:check-entry',value),
  choose:kind=>ipcRenderer.invoke('bridge:choose',kind),
  open:target=>ipcRenderer.invoke('bridge:open',target),
  copy:target=>ipcRenderer.invoke('bridge:copy',target)
});
