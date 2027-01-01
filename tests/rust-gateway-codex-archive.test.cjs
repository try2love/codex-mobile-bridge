'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const read = relative => fs.readFileSync(path.join(root, relative), 'utf8');

test('Rust Codex archive reuses the original menu and requires a connected native owner', () => {
  const app = read('web/shell/app.js');
  const api = read('rust/gateway/src/api.rs');
  const live = read('rust/codex/src/live.rs');
  const desktop = read('rust/desktop/src/desktop.rs');
  const adapter = read('rust/desktop/adapter.js');
  assert.match(app, /const archiveAvailable=provider==='codex'&&access\.gateway==='rust'\?[\s\S]*view\.connected===true/);
  assert.match(app, /view\.status!=='active'\|\|caps\.stop===true/);
  assert.match(api, /\.route\("\/api\/sessions\/\{id\}\/archive", post\(archive\)\)/);
  assert.match(api, /Operation::Archive/);
  assert.match(api, /archive_result_unknown/);
  assert.match(live, /Operation::Archive\s*\{\s*archived,\s*disconnect,\s*\}/);
  assert.match(live, /if !disconnect/);
  assert.match(live, /if !archived \{\s*return self\.restore_archive/);
  assert.match(app, /view\.archived\?identity\.host==='local'&&caps\.unarchive===true/);
  assert.match(api, /live\.matches_listing\(session\)/);
  assert.match(live, /turn\/interrupt/);
  assert.match(live, /完整任务状态待核对/);
  assert.match(live, /"thread\/archive"/);
  assert.match(live, /"thread\/unarchive"/);
  assert.match(desktop, /"codexSessionArchive" => self\.codex_session_archive/);
  assert.match(adapter, /'codexSessionArchive'/);
});
