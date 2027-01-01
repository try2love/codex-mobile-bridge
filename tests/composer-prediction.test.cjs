const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

function fixture(request = async () => ({text: '继续测试'}), localStorage) {
  const document = new EventTarget(), window = new EventTarget();
  const timers = new Map();
  const source = fs.readFileSync('web/features/chat/composer-toolbar.js', 'utf8');
  const Prediction = vm.runInNewContext(source + '\nComposerPrediction', {
    document, window, localStorage, AbortController, Event,
    setTimeout(fn) { timers.set(fn, fn); return fn; },
    clearTimeout(fn) { timers.delete(fn); },
  });
  let key = 'a', status = 'ready', token = 'first';
  const input = Object.assign(new EventTarget(), {value: '', setSelectionRange(end) { this.end = end; }});
  const toolbar = {input, syncPlaceholder() { input.placeholder = prediction.text || '继续聊天'; }};
  const prediction = new Prediction(toolbar, () => key && {key, status, token, persist: !!localStorage}, request);
  prediction.sync();
  return {
    input, prediction, document, window,
    update(value, id = token) { status = value; token = id; prediction.sync(); },
    switchTo(value) { key = value; prediction.sync(); },
    pendingTimers() { return timers.size; },
    run() { const fn = [...timers.keys()][0]; timers.delete(fn); return fn(); },
    emit(type, props = {}) {
      const event = Object.assign(new Event(type, {cancelable: true}), props);
      input.dispatchEvent(event);
      return event.defaultPrevented;
    },
  };
}

test('Tab respects IME, modifiers, the menu, pending results and existing input', async () => {
  const f = fixture();
  const tab = props => f.emit('keydown', {key: 'Tab', ...props});
  assert.equal(tab(), false);
  await f.run();
  for (const flag of ['shiftKey', 'altKey', 'metaKey', 'ctrlKey', 'repeat', 'isComposing']) {
    assert.equal(tab({[flag]: true}), false);
  }
  assert.equal(tab({keyCode: 229}), false);
  f.prediction.toolbar.menu = {open: true};
  assert.equal(tab(), false);
  f.prediction.toolbar.menu.open = false;
  f.input.value = '草稿';
  assert.equal(tab(), false);
  assert.equal(f.input.value, '草稿');
  f.input.value = '';
  assert.equal(tab(), true);
  assert.equal(f.input.value, '继续测试');
  assert.equal(f.input.end, 4);
  assert.equal(tab(), false);
});

test('saved predictions require the same live reference and discard dismissed text on disk', async () => {
  const storage = {
    getItem() { return this.data; },
    setItem(key, data) { this.data = data; },
    removeItem() { delete this.data; },
  };
  const first = fixture(undefined, storage);
  await first.run();
  first.prediction.dispose();
  const next = fixture(undefined, storage);
  assert.equal(next.prediction.text, '继续测试');
  assert.equal(next.pendingTimers(), 0);
  next.update('available', 'different');
  assert.equal(next.prediction.text, '');
  next.switchTo('other');
  next.update('available', 'first');
  assert.equal(next.prediction.text, '');
  next.update('ready');
  next.switchTo('a');
  assert.equal(next.prediction.text, '继续测试');
  next.emit('keydown', {key: 'Escape'});
  assert.ok(!storage.data.includes('继续测试'));
  const dismissed = fixture(undefined, storage);
  assert.equal(dismissed.prediction.text, '');
  assert.equal(dismissed.pendingTimers(), 0);
  dismissed.document.dispatchEvent(new Event('bridge-logged-out'));
  assert.equal(storage.data, undefined);
});

test('suggestions still work with unavailable browser storage', async () => {
  const denied = () => { throw Error('denied'); };
  const f = fixture(undefined, {getItem: denied, setItem: denied, removeItem: denied});
  await f.run();
  assert.equal(f.emit('keydown', {key: 'Tab'}), true);
  assert.equal(f.input.value, '继续测试');
  f.document.dispatchEvent(new Event('bridge-auth-lost'));
  assert.equal(f.prediction.cache.size, 0);
});

test('soft keyboard Space fills a draft once without submitting', async () => {
  const f = fixture();
  let changes = 0;
  f.input.addEventListener('input', () => changes++);
  await f.run();
  assert.equal(f.input.placeholder, '继续测试');
  assert.equal(f.input.value, '');
  const space = {inputType:'insertText', data:' '};
  assert.equal(f.emit('beforeinput', space), true);
  assert.equal(f.input.value, '继续测试');
  assert.equal(f.input.end, 4);
  assert.equal(f.input.placeholder, '继续聊天');
  assert.equal(changes, 1);
  assert.equal(f.emit('beforeinput', space), false);
  f.input.value += '下一步';
  f.emit('input');
  f.input.value = '';
  f.emit('input');
  assert.equal(f.input.placeholder, '继续测试');
  assert.equal(f.pendingTimers(), 0);
  assert.equal(f.emit('beforeinput', space), true);
  assert.equal(f.input.value, '继续测试');
});

test('hardware Space and iOS input fallback accept, modified keys and paste do not', async () => {
  const f = fixture();
  await f.run();
  assert.equal(f.emit('keydown', {key:' ', keyCode:229}), false);
  assert.equal(f.emit('keydown', {key:' ', shiftKey:true}), false);
  assert.equal(f.emit('beforeinput', {inputType:'insertFromPaste', data:' '}), false);
  assert.equal(f.emit('keydown', {key:' '}), true);
  assert.equal(f.input.value, '继续测试');
  const g = fixture();
  await g.run();
  g.input.value = ' ';
  g.emit('input', {inputType:'insertText', data:' '});
  assert.equal(g.input.value, '继续测试');
});

test('modified Space stays literal through beforeinput and the input-only fallback', async () => {
  const space = {inputType: 'insertText', data: ' '};
  for (const modifier of ['shiftKey', 'ctrlKey', 'altKey', 'metaKey', 'repeat']) {
    for (const withBeforeInput of [false, true]) {
      const f = fixture();
      await f.run();
      assert.equal(f.emit('keydown', {key: ' ', [modifier]: true}), false);
      if (withBeforeInput) assert.equal(f.emit('beforeinput', space), false);
      f.input.value = ' ';
      f.emit('input', space);
      assert.equal(f.input.value, ' ');
    }
  }
});

test('a shortcut with no edit does not suppress subsequent soft keyboard Space', async () => {
  for (const event of ['keyup', 'blur']) {
    const f = fixture();
    await f.run();
    f.emit('keydown', {key: ' ', ctrlKey: true});
    f.emit(event, {key: ' '});
    assert.equal(f.emit('beforeinput', {inputType: 'insertText', data: ' '}), true);
    assert.equal(f.input.value, '继续测试');
  }
});

test('IME selection, existing text and a dismissed suggestion leave spaces alone', async () => {
  for (const event of ['compositionstart', 'keydown', 'input']) {
    const f = fixture();
    await f.run();
    if (event === 'input') f.input.value = '已有草稿';
    f.emit(event, {key:'Escape'});
    assert.equal(f.emit('beforeinput', {inputType:'insertText', data:' '}), false);
    assert.equal(f.input.value, event === 'input' ? '已有草稿' : '');
  }
});

test('late results never move across threads or replace drafts', async () => {
  let finish;
  const f = fixture(() => new Promise(resolve => { finish = resolve; }));
  const pending = f.run();
  f.switchTo('b');
  finish({text:'旧会话'});
  await pending;
  assert.equal(f.prediction.text, '');
  const next = f.run();
  f.input.value = '新内容';
  f.emit('input');
  finish({text:'过期'});
  await next;
  assert.equal(f.prediction.text, '');
  assert.equal(f.input.value, '新内容');
});

test('settings cannot silently downgrade while account identity or capabilities change', () => {
  const {prediction} = fixture();
  assert.equal(prediction.options({}), undefined);
  assert.throws(() => prediction.options({optionsVersion: 1}), /账号或会话已变化/);
  assert.throws(() => prediction.options({optionsVersion: 2}), /不支持建议设置/);
  prediction.preferences = () => ({mode: 'custom', prompt: '短一些'});
  assert.throws(() => prediction.options({settingsKey: 'a'}), /不支持建议设置/);
  assert.equal(prediction.options({optionsVersion: 1, configurable: true, account: 'a'}).prompt, '短一些');
});

test('ready reads send only the location and one-use reference even on a configurable connection', async () => {
  let request;
  const {prediction, run} = fixture(async value => { request = value; return {text: '继续'}; });
  const context = prediction.context;
  prediction.context = () => ({...context(), path: 'sample', turn: 't', optionsVersion: 1,
    account: 'private', settingsKey: 'local', options: {prompt: 'private'}});
  prediction.clear();
  prediction.sync();
  await run();
  assert.deepEqual({...request}, {path: 'sample', turn: 't', token: 'first', generate: false});
});

test('only explicit generation spends quota and pending results never poll', async () => {
  const flags = [];
  const f = fixture(async ({generate}) => {
    flags.push(generate);
    return generate ? {pending: true} : {text: '继续'};
  });
  f.update('available');
  f.emit('focus');
  f.emit('blur');
  f.emit('focus');
  assert.equal(f.pendingTimers(), 0);
  assert.deepEqual(flags, []);
  await Promise.all([f.prediction.generate(), f.prediction.generate()]);
  f.update('pending');
  f.emit('focus');
  await f.prediction.generate();
  assert.equal(f.pendingTimers(), 0);
  f.update('ready', 'new');
  await f.run();
  assert.equal(f.prediction.text, '继续');
  f.document.dispatchEvent(new Event('bridge-logged-out'));
  assert.equal(f.prediction.text, '');
  assert.equal(f.prediction.cache.size, 0);
  assert.deepEqual(flags, [true, false]);
});

test('a direct result reuses the generation response through typing and the next sync', async () => {
  let resolve;
  const calls = [];
  const f = fixture(({generate}) => {
    calls.push(generate);
    return new Promise(done => { resolve = done; });
  });
  f.update('available');
  const request = f.prediction.generate();
  f.input.value = '已有草稿';
  f.emit('input');
  assert.equal(f.prediction.scope(false, true), null);
  let previews = 0;
  f.prediction.preview = () => { previews++; };
  resolve({text: '快速返回'});
  await request;
  assert.equal(f.input.value, '已有草稿');
  f.input.value = '';
  f.emit('input');
  assert.equal(previews, 0);
  assert.equal(f.input.placeholder, '快速返回');
  f.update('ready');
  assert.equal(f.pendingTimers(), 0);
  assert.equal(f.emit('keydown', {key: ' '}), true);
  assert.equal(f.input.value, '快速返回');
  assert.deepEqual(calls, [true]);
});

test('a late direct response cannot restore data after logout or override another turn', async () => {
  for (const logout of [false, true]) {
    let resolve;
    const f = fixture(() => new Promise(done => { resolve = done; }));
    f.update('available');
    const request = f.prediction.generate();
    if (logout) f.document.dispatchEvent(new Event('bridge-logged-out'));
    else f.update('available', 'next');
    resolve({text: '迟到'});
    await request;
    assert.equal(f.input.value, '');
    assert.equal(f.prediction.text, '');
    if (logout) assert.equal(f.prediction.cache.size, 0);
  }
});

test('Escape dismisses a passive suggestion across syncs but allows the next turn', async () => {
  const f = fixture();
  await f.run();
  f.emit('keydown', {key: 'Escape'});
  f.prediction.sync();
  f.emit('focus');
  assert.equal(f.pendingTimers(), 0);
  assert.equal(f.input.placeholder, '继续聊天');
  assert.equal(f.emit('beforeinput', {inputType: 'insertText', data: ' '}), false);
  f.switchTo('second');
  await f.run();
  assert.equal(f.input.placeholder, '继续测试');
  f.switchTo('a');
  assert.equal(f.prediction.text, '');
});

test('failed reads and ambiguous generation failures never replay on focus or layout', async () => {
  const flags = [];
  const f = fixture(async ({generate}) => {
    flags.push(generate);
    throw Error('offline');
  });
  await f.run();
  for (let i = 0; i < 3; i++) {
    f.emit('focus');
    f.prediction.sync();
  }
  assert.equal(f.pendingTimers(), 0);
  assert.deepEqual(flags, [false]);
  f.update('available', 'next');
  await f.prediction.generate();
  f.emit('blur');
  f.emit('focus');
  f.prediction.sync();
  assert.equal(f.pendingTimers(), 0);
  assert.deepEqual(flags, [false, true]);
  assert.equal(f.input.value, '');
});

test('voice input, offline drafts and read-only sessions retain control of the composer', async () => {
  for (const lock of ['voice', 'localCompose', 'readOnly', 'disabled']) {
    const f = fixture();
    await f.run();
    if (lock === 'voice') f.prediction.toolbar.voice = {active: true};
    else if (lock === 'localCompose') f.prediction.toolbar.localCompose = true;
    else f.input[lock] = true;
    assert.equal(f.emit('keydown', {key: ' '}), false);
    f.prediction.sync();
    assert.equal(f.input.value, '');
    assert.equal(f.input.placeholder, '继续聊天');
    assert.equal(f.pendingTimers(), 0);
  }
});

test('an IME key prevents its plain space beforeinput and input-only fallback', async () => {
  for (const props of [{keyCode: 229}, {isComposing: true}]) {
    const f = fixture();
    await f.run();
    f.emit('keydown', {key: 'Process', code: 'Space', ...props});
    const edit = {inputType: 'insertText', data: ' '};
    assert.equal(f.emit('beforeinput', edit), false);
    f.input.value = ' ';
    f.emit('input', edit);
    assert.equal(f.input.value, ' ');
  }
});

test('refocus, deleting typed text and returning to a session reuse one ready reference', async () => {
  let calls = 0;
  const f = fixture(async () => ({text: '建议' + ++calls}));
  await f.run();
  f.input.value = 'draft';
  f.emit('input');
  f.input.value = '';
  f.emit('input');
  f.emit('focus');
  assert.equal(f.input.placeholder, '建议1');
  f.switchTo('second');
  await f.run();
  assert.equal(f.input.placeholder, '建议2');
  f.switchTo('a');
  assert.equal(f.input.placeholder, '建议1');
  f.update('ready', 'replacement');
  await f.run();
  assert.equal(f.input.placeholder, '建议3');
  assert.equal(calls, 3);
});

test('native background cancels reads and refuses acceptance even with a visible document', async () => {
  let finish;
  const f = fixture(() => new Promise(resolve => { finish = resolve; }));
  const foreground = flag => {
    f.window.BridgeChatForeground = flag;
    f.window.dispatchEvent(new Event('bridge-chat-foreground'));
  };
  const pending = f.run();
  foreground(false);
  finish({text: 'stale'});
  await pending;
  assert.equal(f.prediction.text, '');
  assert.equal(f.pendingTimers(), 0);
  foreground(true);
  const active = f.run();
  finish({text: 'ready'});
  await active;
  f.window.BridgeChatForeground = false;
  assert.equal(f.emit('keydown', {key: ' '}), false);
  assert.equal(f.input.value, '');
  foreground(false);
  foreground(true);
  assert.equal(f.input.placeholder, 'ready');
  assert.equal(f.pendingTimers(), 0);
});

test('readiness changes invalidate late results within the same turn', async () => {
  let finish;
  const f = fixture(() => new Promise(resolve => { finish = resolve; }));
  const pending = f.run();
  f.update('available', 'other-connection');
  finish({text: 'not current'});
  await pending;
  assert.equal(f.prediction.text, '');
  assert.equal(f.input.value, '');
});

test('a retained old connector opens app management without requesting a sample or editing a draft', () => {
  let opened=0;
  const ui=fixture(() => assert.fail('must not sample on an old connector'));
  ui.update('unavailable','old');
  ui.prediction.scope=()=>({status:'unavailable',token:'old',manageUpdate(){opened++;}});
  ui.prediction.notify=()=>{};
  ui.prediction.openSettings=()=>assert.fail('old connector is not a model setting');
  ui.prediction.actionToken='old';
  ui.prediction.activate();
  assert.equal(opened,1);
  assert.equal(ui.input.value,'');
  assert.equal(ui.pendingTimers(),0);
});
