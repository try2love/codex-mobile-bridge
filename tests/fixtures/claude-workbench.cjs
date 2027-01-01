'use strict';

// A real Claude CLI creates the initial transcript, then the interactive
// bridge-cli service must resume it. Only the upstream Messages API is local.
const assert = require('node:assert/strict');
const {randomUUID} = require('node:crypto');
const {execFile} = require('node:child_process');
const {once} = require('node:events');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const {promisify} = require('node:util');
const {setTimeout: delay} = require('node:timers/promises');
const model = 'claude-sonnet-4-5-20250929';
const base = 'desktop-sessions/claude/';
const picture = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=', 'base64');

function installSkills(home) {
  for (const [name, visible] of [['bridge-sample', true], ['private-sample', false]]) {
    const dir = path.join(home, 'claude', 'skills', name);
    fs.mkdirSync(dir, {recursive:true});
    const lines = ['---', 'name: ' + name, 'description: Local fixture',
      'user-invocable: ' + visible, '---', 'BRIDGE_SKILL_EXPANDED $ARGUMENTS'];
    fs.writeFileSync(path.join(dir, 'SKILL.md'), lines.join('\n'));
  }
}

async function messages(request, response, state) {
  assert.equal(request.url.split('?')[0], '/v1/messages');
  assert.equal(request.headers['x-api-key'], 'fixture-only');
  let raw = '';
  for await (const chunk of request) raw += chunk;
  const body = JSON.parse(raw);
  const planning = !state.submitMarker && !state.compacting && state.calls >= 1 && state.calls < 4;
  const expectedModel = planning ? state.planningModel : model;
  assert.equal(body.model, expectedModel);
  if (planning) assert.equal(body.output_config?.effort, 'high');
  assert.equal(body.stream, true);
  const compacting = state.compacting;
  if (compacting) {
    const prompt = JSON.stringify(body.messages.at(-1).content);
    assert.ok(prompt.includes('summary') && !prompt.includes('/compact'), 'expected the native summarizer');
    assert.equal(++state.summaries, 1, 'duplicate summary request');
  }
  const call = compacting ? 'summary' : ++state.calls;
  if (call === 2) {
    const prompt = JSON.stringify(body.messages.findLast(message => message.role === 'user'));
    assert.match(prompt, /BRIDGE_SKILL_EXPANDED/);
    assert.ok(prompt.includes(state.submitMarker ? 'CLAUDE_HTTP_SEND' : 'Ask a question'));
  }
  if (call === 4 || (state.submitMarker && call === 2)) {
    // Hold the final request until the user stops that particular turn.
    if (state.submitMarker) {
      fs.writeFileSync(state.submitMarker, '');
    }
    response.once('close', () => { state.interrupted = true; });
    return;
  }
  assert.ok(compacting || call <= 7, 'unexpected duplicate Messages request');
  if (call === 5 || call === 6) {
    const text = JSON.stringify(body.messages.at(-1).content);
    assert.ok(text.includes(call === 5 ? 'Start a new chat' : 'Continue the new chat'));
  }
  if (call === 6) {
    const prompt = body.messages.at(-1).content.find(part => part.text?.includes('Continue the new chat')).text;
    assert.ok(prompt.includes('@"' + state.reference + '"'));
    const [file] = JSON.parse(prompt.split('\n').find(line => line.startsWith('[{"name":')));
    assert.equal(file.name, 'selected.txt');
    assert.equal(fs.readFileSync(file.path, 'utf8'), 'selected bytes');
    state.delivery = path.dirname(file.path);
    assert.match(path.basename(state.delivery), /^claude-input-/);
    assert.deepEqual(fs.readdirSync(state.delivery), [path.basename(file.path)]);
  }
  if (call === 7) {
    const blocks = body.messages.at(-1).content;
    const images = blocks.filter(part => part.type === 'image');
    assert.equal(images.length, 1);
    assert.equal(images[0].source.media_type, 'image/png');
    assert.deepEqual(Buffer.from(images[0].source.data, 'base64'), picture);
  }
  const question = call === 2;
  if (call === 3) {
    const results = body.messages.findLast(message => message.role === 'user').content;
    assert.ok(results.some(part => part.type === 'tool_result' && part.tool_use_id === 'toolu_pick'
      && !part.is_error && JSON.stringify(part.content).includes('Blue')));
  }
  const input = {questions:[{question:'Pick one',header:'Fixture',multiSelect:false,
    options:[{label:'Blue',description:'First'},{label:'Red',description:'Second'}]}]};
  const usage = {input_tokens:12,output_tokens:3};
  const frames = [
    {type:'message_start',message:{id:'msg_test_' + call,type:'message',role:'assistant',content:[],model:expectedModel,stop_reason:null,stop_sequence:null,usage}},
    {type:'content_block_start',index:0,content_block:question
      ? {type:'tool_use',id:'toolu_pick',name:'AskUserQuestion',input:{}} : {type:'text',text:''}},
    {type:'content_block_delta',index:0,delta:question
      ? {type:'input_json_delta',partial_json:JSON.stringify(input)}
      : {type:'text_delta',text:compacting ? '<summary>Local history</summary>' : 'Local reply ' + call}},
    {type:'content_block_stop',index:0},
    {type:'message_delta',delta:{stop_reason:question ? 'tool_use' : 'end_turn',stop_sequence:null},usage},
    {type:'message_stop'},
  ];
  response.writeHead(200, {'Content-Type':'text/event-stream',Connection:'close'});
  for (const frame of frames) response.write('event: ' + frame.type + '\ndata: ' + JSON.stringify(frame) + '\n\n');
  response.end();
}

async function operation(page, action, click) {
  const [response] = await Promise.all([
    page.waitForResponse(row => new URL(row.url()).pathname === '/api/' + base + action),
    click(),
  ]);
  assert.equal(response.status(), 200, action);
  const submitted = response.request().postDataJSON();
  assert.match(submitted.expectedState, /^[0-9a-f]{64}$/);
  const result = await response.json();
  assert.equal(result.status, action === 'rename' ? 'confirmed' : 'accepted', action);
  assert.equal(result.id, submitted.id);
  assert.equal(result.replayed, false);
  const origin = new URL(response.url()).origin;
  const csrf = await response.request().headerValue('x-csrf-token');
  const post = data => page.request.post(response.url(), {headers:{Origin:origin,'X-CSRF-Token':csrf}, data});
  const replay = await post(submitted);
  assert.deepEqual(await replay.json(), {...result,replayed:true});
  if (action === 'send') {
    assert.equal((await post({...submitted,text:'must not send'})).status(), 409);
  }
  if (['resume','send','respond','settings','rename','compact'].includes(action)) {
    const stale = await post({...submitted,id:randomUUID()});
    assert.equal((await stale.json()).status, 'blocked', 'an old page cannot act on the next state');
  }
  return submitted;
}

async function openClaude(page, origin, password) {
  page.setDefaultTimeout(30000);
  await page.goto(origin);
  await page.locator('#username').fill('admin');
  await page.locator('#password').fill(password);
  await page.locator('#login-button').click();
  await page.locator('.client-picker:visible').first().click();
  await page.locator('.client-picker-options [data-client-id="claude"]').click();
}

async function exercisePage(page, origin, password, other, state, session, title) {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await openClaude(page, origin, password);
  const chat = page.locator('.ds-session-row:visible').filter({hasText:title}).first();
  await chat.click();
  const resume = page.getByRole('button',{name:'继续会话',exact:true});
  await resume.waitFor();
  assert.equal(state.calls, 1, 'history lookup must stay passive');
  const history = base + 'detail?sessionId=' + encodeURIComponent(session);
  const policy = base + 'notifications?sessionId=' + encodeURIComponent(session);
  await other(policy, {requests:'off', completion:'off'});
  const before = await other(history);
  assert.equal(before.session.contextUsage.measurement, 'lastPrompt');
  assert.equal(before.session.contextUsage.usedTokens, 12);
  assert.ok(!before.capabilities.compact);
  assert.ok(before.readOnly && before.capabilities.resume && before.session.controlRevision, 'the other login should initially see Continue');
  const started = await operation(page, 'resume', () => resume.click());
  assert.equal(started.sessionId,session);
  const detail = await other(history);
  assert.equal(detail.readOnly,true);
  assert.equal(detail.session.controlRevision,undefined);
  const ownerDetail = await page.request.get(new URL('/api/' + history, origin).href);
  assert.equal(ownerDetail.status(), 200);
  const owner = await ownerDetail.json();
  assert.equal(owner.capabilities.skills, true);
  assert.equal(owner.capabilities.multiSkills, false);
  assert.ok(!detail.capabilities.skills);
  let expectedState = owner.session.controlRevision;
  assert.ok(owner.capabilities.send && expectedState && expectedState !== started.expectedState);
  const denied = await other(base + 'send', {sessionId:session,id:randomUUID(),expectedState,mode:'send',text:'Ask a question'});
  assert.equal(denied.status, 'blocked');
  assert.equal(denied.replayed, false);
  const newTitle = '原生标题 ' + randomUUID().slice(0,8);
  assert.equal(owner.capabilities.rename, true);
  assert.equal((await other(base + 'rename', {sessionId:session,id:randomUUID(),expectedState,title:newTitle})).status,'blocked');
  await page.locator('.ds-title:visible').click();
  await page.getByRole('button',{name:'修改聊天名称',exact:true}).click();
  await page.locator('.sm-form input:visible').fill(newTitle);
  const renamed = await operation(page, 'rename', () => page.locator('.sm-form button[type=submit]:visible').click());
  assert.equal(renamed.expectedState, expectedState);
  assert.equal(renamed.title, newTitle);
  await page.locator('.sm-head button[aria-label="关闭"]:visible').click();
  await page.locator('.ds-title:visible').filter({hasText:newTitle}).waitFor();
  const saved = await (await page.request.get(new URL('/api/' + history, origin).href)).json();
  assert.equal(saved.session.title, newTitle);
  assert.notEqual(saved.session.controlRevision, expectedState);
  expectedState = saved.session.controlRevision;
  assert.equal(state.calls, 1, 'renaming the existing session must not send a prompt');
  assert.ok(saved.capabilities.compact && saved.capabilities.compactSupported);
  assert.equal((await other(base + 'compact', {sessionId:session,id:randomUUID(),expectedState})).status,'blocked');
  await page.locator('.ds-composer .context-usage:visible').click();
  const context = page.getByRole('dialog',{name:'上下文使用量'});
  await context.getByText('最近一次模型输入 · 12',{exact:true}).waitFor();
  state.compacting = true;
  const submitted = await operation(page, 'compact', () => context.getByRole('button',{name:'压缩上下文',exact:true}).click());
  assert.equal(submitted.expectedState, expectedState);
  let compacted;
  for (let count = 0; count < 100; count++) {
    const detail = await (await page.request.get(new URL('/api/' + history, origin).href)).json();
    if (detail.session?.lastCompaction?.operationId === submitted.id && detail.capabilities.compact && !detail.session.contextUsage) {
      compacted = detail.session;
      break;
    }
    await delay(100);
  }
  state.compacting = false;
  assert.equal(state.summaries, 1);
  assert.ok(compacted?.lastCompaction.preTokens > 0, 'missing native manual compact boundary');
  assert.notEqual(compacted.controlRevision, expectedState);
  expectedState = compacted.controlRevision;
  const directory = base + 'catalog?sessionId=' + encodeURIComponent(session) + '&section=models';
  const [catalogResponse] = await Promise.all([
    page.waitForResponse(row => new URL(row.url()).pathname === '/api/' + base + 'catalog'),
    page.locator('.ds-composer .ds-model:visible').click(),
  ]);
  assert.equal(catalogResponse.status(), 200);
  const catalog = await catalogResponse.json();
  assert.equal(catalog.currentModel, model);
  assert.match(catalog.cache.identity, /^[0-9a-f]{64}$/);
  const choice = catalog.models.find(row => row.id.includes('haiku') && row.efforts.includes('high'));
  assert.ok(choice, 'the native CLI should advertise a selectable Haiku model');
  // Claude Code promotes Haiku to Sonnet while planning. Both choices come
  // from this CLI's own directory, not a hard-coded list of model releases.
  state.planningModel = catalog.models.find(row => row.id.includes('sonnet') && row.id !== model)?.id;
  assert.ok(state.planningModel);
  const settings = {sessionId:session, id:randomUUID(), expectedState, model:choice.id,
    effort:'high', modelCatalogIdentity:catalog.cache.identity};
  assert.equal((await other(base + 'settings', settings)).status, 'blocked');
  const dialog = page.locator('dialog.ds-model-dialog:visible');
  await dialog.locator('label.model-choice').filter({has:page.locator('input[value="' + choice.id + '"]')}).click();
  await dialog.locator('label.effort-choice').filter({has:page.locator('input[value="high"]')}).click();
  const selected = await operation(page, 'settings', () => dialog.locator('button[type=submit]').click());
  assert.equal(selected.modelCatalogIdentity, catalog.cache.identity);
  const changed = await (await page.request.get(new URL('/api/' + history, origin).href)).json();
  assert.equal(changed.session.model, choice.id);
  assert.equal(changed.session.effort, 'high');
  assert.notEqual(changed.session.controlRevision, expectedState);
  expectedState = changed.session.controlRevision;
  const refreshed = await (await page.request.get(new URL('/api/' + directory + '&refresh=true', origin).href)).json();
  assert.notEqual(refreshed.cache.identity, catalog.cache.identity);
  assert.equal(refreshed.currentModel, choice.id);
  assert.equal(refreshed.currentEffort, 'high');
  const authForModel = await (await page.request.get(new URL('/api/auth', origin).href)).json();
  const stale = await page.request.post(new URL('/api/' + base + 'settings', origin).href, {
    headers:{Origin:new URL(origin).origin,'X-CSRF-Token':authForModel.csrf},
    data:{...settings,id:randomUUID(),expectedState},
  });
  assert.equal((await stale.json()).status, 'blocked', 'a prior model selection cannot use the next revision');
  assert.equal(state.calls, 1);
  const send = async text => {
    await page.locator('.ds-composer-body textarea:visible').fill(text);
    return operation(page, 'send', () => page.locator('.ds-composer button[type=submit]:visible').click());
  };
  await page.locator('.ds-composer:visible .attach-button').click();
  await page.locator('.attachment-menu[open]').getByRole('button',{name:'Skill',exact:true}).click();
  const picker = page.locator('dialog.ds-picker[open]');
  await picker.locator('.skill-option').filter({hasText:'bridge-sample'}).locator('input').check();
  assert.equal(await picker.locator('.skill-option').count(), 1);
  await picker.locator('.picker-head button').click();
  const sent = await send('Ask a question');
  assert.deepEqual(sent.plugins, ['bridge-sample']);
  assert.equal(sent.expectedState, expectedState, 'only the owning login can send at this revision');
  const question = page.locator('.ds-requests .approval-question:visible');
  await question.locator('select').selectOption({value:'Blue'});
  // The live question can arrive before the CLI flushes the assistant usage to its transcript.
  let usage;
  for (let count = 0; count < 50; count++) {
    const response = await page.request.get(new URL('/api/' + history, origin).href);
    assert.equal(response.status(), 200);
    const waiting = await response.json();
    assert.equal(waiting.capabilities.compact, false);
    usage = waiting.session.contextUsage;
    if (usage != null) break;
    await delay(100);
  }
  assert.ok(usage, 'missing native prompt usage after compaction');
  assert.equal(usage.measurement, 'lastPrompt');
  assert.equal(usage.compacted, true);
  assert.equal(usage.usedTokens, 12);
  const requests = async () => (await other('mobile/events')).events
    .filter(event => event.host === 'desktop:claude' && event.threadId === session && event.kind === 'request');
  assert.deepEqual(await requests(), [], 'a disabled chat must not publish its pending input');
  assert.equal(state.notices.length, 0);
  await other(policy, {requests:'on', completion:'off'});
  let notice;
  for (let count = 0; count < 100; count++) {
    [notice] = await requests();
    if (notice && state.notices.length) break;
    await delay(100);
  }
  assert.ok(notice, 'the joined native request did not reach the mobile inbox');
  assert.match(notice.id, /^[0-9a-f]{64}$/);
  assert.equal(notice.source, undefined, 'internal source proofs must stay out of the mobile projection');
  assert.equal(notice.sourceEvent, undefined);
  const records = Object.values(JSON.parse(fs.readFileSync(state.ledger, 'utf8')))
    .filter(record => record.host === 'desktop:claude' && record.thread === session && record.kind === 'request');
  assert.equal(records.length, 1);
  assert.match(records[0].source, /^[0-9a-f]{64}$/);
  assert.equal(state.notices.length, 1, 'expected one native approval notification');
  assert.ok(state.notices[0].includes('Claude 需要你的确认'));
  for (const secret of ['Pick one','Blue','AskUserQuestion','toolu_pick','fixture-notification-token']) {
    assert.ok(!JSON.stringify(notice).includes(secret));
    assert.ok(!state.notices[0].includes(secret));
    assert.ok(!fs.readFileSync(state.ledger,'utf8').includes(secret));
  }
  await delay(2200);
  assert.equal((await requests()).filter(event => event.id === notice.id).length, 1);
  assert.equal(state.notices.length, 1, 'repeated native observations must not deliver twice');
  await other(policy, {requests:'off', completion:'off'});
  assert.deepEqual(await requests(), []);
  await other(policy, {requests:'on', completion:'off'});
  await operation(page, 'respond', () => page.locator('.ds-requests button[type=submit]:visible').click());
  await page.locator('.ds-messages:visible').getByText('Local reply 3',{exact:true}).first().waitFor();
  assert.deepEqual(await requests(), [], 'a resolved native request cannot remain visible');
  assert.equal(state.notices.length, 1);
  await send('Wait for interruption');
  for (let count = 0; count < 200 && state.calls < 4; count++) await delay(50);
  assert.equal(state.calls,4);
  await operation(page, 'stop', () => page.locator('button.stop:visible').click());
  for (let count = 0; count < 100 && !state.interrupted; count++) await delay(50);
  assert.ok(state.interrupted, 'the original HTTP stream is still running');
  const auth = await (await page.request.get(new URL('/api/auth', origin).href)).json();
  const logout = await page.request.post(new URL('/api/logout', origin).href, {
    headers:{Origin:new URL(origin).origin,'X-CSRF-Token':auth.csrf},data:{},
  });
  assert.equal(logout.status(), 200);
  assert.equal((await (await page.request.get(new URL('/api/auth', origin).href)).json()).authenticated, false);
  let released;
  for (let count = 0; count < 80; count++) {
    const next = await other(history);
    if (next.capabilities.resume) {
      assert.ok(next.readOnly && !next.capabilities.send);
      assert.equal(next.session.permissionMode, 'plan');
      released = next.session.controlRevision;
      break;
    }
    await delay(100);
  }
  assert.ok(released, 'logout did not release the former login’s Claude session');
  const reattached = await other(base + 'resume', {sessionId:session,id:randomUUID(),expectedState:released});
  assert.equal(reattached.status, 'accepted', 'fresh login could not resume the original permission mode');
  const current = await other(history);
  assert.equal(current.session.permissionMode, 'plan');
  assert.ok(current.capabilities.send);
  assert.equal(state.calls,4,'a new login must not replay a message');
  assert.deepEqual(await requests(), [], 'another login must not inherit the old source');
  assert.deepEqual(errors, []);
}

async function exerciseCreation(page, origin, password, other, state, project) {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await openClaude(page, origin, password);
  const url = action => new URL('/api/' + base + action, origin).href;
  const auth = await (await page.request.get(new URL('/api/auth', origin).href)).json();
  const post = data => page.request.post(url('create'), {
    headers:{Origin:new URL(origin).origin,'X-CSRF-Token':auth.csrf}, data,
  });
  const [projects] = await Promise.all([
    page.waitForResponse(url('projects')),
    page.locator('#new-chat').click(),
  ]);
  assert.equal(projects.status(), 200);
  const rows = await projects.json();
  assert.equal(rows.browseDirectories, false);
  const chosen = rows.projects.find(row => row.cwd === project);
  const foreign = (await other(base + 'projects')).projects.find(row => row.cwd === project);
  assert.ok(chosen && foreign && chosen.key !== foreign.key);
  const dialog = page.locator('dialog.project-picker:visible');
  const select = dialog.locator('.project-picker-workspace select');
  if (await select.inputValue() !== chosen.key) await select.selectOption(chosen.key);
  const query = new URLSearchParams({environment:'cli',projectKey:chosen.key});
  const readModels = async () => (await page.request.get(url('create-models?' + query))).json();
  const initial = await readModels();
  assert.equal(initial.cache.state, 'unavailable', 'a different login owns the live catalog');
  const firstMessage = 'Start a new chat';
  const draft = {id:randomUUID(),sessionId:null,environment:'cli',projectKey:chosen.key,
    firstMessage,model,manualModel:true,modelCatalogIdentity:initial.cache.identity};
  assert.equal((await post({...draft,projectKey:foreign.key})).status(), 409);
  assert.equal((await post({...draft,cwd:project})).status(), 422);
  const stale = await post({...draft,modelCatalogIdentity:'0'.repeat(64)});
  assert.equal((await stale.json()).status, 'blocked');
  assert.equal(state.calls, 4);
  await dialog.locator('.project-picker-models select').first().selectOption('__manual__');
  await dialog.locator('input[aria-label="手动输入模型"]').fill(model);
  await dialog.locator('textarea').fill(firstMessage);
  const [created] = await Promise.all([
    page.waitForResponse(url('create')),
    dialog.locator('button[type=submit]').click(),
  ]);
  assert.equal(created.status(), 200);
  const submitted = created.request().postDataJSON();
  const reply = await created.json();
  assert.deepEqual(reply, {id:submitted.id, status:'accepted', replayed:false, result:{id:'claude:local:' + submitted.id}});
  await page.locator('.ds-messages:visible').getByText('Local reply 5',{exact:true}).first().waitFor();
  const current = await readModels();
  assert.ok(current.cache.state === 'cached' && current.models.length > 0);
  assert.deepEqual(await (await post(submitted)).json(), {...reply,replayed:true});
  assert.equal((await post({...submitted,firstMessage:'different'})).status(),409);
  assert.equal(state.calls, 5);
  const sessionId = reply.result.id;
  const headers = {Origin:new URL(origin).origin,'X-CSRF-Token':auth.csrf};
  const draftUpload = new URLSearchParams({sessionId,id:randomUUID(),name:'unsent.txt'});
  const draftFile = await page.request.post(url('uploads?' + draftUpload), {headers,data:Buffer.from('private draft')});
  assert.equal(draftFile.status(), 200);
  const composer = page.locator('.ds-composer:visible');
  const upload = async file => {
    const [response] = await Promise.all([
      page.waitForResponse(row => new URL(row.url()).pathname === '/api/' + base + 'uploads'),
      composer.locator('input[type=file]').setInputFiles(file),
    ]);
    assert.equal(response.status(), 200);
    return (await response.json()).id;
  };
  const selectedFile = await upload({name:'selected.txt',mimeType:'text/plain',buffer:Buffer.from('selected bytes')});
  state.reference = path.join(project, 'project note.txt');
  fs.writeFileSync(state.reference, 'project bytes');
  await composer.locator('.attach-button').click();
  await page.locator('.attachment-menu[open]').getByRole('button',{name:'引用宿主机文件'}).click();
  await page.locator('.host-file-picker .wb-file').filter({hasText:'project note.txt'}).click();
  await composer.locator('.attachment-list').getByText('project note.txt').first().waitFor();
  await page.locator('.ds-composer-body textarea:visible').fill('Continue the new chat');
  const sent = await operation(page, 'send', () => page.locator('.ds-composer button[type=submit]:visible').click());
  assert.equal(sent.sessionId, reply.result.id);
  assert.deepEqual(sent.attachments, [selectedFile]);
  assert.deepEqual(sent.references,[{path:'project note.txt',absolutePath:state.reference}]);
  await page.locator('.ds-messages:visible').getByText('Local reply 6',{exact:true}).first().waitFor();
  const image = await upload({name:'pixel.png',mimeType:'image/png',buffer:picture});
  const preview = url('uploads/' + image + '/preview?' + new URLSearchParams({sessionId,variant:'original'}));
  assert.deepEqual(await (await page.request.get(preview)).body(), picture);
  const imageOnly = await operation(page, 'send', () => composer.locator('button[type=submit]').click());
  assert.equal(imageOnly.text, '');
  assert.deepEqual(imageOnly.attachments, [image]);
  await page.locator('.ds-messages:visible').getByText('Local reply 7',{exact:true}).first().waitFor();
  await page.locator('.ds-title:visible').click();
  await page.getByRole('button',{name:'释放 CLI 连接',exact:true}).click();
  const panel = page.locator('dialog.cli-connections-panel:visible');
  const selected = panel.locator('[data-cli-connection]');
  await selected.getByText(reply.result.id, {exact:true}).first().waitFor();
  const key = await selected.getAttribute('data-cli-connection');
  const foreignConnections = await other('cli-connections');
  assert.ok(!foreignConnections.connections.some(row => row.key === key));
  await panel.getByRole('button',{name:'释放连接…',exact:true}).click();
  const [released] = await Promise.all([
    page.waitForResponse(row => row.request().method() === 'POST' && new URL(row.url()).pathname === '/api/cli-connections'),
    panel.getByRole('button',{name:'确认释放',exact:true}).click(),
  ]);
  const request = released.request().postDataJSON();
  assert.deepEqual(request.connections,[key]);
  assert.equal(request.mode,'wait');
  assert.equal(released.status(),200);
  await panel.getByText('当前 Agent 没有由网关持有或待核对的 CLI 连接',{exact:true}).waitFor();
  await panel.locator('summary').click();
  await panel.locator('.cli-release-history').getByText(request.id, {exact:false}).filter({hasText:'连接已释放'}).waitFor();
  assert.ok(!(await other('cli-connections')).operations.some(row => row.id === request.id));
  assert.equal(state.calls, 7);
  assert.equal(fs.existsSync(state.delivery), false);
  assert.equal((await page.request.get(preview)).status(), 403);
  assert.deepEqual(errors, []);
}

exports.suggestions = (folder, home) => {
  const bin = path.join(folder,'bin');
  const dir = path.join(home,'claude','projects','suggestions');
  fs.mkdirSync(dir,{recursive:true});
  fs.mkdirSync(bin,{recursive:true});
  const source = fs.readFileSync(path.join(__dirname,'claude-suggestion-cli.cjs'),'utf8');
  fs.writeFileSync(path.join(bin,'claude'),source.replaceAll('\r\n','\n'),{mode:0o700});
  return {
    env:{PATH:process.env.PATH, TMPDIR:folder, CMB_CLAUDE_CLI_CONTROL:'1', ANTHROPIC_API_KEY:'fixture-only'},
    close() {},
    async exercise(origin, password, localManagement, engines) {
      const other = await localManagement(origin);
      for (const engine of engines) {
        const browser = await engine.launch();
        try {
          for (const width of [1280,390]) {
            const id = randomUUID(), title = 'Suggestion ' + engine.name() + ' ' + width;
            const log = path.join(dir, id + '.jsonl');
            const user = {type:'user',sessionId:id,uuid:randomUUID(),cwd:home,permissionMode:'default',
              message:{role:'user',content:title}};
            fs.writeFileSync(log,JSON.stringify(user)+'\n');
            const page = await browser.newPage({viewport:{width,height:840}});
            await openClaude(page,origin,password);
            await page.locator('.ds-session-row:visible').filter({hasText:title}).first().click();
            const resume = await operation(page,'resume',()=>page.getByRole('button',{name:'继续会话',exact:true}).click());
            const input = page.locator('.ds-composer-body textarea:visible');
            await input.fill('Read the plan');
            const predictionPath = '/api/' + base + 'prediction';
            const [prediction] = await Promise.all([
              page.waitForResponse(response=>new URL(response.url()).pathname === predictionPath),
              operation(page,'send',()=>page.locator('.ds-composer button[type=submit]:visible').click()),
            ]);
            const request = prediction.request().postDataJSON();
            assert.equal(request.generate,false);
            assert.equal(request.sessionId,resume.sessionId);
            assert.equal(prediction.status(),200);
            const draft = 'Check the next step';
            assert.deepEqual(await prediction.json(),{text:draft});
            const endpoint = new URL('/api/' + base + 'sync?sessionId=' + encodeURIComponent(request.sessionId),origin);
            const pageData = await (await page.request.get(endpoint.href)).json();
            assert.equal(pageData.session.composerPrediction.id,request.predictionId);
            assert.ok(!JSON.stringify(pageData).includes(draft));
            const route = base + 'detail?sessionId=' + encodeURIComponent(request.sessionId);
            assert.equal((await other(route)).session.composerPrediction,undefined);
            await assert.rejects(other(base+'prediction',request),/409/);
            const csrf = await prediction.request().headerValue('x-csrf-token');
            const post = data=>page.request.post(prediction.url(),{headers:{Origin:origin,'X-CSRF-Token':csrf},data});
            assert.equal((await post({...request,generate:true})).status(),403);
            assert.equal((await post({...request,predictionId:'0'.repeat(24)})).status(),409);
            await page.locator('.ds-composer-body textarea[placeholder="Check the next step"]:visible').waitFor();
            await input.press('Space');
            assert.equal(await input.inputValue(),draft);
            assert.equal(fs.readFileSync(log,'utf8').trim().split('\n').length,3);
            fs.appendFileSync(log, JSON.stringify({...user,uuid:randomUUID()})+'\n');
            assert.equal((await post(request)).status(),409);
            await page.close();
            console.log(title + ': native reference, empty composer, explicit draft adoption, login isolation and stale rejection passed');
          }
        } finally { await browser.close(); }
      }
    },
  };
};

exports.start = async (folder, home, state = {}) => {
  const profile = path.join(home, 'claude');
  const server = http.createServer((request, response) => {
    if (request.url === '/fixture-notice/') {
      assert.equal(request.headers.authorization, 'Bearer fixture-notification-token');
      let body = '';
      request.setEncoding('utf8');
      request.on('data', value => { body += value; });
      request.on('end', () => { state.notices.push(body); response.writeHead(200); response.end(); });
      return;
    }
    messages(request, response, state).catch(error => { state.error ||= error; response.destroy(); });
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const env = {
    PATH:process.env.PATH, HOME:folder, TMPDIR:folder, CLAUDE_CONFIG_DIR:profile,
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:'1', DISABLE_AUTOUPDATER:'1', CMB_CLAUDE_CLI_CONTROL:'1',
    ANTHROPIC_API_KEY:'fixture-only', ANTHROPIC_BASE_URL:'http://127.0.0.1:' + server.address().port,
    HTTP_PROXY:'http://127.0.0.1:1', HTTPS_PROXY:'http://127.0.0.1:1', NO_PROXY:'localhost,127.0.0.1',
  };
  return {
    env,
    close() { server.close(); server.closeAllConnections(); },
    async exercise(origin, password, localManagement, engines) {
      installSkills(home);
      const other = await localManagement(origin);
      state.ledger = path.join(folder, 'bridge-cli-preview', 'notification-delivery.json');
      await other('notifications/defaults', {requests:false, completion:false});
      await other('notifications/channels/ntfy', {enabled:true,
        server:'http://127.0.0.1:' + server.address().port + '/fixture-notice', topic:'fixture-notice', token:'fixture-notification-token'});
      for (const engine of engines) {
        const browser = await engine.launch();
        try {
          for (const width of [1280,390]) {
            const id = randomUUID(), title = 'Native ' + engine.name() + ' ' + width;
            const project = fs.mkdtempSync(path.join(home,'native-'));
            state.calls = 0;
            state.summaries = 0;
            state.compacting = false;
            state.interrupted = false;
            state.notices = [];
            await promisify(execFile)('claude', ['-p',title,'--session-id',id,'--model',model,'--permission-mode','plan'],
              {env,cwd:project,timeout:30000});
            const page = await browser.newPage({viewport:{width,height:840}});
            await exercisePage(page, origin, password, other, state, 'claude:local:' + id, title);
            await page.close();
            console.log(title + ': passive read, resume, native rename, usage, compact boundary, model and effort, login isolation, send, native request inbox and ntfy delivery, deduplication, answer, replay, stop and login handoff passed');
            const creation = await browser.newPage({viewport:{width,height:840}});
            await exerciseCreation(creation, origin, password, other, state, project);
            await creation.close();
            console.log(title + ': project, model isolation, create, receipt replay, file copy, project reference, image-only input and CLI release passed');
          }
        } catch (error) {
          throw state.error || error;
        } finally {
          await browser.close();
        }
      }
    },
  };
};

// Run the ignored Tauri test outside Cargo so the real CLI inherits only the
// disposable profile and the loopback Messages endpoint.
async function windowsRelease(testBinary, cli) {
  assert.equal(process.platform, 'win32');
  const test = path.resolve(testBinary);
  const executable = path.resolve(cli);
  const root = fs.mkdtempSync(path.join(fs.realpathSync.native(require('node:os').tmpdir()), 'cmb-release-'));
  const project = path.join(root, 'work');
  const state = {calls:0, submitMarker:path.join(root, 'submitted')};
  const fixture = await exports.start(root, root, state);
  try {
    for (const dir of [project, path.join(root,'claude'), path.join(root,'codex')]) fs.mkdirSync(dir);
    installSkills(root);
    const id = randomUUID();
    const env = {
      ...fixture.env, PATH:path.dirname(executable) + path.delimiter + process.env.PATH,
      SystemRoot:process.env.SystemRoot, WINDIR:process.env.WINDIR, COMSPEC:process.env.COMSPEC,
      USERPROFILE:root, APPDATA:root, LOCALAPPDATA:root, TEMP:root, TMP:root,
      CODEX_HOME:path.join(root,'codex'), CMB_TEST_CLAUDE_RELEASE:id,
    };
    await promisify(execFile)(executable, ['-p','Seed','--session-id',id,'--model',model,'--permission-mode','plan'],
      {cwd:project,env,timeout:45000,windowsHide:true});
    const result = await promisify(execFile)(test, ['--ignored','--nocapture','--test-threads=1','isolated_claude_release'],
      {cwd:root,env,timeout:120000,windowsHide:true});
    assert.match(result.stdout, /1 passed; 0 failed/);
    assert.equal(state.calls,2);
    assert.ok(state.interrupted);
    console.log(result.stdout.trim());
  } catch (error) {
    throw state.error || error;
  } finally {
    fixture.close();
    fs.rmSync(root, {recursive:true,force:true,maxRetries:5});
  }
}

if (require.main === module) {
  windowsRelease(process.argv[2], process.argv[3]).catch(error => {
    console.error(error);
    process.exitCode = 1;
  });
}
