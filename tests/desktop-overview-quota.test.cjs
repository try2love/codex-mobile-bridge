'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

function fixture() {
  const document = {hidden: false};
  const timers = new Set();
  const Widgets = vm.runInNewContext(fs.readFileSync(path.join(__dirname,
    '../desktop/features/overview/widgets.js'), 'utf8') + '\nOverviewWidgets', {
    document, setTimeout(fn) { timers.add(fn); return fn; }, clearTimeout(fn) { timers.delete(fn); },
  });
  const calls = [];
  const root = {hidden: false, querySelector: () => ({})};
  const api = {
    accounts: async ({action}) => { calls.push('codex:' + action); return {current: {status: 'checking'}}; },
    desktopSessions: async ({operation}) => { calls.push('deepseek:' + operation); return {accounts: [{id: 'user'}]}; },
  };
  const panel = new Widgets({root, api});
  panel.data = {};
  panel.renderAccount = panel.renderActivity = () => {};
  const clients = [{id: 'codex', enabled: true}, {id: 'deepseek', enabled: true}];
  panel.clientStatus = null;
  panel.observeClients(clients);
  return {panel, document, root, calls, clients, timers};
}

test('late inventory cannot start quota reads behind another page', async () => {
  const {panel, root, calls, clients} = fixture();
  root.hidden = true;
  panel.observeClients(clients.slice(1));
  await new Promise(setImmediate);
  assert.deepEqual(calls, []);
  root.hidden = false;
  await panel.readActiveQuota(panel.data);
  assert.deepEqual(calls, ['deepseek:list', 'deepseek:details']);
});

for (const change of ['minimize', 'switch']) {
  test('quota lookup stops after a delayed client list on ' + change, async () => {
    const {panel, document, calls} = fixture();
    panel.selectedQuotaId = 'deepseek';
    const read = panel.readActiveQuota(panel.data);
    if (change === 'minimize') document.hidden = true;
    else panel.selectedQuotaId = 'codex';
    await read;
    assert.deepEqual(calls, ['deepseek:list']);
    document.hidden = false;
    panel.selectedQuotaId = 'deepseek';
    await panel.readActiveQuota(panel.data);
    assert.deepEqual(calls, ['deepseek:list', 'deepseek:list', 'deepseek:details']);
  });
}

test('switching away from Codex stops its pending identity retry chain', async () => {
  const {panel, timers, calls} = fixture();
  await panel.readActiveQuota(panel.data);
  assert.equal(timers.size, 1);
  panel.selectedQuotaId = 'deepseek';
  for (let i = 0; timers.size && i < 15; i++) {
    const [next] = timers;
    timers.delete(next);
    next();
    await new Promise(setImmediate);
  }
  assert.deepEqual(calls, ['codex:list']);
  panel.selectedQuotaId = 'codex';
  await panel.readActiveQuota(panel.data);
  assert.equal(timers.size, 1);
  assert.deepEqual(calls, ['codex:list', 'codex:list']);
});

test('delayed Codex list cannot fetch details for the old selection', async () => {
  const {panel, calls} = fixture();
  panel.api.accounts = async ({action}) => {
    calls.push('codex:' + action);
    return {current: {status: 'ready', kind: 'chatgpt'}, activeId: 'a',
      loginAccount: {id: 'a', accountKey: 'example'}};
  };
  const read = panel.readActiveQuota(panel.data);
  panel.selectedQuotaId = 'deepseek';
  await read;
  assert.deepEqual(calls, ['codex:list']);
  panel.selectedQuotaId = 'codex';
  await panel.readActiveQuota(panel.data);
  assert.deepEqual(calls, ['codex:list', 'codex:list', 'codex:details']);
});
