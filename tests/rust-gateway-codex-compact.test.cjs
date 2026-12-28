'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const read = relative => fs.readFileSync(path.join(root, relative), 'utf8');

test('Rust Codex compaction keeps the original control and uses the native receipt path', () => {
  const api = read('rust/gateway/src/api.rs');
  const live = read('rust/codex/src/live.rs');
  const desktop = read('rust/desktop/src/desktop.rs');
  const adapter = read('rust/desktop/adapter.js');
  assert.match(api, /\.route\("\/api\/sessions\/\{id\}\/compact", post\(compact\)\)/);
  assert.match(api, /struct CompactRequest/);
  assert.match(api, /Operation::Compact/);
  assert.match(api, /compact_result_unknown/);
  assert.match(live, /"thread\/compact\/start"/);
  assert.match(live, /context compaction result could not be confirmed/);
  assert.match(desktop, /"codexSessionCompact" => self\.codex_session_compact/);
  assert.match(adapter, /'codexSessionCompact'/);
});
