'use strict';

const {test, expect} = require('@playwright/test');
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
      auth: {mode: 'password', username: 'fixture'},
      notifications: {enabled: false, server: 'https://ntfy.sh', topic: ''},
      notificationStatus: {}, origins: [], urls: [local, lan, remote, tailscale], notificationUrls: [remote, tailscale],
      dataDir: '/fixture',
    };
    let publish, completeStart, theme = 'light';
    const calls = {open: [], copy: [], pairing: [], clients: [], network: [], quota: [], themes: [], accounts: [], account: [],
      devices: [], cloudStatus: [], cloud: [], watches: [], credentials: [], unsubscribed: 0};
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
        {windowDurationMins: 10080, remainingPercent: 64, resetsAt: now + 496800},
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
    window.bridgeDesktop = {
      platform: 'darwin',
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
      harness: async () => ({state:'stopped', config:{}, logs:[]}),
      desktopSessions: async request => {
        calls.clients.push(request.action);
        if (request.action === 'accounts') return {accounts:[], current:{name:'开发环境'}, capabilities:{}};
        if (request.action === 'antigravity-management') return {enabled:true, surfaces:[{id:'ide', name:'IDE', historyAvailable:true, sessions:[]}]};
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
      devices: async request => {
        calls.devices.push(request);
        if (request.action === 'usage') {
          const bytes = 12.5 * 1024 * 1024;
          return {totalBytes: bytes, totalReusedBytes: 1024,
            sessions: [{provider: 'codex', host: 'local', method: 'app', title: 'Reading', bytes}]};
        }
        return {sessions: structuredClone(overviewFixture.sessions), policy: {allowlist: [], blocklist: [], trustedProxies: []}};
      },
      cloudStatus: async dataDir => {
        calls.cloudStatus.push(dataDir);
        return overviewFixture.readCloudStatus?.() || {profiles: []};
      },
      cloud: async request => {
        calls.cloud.push(request);
        return overviewFixture.cloudResponses?.[request.action] || {};
      },
      notificationWatches: async request => {
        calls.watches.push(request);
        return {watches: [{id: 'watch-id', host: 'local', title: '关注的聊天'}]};
      },
      readCredentials: async request => {
        calls.credentials.push(request);
        return overviewFixture.readCredentials?.() || {};
      },
      logs: async () => ({text: 'fixture log'}),
      cliAccess: async () => ({accounts: []}),
      transferSettings: async () => ({clickDownloadMiB: 60}),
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

async function expectNoOverflow(locator) {
  expect(await locator.evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
}

test('leaving the desktop document releases its subscription once without treating visibility as departure', async ({page, browserName}) => {
  const check = await openOverview(page, browserName);
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  expect(await page.evaluate(() => overviewFixture.calls.unsubscribed)).toBe(0);
  await page.evaluate(() => {
    window.dispatchEvent(new PageTransitionEvent('pagehide'));
    window.dispatchEvent(new PageTransitionEvent('pagehide'));
  });
  expect(await page.evaluate(() => overviewFixture.calls.unsubscribed)).toBe(1);
  await check();
});

test('overview refreshes cloud status on scope and visibility changes without polling', async ({page, browserName}) => {
  const check = await openOverview(page, browserName, {populated: true});
  await expect(page.locator('.device-pill')).toHaveCount(3);
  const cloudAddresses = page.locator('#cloud-addresses');
  await expect(cloudAddresses).toBeHidden();
  await expect(cloudAddresses).toBeEmpty();
  expect(await page.locator('#addresses .entity-row').first()
    .evaluate(row => getComputedStyle(row, '::before').content)).toBe('none');
  const readDetails = () => page.evaluate(() => ({
    cloudStatus: overviewFixture.calls.cloudStatus,
    watches: overviewFixture.calls.watches,
  }));
  await expect.poll(readDetails).toEqual({cloudStatus: ['/fixture'], watches: []});

  const changes = await page.evaluate(() => {
    const observer = new MutationObserver(() => {});
    observer.observe(document.body, {subtree: true, attributes: true, childList: true, characterData: true});
    overviewFixture.snapshot.notificationStatus = {ntfy: {error: '通知测试未送达'}};
    overviewFixture.snapshot.networkStatus = {mode: 'all', revision: 2};
    overviewFixture.snapshot.externalStatus = {tailnet: {message: '入口检测完成'}};
    overviewFixture.push();
    const records = observer.takeRecords();
    observer.disconnect();
    return records.length;
  });
  expect(changes).toBe(0);
  expect((await readDetails()).cloudStatus).toEqual(['/fixture']);

  await page.evaluate(() => {
    overviewFixture.readCloudStatus = () => new Promise(resolve => { overviewFixture.finishCloud = resolve; });
  });
  await page.evaluate(() => {
    overviewFixture.snapshot.runtime.instanceId = 'restarted';
    overviewFixture.push();
  });
  await expect.poll(async () => (await readDetails()).cloudStatus).toEqual(['/fixture', '/fixture']);
  await page.evaluate(({lan}) => {
    const nextUrl = lan.replace('.24:', '.29:');
    overviewFixture.snapshot.urls = overviewFixture.snapshot.urls.map(url => url === lan ? nextUrl : url);
    overviewFixture.push();
  }, {lan});
  await expect(page.locator('#addresses')).toContainText('192.168.1.29');
  await page.locator('[data-tab="notifications"]').click();
  await expect(page.locator('#notification-detail')).toHaveText('通知测试未送达');
  await expect(page.locator('#watches')).toContainText('关注的聊天');
  expect((await readDetails()).watches).toEqual([{action: 'list', dataDir: '/fixture'}]);
  await page.locator('[data-tab="overview"]').click();
  expect((await readDetails()).cloudStatus).toEqual(['/fixture', '/fixture']);
  await page.evaluate(() => {
    overviewFixture.finishCloud({profiles: []});
    delete overviewFixture.readCloudStatus;
  });
  await expect.poll(async () => (await readDetails()).cloudStatus).toEqual(['/fixture', '/fixture', '/fixture']);
  await check();
});

test('the overview shows the legacy web cloud address above direct connections', async ({page, browserName}, testInfo) => {
  const server = 'https://relay.example.test';
  const origin = 'https://cloud.example.test';
  const image = await qrImage(origin);
  const check = await openOverview(page, browserName);
  await expect.poll(() => page.evaluate(() => overviewFixture.calls.cloudStatus)).toEqual(['/fixture']);
  await page.evaluate(({server, origin, image}) => {
    const status = {
      configured: true, enabled: true, origin: server, account_id: 'account', gateway_id: 'gateway',
      web_access: {allowed: true, revision: 3},
    };
    overviewFixture.readCloudStatus = () => status;
    overviewFixture.cloudResponses = {capabilities: {web_client: {enabled: true, origin}, web_address_qr_image: image}};
    overviewFixture.snapshot.dataDir = '/fixture-cloud';
    overviewFixture.push();
  }, {server, origin, image});
  const row = page.locator('#cloud-addresses .entity-row[data-kind="cloud"]');
  const tile = row.locator('.tile-cloud');
  await expect(row.locator('.row-title')).toHaveText('网页云接入');
  await expect(tile).toHaveCSS('background-color', 'rgb(230, 244, 254)');
  await expect(tile).toHaveCSS('color', 'rgb(13, 116, 206)');
  await row.locator('xpath=../..').screenshot({path: testInfo.outputPath('cloud-entrance-light.png')});
  expect(await page.locator('#addresses .entity-row').first()
    .evaluate(row => getComputedStyle(row, '::before').content)).toBe('""');
  await page.emulateMedia({colorScheme: 'dark'});
  await expect(tile).toHaveCSS('background-color', 'rgb(17, 40, 64)');
  await expect(tile).toHaveCSS('color', 'rgb(112, 184, 255)');
  await page.getByRole('button', {name: 'EN', exact: true}).click();
  await expect(row.locator('.row-title')).toHaveText('Web cloud address');
  await row.locator('xpath=../..').screenshot({path: testInfo.outputPath('cloud-entrance-dark.png')});
  const copy = row.locator('.url-copy-btn');
  await expect(copy.locator('.url-host')).toHaveText('cloud.example.test');
  await copy.click();
  await expect(copy).toHaveClass(/is-copied/);
  expect(await page.evaluate(() => overviewFixture.calls.copy)).toEqual([origin]);
  await row.getByRole('button', {name: 'Open Web cloud address'}).click();
  expect(await page.evaluate(() => overviewFixture.calls.cloud.filter(item => item.action === 'open-web'))).toEqual([{
    action: 'open-web', origin: server, account_id: 'account', gateway_id: 'gateway',
    expected_revision: 3, web_origin: origin, dataDir: '/fixture-cloud',
  }]);
  const qr = row.getByRole('button', {name: 'Scan', exact: true});
  const dialog = page.getByRole('dialog', {name: 'Web cloud QR code'});
  await qr.click();
  await expect(dialog.locator('img')).toHaveAttribute('src', image);
  await dialog.locator('img').evaluate(node => node.decode());
  await expectNoOverflow(dialog);
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(qr).toBeFocused();
  await expectNoOverflow(page.locator('html'));
  await expect(row).not.toContainText('·');
  await check();
});

test('saved credentials load when their settings open and preserve a draft typed during the read', async ({page, browserName}) => {
  const check = await openOverview(page, browserName);
  const reads = () => page.evaluate(() => overviewFixture.calls.credentials.length);
  expect(await reads()).toBe(0);
  await page.evaluate(() => {
    overviewFixture.readCredentials = () => new Promise(resolve => { overviewFixture.finishCredentials = resolve; });
  });
  await page.locator('[data-tab="network"]').click();
  expect(await reads()).toBe(0);
  await page.locator('[data-tab="notifications"]').click();
  await expect.poll(reads).toBe(1);
  const input = page.locator('#ntfy-token');
  await input.evaluate(node => {
    node.closest('details').open = true;
  });
  await input.fill('fixture-unsaved-token');
  await page.evaluate(() => overviewFixture.finishCredentials({token: 'fixture-saved-token', barkKey: 'fixture-bark'}));
  await expect(page.locator('#bark-key')).toHaveValue('fixture-bark');
  await expect(input).toHaveValue('fixture-unsaved-token');
  await page.locator('[data-tab="overview"]').click();
  await page.locator('[data-tab="devices"]').click();
  expect(await reads()).toBe(1);
  await check();
});

test('settings submit only edited fields, retain old watches and retry password restarts without resending secrets', async ({page, browserName}) => {
  const check = await openOverview(page, browserName);
  await page.evaluate(() => {
    const {snapshot} = overviewFixture;
    snapshot.passwordRevision = 'initial';
    snapshot.runtime = {...snapshot.runtime, running: true, instanceId: 'instance'};
    overviewFixture.push();
    const writes = overviewFixture.writes = [];
    bridgeDesktop.notificationSettings = async (edit, dir) => {
      writes.push(['notifications', dir, Object.keys(edit)]);
      Object.assign(snapshot.notifications, edit);
      return structuredClone(snapshot.notifications);
    };
    bridgeDesktop.changePassword = async edit => {
      writes.push(['password', edit.instanceId, edit.revokeBoundDevices, !!edit.confirmation]);
      if (!edit.confirmation) return {confirmation: 'task-check', impact: ['fixture task']};
      snapshot.runtime = {...snapshot.runtime, running: false, instanceId: null};
      snapshot.passwordRevision = 'new';
      return {saved: true, passwordRevision: 'new', restartError: 'fixture start failed'};
    };
    bridgeDesktop.retryPasswordStart = async edit => {
      writes.push(['retry', edit.passwordRevision, Object.hasOwn(edit, 'password')]);
      snapshot.runtime.running = true;
      return {started: true};
    };
  });
  await page.locator('[data-tab="notifications"]').click();
  await page.locator('#include-answer').evaluate(node => node.click());
  await page.locator('#save').click();
  await expect(page.locator('#save-bar')).toBeHidden();
  await page.locator('[data-tab="devices"]').click();
  await page.locator('#password').fill('fixture-temporary-password');
  await page.locator('#revoke-bound-devices').uncheck();
  const prompts = [];
  page.on('dialog', async dialog => { prompts.push(dialog.message()); await dialog.accept(); });
  await page.locator('#save').click();
  await expect(page.locator('#password')).toHaveValue('');
  expect(prompts.length).toBe(2);
  expect(prompts[1]).toContain('fixture task');
  await page.locator('#start').click();
  const writes = () => page.evaluate(() => overviewFixture.writes);
  await expect.poll(writes).toEqual([
    ['notifications', '/fixture', ['includeAnswer']], ['password', 'instance', false, false],
    ['password', 'instance', false, true], ['retry', 'new', false]
  ]);
  await check();
});

test('device usage distinguishes cumulative transfers from storage', async ({page, browserName}) => {
  const check = await openOverview(page, browserName, {populated: true});
  await page.locator('[data-tab="devices"]').click();
  const usage = page.locator('#device-list .device-transfer').first();
  await usage.locator('summary').click();
  await expect(usage.locator('th').nth(1)).toHaveText('累计传输');
  await expect(usage.locator('td').nth(1)).toHaveText('12.5 MiB');
  await expect(usage).toContainText('重复传输会累加');
  await expect(usage).toContainText('存储空间');
  await check();
});

test('reopening network access recreates a removed transfer entry with its current grant', async ({page, browserName}) => {
  const check = await openOverview(page, browserName, {populated: true});
  const transfer = page.locator('#local-data-transfer');
  const entries = page.locator('#local-transfer-entries');
  const entry = entries.locator('details').filter({hasText: '192.168.1.24:8787'});
  await page.locator('[data-tab="network"]').click();
  await expect(transfer).not.toHaveAttribute('open', '');
  await expect(entries).toBeHidden();
  expect(await transfer.evaluate(node => Boolean(node.compareDocumentPosition(
    document.getElementById('network-advanced')) & Node.DOCUMENT_POSITION_FOLLOWING))).toBe(true);
  await transfer.locator(':scope > summary').focus();
  await page.keyboard.press('Space');
  await expect(entries).toBeVisible();
  await expect(entry).toHaveCount(1);
  await entry.evaluate(node => { overviewFixture.previousTransferEntry = node; });
  await page.locator('[data-tab="overview"]').click();
  await page.evaluate(({lan}) => {
    const previous = overviewFixture.snapshot.urls;
    overviewFixture.snapshot.urls = previous.filter(url => url !== lan);
    overviewFixture.push();
    overviewFixture.snapshot.urls = previous;
    overviewFixture.push();
  }, {lan});

  await page.locator('[data-tab="network"]').click();
  await expect(entry).toHaveCount(1);
  expect(await entry.evaluate(node => node === overviewFixture.previousTransferEntry)).toBe(false);
  await expect(transfer).toHaveAttribute('open', '');
  await expect(transfer.locator(':scope > summary')).toBeVisible();
  const trigger = entry.locator('summary');
  await trigger.click();
  await expect(entry.locator('img')).toBeVisible();
  await trigger.click();
  await expect.poll(() => page.evaluate(() => overviewFixture.calls.pairing)).toEqual([
    {action: 'create', url: lan, purpose: 'history-transfer'}, {action: 'revoke', id: 'live-qr'},
  ]);
  await check();
});

test('an empty client scan gets one early retry and can still refresh on completion', async ({page, browserName}) => {
  const now = new Date('2026-12-01T00:00:00Z');
  await page.clock.install({time: now});
  await page.clock.pauseAt(new Date(+now + 1000));
  const check = await openOverview(page, browserName, {populated: true});
  await expect(page.locator('#overview-client-pills .client-pill')).not.toHaveCount(0);

  await page.evaluate(() => {
    const read = bridgeDesktop.desktopSessions;
    overviewFixture.pendingClientReads = 0;
    bridgeDesktop.desktopSessions = request => {
      if (request.action !== 'list' || overviewFixture.clientsReady) return read(request);
      overviewFixture.pendingClientReads++;
      return Promise.resolve({clients: [], pending: true});
    };
    overviewFixture.snapshot.runtime.instanceId = 'fresh-scan';
    overviewFixture.push();
  });
  const reads = () => page.evaluate(() => overviewFixture.pendingClientReads);
  await expect.poll(reads).toBe(1);
  await page.clock.fastForward(70);
  await expect.poll(reads).toBe(2);
  await page.clock.fastForward(1000);
  expect(await reads()).toBe(2);

  await page.evaluate(() => {
    overviewFixture.clientsReady = true;
    overviewFixture.pushClients();
  });
  await expect(page.locator('#overview-client-pills .client-pill')).not.toHaveCount(0);
  await check();
});

test('quota resumes from account completion events even during a read', async ({page, browserName}) => {
  const now = new Date('2026-12-01T00:00:00Z');
  await page.clock.install({time: now});
  await page.clock.pauseAt(new Date(+now + 1000));
  const check = await openOverview(page, browserName, {populated: true});
  const quota = page.locator('.quota-tiles');
  await expect(quota).toContainText('82%');

  await page.evaluate(() => {
    const fixture = overviewFixture;
    const read = bridgeDesktop.accounts;
    const account = structuredClone(fixture.accountsValue);
    const usage = account.loginAccount.details.usage;
    delete account.loginAccount.details;
    fixture.accountReads = [];
    bridgeDesktop.accounts = request => {
      if (request.entry !== 'desktop') return read(request);
      fixture.accountReads.push(request.action);
      if (fixture.accountReads.length === 1) return new Promise(resolve => {
        fixture.finishIdentityRead = () => resolve({current: {status: 'checking'}});
      });
      if (request.action === 'details') return new Promise(resolve => {
        fixture.finishUsageRead = () => resolve({...account, loginAccount: {...account.loginAccount,
          details: {usage: {status: 'loading'}}}});
      });
      const next = structuredClone(account);
      if (fixture.quotaReady) {
        usage.limits[0].windows[0].remainingPercent = 91;
        next.loginAccount.details = {usage};
      }
      return Promise.resolve(next);
    };
    fixture.snapshot.preferences.codexHome = '/fixture/new-codex';
    fixture.push();
  });
  const reads = () => page.evaluate(() => overviewFixture.accountReads);
  await expect.poll(reads).toEqual(['list']);
  await page.evaluate(() => {
    overviewFixture.pushAccounts();
    overviewFixture.finishIdentityRead();
  });
  await expect.poll(reads).toEqual(['list', 'list', 'details']);
  await page.evaluate(() => {
    overviewFixture.quotaReady = true;
    overviewFixture.pushAccounts();
    overviewFixture.finishUsageRead();
  });
  await expect(quota).toContainText('91%');
  expect(await reads()).toEqual(['list', 'list', 'details', 'list']);

  await page.clock.resume();
  await page.locator('[data-tab="network"]').click();
  await page.evaluate(() => overviewFixture.pushAccounts());
  expect(await reads()).toEqual(['list', 'list', 'details', 'list']);
  await check();
});

test('overview widgets render live quota, device sessions and activity, and share the transfer dialog', async ({page, browserName, viewport}, info) => {
  const verifyConsole = await openOverview(page, browserName, {populated: true});
  const panel = page.locator('[data-panel="overview"]');
  const grid = panel.locator('.widget-grid');
  const cards = grid.locator('.widget-card');
  const meters = cards.nth(0).locator('progress');
  const activity = cards.nth(1).locator('.activity-item');
  const devices = cards.nth(2).locator('.device-pill');
  const transfer = cards.nth(3).getByRole('button', {name: '传输码'});
  const dialog = page.locator('#network-pairing');

  await expect(cards.locator('h2')).toHaveText(['账号与额度', '最近活动', '已连接设备', '本地数据传输']);
  await expect(cards.nth(0).locator('.widget-plan')).toHaveText('Plus');
  await expect(cards.nth(0).locator('.quota-email')).toHaveText('dev@example.com');
  await expect(cards.nth(0).locator('.quota-client-icon')).toHaveCSS('width', '16px');
  await expect(cards.nth(0).locator('.quota-tile-label')).toHaveText(['5 小时额度', '每周额度']);
  await expect(cards.nth(0).locator('.quota-tile-reset')).toHaveText(['2 小时后重置', '5 天 18 小时后重置']);
  await expectNoOverflow(cards.nth(0).locator('.quota-tile-reset').last());
  expect(await page.evaluate(() => {
    const now = Math.floor(Date.now() / 1000);
    return [86400, 90000, 3600, 60, -1].map(seconds => OverviewWidgets.prototype.resetLabel(now + seconds));
  })).toEqual(['1 天后重置', '1 天 1 小时后重置', '1 小时后重置', '1 分钟后重置', '等待刷新']);
  for (const [index, value] of [82, 64].entries()) {
    await expect(meters.nth(index)).toHaveAttribute('max', '100');
    await expect(meters.nth(index)).toHaveAttribute('value', String(value));
    await expect(meters.nth(index)).toHaveCSS('height', '6px');
    await expect(meters.nth(index)).toHaveCSS('--progress-color', '#2563EB');
  }
  expect(await page.evaluate(() => overviewFixture.calls.accounts)).toEqual([
    {entry: 'desktop', action: 'list'},
    {entry: 'desktop', action: 'details', id: 'current-login', section: 'usage', refresh: false},
  ]);
  expect(await page.evaluate(() => overviewFixture.calls.account)).toEqual([]);
  expect(await page.evaluate(() => overviewFixture.calls.devices)).toEqual([{action: 'list'}]);

  await expect(activity.locator('.activity-text')).toHaveText(['iPhone 16 Pro 已登录', 'Safari 已登录', 'iPad Pro 已登录']);
  await expect(activity.first().locator('time')).toHaveText(/^\d{2}:\d{2}$/);
  await expect(activity.first().locator('.activity-dot')).toHaveCSS('width', '8px');
  await expect(cards.nth(2).locator('.widget-device-count')).toHaveText('3 台');
  await expect(devices.locator('.device-pill-name')).toHaveText(['iPad Pro', 'iPhone 16 Pro', 'Safari']);
  await expect(devices.first()).toHaveCSS('height', '32px');
  await expect(devices.first().locator('.device-phone')).toBeVisible();
  await expect(devices.first().locator('.device-pill-dot')).toHaveCSS('width', '6px');
  await expect(devices.last().locator('.device-desktop')).toBeVisible();
  await expect(devices.last()).toHaveClass(/is-idle/);
  await expect(cards.nth(3).locator('.widget-transfer-badge')).toHaveText('就绪');
  await expect(cards.nth(3).locator('.transfer-addr')).toHaveText('192.168.1.24:8787');
  await expect(transfer).toHaveCSS('height', '32px');
  await expect(grid.locator('canvas, img[src^="data:"]')).toHaveCount(0);

  for (const width of [921, 920, viewport.width]) {
    await page.setViewportSize({width, height: viewport.height});
    await expectNoOverflow(page.locator('html'));
    await expectNoOverflow(grid);
    const boxes = await cards.evaluateAll(nodes => nodes.map(node => {
      const {x, y, height} = node.getBoundingClientRect();
      return {x, y, height};
    }));
    if (width > 920) {
      for (const index of [0, 2]) {
        expect(boxes[index].y).toBe(boxes[index + 1].y);
        expect(boxes[index].height).toBe(boxes[index + 1].height);
        expect(boxes[index + 1].x).toBeGreaterThan(boxes[index].x);
      }
      expect(boxes[2].y - boxes[0].y - boxes[0].height).toBe(16);
    } else {
      expect(boxes.map(box => box.x)).toEqual(Array(4).fill(boxes[0].x));
      expect(boxes[1].y - boxes[0].y - boxes[0].height).toBe(16);
    }
  }
  expect(await page.locator('body').innerText()).not.toContain('·');
  await expect(grid.locator('[style]')).toHaveCount(0);
  await grid.screenshot({path: info.outputPath('overview-widgets-light.png')});
  await page.emulateMedia({colorScheme: 'dark'});
  await expect(cards.first()).toHaveCSS('background-color', 'rgb(32, 32, 35)');
  await grid.screenshot({path: info.outputPath('overview-widgets-dark.png')});

  await transfer.click();
  await expect(dialog).toBeVisible();
  await expect(dialog.locator('#network-pairing-title')).toHaveText('本地数据传输');
  await expect(dialog.locator('#network-pairing-kind')).toHaveText('局域网直传');
  await expect(dialog.locator('#network-pairing-address')).toHaveText(lan);
  const qr = dialog.getByRole('img', {name: '扫码选择会话'});
  await expect(qr).toBeVisible();
  await qr.evaluate(image => image.decode());
  await expectNoOverflow(dialog);
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect.poll(() => page.evaluate(() => overviewFixture.calls.pairing)).toEqual([
    {action: 'create', url: lan, purpose: 'history-transfer'}, {action: 'revoke', id: 'live-qr'},
  ]);
  await panel.locator('.entity-row[data-kind="lan"]').getByRole('button', {name: '扫码'}).click();
  await expect(dialog.locator('#network-pairing-title')).toHaveText('扫码连接');
  await expect(dialog.getByRole('img', {name: '扫码登录'})).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect.poll(() => page.evaluate(() => overviewFixture.calls.pairing.slice(2))).toEqual([
    {action: 'create', url: lan}, {action: 'revoke', id: 'live-qr'},
  ]);

  await page.evaluate(() => {
    const {snapshot, accountsValue, accountQuota, push} = overviewFixture;
    const [first, second] = accountQuota.limits[0].windows;
    accountsValue.loginAccount.details = {usage: {...accountQuota, checkedAt: Date.now() / 1000,
      updatedAt: accountQuota.updatedAt + 1, limits: [{id: 'codex', windows: [
        {...first, remainingPercent: 19}, {...second, remainingPercent: 0},
      ]}]}};
    snapshot.runtime.instanceId = 'restart';
    snapshot.preferences.lan = false;
    snapshot.preferences.port = 8788;
    snapshot.urls.unshift('https://new-remote.example.test/');
    snapshot.notificationUrls.unshift('https://new-remote.example.test');
    push();
  });
  await expect(transfer).toBeDisabled();
  await expect(cards.nth(3).locator('.widget-transfer-badge')).toHaveText('待机');
  await expect(cards.nth(3).locator('.transfer-addr')).toBeHidden();
  await expect(meters.first()).toHaveAttribute('value', '19');
  await expect(meters.first()).toHaveCSS('--progress-color', '#FFC53D');
  await expect(meters.last()).toHaveAttribute('value', '0');
  await expect(meters.last()).toHaveCSS('--progress-color', '#F12522');
  await expect(activity.locator('.activity-text')).toHaveText(['远程 HTTPS 入口已就绪', '网关已启动，监听端口 8788', 'iPhone 16 Pro 已登录']);
  await page.evaluate(() => {
    overviewFixture.clients[1].connected = false;
    overviewFixture.pushClients();
  });
  await expect(activity.first()).toContainText('客户端状态已更新');
  await page.evaluate(() => {
    overviewFixture.snapshot.runtime.running = false;
    overviewFixture.push();
  });
  await expect(activity.locator('.activity-text')).toHaveText(['网关已停止', '客户端状态已更新', '远程 HTTPS 入口已就绪']);
  await expect(cards.nth(2).locator('.device-pill.is-idle')).toHaveCount(3);
  await expect(transfer).toBeDisabled();
  await expectNoOverflow(page.locator('html'));

  await devices.first().click();
  await expect(page.locator('[data-tab="devices"]')).toHaveAttribute('aria-current', 'page');
  await page.locator('[data-tab="overview"]').click();
  await cards.nth(1).getByRole('button', {name: '日志'}).click();
  await expect(page.locator('[data-panel="logs"]')).toBeVisible();
  await page.locator('[data-tab="overview"]').click();
  await verifyConsole();
});

test('overview widgets show translated empty states and only read while visible', async ({page, browserName}, info) => {
  await page.clock.install();
  const verifyConsole = await openOverview(page, browserName);
  const grid = page.locator('.widget-grid');
  const transfer = grid.getByRole('button', {name: '传输码'});
  await expect(grid.locator('.quota-empty')).toHaveText('未登录 Codex');
  await expect(grid.locator('.widget-plan')).toBeHidden();
  await expect(grid.locator('.activity-empty')).toHaveText('暂无活动记录');
  await expect(grid.locator('.device-empty')).toHaveText('暂无已连接设备');
  await expect(grid.locator('.widget-device-count')).toHaveText('0 台');
  await expect(grid.locator('progress')).toHaveCount(0);
  await expect(transfer).toBeDisabled();
  await grid.screenshot({path: info.outputPath('overview-widgets-empty.png')});

  await page.locator('[data-tab="network"]').click();
  const reads = () => page.evaluate(() => ({accounts: overviewFixture.calls.accounts, devices: overviewFixture.calls.devices}));
  const before = await reads();
  await page.clock.fastForward(31000);
  expect(await reads()).toEqual(before);
  await page.evaluate(() => {
    overviewFixture.accountsValue.current = {status: 'ready', kind: 'api', name: 'API · test'};
  });
  await page.locator('[data-tab="overview"]').click();
  await expect(grid.locator('.quota-empty')).toHaveText('API 接入模式');
  await expect(grid.locator('progress')).toHaveCount(0);
  await page.locator('[data-set-language="en"]').click();
  await expect(page.locator('#hero-title')).toHaveText('Gateway stopped');
  await expect(grid.locator('h2')).toHaveText(['Account and quota', 'Recent activity', 'Connected devices', 'Local data transfer']);
  await expect(grid.locator('.quota-empty')).toHaveText('API access mode');
  await expect(grid.locator('.activity-empty')).toHaveText('No recent activity');
  await expect(grid.locator('.device-empty')).toHaveText('No connected devices');
  await expect(grid.locator('.widget-transfer-badge')).toHaveText('Standby');
  await expectNoOverflow(page.locator('html'));
  expect(await page.locator('body').innerText()).not.toContain('·');
  expect(await page.evaluate(() => overviewFixture.calls.account)).toEqual([]);
  await grid.locator('#overview-manage-account').click();
  await expect(page.locator('[data-tab="accounts"]')).toHaveAttribute('aria-current', 'page');
  await expect(page.locator('#accounts-content')).toBeVisible();
  await verifyConsole();
});

async function expectLeftNavigation(page, width) {
  const rail = page.locator('.nav-rail');
  expect(await rail.boundingBox()).toMatchObject({x: 0, y: 0, width});
  expect((await page.locator('main').boundingBox()).x).toBeGreaterThanOrEqual(width);
  const network = rail.getByRole('button', {name: '网络访问'});
  await expect(network).toHaveAttribute('title', '网络访问');
  expect((await network.locator('span').boundingBox()).width <= 1).toBe(width === 56);
}

async function expectContentSizedButton(button, padding = 16) {
  const geometry = await button.evaluate(node => {
    const box = node.getBoundingClientRect();
    const content = [...node.children].filter(child => !child.hidden).map(child => child.getBoundingClientRect());
    const parent = node.parentElement.classList.contains('hero-primary-morph')
      ? node.parentElement.getBoundingClientRect() : box;
    return {height: box.height, left: content[0].left - box.left, right: box.right - content.at(-1).right,
      start: box.left - parent.left, end: parent.right - box.right};
  });
  expect(geometry.height).toBe(40);
  expect(geometry.left).toBeCloseTo(padding, 1);
  expect(geometry.right).toBeCloseTo(padding, 1);
  expect(geometry.start).toBeCloseTo(0, 1);
  expect(geometry.end).toBeCloseTo(0, 1);
}

test('the shared gateway bar handles port conflicts, launch and stop across main pages', async ({page, browserName, viewport}, info) => {
  const verifyConsole = await openOverview(page, browserName);
  const panel = page.locator('[data-panel="overview"]');
  const hero = page.locator('main > .top-bar + #hero-card');
  const port = page.locator('#port-dialog');
  const qrButtons = panel.locator('.qr-pill-btn');
  const primary = hero.locator('.hero-primary-morph');
  const stop = hero.locator('#stop');

  await expect(panel.locator(':scope > section')).toHaveCount(2);
  await expect(page.locator('aside [data-tab]')).toHaveCount(6);
  await expect(hero.locator('.hero-actions > #stop + .hero-primary-morph')).toHaveCount(1);
  await expectLeftNavigation(page, viewport.width <= 640 ? 56 : 236);
  await expect(page.locator('style, [style]')).toHaveCount(0);
  await expect(page.locator('meta[http-equiv="Content-Security-Policy"]')).toHaveAttribute('content', /style-src 'self'/);
  expect(await page.locator('body').innerText()).not.toContain('·');
  expect(await page.locator('html').evaluate(node => getComputedStyle(node).backgroundColor)).toBe('rgb(245, 245, 247)');
  await expect(hero).toHaveAttribute('data-state', 'stopped');
  await expect(hero).toHaveCSS('padding', '17px 22px');
  await expect(hero).toHaveCSS('border-radius', '24px');
  await expect(hero.locator('#hero-title')).toHaveCSS('font-size', '20px');
  if (viewport.width > 600) await expect(hero).toHaveCSS('height', '74px');
  await expect(stop).toHaveCSS('display', 'none');
  await expect(hero.locator('.hero-error-row')).toBeHidden();
  await expect(qrButtons.first()).toBeDisabled();
  await expectContentSizedButton(hero.locator('#start'));
  await hero.locator('#start').hover();
  await expect(hero.locator('#start')).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await page.mouse.move(0, 0);
  await page.screenshot({path: info.outputPath('overview-light-stopped.png')});

  for (const tab of ['accounts', 'devices', 'notifications', 'advanced', 'network']) {
    await page.locator('[data-tab="' + tab + '"]').click();
    await expect(hero).toBeInViewport();
    await expect(hero.locator('#start')).toBeEnabled();
    await expect(stop).toHaveCSS('display', 'none');
    await expectNoOverflow(hero);
  }
  const network = page.locator('[data-panel="network"]');
  await hero.locator('#hero-port-chip').click();
  await expect(port).toBeVisible();
  await expect(network).toBeVisible();
  await expect(port.locator('#port')).toHaveValue('8787');
  await page.keyboard.press('Escape');
  await expect(port).toBeHidden();

  await hero.getByRole('button', {name: '启动网关'}).click();
  await expect(hero).toHaveAttribute('data-state', 'error');
  await expect(hero.getByRole('alert')).toHaveText('端口已被占用，请更换监听端口后重试');
  await expect(hero.getByRole('alert')).toHaveCSS('color', 'rgb(198, 50, 34)');
  await expect(hero.locator('#hero-port-chip')).toContainText('冲突');
  await expect(hero.locator('.hero-error-row')).toBeVisible();
  await expect(hero.locator('#hero-dot')).toHaveCSS('background-color', 'rgb(233, 70, 52)');
  await expectNoOverflow(hero);
  await hero.screenshot({path: info.outputPath('gateway-light-conflict.png')});
  await hero.getByRole('button', {name: '更改端口', exact: true}).click();
  await expect(port).toBeVisible();
  await expect(network).toBeVisible();
  await port.locator('#port').fill('8788');
  await port.getByRole('button', {name: '保存'}).click();
  await expect(port).toBeHidden();
  await expect(hero.locator('#hero-port-chip')).toHaveText('端口 8788');

  await page.locator('[data-tab="accounts"]').click();
  await hero.getByRole('button', {name: '启动网关'}).click();
  await expect(hero).toHaveAttribute('data-state', 'starting');
  await expect(hero.locator('#hero-spinner')).toBeVisible();
  await expect(hero.locator('#hero-spinner')).toHaveCSS('animation-name', 'none');
  await expect(hero.locator('#hero-dot')).toHaveCSS('background-color', 'rgb(37, 99, 235)');
  await expect(hero.locator('.hero-error-row')).toBeHidden();
  await expect(stop).toHaveCSS('display', 'none');
  await expectContentSizedButton(hero.locator('#start'));
  await expect(qrButtons.first()).toBeDisabled();
  await page.emulateMedia({reducedMotion: 'no-preference'});
  const transition = await primary.evaluate(async morph => {
    const before = morph.getBoundingClientRect();
    overviewFixture.finishStart();
    const animation = morph.getAnimations().find(item => item.effect.getKeyframes()[0]?.width);
    const widths = animation?.effect.getKeyframes().map(frame => parseFloat(frame.width)) || [];
    const stop = document.getElementById('stop');
    const slide = stop.getAnimations().find(item => item.animationName === 'hero-stop-enter');
    const translations = slide?.effect.getKeyframes().map(frame => new DOMMatrix(frame.transform).m41);
    const during = morph.getBoundingClientRect();
    await animation?.finished;
    const after = morph.getBoundingClientRect();
    return {widths, translations, before: before.width, after: after.width, rightEdges: [before.right, during.right, after.right]};
  });
  expect(transition.translations).toEqual([8, 0]);
  expect(transition.widths).toHaveLength(2);
  expect(transition.widths[0]).toBeCloseTo(transition.before, 1);
  expect(transition.widths[1]).toBeCloseTo(transition.after, 1);
  expect(transition.after).toBeGreaterThan(transition.before);
  for (const edge of transition.rightEdges) expect(edge).toBeCloseTo(transition.rightEdges[0], 1);
  const haloAnimation = () => hero.locator('#hero-dot').evaluate(dot => getComputedStyle(dot, '::after').animationName);
  expect(await haloAnimation()).toBe('dot-breathe');
  await page.emulateMedia({reducedMotion: 'reduce'});
  expect(await haloAnimation()).toBe('none');
  await expect(hero).toHaveAttribute('data-state', 'running');
  await expect(hero.getByRole('heading')).toHaveText('网关运行中');
  await expect(panel).toHaveAttribute('data-gateway-running', 'true');
  await expect(qrButtons.first()).toBeEnabled();
  const buttons = hero.locator('#overview-workbench, #stop');
  expect(await buttons.evaluateAll(nodes => nodes.map(node => getComputedStyle(node).borderRadius))).toEqual(['14px', '14px']);
  await expectContentSizedButton(hero.locator('#overview-workbench'));
  await expectContentSizedButton(stop, 14);
  await stop.hover();
  await expect(stop.locator('.stop-glyph')).toHaveCSS('background-color', 'rgb(233, 70, 52)');
  expect(await hero.locator('.hero-ambient').evaluate(node =>
    ['::before', '::after'].map(layer => getComputedStyle(node, layer).opacity))).toEqual(['1', '1']);
  if (viewport.width > 600) await expect(hero).toHaveCSS('height', '74px');
  else await expectNoOverflow(hero);
  await hero.locator('#overview-workbench').click();
  expect(await page.evaluate(() => overviewFixture.calls.open)).toEqual([remote]);
  await expect(page.locator('[data-tab="accounts"]')).toHaveAttribute('aria-current', 'page');
  await page.locator('[data-tab="overview"]').click();
  await page.locator('[data-set-theme="dark"]').click();
  await expect(page.locator('[data-set-theme="dark"]')).toHaveAttribute('aria-pressed', 'true');
  await page.emulateMedia({colorScheme: 'dark'});
  expect(await page.locator('html').evaluate(node => getComputedStyle(node).backgroundColor)).toBe('rgb(16, 16, 18)');
  expect(await panel.locator(':scope > .ui-card').evaluate(node => [getComputedStyle(node).backgroundColor, getComputedStyle(node).borderWidth])).toEqual(['rgb(32, 32, 35)', '0px']);
  await hero.locator('#overview-workbench').hover();
  await expect(hero.locator('#overview-workbench')).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await page.mouse.move(0, 0);
  await page.screenshot({path: info.outputPath('overview-dark-running.png')});
  await expectNoOverflow(page.locator('html'));
  const positionsAt = async width => {
    await page.setViewportSize({width, height: 640});
    return page.locator('.nav-rail, .top-bar, .hero-card, #overview-workbench').evaluateAll(nodes =>
      nodes.flatMap(node => {
        const {x, y, width, height} = node.getBoundingClientRect();
        return [x, y, width, height];
      }));
  };
  const wider = await positionsAt(841);
  const narrower = await positionsAt(840);
  expect(Math.max(...wider.map((value, i) => Math.abs(value - narrower[i])))).toBeLessThanOrEqual(1.1);
  await page.setViewportSize({width: 820, height: 640});
  await expectLeftNavigation(page, 184);
  await expectNoOverflow(page.locator('html'));
  await page.screenshot({path: info.outputPath('overview-desktop-minimum.png')});
  await page.locator('[data-tab="network"]').click();
  await stop.click();
  await expect(hero).toHaveAttribute('data-state', 'stopped');
  await expect(network).toBeVisible();
  await expect(stop).toHaveCSS('display', 'none');
  await expect(panel).toHaveAttribute('data-gateway-running', 'false');
  await expectContentSizedButton(hero.locator('#start'));
  await expect(qrButtons.first()).toBeDisabled();
  expect(await page.evaluate(() => overviewFixture.calls.themes)).toEqual(['dark']);
  await verifyConsole();
});

test('overview renders live clients and addresses, copies in place and reuses the pairing dialog', async ({page, browserName}, info) => {
  const verifyConsole = await openOverview(page, browserName);
  const panel = page.locator('[data-panel="overview"]');
  const rows = panel.locator('.entity-row');
  const chips = panel.locator('.client-pill');
  const dialog = page.locator('#network-pairing');

  await page.evaluate(() => {
    overviewFixture.snapshot.runtime.running = true;
    overviewFixture.snapshot.runtime.instanceId = 'running';
    overviewFixture.push();
  });
  await expect(chips).toHaveCount(4);
  await expect(chips.nth(1)).toContainText('工作 Codex');
  expect(await page.locator('body').innerText()).not.toContain('·');
  expect(await page.evaluate(() => overviewFixture.calls.clients)).toContain('list');
  const measurements = await chips.first().evaluate(node => [
    node.offsetHeight, node.querySelector('.client-pill-icon').offsetWidth,
    node.querySelector('.client-pill-dot').offsetWidth, getComputedStyle(node.querySelector('.client-pill-dot')).boxShadow,
  ]);
  expect(measurements.slice(0, 3)).toEqual([32, 18, 6]);
  expect(measurements[3]).toContain('0px 0px 0px 3px');
  await expect(chips.last()).toHaveClass(/is-inactive/);
  await expect(panel.getByRole('switch')).toHaveCount(0);
  await expect(rows.locator('.row-title')).toHaveText(['远程 HTTPS', 'Tailscale', '局域网', '本机网页']);
  await expect(rows.locator('.url-host')).toHaveText(['bridge.example.test:8443', 'macbook-pro.tailnet.ts.net', '192.168.1.24:8787', '127.0.0.1:8787']);
  const hostIsHighlighted = await rows.first().locator('.url-copy-btn').evaluate(node => getComputedStyle(node).color !== getComputedStyle(node.querySelector('.url-host')).color);
  expect(hostIsHighlighted).toBe(true);
  const qrBox = await rows.first().locator('.qr-pill-btn').boundingBox();
  const openBox = await rows.last().locator('.open-pill-btn').boundingBox();
  expect(qrBox.height).toBe(34);
  expect(openBox.height).toBe(34);
  expect(Math.abs(qrBox.x + qrBox.width - openBox.x - openBox.width)).toBeLessThan(1);

  const copy = rows.first().locator('.url-copy-btn');
  const url = copy.locator('.url-value');
  await copy.scrollIntoViewIfNeeded();
  const initialUrlBox = await url.boundingBox();
  await copy.click();
  await expect(url).toBeVisible();
  await expect(url).toHaveText(remote);
  expect(await url.boundingBox()).toEqual(initialUrlBox);
  await expect(copy.locator('.url-copied-icon')).toBeVisible();
  await expect(copy.locator('.url-copy-hint')).toHaveCSS('color', 'rgb(32, 131, 104)');
  await expect(rows.first().getByRole('status')).toHaveText('已复制');
  await rows.first().screenshot({path: info.outputPath('overview-address-copied.png')});
  await copy.focus();
  await page.evaluate(({lan}) => {
    overviewFixture.snapshot.urls = overviewFixture.snapshot.urls.map(value => value === lan ? lan.replace('.24:', '.29:') : value);
    overviewFixture.push();
  }, {lan});
  await expect(copy).toHaveClass(/is-copied/);
  await expect(copy).toBeFocused();
  await expect(rows.nth(2).locator('.url-host')).toHaveText('192.168.1.29:8787');
  await expect(copy).not.toHaveClass(/is-copied/, {timeout: 2500});
  await expect(rows.first().getByRole('status')).toBeEmpty();
  expect(await page.evaluate(() => overviewFixture.calls.copy)).toEqual([remote]);
  await expectNoOverflow(page.locator('html'));

  await page.mouse.move(0, 0);
  await page.screenshot({path: info.outputPath('overview-light-running.png')});
  await rows.nth(1).getByRole('button', {name: '扫码'}).click();
  await expect(dialog).toBeVisible();
  const qrImageNode = dialog.getByRole('img', {name: '扫码登录'});
  await expect(qrImageNode).toBeVisible();
  await qrImageNode.evaluate(image => image.decode());
  await expect(dialog.locator('#network-pairing-kind')).toHaveText('Tailscale');
  await expect(dialog.locator('#network-pairing-address')).toHaveText(tailscale);
  await expect(dialog.locator('progress')).toHaveCount(0);
  await expectNoOverflow(dialog);
  await page.screenshot({path: info.outputPath('overview-pairing.png')});
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect.poll(() => page.evaluate(() => overviewFixture.calls.pairing)).toEqual([
    {action: 'create', url: tailscale}, {action: 'revoke', id: 'live-qr'},
  ]);

  await panel.locator('[data-client-id="' + profile + '"]').click();
  await expect(page.locator('[data-tab="accounts"]')).toHaveAttribute('aria-current', 'page');
  await expect(page.locator('#quota-continue-setting')).toBeHidden();
  await page.locator('[data-tab="overview"]').click();
  await panel.locator('[data-client-id="codex"]').click();
  await expect(page.locator('#quota-continue-setting')).toBeVisible();
  await expect.poll(() => page.evaluate(() => overviewFixture.calls.quota.length)).toBeGreaterThan(0);

  await page.locator('[data-tab="overview"]').click();
  await page.evaluate(() => { overviewFixture.clients = []; overviewFixture.pushClients(); });
  await expect(panel.locator('#overview-client-pills')).toHaveText('未接入客户端');
  await page.evaluate(({local, lan, remote}) => {
    overviewFixture.snapshot.urls = [local, lan, remote];
    overviewFixture.push();
  }, {local, lan, remote});
  await expect(rows.locator('.row-title')).toHaveText(['远程 HTTPS', '局域网', '本机网页']);
  await page.evaluate(({local, lan}) => { overviewFixture.snapshot.urls = [local, lan]; overviewFixture.push(); }, {local, lan});
  await expect(rows.locator('.row-title')).toHaveText(['局域网', '本机网页']);
  await expect(panel).not.toContainText('未配置远程访问');
  await page.locator('[data-set-language="en"]').click();
  await expect(panel.getByRole('heading', {name: 'Connection addresses'})).toBeVisible();
  await expect(rows.locator('.row-title')).toHaveText(['LAN', 'Local web']);
  await expectContentSizedButton(page.locator('#overview-workbench'));
  await expectContentSizedButton(page.locator('#stop'), 14);
  await expectNoOverflow(page.locator('html'));
  await panel.locator('[data-jump="network"]').click();
  await expect(page.locator('[data-tab="network"]')).toHaveAttribute('aria-current', 'page');
  await verifyConsole();
});

test('client directory shows phone scope and CLI-only access without duplicating account data', async ({page, browserName}, info) => {
  const finish = await openOverview(page, browserName, {populated: true});
  await page.evaluate(() => {
    for (const client of overviewFixture.clients) {
      for (const entry of client.entries || [client]) entry.configured = true;
    }
    Object.assign(overviewFixture.clients[0].entries[0], {installed:false, cliAvailable:true, connected:false, canQuitDesktop:false});
    Object.assign(overviewFixture.clients[1], {connected:false, setupStatus:'needs-permission', localCliAvailable:true});
  });
  await page.locator('[data-tab="accounts"]').click();
  const list = page.locator('#clients-page');
  await expect(list.locator('tbody tr')).toHaveCount(4);
  await expect(list.locator('#client-scan-status')).toBeHidden();
  await expect(list.locator('th')).toHaveText(['客户端','接入方式','手机接入','连接状态','管理']);
  await expect(list.locator('.connection-sources span')).toHaveText(['Codex CLI','VS Code / CLI','Claude Desktop','Claude Code CLI','DeepSeek Harness']);
  await expect(list.locator('[data-client-id="codex"] [role="status"]')).toHaveText('CLI 可用');
  await expect(list.locator('[data-client-account], progress')).toHaveCount(0);
  expect(await page.evaluate(() => overviewFixture.calls.clients.includes('accounts'))).toBe(false);
  await expect(list).not.toContainText('undefined');
  for (const [width, language, colorScheme] of [[1140,'zh','light'], [820,'en','dark']]) {
    await page.setViewportSize({width, height: 740});
    await page.emulateMedia({colorScheme, reducedMotion: 'reduce'});
    await page.locator('[data-set-theme="' + colorScheme + '"]').click();
    await page.locator('[data-set-language="' + language + '"]').click();
    await expectNoOverflow(list);
    await expectNoOverflow(list.locator('table'));
    const positions = await list.locator('.client-toggle').evaluateAll(nodes => nodes.map(n => n.getBoundingClientRect().x));
    expect(Math.max(...positions) - Math.min(...positions)).toBeLessThan(1);
    expect(await list.locator('button').evaluateAll(nodes => nodes.every(n => n.scrollWidth <= n.clientWidth + 1))).toBe(true);
    await page.screenshot({path: info.outputPath('clients-' + language + '.png')});
  }
  await list.locator('tr[data-client-id="codex"] .connection-actions button').last().click();
  await expect(page.locator('#quota-continue-setting')).toBeVisible();
  const header = page.locator('#client-config-header');
  await expect(header).toContainText('VS Code');
  await expectNoOverflow(header);
  await header.getByRole('button', {name:'Advanced paths'}).click();
  await expect(page.locator('#codex-home')).toBeVisible();
  await page.locator('.client-config-back').click();
  await expect(list).toBeVisible();
  await expect(list.locator('[data-manage-client="codex"]')).toBeFocused();
  await list.locator('[data-manage-client^="codex:"]').click();
  await expect(header.locator('h2')).toHaveText('工作 · Codex');
  await expect(header.getByRole('button', {name:'Advanced paths'})).toHaveCount(0);
  await expect(page.locator('#quota-continue-setting')).toBeHidden();
  await finish();
});

test('each client opens only its own management sections and preserves edits when navigating', async ({page, browserName}) => {
  const finish = await openOverview(page, browserName, {populated:true});
  await page.evaluate(() => {
    overviewFixture.clients.push(
      {id:'zcode', name:'ZCode', installed:true, configured:true, enabled:true, capabilities:{accounts:true}},
      {id:'antigravity', name:'Antigravity', installed:true, configured:true, setupStatus:'history-only', capabilities:{accounts:true, management:true}}
    );
  });
  await page.locator('[data-tab="accounts"]').click();
  const header = page.locator('#client-config-header');
  for (const [id, name, jump, target] of [
    ['claude','Claude Code','Claude Code CLI 接入','#cli-access-claude-content'],
    ['deepseek','DeepSeek','手动绑定','[data-desktop-action="bind-deepseek-plugin"]'],
    ['zcode','ZCode','官方远控','[data-zcode-official]'],
    ['antigravity','Antigravity','聊天与模型','[data-antigravity-management]'],
  ]) {
    const manage = page.locator('[data-manage-client="'+id+'"]');
    await manage.click();
    await expect(header.locator('h2')).toHaveText(name);
    await header.getByRole('button', {name:jump, exact:true}).click();
    await expect(page.locator(target)).toBeVisible();
    if (id === 'deepseek') {
      await header.getByRole('button', {name:'连接诊断'}).click();
      await page.locator('[data-deepseek-home]').fill('/fixture/test');
      await header.getByRole('button', {name:'官方 Web'}).click();
      await expect(page.locator('[data-harness-state]')).toBeVisible();
      await expect(page.locator('[data-deepseek-home]')).toHaveValue('/fixture/test');
    }
    await expectNoOverflow(header);
    await page.locator('.client-config-back').click();
    await expect(manage).toBeFocused();
    await expect(header).toBeHidden();
  }
  await finish();
});
