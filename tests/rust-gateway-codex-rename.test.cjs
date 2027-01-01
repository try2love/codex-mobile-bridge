'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const read = relative => fs.readFileSync(path.join(root, relative), 'utf8');

test('Rust Gateway Codex rename keeps the original menu and adds a stable request ID only for Rust', () => {
  const app = read('web/shell/app.js');
  const api = read('rust/gateway/src/api.rs');
  assert.match(app, /const rustRename=provider==='codex'&&access\.gateway==='rust'/);
  assert.match(app, /rustRename\?\{id:renameIds\.get\(title\)\}:\{\}/);
  assert.match(api, /\.route\("\/api\/sessions\/\{id\}\/rename", post\(rename\)\)/);
  assert.match(api, /struct RenameRequest/);
  assert.match(api, /Operation::Rename/);
  assert.match(api, /rename_result_unknown/);
});
