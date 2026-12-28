'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const read = relative => fs.readFileSync(path.join(root, relative), 'utf8');

test('Tauri reuses the original desktop overview structure without migration-only cards', () => {
  const html = read('desktop/index.html');
  for (const marker of [
    'id="hero-card"',
    'id="clients-title"',
    'id="entrances-title"',
    'id="overview-quota-title"',
    'id="overview-activity-title"',
    'id="overview-devices-title"',
    'id="overview-transfer-title"',
  ]) assert.ok(html.includes(marker), 'missing original UI marker: ' + marker);
  for (const marker of [
    'overview-zcode-official',
    'overview-wsl-legacy-targets',
    'client-install-card',
    'overview-codex-sessions',
    'Tauri 专用',
  ]) assert.equal(html.includes(marker), false, 'unexpected migration-only UI marker: ' + marker);
});

test('Tauri disables unsupported Gateway actions without replacing original markup', () => {
  const renderer = read('desktop/shell/renderer.js');
  assert.match(renderer, /const gatewayActionsAvailable=api.desktopServiceMode!=='cli-only'/);
  assert.match(renderer, /!gatewayActionsAvailable||blocked/);
  assert.match(renderer, /!gatewayActionsAvailable||networkApplying/);
  assert.match(renderer, /!gatewayActionsAvailable||!running/);
  assert.ok(renderer.includes("if(!gatewayActionsAvailable){$('hero-port-chip').disabled=true"));
  assert.equal(renderer.includes('data-desktop-service-only'), false);
});

test('Tauri keeps the original quota-continuation markup without calling an unavailable action', () => {
  const html = read('desktop/index.html');
  const renderer = read('desktop/shell/renderer.js');
  assert.ok(html.includes('id="quota-continue-setting"'));
  assert.ok(html.includes('额度恢复后自动继续'));
  assert.ok(renderer.includes("const quotaContinuationAvailable=api.desktopServiceMode!=='cli-only'"));
  assert.ok(renderer.includes("if(!quotaContinuationAvailable&&$('quota-continue-enabled'))$('quota-continue-enabled').disabled=true;"));
  assert.ok(renderer.includes('const refreshQuota=()=>quotaContinuationAvailable?quotaContinuationToggle.refresh():undefined;'));
  assert.ok(renderer.includes("if(name==='accounts'&&quotaContinuationAvailable)quotaContinuationToggle?.refresh();"));
  assert.doesNotMatch(renderer, /Rust 预览|Rust preview/);
});

test('Tauri keeps the original transfer fieldset disabled without reading a Gateway policy', () => {
  const field = {};
  let ready;
  const api = {desktopServiceMode: 'cli-only', transferSettings: () => assert.fail('unexpected Gateway call')};
  require('node:vm').runInNewContext(read('desktop/features/files/settings.js'), {
    window: {bridgeDesktop: api}, document: {querySelector: () => ({})},
    BridgeFileActions: {mountSettings(_panel, _request, options) { ready = options.ready; return field; }},
  });
  assert.equal(field.id, 'file-transfer-settings');
  assert.equal(field.disabled, true);
  assert.equal(ready(), false);
});

test('account preflight stays Rust-only and cannot enable account switching UI', () => {
  const desktop = read('rust/desktop/src/desktop.rs');
  const main = read('rust/desktop/src/main.rs');
  const renderer = read('desktop/shell/renderer.js');
  const adapter = read('rust/desktop/adapter.js');
  const html = read('desktop/index.html');
  assert.ok(main.includes('mod account_switch_admission;'));
  assert.ok(desktop.includes('crate::account_switch_admission::evaluate(&admission)'));
  assert.ok(desktop.includes('"codexAccountSwitchPreflight" => self.codex_account_switch_preflight(value).await'));
  assert.ok(desktop.includes('"canSwitch":false'));
  assert.ok(adapter.includes("'codexAccountSwitchPreflight'"));
  assert.doesNotMatch(renderer + html, /codexAccountSwitchPreflight/);
});

test('the original accounts model control maps to the owner-gated Rust catalog', () => {
  const accounts = read('web/features/accounts/accounts.js');
  const desktop = read('rust/desktop/src/desktop.rs');
  const renderer = read('desktop/shell/renderer.js');
  const adapter = read('rust/desktop/adapter.js');
  assert.ok(accounts.includes("section:'models'"));
  assert.ok(desktop.includes('section == AccountDetailsSection::Models'));
  assert.ok(desktop.includes('let catalog = Self::catalog_at(home).await?;'));
  const catalog = desktop.slice(desktop.indexOf('async fn catalog_at('), desktop.indexOf('async fn codex_preflight('));
  assert.match(catalog, /Self::preflight_at[\s\S]*preflight\["status"\] != "ready"[\s\S]*Codex::new\(home\.to_owned\(\)\)\.account_model_catalog\(\)/);
  assert.ok(desktop.includes('codex_account_model_catalog_projection'));
  assert.ok(adapter.includes("'accounts'"));
  assert.doesNotMatch(renderer, /codexAccountModel|modelCatalogTauri/);
});

test('SSH send and stop stay backend actions without adding migration-only UI', () => {
  const adapter = read('rust/desktop/adapter.js');
  const desktop = read('rust/desktop/src/desktop.rs');
  const remote = read('rust/desktop/src/remote.rs');
  const renderer = read('desktop/shell/renderer.js');
  const html = read('desktop/index.html');
  for (const action of ['codexRemoteSend', 'codexRemoteStop']) {
    assert.ok(adapter.includes("'" + action + "'"));
    assert.ok(desktop.includes('"' + action + '" =>'));
    assert.ok(remote.includes('pub async fn ssh_'));
    assert.equal(renderer.includes(action), false);
    assert.equal(html.includes(action), false);
  }
  assert.ok(remote.includes('MAX_CONCURRENT_SSH_WRITES: usize = 1'));
  assert.ok(remote.includes('SSH_WRITE_TIMEOUT: Duration = Duration::from_secs(30)'));
});

test('the Tauri resource build clears stale generated frontend files first', () => {
  const build = read('rust/desktop/build.rs');
  assert.ok(build.includes('remove_dir_all(output)'));
  assert.ok(build.indexOf('remove_dir_all(output)') < build.indexOf('collect(root, Path::new(file)'));
});

test('Tauri opens the original desktop window at the Electron default dimensions', () => {
  const config = JSON.parse(read('rust/desktop/tauri.conf.json'));
  const electronMain = read('desktop/main.cjs');
  const window = config.app.windows.find(candidate => candidate.label === 'main');
  assert.ok(window);
  for (const [key, value] of Object.entries({width: 1100, height: 850, minWidth: 820, minHeight: 640})) {
    assert.equal(window[key], value, 'unexpected Tauri ' + key);
    assert.match(electronMain, new RegExp(key + ':' + value + '(?:,|\})'));
  }
  assert.equal(window.title, 'Codex Mobile Bridge');
});

test('Tauri keeps the native title synchronized with the original localized page title', () => {
  const adapter = read('rust/desktop/adapter.js');
  const renderer = read('desktop/shell/renderer.js');
  const config = JSON.parse(read('rust/desktop/tauri.conf.json'));
  assert.ok(adapter.includes('tauriWindow.getCurrentWindow().setTitle(title)'));
  assert.ok(renderer.includes("function syncNativeTitle(){if(typeof api.setTitle==='function')void api.setTitle(document.title).catch(()=>{});}"));
  assert.equal(renderer.split('syncNativeTitle();').length - 1, 2);
  assert.ok(config.app.security.capabilities
    .find(capability => capability.identifier === 'local-console')
    .permissions.includes('core:window:allow-set-title'));
  const zcodeLogin = config.app.security.capabilities.find(capability => capability.identifier === 'zcode-login');
  assert.ok(zcodeLogin);
  assert.equal(zcodeLogin.permissions.includes('core:window:allow-set-title'), false);
});

test('original clients page separates readonly installations from removable local profiles in Tauri', () => {
  const desktop = read('rust/desktop/src/desktop.rs');
  const inventory = read('rust/desktop/src/client_inventory.rs');
  assert.ok(desktop.includes('crate::client_inventory::snapshot('));
  assert.ok(inventory.includes('let snapshot = bridge_platform::client_install_snapshot()'));
  assert.ok(inventory.includes('filter(|client| client.installed)'));
  assert.ok(inventory.includes('crate::client_profiles::client_row'));
  assert.ok(inventory.includes('"selectable": false'));
  assert.ok(inventory.includes('"connected": false'));
  assert.ok(inventory.includes('"running": false'));
  assert.ok(inventory.includes('"gatewayRunning": false'));
  assert.match(inventory, /row\["connectionMode"\] = json!\("official-remote"\)/);
  assert.match(inventory, /row\["connectionModes"\] = json!\(\[\{\s*"id":"official-remote"/);
  assert.doesNotMatch(inventory, /Rust.{0,40}迁移|尚未迁移|Tauri 不会自动接入/);
  assert.ok(inventory.includes('仅支持本机只读查看。'));
  assert.ok(inventory.includes('暂不可用。'));
  assert.ok(desktop.includes('"desktopSessions" if value["action"] == "scan"'));
  assert.ok(desktop.includes('"setup":true,"inventoryOnly":false'));
});

test('original Codex accounts form keeps archive edits separate from ticketed native selection', () => {
  const accounts = read('web/features/accounts/accounts.js');
  const apiAccounts = read('rust/desktop/src/desktop/api_accounts.rs');
  const html = read('desktop/index.html');
  assert.ok(accounts.includes('hasApiArchive(snapshot=this.value)'));
  assert.ok(accounts.includes('expectedRevision:this.value.apiArchiveRevision'));
  assert.ok(apiAccounts.includes('"apiArchiveRevision"'));
  assert.ok(apiAccounts.includes('"apiArchiveOnly":true'));
  assert.ok(apiAccounts.includes('"canSwitch":false'));
  assert.ok(accounts.includes('canSelectNative(row)'));
  assert.ok(apiAccounts.includes('self.codex_select(entry, revision, request)'));
  assert.doesNotMatch(html, /api-archive|codex-api-archive/i);
});
