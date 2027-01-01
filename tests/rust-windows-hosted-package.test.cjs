'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {createHash} = require('node:crypto');
const product = require('../package.json');
const {checkPayload} = require('../scripts/package-rust-windows-installer.cjs');
const hosted = 'resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted';
const remote = 'resources/remote/bridge-remote-linux-x64/bridge-remote';
const names = [product.build.productName + '.exe', 'LICENSE', 'NOTICE', 'README.md',
  remote, remote + '.manifest.json', hosted + '.exe', hosted + '.manifest.json',
  'resources/vnt/bridge-vnt.exe', 'resources/vnt/bridge-vnt.sha256',
  'resources/vnt/VNT-Apache-2.0.txt', 'resources/vnt/Bridge-VNT-LICENSE.txt',
  'resources/vnt/bridge-vnt-source.tar.gz'];
const hash = bytes => createHash('sha256').update(bytes).digest('hex');

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'cmb-hosted-package-'));
  t.after(() => fs.rmSync(root, {recursive:true, force:true}));
  for (const name of names) {
    fs.mkdirSync(path.dirname(path.join(root, name)), {recursive:true});
    fs.writeFileSync(path.join(root, name), 'fixture');
  }
  const image = Buffer.alloc(96);
  image.writeUInt16LE(0x5a4d, 0); image.writeUInt32LE(64, 60);
  image.writeUInt32LE(0x4550, 64); image.writeUInt16LE(0x8664, 68);
  fs.writeFileSync(path.join(root, hosted + '.exe'), image);
  const component = {formatVersion:1, version:'0.1.1', protocol:'cmb-codex-hosted/1',
    platform:'windows', architecture:'x86_64', executable:'bridge-codex-hosted.exe',
    sha256:hash(image), size:image.length};
  const manifest = {formatVersion:8, identifier:product.build.appId, version:product.version,
    product:product.build.productName, executable:names[0], platform:'windows', architecture:'x64', helperVersion:'0.1.1'};
  const save = () => {
    fs.writeFileSync(path.join(root, 'resources/vnt/bridge-vnt.sha256'),
      hash(fs.readFileSync(path.join(root, 'resources/vnt/bridge-vnt.exe'))) + '\n');
    fs.writeFileSync(path.join(root, hosted + '.manifest.json'), JSON.stringify(component));
    manifest.files = names.map(name => {const bytes = fs.readFileSync(path.join(root, name));
      return {path:name, size:bytes.length, sha256:hash(bytes)};});
    manifest.sha256 = manifest.files[0].sha256;
  };
  save();
  return {root, component, manifest, save};
}

test('Windows installer payload verifies the shipped Hosted image and current component contract', t => {
  const f = fixture(t);
  checkPayload(f.root, f.manifest);
  for (const [key, value] of [['version','0.0.0'], ['protocol','cmb-codex-hosted/0'],
    ['architecture','aarch64'], ['executable','../other.exe'], ['size',95], ['sha256','0'.repeat(64)]]) {
    const previous = f.component[key];
    f.component[key] = value; f.save();
    assert.throws(() => checkPayload(f.root, f.manifest), undefined, key);
    f.component[key] = previous;
  }
});

test('Windows payload rejects missing component, extra files and a rehashed non-x64 image', t => {
  const f = fixture(t);
  fs.writeFileSync(path.join(f.root, 'foreign.txt'), 'preserve');
  assert.throws(() => checkPayload(f.root, f.manifest));
  fs.unlinkSync(path.join(f.root, 'foreign.txt'));
  const bad = Buffer.alloc(96);
  fs.writeFileSync(path.join(f.root, hosted + '.exe'), bad);
  f.component.sha256 = hash(bad); f.save();
  assert.throws(() => checkPayload(f.root, f.manifest), /Windows Hosted image/);
  fs.unlinkSync(path.join(f.root, hosted + '.exe'));
  assert.throws(() => checkPayload(f.root, f.manifest));
});
