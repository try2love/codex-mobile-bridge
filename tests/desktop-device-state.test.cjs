'use strict';
const test = require('node:test');
const {deepStrictEqual: equal} = require('node:assert');
const source = require('node:fs').readFileSync(__dirname + '/../desktop/features/devices/device-state.js', 'utf8');
const create = require('node:vm').runInNewContext(source + '\nDesktopDeviceState');
const list = (ip) => ({
  sessions: [{id: 'phone', ip}],
  policy: {allowlist: [ip], allowlistEnabled: true, blocklist: [], trustedProxies: []},
});
const initial = list('192.0.2.1'),
  next = list('192.0.2.2'),
  edited = list('192.0.2.7');

async function setup() {
  const calls = [],
    writing = [],
    errors = [];
  const model = create({
    request(payload) {
      const call = {...Promise.withResolvers(), payload};
      calls.push(call);
      return call.promise;
    },
    redraw() {},
    setWriting: (value) => writing.push(value),
    feedback: (message) => errors.push(message),
  });
  const load = (data) => {
    const done = model.load();
    calls.at(-1).resolve(data);
    return done;
  };
  await load(initial);
  return {...model, load, save: () => model.change({action: 'save'}), calls, writing, errors};
}

test('IP edits survive refresh and a failed save, then commit once over device IPC', async () => {
  const {editPolicy, state, load, save, calls, writing} = await setup();
  editPolicy(edited.policy);
  await load(next);
  equal(state().policy, edited.policy);
  const failed = save();
  equal(await save(), false);
  calls.at(-1).reject(Error('save failed'));
  equal([await failed, state().dirty, state().policy], [false, true, edited.policy]);
  const saved = save();
  equal(
    calls.map((c) => c.payload.action),
    ['list', 'list', 'save', 'save'],
  );
  equal(calls.at(-1).payload.policy, edited.policy);
  calls.at(-1).resolve(edited);
  equal([await saved, state().dirty, writing], [true, false, [true, false, true, false]]);
});

test('discard uses the most recent gateway policy and a directory change drops the draft', async () => {
  const {editPolicy, load, reset, state} = await setup();
  editPolicy(edited.policy);
  await load(next);
  editPolicy(null);
  equal(state().policy, next.policy);
  editPolicy(edited.policy);
  reset();
  equal([state().data, state().dirty, state().policy], [null, false, undefined]);
});

test('directory switch cancels block preflight without unlocking the new save', async () => {
  const {change, reset, load, editPolicy, save, state, calls, writing, errors} = await setup();
  const block = change({action: 'block', id: 'phone'});
  reset();
  await load(next);
  editPolicy(edited.policy);
  const saved = save();
  calls[1].resolve(initial);
  equal([await block, state().writing, writing], [false, true, [true, false, true]]);
  calls.at(-1).resolve(edited);
  equal([await saved, calls.map((c) => c.payload.action), errors], [true, ['list', 'list', 'list', 'save'], []]);
});

for (const switched of [false, true])
  test(
    switched
      ? 'old expiry cannot affect another directory with the same ID'
      : 'concurrent refresh cannot bring back an expired login',
    async () => {
      const {usage, change, reset, load, calls, state, errors} = await setup();
      const read = usage('phone'),
        refresh = change({action: 'list'});
      if (switched) {
        reset();
        await load(next);
      }
      calls[1].reject(Error('登录设备已失效'));
      await read;
      calls[2].resolve(initial);
      await refresh;
      if (switched) equal([state().data, errors], [next, []]);
      else equal(state().data.sessions.length, 0);
    },
  );
