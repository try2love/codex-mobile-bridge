import { tools, verification, files, agents, phaseLabels } from './scenario.js';

const $ = (id) => document.getElementById(id);
const escape = (text) => String(text).replace(/[&<>"']/g, (char) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[char]));
const paths = {
  play: '<path d="m8 5 11 7-11 7Z"/>', pause: '<path d="M8 5v14M16 5v14"/>', step: '<path d="m5 5 10 7-10 7ZM19 5v14"/>',
  moon: '<path d="M20.5 13A8.5 8.5 0 0 1 11 3.5 8.5 8.5 0 1 0 20.5 13Z"/>', sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v6m0-10v.1"/>',
  sidebar: '<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16"/>',
  compose: '<path d="M13 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-7M16 3l5 5-9 9-5 1 1-5Z"/>',
  folder: '<path d="M3 7V5a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v1M3 9h18l-3 11H2Z"/>',
  computer: '<rect x="3" y="3" width="18" height="13" rx="2"/><path d="M12 16v5m-5 0h10"/>',
  diff: '<rect x="4" y="3" width="16" height="18" rx="3"/><path d="M8 8h8m-4-3v6m-4 5h8"/>',
  chevron: '<path d="m9 5 7 7-7 7"/>', 'chevron-down': '<path d="m5 9 7 7 7-7"/>',
  search: '<circle cx="10" cy="10" r="6.5"/><path d="m15 15 5 5"/>',
  terminal: '<rect x="3" y="4" width="18" height="16" rx="3"/><path d="m7 9 3 3-3 3m6 0h4"/>',
  edit: '<path d="m15 3 6 6-11 11H4v-6ZM13 5l6 6"/>', check: '<path d="m5 12 5 5L20 7"/>',
  shield: '<path d="m12 3 8 3v6c0 5-8 9-8 9s-8-4-8-9V6Z"/><path d="m8 12 3 3 5-6"/>',
  copy: '<rect x="8" y="8" width="12" height="13" rx="2"/><path d="M15 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3"/>',
  'arrow-up': '<path d="M12 19V5m-6 6 6-6 6 6"/>', branch: '<circle cx="6" cy="5" r="2"/><circle cx="6" cy="19" r="2"/><circle cx="18" cy="5" r="2"/><path d="M6 7v10m0-5h6a6 6 0 0 0 6-5"/>',
  collapse: '<path d="m5 3 5 5H5m5 0V3m9 18-5-5h5m-5 0v5"/>', expand: '<path d="M3 9V3h6M3 3l7 7m11 5v6h-6m6 0L14 14"/>',
  close: '<path d="m6 6 12 12M6 18 18 6"/>', file: '<path d="M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9Zm0 0v6h6"/>',
  warning: '<path d="m12 3 10 18H2Zm0 6v5m0 3v.1"/>', spinner: '<path d="M21 12a9 9 0 1 1-9-9"/>',
};
const icon = (name) => `<svg class="icon" viewBox="0 0 24 24" aria-hidden="true">${paths[name] || paths.file}</svg>`;
function hydrateIcons(root = document) { root.querySelectorAll('[data-icon]').forEach((el) => { el.innerHTML = icon(el.dataset.icon); }); }
const filename = (name) => { const dot = name.lastIndexOf('.'); return `<span class="filename" title="${escape(name)}"><span class="basename">${escape(dot > 0 ? name.slice(0, dot) : name)}</span><span class="extension">${escape(dot > 0 ? name.slice(dot) : '')}</span></span>`; };
const totals = (file) => file.hunks.flatMap((hunk) => hunk.lines).reduce((sum, line) => ({ add: sum.add + (line[0] === 'addition'), del: sum.del + (line[0] === 'deletion') }), { add: 0, del: 0 });
const stats = (file) => `<span class="change-stat"><span class="add">+${totals(file).add}</span><span class="del">−${totals(file).del}</span></span>`;

const state = { phase: 5, failed: false, rejected: false, playing: false, view: 'auto', layout: 'wide', process: { compact: false, wide: true }, groups: { compact: false, wide: true }, menu: false, sidebar: true, panel: null, agent: null, activeFile: files[0].id };
let timer, copyTimer, panelToken = 0, panelReturnFocus;
const reducedMotion = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
function reveal(id, open) { const el = $(id); el.dataset.open = String(open); el.inert = !open; }
function disclose(button, id, open) { button.setAttribute('aria-expanded', String(open)); reveal(id, open); }
function announce(message) { $('announcement').textContent = message; }

function renderTools(list) {
  return list.map((tool) => `<div class="tool-item"><button class="disclosure-button tool-row" data-tool="${tool.id}" aria-expanded="false" aria-controls="tool-${tool.id}">${icon('terminal')}${filename(tool.label)}<span class="chevron">${icon('chevron')}</span></button><div id="tool-${tool.id}" class="reveal" data-open="false" inert><div class="reveal-inner"><div class="shell-card"><div class="shell-top"><span>Shell</span><span class="success">已退出 0<span> / ${tool.seconds}</span></span></div><pre><span class="command">$ ${escape(tool.command)}</span>${escape(tool.output)}</pre></div></div></div></div>`).join('');
}
$('explore-tools').innerHTML = renderTools(tools);
$('verify-tools').innerHTML = renderTools(verification);
$('changed-files').innerHTML = files.map((file) => `<button class="changed-file" data-file="${file.id}"><span class="file-symbol">${icon('file')}</span>${filename(file.name)}${stats(file)}${icon('chevron')}</button>`).join('');
$('diff-nav').innerHTML = files.map((file) => `<button class="diff-nav-file" data-jump="${file.id}">${icon('file')}${filename(file.name)}${stats(file)}</button>`).join('');
function highlight(code) {
  return escape(code).replace(/(&quot;.*?&quot;|&#39;.*?&#39;)|\b(export|const|return|false|true|new)\b/g, (match, string) => `<span class="${string ? 'string' : 'keyword'}">${match}</span>`);
}
$('diff-files').innerHTML = files.map((file) => `<article class="diff-file" id="diff-${file.id}"><button class="disclosure-button diff-file-header" data-file-disclosure="${file.id}" aria-expanded="true" aria-controls="diff-body-${file.id}"><span class="chevron">${icon('chevron')}</span>${filename(file.name)}${stats(file)}</button><div class="reveal" data-open="true" id="diff-body-${file.id}"><div class="reveal-inner"><div class="diff-path">${escape(file.directory)}</div>${file.hunks.map((hunk, i) => `<button class="disclosure-button hunk-toggle" data-hunk="${file.id}-${i}" aria-expanded="true" aria-controls="hunk-${file.id}-${i}"><span class="chevron">${icon('chevron')}</span>${escape(hunk.label)}</button><div class="reveal" data-open="true" id="hunk-${file.id}-${i}"><div class="reveal-inner"><div class="code-scroll" tabindex="0" aria-label="${escape(file.name)} 第 ${i + 1} 段差异"><div class="diff-code">${hunk.lines.map(([type, before, after, code]) => `<div class="code-line ${type}"><span class="line-number">${before}</span><span class="line-number">${after}</span><span class="line-sign">${type === 'addition' ? '+' : type === 'deletion' ? '−' : ' '}</span><span class="line-code">${highlight(code) || ' '}</span></div>`).join('')}</div></div></div></div>`).join('')}</div></div></article>`).join('');
hydrateIcons();

function processDisclosure() { disclose($('process-toggle'), 'process-body', state.process[state.layout]); }
function groupDisclosure() {
  document.querySelectorAll('[data-disclosure]').forEach((button) => {
    const key = `${state.layout}-${button.dataset.disclosure}`;
    disclose(button, `${button.dataset.disclosure}-body`, state.groups[key] ?? state.groups[state.layout]);
  });
}
function applyLayout() {
  const next = state.view === 'compact' || $('app').clientWidth < 900 ? 'compact' : 'wide';
  if (state.layout !== next) {
    const reader = $('chat-scroll');
    const anchor = [...document.querySelectorAll('.conversation > *')].find((el) => el.getBoundingClientRect().bottom > reader.getBoundingClientRect().top + 15);
    const offset = anchor ? anchor.getBoundingClientRect().top - reader.getBoundingClientRect().top : 0;
    state.layout = next;
    $('app').dataset.layout = next;
    processDisclosure(); groupDisclosure(); syncModal();
    requestAnimationFrame(() => { if (anchor) reader.scrollTop += anchor.getBoundingClientRect().top - reader.getBoundingClientRect().top - offset; });
  }
}
function chooseView(view) {
  state.view = view; $('app').dataset.view = view;
  document.querySelectorAll('[data-view]').forEach((button) => { if (button.tagName === 'BUTTON') button.setAttribute('aria-pressed', String(button.dataset.view === view)); });
  const url = new URL(location.href); url.searchParams.set('view', view); history.replaceState(null, '', url);
  applyLayout();
}
new ResizeObserver(applyLayout).observe($('app'));
document.querySelectorAll('button[data-view]').forEach((button) => button.addEventListener('click', () => chooseView(button.dataset.view)));
$('process-toggle').addEventListener('click', () => { state.process[state.layout] = !state.process[state.layout]; processDisclosure(); });
document.querySelectorAll('[data-disclosure]').forEach((button) => button.addEventListener('click', () => {
  state.groups[`${state.layout}-${button.dataset.disclosure}`] = button.getAttribute('aria-expanded') !== 'true'; groupDisclosure();
}));
document.querySelectorAll('[data-tool]').forEach((button) => button.addEventListener('click', () => disclose(button, `tool-${button.dataset.tool}`, button.getAttribute('aria-expanded') !== 'true')));
$('files-toggle').addEventListener('click', () => disclose($('files-toggle'), 'files-body', $('files-toggle').getAttribute('aria-expanded') !== 'true'));

function syncModal() {
  const modal = state.layout === 'compact' && state.panel !== null;
  $('main').inert = modal || (state.layout === 'compact' && state.menu);
  $('sidebar').inert = modal || (state.layout === 'compact' ? !state.menu : !state.sidebar);
  $('inspector').inert = !state.panel;
  if (modal) { $('inspector').setAttribute('role', 'dialog'); $('inspector').setAttribute('aria-modal', 'true'); }
  else { $('inspector').removeAttribute('role'); $('inspector').removeAttribute('aria-modal'); }
}
function setMenu(open) { state.menu = open; $('app').dataset.menu = String(open); syncModal(); }
$('sidebar-toggle').addEventListener('click', () => {
  if (state.layout === 'compact') { setMenu(!state.menu); $('current-chat').focus(); }
  else { state.sidebar = !state.sidebar; $('app').dataset.sidebar = String(state.sidebar); syncModal(); }
});
$('sidebar-close').addEventListener('click', () => { setMenu(false); if (state.layout === 'wide') { state.sidebar = false; $('app').dataset.sidebar = 'false'; syncModal(); } $('sidebar-toggle').focus(); });
$('current-chat').addEventListener('click', () => { setMenu(false); $('draft').focus(); });

function agentStatus(id) { return state.phase >= (id === 'ui' ? 2 : 5) ? '已完成' : state.failed && id === 'test' ? state.rejected ? '已停止' : '失败' : state.phase === 3 && id === 'test' ? '等待确认' : '运行中'; }
function statusMarkup(status) { return `<span ${status === '运行中' ? 'class="spin"' : ''}>${icon(status === '已完成' ? 'check' : status === '运行中' ? 'spinner' : status === '失败' ? 'warning' : 'pause')}</span>${status}`; }
function renderAgent() {
  if (!state.agent) return;
  const agent = agents[state.agent], status = agentStatus(state.agent);
  $('agent-content').innerHTML = `<div class="agent-detail-identity"><span class="agent-avatar ${agent.color}">${agent.initial}</span><strong>${agent.name}</strong><span class="agent-status">${statusMarkup(status)}</span></div><h3>任务</h3><p>${agent.task}</p><h3>进展</h3><div class="agent-log">${agent.logs.slice(0, status === '已完成' ? undefined : 2).map(([time, message]) => `<p><time>${time}</time>${message}</p>`).join('')}</div>${status === '已完成' ? `<h3>结果</h3><p>${agent.result}</p>` : ''}`;
}
async function openPanel(kind, id, trigger) {
  const token = ++panelToken;
  panelReturnFocus = trigger || document.activeElement;
  if (state.panel && (state.panel !== kind || state.agent !== id)) {
    await document.querySelector('.inspector-inner').animate([{ opacity: 1 }, { opacity: 0 }], { duration: reducedMotion() ? 0 : 100 }).finished;
    if (token !== panelToken) return;
  }
  state.panel = kind; state.agent = kind === 'agent' ? id : null; setMenu(false);
  $('app').dataset.panel = kind;
  $('diff-content').hidden = kind !== 'diff'; $('agent-content').hidden = kind !== 'agent';
  $('collapse-diffs').hidden = kind !== 'diff'; $('inspector-meta').hidden = kind !== 'diff';
  $('inspector-title').textContent = kind === 'diff' ? '本轮文件变更' : agents[id].name;
  if (kind === 'agent') { renderAgent(); $('inspector-scroll').scrollTop = 0; }
  else if (id) jumpFile(id, false);
  syncModal();
  document.querySelector('.inspector-inner').animate([{ opacity: 0 }, { opacity: 1 }], { duration: reducedMotion() ? 0 : 180 });
  $('inspector-close').focus({ preventScroll: true });
}
function closePanel() {
  panelToken++; state.panel = null; $('app').dataset.panel = 'none'; syncModal();
  if (panelReturnFocus?.isConnected) panelReturnFocus.focus({ preventScroll: true });
}
function jumpFile(id, smooth = true) {
  state.activeFile = id;
  const button = document.querySelector(`[data-file-disclosure="${id}"]`);
  disclose(button, `diff-body-${id}`, true);
  document.querySelectorAll('[data-jump]').forEach((el) => { el.classList.toggle('active', el.dataset.jump === id); el.setAttribute('aria-current', el.dataset.jump === id ? 'true' : 'false'); });
  // Scroll this pane only; scrollIntoView would also move the underlying chat on compact screens.
  requestAnimationFrame(() => { const scroll = $('inspector-scroll'); scroll.scrollTo({ top: $(`diff-${id}`).offsetTop - $('diff-content').offsetTop, behavior: smooth && !reducedMotion() ? 'smooth' : 'instant' }); });
  updateCollapseButton();
}
document.querySelectorAll('[data-file]').forEach((button) => button.addEventListener('click', () => openPanel('diff', button.dataset.file, button)));
document.querySelectorAll('[data-agent]').forEach((button) => button.addEventListener('click', () => openPanel('agent', button.dataset.agent, button)));
document.querySelectorAll('[data-jump]').forEach((button) => button.addEventListener('click', () => jumpFile(button.dataset.jump)));
document.querySelectorAll('[data-file-disclosure]').forEach((button) => button.addEventListener('click', () => { disclose(button, `diff-body-${button.dataset.fileDisclosure}`, button.getAttribute('aria-expanded') !== 'true'); updateCollapseButton(); }));
document.querySelectorAll('[data-hunk]').forEach((button) => button.addEventListener('click', () => disclose(button, `hunk-${button.dataset.hunk}`, button.getAttribute('aria-expanded') !== 'true')));
function updateCollapseButton() {
  const open = [...document.querySelectorAll('[data-file-disclosure]')].some((button) => button.getAttribute('aria-expanded') === 'true');
  $('collapse-diffs').innerHTML = icon(open ? 'collapse' : 'expand');
  $('collapse-diffs').setAttribute('aria-label', open ? '收起全部 diff' : '展开全部 diff');
  $('collapse-diffs').title = open ? '收起全部 diff' : '展开全部 diff';
}
$('collapse-diffs').addEventListener('click', () => {
  const open = ![...document.querySelectorAll('[data-file-disclosure]')].some((button) => button.getAttribute('aria-expanded') === 'true');
  document.querySelectorAll('[data-file-disclosure]').forEach((button) => disclose(button, `diff-body-${button.dataset.fileDisclosure}`, open)); updateCollapseButton();
});
$('review-toggle').addEventListener('click', (event) => state.panel === 'diff' ? closePanel() : openPanel('diff', null, event.currentTarget));
$('edit-diff').addEventListener('click', (event) => openPanel('diff', null, event.currentTarget));
$('inspector-close').addEventListener('click', closePanel);
$('scrim').addEventListener('click', () => state.panel ? closePanel() : setMenu(false));
document.addEventListener('keydown', (event) => {
  if ($('info-dialog').open) return;
  if (event.key === 'Escape') { if (state.panel) closePanel(); else if (state.menu) { setMenu(false); $('sidebar-toggle').focus(); } }
  if (event.key === 'Tab' && state.layout === 'compact' && (state.panel || state.menu)) {
    const container = state.panel ? $('inspector') : $('sidebar');
    const focusable = [...container.querySelectorAll('button,[tabindex="0"]')].filter((el) => el.getClientRects().length && !el.closest('[inert]') && !el.hidden);
    const first = focusable[0], last = focusable.at(-1);
    if (event.shiftKey && (document.activeElement === first || !container.contains(document.activeElement))) { last?.focus(); event.preventDefault(); }
    else if (!event.shiftKey && (document.activeElement === last || !container.contains(document.activeElement))) { first?.focus(); event.preventDefault(); }
  }
});

function updatePlayback() {
  $('replay-label').textContent = state.phase === 3 && !state.failed ? '待确认' : state.playing ? '暂停' : state.phase >= 5 || state.failed ? '回放' : '继续';
  $('replay').firstElementChild.innerHTML = icon(state.playing ? 'pause' : 'play');
  $('replay').setAttribute('aria-label', state.playing ? '暂停回放' : state.phase >= 5 || state.failed ? '重新回放' : '继续回放');
  $('replay').disabled = state.phase === 3 && !state.failed;
  $('step').disabled = state.phase === 3 || state.phase >= 5 || state.failed;
}
function setPhase(phase, failed = false) {
  const completed = phase === 5 && state.phase !== 5;
  state.phase = phase; state.failed = Boolean(failed); state.rejected = failed === 'rejected';
  if (completed) {
    state.process.compact = false;
    if (state.layout === 'compact' && $('process-body').contains(document.activeElement)) $('process-toggle').focus({ preventScroll: true });
  }
  if (phase === 3 || phase === 5 || failed) { clearTimeout(timer); state.playing = false; }
  $('process-label').textContent = failed ? '运行已中断' : phaseLabels[phase];
  reveal('editing-event', phase >= 2); reveal('testing-event', phase >= 4);
  reveal('agents-event', phase >= 1); reveal('approval-event', phase === 3 && !failed);
  reveal('failure-event', state.failed); reveal('final-event', phase === 5 && !failed); reveal('changes-event', phase >= 2);
  document.querySelector('.failure-card > span:nth-child(2)').textContent = state.rejected ? '测试请求已拒绝' : '通知测试失败';
  $('retry').textContent = state.rejected ? '重新请求' : '重新测试';
  $('scenario').value = failed ? 'failed' : phase === 5 ? 'complete' : phase === 3 ? 'waiting' : 'running';
  document.querySelectorAll('[data-agent-status]').forEach((el) => {
    const markup = statusMarkup(agentStatus(el.dataset.agentStatus));
    if (el.innerHTML !== markup) { el.innerHTML = markup; el.animate([{opacity:0},{opacity:1}], {duration:reducedMotion() ? 0 : 180}); }
  });
  if (state.panel === 'agent') renderAgent();
  processDisclosure(); updatePlayback(); announce(state.rejected ? '测试请求已拒绝' : failed ? '通知测试失败' : phaseLabels[phase]);
}
function schedule() { clearTimeout(timer); if (state.playing) timer = setTimeout(() => { setPhase(Math.min(state.phase + 1, 5)); schedule(); }, 3300); }
$('replay').addEventListener('click', () => {
  if (state.playing) { state.playing = false; clearTimeout(timer); updatePlayback(); return; }
  if (state.phase === 3 && !state.failed) { $('approve').focus(); return; }
  if (state.phase >= 5 || state.failed) { state.process.compact = true; setPhase(0); reveal('followup-event', false); }
  state.playing = true; updatePlayback(); schedule();
});
$('step').addEventListener('click', () => { clearTimeout(timer); state.playing = false; setPhase(Math.min(state.phase + 1, 5)); });
$('scenario').addEventListener('change', (event) => { clearTimeout(timer); state.playing = false; const value = event.target.value; state.process.compact = value !== 'complete'; setPhase({ complete: 5, running: 1, waiting: 3, failed: 4 }[value], value === 'failed'); });
$('approve').addEventListener('click', () => { setPhase(4); state.playing = true; updatePlayback(); schedule(); $('process-toggle').focus({ preventScroll: true }); });
$('reject').addEventListener('click', () => { setPhase(3, 'rejected'); $('retry').focus(); });
$('retry').addEventListener('click', () => {
  if (state.rejected) { setPhase(3); $('approve').focus(); return; }
  setPhase(4); state.playing = true; updatePlayback(); schedule(); $('process-toggle').focus({ preventScroll: true });
});
$('copy-answer').addEventListener('click', async () => {
  try { await navigator.clipboard.writeText('已加入声音开关，默认静音。关闭声音时仍显示任务完成通知，权限由系统管理。8 项测试通过。'); }
  catch { announce('复制未完成'); return; }
  clearTimeout(copyTimer); $('copy-answer').innerHTML = icon('check'); $('copy-feedback').dataset.visible = 'true'; $('copy-feedback').setAttribute('aria-hidden', 'false');
  $('copy-answer').animate([{opacity:0},{opacity:1}], {duration:reducedMotion() ? 0 : 180});
  copyTimer = setTimeout(() => { $('copy-answer').innerHTML = icon('copy'); $('copy-feedback').dataset.visible = 'false'; $('copy-feedback').setAttribute('aria-hidden', 'true'); $('copy-answer').animate([{opacity:0},{opacity:1}], {duration:reducedMotion() ? 0 : 180}); }, 2500);
});
$('draft').addEventListener('input', () => { $('send').disabled = !$('draft').value.trim(); $('draft').style.height = 'auto'; $('draft').style.height = `${Math.min($('draft').scrollHeight, 110)}px`; });
$('composer').addEventListener('submit', (event) => {
  event.preventDefault(); const text = $('draft').value.trim(); if (!text) return;
  $('followup-message').textContent = text; reveal('followup-event', true); $('draft').value = ''; $('draft').dispatchEvent(new Event('input'));
  requestAnimationFrame(() => $('chat-scroll').scrollTo({ top: $('chat-scroll').scrollHeight, behavior: reducedMotion() ? 'instant' : 'smooth' }));
  announce('模拟消息已发送');
});
async function openInfo() { $('info-dialog').showModal(); await $('info-dialog').animate([{ opacity: 0, transform: 'translateY(8px)' }, { opacity: 1, transform: 'translateY(0)' }], { duration: reducedMotion() ? 0 : 180 }).finished; }
async function closeInfo() { await $('info-dialog').animate([{ opacity: 1 }, { opacity: 0 }], { duration: reducedMotion() ? 0 : 140 }).finished; $('info-dialog').close(); }
$('help').addEventListener('click', openInfo); $('close-info').addEventListener('click', closeInfo); $('info-done').addEventListener('click', closeInfo);
$('info-dialog').addEventListener('cancel', (event) => { event.preventDefault(); closeInfo(); });
$('theme-toggle').addEventListener('click', () => { const dark = document.body.dataset.theme !== 'dark'; document.body.dataset.theme = dark ? 'dark' : 'light'; $('theme-toggle').innerHTML = icon(dark ? 'sun' : 'moon'); $('theme-toggle').setAttribute('aria-label', dark ? '切换浅色' : '切换深色'); $('theme-toggle').title = dark ? '切换浅色' : '切换深色'; });

const requestedView = new URL(location.href).searchParams.get('view');
chooseView(['auto', 'compact', 'wide'].includes(requestedView) ? requestedView : 'auto');
state.layout = $('app').clientWidth < 900 || state.view === 'compact' ? 'compact' : 'wide';
$('app').dataset.layout = state.layout;
groupDisclosure(); setPhase(5); syncModal();
// Read-only observability for the browser acceptance script. It cannot mutate the mock state.
window.prototypeSnapshot = () => ({ phase: state.phase, failed: state.failed, playing: state.playing, layout: state.layout, view: state.view, panel: state.panel, activeFile: state.activeFile, draft: $('draft').value, processOpen: $('process-body').dataset.open === 'true', chatScroll: $('chat-scroll').scrollTop });
