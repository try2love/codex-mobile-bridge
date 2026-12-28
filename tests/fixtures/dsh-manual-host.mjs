// Run the actual exported plugin without starting a user-installed Harness.
import { appendFile, mkdir, readFile, realpath, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const { apply } = await import(pathToFileURL(join(process.cwd(), 'package', 'index.mjs')));
const home = join(await realpath(process.cwd()), 'home');
const dir = join(home, 'profiles', 'selected');
await mkdir(dir, { recursive: true });
let cleanup;
const sessions = {
  async modelCatalog() {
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
const agents = new Map();
const events = new Map();
const image = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=', 'base64');
if (fixture) {
  const { records, items } = fixture;
  Object.assign(sessions, {
    list: async () => ({ items }),
    projections: async () => ({ asOfSeq: records.length - 1 }),
    async page({ address, throughSeq, beforeSeq, maxMessages }) {
      if (address.sessionId !== items[0].sessionId) throw Error('unexpected session');
      const end = beforeSeq ?? throughSeq + 1;
      let start = end, messages = 0;
      while (start > 0) {
        const { type } = records[start - 1].event;
        if (type.endsWith('/message') && ++messages > maxMessages) break;
        if (type === 'turn/end' && messages >= maxMessages) break;
        start--;
      }
      return { records: records.slice(start, end), hasMore: start > 0 };
    },
    async resolveAgent() { throw Error('passive reads cannot resume'); },
    async prompt() { throw Error('passive reads cannot send'); },
  });
  if (fixture.control) {
    const row = items[0];
    const sessionId = row.sessionId;
    const values = row.projections.values;
    delete values.goal;
    values.modelSelection = { next: { provider: 'deepseek-account', model: 'fixture' } };
    const record = action => appendFile('operations.jsonl', JSON.stringify(action) + '\n');
    sessions.selectModel = async ({sessionId: target, provider, model, reasoningEffort}) => {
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
      records.push({ event: { type, seq: records.length, time, data: { turn: 90, ...data } } });
    };
    sessions.resolveAgent = async id => {
      if (id !== sessionId || agents.has(id)) throw Error('wrong resume');
      const agent = { id };
      agents.set(id, agent);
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
    };
  }
}
await apply({
  profileContext: { home, dir, name: 'selected' },
  sessionController: sessions,
  agents,
  permissionPresets: { catalog: () => ({ defaultPreset: 'ask', options: [] }) },
  workspaceRegistry: { archivedSessionIds: ['archived'] },
  on(name, handler) { events.set(name, handler); },
  get(name) {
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
process.stdin.resume();
await new Promise(resolve => process.stdin.once('end', resolve));
await cleanup();
