'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.join(__dirname, '..');
const packager = fs.readFileSync(path.join(root, 'scripts/package-rust-windows.ps1'), 'utf8');
const installer = fs.readFileSync(path.join(root, 'scripts/install-rust-windows-preview.ps1'), 'utf8').replace(/\r\n/g, '\n');
const transactionTests = fs.readFileSync(path.join(root, 'scripts/test-rust-windows-preview-install.ps1'), 'utf8');

test('Windows Rust package separates product identity from Cargo helper version', () => {
  assert.match(packager, /\$productVersion\s*=\s*\[string\]\$package\.version/);
  assert.match(packager, /\$productIdentifier\s*=\s*\[string\]\$package\.build\.appId/);
  assert.match(packager, /\$helperVersion\s*=\s*\$versionMatch\.Groups\['version'\]\.Value/);
  assert.match(packager, /Assert-RemoteHelperArtifact\s+\$remoteHelperDirectory\s+\$helperVersion/);

  const manifest = packager.match(/\$manifest\s*=\s*\[ordered\]@\{([\s\S]*?)\n\s*\}/);
  assert.ok(manifest, 'the package manifest is explicitly constructed');
  assert.match(manifest[1], /formatVersion\s*=\s*8/);
  assert.match(manifest[1], /version\s*=\s*\$productVersion/);
  assert.match(manifest[1], /identifier\s*=\s*\$productIdentifier/);
  assert.match(manifest[1], /helperVersion\s*=\s*\$helperVersion/);
});

test('Windows Rust build scopes TAURI_CONFIG and restores the caller environment', () => {
  const buildScope = packager.match(/\$hadTauriConfig\s*=\s*Test-Path Env:TAURI_CONFIG[\s\S]*?Pop-Location/);
  assert.ok(buildScope, 'TAURI_CONFIG is scoped to the Cargo build');
  assert.match(buildScope[0], /\$previousTauriConfig\s*=\s*\$env:TAURI_CONFIG/);
  assert.match(buildScope[0], /try\s*\{[\s\S]*\$env:TAURI_CONFIG\s*=\s*\(\[ordered\]@\{/);
  assert.match(buildScope[0], /version\s*=\s*\$productVersion/);
  assert.match(buildScope[0], /identifier\s*=\s*\$productIdentifier/);
  assert.match(buildScope[0], /ConvertTo-Json\s+-Compress[\s\S]*?& cargo build/);
  assert.match(buildScope[0], /finally\s*\{[\s\S]*if\s*\(\$hadTauriConfig\)[\s\S]*\$env:TAURI_CONFIG\s*=\s*\$previousTauriConfig[\s\S]*Remove-Item Env:TAURI_CONFIG/);
});

test('preview installer accepts v8 Hosted and VNT payloads and preserves v5/v6/v7 recovery', () => {
  const reader = installer.match(/function Read-PreviewManifest\([\s\S]*?\n\}\s*\n\nfunction Assert-NoRunningInstallProcesses/);
  assert.ok(reader, 'the preview manifest reader is available');
  assert.match(reader[0], /\$manifest\.formatVersion\s+-eq\s+5/);
  assert.match(reader[0], /\$helperVersion\s*=\s*\[string\]\$manifest\.version/);
  assert.match(reader[0], /\$manifest\.formatVersion\s+-in\s+@\(6, 7, 8\)/);
  assert.match(reader[0], /Assert-HostedComponentMetadata\s+\$Path\s+\$helperVersion/);
  assert.match(reader[0], /Assert-VntComponent\s+\$Path/);
  assert.match(reader[0], /identifier',\s*'helperVersion'/);
  assert.match(reader[0], /\$helperVersion\s*=\s*\[string\]\$manifest\.helperVersion/);
  assert.match(reader[0], /Assert-RemoteHelperMetadata\s+\$Path\s+\$helperVersion/);
  assert.match(reader[0], /Unsupported Windows preview manifest format/);
});

test('transaction recovery preserves v1 helper semantics and writes explicit v2 versions', () => {
  const reader = installer.match(/function Read-TransactionRecord\([\s\S]*?\n\}\s*\n\nfunction Invoke-TestCrash/);
  assert.ok(reader, 'the transaction reader is available');
  assert.match(reader[0], /\$data\.formatVersion\s+-eq\s+1/);
  assert.match(reader[0], /\$helperVersion\s*=\s*\[string\]\$data\.previewVersion/);
  assert.match(reader[0], /\$data\.formatVersion\s+-eq\s+2/);
  assert.match(reader[0], /'productVersion'\s*\+\s*'helperVersion'/);
  assert.match(reader[0], /\$helperVersion\s*=\s*\[string\]\$data\.helperVersion/);

  const previewTree = installer.match(/function Test-PreviewTree\([\s\S]*?\n\}\s*\n\nfunction Test-PreviousTree/);
  assert.ok(previewTree, 'recovery validates the installed preview tree');
  assert.match(previewTree[0], /\$Transaction\.formatVersion\s+-eq\s+1[\s\S]*?\$Transaction\.previewVersion/);
  assert.match(previewTree[0], /\[string\]\$Transaction\.helperVersion/);

  const writer = installer.match(/\$recordData\s*=\s*\[ordered\]@\{([\s\S]*?)\n\s*\}/);
  assert.ok(writer, 'new transactions are explicitly constructed');
  assert.match(writer[1], /formatVersion\s*=\s*2/);
  assert.match(writer[1], /productVersion\s*=\s*\[string\]\$manifest\.productVersion/);
  assert.match(writer[1], /helperVersion\s*=\s*\[string\]\$manifest\.resolvedHelperVersion/);
  assert.doesNotMatch(writer[1], /previewVersion\s*=/);
});

test('isolated Windows tests cover v5/v6/v7/v8, legacy v1 transactions, and recovery crash points', () => {
  const legacyManifest = transactionTests.match(/\$legacyManifest\s*=\s*\[ordered\]@\{([\s\S]*?)\n\}/);
  assert.ok(legacyManifest, 'a synthetic legacy v5 manifest is constructed');
  assert.match(legacyManifest[1], /formatVersion\s*=\s*5/);
  assert.match(legacyManifest[1], /version\s*=\s*\$helperVersion/);

  const v6Manifest = transactionTests.match(/\$v6Manifest\s*=\s*\[ordered\]@\{([\s\S]*?)\n\}/);
  assert.ok(v6Manifest, 'a synthetic v6 manifest is constructed');
  assert.match(v6Manifest[1], /formatVersion\s*=\s*6/);
  assert.match(v6Manifest[1], /version\s*=\s*\$syntheticProductVersion/);
  assert.match(v6Manifest[1], /identifier\s*=\s*\$syntheticIdentifier/);
  assert.match(v6Manifest[1], /helperVersion\s*=\s*\$helperVersion/);
  assert.match(transactionTests, /synthetic current package must keep its product and helper versions distinct/);
  assert.match(transactionTests, /\$v7Manifest\.formatVersion\s*=\s*7/);
  assert.match(transactionTests, /\$currentManifest\.formatVersion\s*=\s*8/);
  assert.match(transactionTests, /\$legacyManifestRecordData\.formatVersion\s+-ne\s+2/);
  assert.match(transactionTests, /\$legacyManifestRecovery\s*=\s*Invoke-InstallRecovery/);
  assert.match(transactionTests, /\$legacyManifestRollback\s*=\s*Invoke-CapturedPowerShell/);
  assert.match(transactionTests, /\$recordData\.formatVersion\s+-ne\s+2[\s\S]*?\$syntheticProductVersion[\s\S]*?\$helperVersion/);
  assert.match(transactionTests, /formatVersion\s*=\s*1[\s\S]*?previewVersion\s*=\s*\$helperVersion/);

  for (const crashPoint of [
    'install-after-record-publish',
    'install-after-previous-move',
    'install-after-preview-move',
    'rollback-after-preview-move',
    'rollback-after-previous-restore',
  ]) {
    assert.ok(transactionTests.includes(crashPoint), `synthetic recovery includes ${crashPoint}`);
  }
});
