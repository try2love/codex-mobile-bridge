'use strict';

const {expect} = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');
const {qrImage} = require('../../desktop/features/connections/qr.cjs');

const root = path.resolve(__dirname, '../..');
const local = 'http://127.0.0.1:8787/';
const lan = 'http://192.168.1.24:8787/';
const remote = 'https://bridge.example.test:8443/';
const tailscale = 'https://macbook-pro.tailnet.ts.net/';
const profile = 'codex:' + 'a'.repeat(32);

async function openOverview(page, browserName, {populated = false} = {}) {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => {
    if (message.type() !== 'error') return;
    // WebKit reports its own select shadow style and Playwright's screenshot style.
    if (browserName === 'webkit' && message.text().startsWith('Refused to apply a stylesheet')) return;
    errors.push(message.text());
  });
  await page.emulateMedia({colorScheme: 'light', reducedMotion: 'reduce'});
  await page.addInitScript(({local, lan, remote, tailscale, profile, qrImage, populated}) => {
    window.overviewCspViolations = [];
    document.addEventListener('securitypolicyviolation', event => overviewCspViolations.push(event.sample));
    const snapshot = {
      runtime: {running: false, portOccupied: false, supportsNotifications: true},
      preferences: {port: 8787, lan: true, autoStart: false, connections: [
        {id: 'tailnet', accessMode: 'tailscale', enabled: true, publicUrl: tailscale.slice(0, -1)},
      ]},
      auth: {mode: 'password', username: 'fixture'}, passwordRevision: 'initial',
      notifications: {enabled: false, server: 'https://ntfy.sh', topic: ''},
      notificationStatus: {}, origins: [], urls: [local, lan, remote, tailscale], notificationUrls: [remote, tailscale],
      dataDir: '/fixture',
    };
    let publish, completeStart, theme = 'system';
    const calls = {open: [], copy: [], pairing: [], clients: [], network: [], quota: [], themes: [], accounts: [], account: [],
      devices: [], passwords: [], logins: [], cloudStatus: [], cloud: [], credentials: [], unsubscribed: 0};
    const clients = [
      {id: 'codex', name: 'Codex', entries: [
        {id: 'desktop', name: 'Codex', kind: 'desktop', installed: true, enabled: true, connected: true, icon: 'codex'},
        {id: profile, name: '工作 · Codex', kind: 'codex-local', installed: true, enabled: true, connected: true, icon: 'codex'},
      ]},
      {id: 'claude', name: 'Claude Code', installed: true, enabled: true, connected: true},
      {id: 'deepseek', name: 'DeepSeek', installed: true, enabled: false, connected: false},
    ];
    const now = Math.floor(Date.now() / 1000);
    const loginAccount = {id: 'current-login', kind: 'chatgpt', transient: true, name: 'ChatGPT', email: 'dev@example.com', planType: 'plus', accountKey: 'fixture-account'};
    const accountQuota = {visible: true, accountKey: loginAccount.accountKey, updatedAt: now, limits: [
      {id: 'codex', windows: [
        {windowDurationMins: 300, remainingPercent: 82, resetsAt: now + 7200},
        {windowDurationMins: 10080, remainingPercent: 64, resetsAt: now + 345600},
      ]},
    ]};
    const sessions = [
      {id: 'iphone', name: 'iPhone · 16 Pro', ip: '192.168.1.40', created: now - 800, lastSeen: now - 30, clientInfo: {kind: 'app', platform: 'iOS'}},
      {id: 'safari', ip: '192.168.1.44', created: now - 900, lastSeen: now - 720, clientInfo: {kind: 'browser', browser: 'Safari', platform: 'macOS'}},
      {id: 'ipad', ip: '192.168.1.41', created: now - 920, lastSeen: now - 10, clientInfo: {kind: 'app', model: 'iPad Pro', platform: 'iOS'}},
    ];
    if (populated) Object.assign(snapshot.runtime, {running: true, instanceId: 'running'});
    window.overviewFixture = {
      snapshot, calls, clients, accountQuota, sessions: populated ? sessions : [], conflict: true,
      accountsValue: {accounts: [], canManageDesktop: true, ...(populated
        ? {current: {status: 'ready', kind: 'chatgpt', name: 'dev@example.com'}, loginAccount, managementRevision: 'official'}
        : {current: {status: 'ready', kind: 'signedOut'}})},
      push: () => publish({snapshot: structuredClone(snapshot)}),
      pushClients: () => publish({clients: true}),
      pushAccounts: () => publish({accounts: true}),
      finishStart: () => {
        snapshot.runtime.running = true;
        snapshot.runtime.instanceId = 'running';
        completeStart({started: true, message: '正在启动网关'});
        publish({snapshot: structuredClone(snapshot)});
      },
    };
    const policies = new Map();
    window.bridgeDesktop = {
      platform: 'darwin',
      harness: async () => ({state:'stopped', config:{}, logs:[]}),
      notificationWatches: async () => ({watches: [{id:'fixture-watch',host:'local',title:'Preview watch'}]}),
      onEvents: callback => { publish = callback; return () => { calls.unsubscribed++; }; },
      snapshot: async () => structuredClone(snapshot),
      language: async () => 'zh-CN',
      setLanguage: async language => language,
      appearance: async preference => {
        if (preference) { theme = preference; calls.themes.push(preference); }
        return {theme};
      },
      start: async () => {
        if (overviewFixture.conflict) return {validationError: {field: 'port', message: '端口已被占用，请更换监听端口后重试'}};
        return new Promise(resolve => { completeStart = resolve; });
      },
      stop: async () => {
        snapshot.runtime.running = false;
        delete snapshot.runtime.instanceId;
        return {message: '网关已停止'};
      },
      networkSettings: async request => {
        calls.network.push(request);
        snapshot.preferences.port = request.value;
        snapshot.urls = snapshot.urls.map(url => url.startsWith('http:') ? url.replace(':8787', ':' + request.value) : url);
        overviewFixture.conflict = false;
        return {applied: true};
      },
      desktopSessions: async request => {
        calls.clients.push(request.action);
        if (['list', 'clients'].includes(request.action)) return {clients: structuredClone(overviewFixture.clients), gatewayRunning: snapshot.runtime.running};
        return {};
      },
      accounts: async request => {
        if (request.action === 'quotaContinuation') { calls.quota.push(request); return {enabled: false, tasks: []}; }
        calls.accounts.push(request);
        if (request.action === 'details' && request.section === 'usage' && overviewFixture.accountsValue.loginAccount) {
          overviewFixture.accountsValue.loginAccount.details = {
            ...overviewFixture.accountsValue.loginAccount.details,
            usage: {...overviewFixture.accountQuota, status: 'ready', checkedAt: Date.now() / 1000},
          };
        }
        return structuredClone(overviewFixture.accountsValue);
      },
      account: async request => { calls.account.push(request); return structuredClone(overviewFixture.accountQuota); },
      devices: async (request, directory) => {
        if (directory !== snapshot.dataDir) throw Error('Unexpected device directory');
        calls.devices.push(request);
        const {action,id,policy,name} = request, {sessions,autoBlocks=[]} = overviewFixture;
        if (action === 'approve-device' && request.code !== '012345') {
          throw Error('确认码不匹配或已过期，请核对手机和所选设备');
        }
        if (overviewFixture.expire && ['usage','rename'].includes(action)) {
          sessions.shift();
          throw Error('登录设备已失效');
        }
        if (action==='usage') return {totalBytes:1024,totalReusedBytes:512,
          sessions:[{title:'<script>test</script>',provider:'codex',method:'app',host:'local',bytes:1024}]};
        if (action==='save') {
          if (overviewFixture.failSave) throw Error('save failed');
          policies.set(snapshot.dataDir,policy);
        }
        const rules = policies.get(snapshot.dataDir) || {allowlist:[],blocklist:autoBlocks.map(b=>b.ip),trustedProxies:[]};
        const result = structuredClone({sessions,policy:rules,autoBlocks});
        const selected = sessions.find(s=>s.id===id);
        if (action==='rename') {
          selected.name = name;
          result.sessions = structuredClone([sessions[1],sessions[0],sessions[2]]);
        }
        if (action==='revoke-device' && overviewFixture.loginChanged) {
          overviewFixture.loginChanged = false;
          sessions.push({...selected, id:'another-login'});
          throw Error('设备的登录记录已变化，请重新确认。');
        }
        if (action==='revoke' || action==='revoke-device') {
          const remove = action==='revoke' ? [id] : request.ids;
          overviewFixture.sessions = result.sessions = sessions.filter(s => !remove.includes(s.id));
        }
        if (action==='block') result.sessions = sessions.filter(s=>s.ip!==selected.ip);
        if (action==='unblock') {
          overviewFixture.autoBlocks = result.autoBlocks = [];
          result.policy.blocklist = [];
        }
        return result;
      },
      changePassword: async data=>{
        calls.passwords.push(data);
        snapshot.passwordRevision = 'changed';
        if (snapshot.runtime.running) snapshot.runtime.instanceId = 'new-instance';
        return {saved:true,passwordRevision:'changed'};
      },
      authSettings: async (changes, dataDir) => {
        if (overviewFixture.rejectLogin) return {validationError:{field:'session-hours',message:'请修改登录有效期'}};
        calls.logins.push({changes, dataDir});
        snapshot.auth = {...snapshot.auth, ...changes};
        return {auth: structuredClone(snapshot.auth), passwordRevision: snapshot.passwordRevision};
      },
      save: async ({preferences})=>{
        if (preferences) snapshot.preferences = {...snapshot.preferences, ...preferences};
        return structuredClone(snapshot);
      },
      cloudStatus: async dataDir => {
        calls.cloudStatus.push(dataDir);
        return overviewFixture.readCloudStatus?.() || {profiles: []};
      },
      cloud: async request => {
        calls.cloud.push(request);
        return overviewFixture.cloudResponses?.[request.action] || {};
      },
      readCredentials: async request => {
        calls.credentials.push(request);
        return overviewFixture.readCredentials?.() || {};
      },
      logs: async () => ({text: 'fixture log'}),
      cliAccess: async () => ({accounts: []}),
      startupSettings: async (value, dataDir) => {
        (calls.startup ||= []).push({value, dataDir});
        snapshot.preferences.autoStart = value.autoStart;
        if ('loginStartup' in value) snapshot.loginStartup.enabled = value.loginStartup;
        return structuredClone({autoStart:value.autoStart, loginStartup:snapshot.loginStartup});
      },
      transferSettings: async (value, dataDir) => {
        if (value) (calls.transfer ||= []).push({value, dataDir});
        return value || {clickDownloadMiB: 60};
      },
      pairing: async request => {
        calls.pairing.push(request);
        if (request.action === 'create') return {id: 'live-qr', state: 'active', image: qrImage, expires: Date.now()/1000 + 298};
        return {states: {'live-qr': 'active'}};
      },
      open: async url => { calls.open.push(url); },
      copy: async url => { calls.copy.push(url); },
    };
  }, {local, lan, remote, tailscale, profile, populated, qrImage: await qrImage(tailscale)});

  const contentType = {'.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png'};
  await page.route(/\/(?:desktop|web)\//, route => {
    const filename = path.resolve(root, '.' + new URL(route.request().url()).pathname);
    if (!filename.startsWith(root + path.sep) || !fs.existsSync(filename)) return route.abort();
    if (browserName === 'webkit' && filename === path.join(root, 'desktop', 'index.html')) {
      const body = fs.readFileSync(filename, 'utf8').replace("style-src 'self'", "style-src 'self' 'report-sample'");
      return route.fulfill({body, contentType: 'text/html'});
    }
    return route.fulfill({path: filename, contentType: contentType[path.extname(filename)]});
  });
  await page.goto('/desktop/index.html');
  await expect(page.locator('#hero-port-chip')).toContainText('8787');
  return async () => {
    expect(errors).toEqual([]);
    const violations = await page.evaluate(() => overviewCspViolations);
    expect(violations.filter(sample => browserName !== 'webkit' || !['text-overflow:inherit', 'body {}'].includes(sample))).toEqual([]);
  };
}

module.exports = {openOverview, local, lan, remote, tailscale, profile};
