'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const read = relative => fs.readFileSync(path.join(root, relative), 'utf8');

test('Tauri exposes one exact WSL text-send action through the typed desktop adapter', () => {
  const adapter = read('rust/desktop/adapter.js');
  const desktop = read('rust/desktop/src/desktop.rs');
  assert.equal((adapter.match(/'codexWslSend'/g) || []).length, 1);
  assert.match(desktop, /"codexWslSend"\s*=>\s*self\.codex_wsl_send\(value\)\.await/);
  assert.match(desktop, /async fn codex_wsl_send\(&self, value: Value\)/);
  assert.match(desktop, /self\.remote\.wsl_send_text\(target, value\)\.await/);
});

test('WSL send accepts only HostId, thread, stable request ID and bounded text', () => {
  const remote = read('rust/desktop/src/remote.rs');
  const start = remote.indexOf('struct WslSendRequest');
  const end = remote.indexOf('\n}', start);
  assert.ok(start >= 0 && end > start);
  const request = remote.slice(remote.lastIndexOf('#[derive', start), end);
  assert.match(request, /deny_unknown_fields/);
  for (const field of ['host_id: String', 'thread: Uuid', 'request: Uuid', 'text: String']) {
    assert.ok(request.includes(field), 'missing strict request field: ' + field);
  }
  assert.match(remote, /text\.len\(\) <= 30 \* 1024/);
  assert.match(remote, /character\.is_control\(\) && !matches!\(character, '\\n' \| '\\t'\)/);
  assert.match(remote, /ensure_wsl_distribution_running\(&target\.distribution\)\.await\?/);
});

test('helper send only targets an already-loaded owner and never replays unknown results', () => {
  const protocol = read('rust/transport/src/protocol.rs');
  const transport = read('rust/transport/src/target.rs');
  const helper = read('rust/remote/src/main.rs');
  const receipts = read('rust/remote/src/write_receipts.rs');
  assert.match(protocol, /const VERSION: u16 = 16/);
  assert.match(protocol, /Send\s*\{\s*thread: Uuid,\s*request: Uuid,\s*text: String/);
  assert.match(transport, /text\.len\(\) <= 30 \* 1024/);
  assert.match(transport, /character\.is_control\(\) && !matches!\(character, '\\n' \| '\\t'\)/);
  assert.equal(helper.match(/\.attach_loaded\(\)/g)?.length, 2);
  assert.doesNotMatch(helper, /\.resume\(Duration/);
  assert.match(helper, /self\.receipts\.reserve_send\(&owner, request, &text\)/);
  assert.match(helper, /Operation::Send\s*\{/);
  assert.match(receipts, /CREATE TABLE IF NOT EXISTS send_receipts/);
  assert.match(receipts, /Previous\(parse_delivery\(&outcome\)\?\)/);
  assert.match(receipts, /unknown send outcome is immutable/);
});

test('WSL send does not add or replace visible frontend markup', () => {
  const desktop = read('desktop/index.html');
  assert.equal(desktop.includes('wsl-send-card'), false);
  assert.equal(desktop.includes('overview-wsl-send'), false);
  assert.equal(read('desktop/shell/renderer.js').includes('codexWslSend'), false);
});
