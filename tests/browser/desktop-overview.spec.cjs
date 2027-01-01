'use strict';

const {test, expect} = require('@playwright/test');
const {qrImage} = require('../../desktop/features/connections/qr.cjs');
const {openOverview, local, lan, remote, tailscale, profile} = require('./desktop-renderer.cjs');

async function expectNoOverflow(locator) {
  expect(await locator.evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
}

test('Antigravity account panel shows source quotas without granting account changes', async ({page, browserName}) => {
  const check = await openOverview(page, browserName);
  await page.evaluate(() => {
    const read = bridgeDesktop.desktopSessions;
    bridgeDesktop.desktopServiceMode = 'cli-only';
    overviewFixture.clients.push({
      id: 'antigravity', kind: 'desktop', name: 'Antigravity', installed: true,
      readOnly: true, enabled: false, selectable: false, configured: true,
      capabilities: {management: true, accounts: true, localModelSettings: true},
    });
    overviewFixture.antigravity = [];
    bridgeDesktop.desktopSessions = async request => {
      if (request.action === 'antigravity-management') return {readOnly: true, surfaces: []};
      if (request.provider !== 'antigravity') return read(request);
      overviewFixture.antigravity.push(request);
      if (request.action === 'accounts') return {
        accounts: [{id: 'app:fixture', surface: 'app', name: 'Antigravity 2.0 · Fixture', saved: false, kind: 'official'}],
        activeIds: ['app:fixture'], activeId: 'app:fixture', modelCatalogIdentity: 'app-scope',
        readOnly: true, canImport: false, canSwitch: false, capabilities: {models: true, quota: false, addApi: false},
      };
      return {cache: {identity: request.refresh ? 'changed' : 'app-scope'}, groups: [
        {label: 'Antigravity 2.0', surface: 'app', models: [{id: 'fixture', name: 'Fixture Model',
          quotaWindows: [{id: 'daily', windowDurationMins: 1440, remainingPercent: 25}]}]},
        {label: 'Antigravity IDE', surface: 'ide', models: [], notice: '原生账号暂不可用'},
      ]};
    };
    overviewFixture.pushClients();
  });
  await page.locator('[data-tab="accounts"]').click();
  const row = page.locator('#client-overview [data-client-id="antigravity"]');
  await expect(row.locator('input')).toBeDisabled();
  expect(await page.evaluate(() => overviewFixture.antigravity)).toEqual([]);
  await row.getByRole('button', {name: '管理 Antigravity', exact: true}).click();
  const panel = page.locator('[data-client-config="antigravity"]');
  await expect(panel.locator('.accounts-client-card')).toContainText('Antigravity 2.0 · Fixture');
  await expect(panel.locator('[data-antigravity-management]')).toBeHidden();
  await expect(panel.getByRole('button', {name: /添加 API|删除|切换到此接入/})).toHaveCount(0);
  await panel.getByRole('button', {name: '查看可用模型'}).click();
  await expect(panel.locator('.accounts-models')).toContainText('原生账号暂不可用');
  await expect(panel.locator('.accounts-model-row')).toContainText('Fixture Model');
  await expect(panel.locator('.accounts-model-row')).toContainText('25%');
  await panel.getByRole('button', {name: '刷新模型'}).click();
  await expect(panel.locator('.accounts-models')).toContainText('账号已切换');
  await expect(panel.locator('.accounts-model-row')).toHaveCount(0);
  await page.getByRole('button', {name: '会话设置', exact: true}).click();
  await expect(panel.locator('[data-antigravity-management]')).toBeVisible();
  const scope = {provider: 'antigravity'};
  expect(await page.evaluate(() => overviewFixture.antigravity)).toEqual([
    {...scope, action: 'accounts', operation: 'list'},
    {...scope, action: 'account', refresh: false},
    {...scope, action: 'account', refresh: true},
  ]);
  await check();
});

test('manual appearance overrides the system across pages and automatic mode follows it again', async ({page, browserName}, info) => {
  const verify = await openOverview(page, browserName);
  const root = page.locator('html');
  const set = async theme => {
    await page.locator('[data-set-theme=' + theme + ']').click();
    await expect(page.locator('[data-set-theme=' + theme + ']')).toHaveAttribute('aria-pressed','true');
  };
  await expect(root).toHaveCSS('background-color','rgb(245, 245, 247)');
  await set('dark');
  await expect(root).toHaveCSS('background-color','rgb(16, 16, 18)');
  await expect(page.locator('.brand-mark')).toHaveAttribute('src','assets/icon-dark.png');
  for (const name of ['devices','notifications','advanced','accounts','overview']) {
    const tab = page.locator('[data-tab=' + name + ']');
    await tab.click();
    await expect(tab).toHaveAttribute('aria-current','page');
    await expect(tab).toHaveCSS('box-shadow','none');
    await expect(root).toHaveCSS('color-scheme','dark');
    await expectNoOverflow(root);
  }
  await page.screenshot({path:info.outputPath('forced-dark.png')});
  await page.emulateMedia({colorScheme:'dark'});
  await set('light');
  await expect(root).toHaveCSS('background-color','rgb(245, 245, 247)');
  await expect(page.locator('.brand-mark')).toHaveAttribute('src','assets/icon.png');
  await set('system');
  await expect(root).toHaveCSS('color-scheme','dark');
  await page.emulateMedia({colorScheme:'light'});
  await expect(root).toHaveCSS('color-scheme','light');
  await verify();
});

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
  }));
  await expect.poll(readDetails).toEqual({cloudStatus: ['/fixture']});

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
  await expect(page.locator('#notification-detail')).toHaveText('最近一次投递失败 · 通知测试未送达');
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
    Object.defineProperty(navigator, 'clipboard', {value:{writeText:async text=>overviewFixture.calls.copy.push(text)}});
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
  expect(await reads()).toBe(0);
  await page.locator('#notice-add').click();
  await page.locator('#ntfy-add').click();
  await expect.poll(reads).toBe(1);
  const input = page.locator('#ntfy-token');
  await input.fill('fixture-unsaved-token');
  await page.evaluate(() => overviewFixture.finishCredentials({token: 'fixture-saved-token', barkKey: 'fixture-bark'}));
  await expect(page.locator('#bark-key')).toHaveValue('fixture-bark');
  await expect(input).toHaveValue('fixture-unsaved-token');
  await page.keyboard.press('Escape');
  await expect(input).toHaveValue('');
  await expect(page.locator('#bark-key')).toHaveValue('');
  await page.locator('[data-tab="overview"]').click();
  await page.locator('[data-tab="devices"]').click();
  expect(await reads()).toBe(1);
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
  await expect(cards.nth(0).locator('.quota-tile-reset')).toHaveText(['2 小时后重置', '4 天后重置']);
  for (const [index, value] of [82, 64].entries()) {
    await expect(meters.nth(index)).toHaveAttribute('max', '100');
    await expect(meters.nth(index)).toHaveAttribute('value', String(value));
    await expect(meters.nth(index)).toHaveCSS('height', '6px');
    await expect(meters.nth(index)).toHaveCSS('--ui-progress-fill', '#2563EB');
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
  await expect(meters.first()).toHaveCSS('--ui-progress-fill', '#FFC53D');
  await expect(meters.last()).toHaveAttribute('value', '0');
  await expect(meters.last()).toHaveCSS('--ui-progress-fill', '#F12522');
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
  await page.locator('[data-client-tab="quota"]').click();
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

function deviceTest(name, run, populated = true) {
  test('device ' + name, async ({page, browserName}, info) => {
    const check = await openOverview(page, browserName, {populated});
    const find = (selector) => page.locator(selector),
      dialog = find('#device-dialog'),
      rows = find('.home-devices .device');
    const action = (name) => find(`#devices-page [data-act="${name}"]`);
    const submit = dialog.locator('[type=submit]'),
      field = dialog.locator('input:not([type=checkbox]),textarea');
    const shortcuts = {ok: submit, back: find('#page-back')};
    function locate(step) {
      if (typeof step === 'number') return rows.nth(step);
      if (step.startsWith('#') || step.startsWith('[')) return find(step);
      return shortcuts[step] ?? action(step);
    }
    const click = async (...steps) => {
      for (const step of steps) await locate(step).click();
    };
    const fill = async (value) => {
      await field.fill(value);
      await submit.click();
    };
    const shot = (name) => page.screenshot({path: info.outputPath(name + '.png'), fullPage: true});
    const writes = () => page.evaluate(() => overviewFixture.calls.devices.filter((r) => r.action !== 'list'));
    const content = find('#device-content');
    await run({page, find, dialog, rows, action, click, field, submit, fill, shot, writes, content});
    await check();
  });
}
const devicesTab = '[data-tab=devices]',
  english = '[data-set-language=en]';
async function pairedPhone(page) {
  await page.evaluate(() => {
    const {sessions, snapshot} = overviewFixture;
    const app = {kind:'app', platform:'Android', model:'Test phone', osVersion:'15'};
    Object.assign(sessions[0], {name:'', trustedDevice:true, deviceId:'iphone',
      clientInfo:{...app,appVersion:'2.2.4-test.1022',build:'1022'}});
    Object.assign(sessions[1], {trustedDevice:true,deviceId:'iphone',name:'工作手机',
      clientInfo:{...app,appVersion:'2.2.4-test.1018',build:'1018'}});
    Object.assign(sessions[2], {name:'旧手机',trustedDevice:true,ip:sessions[1].ip,clientInfo:{...app,build:'1009'}});
    snapshot.runtime.instanceId = 'new-devices';
    overviewFixture.push();
  });
}

deviceTest('groups paired logins on both pages and revokes just the chosen login',
  async ({page, click, dialog, rows, action, content, shot, writes}) => {
    await pairedPhone(page);
    await expect(page.locator('.widget-device-count')).toHaveText('2 台');
    await click(devicesTab);
    await expect(rows).toHaveCount(2);
    await expect(rows.first()).toContainText('2 条登录记录');
    await expect(rows.first()).toContainText('1022');
    await expect(rows.first()).not.toContainText('1018');
    await expect(rows.first()).not.toContainText('1022 (1022)');
    await expect(rows.last()).toContainText('1009');
    await shot('grouped-home');
    await click(0);
    await expect(action('login-safari')).toContainText('1018');
    await expect(action('login-iphone')).toContainText('1022');
    await expect(action('revoke')).toContainText('解除绑定');
    await expectNoOverflow(content);
    await shot('grouped-device');
    await click('login-safari');
    await expect(action('revoke')).toContainText('撤销这次登录');
    await expect(content).not.toContainText('解除绑定');
    await click('back');
    await expect(action('login-safari')).toBeFocused();
    await click('login-safari','revoke');
    await expect(dialog).toContainText('1018');
    await expect(dialog).toContainText('其他登录不受影响');
    await shot('one-login');
    await click('ok');
    await expect(content).toContainText('1022');
    await expect(content).not.toContainText('1018');
    await expect(action('revoke')).toContainText('解除绑定');
    await click('back');
    await expect(rows).toHaveCount(2);
    expect(await writes()).toEqual([{action:'revoke',id:'safari'}]);
  });

deviceTest('requires a new confirmation after membership changes and keeps unverified phones',
  async ({page, click, dialog, rows, action, content, shot, writes}) => {
    await pairedPhone(page);
    const phone = page.locator('.device-pill').filter({hasText:'Test phone'});
    await phone.click();
    await click('revoke');
    await expect(dialog).toContainText('2 条直连登录');
    await expect(dialog).toContainText('云服务绑定不受影响');
    await shot('whole-device');
    await page.keyboard.press('Escape');
    expect(await writes()).toEqual([]);
    await click('revoke');
    await page.evaluate(() => {overviewFixture.loginChanged = true;});
    await click('ok');
    await expect(dialog).not.toBeVisible();
    await expect(action('revoke')).toContainText('3 条直连登录');
    const first = {action:'revoke-device',id:'iphone',ids:['iphone','safari']};
    expect(await writes()).toEqual([first]);
    await click(english,'revoke');
    await expect(dialog).toContainText('All 3 direct logins');
    await expectNoOverflow(content);
    await shot('whole-device-english');
    await click('ok');
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText('1009');
    expect(await writes()).toEqual([first,{...first,ids:[...first.ids,'another-login']}]);
  });

deviceTest('existing phone confirmation accepts six digits only for the selected phone',
  async ({page, click, dialog, field, fill, writes}) => {
    await page.evaluate(() => Object.assign(overviewFixture.sessions[0], {trustedDevice: true, confirmationPending: true}));
    await click(devicesTab, 0, 'approve-device');
    await expect(dialog).not.toContainText('[object HTMLDivElement]');
    await expect(field).toHaveAccessibleName('手机确认码');
    await expect(field).toBeFocused();
    await expect(field).toHaveAttribute('inputmode', 'numeric');
    await field.fill('012345');
    await dialog.getByRole('button', {name: '取消'}).click();
    await click('approve-device');
    await expect(field).toHaveValue('');
    await fill('0123x5');
    await expect(dialog).toBeVisible();
    expect(await writes()).toEqual([]);
    await fill('123456');
    await expect(dialog).toContainText('确认码不匹配或已过期');
    await expect(field).toBeFocused();
    await fill('012345');
    await expect(dialog).not.toBeVisible();
    expect(await writes()).toEqual(['123456', '012345'].map(code => ({action:'approve-device', id:'iphone', code})));
  });

test('quick tunnel backoff is visible without disabling fixed pairing or advertising a stale URL', async ({page, browserName}) => {
  const check = await openOverview(page, browserName);
  await page.evaluate(() => {
    const {snapshot} = overviewFixture;
    snapshot.preferences.connections.push({id:'temporary', enabled:true, accessMode:'quick'});
    snapshot.runtime.running = true;
    snapshot.quickTunnel = {state:'retrying', message:'Cloudflare 已限流，将自动重试。'};
    snapshot.urls.push('https://expired.trycloudflare.com');
    overviewFixture.push();
  });
  await page.locator('[data-tab=network]').click();
  const quick = page.locator('[data-quick-entry=temporary]');
  await expect(quick).toHaveText('Cloudflare 已限流，将自动重试。');
  await page.evaluate(() => {
    overviewFixture.snapshot.quickTunnel.retryAt = Date.now()/1000+120;
    overviewFixture.push();
  });
  await expect(quick).toHaveText(/Cloudflare .+\d{2}:\d{2}:\d{2} 自动重试。/);
  await expect(quick.locator('a')).toHaveCount(0);
  await expect(page.locator('[data-fixed-entry=tailnet] a')).toBeVisible();
  await page.evaluate(() => {
    const {snapshot} = overviewFixture;
    snapshot.quickTunnel = {state:'ready', message:'临时 HTTPS 已连接。'};
    snapshot.urls = snapshot.urls.filter(url => !url.includes('expired.'));
    snapshot.urls.push('https://recovered.trycloudflare.com');
    overviewFixture.push();
  });
  await expect(quick.locator('a')).toHaveText('https://recovered.trycloudflare.com');
  await check();
});

deviceTest(
  'initial password is disclosed on demand and cleared on blur, change or dismissal',
  async ({page, click, action, dialog, field, content}) => {
    await page.evaluate(() => {
      overviewFixture.snapshot.credentialsAvailable = true;
      overviewFixture.readCredentials = () => ({password: 'fixture-only-password'});
      overviewFixture.push();
    });
    await click(devicesTab, 'auth');
    await expect(action('creds')).toContainText('查看密码');
    expect(await page.evaluate(() => overviewFixture.calls.credentials)).toEqual([]);
    await click('creds');
    await expect(field).toHaveValue('fixture-only-password');
    await expect(field).toHaveJSProperty('readOnly', true);
    expect(await page.evaluate(() => overviewFixture.calls.credentials)).toEqual([
      {channel: 'login', dataDir: '/fixture', passwordRevision: 'initial'},
    ]);
    expect(await dialog.innerHTML()).not.toContain('fixture-only-password');
    const input = await field.elementHandle();
    await page.evaluate(() => window.dispatchEvent(new Event('blur')));
    await expect(dialog).toBeHidden();
    expect(await input.evaluate((node) => node.value)).toBe('');
    await page.evaluate(() => {
      overviewFixture.readCredentials = () => new Promise(resolve => { overviewFixture.finishReveal = resolve; });
    });
    await click('creds');
    await expect(dialog).toBeVisible();
    await page.keyboard.press('Escape');
    await click('password');
    await page.evaluate(() => overviewFixture.finishReveal({password: 'late-password'}));
    await expect(field).toHaveValue('');
    await page.keyboard.press('Escape');
    await click('creds');
    await page.evaluate(() => {
      Object.assign(overviewFixture.snapshot, {credentialsAvailable: false, passwordRevision: 'new'});
      overviewFixture.push();
      overviewFixture.finishReveal({password: 'invalidated'});
    });
    await expect(dialog).toBeHidden();
    await expect(action('creds')).toHaveCount(0);
    await expect(content).toContainText('当前密码未保留');
    await expect(action('password')).toBeVisible();
    expect(await page.evaluate(() => overviewFixture.calls.passwords)).toEqual([]);
  },
);
deviceTest(
  'security settings precede device rows and app versions follow refreshed records',
  async ({page, click, rows, find, content, shot}) => {
    await page.evaluate(() => {
      const [app, browser] = overviewFixture.sessions;
      Object.assign(app, {trustedDevice: true, source: 'proxy'});
      Object.assign(app.clientInfo, {appVersion: '2.2.3-preview.2026121602', build: '166', osVersion: '26.2'});
      browser.clientInfo.browserVersion = '26.1';
    });
    await click(devicesTab);
    await expect(content.locator('h2')).toHaveText(['安全设置', '登录设备 · 3']);
    await expect(rows.first()).toContainText('2.2.3-preview.2026121602 (166)');
    await expect(rows.first()).toContainText('代理 IP');
    await expect(rows.first()).toContainText('192.168.1.40');
    await expect(rows.nth(1)).not.toContainText('App');
    await expect(rows.nth(2)).not.toContainText('undefined');
    await shot('versions');
    await page.evaluate(() => {
      const [app] = overviewFixture.sessions;
      app.source = 'direct';
      Object.assign(app.clientInfo, {appVersion: '2.2.3', build: '167'});
    });
    await click('refresh');
    await expect(rows.first()).toContainText('iOS 26.2');
    await expect(rows.first()).toContainText('2.2.3 (167)');
    await expect(rows.first()).not.toContainText('166');
    await expectNoOverflow(find('html'));
    await expectNoOverflow(rows.first());
    await click(english);
    await expect(rows.first()).toContainText('2.2.3 (167)');
    await expectNoOverflow(content);
  },
);
deviceTest(
  'overview opens the precise binding or browser login and skips expired records',
  async ({page, click, rows, dialog, find, content, action, shot, writes}) => {
    await page.evaluate(() => {
      const {sessions, snapshot} = overviewFixture;
      sessions[0].name = sessions[1].name = '工作手机';
      Object.assign(sessions[0], {trustedDevice: true, clientInfo: {
        kind: 'app', platform: 'iOS', osVersion: '26.2', model: 'iPhone 17 Pro', appVersion: '2.2.3-preview.2026121602', build: '166',
      }});
      sessions[1].clientInfo = {kind: 'browser', platform: 'iOS', browser: 'Safari', browserVersion: '26.2'};
      snapshot.runtime.instanceId = 'second';
      overviewFixture.push();
    });
    const phones = find('.device-pill').filter({hasText: '工作手机'});
    await expect(phones).toHaveCount(2);
    await phones.first().click();
    await expect(content.locator('h3')).toHaveText('工作手机');
    await expect(content).toContainText('设备型号iPhone 17 Pro');
    await expect(content).toContainText('操作系统iOS 26.2');
    await expect(content).toContainText('App 版本2.2.3-preview.2026121602 (166)');
    await expect(action('revoke')).toContainText('解除绑定');
    await expect(content).not.toContainText('撤销登录');
    await expectNoOverflow(content);
    await shot('app-binding');
    await click('revoke');
    await expect(dialog).toContainText('扫码绑定');
    await page.keyboard.press('Escape');
    await click('back');
    await expect(rows.first()).toBeFocused();
    await click('[data-tab=overview]');
    await phones.last().click();
    await expect(content).toContainText('Safari 26.2');
    await expect(content).not.toContainText('App 版本');
    await expect(action('revoke')).toContainText('撤销登录');
    await expect(content).not.toContainText('解除绑定');
    await click('revoke');
    await expect(dialog).toContainText('仅撤销这次网页登录');
    await page.keyboard.press('Escape');
    await click('[data-tab=overview]');
    await expect(phones).toHaveCount(2);
    await page.evaluate(() => overviewFixture.sessions.shift());
    await phones.first().click();
    await expect(rows).toHaveCount(2);
    await expect(action('revoke')).toHaveCount(0);
    expect(await writes()).toEqual([]);
  },
);
deviceTest(
  'details read usage on demand and scope writes to the selected login',
  async ({page, click, rows, dialog, find, content, action, shot, fill, writes}) => {
    await page.evaluate(() => {
      const {sessions} = overviewFixture;
      Object.assign(sessions[0], {trustedDevice: true, source: 'forwarded', peer: '192.168.1.2'});
      Object.assign(sessions[1], {ip: sessions[0].ip, source: 'proxy'});
    });
    await click(devicesTab);
    await expect(rows.first().locator('.row-leading .ui-badge')).toHaveText('已绑定');
    await shot('home');
    await click(0);
    await expect(find('#hero-card')).toBeHidden();
    await expect(content).toContainText('192.168.1.2');
    await shot('detail');
    const unchanged = await Promise.all(['rename', 'revoke'].map((a) => action(a).elementHandle()));
    await click('usage');
    await expect(dialog).toContainText('<script>test</script>');
    await expect(dialog).toContainText('累计传输');
    await expect(dialog).toContainText('重复传输会累加');
    await expect(dialog).toContainText('存储空间');
    await expect(dialog.locator('.usage-meter rect')).toHaveAttribute('width', '100');
    for (const node of unchanged) expect(await node.evaluate((n) => n.isConnected)).toBe(true);
    await expect(dialog.locator('script')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await click('rename');
    await fill('Phone <test>');
    await expect(content).toContainText('Phone <test>');
    await click('back');
    for (const index of [1, 0]) {
      if (!index)
        await page.evaluate(() => {
          overviewFixture.snapshot.runtime.instanceId = 'restarted';
          overviewFixture.push();
        });
      await expect(rows.nth(index)).toContainText('Phone <test>');
      await expect(rows.nth(index)).toBeFocused();
    }
    await click(1, 'block');
    await expect(dialog).toContainText(/2 条登录记录.*代理地址/s);
    await expect(dialog.locator('[type=button]')).toBeFocused();
    await click('ok');
    await expect(rows).toHaveCount(1);
    expect(await writes()).toEqual([
      {action: 'usage', id: 'iphone'},
      {action: 'rename', id: 'iphone', name: 'Phone <test>'},
      {action: 'block', id: 'safari'},
    ]);
  },
);
deviceTest(
  'session duration rows save independently and preserve zero and validation boundaries',
  async ({page, click, action, dialog, field, fill, content, shot}) => {
    await click(devicesTab, 'auth');
    await expect(action('hours')).toContainText('12 小时');
    await expect(action('rememberHours')).toContainText('7 天');
    await expect(action('mobileHours')).toContainText('不自动过期');
    await click('rememberHours');
    await expect(field).toHaveValue('168');
    await fill('1.5');
    await expect(dialog).toBeVisible();
    await fill('87601');
    await expect(dialog).toBeVisible();
    await fill('36');
    await expect(action('rememberHours')).toContainText('36 小时');
    await click('mobileHours');
    await expect(field).toHaveValue('0');
    await fill('24');
    await expect(action('mobileHours')).toContainText('1 天');
    await expect(action('hours')).toContainText('12 小时');
    await click('back', 'auth', 'rememberHours');
    await expect(field).toHaveValue('36');
    await fill('0');
    await expect(action('rememberHours')).toContainText('不自动过期');
    await shot('durations');
    await click(english);
    await expect(action('mobileHours')).toContainText('1 day');
    await expectNoOverflow(content);
    expect(await page.evaluate(() => overviewFixture.calls.logins.map(item => item.changes))).toEqual([
      {rememberHours: 36}, {mobileHours: 24}, {rememberHours: 0},
    ]);
  },
);
deviceTest(
  'login saves the password independently of startup settings and login drafts',
  async ({page, click, find, fill, dialog, submit, shot}) => {
    await page.evaluate(() => {
      document.getElementById('auto-start').click();
      overviewFixture.rejectLogin = true;
    });
    await click(devicesTab, 'auth', 'hours');
    await fill('0');
    await expect(dialog.locator('.error')).toHaveText('请修改登录有效期');
    await page.evaluate(() => (overviewFixture.rejectLogin = false));
    await click('ok');
    await expect(dialog).toBeHidden();
    await expect(find('#save-bar')).toBeHidden();
    await click('password');
    await expect(dialog.locator('[role=switch]')).not.toBeChecked();
    await expect(submit).toHaveText('保存并重启');
    await expect(dialog.getByLabel('新密码', {exact: true})).toHaveAttribute('type', 'password');
    await shot('password');
    await fill('short');
    await expect(dialog.locator('.error')).toBeVisible();
    await fill('synthetic-password');
    await expect(find('#toast-message')).toContainText('密码已保存，网关已重启');
    await expect(find('#auto-start')).toBeChecked();
    await expect(find('#ntfy-topic')).toHaveValue('');
    expect(await page.evaluate(() => [overviewFixture.calls.logins, overviewFixture.calls.passwords])).toEqual([
      [{changes: {sessionHours: 0}, dataDir: '/fixture'}],
      [
        {
          dataDir: '/fixture',
          passwordRevision: 'initial',
          instanceId: 'running',
          password: 'synthetic-password',
          revokeBoundDevices: true,
        },
      ],
    ]);
    await expect(find('#save-bar')).toBeHidden();
    await shot('login');
    await click('[data-tab=overview]');
    await expect(find('#hero-card')).toBeVisible();
  },
);
deviceTest(
  'IP draft survives refresh and failure, and overlapping bans are disclosed',
  async ({page, find, click, dialog, action, content, shot, fill, writes}) => {
    await page.evaluate(() =>
      Object.assign(overviewFixture, {failSave: true, autoBlocks: [{ip: '192.0.2.1', blockedAt: 123456789}]}),
    );
    await click(devicesTab, 'ip');
    await shot('rules');
    await click('autoBlocks', 'remove0');
    await expect(dialog).toContainText('同时移除黑名单记录');
    await click('ok', 'back', 'allowlist', '#device-only');
    await expect(find('#device-only')).not.toBeChecked();
    await click('add');
    await fill('invalid');
    await expect(dialog.locator('.error')).toBeVisible();
    await fill('192.0.2.15\n2001:db8::1');
    await click('#device-only', 'back', 'back', 'refresh', 'ip', 'allowlist');
    await expect(find('#device-only')).toBeChecked();
    await click('save', 'ok');
    await expect(action('save')).toBeVisible();
    await expect(content).toContainText('2001:db8::1');
    await page.evaluate(() => (overviewFixture.failSave = false));
    await click('save', 'ok');
    await expect(action('save')).toHaveCount(0);
    const policy = {
      allowlist: ['192.0.2.15', '2001:db8::1'],
      blocklist: [],
      trustedProxies: [],
      allowlistEnabled: true,
    };
    expect(await writes()).toEqual([{action: 'unblock', ip: '192.0.2.1'}, ...Array(2).fill({action: 'save', policy})]);
  },
  false,
);
deviceTest(
  'details recover after expiry and reject changed IPs before blocking',
  async ({page, click, action, fill, rows, content, dialog, find, shot, writes}) => {
    await page.evaluate(() => (overviewFixture.expire = true));
    await click(devicesTab, 0, 'block');
    await page.evaluate(() => {
      overviewFixture.sessions[0].ip = '192.0.2.99';
      overviewFixture.snapshot.runtime.instanceId = 'replaced';
      overviewFixture.push();
    });
    await expect(action('block')).toContainText('192.0.2.99');
    await expect(dialog).toContainText('192.168.1.40');
    await click('ok');
    await expect(action('block')).toContainText('192.0.2.99');
    expect(await writes()).toEqual([]);
    await click('usage');
    await expect(rows).toHaveCount(2);
    await click(0, 'rename');
    await fill('Browser');
    await expect(rows).toHaveCount(1);
    await expect(action('refresh')).toBeFocused();
    expect(await page.evaluate(() => overviewFixture.calls.devices.slice(-2))).toEqual([
      {action: 'rename', id: 'safari', name: 'Browser'},
      {action: 'list'},
    ]);
    await click('#toast-close', english, '[data-set-theme=dark]');
    await page.emulateMedia({colorScheme: 'dark'});
    await expect(action('ip')).toContainText('IP access');
    const fits = async () =>
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    await shot('english');
    await fits();
    for (const step of ['auth', 'password']) {
      await expect(content).not.toHaveText(/[\u4e00-\u9fff]/);
      await click(step);
    }
    await expect(dialog).not.toHaveText(/[\u4e00-\u9fff]/);
    await page.keyboard.press('Escape');
    await expect(find('#devices-page')).toBeVisible();
    await fits();
  },
);
deviceTest(
  'login can retain phone bindings when stopped and IP drafts stay separate',
  async ({page, click, field, submit, find, dialog, content, fill}) => {
    await click(devicesTab, 'auth', 'password');
    await field.fill('test-only-password');
    await dialog.locator('[role=switch]').check();
    await expect(submit).toHaveText('保存密码');
    await click('ok');
    await expect(find('#toast-message')).toContainText('仍处于停止状态');
    expect(await page.evaluate(() => overviewFixture.calls.passwords)).toEqual([
      expect.objectContaining({instanceId: null, revokeBoundDevices: false}),
    ]);
    await click('username');
    await expect(field).toHaveValue('fixture');
    await fill('new login');
    await click('hours');
    await fill('24');
    await click('mode', '[name=method][value=none]', 'ok');
    await expect(content).toContainText('免密访问');
    await expect(find('#save-bar')).toBeHidden();
    await click('back', 'ip', 'allowlist', 'add');
    await fill('::ffff:192.0.2.4\n192.0.2.4');
    await expect(content.locator('.list li')).toHaveCount(1);
    await click(english);
    await expect(content).toContainText('192.0.2.4');
    await expect(content).not.toHaveText(/[\u4e00-\u9fff]/);
    expect(await page.evaluate(() => overviewFixture.calls.logins)).toEqual([
      {changes: {username: 'new login'}, dataDir: '/fixture'},
      {changes: {sessionHours: 24}, dataDir: '/fixture'},
      {changes: {mode: 'none'}, dataDir: '/fixture'},
    ]);
    await expect(find('#save-bar')).toBeHidden();
    await expect(content.locator('.list li')).toContainText('192.0.2.4');
  },
  false,
);
deviceTest(
  'login restarts only the confirmed instance, handles cancellation and offers retry after launch failure',
  async ({page, click, dialog, shot, field, find, submit}) => {
    await page.evaluate(() => {
      const {snapshot} = overviewFixture,
        read = bridgeDesktop.snapshot;
      window.changes = [];
      window.retries = [];
      const bin = document.getElementById('codex-bin');
      bin.value = '/draft/codex';
      bin.dispatchEvent(new Event('input', {bubbles:true}));
      document.getElementById('auto-start').click();
      bridgeDesktop.changePassword = async (data) => {
        changes.push([data.instanceId, data.confirmation || null, data.revokeBoundDevices]);
        if (!data.confirmation) return {impact: ['手机终端'], confirmation: 'confirmed'};
        snapshot.runtime = {running: false, portOccupied: false};
        snapshot.passwordRevision = 'changed';
        bridgeDesktop.snapshot = async () => {
          bridgeDesktop.snapshot = read;
          throw Error('temporary read failure');
        };
        return {saved: true, passwordRevision: 'changed', restartError: 'start failed'};
      };
      bridgeDesktop.retryPasswordStart = async (data) => {
        if (retries.push(data) === 1) throw Error('still unavailable');
        snapshot.runtime = {running: true, instanceId: 'recovered', portOccupied: false};
        return {started: true};
      };
    });
    await click(devicesTab, 'auth', 'password');
    await field.fill('temporary-test-password');
    await dialog.locator('[role=switch]').check();
    await shot('restart');
    await expect(submit).toHaveText('保存并重启');
    page.once('dialog', (d) => d.dismiss());
    await click('ok');
    await expect(dialog).toBeVisible();
    const pending = ['running', null, false],
      retry = {dataDir: '/fixture', port: 8787, passwordRevision: 'changed'};
    expect(await page.evaluate(() => changes)).toEqual([pending]);
    page.once('dialog', (d) => d.accept());
    await click('ok');
    await expect(find('#toast-message')).toContainText('密码已保存，网关启动失败');
    await click(english, '[data-set-language=zh]');
    await page.evaluate(() => overviewFixture.push());
    await expect(find('#start')).toBeVisible();
    await expect(find('#save-bar')).toBeVisible();
    await click('#start');
    await expect(find('#start')).toBeEnabled();
    await click('#start');
    await expect(find('#stop')).toBeVisible();
    await expect(find('#toast-message')).toContainText('网关已启动');
    await expect(find('#auto-start')).toBeChecked();
    await expect(find('#codex-bin')).toHaveValue('/draft/codex');
    await expect(find('#save-bar')).toBeVisible();
    expect(await page.evaluate(() => [changes, retries])).toEqual([
      [pending, pending, ['running', 'confirmed', false]],
      [retry, retry],
    ]);
  },
);
deviceTest(
  'IP smoke flow saves once and changing data directories clears the next draft',
  async ({page, find, click, dialog, content, action, writes}) => {
    expect(await page.evaluate(require('../../scripts/smoke-device-policy.cjs'), '192.0.2.7')).toMatchObject({
      allowlistEnabled: true,
      allowlist: ['192.0.2.7'],
    });
    await click('remove0');
    await expect(action('save')).toBeVisible();
    await click('add');
    await page.evaluate(() => {
      overviewFixture.snapshot.dataDir = '/next';
      overviewFixture.push();
    });
    await expect(dialog).toBeHidden();
    await expect(find('#hero-card')).toBeVisible();
    await click('ip', 'allowlist');
    await expect(action('save')).toHaveCount(0);
    await expect(find('#device-only')).not.toBeChecked();
    await expect(content).not.toContainText('192.0.2.7');
    expect(await writes()).toHaveLength(1);
  },
  false,
);
deviceTest(
  'rows retain their nodes and focus across edits, insertion, removal and reorder',
  async ({page, click, rows, action, content}) => {
    await click(devicesTab);
    await expect(rows).toHaveCount(3);
    await rows.first().focus();
    await rows.evaluateAll(([phone, browser, tablet]) => {
      window.originalRows = {
        phone,
        browser,
        tablet,
        icon: phone.querySelector('svg'),
        security: document.querySelector('#device-content .security'),
      };
      const {sessions, snapshot} = overviewFixture;
      sessions[0].name = 'Renamed phone';
      sessions.splice(1, 1);
      sessions.reverse();
      sessions.unshift({...sessions[0], id: 'private-login-id', name: 'New tablet'});
      snapshot.runtime.instanceId = 'next';
      overviewFixture.push();
    });
    await expect(rows.nth(2)).toContainText('Renamed phone');
    await expect(rows.nth(2)).toBeFocused();
    expect(
      await rows.evaluateAll((nodes) => {
        const {phone, browser, tablet, icon, security} = originalRows;
        return (
          nodes[1] === tablet &&
          nodes[2] === phone &&
          !browser.isConnected &&
          phone.querySelector('svg') === icon &&
          security.isConnected
        );
      }),
    ).toBe(true);
    expect(await content.innerHTML()).not.toContain('private-login-id');
    await click(2);
    await expect(content.locator('h3').first()).toHaveText('Renamed phone');
    await click('back');
    await expect(rows.nth(2)).toBeFocused();
    await page.evaluate(() => {
      overviewFixture.sessions.pop();
      overviewFixture.snapshot.runtime.instanceId = 'removed';
      overviewFixture.push();
    });
    await expect(rows).toHaveCount(2);
    await expect(action('refresh')).toBeFocused();
  },
);

test('notification preferences keep the old watch list accessible on demand', async ({page,browserName})=>{
  const finish = await openOverview(page, browserName, {populated:true});
  await page.locator('[data-tab="notifications"]').click();
  await page.locator('#notice-watches summary').click();
  await expect(page.locator('#watches')).toContainText('Preview watch');
  await expect(page.locator('#watches .watch-remove')).toBeVisible();
  const actions = page.locator('#watches .watch-actions');
  const centers = await actions.locator('label, button').evaluateAll(items => items.map(item => {
    const box = item.getBoundingClientRect();
    return box.top + box.height / 2;
  }));
  expect(Math.abs(centers[0]-centers[1])).toBeLessThan(1);
  await expectNoOverflow(page.locator('#watches'));
  await page.locator('#notice-help').click();
  const guide = page.locator('#notice-dialog [data-editor=guide]');
  await guide.locator('summary').first().click();
  const rows = await guide.locator('summary').evaluateAll(items => items.map(item => {
    const box = item.getBoundingClientRect();
    return [box.top, box.bottom];
  }));
  for (let i=1; i<rows.length; i++) {
    expect(rows[i][0]-rows[i-1][1]).toBeLessThanOrEqual(2);
    expect(rows[i][1]-rows[i][0]).toBeGreaterThanOrEqual(32);
  }
  await guide.locator('summary').last().click();
  await expect(guide.locator('.guide-checks')).toBeVisible();
  await expectNoOverflow(guide);
  await finish();
});

test('notification history follows the saved destination with the gateway stopped', async ({page,browserName,viewport}, info)=>{
  test.skip(viewport.width < 820, 'Desktop settings');
  const check=await openOverview(page,browserName,{populated:true});
  await page.evaluate(()=>{
    const f=overviewFixture, n=f.snapshot.notifications;
    f.snapshot.runtime.running=false;
    Object.assign(n,{enabled:true,server:'https://ntfy.sh',topic:'first',barkEnabled:true,hasBarkKey:true,
      deliveryTargets:{ntfy:'old',bark:'same'}});
    f.snapshot.notificationStatus={ntfy:{target:'old',error:'Old failure'},bark:{target:'same',lastSent:1700000000}};
    bridgeDesktop.notificationSettings=async patch=>{
      Object.assign(n,patch);
      n.deliveryTargets.ntfy='new';
      return structuredClone(n);
    };
    bridgeDesktop.testNotification=async ()=>({message:'Accepted'});
    f.push();
  });
  await page.locator('[data-tab=notifications]').click();
  const row=page.locator('[data-channel=ntfy]'), edit=row.locator('.ghost-icon-btn');
  await expect(row).toContainText('Old failure');
  await edit.click();
  await page.locator('#ntfy-topic').fill('second');
  await page.locator('#notice-form > .dialog-actions [type=submit]').click();
  await expect(row).toContainText('尚无发送记录');
  await expect(page.locator('[data-channel=bark]')).toContainText('最近一次发送');
  await page.screenshot({path:info.outputPath('new-target.png'),fullPage:true});
  await edit.click();
  await expect(page.locator('#notification-detail')).toHaveText('尚无发送记录');
  await page.locator('#test-notification').click();
  await expect(page.locator('#notification-detail')).toHaveText('测试请求已接受');
  await page.keyboard.press('Escape');
  await page.evaluate(()=>{
    const f=overviewFixture;
    f.snapshot.notifications.topic='third';
    f.snapshot.notifications.deliveryTargets.ntfy='third';
    f.snapshot.notificationStatus.ntfy={target:'new',lastSent:1700000000};
    f.push();
  });
  await expect(row).toContainText('尚无发送记录');
  await page.evaluate(()=>{
    overviewFixture.snapshot.notificationStatus.ntfy={target:'third',error:'New failure'};
    overviewFixture.push();
  });
  await expect(row).toContainText('New failure');
  await check();
});

test('notification gateway errors stay separate from ntfy delivery status', async ({page,browserName,viewport}, info)=>{
  test.skip(viewport.width < 820, 'Desktop settings');
  const check=await openOverview(page,browserName,{populated:true});
  const error='部分聊天暂时无法连接，请检查电脑 App 或 SSH 连接。';
  await page.evaluate(error=>{
    const f=overviewFixture;
    Object.assign(f.snapshot.notifications,{enabled:true,topic:'fixture',server:'https://ntfy.sh'});
    f.snapshot.notificationStatus={error};
    f.push();
  },error);
  await page.locator('[data-tab=notifications]').click();
  const ntfy=page.locator('[data-channel=ntfy]'), gateway=page.locator('#notice-gateway-error');
  await expect(gateway).toBeVisible();
  await expect(gateway).toHaveText(error);
  await expect(ntfy).toContainText('尚无发送记录');
  await expect(ntfy).not.toContainText(error);
  await page.screenshot({path:info.outputPath('gateway-error.png'),fullPage:true});
  await ntfy.locator('.ghost-icon-btn').click();
  await expect(page.locator('#notification-detail')).toHaveText('尚无发送记录');
  await page.evaluate(()=>{
    overviewFixture.snapshot.notificationStatus.ntfy={error:'ntfy timeout'};
    overviewFixture.push();
  });
  await expect(page.locator('#notification-detail')).toHaveText('最近一次投递失败 · ntfy timeout');
  await page.keyboard.press('Escape');
  await expect(gateway).toHaveText(error);
  await page.evaluate(()=>{
    overviewFixture.snapshot.notificationStatus.error='';
    overviewFixture.push();
  });
  await expect(gateway).toBeHidden();
  await expect(ntfy).toContainText('最近一次投递失败 · ntfy timeout');
  await check();
});

test('notification tests preserve delivery errors and concurrent channel additions', async ({page,browserName,viewport}, info)=>{
  test.skip(viewport.width < 820, 'Desktop settings');
  const check=await openOverview(page,browserName,{populated:true});
  await page.evaluate(()=>{
    const f=overviewFixture;
    Object.assign(f.snapshot.notifications,{barkEnabled:true,hasBarkKey:true});
    f.snapshot.notificationStatus.bark={error:'Delivery timeout'};
    bridgeDesktop.testNotification=()=>new Promise(resolve=>{f.finish=()=>resolve({message:'Bark accepted'});});
    f.saved=[];
    bridgeDesktop.notificationSettings=async patch=>{f.saved.push(patch);return f.snapshot.notifications;};
    f.push();
  });
  const find=s=>page.locator(s), click=s=>find(s).click();
  await click('[data-tab=notifications]');
  const bark=find('[data-channel=bark]');
  await expect(bark.locator('button')).toHaveCount(1);
  await click('[data-channel=bark] .ghost-icon-btn');
  await click('#test-bark');
  await page.keyboard.press('Escape');
  await click('#notice-content');
  await page.evaluate(()=>overviewFixture.finish());
  await expect(bark).toContainText('测试请求已接受');
  await expect(bark).toContainText('最近一次投递失败 · Delivery timeout');
  await expect(find('#notice-form > .error')).toBeEmpty();
  await page.keyboard.press('Escape');
  await page.screenshot({path:info.outputPath('delivery-and-test.png'),fullPage:true});
  await click('[data-channel=bark] .ghost-icon-btn');
  await expect(find('#bark-detail')).toHaveText(await bark.locator('.notice-caption').innerText());
  await page.keyboard.press('Escape');
  await page.evaluate(()=>{
    overviewFixture.snapshot.notificationStatus.bark={lastSent:1700000000};
    overviewFixture.push();
  });
  await expect(bark).not.toContainText('测试请求已接受');
  await expect(bark).not.toContainText('Delivery timeout');
  await click('#notice-add');
  await click('#ntfy-add');
  await find('#ntfy-topic').fill('desktop');
  await page.evaluate(()=>applyLanguage('en'));
  await expect(find('#notice-dialog')).toBeVisible();
  await expect(find('#ntfy-topic')).toHaveValue('desktop');
  await page.evaluate(()=>applyLanguage('zh-CN'));
  await page.evaluate(()=>{
    Object.assign(overviewFixture.snapshot.notifications,{server:'https://phone.example',topic:'phone',hasToken:true});
    overviewFixture.push();
  });
  await click('#notice-form > .dialog-actions [type=submit]');
  await expect(find('#notice-form > .error')).toContainText('该通道已添加');
  await expect(find('#ntfy-topic')).toHaveValue('desktop');
  expect(await page.evaluate(()=>overviewFixture.saved)).toEqual([]);
  await check();
});

test('notification tests run only from settings and leave disabled channels off', async ({page,browserName,viewport}, info)=>{
  test.skip(viewport.width < 820, 'Desktop settings');
  const check=await openOverview(page,browserName,{populated:true});
  await page.evaluate(()=>{
    const f=overviewFixture;
    Object.assign(f.snapshot.notifications,{
      barkEnabled:false,hasBarkKey:true,enabled:false,topic:'sample',server:'https://ntfy.sh',
      pushplusEnabled:false,hasPushplusToken:true,
      webhookEndpoints:[{webhookId:'ops',webhookName:'Ops',webhookEnabled:false,hasWebhookUrl:true,webhookProvider:'auto'}],
    });
    f.tests=[];f.writes=[];
    bridgeDesktop.testNotification=async request=>{f.tests.push(request);return {message:'Accepted'};};
    bridgeDesktop.notificationSettings=bridgeDesktop.webhookEndpoint=async request=>{f.writes.push(request);};
    f.push();
  });
  await page.locator('[data-tab=notifications]').click();
  await expect(page.locator('#notice-channels button:not(.ghost-icon-btn)')).toHaveCount(0);
  for(const [key,id] of [['bark','test-bark'],['ntfy','test-notification'],['pushplus','test-pushplus'],['webhook:ops','test-webhook']]){
    const row=page.locator('[data-channel="'+key+'"]');
    await expect(row.locator('input')).not.toBeChecked();
    await row.locator('.ghost-icon-btn').click();
    await page.locator('#'+id).click();
    await expect(page.locator('#notice-form > .error')).toHaveText('Accepted');
    if(key==='ntfy')await page.screenshot({path:info.outputPath('disabled-ntfy.png')});
    await page.keyboard.press('Escape');
    await expect(row.locator('input')).not.toBeChecked();
  }
  expect(await page.evaluate(()=>overviewFixture.tests)).toEqual([
    {channel:'bark'},{channel:'ntfy'},{channel:'pushplus'},{channel:'webhook',webhookId:'ops'}
  ]);
  expect(await page.evaluate(()=>overviewFixture.writes)).toEqual([]);
  await check();
});

test('dismissed Webhook drafts do not block adding a channel after refresh', async ({page,browserName,viewport})=>{
  test.skip(viewport.width < 820, 'Desktop settings');
  const check=await openOverview(page,browserName,{populated:true});
  const click=selector=>page.locator(selector).click();
  await click('[data-tab=notifications]');
  await click('#notice-add');
  await click('#webhook-add');
  for(const exit of ['Escape','#notice-close','#notice-back','#webhook-cancel']){
    if(exit==='Escape')await page.keyboard.press('Escape');
    else await click(exit);
    if(exit==='#notice-back')await page.keyboard.press('Escape');
    await expect(page.locator('#notice-dialog')).toBeHidden();
    await click('[data-tab=accounts]');
    await page.evaluate(()=>{
      overviewFixture.snapshot.preferences.autoStart=!overviewFixture.snapshot.preferences.autoStart;
      overviewFixture.push();
    });
    await click('[data-tab=notifications]');
    await click('#notice-add');
    await click('#webhook-add');
    await expect(page.locator('#webhook-name')).toBeVisible();
    await expect(page.locator('#webhook-name')).toHaveValue('');
    await page.locator('#webhook-name').fill('Draft');
  }
  await click('#webhook-cancel');
  await check();
});

test('notification channels save independently, repeat tests and keep inactive entries', async ({page,browserName,viewport}, info)=>{
  test.skip(viewport.width < 820, 'Desktop settings');
  const check=await openOverview(page,browserName,{populated:true});
  await page.evaluate(()=>{
    const {snapshot,calls}=overviewFixture;
    Object.assign(snapshot.notifications,{includeTitle:true,mobileEnabled:true,barkEnabled:true,hasBarkKey:true,addressEnabled:true});
    calls.notices=[];
    bridgeDesktop.notificationSettings=async (patch,directory)=>{
      calls.notices.push({patch,directory});
      Object.assign(snapshot.notifications,patch);
      return structuredClone(snapshot.notifications);
    };
    let attempts=0;
    bridgeDesktop.testNotification=async ({channel})=>{
      if(channel!=='bark')throw Error('Unexpected channel');
      if(++attempts===1)throw Error('Test timeout');
      return {message:'Accepted'};
    };
    bridgeDesktop.webhookEndpoint=async (patch,directory)=>{
      if(directory!==snapshot.dataDir)throw Error('wrong directory');
      const rows=snapshot.notifications.webhookEndpoints??=[];
      const row=rows.find(item=>item.webhookId===patch.webhookId);
      if(row)Object.assign(row,patch);
      else rows.push({...patch,webhookId:'test-1',webhookUrl:'',hasWebhookUrl:true});
      return {webhookEndpoints:structuredClone(rows),selectedWebhookId:'test-1'};
    };
    overviewFixture.push();
  });
  const find=s=>page.locator(s), click=s=>find(s).click();
  await click('[data-tab=notifications]');
  await expect(find('#notice-home .ui-small-title')).toHaveText(['通知通道','通知设置']);
  await expect(find('#notice-options .entity-row')).toHaveCount(4);
  await expect(find('#notice-channels .row-title').first()).toHaveText('手机 App');
  await expect(find('#notice-channels .entity-row')).toHaveCount(2);
  await click('[data-channel=bark] .ghost-icon-btn');
  await click('#test-bark');
  await expect(find('#bark-detail')).toContainText('Test timeout');
  await click('#test-bark');
  await expect(find('#bark-detail')).toContainText('测试请求已接受');
  await page.keyboard.press('Escape');
  await expect(find('[data-channel=bark]')).toContainText('测试请求已接受');
  await click('#notice-add');
  await expect(find('#bark-add')).toBeDisabled();
  await click('#ntfy-add');
  await click('#generate-topic');
  const topic=await find('#ntfy-topic').inputValue();
  await click('#notice-form > .dialog-actions [type=submit]');
  await expect(find('#notice-dialog')).toBeHidden();
  await click('[data-channel=ntfy] input');
  await expect(find('[data-channel=ntfy]')).toContainText('未启用');
  await click('#notice-add');
  await click('#webhook-add');
  await find('#webhook-name').fill('Ops');
  await find('#webhook-url').fill('https://example.test/hook');
  await click('#webhook-save');
  await expect(find('#notice-dialog')).toBeHidden();
  await expect(find('[data-channel="webhook:test-1"]')).toContainText('Ops');
  await click('[data-channel="webhook:test-1"] input');
  await click('#security-enabled');
  await click('#notice-content');
  await click('#include-answer');
  await click('#notice-form > .dialog-actions [type=submit]');
  await expect(find('#notice-summary')).toHaveText('聊天标题和回答预览');
  const submitted=await page.evaluate(()=>overviewFixture.calls.notices);
  expect(submitted.map(x=>x.patch)).toEqual([{enabled:true,server:'https://ntfy.sh',topic,token:'',clearToken:false,createChannel:'ntfy'},{enabled:false},{securityEnabled:false},{includeAnswer:true}]);
  expect(submitted.every(x=>x.directory==='/fixture')).toBe(true);
  expect(await page.evaluate(()=>overviewFixture.calls.logins)).toEqual([]);
  await expect(find('#save-bar')).toBeHidden();
  await page.setViewportSize({width:820,height:640});
  await click('[data-set-language=en]');
  await page.emulateMedia({colorScheme:'dark',reducedMotion:'reduce'});
  await click('[data-set-theme=dark]');
  await click('#toast-close');
  await expect(find('#notice-home .ui-small-title')).toHaveText(['Notification channels','Notification settings']);
  await expectNoOverflow(find('html'));
  await page.screenshot({path:info.outputPath('notifications-dark.png'),fullPage:true});
  await click('[data-channel=ntfy] .ghost-icon-btn');
  await expect(find('#ntfy-topic')).toHaveValue(topic);
  await page.evaluate(()=>{
    overviewFixture.snapshot.dataDir='/another-profile';
    overviewFixture.snapshot.notifications={mobileEnabled:true,enabled:false,server:'https://ntfy.sh',topic:''};
    overviewFixture.push();
  });
  await expect(find('#notice-dialog')).toBeHidden();
  await expect(find('#ntfy-topic')).toHaveValue('');
  await expect(find('#notice-channels .entity-row')).toHaveCount(1);
  await check();
});

test('maintenance saves independently, switches among general, updates and logs and isolates profiles', async ({page, browserName, viewport}, info) => {
  const verify = await openOverview(page, browserName);
  const find = selector => page.locator(selector);
  const click = selector => find(selector).click();
  const shot = async name => {
    await expectNoOverflow(find('html'));
    await info.attach(name, {body: await page.screenshot(), contentType:'image/png'});
  };
  await page.evaluate(() => {
    const {snapshot} = overviewFixture;
    snapshot.loginStartup = {supported:true, enabled:false};
    snapshot.update = {current:'2.2.3', state:'available', version:'2.3.0', candidateId:'test', notes:'Release notes'};
    window.opened = [];
    bridgeDesktop.open = async name => opened.push(name);
    bridgeDesktop.checkUpdate = async ({channel}) => {
      snapshot.update = {current:'2.2.3', state:'current', channel};
    };
    render(structuredClone(snapshot));
  });
  await click('[data-tab=advanced]');
  const segments = find('#maintenance-tabs [data-jump]');
  await expect(segments).toHaveText(['常规', '更新', '日志']);
  await expect(find('#refresh-logs')).toBeHidden();
  const centered = () => segments.evaluateAll(items => items.every(button => {
    const range = document.createRange();
    range.selectNodeContents(button.firstChild);
    const label = range.getBoundingClientRect(), box = button.getBoundingClientRect();
    return Math.abs(label.left + label.width/2 - box.left - box.width/2) <= 1;
  }));
  expect(await centered()).toBe(true);
  await expect(find('#maintenance-tabs [data-jump=advanced]')).toHaveAttribute('aria-pressed', 'true');
  await expect(find('[data-panel=advanced] .ui-card')).toHaveCount(1);
  await click('#login-startup');
  await expect(find('#auto-start')).toBeChecked();
  await expect(find('#auto-start')).toBeDisabled();
  await click('#login-startup');
  await click('#auto-start');
  expect(await page.evaluate(()=>overviewFixture.calls.startup)).toEqual([
    {value:{autoStart:true,loginStartup:true},dataDir:'/fixture'},
    {value:{autoStart:true,loginStartup:false},dataDir:'/fixture'},
    {value:{autoStart:false},dataDir:'/fixture'},
  ]);
  await expect(find('#save-bar')).toBeHidden();
  await shot('home');
  await click('#row-data-dir');
  await expect(find('#directory-path')).toHaveText('/fixture');
  await click('#open-data');
  await click('#row-file-limit');
  await expect(find('#file-limit')).toHaveValue('60');
  await find('#file-limit').fill('0');
  await click('#file-limit-form [type=submit]');
  await expect(find('#file-limit-dialog')).toBeVisible();
  await find('#file-limit').fill('123');
  await click('#file-limit-form [type=submit]');
  await expect(find('#file-limit-value')).toHaveText('123 MiB');
  expect(await page.evaluate(()=>overviewFixture.calls.transfer)).toEqual([{value:{clickDownloadMiB:123},dataDir:'/fixture'}]);
  await click('[data-tab=overview]');
  await click('#update-banner');
  await expect(find('#page-title')).toHaveText('应用与维护');
  await expect(find('#page-back')).toBeHidden();
  await expect(find('#maintenance-tabs [data-jump=updates]')).toBeFocused();
  await expect(find('#update-versions')).toBeVisible();
  await expect(find('#update-cache')).toBeVisible();
  await expect(find('#maintenance-updates dialog, #maintenance-updates details')).toHaveCount(0);
  await expect(find('#check-update')).toBeHidden();
  await expect(find('#install-update')).toBeVisible();
  await shot('available');
  await click('#channel-preview');
  await expect(find('#channel-preview')).toHaveAttribute('aria-pressed','true');
  await expect(find('#check-update')).toBeVisible();
  await page.evaluate(()=>{snapshot.update={...snapshot.update,state:'downloading',received:35,total:100};updates.render();});
  await expect(find('#refresh-update')).toBeDisabled();
  await expect(find('#update-progress')).toHaveJSProperty('value',35);
  await expect(find('.upd-actions:has(#install-update)')).toBeHidden();
  await expect(find('#update-versions-download')).toBeDisabled();
  await page.evaluate(()=>{snapshot.update={...snapshot.update,state:'downloaded',version:'2.3.0'};updates.render();});
  await expect(find('#install-update')).toHaveText('重启并安装');
  await click('#update-releases');
  expect(await page.evaluate(()=>opened)).toEqual(['data','releases']);
  await click('#maintenance-tabs [data-jump=logs]');
  await expect(find('#log-output')).toHaveText('fixture log');
  await expect(find('#copy-logs')).toHaveCount(0);
  const aligned = () => page.evaluate(() => {
    const center = node => { const box = node.getBoundingClientRect(); return box.y + box.height/2; };
    return Math.abs(center(document.querySelector('#maintenance-tabs [data-jump=logs]')) -
      center(document.querySelector('#refresh-logs'))) <= 1;
  });
  expect(await aligned()).toBe(true);
  await click('#maintenance-tabs [data-jump=advanced]');
  await expect(find('#refresh-logs')).toBeHidden();
  await expect(find('#row-data-dir')).toBeVisible();
  await click('#maintenance-tabs [data-jump=updates]');
  await expect(find('#update-cache-list')).toBeAttached();
  await click('[data-tab=overview]');
  await click('[data-jump=logs]:visible');
  await expect(find('#log-output')).toHaveText('fixture log');
  await page.evaluate(()=>bridgeDesktop.logs=async()=>({text:'new log'}));
  await click('#refresh-logs');
  await expect(find('#log-output')).toHaveText('new log');
  expect(await find('#log-output').evaluate(node => getComputedStyle(node).userSelect)).not.toBe('none');
  await click('[data-set-language=en]');
  expect(await aligned()).toBe(true);
  expect(await centered()).toBe(true);
  await click('[data-set-theme=dark]');
  await page.emulateMedia({colorScheme:'dark'});
  await expect(find('.log-card')).toHaveCSS('border-radius','22px');
  await expect(find('#log-output')).toHaveCSS('border-radius','14px');
  await expect(find('.log-card')).not.toHaveCSS('background-color','rgb(255, 255, 255)');
  await shot('logs-dark');
  await click('#maintenance-tabs [data-jump=advanced]');
  await expect(find('#row-file-limit')).toContainText('File transfer size limit');
  await shot('home-dark');
  await click('#row-file-limit');
  await shot('limit-dark');
  if (viewport.width < 480) {
    const rect = await find('#file-limit-dialog').boundingBox();
    expect(rect.y + rect.height).toBeCloseTo(viewport.height,0);
  }
  await page.keyboard.press('Escape');
  await page.evaluate(()=>bridgeDesktop.choose=async()=>overviewFixture.snapshot.dataDir='/new');
  await click('#row-data-dir');
  await click('#choose-data');
  await expect(find('#data-dir')).toHaveText('/new');
  await expect(find('#log-output')).toBeEmpty();
  await verify();
});

test('client directory shows phone scope and CLI-only access with the home summary', async ({page, browserName}, info) => {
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
  await expect(list.locator('.client-row')).toHaveCount(4);
  await expect(list.locator('#client-scan-status')).toBeHidden();
  await expect(list.locator('[data-client-id="codex"] [role="status"]')).toContainText('CLI 可用');
  await expect(list).not.toContainText('undefined');
  for (const [width, language, colorScheme] of [[1140,'zh','light'], [820,'en','dark']]) {
    await page.setViewportSize({width, height: 740});
    await page.emulateMedia({colorScheme, reducedMotion: 'reduce'});
    await page.locator('[data-set-theme="' + colorScheme + '"]').click();
    await page.locator('[data-set-language="' + language + '"]').click();
    await expectNoOverflow(list);
    await expectNoOverflow(list.locator('.client-list'));
    const positions = await list.locator('.client-row .ui-switch').evaluateAll(nodes => nodes.map(n => n.getBoundingClientRect().x));
    expect(Math.max(...positions) - Math.min(...positions)).toBeLessThan(1);
    expect(await list.locator('button').evaluateAll(nodes => nodes.every(n => n.scrollWidth <= n.clientWidth + 1))).toBe(true);
    await page.screenshot({path: info.outputPath('clients-' + language + '.png')});
  }
  await list.locator('[data-manage-client="codex"]').last().click();
  await expect(page.locator('[data-client-tab]')).toHaveText(['Accounts & API','Quota & alerts','App & paths']);
  await page.locator('[data-client-tab="quota"]').click();
  await expect(page.locator('#quota-continue-setting')).toBeVisible();
  const header = page.locator('#client-config-header');
  await expect(header).toContainText('VS Code');
  await expectNoOverflow(header);
  await header.getByRole('button', {name:'App & paths'}).click();
  await expect(page.locator('#codex-home')).toBeVisible();
  await page.locator('.client-config-back').click();
  await expect(list).toBeVisible();
  await expect(list.locator('[data-manage-client="codex"]')).toBeFocused();
  await list.locator('[data-manage-client^="codex:"]').click();
  await expect(header.locator('h2')).toHaveText('工作 · Codex');
  await expect(header.locator('[data-client-tab]')).toHaveText(['Accounts & API','Quota & alerts']);
  await page.locator('[data-client-tab="quota"]').click();
  const reminders=page.locator('#accounts-content .account-reminder:visible');
  await expect(reminders).toHaveCount(6);
  await expect(reminders.getByRole('checkbox')).toHaveCount(6);
  await expect(page.locator('#codex-home')).toBeHidden();
  await expect(header.getByRole('button', {name:'App & paths'})).toHaveCount(0);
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
    ['claude','Claude Code','CLI 账号','#cli-access-claude-content'],
    ['deepseek','DeepSeek','手动绑定','[data-desktop-action="bind-deepseek-plugin"]'],
    ['zcode','ZCode','连接方式','[data-zcode-official]'],
    ['antigravity','Antigravity','会话设置','[data-antigravity-management]'],
  ]) {
    const manage = page.locator('[data-manage-client="'+id+'"]');
    await manage.click();
    await expect(header.locator('h2')).toHaveText(name);
    await header.getByRole('button', {name:jump, exact:true}).click();
    await expect(page.locator(target)).toBeVisible();
    if (id === 'deepseek') {
      await header.getByRole('button', {name:'连接与插件'}).click();
      await page.locator('[data-deepseek-home]').fill('/fixture/test');
      await header.getByRole('button', {name:'官方 Web'}).click();
      await expect(page.locator('[data-harness-state]')).toBeVisible();
      await expect(page.locator('[data-deepseek-home]')).toBeHidden();
      await page.evaluate(()=>desktopConnections.refresh());
      await header.getByRole('button',{name:'连接与插件'}).click();
      await expect(page.locator('[data-deepseek-home]')).toHaveValue('/fixture/test');
    }
    await expectNoOverflow(header);
    await page.locator('.client-config-back').click();
    await expect(manage).toBeFocused();
    await expect(header).toBeHidden();
  }
  await finish();
});
