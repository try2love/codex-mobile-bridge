'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fsp = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const {createHash, generateKeyPairSync, verify} = require('node:crypto');
const {buildManifest, writeManifest} = require('../scripts/package-rust-update-manifest.cjs');
const {downloadPayload, signDownloads} = require('../scripts/sign-rust-update.cjs');
const {assemble} = require('../scripts/assemble-rust-release.cjs');
const {createPublisher} = require('./fixtures/rust-release-publisher.cjs');

function digest(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}

async function fixture() {
  const directory = await fsp.mkdtemp(path.join(os.tmpdir(), 'cmb-rust-update-'));
  return {directory, cleanup: () => fsp.rm(directory, {recursive: true, force: true})};
}

async function addAsset(directory, name, bytes) {
  await fsp.writeFile(path.join(directory, name), bytes);
  await fsp.writeFile(path.join(directory, name + ".sha256"), `${digest(bytes)}  ${name}\n`);
}

test('Rust candidate metadata binds product identity and every verified desktop archive', async t => {
  const value = await fixture();
  t.after(value.cleanup);
  await addAsset(value.directory, 'bridge-desktop-linux-arm64.tar.gz', Buffer.from('linux-arm'));
  await addAsset(value.directory, 'bridge-desktop-windows-x64.zip', Buffer.from('windows'));
  await addAsset(value.directory, 'bridge-desktop-macos-arm64.zip', Buffer.from('mac-arm'));
  await addAsset(value.directory, 'bridge-desktop-linux-x64.tar.gz', Buffer.from('linux-x64'));
  const manifest = buildManifest(value.directory);
  assert.deepEqual(Object.keys(manifest.assets), ['linux-arm64', 'linux-x64', 'macos-arm64', 'windows-x64']);
  assert.equal(manifest.product, 'Codex Mobile Bridge');
  assert.equal(manifest.identifier, require('../package.json').build.appId);
  assert.equal(manifest.runtime, 'rust-tauri');
  assert.equal(manifest.signed, false);
  assert.equal(manifest.updaterReady, false);
  assert.equal(manifest.assets['windows-x64'].sha256, digest(Buffer.from('windows')));
});

test('Rust candidate metadata rejects missing and tampered checksum sidecars', async t => {
  const value = await fixture();
  t.after(value.cleanup);
  const name = 'bridge-desktop-windows-x64.zip';
  await fsp.writeFile(path.join(value.directory, name), 'bytes');
  assert.throws(() => buildManifest(value.directory), /Missing checksum sidecar/);
  await fsp.writeFile(path.join(value.directory, name + '.sha256'), `${'0'.repeat(64)}  ${name}\n`);
  assert.throws(() => buildManifest(value.directory), /Checksum mismatch/);
});

test('Rust candidate metadata writes a separately hashed manifest', async t => {
  const value = await fixture();
  t.after(value.cleanup);
  await addAsset(value.directory, 'bridge-desktop-windows-x64.zip', Buffer.from('windows'));
  writeManifest(value.directory);
  const manifestPath = path.join(value.directory, 'rust-update-candidate.json');
  const sidecarPath = manifestPath + '.sha256';
  const line = (await fsp.readFile(sidecarPath, 'utf8')).trim();
  assert.equal(line, `${digest(await fsp.readFile(manifestPath))}  rust-update-candidate.json`);
  assert.equal(JSON.parse(await fsp.readFile(manifestPath, 'utf8')).assets['windows-x64'].name, 'bridge-desktop-windows-x64.zip');
});

test('Rust download metadata rechecks the archives and refuses an unrelated release key', async t => {
  const value = await fixture();
  t.after(value.cleanup);
  const name = 'bridge-desktop-windows-x64.zip';
  await addAsset(value.directory, name, Buffer.from('archive'));
  const candidate = writeManifest(value.directory);
  const payload = JSON.parse(downloadPayload(value.directory, 'Release notes'));
  assert.deepEqual(payload, {
    schema:1, identifier:candidate.identifier, runtime:'rust-tauri', version:candidate.version,
    purpose:'download', notes:'Release notes', assets:candidate.assets,
  });
  const {privateKey} = generateKeyPairSync('ed25519');
  assert.throws(() => signDownloads(value.directory, 'notes', privateKey), /does not match/);
  await fsp.writeFile(path.join(value.directory, name), 'changed');
  assert.throws(() => downloadPayload(value.directory, 'notes'), /Checksum mismatch/);
  assert.equal((await fsp.readdir(value.directory)).includes('bridge-rust-update.json'), false);
});

test('a test publisher signs download and Windows install separately and leaves the offline manifest untouched', async t => {
  const value = await fixture();
  t.after(value.cleanup);
  const {publicKey, privateKey, script} = createPublisher(value.directory);
  await addAsset(value.directory, 'bridge-desktop-windows-x64.zip', Buffer.from('zip'));
  const candidate = writeManifest(value.directory);
  const signer = require(script);
  const envelope = JSON.parse(signer.signDownloads(value.directory, '测试', privateKey));
  const bytes = Buffer.from(envelope.payload, 'base64');
  assert.ok(verify(null, bytes, publicKey, Buffer.from(envelope.signature, 'base64')));
  assert.deepEqual(bytes, downloadPayload(value.directory, '测试'));
  const setup = 'Codex-Mobile-Bridge-' + candidate.version + '-Windows-x64-Setup.exe';
  assert.throws(() => signer.signWindowsInstaller(value.directory, privateKey));
  await addAsset(value.directory, setup, Buffer.from('installer'));
  const install = JSON.parse(signer.signWindowsInstaller(value.directory, privateKey));
  const payload = Buffer.from(install.payload, 'base64');
  assert.ok(verify(null, payload, publicKey, Buffer.from(install.signature, 'base64')));
  const signed = JSON.parse(payload);
  assert.equal(signed.purpose, 'windows-install');
  assert.equal(signed.protocol, 'nsis-user-swap-v1');
  assert.equal(signed.profile, 'rust-gateway-v1');
  assert.deepEqual(signed.archive, candidate.assets['windows-x64']);
  assert.deepEqual(signed.installer, {name:setup, platform:'windows', architecture:'x64', format:'exe',
    size:9, sha256:digest(Buffer.from('installer'))});
  await fsp.appendFile(path.join(value.directory, setup), 'changed');
  assert.throws(() => signer.signWindowsInstaller(value.directory, privateKey), /Checksum mismatch/);
  assert.deepEqual(JSON.parse(await fsp.readFile(path.join(value.directory, 'rust-update-candidate.json'), 'utf8')), candidate);
});

test('assembly checks each platform before publishing a complete, immutable directory', async t => {
  const value = await fixture();
  t.after(value.cleanup);
  const builds = path.join(value.directory, 'builds');
  const output = path.join(value.directory, 'release');
  const setup = 'Codex-Mobile-Bridge-' + require('../package.json').version + '-Windows-x64-Setup.exe';
  const folder = target => path.join(builds, 'bridge-desktop-' + target + '-rust-build');
  const packages = [];
  for (const target of ['windows-x64', 'linux-x64', 'linux-arm64', 'macos-x64', 'macos-arm64']) {
    const linux = target.startsWith('linux');
    const files = ['bridge-desktop-' + target + (linux ? '.tar.gz' : '.zip')];
    if (target === 'windows-x64') files.push(setup);
    if (linux) files.push('bridge-cli-' + target + '.tar.gz');
    await fsp.mkdir(folder(target), {recursive: true});
    for (const file of files) {
      await addAsset(folder(target), file, Buffer.from(file));
      packages.push(file, file + '.sha256');
    }
    writeManifest(folder(target), undefined, {includeInstaller: target === 'windows-x64'});
  }
  const windows = folder('windows-x64');
  await addAsset(windows, setup, Buffer.from('different build'));
  assert.throws(() => assemble(builds, output), /mismatch for windows-x64/);
  await addAsset(windows, setup, Buffer.from(setup));
  const arm = folder('linux-arm64');
  const cli = 'bridge-cli-linux-arm64.tar.gz';
  await fsp.appendFile(path.join(arm, cli), 'changed');
  assert.throws(() => assemble(builds, output), /Checksum mismatch/);
  await addAsset(arm, cli, Buffer.from(cli));
  writeManifest(arm, undefined, {version: '1.0.0'});
  assert.throws(() => assemble(builds, output), /mismatch for linux-arm64/);
  assert.deepEqual(await fsp.readdir(value.directory), ['builds']);
  writeManifest(arm);
  assemble(builds, output);
  assert.deepEqual((await fsp.readdir(output)).sort(), packages.sort());
  assert.throws(() => assemble(builds, output), /already exists/);
});
