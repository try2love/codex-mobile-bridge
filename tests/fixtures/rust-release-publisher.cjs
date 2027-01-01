'use strict';

const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');
const {generateKeyPairSync} = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

// Keep the production trust anchor immutable. Only the copied publisher sees
// this key, and only the ignored Rust integration test reads the test DER.
function createPublisher(root) {
  const {publicKey, privateKey} = generateKeyPairSync('ed25519');
  const scripts = path.join(root, 'scripts');
  const keys = path.join(root, 'desktop/features/updates');
  fs.mkdirSync(scripts);
  fs.mkdirSync(keys, {recursive: true});
  fs.writeFileSync(path.join(keys, 'update-public-key.pem'), publicKey.export({type: 'spki', format: 'pem'}));
  fs.writeFileSync(path.join(root, 'test-publisher.der'), publicKey.export({type: 'spki', format: 'der'}));
  fs.copyFileSync(require.resolve('../../package.json'), path.join(root, 'package.json'));
  for (const name of ['sign-rust-update.cjs', 'package-rust-update-manifest.cjs']) {
    fs.copyFileSync(path.join(__dirname, '../../scripts', name), path.join(scripts, name));
  }
  return {publicKey, privateKey, script: path.join(scripts, 'sign-rust-update.cjs')};
}

function roundTrip(source, root) {
  const {privateKey, script} = createPublisher(root);
  const packages = path.join(root, 'packages');
  fs.cpSync(source, packages, {recursive: true});
  const notes = path.join(root, 'notes.md');
  fs.writeFileSync(notes, '隔离发行验证\n');
  const key = privateKey.export({type: 'pkcs8', format: 'pem'});
  for (const input of [notes, '--windows-install']) {
    execFileSync(process.execPath, [script, packages, input], {
      env: {...process.env, CMB_UPDATE_SIGNING_KEY: key}, stdio: 'inherit',
    });
  }
  const report = execFileSync('cargo', [
    'test', '--locked', '-p', 'bridge-desktop', '--bin', 'bridge-desktop',
    'updates::tests::release::isolated_node_publisher_round_trip', '--', '--ignored', '--exact',
  ], {
    cwd: path.resolve(__dirname, '../..'), env: {...process.env, CMB_TEST_RUST_RELEASE: root},
    stdio: ['ignore', 'pipe', 'inherit'], encoding: 'utf8',
  });
  process.stdout.write(report);
  assert.match(report, /test result: ok\. 1 passed; 0 failed/);
}

if (require.main === module) {
  assert.equal(process.argv.length, 3, 'Expected the assembled Rust release directory');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'cmb-publisher-'));
  try {
    roundTrip(process.argv[2], root);
  } finally {
    fs.rmSync(root, {recursive: true, force: true});
  }
}

module.exports = {createPublisher};
