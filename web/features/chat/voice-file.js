'use strict';

// A native confirmation opens exactly one transfer. Never put a personal
// file, recording, transcript or arbitrary URL in a request to the gateway.
function voiceFileProgress(phase, ratio) {
  const t = BridgeI18n.t;
  if (phase === 'direct') return t('正在用手机下载…');
  if (phase === 'verify') return t('正在校验并安装…');
  const percent = Math.round(Math.max(0, Math.min(1, ratio)) * 100);
  return t(phase === 'gateway' ? '网关下载中 {percent}%' : '正在传到本机 {percent}%').replace('{percent}',percent);
}

function openVoiceFile(op, options, {current, progress, details, finish}) {
  const device = window.BridgeVoiceDevice;
  const {source, ...args} = options;
  const gateway = op === 'acquire';
  const smart = op === 'import';
  let base = options.base;
  const fetchPack = (offset, signal) => base === 'reference'
    ? readerSource({...source,offset},signal,live)
    : api('/api/mobile/voice-pack',{base,offset},signal,live,true,undefined,{optional:true});
  let closed = false, active, timeout, retry, wake, job, size, expected = 0;
  const live = () => !closed && current();
  const wait = delay => new Promise(resolve => {
    wake = resolve;
    retry = setTimeout(resolve, delay);
  });

  function cancel() {
    if (closed) return;
    closed = true;
    clearTimeout(timeout);
    clearTimeout(retry);
    wake?.();
    active?.abort();
    job?.cancel();
  }

  function complete(kind, value) {
    if (!live()) return cancel();
    if (kind === 'result' || kind === 'error') job = null;
    cancel();
    finish(kind, value);
  }

  async function reply(payload) {
    while (live() && document.hidden) await wait(350);
    if (!live()) return cancel();
    let accepted = false;
    try { accepted = job?.reply(payload); } catch {}
    if (!accepted) return complete('refused');
    // The final part may require several minutes to unpack on a slow device.
    timeout = setTimeout(() => complete('refused'), 900000);
  }

  async function transfer(offset) {
    if (!gateway || offset !== expected) return complete('refused');
    const deadline = Date.now() + 600000;
    let failures = 0, previous = 0, since = Date.now();
    while (live() && Date.now() < deadline) {
      if (document.hidden) { await wait(350); continue; }
      const request = active = new AbortController();
      const timer = setTimeout(() => request.abort(), 16000);
      let part;
      try {
        part = await fetchPack(offset,request.signal);
        failures = 0;
      } catch (error) {
        if (!live()) return cancel();
        if (error?.status === 401 || error?.status === 403) return complete('refused');
        if (error?.status === 400 || error?.status === 404 || ++failures > 2) break;
        await wait(failures * 500);
        continue;
      } finally { clearTimeout(timer); }
      if (!live()) return cancel();
      if (part?.state === 'preparing' && Number.isSafeInteger(part.downloaded) && part.size > 0) {
        if (previous !== part.downloaded) { previous = part.downloaded; since = Date.now(); }
        if (Date.now() - since > 70000) break;
        progress('gateway', part.downloaded / part.size);
        await wait(700);
        continue;
      }
      if (part?.state !== 'ready' || part.offset !== offset || typeof part.data !== 'string' ||
          !Number.isSafeInteger(part.size) || part.size <= offset || part.size > 180 * 1024 * 1024 ||
          (size && part.size !== size) || !part.data.length || part.data.length > 524288) break;
      size = part.size;
      expected += Math.min(384 * 1024, size - offset);
      progress(expected === size ? 'verify' : 'device', expected / size);
      return reply({data:part.data, offset, size});
    }
    if (!live()) return cancel();
    if (base === 'reference') return complete('refused');
    progress('direct');
    return reply({direct:true});
  }

  function receive(kind, raw) {
    if (!live()) return cancel();
    clearTimeout(timeout);
    if (kind !== 'next') return complete(kind,raw);
    let state;
    try { state = JSON.parse(raw); } catch {}
    if (smart && state?.state === 'details') {
      return details(state.wave === true, value => {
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
      if (!state.offset) progress('gateway',0);
      return void transfer(state.offset).catch(()=>complete('refused'));
    }
    complete('refused');
  }

  try { job = device?.start(op,{...args,gateway,smart},receive); } catch {}
  return job && {cancel};
}

function readerSource(body,signal,live) {
  return api('/api/mobile/voice-source',body,signal,live,true,undefined,{optional:true});
}
