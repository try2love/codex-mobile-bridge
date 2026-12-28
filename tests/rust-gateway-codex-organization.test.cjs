'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const read = relative => fs.readFileSync(path.join(root, relative), 'utf8');

test('Rust Codex organization keeps the original sidebar and native identity checks', () => {
  const app = read('web/shell/app.js');
  const api = read('rust/gateway/src/api.rs');
  const live = read('rust/codex/src/live.rs');
  const desktop = read('rust/desktop/src/desktop.rs');
  const adapter = read('rust/desktop/adapter.js');
  assert.match(app, /sessionUrl\(chat\.id,'organization',identity\.host\)/);
  assert.match(api, /organization_read/);
  assert.match(api, /organization_write/);
  assert.match(api, /Operation::Organization/);
  assert.match(api, /organization_result_unknown/);
  assert.match(live, /"project\/list"/);
  assert.match(live, /"threadSection\/list"/);
  assert.match(live, /"thread\/metadata\/update"/);
  assert.match(live, /"thread\/section\/move"/);
  assert.match(desktop, /"codexSessionOrganization" => self\.codex_session_organization/);
  assert.match(adapter, /'codexSessionOrganization'/);
});
