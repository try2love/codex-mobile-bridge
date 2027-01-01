'use strict';
(() => {
  const {core, event, window: tauriWindow} = window.__TAURI__;
  function observe(snapshot) {
    return snapshot;
  }
  const platform = navigator.platform.startsWith('Win') ? 'win32' : navigator.platform.startsWith('Mac') ? 'darwin' : 'linux';
  const bridge = {
    desktopServiceMode: 'cli-only',
    capabilities: {gateway: true, network: true, pairing: true, devices: true, fileTransfer: true, historyTransfer: false, quotaContinuation: false},
    cloudProfilesReadOnly: false,
    cloudGenerationBound: true,
    platform,
    setTitle(title) {
      if (typeof title !== 'string' || title.length < 1 || title.length > 200 || /[\u0000-\u001f]/.test(title)) {
        return Promise.reject(new Error('Invalid window title'));
      }
      return tauriWindow.getCurrentWindow().setTitle(title);
    },
    clientInstallSnapshot() {
      return core.invoke('client_install_snapshot').catch(reason => { throw new Error(String(reason)); });
    },
    onEvents(callback) {
      const subscription = event.listen('bridge:events', message => {
        if (message.payload.snapshot) observe(message.payload.snapshot);
        callback(message.payload);
      });
      const liveSubscription = event.listen('bridge:codex-live', message => {
        callback({codexLive: message.payload});
      });
      const claudeLiveSubscription = event.listen('bridge:claude-live', message => {
        callback({claudeLive: message.payload});
      });
      return () => Promise.all([subscription, liveSubscription, claudeLiveSubscription]).then(unlisteners => {
        unlisteners.forEach(unlisten => unlisten());
      });
    },
  };
  const actions = [
    'snapshot', 'start', 'stop', 'logs', 'save', 'startupSettings', 'open', 'pairing', 'language', 'setLanguage', 'changePassword', 'authSettings',
    'appearance', 'desktopSessions', 'networkSettings', 'networkAdaptation', 'notificationWatches',
    'checkUpdate', 'skipUpdate', 'installUpdate', 'updateVersions', 'downloadUpdate', 'updateCache',
    'transferSettings', 'devices', 'cloud', 'cloudStatus', 'installCloudflared', 'checkCloudflared',
    'copyServerDiagnostics', 'codexIdentity', 'codexPreflight', 'codexCatalog', 'codexQuota', 'codexProfileSnapshot', 'codexAccountSwitchPreflight', 'codexSessions', 'codexHistory', 'codexSessionStatus', 'codexDiagnostics', 'codexRevisions', 'codexRemoteHosts', 'codexRemoteSessions', 'codexRemoteHistory', 'codexRemoteModelCatalog', 'codexRemoteObserve', 'codexRemoteInstallHelper', 'wslTargets', 'wslRunningDistributions', 'wslLegacyTargetPreview', 'wslImportLegacyTargets', 'codexWslSessions', 'codexWslHistory', 'codexWslObserve', 'codexWslStop', 'codexWslSend', 'codexSessionCreationModels', 'codexSessionCreate', 'codexSessionResume', 'codexSessionSend', 'codexSessionRename', 'codexSessionCompact', 'codexSessionArchive', 'codexSessionOrganization', 'codexSessionDelete', 'codexSessionStop', 'codexSessionApprovals', 'codexSessionRespond', 'codexSessionQuestions', 'codexSessionAnswer', 'codexSessionSkipQuestion', 'codexSessionModelCatalog', 'codexSessionModel', 'codexSessionSkills', 'gitStatus', 'gitDiff', 'gitHistory', 'gitCommitDetail', 'gitHistoricalDiff', 'gitBranches', 'workspaceList', 'workspaceInfo', 'workspacePreview', 'claudeSessions', 'claudeHistory', 'claudeSessionModels', 'claudeSessionResume', 'claudeSessionSend', 'claudeSessionStop', 'serverSetup', 'tailscaleSetup', 'tailscaleAuthorize', 'connectionCredentials',
    'readCredentials', 'webhookEndpoint', 'accounts', 'cliAccess', 'harness', 'account', 'testNotification',
    'claudeSessionCreate', 'zcodeOfficialParseLink', 'zcodeOfficialSaveLink', 'zcodeOfficialReadLink', 'zcodeOfficialAuthStatus', 'zcodeOfficialLoginStatus', 'zcodeOfficialLoginStart', 'zcodeOfficialLoginCancel', 'zcodeOfficialPrepare', 'zcodeOfficialConnect', 'zcodeOfficialBrowse', 'zcodeOfficialHistory', 'zcodeOfficialDisconnect', 'zcodeOfficialForget',
    'exportDeployment', 'copyDeployment', 'checkEntry', 'choose', 'copy',
    'codexRemoteStop', 'codexRemoteSend', 'codexCliCreation', 'codexRemoteCreation', 'codexWslCreation',
    'codexSessionModes', 'codexSessionGoal', 'codexSessionContinueTask',
    'codexSessionConnections', 'codexSessionRelease',
    'codexSessionDetach',
    'claudeSessionConnections', 'claudeSessionRelease',
    'claudeSessionSkills', 'claudeSessionArchive', 'claudeSessionFork',
    'codexSubagents',
    'claudeSessionCreationModels', 'claudeSessionSettings', 'claudeSessionRename', 'claudeSessionCompact', 'claudeSessionStatus', 'claudeSessionApprovals', 'claudeSessionRespond', 'claudeRemoteSession',
  ];
  for (const action of actions) {
    bridge[action] = (value, expectedDataDir) => core.invoke('desktop_action', {action, value: value ?? null, expectedDataDir})
      .then(result => action === 'snapshot' ? observe(result) : result)
      .catch(reason => { throw new Error(String(reason)); });
  }
  async function zcodeOfficialDesktopState() {
    const [link, auth, login] = await Promise.all([
      bridge.zcodeOfficialReadLink(null),
      bridge.zcodeOfficialAuthStatus(null),
      bridge.zcodeOfficialLoginStatus(null),
    ]);
    return {
      configured: auth.configured === true,
      loginSaved: auth.configured === true,
      legacyLoginSaved: false,
      browserLoginPending: false,
      accountName: auth.name || null,
      provider: auth.provider || null,
      link: typeof link.url === 'string' ? link.url : '',
      connected: login.connected === true,
      ...(login.connected && login.relayGeneration ? {relayGeneration: login.relayGeneration} : {}),
      supported: login.supported === true,
      state: login.state || 'idle',
      reason: login.flowId
        ? '请在安全的 ZCode 官方登录窗口中完成登录。'
        : login.state === 'failed'
          ? 'ZCode 登录未完成，请重新尝试。'
          : auth.reason || link.reason || null,
    };
  }
  bridge.desktopSessions = (value, expectedDataDir) => {
    const action = value && typeof value.action === 'string' ? value.action : '';
    if (!action.startsWith('zcode-official-')) {
      return core.invoke('desktop_action', {action: 'desktopSessions', value: value ?? null, expectedDataDir})
        .catch(reason => { throw new Error(String(reason)); });
    }
    switch (action) {
      case 'zcode-official-state':
        return zcodeOfficialDesktopState();
      case 'zcode-official-save':
        return bridge.zcodeOfficialSaveLink({link: value.link}).then(zcodeOfficialDesktopState);
      case 'zcode-official-login':
        return bridge.zcodeOfficialLoginStart(null).then(zcodeOfficialDesktopState);
      case 'zcode-official-browser-login':
        return Promise.reject(new Error('系统浏览器回调尚未接入；请使用 Rust 安全登录窗口。'));
      case 'zcode-official-connect':
        return bridge.zcodeOfficialConnect(null).then(zcodeOfficialDesktopState);
      case 'zcode-official-browse':
        return bridge.zcodeOfficialBrowse(null);
      case 'zcode-official-history': {
        const request = {
          sessionId: value.sessionId,
          projectId: value.projectId ?? null,
          relayGeneration: value.relayGeneration,
        };
        for (const key of ['beforeRowId', 'revision', 'logEpoch']) {
          if (value[key] !== undefined) request[key] = value[key];
        }
        return bridge.zcodeOfficialHistory(request);
      }
      case 'zcode-official-disconnect':
        return bridge.zcodeOfficialDisconnect(null).then(zcodeOfficialDesktopState);
      case 'zcode-official-forget':
        return bridge.zcodeOfficialForget(null).then(zcodeOfficialDesktopState);
      case 'zcode-official-migrate':
        return Promise.reject(new Error('旧版 ZCode 登录不会自动迁移，请重新登录以保存到 Rust 安全存储。'));
      case 'zcode-official-login-receipt':
        return Promise.reject(new Error('请在 Rust 安全登录窗口中完成授权；不接受外部手动回执。'));
      default:
        return Promise.reject(new Error('Rust 桌面版不支持此 ZCode 官方操作。'));
    }
  };
  Object.defineProperty(window, 'bridgeDesktop', {value: Object.freeze(bridge)});
})();
