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

  // Prefer a nearby pause. Otherwise start a long opening at a word boundary,
  // keeping numbers, units and English identifiers in one piece.
  function opening(chars, chinese, end, speed) {
    const goal = (chinese ? 12 : 32) * speed;
    if (end <= goal * 1.5) return end;
    const head = chars.slice(0, end).join('');
    // A separate model call after a foreign word restarts the intonation.
    // Keep a mixed opening up to the first real pause or the phrase limit.
    if (chinese && /[a-z]/i.test(head)) return end;
    const segments = globalThis.Intl?.Segmenter ?
      new Intl.Segmenter(chinese ? 'zh' : 'en', {granularity:'word'}).segment(head) : [];
    for (const {index} of segments) {
      if (index < goal || !/\p{L}/u.test(head[index])) continue;
      if (index > goal * 1.5) break;
      if (/[\d０-９\-\/.]\s*$/u.test(head.slice(0, index))) continue;
      return Array.from(head.slice(0, index)).length;
    }
    return end;
  }

  function split(text, pack = false, speed = 1) {
    const parts = [];
    for (const line of paragraphs(text)) {
      const sentences = line.replace(/\.(?=\s|$)/g, '.\n').match(/[^。！？!?\n]+(?:[。！？!?]+[”’"'」』）)】\]…]*)?/gu) || [];
      for (const sentence of sentences) {
        const chinese = /[\u3400-\u9fff]/.test(sentence);
        const chars = Array.from(sentence.trim());
        const limit = chinese || (pack && /[\d０-９]{5}|[A-Z]{10}/.test(sentence)) ? 38 : 114;
        for (let start = 0; start < chars.length;) {
          let end = Math.min(start + limit, chars.length);
          // A natural first breath keeps latency down on long, comma-heavy answers.
          const first = pack && !parts.length;
          const min = first ? Math.ceil((chinese ? 6 : 26) * Math.max(1, speed)) : (chinese ? 12 : 48);
          let pause = start + min - 1;
          while (pause < end && !/^(?:[，；]|[,;](?=\s))/.test(chars[pause] + (chars[pause + 1] || ''))) pause++;
          if (pause < end) end = pause + 1;
          else if (chars.length > end) {
            let pos = end - 1;
            while (pos >= start) {
              if (pack && chinese && /[\u3400-\u9fff]/.test(chars[pos]) && /[a-z]/i.test(chars[pos+1])) break;
              const betweenDigits = /[\d０-９]/.test(chars[pos-1]) && /[\d０-９]/.test(chars[pos+1]);
              if (/[\s.,，;；:：、]/.test(chars[pos]) && !betweenDigits &&
                  !(pack && chinese && chars[pos] === ' ' && /[a-z]/i.test(chars[pos-1]))) break;
              pos--;
            }
            if (pos > start + limit / 3) end = pos + 1;
            // A long English run may itself exceed the remaining budget.
            else if (pack && chinese && /[a-z]/i.test(chars[end])) {
              pos = end;
              while (pos > start && /[a-z]/i.test(chars[pos-1])) pos--;
              if (pos > start) end = pos;
            }
          }
          if (first) end = opening(chars, chinese, end, Math.max(1, speed));
          // Prefer the whole number to a hard cut in its decimal part.
          if (pack && end < chars.length && /\d/.test(chars[end]) && /[\d.]/.test(chars[end-1])) {
            let pos = end;
            while (pos > start && /[\d.,]/.test(chars[pos-1])) pos--;
            if (pos > start && chars.slice(start,pos).some(c => /\p{L}/u.test(c))) end = pos;
          }
          const value = chars.slice(start, end).join('').trim();
          start = end;
          if (!/[\p{L}\p{N}]/u.test(value)) continue;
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

  function byLanguage(part) {
    const result = [];
    let text = '', lang;
    for (const c of part.text) {
      const next = /\p{Script=Han}/u.test(c) ? 'zh-CN' : /\p{Script=Latin}/u.test(c) ? 'en-US' : '';
      if (next && lang && next !== lang) {
        result.push({...phrase(text.trim()),lang});
        text = '';
      }
      text += c;
      if (next) lang = next;
    }
    if (!result.length) return [{...part,lang}];
    result.push({...phrase(text.trim()),lang});
    return result;
  }

  function forVoice(text, voice, english, speed = 1) {
    const parts = split(text, voice?.startsWith('pack:user:'), speed);
    if (voice?.startsWith('system:')) return parts.flatMap(byLanguage).map(part=>({...part,voice}));
    if (voice !== 'pack:chaowen') return parts.map(part => ({...part,voice}));
    return parts.flatMap(byLanguage).map(part => ({...part,voice:part.lang === 'en-US' ? english : voice}));
  }

  return {split, forVoice};
})();

// Playback never sends answer text to the gateway.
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
  const reply = row => row?.role === 'assistant' && !row.agentEvent && !row.fileSummary;
  const automaticReply = row => reply(row) && row.phase !== 'commentary';
  const visible = root => root?.isConnected && root.getClientRects().length && !root.closest('[hidden],[inert]') &&
    !document.hidden && window.BridgeChatForeground !== false && window.BridgePageLifecycle?.canRead() !== false;
  const alert = label => {
    if (typeof toast === 'function') toast(t(label));
    else window.BridgeMessageUI?.notice?.(t(label));
  };

  function language(text) {
    return /[\u3400-\u9fff]/.test(text) ? 'zh-CN' :
      /[a-z]/i.test(text) ? 'en-US' : document.documentElement.lang || navigator.language;
  }

  // Seeking is precise once the native player reports its clock. Keep the
  // first phrase short, then avoid a player restart for every comma or line.
  function batchPhrases(parts) {
    const grouped = [parts[0]];
    let current;
    for (let i = 1; i < parts.length; i++) {
      const next = parts[i];
      if (current && current.seconds + next.seconds <= 24 && current.text.length + next.text.length < 300 &&
          language(current.text) === language(next.text)) {
        current.text += ' ' + next.text;
        current.seconds += next.seconds;
      } else {
        current = next;
        grouped.push(current);
      }
    }
    return grouped;
  }

  const deviceReader = () => window.BridgeOfflineReading || window.BridgeDeviceReading;

  function speak(part, done, clock, offset, speed = rate, next = '', after = '', upcoming = []) {
    const lang = part.lang || language(part.text);
    const device = deviceReader();
    if (device) return device.play(part.text, lang, speed, done, clock, offset, part.voice || '', next, after, upcoming);
    const synth = window.speechSynthesis;
    if (!synth || !window.SpeechSynthesisUtterance) { done('noVoice'); return; }
    let utterance, timer, stopped = false;
    function start() {
      const voices = synth.getVoices().filter(v => v.localService === true);
      const local = voices.filter(v => v.lang?.slice(0, 2) === lang.slice(0, 2));
      const voice = local.find(v => 'system:'+v.voiceURI === part.voice) ||
        local.find(v => v.default) || local[0] || voices.find(v => v.default) || voices[0];
      if (!voice) return false;
      clearTimeout(timer);
      synth.removeEventListener?.('voiceschanged', ready);
      utterance = new SpeechSynthesisUtterance(part.text);
      utterance.voice = voice;
      utterance.lang = voice.lang;
      utterance.rate = speed;
      utterance.onboundary = event => {
        if (!stopped && event.name === 'word') clock?.boundary?.(event.charIndex);
      };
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

  // Keep next/after for older bridges. Each faster quarter step gets one
  // extra phrase, only while the same local voice continues.
  function ahead(parts, start, part, speed) {
    if (!part.voice?.startsWith('pack:')) return [];
    const count = part.voice.startsWith('pack:user:') ? 2 + Math.max(0, Math.round((speed - 1) * 4)) : 1;
    const queue = [];
    for (let i = start; i < start + count && parts[i]?.voice === part.voice; i++) queue.push(parts[i].text);
    return [queue[0], queue[1], queue.slice(2)];
  }

  function preview(voice, english, speed, finish, text) {
    const parts = ReadAloudText.forVoice(text || '你好，现在是早上 8 点。 Hello, what would you like to talk about today?', voice, english, speed);
    let cancel, stopped = false;
    function advance(status) {
      if (stopped) return;
      if (status !== 'end' || !parts.length) return finish(status);
      const part = parts.shift();
      try { cancel = speak(part, value => queueMicrotask(() => advance(value)), null, 0, speed, ...ahead(parts,0,part,speed)); }
      catch { finish('error'); }
    }
    advance('end');
    return () => { stopped = true; cancel?.(); };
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

  // Map spoken phrases back to the rendered answer once. Markdown, code blocks
  // and whitespace can differ, and repeated phrases must advance in order.
  function readingRanges(body, parts) {
    const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
    const spans = [];
    let text = '';
    for (let node; (node = walker.nextNode());) {
      if (node.parentElement.closest('pre,table,button,[aria-hidden="true"],[hidden]')) continue;
      for (const chunk of node.data.matchAll(/\S+/gu)) {
        spans.push({node, offset:chunk.index - text.length, start:text.length});
        text += chunk[0];
      }
    }
    let from = 0, span = 0;
    function at(i) {
      while (span + 1 < spans.length && spans[span + 1].start <= i) span++;
      return spans[span];
    }
    const segmenter = globalThis.Intl?.Segmenter && new Intl.Segmenter('zh', {granularity:'word'});
    return parts.map(({text:phrase,voice}) => {
      const plain = phrase.replace(/\s/g, '');
      const start = text.indexOf(plain, from);
      if (!plain || start < 0) return [];
      from = start + plain.length;
      const words = [];
      let weight = 0, cursor = start;
      function add(value, index) {
        const end = cursor + value.length;
        if (/[\p{L}\p{N}]/u.test(value)) {
          const a = at(cursor), b = at(end-1);
          words.push({a:a.node, first:a.offset+cursor, b:b.node, last:b.offset+end, index, weight});
        }
        weight += /^[a-z]/i.test(value) ? Math.max(1, value.length / 3) :
          Array.from(value).length + (/[%％]$/.test(value) ? 2 : 0);
        cursor = end;
      }
      for (const match of phrase.matchAll(/[a-zA-Z]+(?:['’][a-zA-Z]+)*|[\d０-９]+(?:[.:：．,][\d０-９]+)*[%％]?|\p{Script=Han}+|\S/gu)) {
        if (segmenter && /^\p{Script=Han}/u.test(match[0])) {
          // Waveform clocks are not forced alignment. Use short groups instead
          // of flashing a different character on every player tick.
          const target = voice?.startsWith('pack:') ? 4 : 1;
          let group = '', index = match.index;
          for (const word of segmenter.segment(match[0])) {
            group += word.segment;
            if (group.length >= target) {
              add(group, index);
              index += group.length;
              group = '';
            }
          }
          if (group) add(group, index);
        } else if (!segmenter && /^\p{Script=Han}/u.test(match[0])) {
          for (const group of match[0].matchAll(/.{1,3}/gu)) add(group[0], match.index + group.index);
        } else add(match[0], match.index);
      }
      for (const word of words) word.weight /= weight;
      return words;
    });
  }

  class ReadingCursor {
    clear() {
      if (this.mark) CSS.highlights.delete('bridge-reading');
      this.overlay?.remove();
      this.word = this.mark = this.overlay = null;
    }
    update(reader, fraction) {
      if (this.parts !== reader.parts || !this.body?.isConnected || this.word && !this.word.a.isConnected) {
        this.clear();
        const row = reader.root.querySelector('.message.assistant[data-key="' + CSS.escape(String(reader.id)) + '"]');
        this.body = row?.querySelector('.message-body');
        if (!this.body) return;
        this.parts = reader.parts;
        this.ranges = readingRanges(this.body, reader.parts);
      }
      const word = this.ranges[reader.index]?.findLast(w => reader.boundary == null ?
        w.weight <= fraction : w.index <= reader.boundary);
      if (word === this.word) return;
      this.clear();
      if (!word || !word.a.isConnected || !word.b.isConnected ||
          word.first > word.a.length || word.last > word.b.length) return;
      const range = document.createRange();
      range.setStart(word.a, word.first);
      range.setEnd(word.b, word.last);
      this.word = word;
      if (CSS.highlights && window.Highlight) {
        this.mark = new Highlight(range);
        CSS.highlights.set('bridge-reading', this.mark);
      } else {
        // Older web views lack custom highlights. Do not replace selection
        // or wrap text nodes inside the Markdown renderer.
        const layer = this.overlay = document.createElement('span');
        layer.className = 'reading-highlight';
        layer.setAttribute('aria-hidden', 'true');
        this.body.after(layer);
        const origin = layer.getBoundingClientRect();
        for (const rect of range.getClientRects()) {
          const box = document.createElement('span');
          Object.assign(box.style, {left:(rect.left-origin.left)+'px', top:(rect.top-origin.top)+'px',
            width:rect.width+'px', height:rect.height+'px'});
          layer.append(box);
        }
      }
    }
  }

  class Reading {
    constructor(root, id) {
      this.root = root;
      this.id = id;
      this.cursor = new ReadingCursor();
      this.index = 0;
      this.generation = 0;
      this.parts = [];
      this.total = this.base = this.played = this.offset = 0;
      this.measured = 0;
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
          if (!this.command('pause')) this.cancel();
        }
        this.progress(this.total * Number(seek.value) / 1000);
      };
      seek.onchange = seek.onpointercancel = seek.onblur = () => {
        if (this.dragging) this.jump(this.total * Number(seek.value) / 1000);
      };
      if (window.BridgeReaderVoices?.available()) {
        const bar = document.createElement('div');
        bar.className = 'reading-options';
        strip.append(bar);
        control(bar, '朗读音色', () => {
          if (!this.paused) this.pause();
          window.BridgeReaderVoices.open(this.root, selection => {
            if (!this.current()) return;
            const progress = this.position() / this.total;
            this.cancel();
            this.setParts(selection);
            speed.textContent = rate + '×';
            this.paused = false;
            this.jump(this.total * progress);
            this.paint();
          });
        }, t('音色'));
        bar.append(seek);
      } else strip.append(seek);
      const row = document.createElement('div');
      strip.append(row);
      const back = control(row, '后退约 10 秒', () => this.jump(this.position() - 10 * rate), '−10');
      this.toggle = control(row, '暂停朗读', () => this.pause(), '');
      control(row, '前进约 10 秒', () => this.jump(this.position() + 10 * rate), '+10');
      const speed = control(row, '朗读倍速', () => {
        rate = rates[(rates.indexOf(rate) + 1) % rates.length];
        set('rate', rate);
        speed.textContent = rate + '×';
        if (!this.command('speed', rate)) this.restartPhrase();
        else this.progress();
      }, rate + '×');
      this.autoButton = control(row, '自动朗读新回复', () => changeAutomatic(!automatic), t('自动'));
      this.autoButton.classList.add('reading-auto');
      this.time = document.createElement('span');
      row.insertBefore(this.time, back);
      control(row, '停止朗读', () => this.stop(), '×').className += ' reading-stop';
      if (document.documentElement.hasAttribute('data-history-only') || composer.hidden) {
        strip.classList.add('reading-standalone');
        composer.before(strip);
      } else composer.prepend(strip);
      this.retry = document.createElement('div');
      this.retry.className = 'reading-retry';
      this.retry.hidden = true;
      strip.append(this.retry);
      this.paint();
      this.watch = new MutationObserver(() => { if (!this.current()) this.stop(); });
      for (let node = this.root; node; node = node.parentElement) {
        this.watch.observe(node, {attributes:true, attributeFilter:['hidden','inert','class']});
      }
    }
    paint() {
      this.autoButton.setAttribute('aria-pressed', String(automatic));
      this.toggle.title = t(this.paused ? '继续朗读' : '暂停朗读');
      this.toggle.setAttribute('aria-label', this.toggle.title);
      this.toggle.replaceChildren(window.BridgeUIIcons.create(this.paused ? 'readPlay' : 'readPause'));
    }
    setParts(selection = {}) {
      this.parts = ReadAloudText.forVoice(this.text,selection.voice,selection.english,rate);
      this.total = this.parts.reduce((sum, part) => sum + part.seconds, 0);
      this.batched = !!selection.voice;
      this.measured = 0;
    }
    async load(read, auto) {
      try {
        const [text,selection] = await Promise.all([read(),window.BridgeReaderVoices?.selected(this.root)]);
        if (!this.current()) return this.stop();
        const offlineRate = window.BridgeOfflineReading?.preferences?.rate;
        if (rates.includes(offlineRate)) rate = offlineRate;
        this.text = text;
        this.setParts(selection);
        if (!this.parts.length) {
          if (!auto) alert('这条回复没有可朗读的正文');
          return this.stop();
        }
        this.mount();
        if (selection?.missing) return this.rejected(this.parts[0], false, '该音色暂不可用，请在朗读音色中检查基础包');
        this.play();
      } catch {
        if (this.current() && !auto) alert('无法读取这条回复');
        this.stop();
      }
    }
    command(op, value) {
      try { return this.cancelSpeech?.control?.(op, value) === true; }
      catch { return false; }
    }
    elapsed() {
      return this.started == null ? 0 : (performance.now() - this.started) / 1000;
    }
    position() {
      const part = this.parts[this.index];
      return this.base + (this.media ?? Math.min(part.seconds, this.elapsed() * this.playRate));
    }
    progress(seconds = this.position()) {
      if (this.started != null && !this.waiting && !this.dragging && !this.paused) {
        this.cursor.update(this, (seconds - this.base) / this.parts[this.index].seconds);
      }
      const format = value => Math.floor(value/60) + ':' + String(Math.floor(value%60)).padStart(2,'0');
      // The left clock counts listening time. Only the remaining time depends
      // on the new rate. Durations are estimates until audio has been prepared.
      const played = this.dragging ? seconds / rate : this.played + this.elapsed();
      const approximate = this.measured !== this.parts.length;
      const label = this.waiting && !this.paused && !this.dragging ? t('正在合成…') :
        format(played) + ' / ' + (approximate ? '≈' : '') +
        format(played + Math.max(0, this.total - seconds) / rate);
      if (!this.dragging) this.slider.value = Math.round(1000 * seconds / this.total);
      if (this.time.textContent !== label) {
        this.time.textContent = label;
        this.slider.setAttribute('aria-valuetext', label);
      }
    }
    jump(seconds) {
      this.dragging = false;
      const target = Math.min(this.total, Math.max(0, seconds));
      let index = 0, base = 0;
      while (index < this.parts.length - 1 && base + this.parts[index].seconds <= target) {
        base += this.parts[index++].seconds;
      }
      this.base = base;
      this.played = target / rate;
      this.offset = Math.min(1, (target - base) / this.parts[index].seconds);
      this.started = null;
      if (this.index === index && this.command('seek', this.offset)) {
        this.media = target - base;
        if (!this.paused) this.command('resume');
        this.progress();
        return;
      }
      this.index = index;
      this.play();
    }
    pause() {
      this.paused = !this.paused;
      this.paint();
      if (this.command(this.paused ? 'pause' : 'resume')) {
        if (this.paused) {
          this.played += this.elapsed();
          this.started = null;
          clearTimeout(this.timeout);
        } else this.watchdog();
        this.progress();
      } else this.restartPhrase();
    }
    restartPhrase() {
      this.played += this.elapsed();
      this.play();
    }
    duration(part, seconds) {
      if (part.seconds !== seconds) {
        this.total += seconds - part.seconds;
        part.seconds = seconds;
      }
      if (!part.measured) { part.measured = true; this.measured++; }
    }
    rejected(part, fallback, message = '这段暂时无法朗读') {
      this.played += this.elapsed();
      this.cancel();
      this.paused = true;
      this.paint();
      this.progress();
      const notice = this.retry;
      notice.replaceChildren();
      const label = document.createElement('span');
      label.setAttribute('role', 'status');
      label.textContent = t(message);
      notice.append(label);
      if (!fallback && part.voice?.startsWith('pack:')) {
        control(notice, '这段用系统音色', () => {
          this.paused = false;
          this.paint();
          this.play(true);
        }, t('这段用系统音色'));
      }
      control(notice, '重试', () => this.pause(), t('重试'));
      notice.hidden = false;
    }
    play(localFallback = false) {
      this.cancel();
      this.retry.hidden = true;
      if (!this.current() || this.index >= this.parts.length) return this.stop();
      const part = this.parts[this.index];
      this.media = this.offset * part.seconds;
      this.boundary = null;
      this.playRate = rate;
      this.progress();
      if (this.paused) return;
      const generation = this.generation;
      const clock = (position, duration) => {
        if (generation !== this.generation || this.dragging) return;
        if (!this.current()) return this.stop();
        const advanced = this.waiting || this.media !== position;
        this.waiting = false;
        this.duration(part, duration);
        this.media = position;
        this.offset = position / duration;
        if (!this.paused) {
          this.started ??= performance.now();
          if (advanced) this.watchdog();
        }
        this.progress();
      };
      // Untimed players signal when the first audio actually starts.
      clock.boundary = position => {
        if (generation !== this.generation || this.dragging || !Number.isInteger(position) ||
            position < 0 || position >= part.text.length || !this.current()) return;
        this.boundary = position;
        this.progress();
      };
      clock.ready = duration => {
        if (generation !== this.generation || this.started != null || this.dragging || this.paused) return;
        if (!this.current()) return this.stop();
        if (Number.isFinite(duration) && duration > 0) this.duration(part, duration / 1000 * this.playRate);
        this.waiting = false;
        if (this.offset) {
          this.offset = 0;
          this.played = this.base / rate;
        }
        this.media = null;
        this.started = performance.now();
        this.watchdog();
        this.progress();
        this.tick = setInterval(() => {
          if (!this.current()) return this.stop();
          this.progress();
        }, 120);
      };
      const finish = result => {
        if (generation !== this.generation || this.dragging) return;
        if (!this.current()) return this.stop();
        if (result !== 'end') {
          if (result === 'interrupted') return this.stop();
          if (part.voice?.startsWith('pack:')) return this.rejected(part, localFallback);
          alert(result === 'noVoice' ? '本机暂时没有可用的系统朗读声音' : '播放失败，点按扬声器重试');
          return this.stop();
        }
        const elapsed = this.elapsed();
        if (this.media == null && elapsed > 0) this.duration(part, elapsed * this.playRate);
        this.played += elapsed;
        this.base += part.seconds;
        this.offset = 0;
        this.cancelSpeech = null;
        this.index++;
        this.play();
      };
      this.watchdog = () => {
        clearTimeout(this.timeout);
        this.timeout = setTimeout(() => finish('error'), part.voice ? 120000 : 45000);
      };
      this.watchdog();
      try {
        const spoken = localFallback ? {...part,voice:''} : part;
        this.cancelSpeech = speak(spoken, result => queueMicrotask(() => finish(result)), clock, this.offset,
          rate, ...ahead(this.parts, this.index+1, spoken, rate));
        this.waiting = this.cancelSpeech?.waiting;
        if (this.waiting) this.progress();
        if (this.cancelSpeech?.control) {
          if (!part.voice?.startsWith('pack:') && !this.batched && this.index === 0) {
            this.parts = batchPhrases(this.parts);
            this.batched = true;
          }
        } else if (!this.waiting) clock.ready();
      } catch { finish('error'); }
    }
    cancel() {
      this.generation++;
      clearTimeout(this.timeout);
      clearInterval(this.tick);
      this.waiting = false;
      this.started = null;
      const cancel = this.cancelSpeech;
      this.cancelSpeech = null;
      try { cancel?.(); } catch {}
    }
    stop() {
      this.cancel();
      this.cursor.clear();
      this.watch?.disconnect();
      this.strip?.remove();
      if (active === this) {
        window.BridgeReaderVoices?.endPlayback(this.root);
        active = null;
      }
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

  // Prepare a selected model on intent only. No transcript crosses the bridge
  // and opening an ordinary history never synthesizes an unrequested reply.
  function prepare(voice) {
    if (document.hidden || window.BridgeChatForeground === false || !voice?.startsWith('pack:user:')) return;
    try { deviceReader()?.prime?.(voice); } catch {}
  }

  document.addEventListener('pointerdown', event => {
    if (active || !event.isPrimary || event.button !== 0) return;
    const root = event.target.closest?.('.message-speak')?.closest('.timeline');
    if (root && visible(root)) prepare(window.BridgeReaderVoices?.resolve?.(root));
  }, {passive:true});

  function reopen(container) {
    const root = container?.closest?.('.timeline') || container;
    if (automatic && !active && visible(root) && histories.get(root)?.running)
      prepare(window.BridgeReaderVoices?.resolve?.(root));
  }

  function fresh(container, rows, scope, state, read) {
    const root = container.closest?.('.timeline') || container;
    let prior = histories.get(root);
    if (prior && prior.scope !== scope) { reset(root); prior = null; }
    if (!visible(root) || state?.loadingHistory || state?.preview || state?.requests?.length) return reset(root);
    const latest = rows.findLast(item => item.role === 'user' || automaticReply(item));
    const user = key(rows.findLast(item => item.role === 'user'));
    const id = automaticReply(latest) && key(latest);
    const running = state?.status === 'active' || ['running','inProgress','active'].includes(latest?.turnStatus);
    const turn = latest?.turnId;
    // Backfills and first snapshots only establish a baseline. Never replay a saved answer.
    // Saved history is readable locally. It cannot establish an automatic
    // playback baseline or announce a new answer on the next connection.
    const next = {scope, user, id, turn, running, observed:!window.OfflineChatReader?.enabled && state?.connected !== false};
    histories.set(root, next);
    if (!next.observed || !automatic || window.BridgeReaderVoices?.isOpen()) return;
    if (running && !active && (!prior?.running || turn !== prior?.turn)) reopen(root);
    if (!prior?.observed) return;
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
    changeAutomatic(get('automatic') === 'on', false);
  });
  function changeAutomatic(enabled, persist = true) {
    automatic = enabled;
    if (persist) set('automatic', automatic ? 'on' : 'off');
    if (!automatic && active?.auto) active.stop();
    if (active?.strip) active.paint();
    const checkbox = document.getElementById('auto-read-replies');
    if (checkbox) checkbox.checked = automatic;
  }
  function bind() {
    restore();
    const checkbox = document.getElementById('auto-read-replies');
    if (!checkbox) return;
    checkbox.checked = automatic;
    checkbox.addEventListener('change', () => changeAutomatic(checkbox.checked));
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', bind, {once:true});
  else bind();
  const suspend = () => { if (document.hidden || window.BridgeChatForeground === false ||
    window.BridgePageLifecycle?.canRead() === false) reset(); };
  document.addEventListener('visibilitychange', suspend);
  for (const name of ['bridge-chat-foreground', 'bridge-page-read-state']) window.addEventListener(name, suspend);
  for (const name of ['pagehide', 'offline']) window.addEventListener(name, () => reset());
  return {reply, fresh, reopen, prepare, reset, preview, rates, get speed() { return rate; },
    saveRate(value) { if (rates.includes(value)) { rate = value; set('rate', rate); } },
    read: (node, row, read) => play(node.closest('.timeline'), key(row), read, false)};
})();
window.BridgeReadAloud = BridgeReadAloud;
