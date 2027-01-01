'use strict';

// A download belongs to one authenticated view, not to its picker. File
// pickers and exports remain modal. Keep only the last progress, never audio.
const ReaderDownload = (() => {
  let task;
  const current = owner => owner && owner === window.BridgeChatSyncCache?.owner;
  function clear() {
    const previous = task;
    task = null;
    clearTimeout(previous?.timer);
    previous?.job?.cancel();
  }
  function get(owner) {
    if (task && !current(task.owner)) clear();
    return task?.owner === owner ? task : null;
  }
  function start(owner, selection, library) {
    if (!current(owner) || get(owner)) return;
    const item = task = {owner,selection,last:['confirm'],cancel() { if (item === task) clear(); }};
    const live = () => get(owner) === item && !item.result;
    function progress(...values) {
      if (!live()) return;
      item.last = values;
      item.listener?.progress(...values);
    }
    function finish(kind, value) {
      if (!live()) return;
      clearTimeout(item.timer);
      item.job = null;
      item.result = [kind,value];
      item.listener?.finish(...item.result);
    }
    const options = {...selection.args};
    const route = window.BridgeVoiceDevice?.backgroundVoice && window.BridgeVoiceRoute?.();
    if (route) {
      const {source,retryPack} = options;
      options.background = JSON.stringify({...route,csrf,retry:!!retryPack,
        source:source && {ticket:source.ticket,id:source.id}});
    }
    item.job = openVoiceFile('acquire',options,{current:live,library,progress,finish});
    if (!item.job) { clear(); return; }
    if (route) {
      item.poll = async () => {
        if (!live() || !item.listener || item.polling || document.hidden ||
            window.BridgeChatForeground === false || document.hasFocus?.() === false) return;
        clearTimeout(item.timer);
        item.polling = true;
        try {
          const transfer = (await library()).transfer;
          if (transfer?.phase) progress(transfer.phase,transfer.base,transfer.received,transfer.total);
        } catch {} finally {
          item.polling = false;
          if (live() && item.listener) item.timer = setTimeout(item.poll,800);
        }
      };
    }
    return item;
  }
  function watch(item,listener,signal) {
    item.listener = listener;
    signal.addEventListener('abort',()=>{
      if (item.listener === listener) {
        clearTimeout(item.timer);
        item.listener = null;
      }
    },{once:true});
    if (item.result) return listener.finish(...item.result);
    listener.progress(...item.last);
    if (item.poll) {
      for (const name of ['focus','bridge-chat-foreground','pageshow'])
        window.addEventListener(name,item.poll,{signal});
      document.addEventListener('visibilitychange',item.poll,{signal});
      void item.poll();
    }
  }
  function background() {
    if (task && (document.hidden || window.BridgeChatForeground === false)) task.quiet = true;
  }
  document.addEventListener('visibilitychange',background);
  window.addEventListener('bridge-chat-foreground',background);
  window.addEventListener('pagehide',clear);
  return {get,start,watch};
})();

// A native confirmation opens exactly one transfer. Never put a personal
// file, recording, transcript or arbitrary URL in a request to the gateway.
function openVoiceFile(op, options, {current, progress, details, finish, library}) {
  const device = window.BridgeVoiceDevice;
  const {source, retryPack, ...args} = options;
  const gateway = op === 'acquire';
  const smart = op === 'import';
  let base = options.base, retryFailed = retryPack;
  let closed = false, active, timeout, retry, wake, job, monitor, size, expected = 0;
  const live = () => !closed && current();
  const wait = delay => new Promise(resolve => {
    wake = resolve;
    retry = setTimeout(resolve, delay);
  });

  // A notification shade or native dialog can unfocus a still-visible WebView.
  // Both the next chunk and cancellation require the original foreground page.
  const focused = () => !document.hidden && window.BridgeChatForeground !== false && document.hasFocus?.() !== false;
  function foreground(cleanup = false) {
    if (focused()) return Promise.resolve();
    return new Promise(resolve => {
      const events = new AbortController();
      function resume() {
        if (!focused() && (cleanup || !closed)) return;
        events.abort();
        resolve();
      }
      wake = resume;
      for (const event of ['focus','bridge-chat-foreground']) window.addEventListener(event,resume,{signal:events.signal});
      document.addEventListener('visibilitychange',resume,{signal:events.signal});
    });
  }

  function cancel() {
    if (closed) return;
    closed = true;
    clearTimeout(timeout);
    clearTimeout(retry);
    clearTimeout(monitor);
    wake?.();
    active?.abort();
    if (job && !focused()) {
      // The native bridge retains the pending id until cancellation is accepted.
      void foreground(true).then(() => job.cancel());
    } else job?.cancel();
  }

  function complete(kind, value) {
    if (!live()) return cancel();
    if (kind === 'result' || kind === 'error') job = null;
    cancel();
    finish(kind, value);
  }

  function fail(state) {
    complete('refused',JSON.stringify({state}));
  }

  async function reply(payload) {
    if (!focused()) await foreground();
    if (!live()) return cancel();
    let accepted = false;
    try { accepted = job?.reply(payload); } catch {}
    if (!accepted) return fail('interrupted');
    // The final part may require several minutes to unpack on a slow device.
    timeout = setTimeout(() => fail('interrupted'), 900000);
  }

  // Read the existing native counter only during a phone-side download.
  function watchDirect() {
    if (!library) return;
    const id = base;
    const tick = async () => {
      if (!live() || id !== base) return;
      if (focused()) {
        let data;
        try { data = await library(); } catch {}
        if (!live() || id !== base) return;
        const total = data?.bases?.find(item=>item.id === id)?.bytes;
        if (total && data.installing === id) {
          progress(data.downloaded === total ? 'verify' : 'direct',id,data.downloaded,total);
        }
      }
      monitor = setTimeout(tick,1000);
    };
    monitor = setTimeout(tick,800);
  }

  async function transfer(offset) {
    if (!gateway || offset !== expected) return fail('mismatch');
    const reference = base === 'reference';
    const started = Date.now();
    let failures = 0, previous = 0, since = Date.now();
    while (live()) {
      if (!focused()) {
        await foreground();
        since = Date.now();
        continue;
      }
      // The phone discards an untouched inbox after ten minutes.
      if (Date.now() - started >= 600000) return fail('interrupted');
      const request = active = new AbortController();
      const timer = setTimeout(() => request.abort(), 16000);
      let part;
      const pack = {base,offset};
      if (retryFailed && !offset && !reference) pack.retry = true;
      retryFailed = false;
      try {
        part = reference ? await readerSource({...source,offset},request.signal,live)
          : await api('/api/mobile/voice-pack',pack,request.signal,live,true,undefined,{optional:true});
      } catch (error) {
        if (!live()) return cancel();
        if (error?.status === 401 || error?.status === 403) return fail('auth');
        if (error?.status === 400 || error?.status === 404) {
          if (pack.retry && error.status === 400) continue; // Older gateway.
          if (offset || reference) return fail('interrupted');
          break;
        }
      } finally { clearTimeout(timer); }
      if (!live()) return cancel();
      if (part?.state === 'preparing' && Number.isSafeInteger(part.downloaded) && part.size > 0) {
        failures = 0;
        if (previous !== part.downloaded) { previous = part.downloaded; since = Date.now(); }
        if (Date.now() - since > 70000) break;
        progress('gateway',base,part.downloaded,part.size);
        await wait(700);
        continue;
      }
      if (!part || part.state === 'busy' || part.state === 'failed') {
        if (part?.state === 'failed' && !reference && !offset) break;
        if (++failures <= 2) {
          progress('retrying',base,offset,size);
          await wait(failures * 500);
          continue;
        }
        // The native inbox still expects this offset. Resume only this read,
        // without rechecking a user gesture or replaying the install.
        await new Promise(resolve => {
          wake = resolve;
          progress(part?.state === 'busy' ? 'busy' : 'paused',base,offset,size,resolve);
        });
        failures = 0;
        since = Date.now();
        continue;
      }
      if (reference && part.state === 'expired') return fail('catalog');
      if (reference && ['missing','limited'].includes(part.state)) return fail(part.state);
      if (part.state !== 'ready' || part.offset !== offset || typeof part.data !== 'string' ||
          !Number.isSafeInteger(part.size) || part.size <= offset || part.size > 180 * 1024 * 1024 ||
          (size && part.size !== size) || !part.data.length || part.data.length > 524288) return fail('mismatch');
      size = part.size;
      expected += Math.min(384 * 1024, size - offset);
      progress(expected === size ? 'verify' : 'device',base,expected,size);
      return reply({data:part.data,offset,size});
    }
    if (!live()) return cancel();
    if (reference || offset) return fail('interrupted');
    progress('direct',base);
    await reply({direct:true});
    if (live()) watchDirect();
  }

  function receive(kind, raw) {
    if (!live()) return cancel();
    clearTimeout(timeout);
    clearTimeout(monitor);
    if (kind !== 'next') return complete(kind,raw);
    let state;
    try { state = JSON.parse(raw); } catch {}
    if (smart && state?.state === 'details') {
      return details(state, value => {
        if (value) return reply(value);
        job?.cancel();
        complete('result','{"state":"cancelled"}');
      });
    }
    if (gateway && state?.state === 'transfer') {
      if (state.base && state.base !== base) {
        base = state.base;
        expected = 0;
        size = 0;
      }
      if (!state.offset) progress(base === 'reference' ? 'reference' : 'gateway',base);
      return void transfer(state.offset).catch(()=>fail('interrupted'));
    }
    fail('interrupted');
  }

  try { job = device?.start(op,{...args,gateway,smart},receive); } catch {}
  return job && {cancel};
}

function readerSource(body,signal,live) {
  return api('/api/mobile/voice-source',body,signal,live,true,undefined,{optional:true});
}
