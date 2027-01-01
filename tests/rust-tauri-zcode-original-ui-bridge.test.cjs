'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const root = path.resolve(__dirname, '..');
const read = relative => fs.readFileSync(path.join(root, relative), 'utf8');

function adapterFixture(resolve) {
  const calls = [];
  const currentWindow = {setTitle: async () => {}};
  const context = vm.createContext({
    Promise,
    Error,
    Object,
    navigator: {platform: 'Win32'},
    window: {
      __TAURI__: {
        core: {
          invoke: async (command, payload) => {
            calls.push({command, payload});
            return resolve(command, payload);
          },
        },
        event: {listen: async () => async () => {}},
        window: {getCurrentWindow: () => currentWindow},
      },
    },
  });
  vm.runInContext(read('rust/desktop/adapter.js'), context);
  return {bridge: context.window.bridgeDesktop, calls};
}

function statusFor(action) {
  if (action === 'zcodeOfficialReadLink') return {configured: true, url: 'https://zcode.z.ai/remote/v4?sid=s&mid=m'};
  if (action === 'zcodeOfficialAuthStatus') return {configured: true, provider: 'zai', name: 'Safe Display Name'};
  if (action === 'zcodeOfficialLoginStatus') return {supported: true, state: 'idle', flowId: null, configured: true, connected: false};
  return {ready: true};
}

test('original ZCode panel state composes only redacted Rust status and link commands', async () => {
  const fixture = adapterFixture((_command, payload) => statusFor(payload.action));
  const state = await fixture.bridge.desktopSessions({action: 'zcode-official-state'});
  assert.deepEqual(JSON.parse(JSON.stringify(state)), {
    configured: true,
    loginSaved: true,
    legacyLoginSaved: false,
    browserLoginPending: false,
    accountName: 'Safe Display Name',
    provider: 'zai',
    link: 'https://zcode.z.ai/remote/v4?sid=s&mid=m',
    connected: false,
    supported: true,
    state: 'idle',
    reason: null,
  });
  assert.deepEqual(fixture.calls.map(call => call.payload.action).sort(), [
    'zcodeOfficialAuthStatus',
    'zcodeOfficialLoginStatus',
    'zcodeOfficialReadLink',
  ]);
  assert.equal(JSON.stringify(state).includes('jwt'), false);
  assert.equal(JSON.stringify(state).includes('token'), false);
});

test('original save, login, disconnect and forget actions map to typed Rust actions', async () => {
  const fixture = adapterFixture((_command, payload) => {
    if (payload.action === 'zcodeOfficialLoginStatus') {
      return {supported: true, state: 'pending', flowId: '4a5f14be-36c0-4a8e-a604-64b1206f10c2', configured: false, connected: false};
    }
    return statusFor(payload.action);
  });
  await fixture.bridge.desktopSessions({action: 'zcode-official-save', link: 'https://zcode.z.ai/remote/v4?sid=s&mid=m'});
  const login = await fixture.bridge.desktopSessions({action: 'zcode-official-login'});
  await fixture.bridge.desktopSessions({action: 'zcode-official-disconnect'});
  await fixture.bridge.desktopSessions({action: 'zcode-official-forget'});
  const commands = fixture.calls.map(call => call.payload.action);
  assert.equal(commands[0], 'zcodeOfficialSaveLink');
  assert.equal(fixture.calls[0].payload.value.link, 'https://zcode.z.ai/remote/v4?sid=s&mid=m');
  assert.ok(commands.includes('zcodeOfficialLoginStart'));
  assert.ok(commands.includes('zcodeOfficialDisconnect'));
  assert.ok(commands.includes('zcodeOfficialForget'));
  assert.equal(login.browserLoginPending, false);
  assert.match(login.reason, /登录窗口/);
  assert.equal(JSON.stringify(fixture.calls).includes('jwt'), false);
  assert.equal(JSON.stringify(fixture.calls).includes('receipt'), false);
});

test('read-only ZCode browse and history use typed commands without renderer paths', async () => {
  const fixture = adapterFixture((_command, payload) => payload.action);
  await fixture.bridge.desktopSessions({action: 'zcode-official-browse'});
  await fixture.bridge.desktopSessions({
    action: 'zcode-official-history', projectId: 'project-one', sessionId: 'sess-one',
    relayGeneration: 'relay-one', residency: 'cold',
    beforeRowId: 20, revision: 9, logEpoch: 'epoch-one', workspacePath: 'C:\\private',
  });
  assert.deepEqual(fixture.calls.map(call => call.payload.action), [
    'zcodeOfficialBrowse', 'zcodeOfficialHistory',
  ]);
  assert.equal(fixture.calls[0].payload.value, null);
  assert.deepEqual(JSON.parse(JSON.stringify(fixture.calls[1].payload.value)), {
    projectId: 'project-one', sessionId: 'sess-one', beforeRowId: 20, revision: 9, logEpoch: 'epoch-one',
    relayGeneration: 'relay-one',
  });
  assert.equal(JSON.stringify(fixture.calls).includes('workspacePath'), false);
});

test('legacy manual receipt and credential migration fail closed without invoking native commands', async () => {
  const fixture = adapterFixture(() => { throw new Error('unexpected invoke'); });
  await assert.rejects(fixture.bridge.desktopSessions({action: 'zcode-official-migrate'}), /重新登录/);
  await assert.rejects(fixture.bridge.desktopSessions({action: 'zcode-official-browser-login'}), /系统浏览器回调尚未接入/);
  await assert.rejects(fixture.bridge.desktopSessions({action: 'zcode-official-login-receipt', receipt: 'secret'}), /不接受外部手动回执/);
  assert.deepEqual(fixture.calls, []);
});

test('Tauri ZCode connect bypasses Gateway client toggles without changing original markup', () => {
  const source = read('desktop/features/clients/desktop-sessions.js');
  const start = source.indexOf('async selectConnectionMode(');
  const end = source.indexOf('async addClient(', start);
  assert.ok(start >= 0 && end > start);
  const method = source.slice(start, end);
  assert.ok(method.includes("this.api.desktopServiceMode==='cli-only'&&id==='zcode'&&mode==='official-remote'"));
  assert.ok(method.includes("this.api.desktopSessions({action:'zcode-official-connect'})"));
  assert.ok(method.indexOf("this.api.desktopSessions({action:'zcode-official-connect'})") < method.indexOf('this.toggleClient(id,true'));
  const html = read('desktop/index.html');
  assert.ok(html.includes('features/clients/desktop-sessions.js'));
  assert.equal(html.includes('overview-zcode-official'), false);
});
