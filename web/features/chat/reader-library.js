'use strict';

// System engines sometimes return the same speaker once per locale. A locale
// by itself is not a distinct voice. Keep the saved identifier when possible.
function readerSystemVoices(items, current) {
  const voices = new Map();
  const language = /^(?:中文|普通话|简体中文|繁[体體]中文|英语|英文|英語|汉语|國語|Chinese|Mandarin|English|zh|en)(?:[ （(_-].*|简体|繁[体體]|ZH)?$/iu;
  const locale = document.documentElement.lang;
  const used = new Set();
  for (const {id,name,lang} of items || []) {
    if (!id || !name || used.has(id) || id.length > 180 || !/^(zh|en)([-_]|$)/i.test(lang)) continue;
    const label = name.trim();
    if (!label || label === lang || language.test(label)) continue;
    used.add(id);
    const key = label.toLowerCase(), old = voices.get(key);
    if (!old || 'system:'+id === current || (lang === locale && 'system:'+old.id !== current))
      voices.set(key,{id,name:label});
  }
  return [...voices.values()].sort((a,b)=>a.name.localeCompare(b.name));
}

// Single picker shared by Settings and the playback strip. Only Done changes
// playback preferences. Imports, exports and removal need a native confirmation.
function openReaderLibrary({root,apply,library,route,current,choices,owner,online,save,selected,installed}) {
  const t = BridgeI18n.t;
  const reader = window.BridgeReadAloud;
  const editable = online && !!owner;
  const canManage = online && !!window.BridgeVoiceDevice?.voiceFiles;
  const node = (tag,cls,text) => {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text != null) el.textContent = text;
    return el;
  };
  function button(label, action, op) {
    const el = node('button','plain',t(label));
    el.type = 'button';
    el.onclick = action;
    if (op) el.dataset.voiceGesture = op;
    return el;
  }
  const bytes = n => n > 1048576 ? (n/1048576).toFixed(1)+' MB' : Math.ceil(n/1024)+' KB';
  const dialog = node('dialog','picker reader-library');
  dialog.setAttribute('aria-label',t('朗读音色'));
  const header = node('div','picker-head');
  const tabs = node('div','voice-tabs');
  const list = node('div','voice-list');
  const footer = node('div','voice-footer');
  const info = node('div','voice-status');
  info.setAttribute('role','status');
  const scope = node('select');
  scope.setAttribute('aria-label',t('使用范围'));
  const levels = {once:'仅本次',chat:'当前聊天',agent:'当前智能体',default:'此电脑默认'};
  for (const [key,label] of Object.entries(levels)) {
    if (key === 'once' ? !root : !editable || key !== 'default' && !route) continue;
    scope.add(new Option(t(label),key));
  }
  if (editable) scope.value = route ? 'chat' : 'default';
  scope.hidden = !scope.options.length;
  const speed = node('select');
  speed.setAttribute('aria-label',t('朗读倍速'));
  for (const rate of reader.rates) speed.add(new Option(rate+'×',String(rate)));
  speed.value = String(reader.speed);
  let data,voice = current,tab = 'local',job,stopAudio,catalog,group='',url='',busy=false,request;
  let sampleEpoch = 0;
  const alive = () => dialog.open && (!root || root.isConnected) && window.BridgeChatSyncCache?.owner === owner;
  const notice = label => { info.textContent = t(label); };
  const base = id => data.bases.find(item => item.id === id);
  function halt() {
    sampleEpoch++;
    stopAudio?.();
    stopAudio = null;
    request?.abort();
    request = null;
    list.querySelectorAll('.playing').forEach(item=>item.classList.remove('playing'));
  }
  const close = () => dialog.close();
  const done = button('完成',()=>{
    if (busy || !alive() || !data || !installed(data,voice)) return;
    if (!save(root,scope.value,voice)) { notice('无法保存，请先清理不再使用的聊天音色设置'); return; }
    reader.saveRate(Number(speed.value));
    document.dispatchEvent(new Event('bridge-reader-saved'));
    halt();
    apply?.(selected(root,data));
    close();
  });
  done.className = 'primary';
  const cancel = button('取消', close);
  header.append(cancel,node('h2','',t('朗读音色')),done);
  const controls = node('div','voice-controls');
  const preview = button('试听',()=>audition(voice));
  const sampleText = node('input');
  sampleText.placeholder = t('自定义试听文本');
  sampleText.setAttribute('aria-label',sampleText.placeholder);
  sampleText.maxLength = 120;
  sampleText.onkeydown = event => {
    if (event.key === 'Enter' && !event.isComposing) {
      sampleText.blur();
      audition(voice);
    }
  };
  const inherit = button('跟随上级设置',()=>{
    if (!alive() || !save(root,scope.value,null)) return;
    document.dispatchEvent(new Event('bridge-reader-saved'));
    apply?.(selected(root,data));
    close();
  });
  scope.onchange = () => { inherit.hidden = !Object.hasOwn(choices,route?.[scope.value] || scope.value); };
  scope.onchange();
  controls.append(preview,speed,scope);
  footer.append(info,controls,inherit);
  dialog.append(header,tabs,list,footer);
  document.body.append(dialog);
  dialog.showModal();
  const events = new AbortController();
  dialog.addEventListener('close',()=>{
    halt();
    job?.cancel();
    events.abort();
    dialog.remove();
  },{once:true});
  document.addEventListener('visibilitychange',()=>{ if (document.hidden) halt(); },{signal:events.signal});
  window.addEventListener('bridge-chat-foreground',()=>{ if (window.BridgeChatForeground === false) halt(); },{signal:events.signal});
  speed.onchange = () => audition(voice);
  function lock(value) {
    busy = value;
    done.disabled = busy || !data || !installed(data,voice) || !scope.value;
    controls.hidden = !data;
    inherit.disabled = busy;
    tabs.inert = busy;
    list.inert = busy;
    preview.disabled = speed.disabled = scope.disabled = busy;
  }
  function check() {
    for (const choice of list.querySelectorAll('[data-reader-voice]')) {
      choice.setAttribute('aria-pressed',String(voice === choice.dataset.readerVoice));
    }
    lock(false);
  }
  function audition(id) {
    if (!data || busy || !installed(data,id)) return;
    halt();
    voice = id;
    check();
    const epoch = sampleEpoch;
    const target = [...list.querySelectorAll('[data-reader-voice]')].find(item=>item.dataset.readerVoice === id);
    target?.classList.add('playing');
    notice('正在试听…');
    stopAudio = reader.preview(id,data.speakers.length ? 'pack:kokoro:0' : '',Number(speed.value),status=>{
      if (!alive() || sampleEpoch !== epoch) return;
      target?.classList.remove('playing');
      notice(status === 'end' ? '' : id.startsWith('pack:') ? '试听失败，请检查音色和基础包' : '本机暂时没有可用的系统朗读声音');
    },sampleText.value.trim());
  }
  function row(title,detail,...actions) {
    const entry = node('div','voice-row');
    const name = node('div','voice-name');
    name.append(node('strong','',title));
    if (detail) name.append(node('small','',detail));
    entry.append(name,...actions);
    list.append(entry);
    return entry;
  }
  function choice(id,title,detail) {
    const choose = button('',()=>audition(id));
    choose.dataset.readerVoice = id;
    choose.classList.add('voice-choice');
    const text = node('span','voice-name');
    text.append(node('strong','',title));
    if (detail) text.append(node('small','',detail));
    choose.append(window.BridgeUIIcons.create('speak'),text,node('span','voice-check','✓'));
    list.append(choose);
  }
  const baseNames = {chaowen:'轻量中文 · 超文',kokoro:'Kokoro',zipvoice:'ZipVoice'};
  const baseLabel = id => t(baseNames[id] || id);
  function installButton(id, target) {
    return button('下载',()=>run('acquire',{base:id},target),'acquire');
  }
  function local() {
    list.append(sampleText);
    const system = readerSystemVoices(data.system,voice);
    if (data.users.length + data.speakers.length + system.length > 10) {
      const search = node('input');
      search.type = 'search';
      search.placeholder = t('搜索音色');
      search.setAttribute('aria-label',search.placeholder);
      search.oninput = () => {
        const query = search.value.toLowerCase().trim();
        for (const item of list.querySelectorAll('.voice-choice,.voice-row')) {
          item.hidden = !item.textContent.toLowerCase().includes(query);
        }
      };
      list.append(search);
    }
    choice('',t('跟随系统'),t('本机朗读'));
    for (const item of data.users) {
      const text = item.base === 'zipvoice' ? t('参考音色') : t('自定义音色');
      if (base(item.base)?.ready) choice('pack:user:'+item.id,item.name,text);
      else if (online && base(item.base)) row(item.name,t('需下载')+' '+baseLabel(item.base)+' · '+bytes(base(item.base).bytes),
        installButton(item.base,'pack:user:'+item.id));
    }
    if (base('chaowen')?.ready) choice('pack:chaowen',baseLabel('chaowen'),t('英文使用其他本机音色'));
    for (const item of system) choice('system:'+item.id,item.name,t('系统音色'));
    data.speakers.forEach((name,index)=>choice('pack:kokoro:'+index,name.replaceAll('_',' '),'Kokoro'));
    if (canManage && !data.users.length && !data.bases.some(item=>item.ready)) {
      list.append(button('浏览离线音色',()=>show('discover')));
    }
  }
  function details({wave,options}, submit) {
    list.inert = false;
    list.replaceChildren();
    info.textContent = '';
    if (Array.isArray(options) && options.length) {
      const selection = node('select');
      selection.setAttribute('aria-label', t('选择音色'));
      options.forEach((label, i) => selection.add(new Option(label,String(i))));
      list.append(node('h3','',t('选择音色')),selection,
        button('取消',()=>submit(null)),button('导入',()=>{
          list.inert = true;
          submit({choice:selection.selectedIndex});
        }));
      return;
    }
    const name = node('input');
    name.placeholder = t('音色名称');
    name.maxLength = 48;
    const transcript = node('textarea');
    transcript.maxLength = 180;
    transcript.placeholder = t('录音中说的原文');
    list.append(name);
    if (wave) list.append(transcript);
    const accept = button('导入',()=>{
      if (!name.value.trim() || wave && !transcript.value.trim()) return notice('请补全音色信息');
      list.inert = true;
      submit({name:name.value.trim(),transcript:transcript.value.trim()});
    });
    list.append(button('取消',()=>submit(null)),accept);
  }
  function run(op,args,target) {
    if (!alive() || busy || !canManage) return;
    halt();
    lock(true);
    notice('等待本机确认…');
    job = openVoiceFile(op,args,{
      current:alive,details,
      progress(phase,ratio){info.textContent=voiceFileProgress(phase,ratio);},
      finish(kind,raw){
        job = null;
        let result;
        try { result = JSON.parse(raw); } catch {}
        const state = result?.state;
        if (state === 'available') {
          if (op === 'erase' && (args.item === voice.split(':').at(-1) || !installed(result,voice))) voice = '';
          const added = result.user ? 'pack:user:'+result.user :
            result.installed === 'chaowen' ? 'pack:chaowen' : result.installed === 'kokoro' ? 'pack:kokoro:0' : '';
          if (op !== 'erase') tab = 'local';
          void refresh(target || added,result.existing);
          return;
        }
        show(tab);
        const errors = {cancelled:'',exported:'音色已导出',wave:'请选择 2 到 10 秒的清晰 WAV 录音',
          words:'请检查录音原文',name:'请检查音色名称',busy:'已有下载任务，请稍后重试',full:'音色库已满',
          duplicate:'已有同名音色，请换个名称',expired:'请重新读取链接',mismatch:'音色包与当前引擎不兼容'};
        notice(errors[state] ?? (op === 'acquire' ? '下载失败，请检查连接后重试' : '无法处理此音色文件'));
      }
    });
    if (!job) { lock(false); notice('请在手机应用中重试'); }
  }
  function mine() {
    list.append(button('从文件导入',()=>run('import',{}),'import'),
      node('p','muted',t('支持音色 ZIP、WAV 和 Kokoro 音色向量（PT、BIN、SafeTensors）。')));
    for (const user of data.users) {
      row(user.name,baseLabel(user.base)+' · '+bytes(user.bytes),
        button('导出',()=>run('export',{item:user.id}),'export'),
        button('删除',()=>run('erase',{item:user.id}),'erase'));
    }
    const ready = data.bases.filter(item=>item.ready);
    if (ready.length) list.append(node('h3','',t('共享基础包')));
    for (const item of ready) {
      const count = data.users.filter(user=>user.base === item.id).length;
      row(baseLabel(item.id),bytes(item.storage)+(count ? ' · '+t('{count} 个音色使用').replace('{count}',count) : ''),
        button('删除',()=>run('erase',{item:item.id}),'erase'));
    }
  }
  function show(next) {
    halt();
    tab = next;
    info.textContent = '';
    for (const button of tabs.children) button.setAttribute('aria-pressed',String(button.dataset.tab === tab));
    list.replaceChildren();
    if (tab === 'local') local();
    else if (tab === 'mine') mine();
    else discover();
    list.scrollTop = 0;
    check();
  }
  async function refresh(added,existing) {
    lock(true);
    try {
      const result = await library(true);
      if (!alive()) return close();
      if (result?.state !== 'available') throw Error();
      data = result;
      show(tab);
      if (added && installed(data,added)) {
        audition(added);
        list.querySelector('.voice-choice[aria-pressed=true]')?.scrollIntoView({block:'nearest'});
      }
      else if (added) notice('下载对应基础包后即可试听');
      else if (!installed(data,voice)) { voice = ''; check(); notice('所选音色不可用，已改用系统朗读'); }
      if (existing) notice('此音色已在本机');
    } catch {
      list.replaceChildren(button('重试',()=>void refresh()));
      list.inert = false;
      notice('暂时无法读取本机音色');
    }
  }
  for (const [key,title] of Object.entries({local:'已安装',discover:'发现',mine:'管理'})) {
    if (key !== 'local' && !canManage) continue;
    const item = button(title,()=>show(key));
    item.dataset.tab = key;
    tabs.append(item);
  }
  void refresh();

  async function readProject() {
    halt();
    lock(true);
    notice('正在读取音色…');
    const query = request = new AbortController();
    const timer = setTimeout(()=>query.abort(),45000);
    try {
      const result = await readerSource({url},query.signal,alive);
      if (!alive()) return;
      if (result.state !== 'listed') {
        const errors = {empty:'未找到带文字的参考录音',missing:'找不到公开仓库',invalid:'请输入公开的 GitHub 仓库链接',
          limited:'下载站暂时限制访问，请稍后重试'};
        notice(errors[result.state] || '无法读取链接，请稍后重试');
        return;
      }
      catalog = result;
      group = catalog.items[0].group;
      show('discover');
    } catch { notice('无法读取链接，请稍后重试'); }
    finally { clearTimeout(timer); lock(false); }
  }

  function discover() {
    const form = node('form','voice-source');
    const field = node('input');
    field.type = 'url';
    field.placeholder = t('粘贴 GitHub 仓库链接');
    field.setAttribute('aria-label',field.placeholder);
    field.autocomplete = 'off';
    field.maxLength = 320;
    field.value = url;
    const read = () => {
      url = field.value.trim();
      if (!url) return field.focus();
      void readProject();
    };
    form.append(field,button('读取',read));
    form.onsubmit = event => { event.preventDefault(); read(); };
    list.append(form);
    if (catalog) {
      const groups = [...new Set(catalog.items.map(item=>item.group))];
      if (groups.length > 1) {
        const roles = node('select');
        roles.setAttribute('aria-label',t('角色'));
        for (const label of groups) roles.add(new Option(label || t('其他录音'),label));
        roles.value = group;
        roles.onchange = () => { group = roles.value; show(tab); };
        list.append(roles);
      }
      const shared = base('zipvoice');
      if (!shared) return;
      list.append(node('p','muted',t('根据参考录音在本机合成，声音可能与原声不同。')));
      if (!shared.ready) list.append(node('p','muted',t('首次下载包含共享基础包')+' · '+bytes(shared.bytes)));
      for (const item of catalog.items.filter(item=>item.group === group).sort((a,b)=>Number(b.primary)-Number(a.primary))) {
        const source = {ticket:catalog.ticket,id:item.id,sample:false};
        row(item.name,bytes(item.bytes),button('听原声',()=>sample(source,item)),
          button('下载',()=>run('acquire',{base:'reference',source}),'acquire'));
      }
      list.append(button('返回音色推荐',()=>{catalog=null;show(tab);}));
      return;
    }
    for (const item of data.bases) {
      if (item.ready || item.id === 'zipvoice') continue;
      const label = item.id === 'kokoro' ? '多音色 · 中英文' : '轻量 · 中文';
      row(baseLabel(item.id),t(label)+' · '+bytes(item.bytes),installButton(item.id));
    }
    if (data.bases.every(item=>item.ready || item.id==='zipvoice')) list.append(node('p','muted',t('推荐音色已全部安装')));
  }

  // Replay a single original reference on demand, before downloading a model.
  async function sample(source,item) {
    halt();
    const epoch = sampleEpoch, query = request = new AbortController();
    const valid = () => alive() && epoch === sampleEpoch && !query.signal.aborted;
    notice('正在加载原声…');
    try {
      const context = new AudioContext();
      stopAudio = () => { void context.close(); };
      await context.resume();
      if (item.bytes > 4*1024*1024 || !Number.isSafeInteger(item.bytes)) throw Error();
      const buffer = new Uint8Array(item.bytes);
      for (let offset = 0; offset < item.bytes;) {
        const payload = await readerSource({...source,sample:true,offset},query.signal,valid);
        if (!valid()) return;
        if (payload.state !== 'ready' || payload.offset !== offset || payload.size !== item.bytes || !payload.data) throw Error();
        const bytes = Uint8Array.from(atob(payload.data),char=>char.charCodeAt(0));
        if (!bytes.length) throw Error();
        buffer.set(bytes,offset);
        offset += bytes.length;
      }
      const audio = await context.decodeAudioData(buffer.buffer);
      if (!valid()) return;
      const clip = context.createBufferSource();
      clip.buffer = audio;
      clip.connect(context.destination);
      clip.onended = () => { if (valid()) { halt(); notice(''); } };
      clip.start();
      notice('正在播放原声…');
    } catch { if (valid()) { halt(); notice('无法播放原声，请重新读取链接'); } }
  }
}
