'use strict';

// Run the extracted server without a checkout, display or programs on PATH.
const assert = require('node:assert/strict');
const {execFileSync, spawn} = require('node:child_process');
const {once} = require('node:events');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {createInterface} = require('node:readline');

async function verifyServer(origin, run) {
  async function request(route, status, headers = {}, body) {
    const options = {headers, redirect: 'manual', signal: AbortSignal.timeout(5000)};
    if (body) {
      options.method = 'POST';
      options.body = JSON.stringify(body);
      options.headers = {'Content-Type': 'application/json', ...headers};
    }
    const response = await fetch(origin + route, options);
    assert.equal(response.status, status, route + ' returned ' + response.status);
    return response;
  }

  const health = await request('/health', 200);
  assert.deepEqual(await health.json(), {ok: true, service: 'codex-bridge-relay'});
  await request('/health', 401, {Origin: 'https://other.invalid'});
  const admin = await request('/relay/admin/', 200);
  assert.ok((await admin.text()).includes('/relay/admin/admin.js'));
  await request('/relay/admin/admin.js', 200);
  await request('/relay/admin/overview', 401);
  const key = run('admin-token').adminToken;
  const login = await request('/relay/admin/login', 200, {Origin: origin}, {key});
  const adminHeaders = {Origin: origin, Cookie: login.headers.get('set-cookie').split(';')[0]};
  const invitation = {owner: 'package-smoke', hours: 1};
  await request('/relay/admin/invite', 401, adminHeaders, invitation);
  adminHeaders['X-CSRF-Token'] = (await login.json()).csrf;
  const grant = await request('/relay/admin/invite', 201, adminHeaders, invitation);
  const cliGrant = run('invite', '--owner', 'CLI');
  const cliDevice = await request('/relay/register', 201, {}, {
    name: 'Command line', invitation: cliGrant.invitation,
  });
  const cliId = (await cliDevice.json()).deviceId;
  assert.ok(run('devices').some(device => device.id === cliId));
  const registration = await request('/relay/register', 201, {}, {
    name: 'Computer', invitation: (await grant.json()).invitation,
  });
  const {deviceId, deviceToken} = await registration.json();
  const device = {Authorization: 'Bearer ' + deviceToken};
  const scope = '/d/' + deviceId;
  const guest = await request(scope + '/', 302);
  assert.equal(guest.headers.get('location'), scope + '/relay/');
  await request(scope + '/relay/', 200);
  await request(scope + '/html-preview-shell', 401);
  const pair = await (await request('/relay/device', 200, device, {action: 'pair'})).json();
  const token = new URLSearchParams(new URL(pair.url).hash.slice(1)).get('pair');
  const claim = await request(scope + '/relay/claim', 200, {Origin: origin}, {token, name: 'Phone'});
  await request('/relay/device', 200, device, {action: 'approve', approved: true, id: pair.id});
  const phone = await request(scope + '/relay/claim-status', 200, {Origin: origin}, await claim.json());
  const cookie = phone.headers.get('set-cookie');
  assert.ok(cookie.includes('Path=' + scope + '/'));
  const auth = {Cookie: cookie.split(';')[0]};
  const index = await request(scope + '/', 200, auth);
  assert.ok((await index.text()).includes('<script src="/relay/mode.js"></script>'));
  const script = await request(scope + '/app.js', 200);
  assert.ok((await script.text()).length > 1024);
  await request('/app.js', 304, {'If-None-Match': script.headers.get('etag')});
  await request('/assets.json', 404);
  await request(scope + '/api/accounts', 403, auth);
  for (const name of ['html-preview-shell', 'visualize-shell', 'mermaid-render-shell']) {
    const shell = await request(scope + '/' + name, 200, auth);
    assert.match(shell.headers.get('content-security-policy'), /sandbox allow-scripts/);
    const page = await shell.text();
    assert.ok(page.length > 100);
    assert.doesNotMatch(page, /__(STYLE|RUNTIME)__/);
  }
  run('revoke', deviceId);
  await request(scope + '/html-preview-shell', 401, auth);
}

async function smoke(binary, directory) {
  const args = ['--data-dir', path.join(directory, 'data')];
  const options = {cwd: directory, env: {PATH: ''}};
  const run = (...command) => JSON.parse(execFileSync(binary, [...args, ...command], {
    ...options, encoding: 'utf8', timeout: 5000,
  }));
  const server = spawn(binary, [
    ...args, 'serve', '--test-http', '--origin', 'http://127.0.0.1:1', '--port', '0',
  ], {...options, stdio: ['ignore', 'pipe', 'inherit']});
  const closed = once(server, 'close');
  const output = createInterface({input: server.stdout});
  const deadline = setTimeout(() => server.kill('SIGKILL'), 30000);
  try {
    const [line] = await Promise.race([once(output, 'line'), closed]);
    assert.match(line, /^Web admin: http:\/\/127\.0\.0\.1:\d+\/relay\/admin\/$/);
    await verifyServer(new URL(line.slice('Web admin: '.length)).origin, run);
  } finally {
    if (server.exitCode === null && server.signalCode === null) server.kill('SIGINT');
    await closed;
    clearTimeout(deadline);
  }
  assert.deepEqual(await closed, [0, null]);
  assert.equal(fs.statSync(args[1]).mode & 0o777, 0o700);
  assert.equal(fs.statSync(path.join(args[1], 'relay.sqlite3')).mode & 0o777, 0o600);
  console.log('Relay package passed registration, scoped access, embedded assets, revocation and shutdown.');
}

const binary = fs.realpathSync(process.argv[2]);
const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'bridge-relay-'));
smoke(binary, directory).finally(() => fs.rmSync(directory, {recursive: true, force: true}));
