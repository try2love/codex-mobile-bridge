'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const {webcrypto} = require('node:crypto');
const {readFileSync} = require('node:fs');
const {runInNewContext} = require('node:vm');

const source = readFileSync(require.resolve('../web/shared/device-proof.js'), 'utf8');
const origin = 'https://bridge.test:9443';
const initial = {version:1, instance:'a'.repeat(32), clock:1700000000};

// Exercise the production signer with real non-exportable WebCrypto keys.
// Only the browser storage and transport are replaced.
function browser() {
  let pair, challenge = initial;
  const sent = [];
  const db = {
    close(){},
    transaction(){
      const tx = {objectStore:() => ({
        get(){
          const op = {};
          queueMicrotask(() => { op.result = pair; op.onsuccess(); tx.oncomplete(); });
          return op;
        },
        add(value){ assert.equal(pair, undefined); pair = value; }
      })};
      return tx;
    }
  };
  const indexedDB = {open(){
    const request = {result:db};
    queueMicrotask(() => request.onsuccess());
    return request;
  }};
  async function fetch(input, options) {
    if (input === '/api/auth') {
      assert.equal(options.credentials, 'omit');
      return Response.json({deviceProof:challenge});
    }
    const request = new Request(input, options);
    sent.push(request);
    const proof = request.headers.get('X-CMB-Device');
    if (!proof) return new Response(null);
    assert.equal(request.mode, 'same-origin');
    assert.equal(request.referrer, origin + '/');
    assert.equal(request.referrerPolicy, 'strict-origin');
    assert.equal(request.redirect, 'error');
    const stamp = Number(proof.split('.')[2]);
    const headers = {'X-CMB-Clock':String(challenge.clock), 'X-CMB-Instance':challenge.instance};
    return new Response(null, {headers, status:Math.abs(stamp - challenge.clock) > 60 ? 401 : 200});
  }
  function page() {
    const window = {indexedDB, isSecureContext:true, fetch};
    runInNewContext(source, {window, indexedDB, location:new URL(origin), navigator:{},
      Request, Headers, URL, btoa, crypto:webcrypto, TextEncoder});
    return window;
  }
  return {page, sent, change:next => {challenge = next;}, privateKey:() => pair.privateKey};
}

async function verify(proof, method, path, challenge = initial) {
  const [version, point, stamp, nonce, signature] = proof.split('.');
  assert.equal(version, 'v1');
  assert.equal(Buffer.from(nonce, 'base64url').length, 16);
  const key = await webcrypto.subtle.importKey('raw', Buffer.from(point, 'base64url'),
    {name:'ECDSA', namedCurve:'P-256'}, false, ['verify']);
  const message = ['cmb-device-v1', challenge.instance, origin, method, path, stamp, nonce].join('\n');
  assert.ok(await webcrypto.subtle.verify({name:'ECDSA', hash:'SHA-256'}, key,
    Buffer.from(signature, 'base64url'), new TextEncoder().encode(message)));
  return {nonce, point};
}

const start = page => page.BridgeDevice.authenticate({deviceProof:initial, authStatus:'anonymous'},
  () => assert.fail('An anonymous page should not attempt session recovery'));

test('HTTPS pages keep a non-exportable key, sign exact paths and leave other origins alone', async () => {
  const browserState = browser(), page = browserState.page(), next = browserState.page();
  await start(page);
  await start(next);
  assert.equal(browserState.privateKey().extractable, false);
  const path = '/api/fixture?name=%E6%B5%8B&n=4';
  await page.fetch(origin + path, {method:'POST', body:'one'});
  await next.fetch(origin + path);
  await page.fetch('https://other.test/api/fixture');
  await next.fetch(origin + '/asset.js');
  const proofs = browserState.sent.map(r => r.headers.get('X-CMB-Device'));
  const first = await verify(proofs[0], 'POST', path), second = await verify(proofs[1], 'GET', path);
  assert.equal(first.point, second.point);
  assert.notEqual(first.nonce, second.nonce);
  assert.deepEqual(proofs.slice(2), [null, null]);
  const socket = new URL('wss://bridge.test:9443/api/stream?x=1');
  const protocols = await page.BridgeDevice.protocols(socket, ['bridge', 'csrf']);
  assert.equal(protocols.length, 3);
  assert.ok(protocols[2].startsWith('cmbproof.'));
  assert.equal((await verify(protocols[2].slice(9), 'GET', '/api/stream?x=1')).point, first.point);
  await assert.rejects(page.BridgeDevice.protocols(new URL('wss://other.test/api/stream'), []));
});

test('clock and instance changes refresh safe reads without replaying a write', async () => {
  const state = browser(), page = state.page();
  await start(page);
  const updated = {...initial, clock:initial.clock + 600, instance:'b'.repeat(32)};
  state.change(updated);
  assert.equal((await page.fetch(origin + '/api/data')).status, 200);
  assert.equal(state.sent.length, 2);
  await verify(state.sent[1].headers.get('X-CMB-Device'), 'GET', '/api/data', updated);
  state.change(initial);
  assert.equal((await page.fetch(origin + '/api/logout', {method:'POST', body:'{}'})).status, 401);
  assert.equal(state.sent.length, 3);
  assert.equal((await page.fetch(origin + '/api/data')).status, 200);
  assert.equal(state.sent.length, 4);
  await verify(state.sent[3].headers.get('X-CMB-Device'), 'GET', '/api/data');
});
