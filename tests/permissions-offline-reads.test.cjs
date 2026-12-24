'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname, '../web/features/chat/permissions.js'), 'utf8');
const route = {provider:'claude', host:'local', session:'01a210fd-3c59-7c00-b093-1433e9d65e13'};
const account = '3cef10d4';
// 模拟原生离线存储：写入后对象经原生往返，key 顺序被重排（这里反转所有对象的 key）。
const reorder = value => {
  if (Array.isArray(value)) return value.map(reorder);
  if (!value || typeof value !== 'object') return value;
  const out = {};
  for (const key of Object.keys(value).reverse()) out[key] = reorder(value[key]);
  return out;
};
function setup() {
  let stored = null;
  const writes = [];
  const win = {
    BridgeOfflineComposer: {
      peek: () => stored,
      saveContext: (r, patch, acc) => { writes.push({r, patch, acc}); stored = {account: acc, context: reorder(patch)}; return Promise.resolve(null); },
    },
  };
  const context = {window: win, document: new EventTarget(), BridgeI18n: {t: v => v}, navigator: {onLine: true}};
  vm.runInNewContext(source, context);
  return {reads: vm.runInContext('OfflineComposerReads', context), writes};
}
const view = () => ({
  contextUsage: {usedTokens: 244609, contextWindow: 300000},
  contextUsageStatus: 'available',
  lastPromptContextUsage: {usedTokens: 244005, contextWindow: null, measurement: 'lastPrompt', model: 'claude-ds', compacted: false},
});
test('same usage content is not rewritten after the native store reorders keys', () => {
  const {reads, writes} = setup();
  reads.saveUsage(route, account, view());
  assert.equal(writes.length, 1);
  // 第二次内容相同、key 顺序被原生存储重排过：不能再写。
  reads.saveUsage(route, account, view());
  assert.equal(writes.length, 1);
  // 内部对象 key 顺序不同也算相同。
  const reordered = {
    lastPromptContextUsage: {compacted: false, model: 'claude-ds', measurement: 'lastPrompt', contextWindow: null, usedTokens: 244005},
    contextUsageStatus: 'available',
    contextUsage: {contextWindow: 300000, usedTokens: 244609},
  };
  reads.saveUsage(route, account, reordered);
  assert.equal(writes.length, 1);
});
test('changed usage content still writes and newer stamps win', () => {
  const {reads, writes} = setup();
  reads.saveUsage(route, account, view());
  const changed = view(); changed.contextUsage.usedTokens = 250000;
  reads.saveUsage(route, account, changed);
  assert.equal(writes.length, 2);
  // 内容相同但带了更晚的时间戳：写一次；更早的时间戳：忽略。
  reads.saveUsage(route, account, {...changed, contextUsage: {...changed.contextUsage, updatedAt: new Date(Date.now() + 60000).toISOString()}});
  assert.equal(writes.length, 3);
  reads.saveUsage(route, account, {...changed, contextUsage: {...changed.contextUsage, updatedAt: new Date(Date.now() - 60000).toISOString()}});
  assert.equal(writes.length, 3);
});
