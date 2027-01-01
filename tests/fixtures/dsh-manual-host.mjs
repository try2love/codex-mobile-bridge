// Run the actual exported plugin without starting a user-installed Harness.
import { appendFile, mkdir, readFile, realpath, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const { apply } = await import(pathToFileURL(join(process.cwd(), 'package', 'index.mjs')));
const home = join(await realpath(process.cwd()), 'home');
const dir = join(home, 'profiles', 'selected');
await mkdir(dir, { recursive: true });
let cleanup;
const workspaceRegistry = { archivedSessionIds: ['archived'] };
const archiveEvents = {};
const created = new Map();
const modelController = {
  async catalog() {
    return {
      default: { provider: 'deepseek-account', model: 'fixture' },
      groups: [{ id: 'deepseek-account', name: 'Selected account',
        models: [{ id: 'fixture', name: 'Fixture Model', reasoning: { efforts: [{ id: 'high' }] } }] }],
    };
  },
};
// Only the Harness services are synthetic. The exported package still
// implements the authenticated /mobile endpoint and native cursor format.
const fixture = process.argv[2] === 'history'
  ? JSON.parse(await readFile('dsh-history.json', 'utf8')) : null;
const sessions = {
  list: async () => ({ items: fixture?.items ?? [] }),
};
const agents = new Map();
const permissionPresets = {
  catalog: () => ({options:[
    {value:'read-only',name:'只读'},
    {value:'workspace-write',name:'工作区内修改'},
    {value:'broad',name:'完全访问',description:'允许修改文件和执行命令'},
    {value:'unconfirmed',name:'无法确认'},
  ]}),
  resolve(value) {
    if (value === 'broad') return {sandbox:'danger-full-access',approval:'never'};
    return {sandbox:value==='read-only'?'read-only':'workspace-write',approval:'ask'};
  },
};
const events = new Map();
const services = new Map();
const sessionSkillCatalog = {
  async list({sessionId}) {
    if (!agents.has(sessionId) || sessionId !== fixture.items[0].sessionId) throw Error('wrong skill session');
    return {skills:[
      {name:'review',description:'Review this change',provider:'private-provider'},
      {name:'test-api',description:'Exercise the API'},
      {name:'disabled',enabled:false},
      {name:'internal',invocation:{userInvocable:false}},
    ]};
  },
};
const llm = {
  async *stream(request) {
    const {provider, model, system, messages, reasoningEffort} = request;
    const input = JSON.parse(messages[0].content[0].text);
    if (provider !== 'deepseek-account' || model !== 'fixture' || request.tools || request.sessionId ||
        !system.includes('Return only JSON') || input.length < 1 || input.length > 8 ||
        input.some(row => !['user', 'assistant'].includes(row.role) || [...row.text].length > 4000) ||
        input.reduce((count, row) => count + [...row.text].length, 0) > 12000 ||
        /private-tool|private-config|private-reasoning|private-context/.test(JSON.stringify(input))) {
      throw Error('unexpected standalone request');
    }
    await appendFile('samples.jsonl', JSON.stringify({model, reasoningEffort, count:input.length}) + '\n');
    if (system.startsWith('Change the turn')) {
      fixture.records.push({event:{type:'user/message',seq:fixture.records.length,data:{content:'new turn'}}});
    }
    const suggestion = system.startsWith('Unsafe') ? '/exit' : 'Check the last change';
    yield {type:'text-delta',text:JSON.stringify({suggestion})};
    yield {type:'finish',reason:{kind:'stop'}};
  },
};
const image = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=', 'base64');
if (fixture) {
  const { records, items } = fixture;
  Object.assign(sessions, {
    projections: async ({sessionId}) => ({ kind:'sequenced', asOfSeq: created.has(sessionId) ? 0 : records.length - 1 }),
    async events({ address, throughSeq, beforeSeq, maxMessages }) {
      if (created.has(address.sessionId)) return {cursor:0,records:[],hasMore:false};
      if (address.sessionId !== items[0].sessionId) throw Error('unexpected session');
      const end = beforeSeq ?? throughSeq + 1;
      let start = end, messages = 0;
      while (start > 0) {
        const { type } = records[start - 1].event;
        if (type.endsWith('/message') && ++messages > maxMessages) break;
        if (type === 'turn/end' && messages >= maxMessages) break;
        start--;
      }
      return { cursor:throughSeq, records: records.slice(start, end), hasMore: start > 0 };
    },
    async resolveAgent() { throw Error('passive reads cannot resume'); },
    async prompt() { throw Error('passive reads cannot send'); },
  });
  if (fixture.control) {
    const row = items[0];
    const sessionId = row.sessionId;
    services.set('pluginInventory', {
      async list() {
        return {entries:[{moduleName:'@deepseek-ai/dsh-fixture',fiberPhase:'active',meta:{title:'Fixture plugin'}}]};
      },
    });
    const values = row.projections.values;
    delete values.goal;
    values.modelSelection = { next: { provider: 'deepseek-account', model: 'fixture' } };
    const record = action => appendFile('operations.jsonl', JSON.stringify(action) + '\n');
    const cwd = await realpath(row.cwd);
    const workspace = {id:'native-workspace',title:'Fixture workspace',defaultEnvironmentId:'main',
      sessionIds:[],
      async attachSession(id){
        if (id!==sessionId||this.sessionIds.includes(id)) throw Error('unexpected attachment');
        await record({attach:id});
        this.sessionIds.push(id);
        if (values.title==='Lost membership receipt') throw Error('lost after native change');
      },
      async detachSession(id){
        if (id!==sessionId||!this.sessionIds.includes(id)) throw Error('unexpected removal');
        await record({detach:id});
        this.sessionIds=this.sessionIds.filter(item=>item!==id);
      }};
    Object.assign(workspaceRegistry, {
      get: id => id === workspace.id ? workspace : undefined,
      list: () => [workspace],
      environments: {mainDirectory: id => id === 'main' ? cwd : undefined},
      async archiveSession(id, options) {
        if (id !== sessionId || agents.has(id) || row.running || Object.keys(options).length) throw Error('unsafe archive');
        await record({archive:id});
        this.archivedSessionIds.push(id);
        if (values.title === 'Lost archive receipt') throw Error('lost after native write');
      },
      async unarchiveSession(id) {
        if (id !== sessionId || agents.has(id) || !this.archivedSessionIds.includes(id)) throw Error('unsafe restore');
        await record({restore:id});
        this.archivedSessionIds = this.archivedSessionIds.filter(item => item !== id);
      },
    });
    archiveEvents.parallel = async (name, body) => {
      if (name !== 'workspace/session-stop' || body.sessionIds?.length !== 1 ||
          body.sessionIds[0] !== sessionId || !agents.has(sessionId)) throw Error('wrong archive target');
      await record({stopBeforeArchive:sessionId});
      if (row.running) await sessions.cancel({sessionId});
      agents.delete(sessionId);
    };
    archiveEvents.waterfall = async (name, body, next) => {
      if (name !== 'workspace/session-activity' || body.sessionId !== sessionId) throw Error('wrong activity target');
      return next();
    };
    sessions.create = async request => {
      if (request.workspaceId !== workspace.id || Object.keys(request).length !== 1) throw Error('unexpected creation target');
      const id = 'minted-' + created.size;
      const item = {sessionId:id,cwd,running:false,updatedAt:row.updatedAt+1,
        projections:{values:{permissions:{currentValue:'workspace-write'}}}};
      workspace.sessionIds.push(id);
      created.set(id,item);
      items.push(item);
      await record({create:id});
      return {sessionId:id};
    };
    sessions.rename = async ({sessionId,title}) => {
      if (title === 'Lost confirmation') throw Error('reply lost after creation');
      created.get(sessionId).projections.values.title = title;
      return {title};
    };
    sessions.fork = async ({sessionId:source,atSeq,allowMigration}) => {
      const end = records.find(record=>record.event.seq===atSeq)?.event;
      if (source!==sessionId || allowMigration!==false || !agents.has(source) || row.running ||
          end?.type!=='turn/end' || end.data.reason.kind!=='completed') throw Error('wrong fork point');
      const id = 'branch-'+created.size;
      const child = {sessionId:id,cwd,running:false,updatedAt:row.updatedAt+1,
        projections:{values:{title:'Harness branch',modelSelection:structuredClone(values.modelSelection),
          permissions:structuredClone(values.permissions)}}};
      if (workspace.sessionIds.includes(source)) workspace.sessionIds.push(id);
      created.set(id,child);
      items.push(child);
      await record({fork:source,atSeq});
      if (values.title==='Lost fork receipt') throw Error('lost after stored child');
      return {sessionId:id};
    };
    const checkAgent = agent => {
      if (agent !== agents.get(sessionId) || agent?.id !== sessionId) throw Error('wrong live agent');
    };
    values.permissions = {currentValue:'workspace-write'};
    permissionPresets.current = session => {
      if (session !== agents.get(sessionId)?.session) throw Error('wrong permission session');
      return values.permissions.currentValue;
    };
    permissionPresets.setPreset = ({sessionId:target,preset}) => {
      if (target !== sessionId || !agents.has(target) || row.running) throw Error('wrong permission owner');
      if (preset !== 'unconfirmed') {
        values.permissions = {currentValue:preset};
        row.updatedAt++;
      }
      return {currentValue:preset};
    };
    values.contextPressure = {pressureTokens:900, projectedTokens:1024, contextWindow:8192};
    services.set('sessionTitle', {
      config: {maxTitleBytes:128},
      async rename(session, title) {
        if (session !== agents.get(sessionId)?.session || row.running) throw Error('wrong native session');
        await record({rename:title});
        if (title !== 'unconfirmed') values.title = title;
        row.updatedAt++;
        return {title};
      },
    });
    const jobs = [
      {id:'build', owner:sessionId, label:'Build', kind:'bash', status:'running'},
      {id:'index', owner:sessionId, label:'Index', kind:'bash', status:'running'},
      {id:'private', owner:'another-session', label:'Other job', kind:'bash', status:'running'},
    ];
    services.set('jobs', {
      list(id) {
        if (id !== sessionId || !agents.has(id)) throw Error('passive task read');
        return jobs;
      },
      async kill(id, owner, reason) {
        const job = jobs.find(item => item.id === id && item.owner === owner);
        if (!job || owner !== sessionId || reason !== 'user' || job.status !== 'running') throw Error('wrong task');
        await record({kill:id});
        job.status = 'killed';
      },
    });
    values.subagentCatalog = [{id:'child-review',label:'Review'}];
    services.set('subagents', {
      async interrupt(id, authority) {
        const child = agents.get(id);
        if (id !== 'child-review' || child?.status !== 'running' || authority.kind !== 'user' ||
            authority.parentSessionId !== sessionId) throw Error('wrong child');
        await record({interrupt:id});
        child.status = 'idle';
      },
    });
    services.set('commands', {
      list: () => [{definitionId:'@deepseek-ai/dsh-plan-mode', name:'plan'},
        {definitionId:'@deepseek-ai/dsh-command-compact', name:'compact'}],
      async execute(agent, line, attachments) {
        checkAgent(agent);
        if (line === '/compact' && !attachments.length && !row.running) {
          await record(line);
          values.contextPressure = {pressureTokens:128, contextWindow:8192};
          push('command/run', {commandId:'compact-fixture'});
          push('command/done', {commandId:'compact-fixture'});
          return {result:{kind:'success',text:'Compacted'}};
        }
        if (!['/plan','/plan off'].includes(line) || attachments.length || row.running) throw Error('invalid plan command');
        await record(line);
        values.plan = {active:line === '/plan'};
        row.updatedAt++;
        return {result:{kind:'success'}};
      },
    });
    let nextGoal = 0;
    function updateGoal(agent, ref, phase, objective) {
      checkAgent(agent);
      const goal = values.goal;
      if (!goal || goal.id !== ref.id || goal.revision !== ref.revision) throw Error('obsolete goal');
      if (!phase) {
        delete values.goal;
        return;
      }
      if (objective === 'unconfirmed') return;
      values.goal = {...goal, objective:objective ?? goal.objective, phase, revision:goal.revision + 1,
        activation:phase === 'active' ? 'armed' : 'disarmed'};
    }
    services.set('goals', {
      get(agent) { checkAgent(agent); return values.goal; },
      create(agent, {objective}) {
        checkAgent(agent);
        if (values.plan?.active || values.goal || row.running) throw Error('invalid goal creation');
        values.goal = {id:'goal-' + ++nextGoal, objective, phase:'active', activation:'armed', revision:1};
      },
      pause: (agent, ref) => updateGoal(agent, ref, 'paused'),
      edit: (agent, ref, {objective}) => updateGoal(agent, ref, 'paused', objective),
      resume: (agent, ref) => updateGoal(agent, ref, 'active'),
      clear: (agent, ref) => updateGoal(agent, ref),
    });
    sessions.selectModel = async ({sessionId: target, provider, model, reasoningEffort}) => {
      if (created.has(target)) {
        const selected = {provider,model,reasoningEffort};
        created.get(target).projections.values.modelSelection = {next:selected};
        return {selected};
      }
      if (target !== sessionId || !agents.has(target) || row.running || provider !== 'deepseek-account') {
        throw Error('unexpected model change');
      }
      const selected = {provider, model, reasoningEffort};
      await record(selected);
      if (model !== 'unconfirmed') {
        values.modelSelection.next = selected;
        row.updatedAt++;
      }
      return {selected};
    };
    const push = (type, data) => {
      const time = ++row.updatedAt;
      if (type === 'turn/start') agents.get(sessionId).status = 'running';
      if (type === 'turn/end') agents.get(sessionId).status = 'idle';
      records.push({ event: { type, seq: records.length, time, data: { turn: 90, ...data } } });
      events.get('session/event')({id:sessionId}, records.at(-1).event);
    };
    agents.turnBoundaryOf = session => {
      if (session !== agents.get(sessionId)?.session) throw Error('wrong turn owner');
      const last = records.findLast(({event}) => event.type === 'turn/start' || event.type === 'turn/end');
      return {openTurnStartSeq:last?.event.type === 'turn/start' ? last.event.seq : null};
    };
    sessions.resolveAgent = async id => {
      if (id !== sessionId || agents.has(id)) throw Error('wrong resume');
      const agent = { id, status:'idle', session:{id} };
      agents.set(id, agent);
      agents.set('child-review', {id:'child-review',status:'running'});
      await record('resume');
      return { agent };
    };
    sessions.prompt = async input => {
      const text = input.content[0].text;
      if (input.sessionId !== sessionId || !agents.has(sessionId) || row.running || !text || input.mode !== 'queue') {
        throw Error('unexpected prompt');
      }
      await record(input);
      if (text === 'unknown delivery') throw Error('lost native reply');
      row.running = true;
      push('turn/start', {});
      push('user/message', { content: text });
      if (text === 'archive while running') {
        // Push the live turn's start outside the four-message control page.
        for (let i = 0; i < 6; i++) push('assistant/message', {message:{content:'progress ' + i}});
        return {accepted:true};
      }
      if (text === 'complete immediately') {
        row.running = false;
        push('assistant/message', {message:{content:'private reply'}});
        push('turn/end', {reason:{kind:'completed'}});
        return {accepted:true};
      }
      const request = { agent: agents.get(sessionId), toolName: 'fixture-tool', reason: 'check this step' };
      events.get('approval/request')(request, () => 'unavailable').then(record);
      const questions = [{ id: 'color', question: 'Choose color', options: [{ label: 'Red' }, { label: 'Blue' }] },
        { id: 'detail', question: 'Explain the choice' }];
      events.get('user-questions/request')({ agent: request.agent, questions }, () => 'unavailable').then(record);
      return { accepted: true };
    };
    sessions.cancel = async input => {
      if (input.sessionId !== sessionId || !row.running) throw Error('wrong stop');
      await record('stop');
      row.running = false;
      push('turn/end', { reason: { kind: 'cancelled' } });
      return {accepted:true};
    };
  }
}
await apply({
  ...archiveEvents,
  profileContext: { home, dir, name: 'selected', runtimeVersion:'0.4.0-rc.2' },
  sessionController: sessions,
  modelController,
  sessionSkillCatalog: fixture?.control ? sessionSkillCatalog : undefined,
  agents,
  permissionPresets,
  workspaceRegistry,
  on(name, handler) { events.set(name, handler); },
  get(name) {
    if (services.has(name)) return services.get(name);
    if (fixture?.control && name === 'llm') return llm;
    if (fixture && name === 'sessionQuery') {
      return { observeSession: async () => ({ events: fixture.records.map(r => r.event), [Symbol.dispose]() {} }) };
    }
    if (fixture && name === 'attachments') {
      return { readImage: async ref => ({ data: image, ref }) };
    }
    if (name === 'deepseekAccount') {
      return { getState: async () => ({ status: 'credential-stored' }) };
    }
  },
  effect(dispose) { cleanup = dispose(); },
});
await writeFile('ready', 'ready');
// Signal a native event with no list, projection or timestamp change. This
// distinguishes an actual event subscription from periodic history reads.
if (fixture) process.stdin.on('data', () => {
  events.get('session/event')({id:fixture.items[0].sessionId}, {type:'tool/result', data:{output:'private'}});
});
process.stdin.resume();
await new Promise(resolve => process.stdin.once('end', resolve));
await cleanup();
