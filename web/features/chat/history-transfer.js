'use strict';
(() => {
  let controller, ownerKey = '', request, requested = false;
  const label = text => typeof BridgeI18n === 'undefined' ? text : BridgeI18n.t(text);
  const size = bytes => {
    if (!Number.isFinite(bytes)) return label('正在计算');
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let unit = 0;
    while (bytes >= 1024 && unit < units.length - 1) { bytes /= 1024; unit++; }
    return bytes.toLocaleString(undefined, {maximumFractionDigits: unit ? 1 : 0}) + ' ' + units[unit];
  };
  const node = (tag, text, className) => {
    const element = document.createElement(tag);
    if (text) element.textContent = label(text);
    if (className) element.className = className;
    return element;
  };
  const button = (text, action) => {
    const element = node('button', text); element.type = 'button';
    element.onclick = async event => {
      try { await action(event); }
      catch (error) { status.textContent = error.message; status.hidden=false; panel.hidden = false; }
    };
    return element;
  };
  const panel = node('section', '', 'local-transfer-progress download-panel');
  panel.hidden = true; panel.setAttribute('aria-label', label('本地数据传输'));
  const head = node('div', '', 'download-head'), title = node('button', '本地数据传输', 'download-summary');
  const details = node('div', '', 'download-details');
  let collapsed = false, dragged;
  const place = () => {
    if (typeof BridgeDownload !== 'undefined') BridgeDownload.placePanel(panel,{details,summary:title,toggle,collapsed,dragged,label});
  };
  const toggle = button('收起', () => {
    collapsed = !collapsed;details.hidden = collapsed;
    toggle.textContent = label(details.hidden ? '展开' : '收起');
    toggle.setAttribute('aria-expanded', String(!details.hidden));place();
  });
  toggle.className='download-toggle';title.type='button';
  BridgeDownload.bindPanelDrag(panel,title,{place,moved:value=>{dragged=value;},toggle:()=>toggle.click()});
  title.title=label('拖动以移动下载浮窗');
  title.setAttribute('aria-live','polite');
  toggle.setAttribute('aria-expanded', 'true');
  head.append(title, toggle);
  const current = node('p', '', 'download-name'), status = node('span', '', 'download-state');
  status.setAttribute('role', 'status');
  const progress = node('progress', '', 'download-progress'); progress.max = 1;
  const remaining = node('p', '', 'download-note'), actions = node('div', '', 'download-actions');
  const pause = button('暂停', () => controller.pause());
  const resume = button('继续', async () => {
    const owner=controller,task=owner.task,state=await owner.state();
    if (owner!==controller || task!==owner.task || task?.state!=='paused') return;
    if (state.networkAvailable===false) { status.textContent=label('等待连接网关'); status.hidden=false; return; }
    if (!state.allowTransfer && !window.confirm(label('当前网络可能消耗流量，继续传输吗？'))) return;
    await owner.resume({meteredNetworkEpoch:state.allowTransfer?null:state.networkEpoch});
  });
  const cancel = button('取消传输', () => controller.cancel());
  const dismiss = button('关闭', () => controller.dismiss());
  const reopen=button('查看任务',()=>choose());
  actions.append(reopen,pause, resume, cancel, dismiss);
  const metrics=node('div','','download-metrics'),amount=node('span'),rate=node('span');metrics.append(amount,rate);
  details.append(current, status, progress, metrics, remaining, actions); panel.append(head, details);
  document.body.append(panel);
  let sample;
  function paint(task) {
    panel.hidden = !task || task.dismissed === true || task.state === 'cancelled' || ownerKey !== JSON.stringify(window.BridgeChatSyncCache?.owner);
    if (!task) return;
    const reasons = {manual:'已暂停',network:'等待可用网络',offline:'等待连接网关',space:'空间不足，已暂停',error:'传输中断，点击继续'};
    const finished=task.state==='completed',preparing=task.state==='preparing',ready=task.state==='ready',failed=task.state==='prepare-error';
    const partial=finished&&(task.failedSessions||task.incompleteSessions?.length||task.clearedItems);
    const phase=label(partial?'部分传输完成':finished?'传输完成':preparing?'正在准备会话':ready?'准备完成，等待开始':failed?'准备失败':task.state==='running'?'正在传输':reasons[task.reason]||'已暂停');
    current.textContent=task.title||'';current.title=current.textContent;current.hidden=!task.title;
    status.hidden=true;
    const done=(task.processedBytes??task.downloadedBytes??0)+(task.currentBytes||0),total=task.fullBytes||task.expectedBytes||0;
    amount.textContent=preparing?(task.preparingSessions||0)+' / '+(task.sessionCount||'—')+' '+label('个会话'):size(Math.min(done,total))+' / '+size(total);
    const now=Date.now();
    if(sample?.task!==task||task.state!=='running')sample={task,time:now,bytes:task.downloadedBytes||0,speed:0};
    else if(now-sample.time>=500){sample.speed=Math.max(0,(task.downloadedBytes-sample.bytes)*1000/(now-sample.time));sample.time=now;sample.bytes=task.downloadedBytes;}
    rate.textContent=task.state==='running'?size(sample.speed)+'/s':'';
    const notes=[];
    if(failed&&task.error)notes.push(task.error);
    if(task.clearedItems)notes.push(label('部分内容已手动清理'));
    if(task.failedSessions)notes.push(label('部分会话读取失败'));
    if(task.incompleteSessions?.length)notes.push(label('当前回合有未同步内容，稍后可补传'));
    remaining.textContent=notes.join('\n');remaining.hidden=!notes.length;
    if(preparing)progress.removeAttribute('value');else progress.value=finished?1:total?Math.min(.99,done/total):0;
    reopen.hidden=!(preparing||ready||failed);pause.hidden=task.state!=='running';resume.hidden=task.state!=='paused';
    resume.textContent=label(task.reason==='network'?'使用当前网络继续':'继续');
    cancel.hidden=finished||preparing||ready||failed;dismiss.hidden=!finished&&!failed;
    title.style.setProperty('--transfer-progress',(finished?100:total?Math.min(100,done/total*100):0)+'%');
    const detail=preparing?(task.preparingSessions||0)+'/'+(task.sessionCount||'—'):finished?'100%':!ready&&total?Math.min(99,Math.floor(done/total*100))+'%':'';
    title.textContent=phase+(detail?'  '+detail:'');
    progress.setAttribute('aria-label',phase);place();
  }
  window.addEventListener('resize',place);window.visualViewport?.addEventListener('resize',place);window.visualViewport?.addEventListener('scroll',place);
  if(typeof ResizeObserver!=='undefined'){const observer=new ResizeObserver(place);observer.observe(panel);for(const node of document.querySelectorAll('.composer'))observer.observe(node);}
  setInterval(()=>{if(!document.hidden&&controller?.task?.state==='running')paint(controller.task);},1000);

  const providers = {codex:'Codex',claude:'Claude',deepseek:'DeepSeek',zcode:'ZCode',antigravity:'Antigravity'};
  async function choose(previousSelection = []) {
    if (!controller) { requested = true; return; }
    if(!previousSelection.length&&['preparing','ready','prepare-error','selecting'].includes(controller.task?.state))previousSelection=controller.task.selection?.ids||[];
    if(['running','paused'].includes(controller.task?.state)){panel.hidden=false;collapsed=false;place();return;}
    if(document.querySelector('.local-transfer-dialog[open]'))return;
    const owner=controller;
    const dialog = node('dialog', '', 'picker local-transfer-dialog');
    dialog.setAttribute('aria-label',label('本地数据传输'));
    const heading = node('div', '', 'picker-head');
    const close = button('×', () => dialog.close()); close.setAttribute('aria-label', label('关闭')); close.className='icon-button';
    const minimize=button('最小化',()=>{dialog.close();panel.hidden=false;place();});
    minimize.className='plain';minimize.hidden=!['preparing','ready'].includes(controller.task?.state);
    const step=node('h2','选择会话');
    heading.append(step,minimize,close);
    const content = node('div'), feedback = node('p'); feedback.setAttribute('role', 'status');
    const footer = node('div', '', 'local-transfer-actions');
    dialog.append(heading, content, feedback, footer); document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), {once: true}); dialog.showModal();
    const selected = new Set(previousSelection), sessions = new Map(); let cursor, busy = false, loading = true, agent;
    const tabs = node('div', '', 'local-transfer-tabs'), count = node('p', '', 'local-transfer-count');
    tabs.setAttribute('role', 'tablist');tabs.setAttribute('aria-label', label('Agent'));
    let unavailable = [];
    const list = node('div', '', 'local-transfer-sessions');
    const group=node('div','','local-transfer-group'),location=node('span');
    let visible=[];
    function updateSelection(){
      count.textContent=label('已选择')+' '+selected.size+' '+label('个');
      next.disabled=busy||loading||!selected.size;
      selectAll.disabled=busy||loading||!visible.length;
      selectAll.textContent=label(visible.length&&visible.every(row=>selected.has(row.id))?'取消本组全选':'全选当前 Agent');
    }
    const selectAll = button('全选当前 Agent', () => {
      if (busy) return;
      const clear=visible.every(row=>selected.has(row.id));
      for (const row of visible) if(clear)selected.delete(row.id);else selected.add(row.id);
      for (const input of list.querySelectorAll('input')) input.checked=!clear;
      updateSelection();
    });
    selectAll.className='plain';selectAll.disabled=true;
    const next = button('查看下载量', async () => {
      if (busy || !selected.size || owner!==controller) return;
      busy = true; minimize.hidden=false; next.disabled = true; selectAll.disabled = true;
      feedback.textContent = label('正在准备会话…');
      try {
        const selectedChat = typeof browserNavigation === 'undefined' ? null : browserNavigation.read();
        const prepared = await controller.prepare([...selected], selectedChat?.id, page => {
          if (dialog.open) feedback.textContent = label('正在准备会话') + ' ' + (page.summary?.processed || 0) + '/' + page.sessionCount +
            (page.summary?.currentTitle ? ' · ' + page.summary.currentTitle : '');
        });
        if (dialog.open&&owner===controller) await confirm(prepared);
      } catch (error) { feedback.textContent = error.message; }
      finally { busy = false; updateSelection(); }
    });
    next.className = 'primary'; next.disabled = true;
    const retry = button('重试读取', () => load().catch(error => { feedback.textContent = error.message; retry.hidden = false; }));
    retry.hidden = true;
    group.append(location,selectAll);
    content.append(tabs,group,list,retry);footer.append(count,next);
    function draw() {
      tabs.replaceChildren();
      const totals=new Map();
      for(const row of sessions.values())totals.set(row.client,(totals.get(row.client)||0)+1);
      for(const {client} of unavailable)if(client&&!totals.has(client))totals.set(client,0);
      agent??=totals.keys().next().value;
      for (const [id,total] of totals) {
        const name=Object.hasOwn(providers,id)?providers[id]:id;
        const tab = button(name + ' (' + total + ')', () => {
          if(busy||id===agent)return;
          agent=id;draw();list.scrollTop=0;
          const active=tabs.querySelector('[aria-selected=true]');
          active.focus({preventScroll:true});active.scrollIntoView({block:'nearest',inline:'nearest'});
        });
        tab.setAttribute('role', 'tab');tab.setAttribute('aria-selected', String(agent === id));tabs.append(tab);
      }
      visible=[...sessions.values()].filter(row=>row.client===agent);
      const hosts=new Set(visible.map(row=>row.host));
      const hostName=host=>host==='local'?label('此电脑'):host||'';
      location.textContent=hosts.size===1?hostName(visible[0].host):'';
      list.replaceChildren();
      for (const session of visible) {
        const line = node('label', '', 'local-transfer-choice'), input = node('input');
        input.type = 'checkbox'; input.checked = selected.has(session.id);
        input.onchange = () => {
          if (busy) { input.checked = selected.has(session.id); return; }
          if (input.checked) selected.add(session.id); else selected.delete(session.id);
          updateSelection();
        };
        const text = node('span'), name = node('strong'); name.textContent = session.title;
        text.append(name);
        if(hosts.size>1){const host=node('small');host.textContent=hostName(session.host);text.append(host);}
        line.append(input,text);list.append(line);
      }
      updateSelection();
      const failed = unavailable.filter(item => item.client === agent);
      feedback.textContent = loading ? label('正在读取全部会话…') : failed.length ? label('部分接入读取失败，请稍后重试') :
        visible.length ? '' : label('暂无可传输的会话');
    }
    async function load() {
      retry.hidden = true;
      do {
        const page = await request('/api/history-transfer/catalog' + (cursor ? '?cursor=' + encodeURIComponent(cursor) : ''));
        if (!dialog.open||controller!==owner) return;
        for (const session of page.sessions || []) sessions.set(session.id, session);
        if(!cursor)controller.recordBatch=page.recordBatch;
        unavailable = page.unavailable || [];cursor = page.nextCursor;
        loading = !!cursor; draw();
      } while (cursor);
    }
    async function confirm(prepared) {
      const state=await owner.state();
      if(!dialog.open||owner!==controller)return;
      step.textContent=label('确认下载量');
      content.replaceChildren();footer.replaceChildren();
      const values=node('dl','','local-transfer-sizes');
      const metric=(name,value)=>values.append(node('dt',name),node('dd',value));
      metric('已选会话',String(selected.size||owner.task.sessionCount||0));
      if(Number.isFinite(state.freeBytes))metric('本机可用空间',size(state.freeBytes));
      const offline=state.networkAvailable===false;
      metric('当前网络',label(offline?'未连接':state.allowTransfer?'允许传输':'需要确认'));
      content.append(node('span','预计最多下载','muted'),node('strong',size(prepared.downloadBytes),'local-transfer-total'),
        node('small','已完整保存的内容会自动跳过。','muted'),values);
      const partial=Number.isFinite(state.freeBytes)&&state.freeBytes<prepared.downloadBytes;
      const warnings=[];
      if(!offline&&!state.allowTransfer)warnings.push(label('使用当前网络可能消耗移动数据。'));
      if(partial)warnings.push(label('空间还差')+' '+size(prepared.downloadBytes-state.freeBytes));
      if(prepared.failedSessions)warnings.push(label('部分会话读取失败')+' ('+prepared.failedSessions+')');
      if(prepared.warnings?.length)warnings.push(label('当前回合有未同步内容，稍后可补传')+' ('+prepared.warnings.length+')');
      feedback.textContent=warnings.join('\n');
      const action=partial?(state.allowTransfer?'先传一部分':'使用当前网络先传一部分'):(state.allowTransfer?'开始传输':'使用当前网络开始传输');
      const start=button(offline?'重新检查网络':action,async()=>{
        if(owner!==controller||owner.task?.manifestId!==prepared.id)return;
        start.disabled=back.disabled=true;
        try {
          if(offline)return await confirm(prepared);
          await owner.start(prepared,{meteredNetworkEpoch:state.allowTransfer?null:state.networkEpoch});
          dialog.close();
        } catch (error) { feedback.textContent=error.message; }
        finally {start.disabled=back.disabled=false;}
      });
      start.className='primary';
      const back=button('调整选择',()=>{
        if(owner!==controller)return;
        dialog.close();
        if(owner.task?.state==='ready')owner.task.state='selecting';
        panel.hidden=true;void choose([...selected]);
      });
      back.className='plain';footer.append(back,start);
    }
    try {
      if(controller.task?.state==='preparing'){
        content.replaceChildren(node('p','正在准备会话，可以最小化后继续聊天'));footer.replaceChildren();
        const prepared=await controller.preparing;
        if(dialog.open&&prepared)await confirm(prepared);
      }else if(controller.task?.state==='ready'&&controller.task.prepared){
        await confirm(controller.task.prepared);
      }else await load();
    }catch(error){feedback.textContent=error.message;retry.hidden=false;}
  }
  async function connect(api, {open = false} = {}) {
    requested ||= open;
    const cache = window.BridgeChatSyncCache, native = window.CodexBridgeNativeOffline;
    if (!cache?.owner || !native) return;
    request = api;
    const key = JSON.stringify(cache.owner);
    if (ownerKey !== key) {
      document.querySelector('.local-transfer-dialog[open]')?.close();
      if (controller) await controller.pause('auth').catch(() => {});
      panel.hidden = true;
      ownerKey = key;
      const owner = {...cache.owner};
      controller = new HistoryTransferTask({
        request: (...args) => request(...args), changed: paint,
        native: (type, fields) => {
          if (JSON.stringify(cache.owner) !== key) return Promise.reject(Error(label('请重新连接网关')));
          return native.request({type, ...owner, ...fields});
        },
      });
      try { await controller.restore(); } catch { /* Older phone builds keep ordinary chat available. */ }
    }
    if (requested) { requested = false; await choose(); }

  }
  window.addEventListener('codexbridge-native-offline-state', event => {
    if (controller && typeof event.detail?.networkAvailable === 'boolean')
      void controller.network(event.detail).catch(() => {});
  });
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && controller) controller.state().then(state => controller.network(state)).catch(() => {});
  });
  const pauseForLogin = () => {
    document.querySelector('.local-transfer-dialog[open]')?.close();
    panel.hidden = true;
    if (controller) void controller.pause('auth').catch(() => {});
  };
  document.addEventListener('bridge-auth-lost', pauseForLogin);
  document.addEventListener('bridge-logged-out', pauseForLogin);
  window.BridgeHistoryTransfer = {connect, open: choose, size};
})();
