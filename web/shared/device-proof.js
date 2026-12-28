// The page signs fetch and WebSocket requests. A same-origin worker covers
// browser-managed images, media and downloads that cannot set their own headers.
;(() => {
  'use strict';
  const worker = typeof ServiceWorkerGlobalScope !== 'undefined' && self instanceof ServiceWorkerGlobalScope;
  if (!worker && typeof window === 'undefined') return;
  let credentials, challenge, network, registration;
  const encoded = bytes => btoa(String.fromCharCode(...new Uint8Array(bytes)))
    .replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');

  async function device() {
    const db = await new Promise((resolve, reject) => {
      const open = indexedDB.open('bridge-device', 1);
      open.onupgradeneeded = () => open.result.createObjectStore('keys');
      open.onsuccess = () => resolve(open.result);
      open.onerror = () => reject(open.error);
    });
    // Two tabs logging in together must settle on the same non-exportable key.
    try {
      const read = candidate => new Promise((resolve, reject) => {
        const tx = db.transaction('keys', candidate ? 'readwrite' : 'readonly');
        const store = tx.objectStore('keys');
        const get = store.get('p256');
        get.onsuccess = () => { if (candidate && !get.result) store.add(candidate, 'p256'); };
        tx.oncomplete = () => resolve(get.result || candidate);
        tx.onabort = () => reject(tx.error);
      });
      const pair = await read() || await read(await crypto.subtle.generateKey(
        {name:'ECDSA', namedCurve:'P-256'}, false, ['sign', 'verify']));
      return {key:pair.privateKey, public:encoded(await crypto.subtle.exportKey('raw', pair.publicKey))};
    } finally { db.close(); }
  }

  function use(value) {
    if (value?.version !== 1 || !/^[a-f0-9]{32}$/.test(value.instance) || !Number.isSafeInteger(value.clock)) {
      throw Error('无效的设备验证请求');
    }
    challenge = {instance:value.instance, offset:value.clock - Math.floor(Date.now()/1000)};
  }

  async function sign(url, method) {
    const {key, public:point} = await (credentials ||= device());
    const stamp = Math.floor(Date.now()/1000) + challenge.offset;
    const nonce = encoded(crypto.getRandomValues(new Uint8Array(16)));
    const message = ['cmb-device-v1', challenge.instance, location.origin, method,
      url.pathname + url.search, stamp, nonce].join('\n');
    const signature = await crypto.subtle.sign({name:'ECDSA', hash:'SHA-256'}, key, new TextEncoder().encode(message));
    return ['v1', point, stamp, nonce, encoded(signature)].join('.');
  }

  async function refresh() {
    const response = await network('/api/auth', {credentials:'omit', redirect:'error', cache:'no-store'});
    if (!response.ok) throw Error('无法验证网关');
    use((await response.json()).deviceProof);
  }

  async function send(request) {
    const url = new URL(request.url);
    if (!challenge) await refresh();
    const headers = new Headers(request.headers);
    headers.set('X-CMB-Device', await sign(url, request.method));
    // Browser-created no-cors requests filter custom headers. Restrict the
    // signed request to this exact origin and reject all redirects.
    // WebKit otherwise serializes Origin as null on same-origin POST under
    // the page's no-referrer policy. Only send the bare origin to this host.
    const options = {headers, mode:'same-origin', redirect:'error', cache:'no-store',
      referrer:location.origin + '/', referrerPolicy:'strict-origin'};
    const response = await network(request, options);
    const epoch = response.headers.get('X-CMB-Instance');
    const clock = Number(response.headers.get('X-CMB-Clock'));
    const now = Math.floor(Date.now()/1000) + challenge.offset;
    if (epoch && (epoch !== challenge.instance || (clock && Math.abs(clock - now) > 30))) {
      await refresh();
      if (request.method === 'GET' && (response.status === 401 || url.pathname === '/api/auth')) {
        headers.set('X-CMB-Device', await sign(url, 'GET'));
        return network(request, options);
      }
    }
    return response;
  }

  if (worker) {
    network = self.fetch.bind(self);
    self.addEventListener('install', event => event.waitUntil(self.skipWaiting()));
    self.addEventListener('activate', event => event.waitUntil(self.clients.claim()));
    self.addEventListener('fetch', event => {
      const request = event.request, url = new URL(request.url);
      if (url.origin !== location.origin || request.headers.has('X-CMB-Device') ||
          request.credentials === 'omit' || request.headers.get('Sec-Fetch-Site') === 'cross-site') return;
      if ((request.method === 'GET' && url.pathname.startsWith('/api/') && url.pathname !== '/api/auth')
          || url.pathname === '/harness' || url.pathname.startsWith('/harness/')) event.respondWith(send(request));
    });
    return;
  }

  async function start(value) {
    use(value);
    if (!network) {
      if (!window.isSecureContext || !crypto.subtle || !window.indexedDB) throw Error('请在安全浏览器中打开 HTTPS 地址');
      await (credentials ||= device());
      if (network) return;
      network = window.fetch.bind(window);
      window.fetch = (input, init) => {
        const url = new URL(input instanceof Request ? input.url : input, location.href);
        if (url.origin !== location.origin || !url.pathname.startsWith('/api/')) return network(input, init);
        return send(new Request(input, init));
      };
      if (navigator.serviceWorker) {
        registration = navigator.serviceWorker.register('/device-worker.js', {updateViaCache:'none'})
          .then(() => navigator.serviceWorker.ready).catch(() => null);
      }
      window.BridgeDevice.protocols = async (url, protocols) => {
        if (url.protocol !== 'wss:' || url.host !== location.host) throw Error('连接地址不匹配');
        return [...protocols, 'cmbproof.' + await sign(url, 'GET')];
      };
    }
  }

  window.BridgeDevice = {
    async authenticate(data, read) {
      if (!data.deviceProof || location.protocol !== 'https:' || window.BridgeCloudWeb || window.BridgeSharedRelay) return data;
      const previous = challenge?.instance;
      await start(data.deviceProof);
      if (!data.authenticated && previous !== challenge.instance && data.authStatus !== 'anonymous') data = await read();
      if (registration && data.authenticated) {
        await Promise.race([registration, new Promise(resolve => setTimeout(resolve, 1200))]);
      }
      return data;
    }
  };
})();
