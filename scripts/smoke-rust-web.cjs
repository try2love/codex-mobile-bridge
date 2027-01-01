'use strict';
const assert = require('node:assert/strict');
const {createHash, createHmac, generateKeyPairSync, randomBytes, randomUUID, pbkdf2Sync, sign, X509Certificate} = require('node:crypto');
const {spawn} = require('node:child_process');
const {once} = require('node:events');
const fs = require('node:fs');
const http = require('node:http');
const https = require('node:https');
const path = require('node:path');
const {DatabaseSync} = require('node:sqlite');
const {setTimeout: delay} = require('node:timers/promises');
const {stripVTControlCharacters} = require('node:util');
const {pathToFileURL} = require('node:url');

const root = path.resolve(__dirname, '..');
const packaged = process.argv.includes('--packaged');
const claudeNative = process.argv.includes('--claude-native');
const claudeSuggestions = process.argv.includes('--claude-suggestions');
const harnessWeb = process.argv.includes('--harness-web');
const sshOnly = process.argv.includes('--ssh');
const nativeFixture = process.argv[2] === '--synthetic-antigravity';
const {chromium, webkit} = sshOnly || nativeFixture ? {} : require('playwright');
// The browser exercises the local gateway directly. WebKit's networking
// process can proxy even a loopback WebSocket and silently fall back to SSE.
function launchBrowser(engine) {
  const env = Object.fromEntries(Object.entries(process.env)
    .filter(([key]) => !/^(?:http|https|all)_proxy$/i.test(key)));
  const channel = engine === chromium ? process.env.CMB_CHROMIUM_CHANNEL : undefined;
  return engine.launch({channel, env});
}
const binary = packaged ? path.join(root, 'start-linux.sh') :
  path.join(process.env.CARGO_TARGET_DIR || path.join(root, 'target'), 'debug', 'bridge-cli');
const temporary = path.join(root, '.tmp');
const thread = randomUUID();
const agentId = randomUUID();
const projectThread = randomUUID();
const claudeThread = randomUUID();
const password = randomUUID();
// Only used by the isolated network namespace fixture in tests/README.md.
const pairingAddress = process.argv.includes('--pairing') ? '192.168.231.10' : null;

function savedAgent(db, home, reply) {
  const log = path.join(home, 'sessions', 'agent.jsonl');
  const source = {subagent: {thread_spawn: {parent_thread_id: thread, agent_nickname: 'Scout'}}};
  const rows = [
    {type: 'session_meta', payload: {id: agentId, source}},
    {type: 'event_msg', payload: {type: 'task_started', turn_id: 'review'}},
    {type: 'response_item', payload: {type: 'message', role: 'assistant', content: reply}},
    {type: 'event_msg', payload: {type: 'task_complete', turn_id: 'review'}},
  ];
  fs.writeFileSync(log, rows.map(row => JSON.stringify(row)).join('\n'));
  db.prepare("INSERT INTO threads VALUES(?,'Review',?,10,'fixture',0,?,NULL,?)").run(agentId, home, JSON.stringify(source), log);
}

function fixture(home, dataDir) {
  fs.mkdirSync(dataDir, {recursive: true, mode: 0o700});
  fs.writeFileSync(path.join(dataDir, '.rust-gateway-v1'), '');
  const salt = randomBytes(16).toString('hex');
  fs.writeFileSync(path.join(dataDir, 'profile.json'), JSON.stringify({
    port: pairingAddress ? 38787 : 0, lan: !!pairingAddress, lanInterfaces: pairingAddress ? [pairingAddress] : null,
    codexHome: home, autoStart: false,
    language: 'zh-CN', username: 'admin', sessionHours: 12, salt,
    hash: pbkdf2Sync(password, Buffer.from(salt, 'hex'), 600000, 32, 'sha256').toString('hex'),
  }), {mode: 0o600});
  fs.mkdirSync(path.join(home, 'sessions'), {recursive: true});
  const file = path.join(home, 'sessions', 'fixture.jsonl');
  const rows = [
    {type: 'session_meta', payload: {id: thread}},
    {type: 'event_msg', timestamp: '2026-12-24T10:00:00Z', payload: {type: 'task_started', turn_id: 'turn-1'}},
    {type: 'response_item', payload: {type: 'message', role: 'user', content: [{type: 'input_text', text: 'Fixture prompt'}]}},
    {type: 'response_item', payload: {type: 'message', role: 'assistant', phase: 'commentary', content: 'Checking fixture'}},
    {type: 'response_item', payload: {type: 'commandExecution', command: 'fixture-command', aggregatedOutput: 'bounded output', status: 'completed'}},
    {type: 'event_msg', payload: {type: 'item_completed', item: {type: 'FileChange', changes: {
      'recorded-smoke.txt': {type: 'add', content: 'saved file 😀界'.repeat(1800) + ' recorded-file-tail'},
    }}}},
    {type: 'response_item', payload: {type: 'message', role: 'assistant', phase: 'final_answer', content: [{type: 'output_text', text: 'Fixture response'}]}},
  ];
  fs.writeFileSync(file, rows.map(row => JSON.stringify(row)).join('\n'));
  const claude = path.join(home, 'claude', 'projects', 'test');
  fs.mkdirSync(claude, {recursive: true});
  const reply = randomUUID();
  fs.writeFileSync(path.join(claude, claudeThread + '.jsonl'), [
    {type: 'user', uuid: randomUUID(), cwd: home, message: {role: 'user', content: 'Claude fixture'}},
    {type: 'assistant', uuid: reply, sessionId: claudeThread, cwd: home, message: {role: 'assistant', content: 'Claude saved reply'}},
    {type: 'system', subtype: 'turn_duration', sessionId: claudeThread, parentUuid: reply,
      timestamp: '2026-01-01T00:02:05.123456789Z', durationMs: 125000},
  ].map(row => JSON.stringify(row)).join('\n') + '\n');
  const project = path.join(home, 'project');
  fs.mkdirSync(project);
  fs.writeFileSync(path.join(project, 'example.bin'), Buffer.alloc(1024 * 1024 + 1, 65));
  const cliHistory = path.join(home, 'sessions', 'project.jsonl');
  fs.writeFileSync(cliHistory, JSON.stringify({type: 'session_meta', payload: {id: projectThread}}));
  const db = new DatabaseSync(path.join(home, 'state_5.sqlite'));
  try {
    db.exec('CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,model_provider TEXT,archived INTEGER,source TEXT,originator TEXT,rollout_path TEXT)');
    db.prepare("INSERT INTO threads VALUES(?,'Smoke chat',?,12,'fixture',0,'vscode','Codex Desktop',?)").run(thread, project, file);
    db.prepare("INSERT INTO threads VALUES(?,'Project chat',?,11,'fixture',0,'cli','codex_cli_rs',?)").run(projectThread, project, cliHistory);
    savedAgent(db, home, 'Local agent reply');
  } finally {
    db.close();
  }
}

function status(profile) {
  const file = path.join(profile, 'cli-service.json');
  try {
    const record = JSON.parse(fs.readFileSync(file, 'utf8'));
    assert.ok(record.status?.instanceId && Number.isInteger(record.status.pid), 'service status is invalid');
    assert.ok(Array.isArray(record.status.urls) && record.status.urls.length, 'service URLs are missing');
    return record.status;
  } catch (error) {
    if (error.code === 'ENOENT') return null;
    throw error;
  }
}

async function waitForService(profile, online) {
  for (let attempt = 0; attempt < 100; attempt++) {
    const current = status(profile);
    if (online ? current : !current) return current;
    await delay(80);
  }
  throw new Error(online ? 'CLI service status did not appear' : 'CLI service status was not removed');
}

async function assertHealth(service) {
  const response = await fetch(new URL('/api/health', service.urls[0]));
  assert.equal(response.status, 200, 'CLI Gateway health endpoint is unavailable');
  const health = await response.json();
  assert.equal(health.service, 'codex-mobile-bridge');
  assert.equal(health.instanceId, service.instanceId);
}

function consoleProcess(binary, home, environment = process.env) {
  const command = `'${binary.replaceAll("'", "'\\''")}'`;
  // A pipe-backed script(1) can start with a 0x0 PTY. Match the CLI lifecycle fixture.
  const launch = 'stty cols 120 rows 40 && exec ' + command + (packaged ? ' --cli' : '');
  const child = spawn('script', ['-q', '-e', '-f', '-c', launch, '/dev/null'], {
    cwd: harnessWeb ? path.join(home, 'fixture') : undefined,
    env: {...environment, HOME: home, XDG_DATA_HOME: home, PATH: path.join(home, 'bin') + ':' + environment.PATH,
      CMB_DSH_BINDING: path.join(home, 'harness/home/profiles/selected/codex-mobile-bridge/binding.json'),
      CLAUDE_CONFIG_DIR: path.join(home, 'fixture', 'claude'), TERM: 'xterm-256color'}, stdio: ['pipe', 'pipe', 'inherit'],
  });
  let output = '';
  child.stdout.setEncoding('utf8');
  child.stdout.on('data', chunk => { output = (output + chunk).slice(-12000); });
  return {child, closed: once(child, 'exit'), shows: text => stripVTControlCharacters(output).includes(text),
    pairingLink() { return stripVTControlCharacters(output).match(/https:\/\/[\d.]+(?::\d+)?\/#pair=[\w-]{43}/)?.[0]; },
    key(value) { output = ''; child.stdin.write(value); }};
}

async function waitForConsole(console, text = '网关运行中') {
  for (let attempt = 0; attempt < 200; attempt++) {
    assert.equal(console.child.exitCode, null, 'interactive console exited unexpectedly');
    assert.equal(console.child.signalCode, null, 'interactive console was terminated');
    if (console.shows(text)) return;
    await delay(50);
  }
  throw new Error('Ratatui console did not render ' + text);
}

async function stopFromConsole(binary, home, active) {
  const console = active || consoleProcess(binary, home);
  const {child, closed} = console;
  try {
    await waitForConsole(console);
    await waitForService(path.join(home, 'bridge-cli-preview'), true);
    child.stdin.write('s');
    await waitForConsole(console, '停止后台网关并断开手机访问？');
    child.stdin.write('y');
    const profile = path.join(home, 'bridge-cli-preview');
    await waitForService(profile, false);
    await waitForConsole(console, '网关已停止');
    child.stdin.write('q');
    const [code] = await Promise.race([closed, delay(10000, null, {ref: false}).then(() => {throw new Error('Interactive console exit timed out');})]);
    return code;
  } finally {
    if (child.exitCode === null) child.kill('SIGKILL');
  }
}

async function exercisePackagedSsh(control, home, origin) {
  // Replace only the network hop. Run both the installer and the packaged
  // helper under a private HOME, including the protocol Hello after each try.
  const folder = path.dirname(home);
  const bin = path.join(folder, 'bin');
  const calls = path.join(folder, 'ssh-calls');
  // Use the same thread ID in two independent stores so a local fallback
  // cannot pass just by returning a valid history.
  const remote = path.join(folder, 'remote');
  fs.mkdirSync(path.join(remote, 'sessions'), {recursive: true});
  const log = path.join(remote, 'sessions', 'remote.jsonl');
  const local = fs.readFileSync(path.join(home, 'sessions', 'fixture.jsonl'), 'utf8');
  fs.writeFileSync(log, local.replace('Fixture response', 'SSH only reply'));
  const remoteProject = path.join(remote, 'claude', 'projects', 'test');
  fs.mkdirSync(remoteProject, {recursive: true});
  const remoteHistory = path.join(remoteProject, claudeThread + '.jsonl');
  const remoteReply = randomUUID();
  const event = (role, content, uuid = randomUUID()) => JSON.stringify({type: role, sessionId: claudeThread, uuid,
    cwd: home, message: {role, content}, privateMetadata: 'hidden remote event'}) + '\n';
  fs.writeFileSync(remoteHistory, event('user', 'Remote Claude fixture') + event('assistant', 'Remote Claude reply', remoteReply) +
    JSON.stringify({type: 'system', subtype: 'turn_duration', sessionId: claudeThread, parentUuid: remoteReply,
      timestamp: 1767225610000, durationMs: 10000}) + '\n');
  const db = new DatabaseSync(path.join(remote, 'state_5.sqlite'));
  try {
    db.exec('CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,model_provider TEXT,archived INTEGER,source TEXT,originator TEXT,rollout_path TEXT)');
    db.prepare("INSERT INTO threads VALUES(?,'Remote chat',?,12,'fixture',0,'cli','codex_cli_rs',?)").run(thread, remote, log);
    savedAgent(db, remote, 'SSH agent reply');
  } finally {
    db.close();
  }
  fs.mkdirSync(bin, {mode: 0o700});
  fs.writeFileSync(path.join(bin, 'ssh'), `#!/bin/sh
set -eu
while [ "$1" != -- ]; do shift; done
[ "$#" = 3 ] && [ "$2" = smoke.invalid ] || exit 1
case "$3" in
  'exec /bin/sh -c '*bridge-helper-install*) echo install >> "$HOME/ssh-calls";;
  test*BRIDGE_HELPER_CACHE*) echo hello >> "$HOME/ssh-calls";;
  *) exit 1;;
esac
export CODEX_HOME="$HOME/remote"
export CLAUDE_CONFIG_DIR="$CODEX_HOME/claude"
exec /bin/sh -c "$3"
`, {mode: 0o700});
  const registry = path.join(home, '.codex-global-state.sqlite');
  assert.ok(!fs.existsSync(registry));
  const settings = new DatabaseSync(registry);
  try {
    settings.exec('CREATE TABLE settings(scope TEXT, key TEXT, value TEXT, PRIMARY KEY(scope,key))');
    settings.prepare("INSERT INTO settings VALUES('global', 'codex-managed-remote-connections', ?)").run(JSON.stringify([
      {hostId: 'ssh-isolated', alias: 'smoke.invalid', displayName: 'Isolated host'},
    ]));
  } finally {
    settings.close();
  }
  const arch = process.arch;
  const dir = path.join(root, 'dist/rust-linux', 'bridge-cli-linux-' + arch, 'resources/remote', 'bridge-remote-linux-' + arch);
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'bridge-remote.manifest.json'), 'utf8'));
  const installed = path.join(folder, '.cache/codex-mobile-bridge', manifest.version + '-' + manifest.sha256, 'bridge-remote');
  const press = async (key, text) => {
    control.key(key);
    await waitForConsole(control, text);
  };
  await press('h', 'smoke.invalid');
  await press('\r', manifest.sha256);
  await press('n', '已取消部署');
  assert.ok(!fs.existsSync(calls) && !fs.existsSync(installed));
  await press('\r', manifest.sha256);
  await press('y', '已安装并验证');
  const first = fs.lstatSync(installed);
  assert.ok(first.isFile());
  assert.equal(first.mode & 0o777, 0o700);
  assert.equal(createHash('sha256').update(fs.readFileSync(installed)).digest('hex'), manifest.sha256);
  await press('\r', manifest.sha256);
  await press('y', '已验证并复用');
  assert.equal(fs.lstatSync(installed).ino, first.ino);
  assert.equal(fs.readFileSync(calls, 'utf8'), 'install\nhello\ninstall\nhello\n');
  await press('\x1b', '网关运行中');
  const headers = {Origin: origin, 'Content-Type': 'application/json'};
  const post = (route, body) => fetch(new URL(route, origin), {method: 'POST', headers, body: JSON.stringify(body), redirect: 'error'});
  const login = await post('/api/login', {username: 'admin', password});
  assert.equal(login.status, 200);
  headers.Cookie = login.headers.get('set-cookie').split(';')[0];
  const get = route => fetch(new URL(route, origin), {headers, redirect: 'error', signal: AbortSignal.timeout(15000)});
  const list = await get('/api/sessions?scope=host&host=ssh-isolated&source=cli');
  assert.equal(list.status, 200);
  const entries = (await list.json()).sessions;
  assert.deepEqual(entries.map(row => [row.id, row.host, row.access.readOnly]), [[thread, 'ssh-isolated', true]]);
  const route = '/api/sessions/' + thread + '/sync?host=ssh-isolated';
  const history = await get(route);
  assert.equal(history.status, 200);
  const snapshot = await history.json();
  assert.equal(snapshot.meta.host, 'ssh-isolated');
  assert.equal(snapshot.meta.access.canSend, false);
  assert.ok(snapshot.rows.some(row => row.text === 'SSH only reply'));
  assert.ok(!JSON.stringify(snapshot).includes('Fixture response'));
  const agents = '/api/sessions/' + thread + '/subagents?host=ssh-isolated';
  assert.equal(snapshot.meta.access.canReadSubagents, true);
  assert.deepEqual((await (await get(agents)).json()).agents.map(row => row.id), [agentId]);
  for (const [host, expected] of [['ssh-isolated', 'SSH agent reply'], ['local', 'Local agent reply']]) {
    const detail = await (await get('/api/sessions/' + thread + '/subagents?host=' + host + '&id=' + agentId)).json();
    assert.equal(detail.turns[0].messages[0].text, expected);
    assert.equal(detail.saved, true);
  }
  assert.equal((await get('/api/sessions/' + projectThread + '/subagents?host=local&id=' + agentId)).status, 404);
  headers['X-CSRF-Token'] = (await (await get('/api/auth')).json()).csrf;
  const pin = {clientId:randomUUID(),revision:2,pinned:true};
  const pinUrl = '/api/sessions/' + thread + '/pin?host=ssh-isolated';
  const callsBeforePin = fs.readFileSync(calls, 'utf8');
  assert.equal((await post(pinUrl, pin)).status, 200);
  assert.equal((await (await post(pinUrl, {...pin,revision:1,pinned:false})).json()).bridgePinned, true);
  assert.equal(fs.readFileSync(calls,'utf8'), callsBeforePin, 'pin preference contacted SSH');
  const pinned = await (await get('/api/sessions?scope=host&host=ssh-isolated&order=recent')).json();
  assert.equal(pinned.sessions.find(row=>row.id===thread).bridgePinned,true);
  const localList = await (await get('/api/sessions?scope=host&host=local&order=recent')).json();
  assert.equal(localList.sessions.find(row=>row.id===thread).bridgePinned,false);
  const base = '/api/desktop-sessions/claude/';
  const callsBeforeList = fs.readFileSync(calls, 'utf8');
  const localHistory = await (await get(base + 'list')).json();
  assert.deepEqual(localHistory.remoteHosts, [{hostId: 'ssh-isolated', displayName: 'Isolated host'}]);
  assert.ok(localHistory.sessions.some(row => row.id === 'claude:local:' + claudeThread));
  assert.equal((await get(base + 'list?host=smoke.invalid')).status, 400);
  assert.equal((await get(base + 'list?host=ssh-isolated&alias=smoke.invalid')).status, 400);
  assert.equal(fs.readFileSync(calls, 'utf8'), callsBeforeList, 'background client discovery must not contact SSH');
  const remoteList = await get(base + 'list?host=ssh-isolated');
  assert.equal(remoteList.status, 200);
  const [entry] = (await remoteList.json()).sessions;
  assert.equal(entry.nativeId, claudeThread);
  assert.equal(entry.host, 'ssh-isolated');
  assert.equal(entry.runtime, 'ssh');
  assert.equal(entry.access.readOnly, true);
  assert.ok(Object.values(entry.capabilities).every(flag => flag === false));
  const session = '?sessionId=' + encodeURIComponent(entry.id);
  const detail = await (await get(base + 'detail' + session + '&historyLimit=1')).json();
  assert.deepEqual(detail.messages.map(item => item.text), ['Remote Claude reply']);
  assert.equal(detail.messages[0].turnCompletedAt - detail.messages[0].turnStartedAt, 10000);
  const older = await (await get(base + 'detail' + session + '&historyBefore=' + detail.history.before)).json();
  assert.equal(older.messages[0].text, 'Remote Claude fixture');
  const synced = await (await get(base + 'sync' + session + '&mode=recent')).json();
  assert.equal(synced.session.host, 'ssh-isolated');
  assert.equal(synced.turns[0].completedAt - synced.turns[0].startedAt, 10000);
  assert.ok(synced.rows.some(row => row.text === 'Remote Claude reply'));
  for (const value of [detail, synced]) {
    assert.equal(value.session.access.workspaceScope, undefined);
    assert.equal(value.notificationRead, undefined);
    assert.equal(value.sessionGuard, undefined);
    assert.equal(value.profileIdentity, undefined);
    assert.doesNotMatch(JSON.stringify(value), /hidden remote event|Claude saved reply/);
  }
  assert.ok((await get(base + 'workspace/preview' + session + '&scope=project&path=example.bin')).status >= 400);
  assert.ok((await get(base + 'notifications' + session)).status >= 400);
  if (!sshOnly) {
    const browser = await launchBrowser(chromium);
    try {
      const page = await browser.newPage();
      page.setDefaultTimeout(15000);
      await page.goto(origin);
      await page.locator('#username').fill('admin');
      await page.locator('#password').fill(password);
      await page.locator('#login-button').click();
      await page.locator('.client-picker:visible').first().click();
      await page.locator('.client-picker-options [data-client-id="claude"]').click();
      const row = page.locator('.ds-session-row:visible').filter({hasText: 'Remote Claude fixture'}).first();
      await row.click();
      const messages = page.locator('.ds-messages:visible');
      await messages.getByText('Remote Claude reply', {exact: true}).first().waitFor();
      fs.appendFileSync(remoteHistory, event('assistant', 'Remote Claude updated'));
      await messages.getByText('Remote Claude updated', {exact: true}).first().waitFor();
    } finally {
      await browser.close();
    }
  }
  const beforeCreation = fs.readFileSync(calls, 'utf8');
  assert.equal((await get('/api/projects?kind=cli&host=ssh-isolated')).status, 501);
  assert.equal((await get('/api/projects/models?kind=cli&host=ssh-isolated&project=remote')).status, 501);
  const create = {id: randomUUID(), project: 'remote', title: '', kind: 'cli'};
  assert.equal((await post('/api/sessions?host=ssh-isolated', create)).status, 501);
  assert.equal(fs.readFileSync(calls, 'utf8'), beforeCreation, 'read-only SSH must never dispatch remote creation');
  fs.unlinkSync(registry);
  assert.equal((await get(agents)).status, 400);
  assert.equal((await get(base + 'sync' + session)).status, 400);
  assert.equal((await get(base + 'detail' + session)).status, 400);
  assert.equal((await get(base + 'list?host=ssh-isolated')).status, 400);
  assert.equal(fs.readFileSync(calls, 'utf8'), beforeCreation, 'removed Claude hosts cannot be contacted');
  assert.equal((await get(route)).status, 400, 'unregistered host must not fall back to local history');
  assert.equal((await post('/api/logout', {})).status, 200);
  console.log('Packaged SSH cancel, private install, reuse, Hello, read-only Codex and Claude history isolation passed over local transport');
}

// An isolated native service, like rust/test-support/antigravity.rs. Use an
// actual process and loopback listener so the packaged owner checks run.
async function serveNativeFixture() {
  const folder = path.join(process.env.HOME, '.gemini', 'antigravity');
  const id = process.argv[3];
  const server = require('node:http').createServer((request, response) => {
    assert.equal(request.headers['x-codeium-csrf-token'], 'only-for-synthetic-test');
    const method = request.url.split('/').at(-1);
    if (method === 'GetCascadeTrajectorySteps') {
      assert.ok(fs.existsSync(path.join(folder, 'idle')));
      let body = '';
      request.setEncoding('utf8');
      request.on('data', chunk => {body += chunk;});
      request.on('end', () => {
        assert.deepEqual(JSON.parse(body), {cascadeId:id, stepOffset:3});
        fs.appendFileSync(path.join(folder, 'clock-reads'), '1');
        response.end(JSON.stringify({steps:[{type:'CORTEX_STEP_TYPE_PLANNER_RESPONSE',status:'CORTEX_STEP_STATUS_DONE',
          metadata:{sourceTrajectoryStepInfo:{stepIndex:3}, createdAt:'2026-12-24T08:30:02.123456Z',
            completedAt:'2026-12-24T08:30:08Z'}, privateData:'hidden reply metadata'}]}));
      });
      return;
    }
    request.resume();
    if (method === 'GetUserStatus') return response.end(JSON.stringify({userStatus:{userId:'test'}}));
    assert.equal(method, 'GetAllCascadeTrajectories');
    const idle = fs.existsSync(path.join(folder, 'idle'));
    const status = idle ? 'CASCADE_RUN_STATUS_IDLE' : 'CASCADE_RUN_STATUS_RUNNING';
    response.end(JSON.stringify({trajectorySummaries:{[id]:{
      status, trajectoryId:'current', stepCount:4, lastUserInputStepIndex:1,
      lastUserInputTime:'2026-12-24T08:30:01Z',
    }}}));
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  fs.writeFileSync(path.join(folder, 'cli.log'),
    'Language server listening on random port at ' + server.address().port + ' for local HTTP\n');
  fs.writeFileSync(path.join(folder, 'daemon/hub_local.json'),
    JSON.stringify({pid:process.pid, httpPort:1, csrfToken:'only-for-synthetic-test'}));
  process.stdout.write('ready');
  process.stdin.resume();
  await once(process.stdin, 'end');
  server.close();
  server.closeAllConnections();
}

async function localManagement(origin) {
  const headers = {Origin:origin};
  const api = async (route, body) => {
    const options = body === undefined ? {headers} : {
      method:'POST', headers:{...headers, 'Content-Type':'application/json'}, body:JSON.stringify(body),
    };
    const response = await fetch(new URL('/api/' + route, origin), {
      ...options, redirect:'error', signal:AbortSignal.timeout(10000),
    });
    assert.equal(response.status, 200, route + ' failed with ' + response.status);
    if (route === 'login') headers.Cookie = response.headers.get('set-cookie').split(';')[0];
    return response.json();
  };
  await api('login', {username:'admin', password});
  headers['X-CSRF-Token'] = (await api('auth')).csrf;
  return api;
}

function stageHarnessPlugin(home) {
  const folder = path.join(home, 'harness');
  const plugin = path.join(folder, 'package');
  const source = path.join(root, 'bridge/clients/deepseek');
  fs.mkdirSync(plugin, {recursive:true, mode:0o700});
  for (const file of ['index.mjs', 'package.json', 'cordis.patch.yml']) {
    fs.copyFileSync(path.join(source, 'plugin', file), path.join(plugin, file));
  }
  fs.copyFileSync(path.join(source, 'host.mjs'), path.join(plugin, 'host.mjs'));
  return folder;
}

// Keep the official Harness adapter and replace only the Messages endpoint.
// A second, unfinished request proves that cancel reaches the model transport.
async function harnessModel() {
  const state = {prompts: [], cancelled: false};
  const server = http.createServer(async (request, response) => {
    assert.equal(request.method, 'POST');
    assert.equal(request.url, '/v1/messages');
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const {messages, model, stream} = JSON.parse(Buffer.concat(chunks));
    assert.equal(stream, true);
    const last = messages.at(-1);
    assert.equal(last.role, 'user');
    const text = JSON.stringify(last.content);
    const prompt = ['Bridge answer', 'Bridge hold'].find(value => text.includes(value));
    assert.ok(prompt, 'Unexpected Harness prompt');
    state.prompts.push(prompt);
    const usage = {input_tokens: 12, output_tokens: 3};
    const start = {id: 'msg_' + randomUUID(), type: 'message', role: 'assistant',
      content: [], model, stop_reason: null, stop_sequence: null, usage};
    const emit = frame => response.write('event: ' + frame.type + '\ndata: ' + JSON.stringify(frame) + '\n\n');
    response.writeHead(200, {'Content-Type': 'text/event-stream', Connection: 'close'});
    emit({type: 'message_start', message: start});
    if (prompt === 'Bridge hold') {
      response.once('close', () => { state.cancelled = !response.writableEnded; });
      return;
    }
    emit({type: 'content_block_start', index: 0, content_block: {type: 'text', text: ''}});
    emit({type: 'content_block_delta', index: 0, delta: {type: 'text_delta', text: 'Harness loopback reply'}});
    emit({type: 'content_block_stop', index: 0});
    emit({type: 'message_delta', delta: {stop_reason: 'end_turn', stop_sequence: null}, usage});
    emit({type: 'message_stop'});
    response.end();
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return {server, state, baseURL: 'http://127.0.0.1:' + server.address().port};
}

async function exerciseHarnessTurns(api, base, sessionId, model) {
  const detail = () => api(base + 'detail?sessionId=' + sessionId);
  const submit = (name, session, body) => api(base + name, {
    id: randomUUID(), sessionId, expectedState: session.controlRevision, ...body,
  });
  async function waitForTurn(label, matches) {
    const deadline = Date.now() + 30000;
    do {
      const page = await detail();
      if (matches(page)) return page;
      await delay(150);
    } while (Date.now() < deadline);
    assert.fail('Harness did not reach ' + label);
  }
  const detached = (await detail()).session;
  assert.equal((await submit('resume', detached)).status, 'ready');
  const ready = (await detail()).session;
  const first = {text: 'Bridge answer', mode: 'send', id: randomUUID()};
  assert.equal((await submit('send', ready, first)).status, 'accepted');
  const completed = await waitForTurn('completed reply', page => page.session.status === 'idle'
    && page.messages.some(message => message.forkMessageId));
  const answer = completed.messages.find(message => message.forkMessageId);
  assert.equal(answer.turnStatus, 'completed');
  assert.equal(answer.text, 'Harness loopback reply');
  await assert.rejects(submit('send', ready, first), /409/);
  const fork = {messageId: answer.forkMessageId, id: randomUUID()};
  const child = await submit('fork', completed.session, fork);
  assert.equal(child.status, 'ready');
  assert.notEqual(child.result.id, sessionId);
  assert.equal((await submit('fork', completed.session, fork)).replayed, true);
  const branch = await api(base + 'detail?sessionId=' + child.result.id);
  assert.equal(branch.session.connectionState, 'detached');
  assert.ok(branch.messages.some(message => message.text === answer.text));
  const idle = (await detail()).session;
  assert.equal((await submit('send', idle, {text: 'Bridge hold', mode: 'send'})).status, 'accepted');
  const active = await waitForTurn('active request', page => model.prompts.length === 2
    && page.session.status === 'active' && page.session.capabilities.stop);
  await assert.rejects(submit('stop', idle), /409/);
  assert.equal(model.cancelled, false);
  assert.equal((await submit('stop', active.session)).status, 'accepted');
  await waitForTurn('cancelled request', page => model.cancelled && page.session.status === 'idle');
  await assert.rejects(submit('stop', active.session), /409/);
  assert.deepEqual(model.prompts, ['Bridge answer', 'Bridge hold']);
  console.log('Official Harness send, completed reply, fork, replay and active cancellation passed');
}

async function exerciseNativeHarness(origin, home) {
  const folder = stageHarnessPlugin(home);
  const project = path.join(folder,'workspace');
  const dshHome = path.join(folder,'home');
  fs.mkdirSync(project,{mode:0o700});
  fs.mkdirSync(dshHome,{mode:0o700});
  const overlay = path.join(folder,'plugin.yml');
  const plugin = pathToFileURL(path.join(folder,'package/index.mjs')).href;
  const patch = fs.readFileSync(path.join(folder,'package/cordis.patch.yml'),'utf8');
  fs.writeFileSync(overlay,patch.replace('name: dsh-codex-mobile-bridge','name: '+plugin)
    + '\n- id: session-title-llm\n  disabled: true\n');
  const model = await harnessModel();
  const host = spawn('dsh',['--profile','selected','--from-default-profile','web','--patch',overlay,
    '--no-open','--host','127.0.0.1','--port','0'],{
    cwd:project,detached:true,stdio:'ignore',
    env:{PATH:process.env.PATH,LD_LIBRARY_PATH:process.env.LD_LIBRARY_PATH,HOME:folder,DSH_HOME:dshHome,
      DSH_TELEMETRY_DISABLED:'1',DEEPSEEK_API_KEY:'offline-fixture',DEEPSEEK_BASE_URL:model.baseURL,NO_COLOR:'1'},
  });
  const closed = once(host,'exit');
  try {
    const directory = path.join(dshHome,'profiles/selected/codex-mobile-bridge');
    const endpoint = path.join(directory,'endpoint.json');
    for (let i=0;i<400&&!fs.existsSync(endpoint);i++) {
      assert.equal(host.exitCode,null,'Harness exited before loading the Bridge plugin');
      await delay(100);
    }
    const {port,pid} = JSON.parse(fs.readFileSync(endpoint,'utf8'));
    assert.equal(pid,host.pid);
    const {token} = JSON.parse(fs.readFileSync(path.join(directory,'connection.json'),'utf8'));
    const {dev:device,ino:inode} = fs.statSync(project);
    const create = await fetch('http://127.0.0.1:'+port+'/mobile',{
      method:'POST',redirect:'error',signal:AbortSignal.timeout(15000),
      headers:{Authorization:'Bearer '+token,'Content-Type':'application/json'},
      body:JSON.stringify({action:'create',body:{revision:15,id:randomUUID(),projectDirectory:{cwd:project,device,inode}}}),
    });
    assert.equal(create.status,200,'Harness native project creation');
    assert.equal((await create.json()).status,'ready');
    const api = await localManagement(origin);
    await api('clients',{provider:'deepseek',enabled:true});
    const base = 'desktop-sessions/deepseek/';
    const {sessions} = await api(base+'list');
    assert.equal(sessions.length,1);
    const sessionId = sessions[0].id;
    const read = name=>api(base+name+'?sessionId='+sessionId);
    const submit = (name,state,body)=>api(base+name,{
      id:randomUUID(),sessionId,expectedState:state.controlRevision,...body,
    });
    const {session:detached} = await read('detail');
    assert.equal(detached.connectionState,'detached');
    await assert.rejects(read('access'),/403/);
    assert.equal((await submit('resume',detached)).status,'ready');
    const {session:ready} = await read('detail');
    assert.equal(ready.capabilities.permissions,true);
    const {mode,options,accessRevision} = await read('access');
    assert.equal(mode,'workspace-write');
    assert.equal(options.find(o=>o.value==='danger-full-access').requiresConfirmation,true);
    assert.equal((await submit('access',ready,{mode:'read-only',accessRevision})).status,'accepted');
    const {session:safer} = await read('detail');
    assert.equal(safer.permissionMode,'read-only');
    assert.notEqual(safer.draftAccountIdentity,ready.draftAccountIdentity);
    const catalog = await api(base+'catalog?section=models&sessionId='+sessionId);
    const alternate = catalog.models.find(model=>model.id!==safer.model);
    assert.ok(alternate);
    assert.equal((await submit('settings',safer,{model:alternate.id,modelCatalogIdentity:catalog.cache.identity})).status,'accepted');
    const {session:selected} = await read('detail');
    assert.equal(selected.model,alternate.id);
    assert.equal(selected.permissionMode,'read-only');
    const skills = await api(base+'catalog?section=skills&sessionId='+sessionId);
    assert.equal(skills.nativeSkillCommands,true);
    assert.deepEqual((await read('tasks')).tasks,[]);
    assert.equal((await submit('rename',selected,{title:'Native Harness fixture'})).status,'confirmed');
    const {session:renamed} = await read('detail');
    assert.equal(renamed.title,'Native Harness fixture');
    assert.equal(renamed.capabilities.archive,true);
    assert.equal((await submit('archive',renamed,{archived:true,disconnect:true})).status,'confirmed');
    const {session:archived} = await read('detail');
    assert.equal(archived.archived,true);
    assert.equal(archived.readOnly,true);
    assert.equal(archived.capabilities.unarchive,true);
    assert.equal(archived.capabilities.resume,false);
    assert.equal((await submit('archive',archived,{archived:false})).status,'confirmed');
    const {session:restored} = await read('detail');
    assert.equal(restored.archived,false);
    assert.equal(restored.connectionState,'detached');
    assert.equal(restored.model,alternate.id);
    assert.equal(restored.title,renamed.title);
    await assert.rejects(read('access'),/403/);
    const mixed = await read('organization');
    assert.equal(mixed.projectReadOnly,true);
    assert.equal(mixed.sectionScope,'bridge');
    const section = {id:randomUUID(),sessionId,kind:'create-section',title:'Review',expectedState:mixed.organizationRevision};
    assert.equal((await api(base+'organization',section)).status,'confirmed');
    assert.equal((await read('detail')).session.sectionName,'Review');
    assert.equal((await submit('resume',restored)).status,'ready');
    const assigned = await read('organization');
    assert.equal(assigned.projectScope,'native');
    assert.ok(assigned.projectId && assigned.projectRevision);
    const remove = {id:randomUUID(),sessionId,kind:'project',targetId:null,
      expectedId:assigned.projectId,expectedState:assigned.projectRevision};
    assert.equal((await api(base+'organization',remove)).status,'confirmed');
    await assert.rejects(api(base+'organization',remove),/403|409/);
    const {session:outside} = await read('detail');
    assert.equal(outside.connectionState,'detached');
    assert.equal(outside.projectId,null);
    assert.equal(outside.cwd,restored.cwd);
    assert.equal((await submit('resume',outside)).status,'ready');
    const unassigned = await read('organization');
    assert.ok(unassigned.projects.some(choice=>choice.id===assigned.projectId));
    const add = {id:randomUUID(),sessionId,kind:'project',targetId:assigned.projectId,
      expectedId:null,expectedState:unassigned.projectRevision};
    assert.equal((await api(base+'organization',add)).status,'confirmed');
    const {session:inside} = await read('detail');
    assert.equal(inside.projectId,assigned.projectId);
    assert.equal(inside.sectionName,'Review');
    assert.equal(inside.model,restored.model);
    assert.equal(inside.connectionState,'detached');
    console.log('Official Harness project removal, same-directory attachment, Bridge section and revocation passed');
    const choices = await api(base+'projects');
    assert.equal(choices.browseDirectories,false);
    const selectedProject = choices.projects.find(row=>row.cwd===project);
    assert.ok(selectedProject && selectedProject.key!==project,'registered Harness workspace');
    const projectKey = selectedProject.key;
    const models = await api(base+'create-models?environment=desktop&projectKey='+projectKey);
    const createChat = {id:randomUUID(),sessionId:null,environment:'desktop',projectKey,
      title:'Harness gateway fixture',model:models.models[0].id,modelCatalogIdentity:models.cache.identity};
    const created = await api(base+'create',createChat);
    assert.equal(created.status,'ready','native Harness workspace creation');
    assert.notEqual(created.result.id,sessionId);
    const replay = await api(base+'create',createChat);
    assert.equal(replay.replayed,true);
    assert.equal(replay.result.id,created.result.id);
    assert.equal((await api(base+'list')).sessions.length,2);
    const fresh = (await api(base+'detail?sessionId='+created.result.id)).session;
    assert.equal(fresh.title,createChat.title);
    assert.equal(fresh.model,createChat.model);
    assert.equal(fresh.connectionState,'detached');
    await exerciseHarnessTurns(api, base, created.result.id, model.state);
    await api('clients',{provider:'deepseek',enabled:false});
    await api('logout',{});
    console.log('Official Harness plugin, projection, permission, model, skills, tasks, rename, archive, restore, creation and replay passed');
  } finally {
    model.server.close();
    model.server.closeAllConnections();
    if (host.exitCode===null && host.signalCode===null && host.pid) process.kill(-host.pid,'SIGTERM');
    await closed;
  }
}

async function exerciseHarness(origin, home) {
  const folder = stageHarnessPlugin(home);
  const items = [{sessionId:'session-one', running:false, cwd:path.join(home,'fixture/project'),
    updatedAt:1700000000000, projections:{values:{title:'Harness fixture'}}}];
  const records = [
    ['turn/start',{}], ['user/message',{content:'Read the plan'}],
    ['user/message',{message:{source:{kind:'system'},content:'private-context'}}],
    ['assistant/message',{message:{content:[{type:'thinking',text:'private-reasoning'},
      {type:'text',text:'Plan read'}]}}], ['turn/end',{reason:{kind:'completed'}}],
  ].map(([type,data],seq) => ({event:{type,seq,data:{turn:89,...data}}}));
  fs.writeFileSync(path.join(folder,'dsh-history.json'), JSON.stringify({control:true,items,records}));
  const host = spawn(process.execPath, [path.join(root,'tests/fixtures/dsh-manual-host.mjs'),'history'], {
    cwd:folder, env:{...process.env, HOME:home}, stdio:['pipe','ignore','inherit'],
  });
  const closed = once(host, 'exit');
  try {
    for (let i=0; i<100 && !fs.existsSync(path.join(folder,'ready')); i++) {
      assert.equal(host.exitCode, null, 'Harness fixture exited before binding');
      await delay(50);
    }
    assert.ok(fs.existsSync(path.join(folder,'ready')), 'Harness fixture did not bind');
    const api = await localManagement(origin);
    await api('clients', {provider:'deepseek',enabled:true});
    const base = 'desktop-sessions/deepseek/';
    const accounts = await api(base + 'accounts');
    assert.equal(accounts.canSwitch, false);
    assert.equal((await api(base + 'account')).cache.identity, accounts.modelCatalogIdentity);
    const sessionId = (await api(base + 'list')).sessions[0].id;
    const policy = base + 'notifications?sessionId=' + sessionId;
    assert.equal((await api(policy)).requests,'inherit');
    assert.equal((await api(policy,{requests:'on',completion:'inherit'})).notifyOnRequest,true);
    const before = await api('mobile/events');
    const detail = async () => (await api(base + 'detail?sessionId=' + sessionId)).session;
    const submit = async (name, session, body) => api(base + name, {
      ...body, sessionId, id:randomUUID(), expectedState:session.controlRevision,
    });
    const detached = await detail();
    assert.equal(detached.connectionState,'detached');
    assert.ok(!fs.existsSync(path.join(folder,'operations.jsonl')));
    assert.equal((await submit('resume', detached)).status, 'ready');
    const ready = await detail();
    assert.equal(ready.capabilities.send,true);
    const catalog = await api(base + 'catalog?section=models&sessionId=' + sessionId);
    assert.equal(catalog.skills,undefined);
    const skillUrl = base+'catalog?section=skills&sessionId='+sessionId;
    const skills = await api(skillUrl);
    assert.equal(skills.nativeSkillCommands,true);
    assert.deepEqual(skills.skills.filter(skill=>skill.selectable).map(skill=>skill.name),['review','test-api']);
    assert.equal(skills.models,undefined);
    assert.equal(catalog.cache.identity, ready.modelCatalogIdentity);
    assert.equal((await submit('settings', ready, {model:catalog.models[0].id, effort:'high',
      modelCatalogIdentity:catalog.cache.identity})).status,'accepted');
    const selected = await detail();
    assert.equal(selected.effort,'high');
    assert.equal(selected.draftAccountIdentity,ready.draftAccountIdentity);
    const hint = selected.composerPrediction;
    assert.equal(hint.status,'available');
    const sample = {sessionId,sourceTurnId:hint.sourceTurnId,predictionId:hint.id,generate:true,
      options:{mode:'native',account:selected.draftAccountIdentity}};
    const samples = path.join(folder,'samples.jsonl');
    assert.ok(!fs.existsSync(samples));
    const other = await localManagement(origin);
    await assert.rejects(other(base+'prediction',sample),/409/);
    await assert.rejects(other(base+'tasks?sessionId='+sessionId),/403/);
    await assert.rejects(other(skillUrl),/403/);
    await assert.rejects(other(base+'compact',{id:randomUUID(),sessionId,expectedState:selected.controlRevision}),/409/);
    await other('logout',{});
    assert.deepEqual(await api(base+'prediction',sample),{text:'Check the last change'});
    assert.deepEqual(await api(base+'prediction',sample),{text:'Check the last change'});
    assert.deepEqual(JSON.parse(fs.readFileSync(samples,'utf8')),{model:'fixture',reasoningEffort:'high',count:2});
    await assert.rejects(submit('send',selected,{text:'Smoke message',mode:'send',plugins:['internal']}),/409/);
    assert.equal((await submit('send', selected, {text:'Smoke message',mode:'send',plugins:['review']})).status,'queued');
    const active = await detail();
    assert.equal(active.composerPrediction,undefined);
    assert.equal(active.capabilities.compact,false);
    await assert.rejects(submit('compact',active),/409/);
    await assert.rejects(api(base+'prediction',sample),/409/);
    assert.equal(active.requests[0].tool,'fixture-tool');
    let notices = [];
    for (let i=0; i<40 && notices.length<2; i++) {
      await delay(200);
      const inbox = await api('mobile/events?after=' + before.cursor);
      notices = inbox.events.filter(event => event.host==='desktop:deepseek' && event.threadId===sessionId);
    }
    assert.deepEqual(notices.map(item=>item.kind),['request','request']);
    assert.ok(notices.every(item=>!JSON.stringify(item).includes('fixture-tool')));
    await submit('respond',active,{requestId:active.requests[0].id,decision:'accept'});
    const question = await detail();
    assert.equal(question.requests[0].needsInput,true);
    await submit('respond',question,{requestId:question.requests[0].id,decision:'accept',
      answers:{color:{answers:['Blue']},detail:{answers:['explanation']}}});
    await submit('stop',await detail());
    assert.equal((await detail()).status,'idle');
    const idle = await detail();
    const renamed = await submit('rename',idle,{title:'Verified Harness title'});
    assert.equal(renamed.status,'confirmed');
    assert.equal(renamed.scope,'native');
    const fresh = await detail();
    assert.equal(fresh.title,'Verified Harness title');
    assert.equal(fresh.contextUsage.usedTokens,1024);
    await assert.rejects(submit('compact',idle),/409/);
    assert.equal((await submit('compact',fresh)).status,'accepted');
    const compacted = await detail();
    assert.equal(compacted.contextUsage.usedTokens,128);
    const list = async () => (await api(base+'tasks?sessionId='+sessionId)).tasks;
    const tasks = await list();
    assert.deepEqual(tasks.map(task=>task.title),['Build','Index','Review']);
    assert.equal((await submit('stop-task',compacted,{taskId:tasks[0].id})).status,'accepted');
    assert.equal((await submit('stop-task',compacted,{taskId:tasks[2].id})).status,'accepted');
    assert.deepEqual((await list()).map(task=>task.status),['killed','running','idle']);
    const log = fs.readFileSync(path.join(folder,'operations.jsonl'),'utf8').trim().split('\n').map(JSON.parse);
    assert.deepEqual(log.slice(6),[{rename:'Verified Harness title'},'/compact',{kill:'build'},{interrupt:'child-review'}]);
    assert.equal(log[1].reasoningEffort,'high');
    assert.equal(log[2].content[0].text,'/review\n\nSmoke message');
    assert.equal(log[3],'allowed-once');
    assert.deepEqual(log[4].answers[0].selected,['Blue']);
    await api('clients', {provider:'deepseek',enabled:false});
    await api('logout', {});
    console.log('Packaged Harness account, passive history, explicit resume, settings, isolated draft, send, notifications, approval, questions, stop, rename, compact, job and child cancellation and disable passed');
  } finally {
    host.stdin.end();
    assert.equal((await closed)[0],0);
  }
}

async function exerciseAntigravity(control, origin, home) {
  const conversationId = randomUUID();
  const folder = path.join(home, '.gemini', 'antigravity');
  const bin = path.join(home, '.gemini', 'bin');
  const exe = path.join(bin, 'agy');
  const logs = path.join(folder, 'brain', conversationId, '.system_generated/logs');
  const transcriptPath = path.join(logs, 'transcript.jsonl');
  fs.mkdirSync(logs, {recursive:true});
  fs.mkdirSync(bin);
  fs.mkdirSync(path.join(folder, 'daemon'));
  fs.writeFileSync(transcriptPath, JSON.stringify({type:'USER_INPUT',step_index:1,content:'Original message'}));
  const db = new DatabaseSync(path.join(folder, 'conversation_summaries.db'));
  try {
    db.exec('CREATE TABLE conversation_summaries(conversation_id,title,preview,last_modified_time,workspace_uris,source,step_count,nesting_depth,parent_conversation_id,not_fully_idle,status,last_user_input_time,last_user_input_step_index)');
    db.prepare("INSERT INTO conversation_summaries VALUES (?, 'Test', '', 1, '', '', 4, 0, NULL, 0, 'CASCADE_RUN_STATUS_IDLE', '2026-12-24T08:30:01Z', 1)").run(conversationId);
  } finally { db.close(); }
  fs.copyFileSync(process.execPath, exe);
  const {size, mtimeMs} = fs.statSync(exe);
  fs.writeFileSync(path.join(bin, 'agy.version.json'), JSON.stringify({
    schemaVersion:1, size, mtimeMs, ino:0, sha512:createHash('sha512').update(fs.readFileSync(exe)).digest('hex'),
    releaseBaseUrl:'https://storage.googleapis.com/antigravity-public/antigravity-cli',
  }));
  const env = {...process.env, HOME:home, XDG_DATA_HOME:home};
  const child = spawn(exe, [__filename, '--synthetic-antigravity', conversationId, '--app_data_dir=antigravity'],
    {env,stdio:['pipe','pipe','inherit']});
  const closed = once(child, 'exit');
  try {
    const [ready] = await Promise.race([once(child.stdout, 'data'), closed]);
    assert.equal(String(ready), 'ready');
    const api = await localManagement(origin);
    await api('clients', {provider:'antigravity',enabled:true});
    const base = 'desktop-sessions/antigravity/';
    const sessionId = (await api(base + 'list')).sessions[0].id;
    const detail = () => api(base + 'detail?sessionId=' + sessionId);
    const action = (name, values) => api(base + name, {sessionId,id:randomUUID(),...values});
    const manifest = path.join(home, '.gemini/config/plugins/codex-mobile-bridge/hooks.json');
    // Ratatui can skip blank cells while positioning words on a new screen.
    const press = async (key, label) => {
      control.key(key);
      for (const word of label.split(' ')) await waitForConsole(control, word);
    };
    await press('a', '启用 Antigravity Hook？');
    await press('n', '网关运行中');
    assert.ok(!fs.existsSync(manifest));
    await press('a', '启用 Antigravity Hook？');
    await press('y', '已启用 Antigravity Hook');
    const hooks = () => JSON.parse(fs.readFileSync(manifest, 'utf8'))['codex-mobile-bridge'];
    assert.equal(hooks().enabled, true);
    assert.equal(fs.statSync(manifest).mode & 0o777, 0o600);
    const invoke = async (name, fields={}) => {
      const spec = hooks()[name][0];
      const command = (spec.hooks || [spec])[0].command;
      const expected = packaged ? path.join(root, 'dist/rust-linux/bridge-cli-linux-' + process.arch, 'bridge-cli') : binary;
      const event = name.replace(/[A-Z]/g, s => '_' + s.toLowerCase()).slice(1);
      const profile = path.join(home,'bridge-cli-preview');
      const quote = input => "'" + input.replaceAll("'", "'\\''") + "'";
      assert.equal(command, quote(expected) + ' antigravity-hook ' + event + ' --state-dir ' + quote(profile));
      const hook = spawn('/bin/sh', ['-c', command], {env,stdio:['pipe','pipe','inherit'],timeout:8000});
      let output = '';
      hook.stdout.on('data', chunk => {output += chunk;});
      hook.stdin.end(JSON.stringify({hookEventName:name,conversationId,rootConversationId:conversationId,
        transcriptPath,initialNumSteps:3,invocationNum:1,...fields}));
      const [code] = await once(hook, 'close');
      assert.equal(code, 0);
      return JSON.parse(output);
    };
    assert.deepEqual(await invoke('PreToolUse'), {decision:'ask'});
    await action('resume');
    assert.equal((await detail()).capabilities.queue, false);
    await invoke('PreInvocation');
    const page = await detail();
    assert.equal(page.capabilities.queue, true);
    const options = () => api(base + 'access?sessionId=' + sessionId);
    const tool = {toolCall:{name:'run_command',args:{CommandLine:'fixture-command',ignored:'not-displayed'}}};
    assert.deepEqual(await invoke('PreToolUse',tool), {decision:'ask'});
    const setMode = async (mode,confirmed=false) => {
      const {accessRevision} = await options();
      const reply = await action('access', {mode,confirmed,accessRevision});
      assert.equal(reply.mode, mode);
    };
    await setMode('mobile-ask');
    for (const decision of ['accept','decline']) {
      const pending = invoke('PreToolUse',tool);
      let card;
      for (let attempt = 0; attempt < 40 && !card; attempt++) {
        await delay(100);
        card = (await detail()).session.requests[0];
      }
      assert.ok(card?.id.startsWith('agy-perm-'));
      assert.equal(card.input.command, 'fixture-command');
      assert.equal(JSON.stringify(card).includes('not-displayed'), false);
      await press('a', '停用 Antigravity Hook？');
      await press('n', '网关运行中');
      await action('respond',{decision,requestId:card.id});
      assert.equal((await pending).decision,decision === 'accept' ? 'allow' : 'deny');
    }
    await setMode('auto-allow',true);
    for (const stale of [{conversation_id:conversationId},{rootConversationId:null},{hookEventName:'Stop'},
      {toolCall:{name:'run_command',args:{command:'old'}}}]) {
      assert.equal((await invoke('PreToolUse',{...tool,...stale})).decision,'ask');
    }
    assert.equal((await invoke('PreToolUse',tool)).decision, 'allow');
    assert.equal((await invoke('PreToolUse',{toolCall:{name:'unsupported'}})).decision,'ask');
    await setMode('desktop');
    for (const [mode,text] of [['queue','later'],['steer','now']]) {
      const receipt = await action('send', {...page.session.sendTarget,mode,text});
      assert.equal(receipt.status, 'queued');
    }
    assert.deepEqual(await invoke('PostInvocation',{initial_num_steps:3}), {});
    assert.deepEqual(await invoke('PostInvocation',{invocationNum:null}), {});
    assert.deepEqual((await invoke('PostInvocation')).injectSteps, [{userMessage:'now'}]);
    assert.deepEqual(await invoke('PostInvocation'), {});
    assert.deepEqual((await detail()).queued.map(row => row.text), ['later']);
    fs.writeFileSync(path.join(folder, 'idle'), '');
    const terminal = {terminationReason:'NO_TOOL_CALL',fullyIdle:true,continuationActive:false,executionNum:0};
    assert.deepEqual(await invoke('Stop',{...terminal,continuationActive:null}), {});
    assert.ok((await invoke('Stop',terminal)).reason.endsWith('later'));
    assert.deepEqual(await invoke('Stop',terminal), {});
    assert.deepEqual((await detail()).queued, []);
    fs.appendFileSync(transcriptPath, '\n' + JSON.stringify({type:'PLANNER_RESPONSE', step_index:3,
      content:'Recorded answer', created_at:'2026-12-24T08:30:02.123Z'}) + '\n');
    const timed = await detail();
    const answer = timed.messages.at(-1);
    assert.equal(answer.turnCompletedAt - answer.turnStartedAt, 7000);
    const synced = await api(base + 'sync?mode=recent&sessionId=' + sessionId);
    assert.equal(synced.turns[0].completedAt - synced.turns[0].startedAt, 7000);
    assert.equal(fs.readFileSync(path.join(folder, 'clock-reads'), 'utf8'), '1');
    assert.doesNotMatch(JSON.stringify([timed, synced]), /hidden reply metadata/);
    await press('a', '停用 Antigravity Hook？');
    await press('y', '已停用 Antigravity Hook');
    assert.equal(hooks().enabled, false);
    await api('clients', {provider:'antigravity',enabled:false});
    await api('logout', {});
    console.log('Antigravity console consent, native hook command, tool decisions, queue, steer, single consumption and disable passed');
  } finally {
    child.stdin.end();
    await closed;
  }
}

async function exerciseConsoleDevices(address, control, profile) {
  const headers = {Origin: address, 'Content-Type':'application/json', 'User-Agent':'BridgeMobile/0.1-Android'};
  const login = await fetch(new URL('/api/login', address), {
    method:'POST', headers, body:JSON.stringify({username:'admin',password}), redirect:'error',
  });
  assert.equal(login.status, 200);
  headers.Cookie = login.headers.get('set-cookie').split(';')[0];
  const authenticated = async () => {
    const response = await fetch(new URL('/api/auth', address), {headers});
    return (await response.json()).authenticated;
  };
  const press = async (key, expected) => {
    control.key(key);
    await waitForConsole(control, expected);
  };
  await press('d', '登录设备与手机配对');
  assert.equal(control.shows(headers.Cookie.split('=')[1]), false);
  if (!pairingAddress) await press('p', '请先配置局域网入口');
  await press('u', '缓存复用');
  await press('n', '设备名称');
  await press('isolated-phone\r', '确认修改设备名称');
  await press('y', '设备状态已更新');
  assert.ok(control.shows('isolated-phone'));
  await press('x', '确认撤销');
  await press('n', '已取消');
  assert.equal(await authenticated(), true);
  await press('x', '确认撤销');
  await press('y', '设备状态已更新');
  assert.equal(await authenticated(), false);
  await press('f', '手动封禁名单（IP');
  await press('192.0.2.10\r', '确认保存手动封禁名单');
  await press('y', '封禁地址');
  await press('b', '确认解除');
  await press('y', '暂无登录设备');
  await press('\x1b', '网关运行中');
  for (const kind of ['request', 'processing', 'reply']) {
    assert.equal(fs.existsSync(path.join(profile, 'cli-access-' + kind + '.json')), false);
  }
  console.log('Console-only device usage, rename, cancellation, revocation, IP block and unblock passed');
}

const pairToken = link => new URL(link).hash.slice('#pair='.length);
const digest = value => createHash('sha256').update(value).digest('hex');
const mac = (key, value) => createHmac('sha256', key).update(value).digest('hex');

function requestFromPairingFixture(url, {ca, method = 'GET', headers = {}, body} = {}) {
  return new Promise((resolve, reject) => {
    const transport = url.protocol === 'https:' ? https : http;
    const req = transport.request(url, {method, headers, ca, agent:false, timeout:6000}, response => {
      const chunks = [];
      response.on('data', data => chunks.push(data));
      response.on('error', reject);
      response.on('end', () => resolve({status:response.statusCode, headers:response.headers,
        text:Buffer.concat(chunks).toString()}));
    });
    req.on('error', reject);
    req.on('timeout', () => req.destroy(new Error('Gateway request timed out')));
    req.end(body);
  });
}

async function fetchPairingAnchor(origin, secret, headers) {
  const url = new URL('/api/connection/certificate', origin);
  url.protocol = 'http:';
  const challenge = randomBytes(32).toString('hex');
  const verifier = digest(secret);
  url.search = new URLSearchParams({id:digest(verifier), challenge}).toString();
  const response = await requestFromPairingFixture(url, {headers});
  if (response.status !== 200) return {status:response.status};
  assert.ok(!response.headers['set-cookie']);
  const anchor = JSON.parse(response.text);
  const der = Buffer.from(anchor.certificate, 'base64');
  assert.ok(anchor.proof === mac(verifier, ['cmb-lan-v1', origin, challenge, digest(der)].join('\n')));
  return {status:200, ca:new X509Certificate(der).toString()};
}

function pairingDevice(origin, ca) {
  const {privateKey, publicKey} = generateKeyPairSync('ec', {namedCurve:'prime256v1'});
  const point = publicKey.export({format:'der', type:'spki'}).subarray(-65).toString('base64url');
  let epoch;
  const proof = (method, target) => {
    const nonce = randomBytes(16).toString('base64url');
    const message = ['cmb-device-v1', epoch.instance, origin, method, target, epoch.clock, nonce].join('\n');
    const signature = sign('sha256', Buffer.from(message), {key:privateKey, dsaEncoding:'ieee-p1363'});
    return ['v1', point, epoch.clock, nonce, signature.toString('base64url')].join('.');
  };
  const request = (target, {body, cookie, csrf, device, originHeader = origin} = {}) => {
    const method = body === undefined ? 'GET' : 'POST';
    const headers = {'User-Agent':'BridgeMobile/2.2.4-Android BridgeBuild/87', Origin:originHeader};
    if (cookie) headers.Cookie = cookie;
    if (csrf) headers['X-CSRF-Token'] = csrf;
    if (device !== false) headers['X-CMB-Device'] = device || proof(method, target);
    const json = body === undefined ? undefined : JSON.stringify(body);
    if (json !== undefined) Object.assign(headers, {'Content-Type':'application/json', 'Content-Length':Buffer.byteLength(json)});
    return requestFromPairingFixture(new URL(target, origin), {ca, method, headers, body:json});
  };
  const auth = async options => {
    const response = await request('/api/auth', options);
    assert.equal(response.status, 200);
    return JSON.parse(response.text);
  };
  return {request, proof, auth, async refresh() {
    epoch = (await auth({device:false})).deviceProof;
    assert.equal(epoch.version, 1);
    assert.match(epoch.instance, /^[a-f0-9]{32}$/);
    return epoch.instance;
  }};
}

async function exercisePairing(control, state, profile) {
  const [loopback, origin] = state.urls;
  assert.equal(state.urls.length, 2);
  assert.equal(new URL(origin).hostname, pairingAddress);
  assert.equal(new URL(origin).protocol, 'https:');
  const press = async (key, expected) => {
    control.key(key);
    await waitForConsole(control, expected);
  };
  const issue = async () => {
    await press('p', '选择已启用的局域网地址');
    await press('\r', '撤销并返回');
    const link = control.pairingLink();
    assert.ok(link?.startsWith(origin + '/#pair='), 'missing link for the selected LAN address');
    const token = pairToken(link);
    for (const name of fs.readdirSync(profile)) {
      const file = path.join(profile, name);
      if (fs.lstatSync(file).isFile()) assert.ok(!fs.readFileSync(file).includes(token), 'pairing token persisted');
    }
    return link;
  };
  await press('d', '登录设备与手机配对');
  const revoked = pairToken(await issue());
  const anchor = await fetchPairingAnchor(origin, revoked);
  assert.equal(anchor.status, 200);
  assert.equal((await fetchPairingAnchor(origin, revoked, {Cookie:'sample=forbidden'})).status, 403);
  const insecure = new URL('/api/auth', origin);
  insecure.protocol = 'http:';
  assert.equal((await requestFromPairingFixture(insecure)).status, 403);
  await assert.rejects(requestFromPairingFixture(new URL('/api/auth', origin)),
    {code:'UNABLE_TO_VERIFY_LEAF_SIGNATURE'});
  const phone = pairingDevice(origin, anchor.ca);
  const instance = await phone.refresh();
  await press('\x1b', '配对链接已撤销');
  assert.equal((await fetchPairingAnchor(origin, revoked)).status, 403);
  assert.equal((await phone.request('/api/pair', {body:{token:revoked}})).status, 401);
  for (const engine of [chromium, webkit]) {
    const browser = await launchBrowser(engine);
    try {
      // The independent phone fixture first verified the live leaf against
      // the profile anchor. These disposable contexts exercise the Web UI.
      const page = await browser.newPage({viewport:{width:390, height:840}, ignoreHTTPSErrors:true});
      const link = await issue();
      const token = pairToken(link);
      const wrongOrigin = await fetch(new URL('/api/pair', loopback), {method:'POST',
        headers:{Origin:loopback,'Content-Type':'application/json'}, body:JSON.stringify({token})});
      assert.equal(wrongOrigin.status, 401);
      assert.ok(!wrongOrigin.headers.has('set-cookie'));
      let submissions = 0;
      page.on('request', request => {
        if (new URL(request.url()).pathname === '/api/pair') submissions++;
      });
      // Handle both promises before navigation. A closed page also rejects the
      // pending exchange, and Playwright errors can include the one-use URL.
      const [exchange] = await Promise.all([
        page.waitForResponse(response => new URL(response.url()).pathname === '/api/pair'),
        page.goto(link),
      ]).catch(() => { throw new Error(engine.name() + ' pairing navigation or exchange failed'); });
      if (exchange.status() !== 200) {
        const headers = await exchange.request().allHeaders();
        const context = await page.evaluate(() => ({secure:isSecureContext, subtle:!!globalThis.crypto?.subtle}));
        throw new Error(engine.name() + ' rejected pair request ' + JSON.stringify({status:exchange.status(),
          origin:headers.origin, fetchSite:headers['sec-fetch-site'], signed:!!headers['x-cmb-device'],
          context, message:(await exchange.json()).error}));
      }
      const chat = page.getByText('Smoke chat', {exact:true}).first();
      await chat.waitFor();
      assert.ok(!page.url().includes('#pair='));
      await waitForConsole(control, '配对链接已使用');
      assert.equal((await phone.request('/api/pair', {body:{token}})).status, 401);
      await page.reload();
      await chat.waitFor();
      assert.equal(submissions, 1);
      await press('r', pairingAddress);
      await press('x', '确认撤销');
      await press('y', '设备状态已更新');
      await page.reload();
      await page.locator('#login-button').waitFor();
      assert.equal(submissions, 1);
      console.log(engine.name() + ' LAN pairing, cancellation, origin binding, single use, reload and revocation passed');
    } finally {
      await browser.close();
    }
  }
  const token = pairToken(await issue());
  assert.equal((await phone.request('/api/pair', {body:{token}, device:false})).status, 403);
  const paired = await phone.request('/api/pair', {body:{token}});
  assert.equal(paired.status, 200);
  assert.match(paired.headers['set-cookie'][0], /; Secure\b/);
  const cookie = paired.headers['set-cookie'][0].split(';')[0];
  const [cookieName, rootToken] = cookie.split('=');
  const proof = phone.proof('GET', '/api/auth');
  const auth = await phone.auth({cookie, device:proof});
  assert.ok(auth.authenticated && auth.trustedDevice);
  assert.equal(auth.mobileRoutes.endpoints[0], origin);
  assert.deepEqual(auth.mobileRoutes.unbound, []);
  assert.equal((await phone.auth({cookie, device:proof})).authenticated, false);
  assert.equal((await phone.request('/api/sessions', {cookie, device:false})).status, 401);
  assert.equal((await phone.request('/api/sessions', {cookie, originHeader:loopback})).status, 403);
  assert.equal((await phone.request('/api/sessions', {cookie})).status, 200);
  assert.ok((await fetchPairingAnchor(origin, rootToken)).ca === anchor.ca);
  const scope = 'cmbroute1_' + mac(rootToken, 'gateway-route-v1\n' + origin);
  const scopeKey = digest(scope);
  const challenge = randomBytes(32).toString('hex');
  const query = new URLSearchParams({device:auth.mobileRoutes.deviceId, id:digest(scopeKey), challenge});
  const verification = await phone.request('/api/connection/prove?' + query, {device:false});
  assert.equal(verification.status, 200);
  const identity = JSON.parse(verification.text);
  assert.equal(identity.deviceId, auth.mobileRoutes.deviceId);
  assert.ok(identity.proof === mac(scopeKey, [identity.deviceId, origin, challenge].join('\n')));
  const routeCookie = cookieName + '=' + scope;
  assert.equal((await phone.auth({cookie:routeCookie})).authenticated, true);
  const renewed = await phone.request('/api/connection/routes', {cookie:routeCookie, csrf:auth.csrf,
    body:{deviceId:identity.deviceId, bindings:{[origin]:{digest:scopeKey,
      proof:mac(digest(mac(rootToken, 'gateway-route-renew-v1')),
        ['route-grant-v1', identity.deviceId, origin, scopeKey].join('\n'))}}}});
  assert.equal(renewed.status, 200);
  await waitForConsole(control, '配对链接已使用');
  await press('\x1b', '网关运行中');
  console.log('Private TLS anchor, device proof, mobile routes and renewal passed');
  return {origin, ca:anchor.ca, instance, phone, routeCookie, cookieName,
    sync:auth.sessionSync, draft:auth.draftIdentity};
}

function addPreProofDevice(profile, cookieName) {
  // The stopped, disposable profile predates device-bound sessions. The old
  // row lacks both a key and routes, and can only resume after local approval.
  const db = new DatabaseSync(path.join(profile, 'auth-state.sqlite3'));
  const token = randomBytes(32).toString('base64url');
  try {
    const row = db.prepare('SELECT payload FROM auth_state WHERE id = 1').get();
    const state = JSON.parse(Buffer.from(row.payload).toString());
    state.book.sessions[digest(token)] = {csrf:randomBytes(32).toString('hex'), expiresAt:0,
      ip:pairingAddress, source:'direct', trustedDevice:true, name:'Prior phone'};
    db.prepare('UPDATE auth_state SET payload = ? WHERE id = 1').run(Buffer.from(JSON.stringify(state)));
  } finally {
    db.close();
  }
  return cookieName + '=' + token;
}

async function exercisePairingRestart(control, previous, cookie) {
  const {phone, routeCookie, instance, origin, ca} = previous;
  const press = async (key, expected) => {
    control.key(key);
    await waitForConsole(control, expected);
  };
  assert.equal((await phone.request('/api/sessions', {cookie:routeCookie})).status, 401);
  assert.notEqual(await phone.refresh(), instance);
  const restored = await phone.auth({cookie:routeCookie});
  assert.ok(restored.authenticated && restored.trustedDevice);
  assert.deepEqual(restored.sessionSync, previous.sync);
  assert.deepEqual(restored.draftIdentity, previous.draft);
  const prior = pairingDevice(origin, ca);
  await prior.refresh();
  assert.equal((await prior.request('/api/sessions', {cookie:routeCookie})).status, 401);
  assert.equal((await prior.auth({cookie, device:false})).authStatus, 'unknownRejected');
  const pending = await prior.auth({cookie});
  assert.equal(pending.authStatus, 'confirmationPending');
  assert.match(pending.deviceConfirmation, /^\d{6}$/);
  assert.equal((await prior.request('/api/sessions', {cookie})).status, 401);
  await press('d', '登录设备与手机配对');
  await press('\x1b[B', '原设备等待确认');
  await press('c', '请输入所选手机上显示的六位确认码');
  await press(pending.deviceConfirmation + '\r', '确认允许所选手机');
  await press('y', '设备状态已更新');
  const approved = await prior.auth({cookie});
  assert.ok(approved.authenticated && approved.trustedDevice);
  assert.equal((await phone.request('/api/sessions', {cookie})).status, 401);
  assert.equal((await prior.request('/api/sessions', {cookie})).status, 200);
  await press('\x1b[B', 'phone');
  await press('x', '确认撤销');
  await press('y', '设备状态已更新');
  assert.equal((await prior.request('/api/sessions', {cookie})).status, 401);
  assert.equal((await phone.request('/api/sessions', {cookie:routeCookie})).status, 200);
  await press('x', '确认撤销');
  await press('y', '设备状态已更新');
  assert.equal((await phone.request('/api/sessions', {cookie:routeCookie})).status, 401);
  await press('\x1b', '网关运行中');
  console.log('Stable LAN identity, restart, prior-device confirmation and separate revocations passed');
}

async function exerciseNativeSubscription(address, home) {
  const origin = new URL(address).origin;
  // This stream includes two 12-second heartbeats and two filesystem scan cycles.
  const signal = AbortSignal.timeout(45000);
  const headers = {Origin: origin, 'User-Agent': 'BridgeMobile/0.1-Android'};
  const post = (route, value) => fetch(new URL(route, origin), {
    method: 'POST', body: JSON.stringify(value), signal,
    headers: {...headers, 'Content-Type': 'application/json'}, redirect: 'error',
  });
  const get = route => fetch(new URL(route, origin), {headers, signal, redirect: 'error'});
  const login = await post('/api/login', {username: 'admin', password});
  assert.equal(login.status, 200);
  headers.Cookie = login.headers.get('set-cookie').split(';')[0];
  const auth = await (await get('/api/auth')).json();
  assert.equal(auth.authenticated, true);
  assert.equal(auth.notifications, true);
  assert.equal(auth.trustedDevice, false);
  assert.equal(auth.sessionSync.version, 1);
  assert.ok(auth.updateTopics.includes('activity'));
  assert.ok(auth.enabledClients.includes('claude'));
  assert.match(auth.sessionSync.gatewayId, /^[a-f0-9]{32}$/);
  assert.match(auth.sessionSync.identity, /^[a-f0-9]{64}$/);
  assert.match(auth.listCacheIdentity, /^[a-f0-9]{64}$/);
  assert.match(auth.cookieName, /^codex_mobile_session_[a-f0-9]{24}$/);
  assert.equal(headers.Cookie.split('=')[0], auth.cookieName);
  const response = await get('/api/updates');
  assert.equal(response.status, 200);
  assert.equal(response.headers.get('content-type'), 'text/event-stream');
  const stream = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let pending = '';
  async function frame() {
    while (!pending.includes('\n\n')) {
      const chunk = await stream.read();
      assert.equal(chunk.done, false, 'subscription closed before the next signal');
      pending += chunk.value;
    }
    const end = pending.indexOf('\n\n');
    const line = pending.slice(0, end);
    pending = pending.slice(end + 2);
    return line;
  }
  try {
    assert.equal(await frame(), 'data: changed');
    const baseline = await (await get('/api/mobile/events?after=0')).json();
    assert.equal(baseline.cursor, 0);
    assert.match(baseline.streamId, /^[a-f0-9]{32}$/);
    assert.match(baseline.revision, /^[a-f0-9]{32}$/);
    assert.equal(await frame(), ': heartbeat');
    headers['X-CSRF-Token'] = auth.csrf;
    const activity = await post('/api/activity', {hosts: {local: [thread, projectThread, thread]}});
    assert.equal(activity.status, 200);
    assert.deepEqual((await activity.json()).sessions.map(row => [row.id, row.recency, row.connected]),
      [[thread, 12000, false], [projectThread, 11000, false]]);
    const completion = {type: 'event_msg', timestamp: '2026-12-24T10:00:12Z', payload: {type: 'task_complete', thread_id: thread, turn_id: 'turn-1'}};
    fs.appendFileSync(path.join(home, 'sessions', 'fixture.jsonl'), '\n' + JSON.stringify(completion) + '\n');
    assert.equal(await frame(), 'data: changed');
    const completed = await (await get('/api/mobile/events?after=0')).json();
    assert.equal(completed.streamId, baseline.streamId);
    assert.equal(completed.cursor, 1);
    assert.deepEqual(completed.events.map(event => [event.threadId, event.kind, event.unread]), [[thread, 'completion', true]]);
    const conversation = await (await get('/api/sessions/' + thread + '/conversation?host=local')).json();
    const route = '/api/sessions/' + thread + '/sync?host=local&mode=recent';
    const first = await (await get(route)).json();
    assert.deepEqual(first.rows.map(row => row.kind), ['userMessage', 'processPage', 'agentMessage', 'fileChanges']);
    assert.equal(first.turns[0].status, 'completed');
    const cached = await (await get(route + '&ifVersion=' + first.version)).json();
    assert.equal(cached.notModified, true);
    assert.deepEqual(cached.rows, []);
    assert.deepEqual(cached.index, first.index);
    const bookmark = cached.meta.notificationRead;
    assert.deepEqual(conversation.meta.notificationRead, bookmark);
    assert.deepEqual(bookmark, {streamId: baseline.streamId, cursor: 1, host: 'local', threadId: thread});
    const mark = {provider: 'codex', through: bookmark.cursor, host: bookmark.host, threadId: bookmark.threadId, streamId: bookmark.streamId};
    assert.equal((await post('/api/mobile/events/read', mark)).status, 200);
    assert.equal(await frame(), 'data: changed');
    const seen = await (await get('/api/mobile/events?after=1')).json();
    assert.equal(seen.unread.codex, 0);
    assert.equal(seen.cursor, 1);
    assert.notEqual(seen.revision, completed.revision);
    const policy = '/api/notifications/defaults';
    const original = await (await get(policy)).json();
    assert.equal((await post(policy, {...original, completion: !original.completion})).status, 200);
    assert.equal(await frame(), 'data: changed');
    const inbox = await (await get('/api/mobile/events')).json();
    assert.equal(inbox.streamId, baseline.streamId);
    assert.equal((await post(policy, original)).status, 200);
    assert.equal(await frame(), 'data: changed');
    const claudeId = 'claude:local:' + claudeThread;
    const claudeBase = '/api/desktop-sessions/claude/';
    const forChat = '?sessionId=' + encodeURIComponent(claudeId);
    const chatPolicy = claudeBase + 'notifications' + forChat;
    const before = await (await get(chatPolicy)).json();
    assert.equal(before.completion, 'inherit');
    const log = path.join(home, 'claude', 'projects', 'test', claudeThread + '.jsonl');
    const end = {type: 'assistant', uuid: randomUUID(), sessionId: claudeThread, cwd: home,
      message: {role: 'assistant', content: 'Private completion body', stop_reason: 'end_turn'}};
    fs.appendFileSync(log, JSON.stringify(end) + '\n' + JSON.stringify(end) + '\n');
    assert.equal(await frame(), 'data: changed');
    const claudeInbox = await (await get('/api/mobile/events?after=1')).json();
    assert.deepEqual(claudeInbox.events.map(row => [row.provider, row.host, row.threadId, row.kind]),
      [['claude', 'desktop:claude', claudeId, 'completion']]);
    assert.equal(claudeInbox.unread.claude, 1);
    assert.equal(claudeInbox.cursor, 2);
    assert.ok(!JSON.stringify(claudeInbox).includes('Private completion body'));
    const claudeSync = await (await get(claudeBase + 'sync' + forChat + '&mode=recent')).json();
    const claudeMark = claudeSync.notificationRead;
    assert.deepEqual(claudeMark, {streamId: baseline.streamId, cursor: 2, host: 'desktop:claude', threadId: claudeId});
    assert.deepEqual((await (await get(claudeBase + 'detail' + forChat)).json()).notificationRead, claudeMark);
    const ack = {provider: 'claude', through: 2, host: claudeMark.host, threadId: claudeId, streamId: baseline.streamId};
    assert.equal((await post('/api/mobile/events/read', ack)).status, 200);
    assert.equal(await frame(), 'data: changed');
    assert.equal((await (await get('/api/mobile/events?after=2')).json()).unread.claude, 0);
    assert.equal((await post(chatPolicy, {requests: 'inherit', completion: 'off'})).status, 200);
    assert.equal(await frame(), 'data: changed');
    fs.appendFileSync(log, JSON.stringify({...end, uuid: randomUUID()}) + '\n');
    assert.equal(await frame(), ': heartbeat');
    assert.equal((await (await get('/api/mobile/events?after=2')).json()).cursor, 2);
    assert.equal((await post(chatPolicy, {requests: 'inherit', completion: 'inherit'})).status, 200);
    assert.equal(await frame(), 'data: changed');
    assert.equal((await post('/api/logout', {})).status, 200);
    assert.equal((await stream.read()).done, true);
    assert.equal((await get('/api/updates')).status, 401);
    assert.equal((await get(route)).status, 401);
    assert.equal((await get(chatPolicy)).status, 401);
    console.log('Native login, activity, SSE heartbeat, Codex and Claude completion, deduplication, scoped read, mute and logout passed');
  } finally {
    await stream.cancel();
  }
}

async function exerciseTransferSettings(page, origin, width) {
  await page.locator('[data-open-appearance]:visible').first().click();
  const field = page.locator('#appearance-dialog fieldset:has(legend[data-i18n="文件传输"])');
  const input = field.locator('input');
  const limit = width === 1280 ? 1 : 20;
  await page.waitForFunction(expected => {
    const section = document.querySelector('#appearance-dialog legend[data-i18n="文件传输"]')?.closest('fieldset');
    return section?.querySelector('input').value === String(expected);
  }, limit === 1 ? 20 : 1);
  await input.fill(String(limit));
  const saved = page.waitForResponse(response => response.request().method() === 'POST' && new URL(response.url()).pathname === '/api/file-transfer');
  await field.getByRole('button').click();
  assert.equal((await saved).status(), 200);
  const download = id => new URL(`/api/sessions/${id}/workspace/download?host=local&scope=project&path=example.bin`, origin);
  // An App session sharing the same cwd does not acquire CLI workspace access.
  const denied = await page.request.get(download(thread).href + '&info=1');
  assert.equal(denied.status(), 501);
  const url = download(projectThread);
  const info = await page.request.get(url.href + '&info=1');
  assert.equal(info.status(), 200);
  assert.equal((await info.json()).clickDownloadMiB, limit);
  const options = {headers: {Range: 'bytes=0-9'}};
  const ordinary = await page.request.get(url.href, options);
  assert.equal(ordinary.status(), limit === 1 ? 400 : 206);
  const explicit = await page.request.get(url.href + '&explicit=1', options);
  assert.equal(explicit.status(), 206);
  assert.equal(await explicit.text(), 'AAAAAAAAAA');
  await page.locator('#appearance-dialog button.primary[data-close="appearance-dialog"]').click();
}

async function exerciseClaudeHistory(page, home, label) {
  if (await page.locator('#back').isVisible()) await page.locator('#back').click();
  await page.locator('.client-picker:visible').first().click();
  const option = page.locator('.client-picker-options [data-client-id="claude"]');
  // Reproduce the status refresh that used to discard the pressed button before mouseup.
  await option.evaluate(button => button.addEventListener('mousedown', () => clientNavigation.paint(), {once: true}));
  const [list] = await Promise.all([
    page.waitForResponse(response => new URL(response.url()).pathname === '/api/desktop-sessions/claude/list'),
    option.click(),
  ]);
  assert.equal(list.status(), 200);
  assert.ok((await list.json()).notificationRead.streamId);
  const syncRead = response => {
    const url = new URL(response.url());
    return url.pathname === '/api/desktop-sessions/claude/sync' && url.searchParams.get('mode') === 'recent' && !url.searchParams.has('turnLimit');
  };
  const chat = page.locator('.ds-session-row:visible').filter({hasText: 'Claude fixture'}).first();
  await chat.waitFor();
  await chat.press('Shift+F10');
  const box = page.locator('dialog.session-menu[open]');
  const button = name => box.getByRole('button',{name,exact:true});
  const route = action => response => response.request().method()==='POST' &&
    new URL(response.url()).pathname==='/api/desktop-sessions/claude/'+action;
  for (const [caption,pinned] of [['置顶会话',true],['取消置顶',false]]) {
    const [change] = await Promise.all([page.waitForResponse(route('pin')),button(caption).click()]);
    assert.equal(change.status(),200);
    assert.equal((await change.json()).bridgePinned,pinned);
  }
  await button('分区').click();
  await box.getByText('仅在 Bridge 中生效',{exact:true}).waitFor();
  await box.getByRole('textbox',{name:'新分区名称'}).fill('Review '+label);
  const [saved] = await Promise.all([page.waitForResponse(route('organization')),button('添加').click()]);
  assert.equal(saved.status(),200);
  assert.equal((await saved.json()).status,'confirmed');
  await box.waitFor({state:'hidden'});
  const [initial, policy] = await Promise.all([
    page.waitForResponse(syncRead),
    page.waitForResponse(response => new URL(response.url()).pathname === '/api/desktop-sessions/claude/notifications'),
    chat.click(),
  ]);
  assert.equal(policy.status(), 200);
  assert.equal((await policy.json()).completion, 'inherit');
  assert.equal(initial.status(), 200);
  const data = await initial.json();
  assert.equal(data.session.id, 'claude:local:' + claudeThread);
  assert.equal(data.session.sectionName,'Review '+label);
  assert.equal(data.session.bridgePinned,false);
  console.log(label,'original Claude menu pin, unpin and shared section read-back passed');
  assert.equal(data.readOnly, true);
  assert.equal(data.capabilities.send, false);
  assert.equal(data.turns[0].completedAt - data.turns[0].startedAt, 125000);
  const messages = page.locator('.ds-messages:visible');
  await messages.getByText('Claude saved reply', {exact: true}).first().waitFor();
  await messages.locator('.chat-turn-completion').filter({hasText: /2\D+0?5/}).first().waitFor();
  const text = 'Claude updated ' + label;
  const record = {type: 'assistant', uuid: randomUUID(), cwd: home, message: {role: 'assistant', content: text}};
  fs.appendFileSync(path.join(home, 'claude', 'projects', 'test', claudeThread + '.jsonl'), JSON.stringify(record) + '\n');
  await messages.getByText(text, {exact: true}).first().waitFor();
}

// Keep the original start time with each PID. A missing, reaped or recycled
// process cannot prove that a terminal survived detaching the console.
function liveProcess(pid) {
  try {
    const stat = fs.readFileSync('/proc/' + pid + '/stat', 'utf8');
    const fields = stat.slice(stat.lastIndexOf(') ') + 2).split(' ');
    return ['Z', 'X'].includes(fields[0]) ? null : fields[19];
  } catch (error) {
    if (error.code === 'ENOENT' || error.code === 'ESRCH') return null;
    throw error;
  }
}

async function terminalJob(api, home, mode) {
  const id = randomUUID();
  const route = 'sessions/' + projectThread + '/terminal?mode=' + mode;
  const action = (action, fields) => api(route, {action, id, ...fields});
  const marker = path.join(home, 'project', id);
  // The background job ignores HUP and must still be collected on PTY close.
  const command = "(trap '' HUP; exec sleep 120) & printf '%s %s' $$ $! > " + id + '; wait';
  if (mode === 'pty') {
    assert.equal((await action('open', {cols:90, rows:24})).running, true);
    await action('input', {inputId:randomUUID(), data:command + '\r'});
  } else {
    assert.equal((await action('start', {command})).running, true);
  }
  for (let attempt = 0; attempt < 120; attempt++) {
    if (fs.existsSync(marker) && fs.statSync(marker).size) break;
    await delay(50);
  }
  const ids = fs.readFileSync(marker, 'utf8').trim();
  assert.match(ids, /^\d+ \d+$/);
  const processes = ids.split(' ').map(pid => ({pid, start:liveProcess(pid)}));
  assert.ok(processes.every(item => item.start), mode + ' did not start both processes');
  const alive = item => liveProcess(item.pid) === item.start;
  return {
    action,
    checkRunning() {
      assert.ok(processes.every(alive), mode + ' stopped prematurely');
    },
    async checkStopped() {
      for (let i = 0; i < 80 && processes.some(alive); i++) await delay(50);
      assert.ok(!processes.some(alive), mode + ' retained a live process');
    },
  };
}

async function exerciseTerminalCleanup(origin, home) {
  const api = await localManagement(origin);
  const interactive = await terminalJob(api, home, 'pty');
  const command = await terminalJob(api, home, 'command');
  assert.equal((await interactive.action('close')).closed, true);
  await interactive.checkStopped();
  command.checkRunning();
  assert.equal((await command.action('stop')).running, false);
  await command.checkStopped();
  const other = await localManagement(origin);
  const pair = client => Promise.all(['pty', 'command'].map(mode => terminalJob(client, home, mode)));
  const expired = await pair(api);
  const retained = await pair(other);
  await api('logout', {});
  await Promise.all(expired.map(job => job.checkStopped()));
  retained.forEach(job => job.checkRunning());
  console.log('Terminal close, command stop and login-scoped shell and background process cleanup passed');
  return retained;
}

async function exerciseTerminal(page, width) {
  if (await page.locator('#back').isVisible()) await page.locator('#back').click();
  await page.getByText('Project chat', {exact: true}).first().click();
  await page.waitForFunction(id => window.BridgeWorkbench?.current?.id === id, projectThread);
  const result = await page.evaluate(async duplex => {
    const workbench = window.BridgeWorkbench;
    await workbench.terminal();
    const panel = workbench.current.files.find(tab => tab.id === 'terminal').terminal;
    const wait = async (condition, step) => {
      for (let count = 0; count < 300; count++) {
        if (condition()) return;
        await new Promise(resolve => setTimeout(resolve, 50));
      }
      throw Error('Terminal ' + step + ' failed: ' + panel.status?.textContent);
    };
    const includes = text => {
      const buffer = panel.term.buffer.active;
      for (let row = 0; row < buffer.length; row++) {
        if (buffer.getLine(row)?.translateToString(true).includes(text)) return true;
      }
      return false;
    };
    await wait(() => panel.running && (!duplex || panel.duplexReady), 'open');
    const id = panel.id;
    const send = async (data, expected) => {
      panel.enqueue(data + '\r');
      await wait(() => !panel.operations.length && includes(expected), expected);
    };
    await send("export CMB_PTY_STATE=kept; printf 'P_%s\\n' ready", 'P_ready');
    if (duplex) {
      const previous = panel.duplex;
      previous.close();
      await wait(() => panel.duplex !== previous && panel.duplexReady, 'reconnect');
      const rejected = await new Promise(resolve => {
        const socket = new WebSocket(panel.duplex.url, ['terminal.v1', 'wrong-csrf']);
        socket.onopen = () => { socket.close(); resolve(false); };
        socket.onclose = () => resolve(true);
      });
      if (!rejected) throw Error('Terminal accepted an invalid CSRF protocol');
    }
    await send("printf 'S_%s\\n' \"$CMB_PTY_STATE\"", 'S_kept');
    const url = panel.url('&id=' + id + '&after=0&waitMs=0');
    const same = panel.id === id && panel.running && Boolean(panel.duplexReady) === duplex;
    workbench.close('terminal');
    for (let attempt = 0; attempt < 50; attempt++) {
      const status = await workbench.request(url);
      if (!status.running) return same && status.mode === 'pty';
      await new Promise(resolve => setTimeout(resolve, 100));
    }
    return false;
  }, width === 1280);
  assert.equal(result, true, 'Terminal did not retain and close the original PTY');
}

async function exercise(browserType, origin, home) {
  const browser = await launchBrowser(browserType);
  try {
    for (const width of [1280, 390]) {
      const page = await browser.newPage({viewport: {width, height: 840}});
      const errors = [];
      let socketEvents = 0, streams = 0, reads = 0, processes = 0, cacheHits = 0;
      if (width === 390) await page.addInitScript(() => { window.WebSocket = undefined; });
      page.on('websocket', socket => {
        if (new URL(socket.url()).pathname === '/api/updates') {
          let sessionIndex = -1;
          socket.on('framesent', frame => {
            sessionIndex = JSON.parse(frame.payload).specs.findIndex(spec => spec.kind === 'session' && spec.id === thread);
          });
          socket.on('framereceived', frame => {
            if (JSON.parse(frame.payload).changed?.includes(sessionIndex)) socketEvents++;
          });
        }
      });
      page.on('pageerror', error => errors.push(error.message));
      page.on('response', response => {
        const url = new URL(response.url());
        if (url.pathname === '/api/updates' && response.headers()['content-type']?.startsWith('text/event-stream')) streams++;
        if (url.pathname === `/api/sessions/${thread}/sync` && response.ok()) {
          const mode = url.searchParams.get('mode');
          if (mode === 'recent' && !url.searchParams.has('turnLimit')) {
            reads++;
            response.json().then(page => { if (page.unchanged?.length) cacheHits++; }).catch(() => {});
          }
          if (mode === 'process') processes++;
        }
        if (url.pathname === `/api/sessions/${thread}/changes`) errors.push('Unexpected fallback to legacy changes');
        if (!url.pathname.startsWith('/api/') && response.status() >= 400) errors.push(`${response.status()} ${url.pathname}`);
      });
      page.setDefaultTimeout(15000);
      const accountUrl = origin + '/api/account?cached=1';
      assert.equal((await page.request.get(accountUrl)).status(), 401);
      await page.goto(origin);
      await page.locator('#username').fill('admin');
      await page.locator('#password').fill(password);
      const [activity] = await Promise.all([
        page.waitForResponse(response => new URL(response.url()).pathname === '/api/activity'),
        page.locator('#login-button').click(),
      ]);
      assert.equal(activity.status(), 200);
      assert.ok((await activity.json()).sessions.some(row => row.id === thread && row.connected === false));
      // This fixture has saved history but no running Codex owner.
      const quota = await page.request.get(accountUrl);
      assert.equal(quota.status(), 503);
      assert.deepEqual(Object.keys(await quota.json()), ['error']);
      assert.match(quota.headers()['cache-control'], /no-store/);
      assert.equal((await page.request.get(accountUrl + '&entry=codex:other')).status(), 501);
      console.log(browserType.name(), width, 'quota login, missing owner and foreign entry checks passed');
      await page.getByText('Smoke chat', {exact: true}).first().click();
      await page.locator('#messages').getByText('Fixture response', {exact: true}).first().waitFor();
      assert.equal(await page.locator('#send').isDisabled(), true);
      if (width === 390) {
        assert.equal(processes, 0, 'compact history fetched closed tool output');
        await page.locator('#messages .chat-turn-completion').first().click();
      }
      await page.locator('#messages').getByText('Checking fixture', {exact: true}).first().waitFor();
      assert.ok(processes, 'expanded process was not read');
      // Opening the process detail can itself trigger a read. Wait for
      // subscription delivery before mutating the fixture, even on fast disks.
      const subscribed = () => reads >= 2 && (width === 390 ? streams > 0 : socketEvents > 0);
      for (let count = 0; count < 80 && !subscribed(); count++) await delay(100);
      assert.ok(subscribed(), `initial session subscription did not refresh (reads=${reads}, ws=${socketEvents}, sse=${streams})`);
      const previous = {reads, socketEvents};
      const text = `New reply ${browserType.name()} ${width}`;
      const message = {type: 'response_item', payload: {type: 'message', role: 'assistant', content: [{type: 'output_text', text}]}};
      fs.appendFileSync(path.join(home, 'sessions', 'fixture.jsonl'), '\n' + JSON.stringify(message));
      await page.locator('#messages').getByText(text, {exact: true}).first().waitFor();
      assert.ok(reads > previous.reads, 'missing change read');
      assert.ok(cacheHits > 0, 'no authorized cached rows reused');
      if (width === 390) assert.ok(streams > 0 && !socketEvents, 'expected SSE delivery');
      else {
        for (let count = 0; count < 80 && socketEvents === previous.socketEvents; count++) await delay(100);
        assert.ok(socketEvents > previous.socketEvents && !streams, `expected session WebSocket delivery (ws=${previous.socketEvents}->${socketEvents}, sse=${streams})`);
      }
      await page.locator('.wb-workspace-entry:visible').click();
      const tools = page.locator('dialog.wb-new-tab[open]');
      assert.equal(await tools.locator('[data-workspace-tool="sideChat"]').isDisabled(), true);
      await tools.locator('[data-workspace-tool="agents"]').click();
      await page.locator('.wb-agent-card:visible').filter({hasText: 'Scout'}).click();
      const detail = page.locator('.wb-agent-detail:visible');
      await detail.getByText('Local agent reply', {exact: true}).waitFor();
      await detail.getByText('最近记录：已完成', {exact: true}).waitFor();
      await page.evaluate(() => window.BridgeWorkbench.close('agents'));
      assert.equal(await page.locator('#send').isDisabled(), true);
      console.log(browserType.name(), width, 'saved Codex agent tree and history, side chat disabled');
      await page.locator('.edited-files-label').click();
      await page.locator('button.edited-files-path').filter({hasText:'recorded-smoke.txt'}).click();
      const recorded=page.locator('.chat-diff-file[open]');
      await recorded.getByText(/saved file 😀界/).first().waitFor();
      assert.ok(!(await recorded.textContent()).includes('recorded-file-tail'));
      await recorded.getByRole('button',{name:'加载后续补丁',exact:true}).click();
      await recorded.getByText(/recorded-file-tail/).first().waitFor();
      await page.evaluate(()=>window.BridgeWorkbench.select('chat'));
      console.log(browserType.name(), width, 'recorded file review and Unicode patch continuation passed');
      await exerciseTransferSettings(page, origin, width);
      await exerciseTerminal(page, width);
      console.log(browserType.name(), width, 'workbench PTY open, persistent shell,', width === 390 ? 'SSE output' : 'WebSocket reconnect and CSRF rejection', 'and close passed');
      await exerciseClaudeHistory(page, home, browserType.name() + ' ' + width);
      assert.deepEqual(errors, []);
      console.log(`${browserType.name()} ${width}: login, Codex and Claude history sync, process, cache reuse, ${width === 390 ? 'SSE' : 'WebSocket'} update and file transfer policy passed`);
      await page.close();
    }
  } finally {
    await browser.close();
  }
}

async function exerciseOfficialWeb(control, origin) {
  const api = await localManagement(origin);
  const state = () => api('harness');
  const read = (url, headers={}) => fetch(new URL(url, origin), {headers,redirect:'manual'});
  const guest = await read('/harness/');
  assert.equal(guest.status, 303);
  assert.equal(guest.headers.get('location'), '/?open=harness');
  assert.equal((await read('/harness/index.html')).status, 401);
  assert.equal((await read('/api/harness')).status, 401);
  assert.equal((await state()).running, false);
  control.key('w');
  await waitForConsole(control, '在当前目录启动');
  control.key('n');
  await waitForConsole(control);
  assert.equal((await state()).state, 'stopped');
  control.key('w');
  await waitForConsole(control, '在当前目录启动');
  control.key('y');
  for (let attempt=0;attempt<250;attempt++) {
    const current=await state();
    assert.notEqual(current.state,'failed','official DSH launch failed');
    if (current.running) break;
    await delay(500);
  }
  assert.deepEqual(await state(), {state:'running',running:true,url:'/harness/',console:'linux'});
  await waitForConsole(control,'登录工作台');
  control.key('\x1b');
  await waitForConsole(control);
  for (const engine of [chromium, webkit]) {
    const browser = await launchBrowser(engine);
    try {
      const page = await browser.newPage({viewport:{width:390,height:840}});
      page.setDefaultTimeout(20000);
      const workbench = await page.goto(origin);
      assert.ok(!workbench.headers()['content-security-policy'].includes("'unsafe-eval'"));
      await page.locator('#username').fill('admin');
      await page.locator('#password').fill(password);
      await page.locator('#login-button').click();
      await page.locator('#harness-open').waitFor();
      const auth = await (await page.request.get(origin + '/api/auth')).json();
      assert.equal(auth.harnessWeb,true);
      const request = page.request;
      assert.equal((await request.post(origin+'/api/harness/start',{headers:{Origin:origin,'X-CSRF-Token':auth.csrf}})).status(),405);
      assert.equal((await request.post(origin+'/api/logout',{headers:{Origin:origin}})).status(),403);
      assert.equal((await request.post(origin+'/harness/api/action',{headers:{Origin:'https://elsewhere.invalid'}})).status(),403);
      assert.equal((await request.get(origin+'/harness//outside')).status(),400);
      assert.equal((await request.get(origin+'/harness/?token=untrusted')).status(),400);
      const failed=[];
      page.on('pageerror', error => failed.push(error.name));
      page.on('response', response => {
        const pathname=new URL(response.url()).pathname;
        if(pathname.startsWith('/harness/') && response.status()>=400) failed.push([pathname,response.status()]);
      });
      const mux=page.waitForEvent('websocket', socket => new URL(socket.url()).pathname==='/harness/api/remote.mux');
      const received=mux.then(socket=>socket.waitForEvent('framereceived'));
      const [index,socket,inventory,workspace] = await Promise.all([
        page.waitForResponse(response=>response.url()===origin+'/harness/'),mux,
        page.waitForResponse(response=>response.url()===origin+'/harness/api/session/list'),
        page.waitForResponse(response=>response.url()===origin+'/harness/api/workspace/initializeDefault'),
        page.locator('#harness-open').click(),received,
      ]);
      assert.equal(index.status(),200);
      for (const reply of [inventory,workspace]) {
        assert.equal(reply.status(),200);
        assert.equal(await reply.finished(),null);
      }
      assert.equal(index.headers()['content-security-policy'].includes('script-src '+origin+'/harness/ '),true);
      assert.equal(index.headers()['cache-control'],'no-store');
      assert.equal(index.headers()['set-cookie'],undefined);
      await page.waitForFunction(()=>document.body.innerText.trim().length>10);
      assert.equal((await page.context().cookies()).some(cookie=>cookie.name.startsWith('dsh-auth-')),false);
      assert.deepEqual(failed,[]);
      const closed=socket.waitForEvent('close',{timeout:7000});
      assert.equal((await request.post(origin+'/api/logout',{headers:{Origin:origin,'X-CSRF-Token':auth.csrf},data:{}})).status(),200);
      await closed;
      assert.equal((await request.get(origin+'/harness/index.html')).status(),401);
      assert.equal((await state()).running,true);
      console.log(engine.name()+' official Harness Web on 390px, authenticated assets, real mux traffic and logout passed');
      if (engine === webkit) {
        // Exercise the original unauthenticated deep link and revoke an active
        // tunnel from the console while the browser is still logged in.
        await page.goto(origin+'/harness/');
        await page.locator('#username').fill('admin');
        await page.locator('#password').fill(password);
        const reconnect = page.waitForEvent('websocket', ws => new URL(ws.url()).pathname === '/harness/api/remote.mux');
        const ready = reconnect.then(ws => ws.waitForEvent('framereceived'));
        await page.locator('#login-button').click();
        await ready;
        const stopped = (await reconnect).waitForEvent('close');
        control.key('w');
        await waitForConsole(control,'停止本次');
        control.key('y');
        await waitForConsole(control,'已停止');
        await stopped;
        assert.equal((await state()).state,'stopped');
        assert.equal((await request.get(origin+'/harness/index.html')).status(),503);
        control.key('\x1b');
        await waitForConsole(control);
        console.log('Harness deep link, re-login and console stop with a live connection passed');
      }
    } finally {await browser.close();}
  }
  await api('logout',{});
}

async function main() {
  assert.equal(process.platform, 'linux', 'Ratatui gateway smoke requires Linux and a pseudo-terminal');
  assert.ok(!sshOnly || (packaged && !pairingAddress), '--ssh requires --packaged and its own private fixture');
  assert.ok(!claudeNative || (!sshOnly && !pairingAddress), 'Use --claude-native with its own private fixture');
  assert.ok(!claudeSuggestions || !(claudeNative || sshOnly || pairingAddress || harnessWeb),
    'Use --claude-suggestions with its own private fixture');
  fs.mkdirSync(temporary, {recursive: true});
  const folder = fs.mkdtempSync(path.join(temporary, 'rust-web-'));
  const dataDir = path.join(folder, 'bridge-cli-preview');
  const home = path.join(folder, 'fixture');
  fixture(home, dataDir);
  let control, claude;
  try {
    if (claudeNative) claude = await require('../tests/fixtures/claude-workbench.cjs').start(folder, home);
    if (claudeSuggestions) claude = require('../tests/fixtures/claude-workbench.cjs').suggestions(folder, home);
    control = consoleProcess(binary, folder, claude?.env);
    const profile = dataDir;
    await waitForConsole(control);
    const state = await waitForService(profile, true);
    const gatewayPid = state.pid;
    await assertHealth(state);
    if (harnessWeb) {
      await exerciseOfficialWeb(control,state.urls[0]);
      await exerciseNativeHarness(state.urls[0],folder);
      assert.equal(await stopFromConsole(binary,folder,control),0);
      control=null;
      return;
    }
    if (claude) {
      await claude.exercise(state.urls[0], password, localManagement, [chromium, webkit]);
      assert.equal(await stopFromConsole(binary, folder, control), 0);
      control = null;
      return;
    }
    if (pairingAddress) {
      const previous = await exercisePairing(control, state, profile);
      assert.equal(await stopFromConsole(binary, folder, control), 0);
      const cookie = addPreProofDevice(profile, previous.cookieName);
      control = consoleProcess(binary, folder);
      await waitForConsole(control);
      const next = await waitForService(profile, true);
      assert.deepEqual(next.urls, state.urls);
      await exercisePairingRestart(control, previous, cookie);
      assert.equal(await stopFromConsole(binary, folder, control), 0);
      control = null;
      return;
    }
    if (!sshOnly) {
      await exerciseNativeSubscription(state.urls[0], home);
      await exerciseConsoleDevices(state.urls[0], control, profile);
    }
    if (packaged) await exercisePackagedSsh(control, home, state.urls[0]);
    if (packaged) await exerciseAntigravity(control, state.urls[0], folder);
    if (packaged) await exerciseHarness(state.urls[0], folder);
    if (!sshOnly) {
      for (const engine of [chromium, webkit]) await exercise(engine, state.urls[0], home);
    }
    const terminals = sshOnly ? [] : await exerciseTerminalCleanup(state.urls[0], home);
    control.child.stdin.write('\u0003');
    const [detachedCode] = await Promise.race([control.closed, delay(7000, null, {ref: false}).then(() => {throw new Error('Ctrl+C did not close the TUI');})]);
    assert.equal(detachedCode, 0);
    const detached = await waitForService(profile, true);
    assert.equal(detached.pid, gatewayPid, 'Ctrl+C must leave the gateway running');
    assert.equal(detached.instanceId, state.instanceId);
    await assertHealth(detached);
    control = consoleProcess(binary, folder);
    await waitForConsole(control);
    const reattached = await waitForService(profile, true);
    assert.equal(reattached.pid, gatewayPid, 'opening another TUI must reattach to the same gateway');
    assert.equal(reattached.instanceId, state.instanceId);
    await assertHealth(reattached);
    terminals.forEach(job => job.checkRunning());
    assert.equal(await stopFromConsole(binary, folder, control), 0);
    control = null;
    assert.equal(await waitForService(profile, false), null);
    await Promise.all(terminals.map(job => job.checkStopped()));
    if (terminals.length) console.log('PTY and command jobs survived console detach and exited at confirmed gateway shutdown');
    console.log('Ratatui Ctrl+C detach, reattach and confirmed gateway stop passed');
  } finally {
    claude?.close();
    // Opening a TUI after a successful stop would launch a new service.
    const running = control && control.child.exitCode === null && control.child.signalCode === null;
    if (status(dataDir)) {
      // A failed check can leave the active TUI on any device subpage.
      if (running) {
        control.child.stdin.write('\u0003');
        await control.closed;
      }
      await stopFromConsole(binary, folder, null);
    } else if (running) {
      control.child.kill('SIGTERM');
      await control.closed;
    }
    assert.equal(path.dirname(fs.realpathSync(folder)), fs.realpathSync(temporary));
    fs.rmSync(folder, {recursive: true});
  }
}

(nativeFixture ? serveNativeFixture() : main()).catch(error => { console.error(error); process.exitCode = 1; });
