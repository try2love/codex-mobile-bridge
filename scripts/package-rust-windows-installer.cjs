'use strict';

const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');
const {createHash} = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const product = require('../package.json');

const root = path.resolve(__dirname, '..');
const helper = 'resources/remote/bridge-remote-linux-x64/bridge-remote';
const hosted = 'resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted';
const files = [product.build.productName + '.exe', 'LICENSE', 'NOTICE', 'README.md',
  helper, helper + '.manifest.json', hosted + '.exe', hosted + '.manifest.json',
  'resources/vnt/bridge-vnt.exe', 'resources/vnt/bridge-vnt.sha256',
  'resources/vnt/VNT-Apache-2.0.txt', 'resources/vnt/Bridge-VNT-LICENSE.txt',
  'resources/vnt/bridge-vnt-source.tar.gz'];

function checkPayload(directory, manifest, expectedVersion = product.version) {
  assert.equal(manifest.formatVersion, 8);
  assert.equal(manifest.identifier, product.build.appId);
  assert.equal(manifest.version, expectedVersion);
  assert.equal(manifest.product, product.build.productName);
  assert.equal(manifest.executable, files[0]);
  assert.equal(manifest.platform, 'windows');
  assert.equal(manifest.architecture, 'x64');
  assert.deepEqual(manifest.files.map(file => file.path).sort(), [...files].sort());
  const actual = [];
  for (const name of fs.readdirSync(directory, {recursive: true})) {
    const stat = fs.lstatSync(path.join(directory, name));
    if (stat.isDirectory()) continue;
    assert.ok(stat.isFile() && stat.nlink === 1, 'Expected ordinary package files');
    actual.push(name.split(path.sep).join('/'));
  }
  assert.deepEqual(actual.sort(), [...files].sort());
  for (const file of manifest.files) {
    const bytes = fs.readFileSync(path.join(directory, file.path));
    assert.equal(bytes.length, file.size, file.path);
    assert.equal(createHash('sha256').update(bytes).digest('hex'), file.sha256, file.path);
  }
  assert.equal(manifest.files.find(file => file.path === files[0]).sha256, manifest.sha256);
  const vnt = fs.readFileSync(path.join(directory, 'resources/vnt/bridge-vnt.exe'));
  assert.equal(fs.readFileSync(path.join(directory, 'resources/vnt/bridge-vnt.sha256'), 'utf8').trim(),
    createHash('sha256').update(vnt).digest('hex'));
  const component = JSON.parse(fs.readFileSync(path.join(directory, hosted + '.manifest.json'), 'utf8'));
  assert.deepEqual(Object.keys(component).sort(), ['formatVersion', 'version', 'protocol', 'platform',
    'architecture', 'executable', 'sha256', 'size'].sort());
  assert.equal(component.formatVersion, 1);
  assert.equal(component.version, manifest.helperVersion);
  assert.equal(component.protocol, 'cmb-codex-hosted/1');
  assert.equal(component.platform, 'windows');
  assert.equal(component.architecture, 'x86_64');
  assert.equal(component.executable, 'bridge-codex-hosted.exe');
  const image = fs.readFileSync(path.join(directory, hosted + '.exe'));
  assert.equal(component.size, image.length);
  assert.equal(component.sha256, createHash('sha256').update(image).digest('hex'));
  assert.ok(image.length >= 88 && image.readUInt16LE(0) === 0x5a4d, 'Expected a Windows Hosted image');
  const pe = image.readUInt32LE(60);
  assert.ok(pe >= 64 && pe <= image.length - 6 && image.readUInt32LE(pe) === 0x4550
    && image.readUInt16LE(pe + 4) === 0x8664, 'Expected a Windows x64 Hosted image');
}

function setupInclude(stage, manifest, fixtureId) {
  const target = path.resolve(root, process.env.CARGO_TARGET_DIR || 'target');
  const helper = path.join(target, process.env.CARGO_BUILD_TARGET || '', 'release', 'windows-setup.exe');
  assert.ok(fs.lstatSync(helper).isFile(), 'Build the Rust Windows installation transaction first');
  const fingerprint = createHash('sha256');
  for (const name of files) {
    fingerprint.update(Buffer.from(manifest.files.find(file => file.path === name).sha256, 'hex'));
  }
  const output = path.join(stage, 'setup.nsh');
  const source = fs.readFileSync(path.join(__dirname, 'rust-windows-installer.nsh'), 'utf8');
  const guid = fixtureId || '36883bea-4af2-555e-ace9-54ede116018b';
  fs.writeFileSync(output, [
    '!define CMB_EXPECTED_GUID "' + guid + '"',
    '!define CMB_RUNNING_EXE "' + (fixtureId ? 'cmb-fixture-' + fixtureId + '.exe' : '${APP_EXECUTABLE_FILENAME}') + '"',
    '!define CMB_PAYLOAD "' + fingerprint.digest('hex') + '"',
    '!define CMB_SETUP_TOOL "' + helper.replaceAll('$', () => '$$') + '"',
    source,
  ].join('\n'), {flag:'wx'});
  return output;
}

async function createInstaller(stage, fixtureId) {
  assert.equal(process.platform, 'win32');
  assert.equal(path.dirname(stage), path.join(root, 'dist', 'rust-windows'));
  assert.match(path.basename(stage), /^\.package\.[0-9a-f]{32}$/);
  const payload = path.join(stage, 'payload');
  const manifest = JSON.parse(fs.readFileSync(path.join(stage, 'preview-manifest.json'), 'utf8'));
  checkPayload(payload, manifest);
  const isolation = {};
  if (fixtureId !== undefined) {
    assert.match(fixtureId, /^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/);
    assert.equal(path.basename(stage), '.package.' + fixtureId.replaceAll('-', ''));
    isolation.guid = fixtureId;
    isolation.createDesktopShortcut = false;
    isolation.createStartMenuShortcut = false;
    isolation.shortcutName = 'Bridge fixture ' + fixtureId;
    // Only the random test identity gets a synthetic older registration.
    // Change a payload file as well as the metadata to exercise both renames.
    const previous = path.join(stage, 'previous');
    const baseline = structuredClone(manifest);
    baseline.version = '0.0.1';
    fs.mkdirSync(previous);
    fs.cpSync(payload, path.join(previous, 'payload'), {recursive:true});
    const readme = path.join(previous, 'payload', 'README.md');
    fs.appendFileSync(readme, '\nNSIS upgrade fixture\n');
    const bytes = fs.readFileSync(readme);
    const entry = baseline.files.find(file => file.path === 'README.md');
    entry.size = bytes.length;
    entry.sha256 = createHash('sha256').update(bytes).digest('hex');
    await compileInstaller(previous, baseline, isolation);
  }
  await compileInstaller(stage, manifest, isolation);
}

async function compileInstaller(stage, manifest, isolation) {
  const {build, Platform, Arch} = require('electron-builder');
  const fixtureId = isolation.guid;
  const payload = path.join(stage, 'payload');
  const version = manifest.version;
  const {name, author, license, description} = product;
  const {appId, productName, nsis, win} = product.build;
  const projectDir = path.join(stage, 'setup');
  fs.mkdirSync(projectDir);
  // NSIS derives its installer cache from package name, independently of GUID.
  const packageName = fixtureId ? 'cmb-fixture-' + fixtureId : name + '-rust';
  fs.writeFileSync(path.join(projectDir, 'package.json'), JSON.stringify({name:packageName, version, author, license, description}));
  await build({
    projectDir,
    prepackaged: payload,
    targets: Platform.WINDOWS.createTarget('nsis', Arch.x64),
    publish: 'never',
    config: {
      appId: fixtureId ? appId + '.fixture.' + fixtureId : appId,
      productName, electronVersion: product.devDependencies.electron,
      directories: {output: stage},
      win: {icon: path.join(root, win.icon), signAndEditExecutable: false, signExecutable: false},
      nsis: {
        ...nsis, ...isolation, include: setupInclude(stage, manifest, fixtureId),
        packElevateHelper: false, differentialPackage: false, runAfterFinish: false,
      },
    },
  });
  const setup = path.join(stage, 'Codex-Mobile-Bridge-' + version + '-Windows-x64-Setup.exe');
  const sevenZip = path.join(process.env.ProgramFiles, '7-Zip', '7z.exe');
  const unpacked = path.join(stage, 'installer-files');
  const extract = (archive, output, ...entries) => execFileSync(sevenZip,
    ['x', '-y', '-o' + output, archive, ...entries], {windowsHide: true, timeout: 90000});
  extract(setup, unpacked, '$PLUGINSDIR/app-64.7z');
  const installed = path.join(stage, 'installed');
  extract(path.join(unpacked, '$PLUGINSDIR', 'app-64.7z'), installed);
  checkPayload(installed, manifest, version);
  console.log(`Verified all ${files.length} Rust payload files inside the x64 NSIS installer.`);
}

if (require.main === module) {
  createInstaller(path.resolve(process.argv[2]), process.argv[3]).catch(error => {
    console.error(error.message);
    process.exitCode = 1;
  });
}

module.exports = {checkPayload};
