'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const read = relative => fs.readFileSync(path.join(root, relative), 'utf8');

test('Rust Codex deletion keeps the original confirmation flow and a single-owner scope', () => {
  const app = read('web/shell/app.js');
  const api = read('rust/gateway/src/api.rs');
  const live = read('rust/codex/src/live.rs');
  const server = read('rust/gateway/src/server.rs');
  const desktop = read('rust/desktop/src/desktop.rs');
  const adapter = read('rust/desktop/adapter.js');
  assert.match(app, /result\.status!=='confirmed'/);
  assert.match(app, /snapshot\.scope/);
  assert.match(api, /delete_preview/);
  assert.match(api, /delete_write/);
  assert.match(api, /Operation::Delete/);
  assert.match(api, /delete_result_unknown/);
  assert.match(live, /"thread\/delete"/);
  assert.match(live, /删除范围必须只包含当前会话/);
  assert.match(live, /inspect_loaded_thread\([\s\S]*?self\.owner\.thread\.thread_id/);
  assert.match(api, /unknown_deletions/);
  assert.match(api, /confirm_deletion_retries/);
  assert.match(server, /lock_delete/);
  assert.match(desktop, /"codexSessionDelete" => self\.codex_session_delete/);
  assert.match(adapter, /'codexSessionDelete'/);
});
