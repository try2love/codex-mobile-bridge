'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {spawnSync} = require('node:child_process');

const root = path.join(__dirname, '..');
const scripts = require('../package.json').scripts;
const desktopWorkflow = fs.readFileSync(path.join(root, '.github/workflows/desktop.yml'), 'utf8');
const macPackagingScript = fs.readFileSync(path.join(root, 'scripts/package-rust-macos.sh'), 'utf8');
const rustUpdateScript = fs.readFileSync(path.join(root, 'scripts/package-rust-update-manifest.cjs'), 'utf8');

function workflowJob(name) {
  const lines = desktopWorkflow.split(/\r?\n/);
  const start = lines.indexOf(`  ${name}:`);
  assert.ok(start !== -1, `Missing desktop workflow job ${name}`);
  const end = lines.findIndex((line, index) => index > start && /^  [\w-]+:/.test(line));
  return lines.slice(start, end === -1 ? undefined : end).join('\n');
}

test('source shortcuts open the same local Tauri host as the desktop script', () => {
  assert.equal(scripts.desktop, 'cargo run --locked -p bridge-desktop');
  for (const name of ['start.cmd', '启动手机网关.command']) {
    const launcher = fs.readFileSync(path.join(root, name), 'utf8');
    assert.match(launcher, /^(?:exec )?cargo(?:\.exe)? run --locked -p bridge-desktop\r?$/m);
    assert.doesNotMatch(launcher, /\b(?:py|python3?|electron|--lan|--tunnel)\b/i);
  }
});

test('Windows desktop refuses gateway options and a missing Cargo never starts the legacy service', {
  skip: process.platform !== 'win32',
}, () => {
  const directory = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'desktop launch '));
  try {
    fs.copyFileSync(path.join(root, 'start.cmd'), path.join(directory, 'start.cmd'));
    for (const name of ['py.cmd', 'python.cmd']) {
      fs.writeFileSync(path.join(directory, name), '@echo legacy > legacy-started.txt\r\n');
    }
    const run = (...args) => spawnSync(process.env.ComSpec, ['/d', '/c', 'start.cmd', ...args], {
      cwd: directory, encoding: 'utf8', timeout: 10000, env: {...process.env, PATH: directory},
    });
    const help = run('--help');
    assert.equal(help.status, 0, help.stderr);
    assert.match(help.stdout, /Tauri desktop/);
    assert.match(help.stdout, /bridge-cli/);
    for (const option of ['--lan', '--tunnel', '--config']) assert.equal(run(option).status, 2);
    const missing = run();
    assert.ifError(missing.error);
    assert.notEqual(missing.status, 0);
    assert.match(missing.stderr, /cargo\.exe/i);
    assert.equal(fs.existsSync(path.join(directory, 'legacy-started.txt')), false);
  } finally {
    fs.rmSync(directory, {recursive: true, force: true});
  }
});

test('Windows default packaging entrypoint delegates to the Rust preview', () => {
  assert.equal(scripts['build:windows'], 'npm run build:windows:rust');
  assert.equal(scripts['build:mac'], 'npm run build:mac:rust');
  assert.equal(scripts['build:mac:legacy'], 'electron-builder --mac dmg zip --publish never');
  assert.equal(scripts['build:mac:rust'], 'bash scripts/package-rust-macos.sh');
  assert.match(scripts['build:windows:rust'], /package-rust-windows\.ps1$/);
});

test('unpacked desktop and application smoke commands stay on the native packages', () => {
  assert.equal(scripts['pack:desktop'], 'node scripts/pack-desktop.cjs');
  assert.match(scripts['test:windows-app'], /scripts\/smoke-rust-windows\.ps1$/);
  assert.equal(scripts['test:linux-app'], 'bash scripts/smoke-rust-linux.sh');
  assert.equal(scripts['test:pairing'], 'bash scripts/smoke-rust-pairing.sh');
  assert.equal(scripts['test:pairing:legacy'], 'electron scripts/smoke-pairing.cjs');
  assert.doesNotMatch(desktopWorkflow, /npm run test:pairing\s*$/m);
  const dispatch = fs.readFileSync(path.join(root,'scripts/pack-desktop.cjs'),'utf8');
  for (const [platform, script, option] of [
    ['win32','scripts/package-rust-windows.ps1','-Unpacked'],
    ['darwin','scripts/package-rust-macos.sh','--unpacked'],
    ['linux','scripts/cargo-linux.sh','--unpacked'],
  ]) {
    const calls = [];
    require('node:vm').runInNewContext(dispatch, {
      __dirname: path.join(root, 'scripts'),
      process: {platform, argv: ['node', 'pack-desktop.cjs'], env: {SystemRoot:'C:/Windows'}},
      require(name) {
        if (name === 'node:path') return path;
        assert.equal(name,'node:child_process');
        return {execFileSync: (file, args) => calls.push({file,args})};
      },
    });
    assert.equal(calls.length,1);
    assert.ok(calls[0].args.includes(script));
    assert.equal(calls[0].args.at(-1),option);
    assert.doesNotMatch(calls[0].file,/python|electron/i);
  }
});

test('the legacy Windows builder remains explicit for the existing desktop workflow', () => {
  assert.equal(scripts['build:windows:legacy'], 'electron-builder --win nsis zip --x64 --publish never');
  assert.match(desktopWorkflow, /run: npm run build:mac:legacy/);
  assert.match(desktopWorkflow, /run: npm run build:linux:legacy/);
  assert.match(desktopWorkflow, /^\s+run: npm run build:windows:legacy$/m);
  assert.doesNotMatch(desktopWorkflow, /^\s+run: npm run build:windows$/m);
});

test('desktop workflow runs a Python-free Rust Windows validation job', () => {
  assert.match(desktopWorkflow, /^  rust-windows-helper:/m);
  const job = workflowJob('rust-windows');
  assert.match(job, /scripts\/package-rust-windows\.ps1 -Installer/);
  assert.match(job, /scripts\/test-rust-windows-installer\.ps1 -HistoryDirectory \$history/);
  assert.ok(job.includes('https://github.com/try2love/codex-mobile-bridge/releases/download/v2.2.2'));
  for (const asset of ['bridge-update.json', 'Codex-Mobile-Bridge-2.2.2-Windows-x64.zip',
    'Codex-Mobile-Bridge-2.2.2-Windows-x64-Setup.exe']) assert.ok(job.includes("'" + asset + "'"));
  assert.match(job, /cargo test --locked --workspace/);
  assert.match(job, /npm run test:desktop/);
  assert.match(job, /scripts\/test-rust-windows-preview-install\.ps1/);
  assert.match(job, /scripts\/smoke-rust-windows\.ps1/);
  assert.ok(job.includes('BRIDGE_RUNNER_ENVIRONMENT: ${{ runner.environment }}'));
  assert.match(job, /node scripts\/package-rust-update-manifest\.cjs dist\/rust-windows/);
  assert.doesNotMatch(job, /setup-python|pip install|build-desktop\.py|codex-mobile-gateway/);
});

test('desktop workflow runs a Python-free Rust Linux desktop validation matrix', () => {
  const job = workflowJob('rust-linux');
  assert.match(job, /scripts\/package-rust-linux\.sh desktop/);
  assert.match(job, /scripts\/package-rust-linux\.sh cli/);
  assert.match(job, /scripts\/package-rust-linux\.sh relay/);
  assert.match(job, /scripts\/smoke-rust-relay\.cjs/);
  assert.doesNotMatch(job, /cargo-linux\.sh package-linux/);
  assert.match(job, /scripts\/smoke-rust-linux\.sh/);
  assert.match(job, /node scripts\/package-rust-update-manifest\.cjs dist\/rust-linux/);
  assert.match(job, /cargo test --locked --workspace/);
  assert.match(job, /npm run test:desktop/);
  assert.match(job, /bridge-cli-linux-\$\{\{ matrix\.arch \}\}\.tar\.gz/);
  assert.match(job, /desktop-Linux-\$\{\{ matrix\.arch \}\}-rust/);
  assert.doesNotMatch(job, /setup-python|pip install|build-desktop\.py|codex-mobile-gateway/);
});

test('desktop workflow runs a Python-free Rust macOS build matrix', () => {
  const job = workflowJob('rust-macos');
  assert.match(job, /scripts\/package-rust-macos\.sh/);
  assert.match(job, /shasum -a 256 -c "\$archive\.sha256"/);
  assert.match(job, /ditto -x -k/);
  assert.match(job, /lipo -archs/);
  assert.match(job, /node scripts\/package-rust-update-manifest\.cjs dist\/rust-macos/);
  assert.match(job, /cargo test --locked --workspace/);
  assert.match(job, /npm run test:desktop/);
  assert.match(job, /bridge-desktop-macos-\$\{\{ matrix\.arch \}\}-rust-build/);
  assert.doesNotMatch(job, /setup-python|pip install|build-desktop\.py|codex-mobile-gateway/);
});

test('the macOS Rust candidate package is an unsigned app bundle contract', () => {
  assert.match(macPackagingScript, /ditto -c -k --sequesterRsrc --keepParent/);
  assert.match(macPackagingScript, /CFBundleIdentifier/);
  assert.match(macPackagingScript, /CFBundleShortVersionString/);
  assert.match(macPackagingScript, /shasum -a 256/);
  assert.doesNotMatch(macPackagingScript, /python|electron|PyInstaller|codex-mobile-gateway/i);
});

test('Rust candidate update metadata remains unsigned and verifies sidecars', () => {
  assert.match(rustUpdateScript, /rust-update-candidate\.json/);
  assert.match(rustUpdateScript, /Checksum mismatch/);
  assert.match(rustUpdateScript, /updaterReady: false/);
  assert.doesNotMatch(rustUpdateScript, /CMB_UPDATE_SIGNING_KEY|sign\(/);
});

test('desktop workflow routes installer, macOS bundle, source provenance, and reuse guards through Rust bridge-tools', () => {
  const packageJob = workflowJob('package');
  assert.match(packageJob, /cargo run --locked --quiet -p bridge-tools --bin build-desktop -- verify-source exact "\$SOURCE_REF"/);
  assert.match(packageJob, /cargo run --locked --quiet -p bridge-tools --bin build-desktop -- verify-source intel-reuse/);
  assert.match(packageJob, /cargo run --locked --quiet -p bridge-tools --bin verify-macos -- dist\/desktop\/\*-macOS-\$\{\{ matrix\.arch \}\}\.dmg --arch \$\{\{ matrix\.arch \}\}/);
  assert.match(packageJob, /cargo run --locked --quiet -p bridge-tools --bin verify-macos -- dist\/desktop\/\*-macOS-\$\{\{ matrix\.arch \}\}\.zip --arch \$\{\{ matrix\.arch \}\}/);
  assert.match(packageJob, /cargo run --locked --quiet -p bridge-tools --bin verify-windows-install -- --target \$target/);
  assert.doesNotMatch(desktopWorkflow, /verify-macos\.py|verify-windows-install\.py|build-client-helpers\.py|reuse-desktop-artifacts\.py|check-artifact-privacy\.py|verify-https\.py|test_published_upgrade\.py/);

  const nativeJob = workflowJob('native-codex');
  assert.match(nativeJob, /cargo run --locked --quiet -p bridge-tools --bin build-desktop -- verify-source ancestor "\$SOURCE_REF"/);
  assert.match(nativeJob, /cargo run --locked --quiet -p bridge-tools --bin build-client-helpers/);
  assert.match(nativeJob, /cargo run --locked --quiet -p bridge-tools --bin prepare-upgrade-acceptance/);

  const reuseJob = workflowJob('reuse');
  assert.match(reuseJob, /cargo run --locked --quiet -p bridge-tools --bin reuse-desktop-artifacts/);
  assert.doesNotMatch(reuseJob, /setup-python|python/i);

  assert.equal(fs.existsSync(path.join(root, 'scripts/verify-windows-install.py')), false);
  assert.equal(fs.existsSync(path.join(root, 'scripts/verify-macos.py')), false);
  assert.equal(fs.existsSync(path.join(root, 'rust/tools/src/bin/verify-windows-install.rs')), true);
  assert.equal(fs.existsSync(path.join(root, 'rust/tools/src/bin/verify-macos.rs')), true);
  assert.equal(fs.existsSync(path.join(root, 'rust/tools/src/bin/build-desktop.rs')), true);
});
