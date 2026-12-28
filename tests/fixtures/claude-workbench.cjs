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

async function messages(request, response, state) {
  assert.equal(request.url.split('?')[0], '/v1/messages');
  assert.equal(request.headers['x-api-key'], 'fixture-only');
  let raw = '';
  for await (const chunk of request) raw += chunk;
  const body = JSON.parse(raw);
  assert.equal(body.model, model);
  assert.equal(body.stream, true);
  const call = ++state.calls;
  if (call === 4) {
    // Hold the final request until the user stops that particular turn.
    response.once('close', () => { state.interrupted = true; });
    return;
  }
  assert.ok(call <= 6, 'unexpected duplicate Messages request');
  if (call >= 5) {
    const text = JSON.stringify(body.messages.at(-1).content);
    assert.ok(text.includes(call === 5 ? 'Start a new chat' : 'Continue the new chat'));
  }
  const question = call === 2;
  if (call === 3) {
    const results = body.messages.at(-1).content;
    assert.ok(results.some(part => part.type === 'tool_result' && part.tool_use_id === 'toolu_pick'
      && !part.is_error && JSON.stringify(part.content).includes('Blue')));
  }
  const input = {questions:[{question:'Pick one',header:'Fixture',multiSelect:false,
    options:[{label:'Blue',description:'First'},{label:'Red',description:'Second'}]}]};
  const usage = {input_tokens:12,output_tokens:3};
  const frames = [
    {type:'message_start',message:{id:'msg_test_' + call,type:'message',role:'assistant',content:[],model,stop_reason:null,stop_sequence:null,usage}},
    {type:'content_block_start',index:0,content_block:question
      ? {type:'tool_use',id:'toolu_pick',name:'AskUserQuestion',input:{}} : {type:'text',text:''}},
    {type:'content_block_delta',index:0,delta:question
      ? {type:'input_json_delta',partial_json:JSON.stringify(input)} : {type:'text_delta',text:'Local reply ' + call}},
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
  assert.equal(result.status, 'accepted', action);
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
  if (action === 'resume' || action === 'send' || action === 'respond') {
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
  const before = await other(history);
  assert.ok(before.readOnly && before.capabilities.resume && before.session.controlRevision, 'the other login should initially see Continue');
  const started = await operation(page, 'resume', () => resume.click());
  assert.equal(started.sessionId,session);
  const detail = await other(history);
  assert.equal(detail.readOnly,true);
  assert.equal(detail.session.controlRevision,undefined);
  const ownerDetail = await page.request.get(new URL('/api/' + history, origin).href);
  assert.equal(ownerDetail.status(), 200);
  const owner = await ownerDetail.json();
  const expectedState = owner.session.controlRevision;
  assert.ok(owner.capabilities.send && expectedState && expectedState !== started.expectedState);
  const denied = await other(base + 'send', {sessionId:session,id:randomUUID(),expectedState,mode:'send',text:'Ask a question'});
  assert.equal(denied.status, 'blocked');
  assert.equal(denied.replayed, false);
  assert.equal(state.calls, 1);
  const send = async text => {
    await page.locator('.ds-composer-body textarea:visible').fill(text);
    return operation(page, 'send', () => page.locator('.ds-composer button[type=submit]:visible').click());
  };
  const sent = await send('Ask a question');
  assert.equal(sent.expectedState, expectedState, 'only the owning login can send at this revision');
  const question = page.locator('.ds-requests .approval-question:visible');
  await question.locator('select').selectOption({value:'Blue'});
  await operation(page, 'respond', () => page.locator('.ds-requests button[type=submit]:visible').click());
  await page.locator('.ds-messages:visible').getByText('Local reply 3',{exact:true}).first().waitFor();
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
  await page.locator('.ds-composer-body textarea:visible').fill('Continue the new chat');
  const sent = await operation(page, 'send', () => page.locator('.ds-composer button[type=submit]:visible').click());
  assert.equal(sent.sessionId, reply.result.id);
  await page.locator('.ds-messages:visible').getByText('Local reply 6',{exact:true}).first().waitFor();
  assert.equal(state.calls, 6);
  assert.deepEqual(errors, []);
}

exports.start = async (folder, home) => {
  const profile = path.join(home, 'claude');
  const state = {};
  const server = http.createServer((request, response) => {
    messages(request, response, state).catch(error => { state.error = error; response.destroy(); });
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
      const other = await localManagement(origin);
      for (const engine of engines) {
        const browser = await engine.launch();
        try {
          for (const width of [1280,390]) {
            const id = randomUUID(), title = 'Native ' + engine.name() + ' ' + width;
            const project = fs.mkdtempSync(path.join(home,'native-'));
            state.calls = 0;
            state.interrupted = false;
            await promisify(execFile)('claude', ['-p',title,'--session-id',id,'--model',model,'--permission-mode','plan'],
              {env,cwd:project,timeout:30000});
            const page = await browser.newPage({viewport:{width,height:840}});
            await exercisePage(page, origin, password, other, state, 'claude:local:' + id, title);
            await page.close();
            console.log(title + ': passive read, resume, login isolation, send, answer, replay, stop and login handoff passed');
            const creation = await browser.newPage({viewport:{width,height:840}});
            await exerciseCreation(creation, origin, password, other, state, project);
            await creation.close();
            console.log(title + ': known project, model isolation, create, receipt replay and follow-up passed');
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
