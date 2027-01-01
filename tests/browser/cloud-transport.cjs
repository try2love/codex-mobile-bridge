'use strict';

// Run only against the synthetic account server and the VNT build with test-fixture enabled.
const assert = require('node:assert/strict');
const {spawn, execFileSync} = require('node:child_process');
const {createHash, X509Certificate} = require('node:crypto');
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const {setTimeout: delay} = require('node:timers/promises');
const pin = require('../../native/bridge-vnt/upstream.json').vnts;
const root = path.resolve(__dirname, '../..');
const work = path.join(root, '.tmp/cloud-acceptance');
const windows = process.platform === 'win32';
const extension = windows ? '.exe' : '';
const fixture = path.join(work, 'fixture.json');
const cert = path.join(work, 'cert.pem');
const key = path.join(work, 'key.pem');
const config = path.join(work, 'vnts.toml');
const binary = path.join(work, 'vnts' + extension);
const helper = path.join(work, 'target/debug/bridge-vnt' + extension);
const projects = ['chromium-wide', 'chromium-narrow', 'webkit-wide', 'webkit-narrow'];
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
const children = new Set();

function prepare() {
  const target = windows ? 'x86_64-pc-windows-msvc' : 'x86_64-unknown-linux-musl';
  assert.equal(process.arch, 'x64');
  assert.ok(pin.sha256[target]);
  if (!fs.existsSync(binary)) {
    const name = 'vnts2-' + target + '-v' + pin.version + extension;
    const url = 'https://github.com/vnt-dev/vnts/releases/download/v' + pin.version + '/' + name;
    execFileSync('curl', ['--fail', '--location', '--silent', '--show-error', '--output', binary, url]);
  }
  assert.equal(sha256(fs.readFileSync(binary)), pin.sha256[target]);
  fs.chmodSync(binary, 0o700);
  execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256',
    '-nodes', '-days', '1', '-subj', '/CN=Bridge loopback fixture', '-addext', 'subjectAltName=IP:127.0.0.1',
    '-addext', 'basicConstraints=critical,CA:FALSE', '-keyout', key, '-out', cert]);
  fs.chmodSync(key, 0o600);
  fs.writeFileSync(config, [
    'ws_bind = "127.0.0.1:18880"', 'network = "10.26.0.0/24"', 'lease_duration = 3600',
    'white_list = []', 'username = "fixture"', 'password = "unused-local-fixture"',
    'persistence = false', 'cert = "cert.pem"', 'key = "key.pem"', '',
  ].join('\n'));
  return {
    ...process.env, BRIDGE_VNT_FIXTURE_CERT: cert, BRIDGE_VNT_FIXTURE_KEY: key,
    BRIDGE_WEB_FIXTURE_CERT: cert, BRIDGE_WEB_FIXTURE_KEY: key,
    BRIDGE_VNT_FIXTURE_TARGET: 'wss://127.0.0.1:18880', BRIDGE_VNT_FIXTURE_UPSTREAM_CA: cert,
    BRIDGE_VNT_FIXTURE_HELPER: helper,
    BRIDGE_VNT_TEST_CERT_SHA256: sha256(new X509Certificate(fs.readFileSync(cert)).raw),
    CMB_CLOUD_WEB_TLS: '1', CMB_CLOUD_FIXTURE: fixture,
  };
}

function start(name, program, args, env) {
  const log = fs.openSync(path.join(work, name + '.log'), 'w');
  try {
    const child = spawn(program, args, {cwd: work, env, windowsHide: true, stdio: ['pipe', log, log]});
    children.add(child);
    child.stdin.on('error', () => {});
    child.finished = new Promise(resolve => {
      child.once('error', error => { child.failure = error; });
      child.once('close', code => { child.stopped = true; resolve(code); });
    });
    return child;
  } finally {
    fs.closeSync(log);
  }
}

async function stop(child) {
  child.stdin.end();
  if (!child.stopped) {
    const timer = setTimeout(() => child.kill(), 3000);
    await child.finished;
    clearTimeout(timer);
  }
  children.delete(child);
}

async function ready(port) {
  const deadline = Date.now() + 60000;
  while (Date.now() < deadline) {
    for (const child of children) {
      if (child.stopped) throw child.failure || Error('Cloud fixture exited before readiness');
    }
    const opened = await new Promise(resolve => {
      const socket = net.connect(port, '127.0.0.1');
      socket.once('connect', () => { socket.destroy(); resolve(true); });
      socket.once('error', () => resolve(false));
    });
    if (opened) return;
    await delay(200);
  }
  throw Error('Cloud fixture startup timed out on port ' + port);
}

async function waitForControls(child, project) {
  const log = path.join(work, project + '-gateway.log');
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    if (child.stopped) throw child.failure || Error('Gateway exited before enrollment');
    const controls = fs.readFileSync(log, 'utf8').match(/Account Web control connected/g) || [];
    if (controls.length === 2) return;
    await delay(100);
  }
  throw Error('The two Web controls did not finish connecting');
}

async function run() {
  fs.mkdirSync(work, {recursive: true});
  fs.rmSync(path.join(work, 'result.json'), {force: true});
  const output = execFileSync('cargo', ['test', '--locked', '-p', 'bridge-gateway', '--lib', '--no-run', '--message-format=json'],
    {cwd: root, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024, stdio: ['ignore', 'pipe', 'inherit']});
  const test = output.trim().split('\n').map(line => JSON.parse(line))
    .find(row => row.executable && row.target.name === 'bridge_gateway');
  assert.ok(test, 'Missing Rust gateway test binary');
  const env = prepare();
  start('vnts', binary, ['--conf', config], env);
  await ready(18880);
  for (const project of projects) {
    const server = start(project + '-server', path.join(work, 'server-fixture' + extension), [fixture], env);
    await ready(18879);
    const gateway = start(project + '-gateway', test.executable,
      ['--ignored', '--exact', 'api::tests::cloud_web::serve', '--nocapture'], env);
    await waitForControls(gateway, project);
    const browser = start(project + '-tests', process.execPath, [require.resolve('@playwright/test/cli'), 'test',
      '-c', path.join(__dirname, 'cloud-web.config.cjs'), '--project', project, '--output', path.join(work, 'browser-' + project)], env);
    const result = await Promise.race([...children].map(child => child.finished.then(code => ({child, code}))));
    assert.ok(result.child === browser && result.code === 0, 'Account-Web acceptance failed for ' + project);
    await stop(browser);
    await stop(gateway);
    assert.equal(await gateway.finished, 0, 'Gateway shutdown failed');
    if (project === projects[0]) {
      const enrollment = start('account-enrollment', test.executable,
        ['--ignored', '--exact', 'cloud::account_enrollment', '--nocapture'], env);
      assert.equal(await enrollment.finished, 0, 'Cloud login, device enrollment or revocation failed');
      assert.match(fs.readFileSync(path.join(work, 'account-enrollment.log'), 'utf8'), /1 passed;/);
      await stop(enrollment);
    }
    await stop(server);
    fs.rmSync(fixture, {force: true});
    console.log(project + ' passed');
  }
  fs.writeFileSync(path.join(work, 'result.json'), JSON.stringify({source: process.env.GITHUB_SHA,
    server: process.env.CLOUD_SERVER_SOURCE, vnts: pin.version, browserEngines: ['chromium', 'webkit'], passed: true}));
}

run().catch(error => {console.error(error.message); process.exitCode = 1;}).finally(async () => {
  for (const child of [...children].reverse()) await stop(child);
  for (const file of [key, cert, config, fixture]) fs.rmSync(file, {force: true});
});
