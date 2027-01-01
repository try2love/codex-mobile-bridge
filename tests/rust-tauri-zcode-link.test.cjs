'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const root = path.join(__dirname, '..');

test('only the remote login window may submit the scoped ZCode completion command', () => {
  const config = JSON.parse(fs.readFileSync(path.join(root, 'rust/desktop/tauri.conf.json'), 'utf8'));
  const capabilities = config.app.security.capabilities;
  const login = capabilities.filter(capability => capability.permissions.includes('allow-zcode-login-complete'));
  assert.deepEqual(login.map(({platforms,remote})=>[platforms,remote.urls]), [
    [['macOS'], ['https://zcode.z.ai/remote/v4*']],
    [['windows','linux'], ['https://zcode.z.ai/']],
  ]);
  for (const capability of login) {
    assert.deepEqual(capability.windows, ['zcode-login']);
    assert.equal(capability.local, false);
    assert.deepEqual(capability.permissions, ['allow-zcode-login-complete']);
  }
  for (const capability of capabilities.filter(capability => !login.includes(capability))) {
    assert.equal(capability.remote, undefined);
  }
});

test('Tauri exposes ZCode link parsing as a local typed command', async () => {
  const calls = [];
  const context = vm.createContext({
    window: {__TAURI__: {
      core: {invoke: async (...args) => { calls.push(args); return {localMidVerified: false}; }},
      event: {listen: async () => () => {}},
    }},
    navigator: {platform: 'Win32'},
  });
  vm.runInContext(fs.readFileSync(path.join(root, 'rust/desktop/adapter.js'), 'utf8'), context);
  const request = {link: 'https://zcode.z.ai/remote/v4?sid=session-one&mid=machine-one'};
  const response = await context.window.bridgeDesktop.zcodeOfficialParseLink(request);
  assert.equal(response.localMidVerified, false);
  assert.deepEqual(JSON.parse(JSON.stringify(calls[0])), [
    'desktop_action', {action: 'zcodeOfficialParseLink', value: request},
  ]);
});

test('Tauri exposes ZCode link persistence without widening the request shape', async () => {
  const calls = [];
  const context = vm.createContext({
    window: {__TAURI__: {
      core: {invoke: async (...args) => { calls.push(args); return {configured: true}; }},
      event: {listen: async () => () => {}},
    }},
    navigator: {platform: 'Win32'},
  });
  vm.runInContext(fs.readFileSync(path.join(root, 'rust/desktop/adapter.js'), 'utf8'), context);
  await context.window.bridgeDesktop.zcodeOfficialSaveLink({link: 'https://zcode.z.ai/remote/v4?sid=s&mid=m'});
  await context.window.bridgeDesktop.zcodeOfficialReadLink(null);
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [
    ['desktop_action', {action: 'zcodeOfficialSaveLink', value: {link: 'https://zcode.z.ai/remote/v4?sid=s&mid=m'}}],
    ['desktop_action', {action: 'zcodeOfficialReadLink', value: null}],
  ]);
});

test('Tauri exposes explicit ZCode prepare/connect/disconnect without carrying login secrets', async () => {
  const calls = [];
  const context = vm.createContext({
    window: {__TAURI__: {
      core: {invoke: async (...args) => { calls.push(args); return {ready: true, tokenReturned: false}; }},
      event: {listen: async () => () => {}},
    }},
    navigator: {platform: 'Win32'},
  });
  vm.runInContext(fs.readFileSync(path.join(root, 'rust/desktop/adapter.js'), 'utf8'), context);
  await context.window.bridgeDesktop.zcodeOfficialAuthStatus(null);
  await context.window.bridgeDesktop.zcodeOfficialPrepare(null);
  await context.window.bridgeDesktop.zcodeOfficialConnect(null);
  await context.window.bridgeDesktop.zcodeOfficialDisconnect(null);
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [
    ['desktop_action', {action: 'zcodeOfficialAuthStatus', value: null}],
    ['desktop_action', {action: 'zcodeOfficialPrepare', value: null}],
    ['desktop_action', {action: 'zcodeOfficialConnect', value: null}],
    ['desktop_action', {action: 'zcodeOfficialDisconnect', value: null}],
  ]);
  assert.equal(JSON.stringify(calls).includes('jwt'), false);
});
