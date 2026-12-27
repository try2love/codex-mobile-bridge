const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

function fixture(request = async () => ({text: '继续测试'})) {
  const document = new EventTarget();
  const timers = new Map();
  const source = fs.readFileSync('web/features/chat/composer-toolbar.js', 'utf8');
  const Prediction = vm.runInNewContext(source + '\nComposerPrediction', {
    document, AbortController, Event,
    setTimeout(fn) { timers.set(fn, fn); return fn; },
    clearTimeout(fn) { timers.delete(fn); },
  });
  let key = 'a';
  const input = Object.assign(new EventTarget(), {value: '', setSelectionRange(end) { this.end = end; }});
  const toolbar = {input, syncPlaceholder() { input.placeholder = prediction.text || '继续聊天'; }};
  const prediction = new Prediction(toolbar, () => key && {key}, request);
  prediction.sync();
  return {
    input, prediction, document,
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

test('pending suggestions stop on completion and clear on logout', async () => {
  let calls = 0;
  const f = fixture(async () => ++calls === 1 ? {pending:true} : {text:'继续'});
  await f.run();
  await f.run();
  assert.equal(f.prediction.text, '继续');
  f.document.dispatchEvent(new Event('bridge-logged-out'));
  assert.equal(f.prediction.text, '');
});

test('passive reads do not generate, focus requests once, and polling only reads', async () => {
  const flags = [];
  const f = fixture(async scope => {
    flags.push(scope.generate);
    return flags.length === 2 ? {pending:true} : {};
  });
  let focused = false;
  f.prediction.context = () => ({key:'thread', generate:focused});
  f.prediction.sync();
  await f.run();
  focused = true;
  f.emit('focus');
  await f.run();
  await f.run();
  assert.deepEqual(flags, [false, true, false]);
});

test('Escape dismisses a passive suggestion across syncs but allows the next turn', async () => {
  let focused = false, turn = 'first';
  const calls = [];
  const f = fixture(async scope => {
    calls.push(scope.generate);
    return {text: scope.key === 'first' ? '已取消' : '新建议'};
  });
  f.prediction.context = () => ({key: turn, generate: focused});
  f.prediction.sync();
  await f.run();
  assert.equal(f.input.placeholder, '已取消');
  focused = true;
  f.emit('focus');
  f.emit('keydown', {key: 'Escape'});
  f.prediction.sync();
  f.emit('focus');
  assert.equal(f.pendingTimers(), 0);
  assert.equal(f.input.placeholder, '继续聊天');
  assert.equal(f.emit('beforeinput', {inputType: 'insertText', data: ' '}), false);
  turn = 'second';
  f.prediction.sync();
  await f.run();
  assert.equal(f.input.placeholder, '新建议');
  assert.deepEqual(calls, [false, true]);
});

test('refocus can generate when focus was lost before the debounce expired', async () => {
  let focused = true;
  const calls = [];
  const f = fixture(async scope => {
    calls.push(scope.generate);
    return scope.generate ? {text: '继续'} : {};
  });
  f.prediction.context = () => ({key: 'turn', generate: focused});
  f.emit('focus');
  focused = false;
  f.emit('blur');
  await f.run();
  assert.deepEqual(calls, [false]);
  focused = true;
  f.emit('focus');
  assert.equal(f.pendingTimers(), 1);
  await f.run();
  assert.equal(f.input.placeholder, '继续');
  assert.deepEqual(calls, [false, true]);
});
