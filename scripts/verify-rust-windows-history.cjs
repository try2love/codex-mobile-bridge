'use strict';

// Verify the original release without running its installer or opening a profile.
const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');
const {createHash, verify} = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const uninstaller = 'Uninstall Codex Mobile Bridge.exe';
const sevenZip = path.join(process.env.ProgramFiles, '7-Zip', '7z.exe');

// The official update envelope signs the ZIP. Pin the separate NSIS asset
// from the same GitHub release, then compare the extracted program trees.
const setupDigests = new Map([
  ['2.2.2', '3e4ce71691d2529862037a99c5759086afbbb2bde92f11307ce88b2cb2c504b9'],
  ['2.2.3', '9902b649e26672fe3ce9a49d07041fa1cc7734def8209693fa367bd9cee70862'],
]);
// electron-builder includes this helper only in the pinned NSIS payload.
const setupHelper = ['resources/elevate.exe', '9b1fbf0c11c520ae714af8aa9af12cfd48503eedecd7398d8992ee94d1b4dc37'];

function digest(file) {
  const stat = fs.lstatSync(file);
  assert.ok(stat.isFile() && stat.nlink === 1 && stat.size <= 512 * 1024 * 1024);
  return createHash('sha256').update(fs.readFileSync(file)).digest('hex');
}

function verifyRelease(directory, version, zip, installer) {
  const envelope = JSON.parse(fs.readFileSync(path.join(directory, 'bridge-update.json'), 'utf8'));
  const payload = Buffer.from(envelope.payload, 'base64');
  const key = fs.readFileSync(path.join(__dirname, '../desktop/features/updates/update-public-key.pem'));
  assert.ok(verify(null, payload, key, Buffer.from(envelope.signature, 'base64')), 'Invalid release signature');
  const release = JSON.parse(payload);
  assert.equal(release.schema, 1);
  assert.equal(release.version, version);
  assert.equal(release.dataFormat, 'bridge-data-v1');
  const archive = path.join(directory, zip);
  assert.deepEqual(release.assets['win32-x64'], {
    name: zip, size: fs.statSync(archive).size, sha256: digest(archive),
  });
  assert.equal(digest(path.join(directory, installer)), setupDigests.get(version));
}

function inventory(directory) {
  const rows = [];
  for (const name of fs.readdirSync(directory, {recursive: true})) {
    const file = path.join(directory, name);
    const relative = name.split(path.sep).join('/');
    const stat = fs.lstatSync(file);
    assert.ok(stat.isFile() || stat.isDirectory(), relative);
    rows.push([relative, stat.isFile() ? digest(file) : null]);
  }
  return rows;
}

function byName([left], [right]) {
  return Buffer.compare(Buffer.from(left), Buffer.from(right));
}

function extract(archive, target, ...names) {
  execFileSync(sevenZip, ['x', '-y', '-o' + target, archive, ...names], {
    windowsHide: true, timeout: 120000,
  });
}

function prepare(directory, work, version) {
  assert.ok(setupDigests.has(version), 'Unknown Windows migration baseline');
  const stem = 'Codex-Mobile-Bridge-' + version + '-Windows-x64';
  const installer = stem + '-Setup.exe';
  const zip = stem + '.zip';
  verifyRelease(directory, version, zip, installer);
  fs.mkdirSync(work);
  const setup = path.join(directory, installer);
  const original = path.join(work, 'original');
  const signed = path.join(work, 'signed');
  const payload = path.join(work, 'payload');
  extract(setup, original, '$PLUGINSDIR/app-64.7z', '$R0/' + uninstaller);
  extract(path.join(original, '$PLUGINSDIR/app-64.7z'), payload);
  extract(path.join(directory, zip), signed);

  const rows = inventory(payload).sort(byName);
  const expected = [...inventory(signed), setupHelper].sort(byName);
  assert.equal(rows.length, expected.length, 'Unexpected Setup payload size');
  rows.forEach((row, i) => assert.deepEqual(row, expected[i], 'Unexpected Setup entry ' + row[0]));
  const tree = createHash('sha256');
  for (const [name, hash] of rows) {
    tree.update(name).update('\0').update(hash || '').update('\0');
  }
  fs.copyFileSync(path.join(original, '$R0', uninstaller), path.join(payload, uninstaller), fs.constants.COPYFILE_EXCL);
  console.log('Verified Windows ' + version + ' signed ZIP and NSIS payload, ' + rows.length + ' entries.');
  console.log('Tree SHA-256 ' + tree.digest('hex'));
  console.log('Uninstaller SHA-256 ' + digest(path.join(payload, uninstaller)));
}

assert.equal(process.platform, 'win32');
const [, , directory, work, version = '2.2.2'] = process.argv;
assert.ok(directory && work && process.argv.length <= 5);
prepare(path.resolve(directory), path.resolve(work), version);
