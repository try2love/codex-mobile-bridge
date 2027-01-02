'use strict';

// The index is local to the gateway. Only a deliberate search, URL submission
// or choice of recording may make a public network request.
function readerDiscovery({node, button, list, footer, alive, bytes, preview, halt, install, audition, stock}) {
  const t = BridgeI18n.t, icon = BridgeUIIcons.create;
  const github = 'https://github.com/';
  const repoName = /^[\w-]{1,100}\/[\w.-]{1,100}$/;
  const slug = s => s.normalize('NFKC').toLowerCase().replace(/[^\p{L}\p{N}]/gu,'');
  let query = '', directory, remote, request, library;
  const panel = node('div','voice-install');
  panel.hidden = true;
  footer.prepend(panel);

  function cancel(keepSelection=false) {
    request?.abort();
    request = null;
    if (remote) remote.pending = false;
    panel.hidden = true;
    if (!keepSelection) panel.replaceChildren();
  }
  function begin() {
    halt();
    cancel();
    request = new AbortController();
    return request.signal;
  }
  async function get(body, signal) {
    const controller = new AbortController();
    const abort = () => controller.abort();
    const timer = setTimeout(abort, 30000);
    signal.addEventListener('abort',abort,{once:true});
    try {
      return await readerSource(body,controller.signal,()=>!signal.aborted && alive()) || {};
    } catch { return {state:'failed'}; }
    finally {
      signal.removeEventListener('abort',abort);
      clearTimeout(timer);
    }
  }
  function source(project) {
    const a = node('a','voice-credit',project.repo);
    a.href = github + project.repo + (project.license ? '/blob/'+project.revision+'/'+project.license : '');
    a.target = '_blank';
    a.rel = 'noopener noreferrer';
    return a;
  }
  function title(name, tone) {
    const wrap = node('span','voice-name');
    wrap.append(node('strong','',name));
    if (tone) wrap.append(node('small','',tone));
    return wrap;
  }
  function avatar(name) {
    const el = node('span','voice-avatar');
    el.dataset.tint = String([...name].reduce((i,c)=>i+c.codePointAt(0),0)%7);
    el.append(icon('audioWave'));
    return el;
  }
  function listen(project,item) {
    const play = button('',()=>preview({ticket:project.ticket,id:item.id},item,play));
    play.classList.add('voice-listen');
    play.setAttribute('aria-label',t('听原声')+' · '+[item.group,item.name].filter(Boolean).join(' · '));
    play.append(icon('readPlay'),icon('audioStop'));
    return play;
  }
  function voices(project) {
    const groups = new Map();
    for (const item of project.items) {
      const label = item.group || project.repo.split('/').pop();
      if (!groups.has(label)) groups.set(label,[]);
      groups.get(label).push(item);
    }
    return [...groups].map(([label,items])=>({label,project,
      items:items.sort((a,b)=>Number(b.primary)-Number(a.primary))}));
  }
  function groupRow({project,label,items}, term='') {
    const {tone,keywords} = items[0];
    const matches = !term || [label,tone,keywords].some(s=>s && slug(s).includes(term)) ? items :
      items.filter(item=>[label,keywords,''].some(s=>slug((s || '')+item.name).includes(term)));
    if (!matches.length) return;
    const row = node('div','voice-result');
    const choose = button('',()=>detail(project,label,items,matches[0]));
    choose.classList.add('voice-open');
    const whole = matches.length === items.length;
    choose.append(avatar(label), title(label,whole && tone || matches[0].name),
      node('span','voice-count',t(whole ? '{count} 种语气' : '{count} 个匹配').replace('{count}',matches.length)));
    row.append(choose,listen(project,matches[0]));
    return row;
  }
  const problems = {
    unpaired:'录音和文字不同名，请到来源核对配文',
    weights:'只有模型文件。可从原工具导出一段录音，再到「管理」导入。',
    audio:'有录音，缺少同名配文',
    empty:'未找到带文字的参考录音',missing:'找不到公开仓库',invalid:'请输入公开的 GitHub 仓库链接',
    limited:'下载站暂时限制访问，请稍后重试',busy:'网关正忙，请稍后继续',
    wave:'请选择 2 到 10 秒的清晰 WAV 录音',expired:'目录已过期，请重新读取'
  };
  const problem = result => t(problems[result.reason] || problems[result.state] || '无法读取链接，请稍后重试');
  function results(target) {
    target.replaceChildren();
    const found = node('div'), others = node('details','voice-other'), seen = new Set();
    for (const p of remote.projects.filter(Boolean)) {
      if (p.revision && seen.has(p.revision)) continue;
      seen.add(p.revision);
      if (p.state === 'listed') {
        found.append(source(p),...voices(p).map(v=>groupRow(v)));
      } else {
        const row = node('div','voice-report');
        row.append(source(p),node('small','',problem(p)));
        if (!p.reason) row.append(button('重试',()=>search(target,p.repo)));
        (['empty','weights'].includes(p.reason) ? others : found).append(row);
      }
    }
    if (found.childElementCount) target.append(found);
    if (others.childElementCount) {
      others.prepend(node('summary','',t('未找到可直接添加的录音 · {count} 个项目').replace('{count}',others.childElementCount)));
      target.append(others);
    }
    if (remote.pending) target.append(node('p','muted',t('正在检查公开目录…')));
    else if (remote.error) target.append(node('p','muted',remote.error));
    else if (!seen.size) target.append(node('p','muted',t('没有找到相关公开项目')));
    else if (remote.partial) target.append(node('p','muted',t('只返回了部分结果，请稍后重试')));
  }
  async function search(target, repo) {
    const signal = begin();
    remote = {projects:[],pending:true};
    results(target);
    const response = repo ? {repos:[repo]} : await get({search:query},signal);
    if (signal.aborted || !alive()) return;
    remote.partial = response.partial;
    const repos = response.repos?.filter(value=>repoName.test(value)).slice(0,5);
    if (!repos) remote.error = problem(response);
    let cursor = 0, limited = false;
    async function inspect() {
      while (repos && cursor < repos.length && !signal.aborted && !limited) {
        const index = cursor++, name = repos[index];
        const p = await get({url:github+name},signal);
        if (signal.aborted || !alive()) return;
        remote.projects[index] = {...p,repo:name};
        limited = p.state === 'limited' || limited;
        results(target);
      }
    }
    await Promise.all([inspect(),inspect()]);
    if (signal.aborted || !alive()) return;
    remote.pending = false;
    results(target);
    if (repo && remote.projects[0]?.state === 'listed') {
      const groups = voices(remote.projects[0]);
      if (groups.length === 1) detail(groups[0].project,groups[0].label,groups[0].items,groups[0].items[0]);
    }
  }
  function draw() {
    const signal = begin();
    const form = node('form','voice-source'), input = node('input');
    input.type = 'search';
    input.placeholder = t('搜索音色、语气或粘贴链接');
    input.setAttribute('aria-label',input.placeholder);
    input.autocomplete = 'off';
    input.maxLength = 256;
    input.value = query;
    const matches = node('div'), action = node('div'), hits = node('div','voice-sources');
    hits.setAttribute('aria-live','polite');
    form.append(icon('search'),input);
    list.replaceChildren(form,matches,action,hits);
    list.scrollTop = 0;
    function filter() {
      const term = slug(query);
      const link = /^https:\/\/github\.com\/([\w-]+\/[\w.-]+)\/?$/i.exec(query)?.[1]?.replace(/\.git$/i,'');
      matches.replaceChildren();
      action.replaceChildren();
      hits.replaceChildren();
      const groups = directory?.flatMap(voices) || [];
      const rows = groups.filter(g=>!link || g.project.repo.toLowerCase() === link.toLowerCase())
        .map(v=>groupRow(v,link ? '' : term)).filter(Boolean);
      if (rows.length) {
        const heading = node('h3','voice-heading',t(query ? '匹配的音色' : '参考音色'));
        if (!query) heading.append(node('span','',t('{voices} 个声音 · {count} 段原声')
          .replace('{voices}',rows.length).replace('{count}',groups.reduce((n,g)=>n+g.items.length,0))));
        matches.append(heading,...rows);
      }
      if (!query) {
        if (rows.length) matches.append(node('p','muted',t('点播放听原声，点名称选语气。')));
        else if (library.bases.some(b=>b.id==='zipvoice')) {
          if (directory) matches.append(button('重新读取音色目录',()=>{ directory=null; draw(); }));
          else matches.append(node('p','muted',t('正在读取音色…')));
        }
        stock(action);
        return;
      }
      const valid = /^[\p{L}\p{N}，、 ·._-]{1,48}$/u.test(query) && term &&
        !/^(?:github_pat_|gh[pousr]_|sk-|eyJ)|[0-9a-z]{24,}/i.test(query);
      if (!link && !valid) {
        action.append(node('p','muted',t('请输入简短的公开名称或 GitHub 项目主页链接')));
        return;
      }
      const line = node('div','voice-uplink');
      const go = button(link ? '读取' : '搜索',()=>{ input.blur(); go.disabled = true; void search(hits,link).finally(()=>{go.disabled=false;}); });
      go.disabled = !!remote?.pending;
      go.prepend(icon(link ? 'refresh' : 'globe'));
      line.append(title(t(link ? '公开项目' : '联网搜索'),link || t('搜 GitHub 并检查前 5 个目录')),go);
      action.append(line);
      if (remote) results(hits);
    }
    // Typing only filters the local index. It never submits to a search engine.
    input.oninput = () => {
      halt();
      if (remote) cancel();
      remote = null;
      query = input.value.trim();
      filter();
    };
    form.onsubmit = event=>{ event.preventDefault(); input.blur(); };
    filter();
    if (!directory && library.bases.some(b=>b.id==='zipvoice')) {
      void get({catalog:true},signal).then(index=>{
        if (!signal.aborted && alive()) {
          directory = index.projects || [];
          if (!remote) filter();
        }
      });
    }
  }
  function detail(project,label,items,chosen) {
    begin();
    const back = button('返回',draw);
    back.classList.add('voice-back');
    back.prepend(icon('chevronRight'));
    const hero = node('div','voice-hero');
    hero.append(avatar(label),title(label,chosen.tone));
    const terms = node('p','muted',t(project.terms || '请先核对原声和配文，确认有权使用。')+' ');
    terms.append(source(project));
    list.replaceChildren(back,hero,terms);
    const rows = node('div','voice-styles');
    const select = async item => {
      const signal = begin();
      for (const option of rows.children) option.firstChild.setAttribute('aria-pressed',String(option.item === item));
      const name = [item.group,item.name].filter(Boolean).join(' · ');
      const selection = {name,url:github+project.repo};
      panel.hidden = false;
      const state = node('div','voice-checking',t('正在核对录音与配文…'));
      state.setAttribute('role','status');
      panel.append(state);
      const checked = await get({ticket:project.ticket,check:item.id},signal);
      if (signal.aborted || !alive()) return;
      if (checked.state !== 'checked') {
        const reload = checked.state === 'expired';
        state.textContent = problem(checked);
        state.append(button(reload ? '重新读取' : '重试',()=>{
          if (!reload) return select(item);
          directory=null;
          remote=null;
          draw();
        }));
        return;
      }
      const base = library.bases.find(b=>b.id==='zipvoice');
      if (!base) { state.textContent=t('当前设备缺少离线朗读引擎'); return; }
      const added = library.users.find(u=>u.name===name && u.base===base.id);
      const size = bytes((base.ready ? 0 : base.bytes) + checked.bytes);
      const clip = node('details','voice-words');
      clip.append(node('summary','',t('参考录音 · {seconds} 秒').replace('{seconds}',checked.seconds)),
        node('p','',checked.words));
      const line = node('div','voice-heading');
      line.append(clip, node('span','',base.ready ? size : t('首次含基础包，约 {size}').replace('{size}',size)));
      const sourceId = {ticket:project.ticket,id:item.id,sample:false};
      const download = button('安装',()=>install(sourceId,selection),'acquire');
      download.className = 'primary';
      download.prepend(icon('download'));
      if (added && base.ready) {
        const local = button('试听本机同名音色',()=>audition('pack:user:'+added.id));
        panel.replaceChildren(line,local,download);
      } else panel.replaceChildren(line,download);
    };
    for (const item of items) {
      const row = node('div','voice-style');
      row.item = item;
      const choose = button('',()=>void select(item));
      choose.classList.add('voice-open');
      choose.append(node('span','voice-tick','✓'), title(item.name), node('span','voice-count',bytes(item.bytes)));
      row.append(choose,listen(project,item));
      rows.append(row);
    }
    list.append(rows);
    list.scrollTop = 0;
    void select(chosen);
  }
  return {
    show(data) { library=data; draw(); },
    cancel,
    resume() { panel.hidden = !panel.childElementCount; },
    clear() { directory=null; remote=null; },
    reload(link) { directory=null; remote=null; query=link || ''; draw(); }
  };
}
