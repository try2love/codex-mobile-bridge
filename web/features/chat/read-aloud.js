'use strict';

// Work with the original answer, not the activity tree, tool cards, or rendered controls.
const ReadAloudText = (() => {
  function paragraphs(markdown) {
    const output = [];
    let fence, diff = false;
    const lines = String(markdown || '').split(/\r?\n/);
    let table = false;
    for (let i = 0; i < lines.length; i++) {
      let line = lines[i];
      const mark = line.match(/^ *(?:> *)*([\x60~]{3,})/);
      if (fence) {
        if (mark && mark[1][0] === fence[0] && mark[1].length >= fence.length) fence = null;
        continue;
      }
      if (mark) { fence = mark[1]; continue; }
      if (!line.trim()) { diff = table = false; continue; }
      if (line.includes('|') && /^[ \t|:-]+$/.test(lines[i + 1] || '') && lines[i + 1].includes('|')) table = true;
      if (!line.includes('|')) table = false;
      if (table) continue;
      if (/^(?:diff --git |@@ [+-]|\*\*\* (?:Begin Patch|Update File)|--- (?:a\/|\/dev\/))/.test(line)) diff = true;
      if (diff || /^(?: {4}|\t)|^\s*\$ |^\s*\|.*\|\s*$/.test(line) || /\|.+\|/.test(line)) continue;
      line = line.replace(/!\[([^\[\]]*)\]\([^)]*\)/g, '')
        .replace(/\[([^\[\]]*)\]\((?:[^()]|\([^()]*\))*\)/g, '$1')
        .replace(/(?:https?|file|codex):\/\/[^\s<>，。；！？]+/gi, '')
        .replace(/<[^<>]{1,140}>/g, '')
        .replace(/^\s*(?:>{1,3}\s*|#{1,6}\s+|[-*+]\s+(?:\[[ xX]\]\s*)?)+/, '')
        .replace(/\x60([^\x60]*)\x60/g, (_, code) => code.length > 64 ? '' : code)
        .replace(/\*\*|__|~~|[*\x60]/g, '')
        .replace(/\s+/g, ' ').trim();
      if (/[\p{L}\p{N}]/u.test(line)) output.push(line);
    }
    return output;
  }

  // Small units make pause, skips and rate changes predictable even for engines without seeking.
  function split(text) {
    const parts = [];
    for (const line of paragraphs(text)) {
      const sentences = line.replace(/\.(?=\s|$)/g, '.\n').match(/[^。！？!?\n]+[。！？!?]*/gu) || [];
      for (const sentence of sentences) {
        const chinese = /[\u3400-\u9fff]/.test(sentence);
        const chars = Array.from(sentence.trim());
        const limit = chinese ? 38 : 114;
        for (let start = 0; start < chars.length;) {
          let end = Math.min(start + limit, chars.length);
          // A natural first breath keeps latency down on long, comma-heavy answers.
          const min = chinese ? 12 : 48;
          let pause = start + min - 1;
          while (pause < end && !/^(?:[，；]|[,;](?=\s))/.test(chars[pause] + (chars[pause + 1] || ''))) pause++;
          if (pause < end) end = pause + 1;
          else if (chars.length > end) {
            let pos = end - 1;
            while (pos >= start && !/[\s.,，;；:：、]/.test(chars[pos])) pos--;
            if (pos > start + limit / 3) end = pos + 1;
          }
          const value = chars.slice(start, end).join('').trim();
          start = end;
          if (!value) continue;
          parts.push(phrase(value));
        }
      }
    }
    return parts;
  }

  function phrase(text) {
    const seconds = Array.from(text).reduce((sum, c) => sum + (c.charCodeAt(0) > 255 ? .23 : .075), 0);
    return {text, seconds:Math.max(.6, seconds)};
  }

  return {split};
})();

// This reader has no gateway, microphone or downloadable speech dependencies.
const BridgeReadAloud = (() => {
  const t = label => typeof BridgeI18n !== 'undefined' ? BridgeI18n.t(label) : label;
  const rates = [.75, 1, 1.25, 1.5, 1.75, 2];
  const get = key => { try { return localStorage.getItem('bridge-reading:' + key); } catch { return null; } };
  function set(key, value) {
    try {
      localStorage.setItem('bridge-reading:' + key, value);
      window.BridgeLocalChatSettings?.save('bridge-reading:' + key);
    } catch {}
  }
  let rate = rates.find(value => value === Number(get('rate'))) || 1;
  let automatic = get('automatic') === 'on';
  let active, histories = new WeakMap();
  const key = row => row?.key || row?.id;
  const reply = row => row?.role === 'assistant' && row.phase !== 'commentary' && !row.agentEvent && !row.fileSummary;
  const visible = root => root?.isConnected && root.getClientRects().length && !root.closest('[hidden],[inert]') &&
    !document.hidden && window.BridgeChatForeground !== false && window.BridgePageLifecycle?.canRead() !== false;
  const alert = label => {
    if (typeof toast === 'function') toast(t(label));
    else window.BridgeMessageUI?.notice?.(t(label));
  };

  function speak(part, done) {
    const lang = /[\u3400-\u9fff]/.test(part.text) ? 'zh-CN' :
      /[a-z]/i.test(part.text) ? 'en-US' : document.documentElement.lang || navigator.language;
    if (window.BridgeDeviceReading) return window.BridgeDeviceReading.play(part.text, lang, rate, done);
    const synth = window.speechSynthesis;
    if (!synth || !window.SpeechSynthesisUtterance) { done('noVoice'); return; }
    let utterance, timer, stopped = false;
    function start() {
      const voices = synth.getVoices().filter(v => v.localService === true);
      const local = voices.filter(v => v.lang?.slice(0, 2) === lang.slice(0, 2));
      const voice = local.find(v => v.default) || local[0] || voices.find(v => v.default) || voices[0];
      if (!voice) return false;
      clearTimeout(timer);
      synth.removeEventListener?.('voiceschanged', ready);
      utterance = new SpeechSynthesisUtterance(part.text);
      utterance.voice = voice;
      utterance.lang = voice.lang;
      utterance.rate = rate;
      utterance.onend = () => { if (!stopped) done('end'); };
      utterance.onerror = () => { if (!stopped) done('error'); };
      synth.speak(utterance);
      return true;
    }
    function ready() {
      if (stopped) return;
      try { start(); } catch { done('error'); }
    }
    if (!start()) {
      timer = setTimeout(() => done('noVoice'), 1800);
      synth.addEventListener?.('voiceschanged', ready);
    }
    return () => {
      stopped = true;
      clearTimeout(timer);
      synth.removeEventListener?.('voiceschanged', ready);
      if (utterance) synth.cancel();
    };
  }

  function control(parent, label, run, text) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'plain';
    button.title = t(label);
    button.setAttribute('aria-label', button.title);
    button.textContent = text;
    button.onclick = run;
    parent.append(button);
    return button;
  }

  class Reading {
    constructor(root, id) {
      this.root = root;
      this.id = id;
      this.index = 0;
      this.generation = 0;
      this.parts = [];
      this.total = 0;
      this.start = 0;
    }
    current() { return active === this && visible(this.root); }
    mount() {
      const composer = this.root.closest('.chat')?.querySelector('.composer');
      if (!composer) throw Error();
      const strip = this.strip = document.createElement('div');
      strip.className = 'reading-strip';
      strip.setAttribute('role', 'group');
      strip.setAttribute('aria-label', t('朗读'));
      const seek = this.slider = document.createElement('input');
      seek.type = 'range';
      seek.min = 0;
      seek.max = 1000;
      seek.value = 0;
      seek.setAttribute('aria-label', t('朗读进度'));
      seek.oninput = () => {
        if (!this.dragging) {
          this.dragging = true;
          this.cancel();
        }
        this.progress(this.total * Number(seek.value) / 1000);
      };
      seek.onchange = seek.onpointercancel = seek.onblur = () => {
        if (this.dragging) this.jump(this.total * Number(seek.value) / 1000);
      };
      strip.append(seek);
      const row = document.createElement('div');
      strip.append(row);
      const back = control(row, '后退约 10 秒', () => this.jump(this.position() - 10 * rate), '−10');
      this.toggle = control(row, '暂停朗读', () => this.pause(), '');
      control(row, '前进约 10 秒', () => this.jump(this.position() + 10 * rate), '+10');
      const speed = control(row, '朗读倍速', () => {
        rate = rates[(rates.indexOf(rate) + 1) % rates.length];
        set('rate', rate);
        speed.textContent = rate + '×';
        this.play();
      }, rate + '×');
      this.time = document.createElement('span');
      row.insertBefore(this.time, back);
      control(row, '停止朗读', () => this.stop(), '×').className += ' reading-stop';
      composer.prepend(strip);
      this.paint();
      this.watch = new MutationObserver(() => { if (!this.current()) this.stop(); });
      for (let node = this.root; node; node = node.parentElement) {
        this.watch.observe(node, {attributes:true, attributeFilter:['hidden','inert','class']});
      }
    }
    paint() {
      this.toggle.title = t(this.paused ? '继续朗读' : '暂停朗读');
      this.toggle.setAttribute('aria-label', this.toggle.title);
      this.toggle.replaceChildren(window.BridgeUIIcons.create(this.paused ? 'readPlay' : 'readPause'));
    }
    async load(read, auto) {
      try {
        const text = await read();
        if (!this.current()) return this.stop();
        for (const part of ReadAloudText.split(text)) {
          part.start = this.total;
          this.total += part.seconds;
          this.parts.push(part);
        }
        if (!this.parts.length) {
          if (!auto) alert('这条回复没有可朗读的正文');
          return this.stop();
        }
        this.mount();
        this.play();
      } catch {
        if (this.current() && !auto) alert('无法读取这条回复');
        this.stop();
      }
    }
    position() {
      const part = this.parts[this.index];
      const elapsed = this.start ? (performance.now() - this.start) / 1000 * rate : 0;
      return part.start + Math.min(part.seconds * .97, elapsed);
    }
    progress(seconds) {
      const format = value => Math.floor(value/60) + ':' + String(Math.floor(value%60)).padStart(2,'0');
      const label = format(seconds / rate) + ' / ' + format(this.total / rate);
      if (!this.dragging) this.slider.value = Math.round(1000 * seconds / this.total);
      this.time.textContent = label;
      this.slider.setAttribute('aria-valuetext', label);
    }
    jump(seconds) {
      this.dragging = false;
      const target = this.parts.findIndex(p => p.start + p.seconds > Math.max(seconds, 0));
      this.index = target < 0 ? this.parts.length - 1 : target;
      this.play();
    }
    pause() {
      this.paused = !this.paused;
      this.paint();
      this.play();
    }
    play() {
      this.cancel();
      if (!this.current() || this.index >= this.parts.length) return this.stop();
      this.progress(this.position());
      if (this.paused) return;
      const generation = this.generation;
      this.start = performance.now();
      this.tick = setInterval(() => {
        if (!this.current()) return this.stop();
        this.progress(this.position());
      }, 240);
      const finish = result => {
        if (generation !== this.generation) return;
        if (!this.current()) return this.stop();
        if (result !== 'end') {
          if (result === 'noVoice') alert('本机暂时没有可用的系统朗读声音');
          else if (result !== 'interrupted') alert('播放失败，点按扬声器重试');
          return this.stop();
        }
        this.cancelSpeech = null;
        this.index++;
        this.play();
      };
      this.timeout = setTimeout(() => finish('error'), 45000);
      try { this.cancelSpeech = speak(this.parts[this.index], result => queueMicrotask(() => finish(result))); }
      catch { finish('error'); }
    }
    cancel() {
      this.generation++;
      clearTimeout(this.timeout);
      clearInterval(this.tick);
      this.start = 0;
      const cancel = this.cancelSpeech;
      this.cancelSpeech = null;
      try { cancel?.(); } catch {}
    }
    stop() {
      this.cancel();
      this.watch?.disconnect();
      this.strip?.remove();
      if (active === this) active = null;
    }
  }

  function play(root, id, read, auto) {
    if (!visible(root)) return;
    if (!auto && active?.root === root && active.id === id) {
      if (active.strip) active.pause();
      else active.stop();
      return;
    }
    active?.stop();
    active = new Reading(root, id);
    active.auto = auto;
    void active.load(read, auto);
  }

  function reset(root) {
    if (!root) histories = new WeakMap();
    else {
      root = root.closest?.('.timeline') || root;
      histories.delete(root);
    }
    if (!root || active?.root === root) active?.stop();
  }

  function fresh(container, rows, scope, state, read) {
    const root = container.closest?.('.timeline') || container;
    let prior = histories.get(root);
    if (prior && prior.scope !== scope) { reset(root); prior = null; }
    if (!visible(root) || state?.connected === false || state?.loadingHistory || state?.preview ||
        state?.requests?.length || window.OfflineChatReader?.enabled) return reset(root);
    const latest = rows.findLast(item => item.role === 'user' || reply(item));
    const user = key(rows.findLast(item => item.role === 'user'));
    const id = reply(latest) && key(latest);
    const running = state?.status === 'active' || ['running','inProgress','active'].includes(latest?.turnStatus);
    const turn = latest?.turnId;
    // Backfills and first snapshots only establish a baseline. Never replay a saved answer.
    const next = {scope, user, id, turn, running, observed:true};
    histories.set(root, next);
    if (!automatic || !prior?.observed) return;
    const newUser = user && user !== prior.user;
    if (active?.root === root && active.auto && newUser) active.stop();
    if (!id || running || active || latest.turnStatus && !['completed','success'].includes(latest.turnStatus)) return;
    const completed = prior.running && (turn ? turn === prior.turn : user && user === prior.user);
    if (!completed && !(newUser && id !== prior.id && prior.user)) return;
    queueMicrotask(() => {
      if (histories.get(root) === next && automatic && !active) play(root, id, () => read(latest), true);
    });
  }

  function restore() {
    for (const name of ['automatic', 'rate']) window.BridgeLocalChatSettings?.restore('bridge-reading:' + name);
  }
  for (const name of ['bridge-mobile-storage', 'bridge-display-identity', 'bridge-authenticated'])
    document.addEventListener(name, restore);
  document.addEventListener('bridge-local-chat-setting', event => {
    if (event.detail === 'bridge-reading:rate') rate = rates.find(value => value === Number(get('rate'))) || 1;
    if (event.detail !== 'bridge-reading:automatic') return;
    automatic = get('automatic') === 'on';
    const checkbox = document.getElementById('auto-read-replies');
    if (checkbox) checkbox.checked = automatic;
  });
  function bind() {
    restore();
    const checkbox = document.getElementById('auto-read-replies');
    if (!checkbox) return;
    checkbox.checked = automatic;
    checkbox.addEventListener('change', () => {
      automatic = checkbox.checked;
      set('automatic', automatic ? 'on' : 'off');
      if (!automatic && active?.auto) active.stop();
    });
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', bind, {once:true});
  else bind();
  const suspend = () => { if (document.hidden || window.BridgeChatForeground === false ||
    window.BridgePageLifecycle?.canRead() === false) reset(); };
  document.addEventListener('visibilitychange', suspend);
  for (const name of ['bridge-chat-foreground', 'bridge-page-read-state']) window.addEventListener(name, suspend);
  for (const name of ['pagehide', 'offline']) window.addEventListener(name, () => reset());
  return {reply, fresh, reset, read: (node, row, read) => play(node.closest('.timeline'), key(row), read, false)};
})();
window.BridgeReadAloud = BridgeReadAloud;
