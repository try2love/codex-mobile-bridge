'use strict';

// Explicit release step. The local candidate packager never loads a signing key.
const {createPublicKey, sign} = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const {buildManifest, readSidecar} = require('./package-rust-update-manifest.cjs');

function downloadPayload(directory, notes) {
  const {schema, identifier, runtime, version, assets} = buildManifest(directory);
  for (const asset of Object.values(assets)) {
    if (asset.size < 1 || asset.size > 1024 ** 3) throw Error('Invalid Rust desktop archive size.');
    for (const name of [asset.name, asset.name + '.sha256']) {
      if (!fs.lstatSync(path.join(directory, name)).isFile()) throw Error('Expected regular release files.');
    }
  }
  if (typeof notes !== 'string' || Array.from(notes).length > 20000) throw Error('Invalid release notes.');
  const payload = Buffer.from(JSON.stringify({schema, identifier, runtime, version, purpose:'download', notes, assets}));
  if (payload.length > 190 * 1024) throw Error('Release metadata too large.');
  return payload;
}

function signPayload(payload, key) {
  const trusted = fs.readFileSync(path.resolve(__dirname, '../desktop/features/updates/update-public-key.pem'));
  const format = {type:'spki', format:'der'};
  const publisher = createPublicKey(key);
  if (publisher.asymmetricKeyType !== 'ed25519' || !publisher.export(format).equals(createPublicKey(trusted).export(format))) {
    throw Error('Signing key does not match the desktop release public key.');
  }
  const signature = sign(null, payload, key);
  return JSON.stringify({payload:payload.toString('base64'), signature:signature.toString('base64')}) + '\n';
}

function signDownloads(directory, notes, key) {
  return signPayload(downloadPayload(directory, notes), key);
}

function signWindowsInstaller(directory, key) {
  const {schema, identifier, runtime, version, assets} = buildManifest(directory);
  const archive = assets['windows-x64'];
  if (!archive) throw Error('The matching Windows archive is required.');
  const name = 'Codex-Mobile-Bridge-' + version + '-Windows-x64-Setup.exe';
  const setup = path.join(directory, name);
  for (const file of [setup, path.join(directory, archive.name)]) {
    for (const entry of [file, file + '.sha256']) {
      const stat = fs.lstatSync(entry);
      if (!stat.isFile() || stat.nlink !== 1 || stat.size < 1 || stat.size > 1024 ** 3) {
        throw Error('Unexpected Windows release asset.');
      }
    }
  }
  const installer = {name, platform:'windows', architecture:'x64', format:'exe', ...readSidecar(setup, name)};
  return signPayload(Buffer.from(JSON.stringify({schema, identifier, runtime, version,
    purpose:'windows-install', protocol:'nsis-user-swap-v1', profile:'rust-gateway-v1',
    archive, installer})), key);
}

if (require.main === module) {
  const [directory, notesFile] = process.argv.slice(2);
  const key = process.env.CMB_UPDATE_SIGNING_KEY;
  if (!directory || !notesFile || !key || process.argv.length !== 4) {
    throw Error('Usage: CMB_UPDATE_SIGNING_KEY=<PEM> node scripts/sign-rust-update.cjs <directory> <notes-file|--windows-install>');
  }
  const install = notesFile === '--windows-install';
  const envelope = install ? signWindowsInstaller(directory, key) : signDownloads(directory, fs.readFileSync(notesFile, 'utf8'), key);
  const name = install ? 'bridge-rust-windows-install.json' : 'bridge-rust-update.json';
  fs.writeFileSync(path.join(directory, name), envelope, {flag:'wx'});
}

module.exports = {downloadPayload, signDownloads, signWindowsInstaller};
