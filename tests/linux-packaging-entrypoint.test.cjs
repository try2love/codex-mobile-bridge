'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {spawnSync} = require('node:child_process');

const root = path.join(__dirname, '..');
const scripts = require('../package.json').scripts;
const packager = fs.readFileSync(path.join(root, 'scripts/package-rust-linux.sh'), 'utf8');

test('Linux Rust desktop and CLI packaging enter through the Linux storage wrapper', () => {
  assert.equal(scripts['build:linux'], 'npm run build:linux:rust');
  assert.equal(scripts['build:linux:legacy'], 'electron-builder --linux AppImage deb --publish never');
  assert.equal(scripts['build:linux:rust'], 'bash scripts/cargo-linux.sh package-linux desktop');
  assert.equal(scripts['build:cli:linux'], 'bash scripts/cargo-linux.sh package-linux cli');
  assert.equal(scripts['build:relay:linux'], 'bash scripts/cargo-linux.sh package-linux relay');
});

test('Linux packages select explicit native target artifacts and inspect their ELF identity', () => {
  assert.match(packager, /target=x86_64-unknown-linux-gnu; machine=X86-64/);
  assert.match(packager, /target=aarch64-unknown-linux-gnu; machine=AArch64/);
  assert.match(packager, /CARGO_BUILD_TARGET[^\n]+!= "\$target"/);
  assert.match(packager, /cargo build --release --locked --target "\$target" --target-dir "\$CARGO_TARGET_DIR" -p "\$binary"/);
  assert.match(packager, /executable="\$CARGO_TARGET_DIR\/\$target\/release\/\$binary"\nverify_elf "\$executable"/);
  assert.match(packager, /resources\/remote\/bridge-remote-linux-\$arch/);
  assert.match(packager, /package-rust-helper\.sh/);
  assert.doesNotMatch(packager, /executable="\$CARGO_TARGET_DIR\/release\//);
  for (const marker of ['Class:.*ELF64', 'Data:.*little endian', 'OS/ABI:', 'Type:', 'Machine:.*$machine']) {
    assert.ok(packager.includes(marker), `ELF verification includes ${marker}`);
  }
});

function runPackagingFixture(platform) {
  const result = spawnSync('bash', [path.join(root, `tests/fixtures/${platform}-packaging.sh`), root], {
    cwd: root,
    encoding: 'utf8',
    timeout: 30000,
  });
  assert.ifError(result.error);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  return result.stdout;
}

test('Linux packaging fixtures reject target drift, Windows storage, and mismatched ELF', {skip: process.platform !== 'linux'}, () => {
  assert.match(runPackagingFixture('linux'), /Linux packaging fixtures passed/);
});

test('macOS packaging fixtures bind the native helper and emit relocatable sidecars', {skip: process.platform !== 'linux'}, () => {
  assert.match(runPackagingFixture('macos'), /macOS packaging fixtures passed/);
});
