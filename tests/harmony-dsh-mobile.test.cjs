'use strict';
const test = require('node:test'), assert = require('node:assert/strict'), fs = require('node:fs'), vm = require('node:vm'), crypto = require('node:crypto');
const { stripTypeScriptTypes } = require('node:module');
function fixture() {
  const values = new Map(), secrets = new Map();
  const alias = row => new TextDecoder().decode(row.get('alias'));
  const context = vm.createContext({ Uint8Array, Map, util: { generateRandomUUID: crypto.randomUUID,
    TextEncoder: class { encodeInto(value) { return new TextEncoder().encode(value); } }, TextDecoder: { create: () => ({ decodeToString: value => new TextDecoder().decode(value) }) } },
    url: { URL: { parseURL: value => new URL(value) } },
    preferences: { getPreferences: async () => ({ getSync: (key, fallback) => values.get(key) ?? fallback, putSync: (key, value) => values.set(key, value), flush: async () => {} }) },
    asset: { Tag: { ALIAS: 'alias', SECRET: 'secret', ACCESSIBILITY: 'access', RETURN_TYPE: 'return' }, Accessibility: { DEVICE_UNLOCKED: 'unlocked' }, ReturnType: { ALL: 'all' },
      add: async row => secrets.set(alias(row), row), query: async row => secrets.has(alias(row)) ? [secrets.get(alias(row))] : [], remove: async row => secrets.delete(alias(row)) }
  });
  for (const name of ['GatewayUrl', 'DshMobile']) {
    const code = fs.readFileSync('mobile/harmony/entry/src/main/ets/services/' + name + '.ets', 'utf8').replace(/^import .*;\r?\n/gm, '').replaceAll('export ', '');
    vm.runInContext(stripTypeScriptTypes(code), context);
  }
  vm.runInContext('globalThis.rules=DshMobileUrl;globalThis.Store=DshMobileStore;', context);
  return { rules: context.rules, store: new context.Store(), values, secrets };
}
test('DSH retains credential-bearing routes but only exposes the safe origin', () => {
  const { rules } = fixture();
  for (const base of ['https://dsh.example', 'http://192.168.1.10:3000', 'http://[fd00::1]:9000', 'http://[fe80::1]:9000']) {
    const address = base + '/mobile/%E8%AF%9D?token=secret%2Bkey#route';
    assert.equal(rules.connection(' ' + address + ' '), address);
    assert.equal(rules.display(address), base);
    assert.equal(rules.sameOrigin(base + '/new?x=1', address), true);
  }
  assert.equal(rules.sameOrigin('https://dsh.example:443/next', 'https://dsh.example/chat'), true);
});
test('DSH rejects untrusted schemes, credentials in authority, public cleartext and invalid ports', () => {
  const { rules } = fixture();
  for (const address of ['javascript:alert(1)', 'file:///data/private', 'http://public.example', 'https://user:secret@host', 'https://host:0', 'https://host:65536', 'https://host/\\evil', 'https://ho\nst', 'http://[2001:db8::1]/', 'https://host/' + 'a'.repeat(8192)]) {
    assert.throws(() => rules.connection(address), address.slice(0, 100));
  }
  for (const target of ['https://other.example', 'http://dsh.example', 'https://dsh.example:444']) assert.equal(rules.sameOrigin(target, 'https://dsh.example'), false);
});
test('DSH saves URLs in Asset Store, preserves aliases on reopen and removes only the selected connection', async () => {
  const f = fixture(); await f.store.init({});
  const one = await f.store.save('https://dsh.example/mobile?token=private-one'), two = await f.store.save('https://dsh.example/mobile?token=private-two');
  await f.store.rename(one.id, 'Office DSH'); await f.store.connected(one.id);
  assert.equal((await f.store.save('https://dsh.example/mobile?token=private-one')).id, one.id);
  assert.equal(f.store.list().length, 2); assert.equal(f.store.list()[0].name, 'Office DSH'); assert(f.store.list()[0].recent > 0);
  assert.equal(JSON.stringify([...f.values]).includes('private-one'), false);
  assert.equal(JSON.stringify([...f.values]).includes('/mobile'), false);
  assert.equal([...f.secrets.values()].every(row => row.get('access') === 'unlocked'), true);
  await f.store.remove(one.id); await assert.rejects(f.store.load(one.id));
  assert.equal(await f.store.load(two.id), 'https://dsh.example/mobile?token=private-two'); assert.equal(f.store.list().length, 1);
});
