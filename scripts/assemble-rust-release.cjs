'use strict';

// Keep the identically named candidate manifests in their individual CI
// directories until the files in the assembled tree have been checked.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {buildManifest, readSidecar} = require('./package-rust-update-manifest.cjs');
const {version} = require('../package.json');

const targets = ['windows-x64', 'linux-x64', 'linux-arm64', 'macos-x64', 'macos-arm64'];
const candidate = 'rust-update-candidate.json';

function packageNames(target, productVersion = version) {
  const extension = target.startsWith('linux-') ? 'tar.gz' : 'zip';
  const files = [`bridge-desktop-${target}.${extension}`];
  if (target === 'windows-x64') files.push(`Codex-Mobile-Bridge-${productVersion}-Windows-x64-Setup.exe`);
  if (target.startsWith('linux-')) files.push(`bridge-cli-${target}.tar.gz`);
  return files;
}

function readCandidate(folder, target, stage) {
  assert.ok(fs.lstatSync(folder).isDirectory(), 'Expected a build directory for ' + target);
  const files = packageNames(target);
  const expected = [...files, candidate].flatMap(name => [name, name + '.sha256']);
  assert.deepEqual(fs.readdirSync(folder).sort(), expected.sort(), 'Unexpected build contents for ' + target);
  const manifest = path.join(folder, candidate);
  readSidecar(manifest, candidate, 256 * 1024);
  const value = JSON.parse(fs.readFileSync(manifest, 'utf8'));
  for (const name of files) {
    const source = path.join(folder, name);
    readSidecar(source, name);
    for (const suffix of ['', '.sha256']) {
      fs.copyFileSync(source + suffix, path.join(stage, name + suffix), fs.constants.COPYFILE_EXCL);
    }
    if (name.startsWith('bridge-cli-')) readSidecar(path.join(stage, name), name);
  }
  return value;
}

function assemble(input, output) {
  const names = targets.map(target => `bridge-desktop-${target}-rust-build`);
  assert.deepEqual(fs.readdirSync(input).sort(), [...names].sort(), 'Expected one build per Rust desktop target');
  assert.ok(!fs.existsSync(output), 'Rust release destination already exists');
  const stage = fs.mkdtempSync(output + '.stage-');
  try {
    const candidates = targets.map((target, index) => readCandidate(path.join(input, names[index]), target, stage));
    const {assets, installer, ...identity} = buildManifest(stage, {includeInstaller: true});
    for (const [index, target] of targets.entries()) {
      const expected = {...identity, assets: {[target]: assets[target]}};
      if (target === 'windows-x64') expected.installer = installer;
      assert.deepEqual(candidates[index], expected, 'Candidate identity or package mismatch for ' + target);
    }
    fs.renameSync(stage, output);
  } catch (error) {
    fs.rmSync(stage, {recursive: true, force: true});
    throw error;
  }
}

if (require.main === module) {
  const [, , input, output] = process.argv;
  if (!input || !output || process.argv.length !== 4) {
    throw Error('Usage: node scripts/assemble-rust-release.cjs <builds-directory> <new-release-directory>');
  }
  assemble(path.resolve(input), path.resolve(output));
  console.log(`Verified Rust ${version} for five desktop targets, Windows Setup and both Linux CLI packages.`);
}

module.exports = {assemble, packageNames, targets};
