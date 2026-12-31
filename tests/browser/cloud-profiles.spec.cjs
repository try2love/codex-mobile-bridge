'use strict';
const {test, expect} = require('@playwright/test');
const {readFileSync} = require('node:fs');
const path = require('node:path');
const {qrImage} = require('../../desktop/features/connections/qr.cjs');

const root = path.resolve(__dirname, '../..');
const profileIds = Object.fromEntries(['a', 'b', 'c', 'd'].map(name => [name, name.repeat(64)]));
const officialOrigin = 'https://bridge.apijr.xyz';
const customOrigin = 'https://custom-one.example.test';
const secondCustomOrigin = 'https://custom-two.example.test';
const webOrigins = {
  [officialOrigin]: 'https://web-official.example.test',
  [customOrigin]: 'https://web-custom-one.example.test',
  [secondCustomOrigin]: 'https://web-custom-two.example.test',
};
const styles = [
  'desktop/shell/style.css',
  'desktop/shared/language.css',
  'desktop/shell/layout.css',
  'desktop/shared/controls.css',
  'desktop/features/connections/network.css',
  'web/features/accounts/account.css',
  'web/features/accounts/quota-display.css',
  'web/features/clients/client-lifecycle.css',
  'desktop/shared/tokens.css',
  'desktop/shared/ui.css',
  'desktop/shell/shell.css',
  'desktop/features/overview/overview.css',
];
const scripts = [
  'web/shared/i18n.js',
  'web/shared/dialog-dismiss.js',
  'desktop/features/clients/settings.js',
  'desktop/shell/layout.js',
  'desktop/features/overview/overview.js',
  'desktop/features/connections/cloud.js',
];

function shell(baseURL) {
  return readFileSync(path.join(root, 'desktop/index.html'), 'utf8')
    .replace(/<script\b[^>]*>[\s\S]*?<\/script>/g, '')
    .replace(/<link\b[^>]*>/g, '')
    .replace('</head>', styles.map((_, index) =>
      '<link rel="stylesheet" href="' + baseURL + '/__cloud-profiles/style-' + index + '.css">').join('') + '</head>')
    .replace('</body>', scripts.map((_, index) =>
      '<script src="' + baseURL + '/__cloud-profiles/script-' + index + '.js"></script>').join('') + '</body>');
}

test.beforeEach(async ({page, context, baseURL, request}) => {
  await context.route('**/*', route => {
    if (new URL(route.request().url()).origin === baseURL) return route.continue();
    return route.abort();
  });
  expect(await (await request.get('/__fixture_health')).json())
    .toEqual({fixture: 'cmb-browser-regression'});
  await page.route('**/assets/icon*.png', route => {
    const name = path.basename(new URL(route.request().url()).pathname);
    return route.fulfill({path: path.join(root, 'desktop/assets', name)});
  });
  const qrImages = Object.fromEntries(await Promise.all(
    Object.entries(webOrigins).map(async ([origin, webOrigin]) => [origin, await qrImage(webOrigin)]),
  ));
  await page.addInitScript(({profileIds, officialOrigin, customOrigin, secondCustomOrigin, webOrigins, qrImages}) => {
    const copy = value => JSON.parse(JSON.stringify(value));
    const sharedAccount = '11111111-1111-4111-8111-111111111111';
    const secondAccount = '22222222-2222-4222-8222-222222222222';
    const gateway = '33333333-3333-4333-8333-333333333333';
    const profile = (id, origin, login, account, webAllowed) => ({
      profile_id: id, configured: true, enabled: true, origin, login,
      account_id: account, gateway_id: gateway, connection_generation: 1,
      runtime: {state: 'connected'}, bindings: [],
      entitlement: {required: origin === officialOrigin, active: true, server_time: '2026-12-01T00:00:00Z',
        expires_at: origin === officialOrigin ? '2027-01-05T08:41:35Z' : null},
      web_access: {allowed: webAllowed, revision: 2, error: ''},
    });
    window.cloudProfiles = [
      profile(profileIds.a, officialOrigin, 'official-alpha@example.test', sharedAccount, false),
      profile(profileIds.b, officialOrigin, 'official-beta@example.test', secondAccount, true),
      profile(profileIds.c, customOrigin, 'selfhost-one', sharedAccount, true),
      profile(profileIds.d, secondCustomOrigin, 'selfhost-two', sharedAccount, true),
    ];
    window.cloudDevices = Object.fromEntries(window.cloudProfiles.map(item => [
      item.profile_id,
      [{binding_id: 'same-binding', device_name: item.login + ' phone', trusted: true,
        allowed: true, remote_status: 'active', online: true, remote_revision: 4,
        safety_code: '12345678 ABCDEF90 12345678 ABCDEF90'}],
    ]));
    window.cloudCalls = [];
    window.cloudCopied = [];
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true, value: {writeText: async origin => window.cloudCopied.push(origin)},
    });
    window.cloudGeneration = 1;
    window.cloudOpened = [];
    window.cloudDelay = null;
    window.cloudPending = null;
    window.cloudError = null;
    window.cloudAggregate = () => ({
      configured: false, enabled: window.cloudProfiles.some(item => item.enabled),
      runtime: {state: 'stopped'}, profiles: copy(window.cloudProfiles),
      profiles_generation: window.cloudGeneration,
    });
    window.cloudTick = () => window.CloudPanel.directoryChanged();
    window.cloudPairingImage = qrImages[officialOrigin];
    window.settingsSubmissions = 0;
    document.addEventListener('submit', event => {
      if (event.target.id !== 'settings') return;
      event.preventDefault(); window.settingsSubmissions++;
    });
    window.confirm = () => false;
    window.bridgeDesktop = {
      cloudStatus: async () => window.cloudAggregate(),
      open: async target => { window.cloudOpened.push(target); },
      // The desktop IPC accepts gateway snapshot URLs only, not cloud service origins.
      copy: async target => { throw Error('unavailable address'); },
      cloud: async payload => {
        window.cloudCalls.push(copy(payload));
        const matches = filter => filter && Object.entries(filter).every(([key, value]) => payload[key] === value);
        if (matches(window.cloudDelay)) {
          return new Promise((resolve, reject) => { window.cloudPending = {payload: copy(payload), resolve, reject}; });
        }
        if (matches(window.cloudError)) throw Error('Cloud service: network_or_certificate_error');
        const current = window.cloudProfiles.find(item => item.profile_id === payload.profile_id);
        if (payload.action === 'capabilities') {
          return {mode: payload.origin === officialOrigin ? 'hosted' : 'selfhost',
            email_verification_methods: ['code'], registration_flow: 'email_code_password',
            web_client: {enabled: true, origin: webOrigins[payload.origin]},
            web_address_qr_image: qrImages[payload.origin]};
        }
        if (payload.action === 'status') return payload.profile_id ?
          copy({...current, profiles_generation: window.cloudGeneration}) : window.cloudAggregate();
        if (payload.action === 'entitlement') return copy({...current.entitlement,
          profile_id: current.profile_id, connection_generation: current.connection_generation});
        if (payload.action === 'set-enabled') {
          current.enabled = payload.enabled;
          window.cloudGeneration++;
          current.connection_generation = window.cloudGeneration;
          current.runtime = {state: payload.enabled ? 'connected' : 'disabled'};
          return copy({...current, profiles_generation: window.cloudGeneration});
        }
        if (payload.action === 'devices') return {origin:current.origin,account_id:current.account_id,gateway_id:current.gateway_id,connection_generation:current.connection_generation,devices: copy(window.cloudDevices[payload.profile_id])};
        if (payload.action === 'web-access') {
          current.web_access = {allowed: payload.allowed, revision: payload.expected_revision + 1, error: ''};
          return copy({...current, profiles_generation: window.cloudGeneration});
        }
        if (payload.action === 'access') {
          const device = window.cloudDevices[payload.profile_id].find(item => item.binding_id === payload.binding_id);
          device.allowed = payload.allowed;
          device.remote_status = payload.allowed ? 'active' : 'disabled';
          device.remote_revision++;
          return {remote_access_confirmed: true, access_error: '', allowed: payload.allowed};
        }
        if (payload.action === 'open-web') { window.cloudOpened.push(copy(payload)); return {}; }
        if (payload.action === 'logout') {
          window.cloudProfiles = window.cloudProfiles.filter(item => item.profile_id !== payload.profile_id);
          window.cloudGeneration++;
          return {configured: false, profile_id: payload.profile_id, remote_logout_confirmed: true,
            profiles_generation: window.cloudGeneration};
        }
        if (payload.action === 'login') {
          const added = profile('e'.repeat(64), payload.origin, payload.login,
            '44444444-4444-4444-8444-444444444444', false);
          window.cloudProfiles.push(added);
          window.cloudDevices[added.profile_id] = [];
          window.cloudGeneration++;
          added.connection_generation = window.cloudGeneration;
          return copy({...added, profiles_generation: window.cloudGeneration});
        }
        throw Error('Unexpected synthetic cloud action ' + payload.action);
      },
    };
  }, {profileIds, officialOrigin, customOrigin, secondCustomOrigin, webOrigins, qrImages});
  for (const [index, file] of styles.entries()) {
    const url = baseURL + '/__cloud-profiles/style-' + index + '.css';
    await page.route(url, route => route.fulfill({path: path.join(root, file), contentType: 'text/css'}));
  }
  for (const [index, file] of scripts.entries()) {
    const url = baseURL + '/__cloud-profiles/script-' + index + '.js';
    await page.route(url, route => route.fulfill({path: path.join(root, file), contentType: 'application/javascript'}));
  }
  await page.route(baseURL + '/__cloud-profiles/shell.html', route =>
    route.fulfill({body: shell(baseURL), contentType: 'text/html'}));
  await page.goto('/__cloud-profiles/shell.html');
  await page.evaluate(() => {
    BridgeI18n.setLanguage('en');
    BridgeI18n.apply();
    document.querySelectorAll('[data-panel]').forEach(node => { node.hidden = node.dataset.panel !== 'network'; });
    document.querySelectorAll('[data-tab]').forEach(node => node.classList.toggle('active', node.dataset.tab === 'network'));
    GatewayLayout.tab('network');
    document.getElementById('page-title').textContent = BridgeI18n.t('网络访问');
    document.body.dataset.activeTab = 'network';
    window.CloudPanel.update(window.cloudAggregate());
  });
  await expect(page.locator('[data-cloud-profile]')).toHaveCount(4);
  await expect(page.locator('#cloud-addresses .entity-row')).toHaveCount(3);
  await expect(page.locator('[data-cloud-open-login]')).toBeVisible();
  await page.evaluate(() => { window.cloudCalls = []; });
});

const row = (page, id) => page.locator('[data-cloud-profile="' + id + '"]');
const toggle = (page, id) => page.locator('[data-cloud-profile-enabled="' + id + '"]');
const address = (page, origin) => page.locator('#cloud-addresses .entity-row').filter({
  has: page.getByText('Web cloud address ' + new URL(origin).host, {exact: true}),
});

async function showPanel(page, name) {
  await page.evaluate(name => {
    document.querySelectorAll('[data-panel]').forEach(node => { node.hidden = node.dataset.panel !== name; });
    document.querySelectorAll('[data-tab]').forEach(node => node.classList.toggle('active', node.dataset.tab === name));
    GatewayLayout.tab(name);
    document.getElementById('page-title').textContent = BridgeI18n.t(name === 'overview' ? '概览' : '网络访问');
    document.body.dataset.activeTab = name;
    window.scrollTo(0, 0);
  }, name);
}

async function openProfile(page, id) {
  await page.locator('[data-cloud-profile-settings="' + id + '"]').click();
  await expect(page.locator('#cloud-profile-settings')).toBeVisible();
}

async function closeProfile(page) {
  await page.locator('[data-cloud-close-profile]').click();
  await expect(page.locator('#cloud-profile-settings')).toBeHidden();
}

async function calls(page, action) {
  return page.evaluate(action => window.cloudCalls.filter(item => item.action === action), action);
}

test('denied connections can sign in again on the same server without deleting the profile',async({page})=>{
  await page.evaluate(()=>{
    window.cloudProfiles[2].runtime={state:'unavailable',code:'access_denied'};
    window.cloudProfiles[3].runtime={state:'unavailable',code:'connection_failed'};
    window.CloudPanel.update(window.cloudAggregate());
  });
  const renew=page.locator('[data-cloud-reauth]:visible');
  await expect(renew).toHaveCount(1);
  await openProfile(page,profileIds.c);
  await expect(page.locator('[data-cloud-profile-reauth]')).toBeVisible();
  await expect(page.locator('[data-cloud-refresh-entitlement]')).toBeHidden();
  expect(await calls(page,'entitlement')).toEqual([]);
  expect(await calls(page,'devices')).toEqual([]);
  await page.locator('[data-cloud-profile-reauth]').click();
  await expect(page.locator('[data-cloud-login]')).toHaveValue('selfhost-one');
  await page.locator('[data-cloud-close-login]').click();
  await renew.click();
  await expect(page.locator('[data-cloud-server]')).toHaveValue('custom');
  await expect(page.locator('[data-cloud-origin]')).toHaveValue(customOrigin);
  await expect(page.locator('[data-cloud-login]')).toHaveValue('selfhost-one');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await page.locator('[data-cloud-close-login]').click();
  await page.locator('[data-cloud-open-login]').click();
  await expect(page.locator('[data-cloud-login]')).toHaveValue('');
  expect(await calls(page,'logout')).toEqual([]);
  expect(await calls(page,'login')).toEqual([]);
});

test('a new verified phone waits for the current dialog and pairs from overview without a permission write', async ({page}, info) => {
  await showPanel(page, 'overview');
  await page.evaluate(async () => {
    const gateway = {dataDir: '/synthetic', runtime: {running: true, instanceId: 'gateway'}};
    await window.CloudPanel.refreshStatus(gateway);
    BridgeI18n.setLanguage('zh');
    const dialog = document.createElement('dialog');
    dialog.id = 'unrelated-dialog';
    document.body.append(dialog);
    dialog.showModal();
    const current = window.cloudProfiles[2];
    const now = Date.now();
    current.pairing_requests = [{binding_id: 'new-phone', requested_at_ms: now, expires_at_ms: now + 600000}];
    window.cloudDevices[current.profile_id].push({
      binding_id: 'new-phone', device_name: 'iPhone', remote_status: 'pending',
      proof_verified: true, pairing_image: window.cloudPairingImage, pairing_code: 'synthetic-only',
      safety_code: 'ABCD 12345678',
    });
    await window.CloudPanel.refreshStatus(gateway, true);
  });
  const dialog = page.locator('#cloud-device-settings');
  await expect(dialog).not.toBeVisible();
  expect(await calls(page, 'devices')).toEqual([]);
  await page.evaluate(() => document.querySelector('#unrelated-dialog').close());
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText('iPhone 想要配对此电脑');
  await expect(dialog).toContainText('selfhost-one');
  await expect(dialog).toContainText(customOrigin);
  await expect(dialog.locator('[data-cloud-close-device]')).toHaveText('稍后');
  await expect(dialog.locator('[data-cloud-pairing-image]')).toBeVisible();
  await expect(dialog.locator('[data-cloud-copy-pairing]')).toBeVisible();
  await expect(dialog.locator('[data-cloud-delete]')).toBeHidden();
  expect((await calls(page, 'devices')).map(item => item.profile_id)).toEqual([profileIds.c]);
  await dialog.screenshot({path: info.outputPath('new-phone.png')});
  await page.evaluate(async () => {
    const current = window.cloudProfiles[2];
    const phone = window.cloudDevices[current.profile_id].at(-1);
    Object.assign(phone, {scan_verified: true, pairing_in_progress: true});
    await window.cloudTick();
  });
  await expect(dialog.locator('[data-cloud-pairing-image]')).toBeHidden();
  await page.evaluate(async () => {
    const current = window.cloudProfiles[2];
    Object.assign(window.cloudDevices[current.profile_id].at(-1), {remote_status: 'active', allowed: true, trusted: true});
    await window.cloudTick();
  });
  await expect(dialog.locator('[data-cloud-device-done]')).toBeFocused();
  await expect(dialog.locator('[data-cloud-delete]')).toBeHidden();
  await dialog.screenshot({path: info.outputPath('paired-phone.png')});
  await dialog.locator('[data-cloud-device-done]').click();
  await expect(dialog).toBeHidden();
  await page.evaluate(() => window.CloudPanel.update(window.cloudAggregate(), '/synthetic'));
  await expect(dialog).toBeHidden();
  expect(await calls(page, 'access')).toEqual([]);
  expect(await calls(page, 'delete-device')).toEqual([]);
});

test('saved profiles keep same-origin accounts and repeated selfhost UUIDs independent', async ({page}) => {
  await expect(row(page, profileIds.a)).toContainText('official-alpha@example.test');
  await expect(row(page, profileIds.b)).toContainText('official-beta@example.test');
  await expect(row(page, profileIds.c)).toContainText(customOrigin);
  await expect(row(page, profileIds.d)).toContainText(secondCustomOrigin);
  await toggle(page, profileIds.a).uncheck();
  await expect(toggle(page, profileIds.a)).not.toBeChecked();
  for (const id of [profileIds.b, profileIds.c, profileIds.d]) {
    await expect(toggle(page, id)).toBeChecked();
    await expect(toggle(page, id)).toBeEnabled();
  }
  await toggle(page, profileIds.a).check();
  expect(await calls(page, 'set-enabled')).toEqual([
    {action: 'set-enabled', profile_id: profileIds.a, enabled: false},
    {action: 'set-enabled', profile_id: profileIds.a, enabled: true},
  ]);
  for (const id of Object.values(profileIds)) {
    await openProfile(page, id);
    const current = await page.evaluate(id => window.cloudProfiles.find(item => item.profile_id === id), id);
    await expect(page.locator('[data-cloud-profile-title]')).toHaveText(current.login);
    await expect(page.locator('[data-cloud-profile-origin]')).toHaveText(current.origin);
    await expect(page.locator('[data-cloud-device="same-binding"]')).toContainText(current.login + ' phone');
    await closeProfile(page);
  }
  expect((await calls(page, 'devices')).map(item => item.profile_id)).toEqual(Object.values(profileIds));
});

test('the add-service form retains edited fields during status and language updates and adds a fifth account', async ({page}) => {
  const beforeLogin = await page.evaluate(() => window.cloudAggregate());
  await page.locator('[data-cloud-open-login]').click();
  await expect(page.locator('#cloud-login-dialog')).toBeVisible();
  await page.locator('[data-cloud-server]').selectOption('custom');
  await page.locator('[data-cloud-origin]').fill(customOrigin);
  await page.locator('[data-cloud-login]').fill('additional-user');
  await page.locator('[data-cloud-password]').fill('synthetic-password-for-fixture');
  await page.evaluate(() => {
    window.CloudPanel.update(window.cloudAggregate());
    BridgeI18n.setLanguage('zh');
  });
  await expect(page.locator('[data-cloud-origin]')).toHaveValue(customOrigin);
  await expect(page.locator('[data-cloud-login]')).toHaveValue('additional-user');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('synthetic-password-for-fixture');
  await page.locator('[data-cloud-auth-submit]').click();
  await expect(page.locator('#cloud-login-dialog')).toBeHidden();
  await expect(page.locator('[data-cloud-profile]')).toHaveCount(5);
  await expect(page.locator('[data-cloud-open-login]')).toBeVisible();
  await page.evaluate(() => window.CloudPanel.update(window.cloudAggregate()));
  await expect(page.locator('[data-cloud-profile]')).toHaveCount(5);
  await expect(row(page, 'e'.repeat(64))).toContainText('additional-user');
  await page.evaluate(previous => window.CloudPanel.update(previous), beforeLogin);
  await expect(page.locator('[data-cloud-profile]')).toHaveCount(5);
  await expect(row(page, 'e'.repeat(64))).toContainText('additional-user');
  await expect(page.locator('[data-cloud-result]')).toBeVisible();
  await expect(page.locator('[data-cloud-result]')).not.toBeEmpty();
  expect(await calls(page, 'login')).toEqual([{
    action: 'login', origin: customOrigin, login: 'additional-user', password: 'synthetic-password-for-fixture',
  }]);
  expect(await page.evaluate(() => window.settingsSubmissions)).toBe(0);
});

test('web and device permission actions use the profile selected by its gear', async ({page}) => {
  for (const id of [profileIds.b, profileIds.c, profileIds.d]) {
    await openProfile(page, id);
    const current = await page.evaluate(id => window.cloudProfiles.find(item => item.profile_id === id), id);
    const previous = await page.evaluate(() => window.cloudAggregate());
    await page.locator('[data-cloud-web-allow]').uncheck();
    await expect(page.locator('[data-cloud-web-allow]')).not.toBeChecked();
    expect(await page.evaluate(() => window.cloudGeneration)).toBe(previous.profiles_generation);
    await page.evaluate(previous => window.CloudPanel.update(previous), previous);
    await expect(page.locator('[data-cloud-web-allow]')).not.toBeChecked();
    await expect(page.locator('[data-cloud-profile-result]')).toBeVisible();
    await expect(page.locator('[data-cloud-profile-result]')).not.toBeEmpty();
    await page.locator('[data-cloud-allow="same-binding"]').uncheck();
    await expect(page.locator('[data-cloud-allow="same-binding"]')).not.toBeChecked();
    const webCall = (await calls(page, 'web-access')).at(-1);
    expect(webCall).toEqual({
      action: 'web-access', profile_id: id, origin: current.origin, account_id: current.account_id,
      gateway_id: current.gateway_id, allowed: false, expected_revision: 2,
    });
    expect((await calls(page, 'access')).at(-1)).toEqual({
      action: 'access', profile_id: id, binding_id: 'same-binding', allowed: false, expected_revision: 4,
    });
    await page.locator('[data-cloud-device-settings="same-binding"]').click();
    await expect(page.locator('#cloud-device-settings')).toBeVisible();
    await expect(page.locator('[data-cloud-device-title]')).toContainText(current.login + ' phone');
    await page.locator('[data-cloud-close-device]').click();
    await closeProfile(page);
  }
  expect(await page.evaluate(() => window.cloudDevices[window.cloudProfiles[0].profile_id][0].allowed)).toBe(true);
  await openProfile(page, profileIds.c);
  await page.locator('[data-cloud-action="logout"]').click();
  await expect(row(page, profileIds.c)).toHaveCount(0);
  await expect(row(page, profileIds.a)).toBeVisible();
  await expect(row(page, profileIds.d)).toBeVisible();
  await expect(page.locator('[data-cloud-result]')).toBeVisible();
  await expect(page.locator('[data-cloud-result]')).toHaveText('Signed out of the cloud account.');
  expect(await calls(page, 'logout')).toEqual([{action: 'logout', profile_id: profileIds.c}]);
});

test('late device data stays outside a different account dialog', async ({page}) => {
  await page.evaluate(id => { window.cloudDelay = {action: 'devices', profile_id: id}; }, profileIds.a);
  await openProfile(page, profileIds.a);
  await expect.poll(() => page.evaluate(() => window.cloudPending?.payload.action)).toBe('devices');
  await closeProfile(page);
  await openProfile(page, profileIds.b);
  await page.evaluate(() => {
    window.cloudDelay = null;
    const current = window.cloudProfiles.find(item => item.profile_id === window.cloudPending.payload.profile_id);
    window.cloudPending.resolve({...current, devices: [{binding_id: 'same-binding', device_name: 'Late alpha phone',
      trusted: true, allowed: true, remote_status: 'active'}]});
  });
  await expect(page.locator('[data-cloud-profile-title]')).toHaveText('official-beta@example.test');
  await expect(page.locator('[data-cloud-devices]')).not.toContainText('Late alpha phone');
  await page.evaluate(() => window.cloudTick());
  await expect(page.locator('[data-cloud-device="same-binding"]')).toContainText('official-beta@example.test phone');
});

test('late disable receipts and rejected switches preserve newer and unrelated profiles', async ({page}) => {
  await page.evaluate(id => { window.cloudDelay = {action: 'set-enabled', profile_id: id}; }, profileIds.a);
  await toggle(page, profileIds.a).click();
  await expect(toggle(page, profileIds.a)).toBeDisabled();
  await expect(toggle(page, profileIds.b)).toBeEnabled();
  await page.evaluate(id => {
    const profile = window.cloudProfiles.find(item => item.profile_id === id);
    const older = {...profile, enabled: false, connection_generation: 2};
    profile.connection_generation = 3;
    window.CloudPanel.update(window.cloudAggregate());
    window.cloudDelay = null;
    window.cloudPending.resolve(older);
  }, profileIds.a);
  await expect(toggle(page, profileIds.a)).toBeEnabled();
  await expect(toggle(page, profileIds.a)).toBeChecked();
  await page.evaluate(id => { window.cloudError = {action: 'set-enabled', profile_id: id}; }, profileIds.c);
  await toggle(page, profileIds.c).click();
  await expect(toggle(page, profileIds.c)).toBeEnabled();
  await expect(toggle(page, profileIds.c)).toBeChecked();
  await expect(row(page, profileIds.c)).toContainText('network_or_certificate_error');
  await expect(toggle(page, profileIds.b)).toBeEnabled();
  expect(await calls(page, 'set-enabled')).toHaveLength(2);
});

test('the disabled profile displays the new server expiry without enabling a connection', async ({page}) => {
  await toggle(page, profileIds.a).uncheck();
  await page.evaluate(id => {
    const profile = window.cloudProfiles.find(item => item.profile_id === id);
    profile.web_access = {allowed: false, revision: 0, error: 'web_access_unavailable'};
    window.CloudPanel.update(window.cloudAggregate());
    profile.entitlement.server_time = '2026-12-31T05:00:00Z';
    profile.entitlement.expires_at = '2035-03-24T08:41:35Z';
    BridgeI18n.setLanguage('zh');
    window.cloudCalls = [];
  }, profileIds.a);
  await openProfile(page, profileIds.a);
  await expect(page.locator('[data-cloud-entitlement]')).toContainText('2035');
  await expect(page.locator('[data-cloud-state]')).toContainText('本机云连接已关闭');
  await expect(page.locator('[data-cloud-web-state]')).toBeHidden();
  await expect(page.locator('[data-cloud-web-allow]')).toBeDisabled();
  await expect(page.locator('[data-cloud-refresh-entitlement]')).toHaveText('刷新有效期');
  await expect(toggle(page, profileIds.a)).not.toBeChecked();
  expect(await page.evaluate(() => window.cloudCalls)).toEqual([{action: 'entitlement', profile_id: profileIds.a}]);
});

test('a disabled account keeps its management dialog without polling devices', async ({page}) => {
  const beforeDisable = await page.evaluate(() => window.cloudAggregate());
  await toggle(page, profileIds.c).uncheck();
  await page.evaluate(previous => window.CloudPanel.update(previous), beforeDisable);
  await expect(toggle(page, profileIds.c)).not.toBeChecked();
  await page.evaluate(() => { window.cloudCalls = []; });
  await openProfile(page, profileIds.c);
  await expect(page.locator('[data-cloud-profile-title]')).toHaveText('selfhost-one');
  await expect(page.locator('[data-cloud-web-allow]')).toBeDisabled();
  await expect(page.locator('[data-cloud-action="logout"]')).toBeVisible();
  await page.evaluate(() => window.cloudTick());
  expect(await calls(page, 'devices')).toEqual([]);
  await closeProfile(page);
  await showPanel(page, 'overview');
  await expect(address(page, customOrigin)).toHaveCount(0);
  await expect(address(page, officialOrigin)).toBeVisible();
  await expect(address(page, secondCustomOrigin)).toBeVisible();
});

test('older aggregate snapshots cannot restore a removed profile or leak a pending receipt across gateway directories', async ({page}) => {
  const beforeLogout = await page.evaluate(() => window.cloudAggregate());
  await openProfile(page, profileIds.c);
  await page.locator('[data-cloud-action="logout"]').click();
  await expect(row(page, profileIds.c)).toHaveCount(0);
  await page.evaluate(previous => window.CloudPanel.update(previous), beforeLogout);
  await expect(row(page, profileIds.c)).toHaveCount(0);
  await page.evaluate(id => {
    window.cloudGeneration = 9;
    window.CloudPanel.update(window.cloudAggregate(), 'first-fixture-gateway');
    window.cloudDelay = {action: 'set-enabled', profile_id: id};
  }, profileIds.a);
  await toggle(page, profileIds.a).click();
  await expect(toggle(page, profileIds.a)).toBeDisabled();
  await page.evaluate(({a, b}) => {
    const oldProfile = window.cloudProfiles.find(item => item.profile_id === a);
    window.cloudProfiles = window.cloudProfiles.filter(item => [a, b].includes(item.profile_id));
    window.cloudGeneration = 1;
    window.CloudPanel.update(window.cloudAggregate(), 'second-fixture-gateway');
    window.cloudPending.resolve({...oldProfile, enabled: false, connection_generation: 10, profiles_generation: 10});
  }, profileIds);
  await expect(toggle(page, profileIds.a)).toBeEnabled();
  await expect(toggle(page, profileIds.a)).toBeChecked();
  await page.evaluate(id => {
    window.cloudProfiles = window.cloudProfiles.filter(item => item.profile_id === id);
    window.cloudGeneration = 2;
    window.CloudPanel.update(window.cloudAggregate(), 'second-fixture-gateway');
  }, profileIds.b);
  await expect(page.locator('[data-cloud-profile]')).toHaveCount(1);
  await expect(row(page, profileIds.b)).toBeVisible();
});

test('network access keeps web actions in account settings and overview keeps eligible services', async ({page}) => {
  await openProfile(page, profileIds.a);
  await page.locator('[data-cloud-web-allow]').check();
  await expect(page.locator('[data-cloud-web-allow]')).toBeChecked();
  await page.locator('[data-cloud-web-allow]').uncheck();
  await expect(page.locator('[data-cloud-web-allow]')).not.toBeChecked();
  await closeProfile(page);
  await toggle(page, profileIds.a).uncheck();
  await expect(page.locator('#cloud-account')).not.toContainText(webOrigins[officialOrigin]);
  await openProfile(page, profileIds.b);
  const account = page.locator('#cloud-profile-settings');
  await expect(account.locator('[data-cloud-web-address]')).toHaveText(webOrigins[officialOrigin]);
  await page.evaluate(() => {
    window.feedback = () => {};
  });
  await account.locator('[data-cloud-copy-web]').click();
  expect(await page.evaluate(() => window.cloudCopied)).toEqual([webOrigins[officialOrigin]]);
  await account.locator('[data-cloud-web-address]').click();
  expect((await calls(page, 'open-web')).at(-1).profile_id).toBe(profileIds.b);
  const scan = account.locator('[data-cloud-open-web-qr]');
  await scan.click();
  const dialog = page.locator('#cloud-web-qr-dialog');
  await expect(dialog).toHaveAccessibleDescription(webOrigins[officialOrigin]);
  await expect(dialog.locator('img')).toHaveAttribute('src', await qrImage(webOrigins[officialOrigin]));
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(scan).toBeFocused();
  await closeProfile(page);

  await showPanel(page, 'overview');
  await expect(page.locator('#cloud-addresses .entity-row')).toHaveCount(3);
  for (const [origin, webOrigin] of Object.entries(webOrigins)) {
    await expect(address(page, origin)).toBeVisible();
    await expect(address(page, origin).locator('.url-value')).toHaveText(webOrigin);
  }
  await address(page, officialOrigin).locator('.ghost-icon-btn').click();
  const opened = (await calls(page, 'open-web')).at(-1);
  expect(opened.profile_id).toBe(profileIds.b);
  expect(opened.account_id).toBe('22222222-2222-4222-8222-222222222222');
  expect(opened.web_origin).toBe(webOrigins[officialOrigin]);
  expect(opened.origin).toBe(officialOrigin);
});

test('overview uses a shared row per web service with the authorized profile for each domain', async ({page}) => {
  await page.evaluate(() => {
    window.cloudOverviewViolations = [];
    document.addEventListener('securitypolicyviolation', event => window.cloudOverviewViolations.push(event.violatedDirective));
  });
  await showPanel(page, 'overview');
  const list = page.locator('#cloud-addresses');
  const rows = list.locator('.entity-row[data-kind="cloud"]');
  await expect(rows).toHaveCount(3);
  for (const [server, origin] of Object.entries(webOrigins)) {
    const title = 'Web cloud address ' + new URL(server).host;
    const row = rows.filter({has: page.locator('.row-title', {hasText: title})});
    await expect(row.locator('.row-title')).toHaveText(title);
    await expect(row.locator('.tile-cloud')).toBeVisible();
    await expect(row.locator('.url-value')).toHaveText(origin);
    await row.locator('.url-copy-btn').click();
    await expect(row.locator('.url-copy-btn')).toHaveClass(/is-copied/);
    await row.getByRole('button', {name: 'Open ' + title}).click();
    await row.getByRole('button', {name: 'Scan', exact: true}).click();
    const dialog = page.getByRole('dialog', {name: 'Web cloud QR code'});
    await expect(dialog).toHaveAccessibleDescription(origin);
    await dialog.locator('img').evaluate(image => image.decode());
    await expect(dialog.locator('img')).toHaveAttribute('src', await qrImage(origin));
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
  }
  const opened = await calls(page, 'open-web');
  expect(opened.map(item => [item.origin, item.profile_id, item.web_origin])).toEqual(
    Object.entries(webOrigins).map(([service, origin], index) => [service, [profileIds.b, profileIds.c, profileIds.d][index], origin]),
  );
  expect(await page.evaluate(() => window.cloudCopied)).toEqual(Object.values(webOrigins));
  await expect(list).not.toContainText('·');
  expect(await list.evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
  expect(await page.evaluate(() => window.cloudOverviewViolations)).toEqual([]);
  await page.evaluate(() => {
    window.cloudProfiles.forEach(profile => { profile.enabled = false; });
    window.CloudPanel.update(window.cloudAggregate());
  });
  await expect(list).toBeEmpty();
  await expect(list).toBeHidden();
});

test('a late service address cannot restore a disabled web entry', async ({page}) => {
  await page.evaluate(({id, origin}) => {
    const profile = window.cloudProfiles.find(item => item.profile_id === id);
    profile.web_access.allowed = false;
    profile.web_access.revision++;
    window.CloudPanel.update(window.cloudAggregate());
    window.cloudDelay = {action: 'capabilities', origin};
    profile.web_access.allowed = true;
    profile.web_access.revision++;
    window.CloudPanel.update(window.cloudAggregate());
  }, {id: profileIds.c, origin: customOrigin});
  await expect.poll(() => page.evaluate(() => window.cloudPending?.payload.action)).toBe('capabilities');
  await page.evaluate(id => {
    const profile = window.cloudProfiles.find(item => item.profile_id === id);
    profile.web_access.allowed = false;
    profile.web_access.revision++;
    window.CloudPanel.update(window.cloudAggregate());
    window.cloudDelay = null;
    window.cloudPending.resolve({web_client: {enabled: true, origin: 'https://late-address.example.test'}});
  }, profileIds.c);
  await showPanel(page, 'overview');
  await expect(address(page, customOrigin)).toHaveCount(0);
  await expect(address(page, officialOrigin)).toBeVisible();
  await expect(address(page, secondCustomOrigin)).toBeVisible();
  await expect(page.locator('#cloud-addresses')).not.toContainText('late-address.example.test');
});

test('profile list, account settings and web addresses render in Chinese and English with light and dark colors', async ({page}, info) => {
  for (const locale of ['zh', 'en']) {
    for (const theme of ['light', 'dark']) {
      await page.emulateMedia({colorScheme: theme});
      await page.evaluate(locale => {
        BridgeI18n.setLanguage(locale);
        BridgeI18n.apply();
      }, locale);
      await showPanel(page, 'network');
      await expect(page.locator('[data-cloud-profile]')).toHaveCount(4);
      await page.screenshot({path: info.outputPath('profiles-' + locale + '-' + theme + '.png')});
      await openProfile(page, profileIds.c);
      await expect(page.locator('[data-cloud-device="same-binding"]')).toBeVisible();
      const layout = await page.locator('#cloud-profile-settings').evaluate(dialog => {
        const box = dialog.getBoundingClientRect();
        return {left: box.left, right: box.right, width: window.innerWidth,
          overflow: dialog.scrollWidth > dialog.clientWidth};
      });
      expect(layout.left).toBeGreaterThanOrEqual(0);
      expect(layout.right).toBeLessThanOrEqual(layout.width);
      expect(layout.overflow).toBe(false);
      await page.screenshot({path: info.outputPath('profile-dialog-' + locale + '-' + theme + '.png')});
      await closeProfile(page);
      await showPanel(page, 'overview');
      await expect(page.locator('#cloud-addresses .entity-row')).toHaveCount(3);
      await page.locator('#cloud-addresses').screenshot({
        path: info.outputPath('profile-addresses-' + locale + '-' + theme + '.png'),
      });
    }
  }
  if (info.project.name.endsWith('-narrow')) {
    await page.setViewportSize({width: 820, height: 640});
    for (const locale of ['zh', 'en']) {
      for (const theme of ['light', 'dark']) {
        await page.emulateMedia({colorScheme: theme});
        await page.evaluate(locale => {
          BridgeI18n.setLanguage(locale); BridgeI18n.apply();
        }, locale);
        await showPanel(page, 'network');
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
        expect(overflow).toBe(false);
        await page.screenshot({path: info.outputPath('supported-minimum-profiles-' + locale + '-' + theme + '.png')});
        await openProfile(page, profileIds.c);
        await expect(page.locator('[data-cloud-device="same-binding"]')).toBeVisible();
        await page.screenshot({path: info.outputPath('supported-minimum-dialog-' + locale + '-' + theme + '.png')});
        await closeProfile(page);
        await showPanel(page, 'overview');
        await page.locator('#cloud-addresses').screenshot({
          path: info.outputPath('supported-minimum-addresses-' + locale + '-' + theme + '.png'),
        });
      }
    }
  }
});
