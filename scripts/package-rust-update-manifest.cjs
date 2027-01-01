'use strict';

const fs = require('node:fs');
const path = require('node:path');
const {createHash} = require('node:crypto');

const root = path.resolve(__dirname, '..');
const product = require(path.join(root, 'package.json'));
const ASSET_PATTERNS = [
  {pattern: /^bridge-desktop-windows-x64\.zip$/, platform: 'windows', arch: 'x64', format: 'zip'},
  {pattern: /^bridge-desktop-linux-(x64|arm64)\.tar\.gz$/, platform: 'linux', arch: null, format: 'tar.gz'},
  {pattern: /^bridge-desktop-macos-(x64|arm64)\.zip$/, platform: 'macos', arch: null, format: 'zip'},
];

function checkedFile(file, limit) {
  const stat = fs.lstatSync(file);
  if (!stat.isFile() || stat.nlink !== 1 || stat.size < 1 || stat.size > limit) {
    throw new Error('Invalid Rust release file: ' + path.basename(file));
  }
  return stat;
}

function sha256(file) {
  const hash = createHash('sha256');
  const buffer = Buffer.alloc(1024 * 1024);
  const fd = fs.openSync(file, 'r');
  try {
    for (;;) {
      const length = fs.readSync(fd, buffer);
      if (!length) return hash.digest('hex');
      hash.update(buffer.subarray(0, length));
    }
  } finally {
    fs.closeSync(fd);
  }
}

function parseAsset(name) {
  const entry = ASSET_PATTERNS.find(value => value.pattern.test(name));
  if (!entry) return null;
  const match = name.match(entry.pattern);
  return {...entry, arch: entry.arch || match[1]};
}

function readSidecar(file, name, limit = 1024 ** 3) {
  const sidecar = file + '.sha256';
  if (!fs.existsSync(sidecar)) throw new Error(`Missing checksum sidecar for ${name}`);
  checkedFile(sidecar, 1024);
  const stat = checkedFile(file, limit);
  const line = fs.readFileSync(sidecar, 'utf8').trim();
  const match = line.match(/^([0-9a-f]{64})  (.+)$/);
  if (!match || match[2] !== name) throw new Error(`Invalid checksum sidecar for ${name}`);
  const actual = sha256(file);
  if (actual !== match[1]) throw new Error(`Checksum mismatch for ${name}`);
  return {sha256: actual, size: stat.size};
}

function windowsInstaller(folder, version) {
  const name = `Codex-Mobile-Bridge-${version}-Windows-x64-Setup.exe`;
  return {name, platform: 'windows', architecture: 'x64', format: 'exe',
    ...readSidecar(path.join(folder, name), name)};
}

function buildManifest(directory, options = {}) {
  const folder = path.resolve(directory);
  if (!fs.statSync(folder).isDirectory()) throw new Error('Rust candidate directory must be a directory.');
  const productVersion = options.version || product.version;
  const identifier = options.identifier || product.build?.appId;
  const assets = {};
  for (const name of fs.readdirSync(folder).sort()) {
    const parsed = parseAsset(name);
    if (!parsed) continue;
    const file = path.join(folder, name);
    const digest = readSidecar(file, name);
    const key = `${parsed.platform}-${parsed.arch}`;
    if (assets[key]) throw new Error(`Duplicate Rust candidate asset: ${key}`);
    assets[key] = {name, platform: parsed.platform, architecture: parsed.arch, format: parsed.format, ...digest};
  }
  if (!Object.keys(assets).length) throw new Error('No Rust desktop candidate assets found.');
  const manifest = {
    schema: 1,
    product: 'Codex Mobile Bridge',
    identifier,
    version: productVersion,
    runtime: 'rust-tauri',
    channel: 'candidate',
    signed: false,
    updaterReady: false,
    installProtocol: 'rust-preview-transaction-v2',
    assets,
  };
  if (options.includeInstaller) {
    if (!assets['windows-x64']) throw new Error('The matching Windows archive is required.');
    manifest.installer = windowsInstaller(folder, productVersion);
  }
  return manifest;
}

function writeManifest(directory, outputName = 'rust-update-candidate.json', options = {}) {
  const folder = path.resolve(directory);
  const value = buildManifest(folder, options);
  const output = path.join(folder, outputName);
  const body = JSON.stringify(value, null, 2) + '\n';
  fs.writeFileSync(output, body, 'utf8');
  fs.writeFileSync(output + '.sha256', `${sha256(output)}  ${outputName}\n`, 'utf8');
  return value;
}

if (require.main === module) {
  const [, , directory, mode] = process.argv;
  if (!directory || process.argv.length > 4 || (mode !== undefined && mode !== '--with-installer')) {
    throw new Error('Usage: node scripts/package-rust-update-manifest.cjs <candidate-directory> [--with-installer]');
  }
  const value = writeManifest(directory, undefined, {includeInstaller: mode === '--with-installer'});
  console.log(`Rust candidate manifest created with ${Object.keys(value.assets).length} asset(s).`);
}

module.exports = {buildManifest, writeManifest, readSidecar};
