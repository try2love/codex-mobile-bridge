(function mountNativeLayout() {
  if (document.documentElement.classList.contains('bridge-mobile')) return;
  const app = document.getElementById('app');
  if (!app) {
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mountNativeLayout, {once:true});
    return;
  }
  // WKWebView's document-end hook can precede stylesheet readiness on a cold load.
  // Mark the native shell first so navigation can give it ownership of the menu.
  document.documentElement.classList.add('bridge-mobile');
  // Reuse a same-origin sheet: the gateway intentionally disallows inline styles.
  const layoutRules = [
    '.bridge-mobile .phone-header { min-height: 56px; padding: 4px 64px 4px 16px; }',
    '.bridge-mobile.bridge-authenticated .phone-header { display: none !important; }',
    '.bridge-mobile aside { padding-top: 0; }',
    '.bridge-mobile:not([data-theme=dark]) :is(aside,.ds-list,.client-swipe-preview,.client-swipe-page){background-color:var(--page)}',
    '.bridge-mobile .channel-option span:nth-child(2){min-width:0;white-space:normal;overflow-wrap:anywhere;text-align:start}',
    '.bridge-mobile .list-heading { min-height: 56px; padding-right: 48px; }',
    '.bridge-mobile .list-heading button { height: 48px; display: inline-flex; align-items: center; justify-content: center; margin: 0; }',
    '.bridge-mobile .chat-head { min-height: 56px; padding: 4px 64px 4px 8px; gap: 6px; }',
    '.bridge-mobile .chat-head .appearance-button, .bridge-mobile .list-actions .appearance-button, .bridge-mobile .list-more { display: none !important; }',
    '.bridge-mobile #back { width: 40px; height: 48px; padding: 8px; margin-left: 0; flex: none; }',
    '.bridge-mobile .sidebar-foot:not(.client-functions) { order: 99; flex: none; min-height: 44px; padding: 2px 16px max(4px, env(safe-area-inset-bottom)); background: var(--page); }',
    '.bridge-mobile:not(.bridge-authenticated) .sidebar-foot { display: none; }',
    '.bridge-mobile body.chat-detail > .sidebar-foot { display: none; }',
    '.bridge-mobile body.chat-detail .composer { padding-bottom: max(8px, env(safe-area-inset-bottom)); }',
    '.bridge-mobile .sidebar-foot #logout { display: none; }',
    '.bridge-mobile .sidebar-foot:not(.client-functions) button, .bridge-mobile .sidebar-foot:not(.client-functions) a { min-height: 40px; display: inline-flex; align-items: center; text-decoration: none; }',
    '.bridge-mobile .sidebar-foot > span { display: none; }',
    '.bridge-mobile .composer { padding-bottom: 8px; }',
    '.bridge-mobile input:not([type=checkbox]):not([type=radio]), .bridge-mobile textarea { font-size: max(16px, 1em); }'
  ];
  // The ArkWeb arrow inset varies with stylesheet timing. Size to the selected
  // text and reserve explicit space for one arrow, even on older gateways.
  if (globalThis.navigator?.userAgent?.includes('ArkWeb/')) {
    layoutRules.push(`@supports (field-sizing:content){html.bridge-mobile .chat-list-toolbar select,html.bridge-mobile .ds-list .chat-list-toolbar .ds-surface{field-sizing:content;width:auto!important;appearance:none;padding:6px 20px 6px 7px;background:var(--raised) url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='12' height='12' viewBox='0 0 12 12'%3E%3Cpath fill='none' stroke='%23868d99' stroke-width='1.4' stroke-linecap='round' stroke-linejoin='round' d='M2.5 4.25 6 7.75 9.5 4.25'/%3E%3C/svg%3E") no-repeat right 5px center}}`);
  }
  let waitingForSheet = false;
  function installRules() {
    const sheet = Array.from(document.styleSheets).find(s => s.href && new URL(s.href).origin === location.origin);
    if (!sheet) return false;
    let index;
    try { index = sheet.cssRules.length; } catch { return false; }
    for (const rule of layoutRules) sheet.insertRule(rule, index++);
    if (waitingForSheet) {
      document.removeEventListener('load', installRules, true);
      waitingForSheet = false;
    }
    return true;
  }
  if (!installRules()) {
    waitingForSheet = true;
    document.addEventListener('load', installRules, true);
  }
  if (window === window.top) document.addEventListener('bridge-theme-change', event => {
    if (['system', 'light', 'dark'].includes(event.detail?.theme)) window.prompt('codexbridge-theme:__BRIDGE_CLIPBOARD_TOKEN__', event.detail.theme);
  });
  // 2.2.3 already groups rows, but predates project keys on the DOM and move buttons.
  // Only adapt authenticated legacy lists. Current gateways own their own rendering.
  const controls = window.BridgeListControls;
  function legacyLists() {
    if (!controls || app.hidden || window.OfflineChatReader?.cold || typeof window.arrangeChatProjects === 'function') return;
    if (typeof listIdentity !== 'string' || !/^[a-f0-9]{64}$/.test(listIdentity)) return;
    document.removeEventListener('bridge-authenticated', legacyLists);
    const sheet = Array.from(document.styleSheets).find(s => s.href && new URL(s.href).origin === location.origin);
    if (sheet) for (const rule of controls.rules) sheet.insertRule(rule, sheet.cssRules.length);
    function decorate(root, desktop) {
      if (app.hidden || !listIdentity || root.querySelector('.project-order')) return;
      const groups = [...root.children].filter(item => item.classList.contains('project-group'));
      if (groups.length < 2) return;
      const rows = new Map((desktop ? desktopSessions.rows : listRows).map(row =>
        [desktop ? row.id : JSON.stringify([row.host || 'local', row.id]), row]));
      for (const group of groups) {
        const first = group.querySelector('.session');
        if (!first) return;
        const row = rows.get(desktop ? first.dataset.id : JSON.stringify([first.dataset.host || 'local', first.dataset.id]));
        if (!row) return;
        const key = desktop ? controls.desktopProjectKey(row, row.cwd || BridgeI18n.t('电脑上的聊天')) : row.projectKey;
        if (!key) return;
        group.dataset.project = key;
      }
      const provider = desktop ? desktopSessions.provider : clientNavigation.activeClient?.() || clientNavigation.provider;
      controls.arrangeChatProjects(root, listIdentity, provider);
    }
    const watch = (root, desktop) => {
      if (!root) return;
      new MutationObserver(() => decorate(root, desktop)).observe(root, {childList:true});
      decorate(root, desktop);
    };
    watch(document.getElementById('sessions'), false);
    if (typeof desktopSessions !== 'undefined') watch(desktopSessions.rowsRoot, true);
  }
  if (controls) {
    document.addEventListener('bridge-authenticated', legacyLists);
    if (!app.hidden) legacyLists();
  }
  // A plain WebView download cannot attach the per-view authorization used by
  // direct and cloud pages. Only the native host can start the scoped transfer.
  if (window === window.top) document.addEventListener('click', event => {
    if (!(window.BridgeDirect || window.BridgeCloudWorkbench) || !window.BridgeMobileCapabilities?.fileDownload
        || !event.isTrusted || event.defaultPrevented || event.button !== 0
        || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const anchor = event.target.closest?.('a[href]');
    if (!anchor || anchor.hasAttribute('data-image-preview')) return;
    const diagnostics = anchor.id === 'session-diagnostics-export' && window.BridgeMobileCapabilities.diagnosticsExport;
    if (!diagnostics && (typeof BridgeDownload === 'undefined' || !BridgeDownload.eligible(anchor.href, location.href))) return;
    event.preventDefault();
    if (window.prompt('codexbridge-download:__BRIDGE_CLIPBOARD_TOKEN__', anchor.href) !== 'queued') {
      setTimeout(() => { if (typeof toast === 'function') toast('下载失败，请重试'); }, 0);
    }
  });
  let focusedAnswer = null, answerTimer = 0, answerDeadline = 0;
  const stopAnswerVisibility = () => {
    clearTimeout(answerTimer);clearTimeout(answerDeadline);answerTimer=answerDeadline=0;
    const {field, scroller} = focusedAnswer || {};
    for(const event of ['beforeinput','compositionstart','input'])field?.removeEventListener(event,stopAnswerVisibility);
    for(const event of ['touchmove','wheel'])scroller?.removeEventListener(event,stopAnswerVisibility);
    focusedAnswer=null;
  };
  const keepAnswerVisible = () => {
    answerTimer = 0;
    const {field, scroller} = focusedAnswer || {};
    if (!field || document.activeElement !== field || !field.isConnected || !scroller.isConnected || !scroller.contains(field)) {stopAnswerVisibility();return;}
    const visual = window.visualViewport;
    const viewportTop = visual?.offsetTop || 0;
    const viewportBottom = viewportTop + (visual?.height || window.innerHeight);
    const clip = scroller.getBoundingClientRect();
    const top = Math.max(clip.top, viewportTop) + 12;
    const bottom = Math.min(clip.bottom, viewportBottom) - 12;
    if (bottom <= top) return;
    const rect = field.getBoundingClientRect();
    let shift = 0;
    if (rect.height > bottom - top) {
      const visiblePart = Math.min(48, bottom - top);
      if (rect.bottom <= top) shift = rect.bottom - top - visiblePart;
      else if (rect.top >= bottom) shift = rect.top - bottom + visiblePart;
    } else if (rect.bottom > bottom) shift = rect.bottom - bottom;
    else if (rect.top < top) shift = rect.top - top;
    if (shift) {scroller.scrollTop += shift;stopAnswerVisibility();}
  };
  const scheduleAnswerVisibility = () => {
    if (!focusedAnswer) return;
    clearTimeout(answerTimer);
    answerTimer = setTimeout(keepAnswerVisible,120);
  };
  document.addEventListener('focusin', event => {
    const field = event.target;
    if (!field.matches?.('textarea, select, input:not([type=checkbox]):not([type=radio])')) return;
    const scroller = field.closest('#approvals') ? document.getElementById('timeline')
      : field.closest('.wb-side-approval')?.closest('.wb-side-approvals')
      || field.closest('.ds-question')?.closest('.ds-requests');
    if (!scroller) return;
    stopAnswerVisibility();
    focusedAnswer = {field, scroller};
    for(const event of ['beforeinput','compositionstart','input'])field.addEventListener(event,stopAnswerVisibility);
    for(const event of ['touchmove','wheel'])scroller.addEventListener(event,stopAnswerVisibility,{passive:true});
    answerDeadline=setTimeout(stopAnswerVisibility,1000);
    scheduleAnswerVisibility();
  });
  document.addEventListener('focusout', event => {
    if (event.target !== focusedAnswer?.field) return;
    stopAnswerVisibility();
  });
  window.visualViewport?.addEventListener('resize', scheduleAnswerVisibility);
  window.visualViewport?.addEventListener('scroll', scheduleAnswerVisibility);
  window.addEventListener('resize', scheduleAnswerVisibility);
  const sync = () => document.documentElement.classList.toggle('bridge-authenticated', !app.hidden);
  sync();
  new MutationObserver(sync).observe(app, { attributes: true, attributeFilter: ['hidden'] });
  let modalState;
  const syncModal = () => {
    const state = !document.querySelector('dialog[open]') ? 'closed' :
      document.querySelector('dialog[open][data-mobile-immersive="true"]') ? 'immersive' : 'open';
    if (state === modalState) return;
    modalState = state;
    window.prompt('codexbridge-modal:__BRIDGE_CLIPBOARD_TOKEN__', state);
  };
  new MutationObserver(syncModal).observe(document.documentElement,
    { subtree: true, childList: true, attributes: true, attributeFilter: ['open'] });
  syncModal();
  const resyncModal = () => { modalState = undefined; syncModal(); };
  window.addEventListener('focus', resyncModal);
  document.addEventListener('visibilitychange', () => { if (!document.hidden) resyncModal(); });
  // The phone owns binding and launch. Every agent uses these same native menu choices.
  const uuDialog = document.getElementById('appearance-dialog');
  if (uuDialog) {
    const state = action => {
      try { return JSON.parse(window.prompt('codexbridge-uu:__BRIDGE_CLIPBOARD_TOKEN__', action) || '{}'); }
      catch { return {}; }
    };
    const section = document.createElement('fieldset');
    section.className = 'appearance-section'; section.hidden = true;
    const legend = document.createElement('legend'), option = document.createElement('label');
    option.className = 'display-option';
    const caption = document.createElement('span'), title = document.createElement('strong');
    const hint = document.createElement('small'), toggle = document.createElement('input');
    const forget = document.createElement('button'), retry = document.createElement('button');
    toggle.type = 'checkbox'; forget.type = retry.type = 'button'; forget.className = retry.className = 'plain';
    caption.append(title, hint); option.append(caption, toggle); section.append(legend, option, forget, retry);
    const end = uuDialog.querySelector('.appearance-actions');
    (end?.parentNode || uuDialog).insertBefore(section, end);
    const label = (zh, en) => document.documentElement.lang.startsWith('en') ? en : zh;
    let timer = 0, timedOut = false;
    function render(action = 'read') {
      const value = state(action);
      const ready = value.supported === true, unsupported = value.availability === 'unsupported';
      if (ready || unsupported) timedOut = false;
      const unavailable = value.availability === 'unavailable' || timedOut;
      section.hidden = app.hidden;
      legend.textContent = label('远程控制', 'Remote control');
      title.textContent = label('使用 UU 远程', 'Use UU Remote');
      hint.textContent = ready ? label('需要 UU 远程 4.42 或更高版本。首次使用时在 UU 中选择这台电脑。',
        'Requires UU Remote 4.42 or later. Select this computer in UU the first time.')
        : unsupported ? label('当前电脑暂不支持 UU 远程接入。', 'UU Remote is unavailable for this computer.')
        : unavailable ? label('未能确认当前电脑的远控状态，请重新检查。', 'Could not verify remote control for this computer. Check again.')
        : label('正在确认当前电脑的远控状态…', 'Checking remote control for this computer…');
      toggle.disabled = !ready;
      if (ready) toggle.checked = value.enabled === true;
      forget.disabled = !ready; forget.hidden = !ready || !toggle.checked || !value.bound;
      forget.textContent = label('解除 UU 设备绑定', 'Unlink UU device');
      retry.textContent = label('重新检查', 'Check again'); retry.hidden = ready || unsupported || !unavailable;
      if (ready || unsupported || unavailable || app.hidden) { clearTimeout(timer); timer = 0; }
      else if (!timer && uuDialog.open) timer = setTimeout(() => { timer = 0; timedOut = true; if (uuDialog.open) render(); }, 8000);
      return value;
    }
    toggle.onchange = event => { if (event.isTrusted && !toggle.disabled) render(toggle.checked ? 'enable' : 'disable'); };
    forget.onclick = event => { if (event.isTrusted && !forget.disabled) render('forget'); };
    retry.onclick = event => { if (event.isTrusted) { timedOut = false; render('retry'); } };
    window.BridgeUURemote = {
      refresh() { if (uuDialog.open) render(); },
      menu(value) {
        if (app.hidden || !value.supported || !value.enabled) return [];
        const actions = [];
        if (value.pip) actions.push({mode:'pip', title:label('小窗显示电脑画面','View computer in a small window')});
        actions.push({mode:'full', title:label('发起远程控制','Control computer')});
        return actions;
      }
    };
    new MutationObserver(() => {
      if (uuDialog.open) render(); else { clearTimeout(timer); timer = 0; }
    }).observe(uuDialog, {attributes:true, attributeFilter:['open']});
    document.addEventListener('bridge-computer', () => { if (uuDialog.open) render(); });
    if (uuDialog.open) render();
  }
  const account = document.getElementById('accounts-button');
  if (account) {
    const labelAccount = () => {
      if (account.getAttribute('data-i18n') === '账号与额度') {
        const label = document.documentElement.lang.startsWith('en') ? 'Official account' : '官方账号';
        if (account.textContent !== label) account.textContent = label;
      }
    };
    new MutationObserver(labelAccount).observe(account, { attributes: true, attributeFilter: ['data-i18n'], childList: true });
    labelAccount();
  }
  const footer = document.querySelector('.sidebar-foot');
  if (footer && !document.querySelector('.client-navigation')) {
    document.body.appendChild(footer);
    const home = document.createElement('a'); home.href = 'codexbridge://home'; home.className = 'plain bridge-home'; home.dataset.i18n = '返回电脑列表'; home.textContent = typeof BridgeI18n !== 'undefined' ? BridgeI18n.t('返回电脑列表') : '返回电脑列表';
    footer.appendChild(home);
  }
  // The native shell only accepts published addresses and verifies the chosen peer again.
  function channelState(action = 'read') {
    if(action==='mode:manual'||action.startsWith('pick:'))window.BridgeChannelLink?.check?.('manual');
    try {
      const raw = window.prompt('codexbridge-channels:__BRIDGE_CLIPBOARD_TOKEN__', action);
      return raw ? JSON.parse(raw) : {};
    } catch { return {}; }
  }
  let bound = '__BRIDGE_ROUTE_BOUND__' === 'yes';
  window.BridgeChannelLink?.start();
  window.BridgeMobileChannels = {
    bound() {
      bound = true;
      window.BridgeChannelLink?.check?.('bound');
      if (typeof Event === 'function') document.dispatchEvent(new Event('bridge-computer'));
    },
    mount(dialog) {
      const section=document.createElement('section');section.className='channel-picker-section';
      const en=document.documentElement.lang.startsWith('en');
      const heading=document.createElement('h3'),modes=document.createElement('div'),options=document.createElement('div');
      heading.textContent=en?'Connection channels':'连接信道';
      const refresh=document.createElement('button');refresh.type='button';refresh.className='channel-refresh';
      refresh.textContent='↻';refresh.title=en?'Refresh channel latency':'刷新信道延迟';refresh.setAttribute('aria-label',refresh.title);
      refresh.onclick=()=>{if(navigator.userActivation?.isActive)render('probe');};
      heading.append(refresh);
      modes.className='channel-modes';modes.setAttribute('role','group');modes.setAttribute('aria-label',en?'Switching mode':'切换模式');
      options.className='client-picker-options channel-options';section.append(heading,modes,options);
      const modeButtons=new Map(), entries=new Map();
      for(const [value,title] of [['auto',en?'Automatic':'自动切换'],['manual',en?'Manual':'手动切换']]){
        const button=document.createElement('button');button.type='button';button.textContent=title;
        button.onclick=()=>{if(navigator.userActivation?.isActive){render('mode:'+value);if(value==='auto')window.BridgeChannelLink?.check('network');}};
        modes.append(button);modeButtons.set(value,button);
      }
      function render(action) {
        const state=channelState(action);section.hidden=!state.rows?.length;if(section.hidden)return;
        refresh.disabled=state.probing===true;refresh.setAttribute('aria-busy',String(refresh.disabled));
        for(const [value,button] of modeButtons)button.setAttribute('aria-pressed',String((state.mode||'auto')===value));
        for(const [url,button] of entries)if(!state.rows.some(x=>x.url===url)){button.remove();entries.delete(url);}
        state.rows.forEach(({url,ms},i)=>{
          let button=entries.get(url);
          if(!button){
            button=document.createElement('button');button.type='button';button.className='channel-option';
            const glyph=document.createElement('span'),label=document.createElement('span'),latency=document.createElement('small'),check=document.createElement('span');
            glyph.className='channel-glyph';glyph.setAttribute('aria-hidden','true');glyph.textContent=url.startsWith('https:')?'↗':'⌁';
            label.textContent=url;check.setAttribute('aria-hidden','true');button.append(glyph,label,latency,check);
            button.onclick=()=>{if(!navigator.userActivation?.isActive||button.getAttribute('aria-pressed')==='true')return;channelState('pick:'+url);dialog.close();};
            entries.set(url,button);
          }
          button.children[2].textContent=ms>=0?ms+' ms':'○';
          button.children[2].dataset.latency=ms<0?'unknown':ms<100?'low':ms<300?'medium':ms<1000?'high':'very-high';
          button.children[3].textContent=url===state.current?'✓':'';
          button.setAttribute('aria-pressed',String(url===state.current));
          if(options.children[i]!==button)options.insertBefore(button,options.children[i]||null);
        });
      }
      dialog.append(section);
      render('probe');
      const update = () => render('read');
      window.addEventListener('bridge-channel-sample',update);
      dialog.addEventListener('close',()=>window.removeEventListener('bridge-channel-sample',update),{once:true});
    }
  };
  if (typeof Event === 'function') document.dispatchEvent?.(new Event('bridge-channels-ready'));
  const computer = document.getElementById('connected-computer');
  const name = document.getElementById('computer-name');
  if (computer && name) {
    const connectionName = '__BRIDGE_CONNECTION_NAME__';
    const renderAddress = () => {
      if(!bound)return;
      // A direct document is served by the phone. Its origin identifies the
      // WebView listener, not the gateway. Only display a committed route.
      const route=window.BridgeChannelLink?.address;
      const localView=window.BridgeDirect||window.BridgeCloudWorkbench;
      let address=route||location.origin;
      if(localView&&address===location.origin)address=window.BridgeDirect?channelState()?.current:null;
      try {
        const url=new URL(address);
        if(!['http:','https:'].includes(url.protocol)||url.origin!==address||localView&&address===location.origin)address=null;
      } catch { address=null; }
      const device=computer.dataset.deviceName;
      name.textContent=address||connectionName||(device!==location.host&&device)||'';
      computer.title=connectionName&&address?connectionName+' — '+address:name.textContent;
      computer.removeAttribute?.('role');computer.removeAttribute?.('tabindex');computer.removeAttribute?.('aria-label');
    };
    document.addEventListener('bridge-computer',renderAddress);
    window.addEventListener('bridge-channel-changed',renderAddress);
    renderAddress();
    if (!bound && connectionName) {
      let device = false;
      try { device = localStorage.getItem('bridge-computer-name-mode') === 'device'; } catch {}
      computer.setAttribute('role', 'button'); computer.tabIndex = 0;
      const render = () => {
        if(bound){renderAddress();return;}
        const actual = computer.dataset.deviceName || location.host;
        name.textContent = device ? actual : connectionName;
        const text = device ? '点击显示连接名称' : '点击显示电脑真实名称';
        const hint = typeof BridgeI18n !== 'undefined' ? BridgeI18n.t(text) : text;
        computer.title = hint + ' · ' + (device ? connectionName : actual);
        computer.setAttribute('aria-label', name.textContent + ' · ' + hint);
      };
      const toggle = () => {
        if(bound)return;
        device = !device;
        try { localStorage.setItem('bridge-computer-name-mode', device ? 'device' : 'connection'); } catch {}
        render();
      };
      computer.addEventListener('click', toggle);
      computer.addEventListener('keydown', event => {
        if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); toggle(); }
      });
      document.addEventListener('bridge-computer', render);
      document.addEventListener('bridge-language', render);
      render();
    }
  }
})();

// Only a proven route for this gateway receives this checkpoint. Never execute a saved write.
(() => {
  const key = 'bridge-channel-reading';
  const localKey = name => name.startsWith('composer-v1:') || name === 'bridge-client' || name === 'bridge-appearance' || name === 'bridge-composer-preferences' || name.startsWith('navigation:');
  const temporaryKey = name => /^(pending:|draft:|skills:|work-mode:|message-edit:|new-chat-attempt$)/.test(name);
  const pairs = (store, keep) => Object.fromEntries(Object.entries(store).filter(([name]) => keep(name)));
  function viewport() {
    return [...document.querySelectorAll('#timeline,.ds-messages,#sessions,.ds-session-list,.ds-list')].find(n => n.clientHeight && n.scrollHeight > n.clientHeight);
  }
  let lastFailure = -Infinity, failedAddress, settleTimer;
  const writing = () => (typeof sending !== 'undefined' && sending) || (typeof approvalBusy !== 'undefined' && approvalBusy) ||
      (typeof desktopSessions !== 'undefined' && desktopSessions.busy);
  function waitForWrite() {
    clearTimeout(settleTimer);
    if (!writing()) { window.prompt('codexbridge-channels:__BRIDGE_CLIPBOARD_TOKEN__','settled'); return; }
    settleTimer=setTimeout(waitForWrite,750);
  }
  window.BridgeMobileHandoff = {
    unreachable() {
      if (document.hidden || window.BridgeChatForeground === false) return;
      // The document survives a handoff. Only a committed peer changes this
      // address; a probe or a menu refresh must not reset the failure guard.
      const address = window.BridgeChannelLink?.address, now = performance.now();
      if (address === failedAddress && now - lastFailure < 15000) return;
      failedAddress = address;
      lastFailure = now;
      window.prompt('codexbridge-channel-failure:__BRIDGE_CLIPBOARD_TOKEN__', '');
    },
    capture() {
      if (writing()) {waitForWrite();return 'busy';}
      if (typeof saveDraft === 'function') saveDraft();
      if (typeof desktopSessions !== 'undefined' && desktopSessions.isChatOpen) desktopSessions.saveDraft();
      const node = viewport();
      const route = typeof browserNavigation !== 'undefined' && browserNavigation.read();
      const hash = route ? '#' + encodeURIComponent(route.id) + '~' + encodeURIComponent(route.provider === 'codex' ? route.host : 'desktop:' + route.provider) : '';
      const data = {version:2, local:pairs(localStorage,localKey), temporary:pairs(sessionStorage,temporaryKey),
        hash, scroll:node && {hash,view:node.id||node.className,top:node.scrollTop,
          anchor:typeof chatTimeline!=='undefined' && chatTimeline?.viewport===node ? chatTimeline.capture() : null, bottom:node.scrollHeight-node.scrollTop-node.clientHeight < 8}};
      const encoded=JSON.stringify(data);
      return new TextEncoder().encode(encoded).length<=524288 ? encoded : 'oversize';
    },
    restore(data) {
      if(data?.version!==2) return;
      for(const [name,value] of Object.entries(data.local||{})) if(localKey(name)&&typeof value==='string')localStorage.setItem(name,value);
      for(const [name,value] of Object.entries(data.temporary||{})) if(temporaryKey(name)&&typeof value==='string')sessionStorage.setItem(name,value);
      if(data.scroll)sessionStorage.setItem(key,JSON.stringify(data.scroll));
      const url=new URL(location.href);url.search='';url.hash=data.hash||'';
      history.replaceState(null,'',url);location.reload();
    }
  };
  const resumeURL=location.href?.includes('offlineAnchor=') ? new URL(location.href) : null;
  const encodedAnchor=resumeURL?.searchParams.get('offlineAnchor') ?? null;
  if(encodedAnchor!==null){
    resumeURL.searchParams.delete('offlineAnchor');
    history.replaceState(history.state,'',resumeURL);
    let anchor;
    try { if(encodedAnchor.length<=2048)anchor=JSON.parse(encodedAnchor); } catch {}
    if(anchor && typeof anchor.key==='string' && anchor.key.length>0 && anchor.key.length<=128 &&
       Number.isFinite(anchor.offset) && Math.abs(anchor.offset)<=1000000 && resumeURL.hash){
      restoreOfflineChat(resumeURL.hash,anchor);
      return;
    }
  }
  function restoreOfflineChat(hash,anchor){
    const route=new URL(location.href);
    route.hash=hash;
    let id,host;
    try{
      const parts=route.hash.slice(1).split('~');
      if(parts.length!==2)return;
      id=decodeURIComponent(parts[0]);host=decodeURIComponent(parts[1]);
    }catch{return;}
    let reading=null,ready=false,stopped=false,frame=0,loading=false,attempted=false;
    const timer=setTimeout(stop,30000);
    const timeline=()=>host.startsWith('desktop:')?
      (typeof desktopSessions!=='undefined'&&desktopSessions.isChatOpen&&desktopSessions.sid===id&&
       'desktop:'+desktopSessions.provider===host&&desktopSessions.syncTimeline):
      (typeof currentId!=='undefined'&&currentId===id&&currentHost===host&&typeof chatTimeline!=='undefined'&&chatTimeline);
    // Desktop-client chats keep the selected route in history.state and clear the initial deep-link hash.
    const stillHere=()=>!stopped&&!document.hidden&&(!location.hash||location.hash===hash);
    const recordedKey=value=>typeof value==='string'&&/^(?:[0-9a-f]{24}-(?:\d+|error)|process-[0-9a-f]{24})$/.test(value);
    const findKey=(view,key)=>view.findNode(key)||view.nodes.get('sync-process:'+key)?.node;
    function visible(event){
      if(event.detail?.threadId!==id||event.detail?.host!==host)return;
      ready=true;schedule();
    }
    function schedule(){if(stillHere()&&ready&&!frame)frame=requestAnimationFrame(restore);}
    function stop(){
      stopped=true;clearTimeout(timer);cancelAnimationFrame(frame);
      for(const event of ['pointerdown','wheel','keydown','hashchange','pagehide'])window.removeEventListener(event,stop,true);
      document.removeEventListener('bridge-chat-visible',visible);
    }
    async function restore(){
      frame=0;
      const view=timeline();
      if(!stillHere()||!ready||!view||view.cached||view.abort.signal.aborted||loading)return;
      let selected=findKey(view,anchor.key);
      if(!selected&&!attempted&&view.syncEnabled){
        attempted=true;loading=true;
        try{
          for(const key of new Set([anchor.key,anchor.questionKey].filter(recordedKey))){
            selected=findKey(view,key);
            if(selected)break;
            const page=await view.syncRead('range',{start:key,end:key,limit:1});
            if(!stillHere()||timeline()!==view||!view.syncActive()||view.abort.signal.aborted)return;
            if(page?.rows?.length){
              view.applySync(page,{older:true,range:true});
              if(page.range?.complete)view.syncRanges.set(page.range.start,page.range);
              if(page.range?.start===key){view.before=key;view.hasMore=true;view.historyStatus();}
              selected=findKey(view,key);
              if(selected)break;
            }
          }
        }catch{}finally{loading=false;}
      }
      if(!selected&&typeof anchor.turnId==='string'){
        const nearby=[...view.rows.values()].find(({row})=>row.turnId===anchor.turnId&&row.role==='user');
        if(nearby)selected=view.findNode(nearby.row.key);
      }
      if(!selected||selected.hidden||!stillHere())return;
      reading={key:selected.dataset.key,offset:[anchor.key,'sync-process:'+anchor.key].includes(selected.dataset.key)?anchor.offset:0};
      view.following=false;view.restore(reading,false);
    }
    window.BridgeMobileHandoff.readingAnchor=view=>stillHere()&&ready&&view===timeline()?reading:null;
    for(const event of ['pointerdown','wheel','keydown','hashchange','pagehide'])window.addEventListener(event,stop,true);
    document.addEventListener('bridge-chat-visible',visible);
    const view=timeline();
    if(view?.receivedFreshPage){ready=true;schedule();}
  }
  let saved;
  try { saved=sessionStorage.getItem(key); } catch { return; }
  if(!saved)return;
  sessionStorage.removeItem(key);
  let position;try{position=JSON.parse(saved);}catch{return;}
  if(position.bottom||!Number.isFinite(position.top))return;
  let stopped=false, loading=false, pages=0, frame=0, observed=null;
  function schedule(){
    if(!stopped&&!frame)frame=requestAnimationFrame(()=>{frame=0;restore();});
  }
  // Rendering, resize and live updates all pass through the timeline's existing restore method.
  window.BridgeMobileHandoff.readingAnchor = timeline => {
    if(stopped || !position.anchor || typeof chatTimeline==='undefined' || chatTimeline!==timeline)return null;
    if(position.hash && location.hash!==position.hash)return null;
    return position.anchor;
  };
  const observer=new MutationObserver(schedule);
  const resize=typeof ResizeObserver==='function'?new ResizeObserver(schedule):null;
  function stop(){
    stopped=true;observer.disconnect();resize?.disconnect();cancelAnimationFrame(frame);clearTimeout(timer);
    window.removeEventListener('pointerdown',stop,true);window.removeEventListener('wheel',stop,true);
    window.removeEventListener('keydown',stop,true);document.removeEventListener('bridge-chat-visible',schedule);
  }
  function restore(){
    const node=viewport();
    if(stopped||!node||(node.id||node.className)!==position.view)return;
    if(observed!==node){resize?.disconnect();resize?.observe(node);if(node.firstElementChild)resize?.observe(node.firstElementChild);observed=node;}
    if(position.anchor && typeof chatTimeline!=='undefined' && chatTimeline?.viewport===node){
      if(chatTimeline.sequence<0 || chatTimeline.cached || chatTimeline.busy)return;
      if(chatTimeline.nodes.has(position.anchor.key)){
        chatTimeline.following=false;
        const current=chatTimeline.capture();
        if(current?.key!==position.anchor.key || Math.abs(current.offset-position.anchor.offset)>1){
          chatTimeline.restore(position.anchor,false);
        }
        // The live timeline can replace its initial page after this first restore.
        // Keep the checkpoint until a user gesture or the end of the handoff.
        return;
      }
      if(chatTimeline.hasMore&&!loading&&pages<6){
        loading=true;pages++;chatTimeline.loadOlder(100).finally(()=>{loading=false;schedule();});return;
      }
      if(loading)return;
    }
    if(node.scrollHeight-node.clientHeight>=position.top && Math.abs(node.scrollTop-position.top)>1)node.scrollTop=position.top;
  }
  const timer=setTimeout(stop,20000);
  window.addEventListener('pointerdown',stop,true);window.addEventListener('wheel',stop,true);window.addEventListener('keydown',stop,true);
  document.addEventListener('bridge-chat-visible',schedule);
  observer.observe(document.body,{childList:true,subtree:true});schedule();
})();

// Private display storage follows the native verified computer binding, not a URL.
(() => {
  if(window.top!==window||window.BridgeMobileStorage)return;
  const token='__BRIDGE_CLIPBOARD_TOKEN__',pending=new Map();let serial=0;
  function request(op,key,value,explicit){return new Promise(resolve=>{
    const id=String(++serial),timer=setTimeout(()=>{pending.delete(id);resolve(undefined);},5000);
    pending.set(id,result=>{clearTimeout(timer);resolve(result);});
    try{if(window.prompt('codexbridge-display:'+token,JSON.stringify({id,op,key,...(value===undefined?{}:{value}),...(explicit===undefined?{}:{explicit})}))==='queued')return;}catch{}
    pending.get(id)?.(undefined);pending.delete(id);
  });}
  window.BridgeMobileStorage={request,receive(secret,response){if(secret!==token)return;const done=pending.get(response?.id);pending.delete(response?.id);done?.(response.ok?response.value:undefined);}};
  function preference(key, localKey, changed, restored, events) {
    let edited=false,restoreGeneration=0;
    events.addEventListener(changed,event=>{edited=true;request('write',key,event.detail,true);});
    async function restore(){
      if(window.BridgeDisplayPreferences?.active())return;
      const generation=++restoreGeneration;
      const value=await request('read',key);
      if(generation!==restoreGeneration||window.BridgeDisplayPreferences?.active())return;
      if(!edited&&value&&typeof value==='object'){
        try{localStorage.setItem(localKey,JSON.stringify(value));}catch{}
        events.dispatchEvent(new CustomEvent(restored,{detail:value}));
      }else if(value===null&&!edited){
        try{const local=JSON.parse(localStorage.getItem(localKey));if(local)await request('write',key,local,false);}catch{}
      }
    }
    document.addEventListener('bridge-authenticated',restore);document.addEventListener('bridge-display-identity',restore);restore();
  }
  preference('appearance','bridge-appearance','bridge-appearance-change','bridge-appearance-restored',document);
  preference('composer-preferences','bridge-composer-preferences','bridge-composer-preferences-change','bridge-composer-preferences-restored',window);
  document.dispatchEvent(new Event('bridge-mobile-storage'));
})();

// The trusted app document can send one short phrase to its local system reader.
(function bindVoice() {
  if (window !== window.top || window.BridgeVoiceDevice || !window.prompt) return;
  const send = window.prompt.bind(window, 'codexbridge-voice:__BRIDGE_CLIPBOARD_TOKEN__');
  const token = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), n => n.toString(16).padStart(2, '0')).join('');
  const active = new Map();
  // Only a continuation of an existing native request can wait for focus.
  // Cancelling replaces its unsent chunk. Never repeat a new user gesture.
  const deferred = new Map();
  function submit(id, value) {
    const result = send(value);
    if (result === 'waitForFocus') deferred.set(id,value);
    else deferred.delete(id);
    return result === 'queued' || result === 'waitForFocus';
  }
  let gesture = '';
  document.addEventListener('click', event => {
    gesture = event.isTrusted ? event.target?.closest?.('[data-voice-gesture]')?.dataset.voiceGesture : '';
    setTimeout(() => { gesture = ''; }, 0);
  }, true);
  const device = Object.freeze({
    voiceFiles: true,
    backgroundVoice: true,
    start(op, options, receive) {
      if (!['library','acquire','import','export','erase'].includes(op)) return null;
      const id = token();
      if (op !== 'library') {
        if (gesture !== op) return null;
        gesture = '';
      }
      if (active.size >= 4) return null;
      let waiting = false;
      // A WebView may drop a read-only reply while being suspended.
      const timer = op === 'library' ? setTimeout(()=>device.receive(id,'error'),5000) : 0;
      active.set(id, (kind, data) => {
        clearTimeout(timer);
        waiting = kind === 'next' && (op === 'acquire' || op === 'import');
        receive(kind, data);
      });
      const command = JSON.stringify({ ...options, op, id });
      if (command.length > 4096 || send(command) !== 'queued') { active.delete(id); return null; }
      return {
        reply(payload) {
          if (!waiting || !active.has(id)) return false;
          const value = 'pack:' + id + ':' + JSON.stringify(payload);
          if (value.length > 525000) return false;
          waiting = false;
          return submit(id,value);
        },
        cancel() { if (active.delete(id)) submit(id,JSON.stringify({ op: 'cancel', id })); }
      };
    },
    resume() {
      for (const [id,value] of deferred) {
        if (!submit(id,value)) device.receive(id,'error');
      }
    },
    receive(id, kind, data = '') {
      const emit = active.get(id);
      if (!emit || typeof data !== 'string' || data.length > 65536) return;
      if (kind !== 'next') { active.delete(id); deferred.delete(id); }
      emit(kind, data);
    }
  });
  Object.defineProperty(window, 'BridgeVoiceDevice', {value: device});
  window.addEventListener('pagehide', () => {
    for (const id of active.keys()) send(JSON.stringify({ op: 'cancel', id }));
    deferred.clear();
    active.clear();
  });
  document.dispatchEvent(new Event('bridge-voice-ready'));
})();

(() => {
  if (window.top !== window || window.BridgeDeviceReading) return;
  const token = '__BRIDGE_CLIPBOARD_TOKEN__';
  const command = args => window.prompt('codexbridge-read-aloud:' + token, JSON.stringify(args));
  let serial = 0, pending;
  window.BridgeDeviceReading = Object.freeze({
    prime(voice) {
      if (!pending && !document.hidden && voice.startsWith('pack:user:'))
        command({op:'prime', id:String(++serial), voice, text:''});
    },
    play(text, lang, rate, finish, clock, offset = 0, voice = '', next = '', after = '', upcoming = []) {
      const id = String(++serial);
      const timed = typeof clock === 'function';
      pending = {id, finish, clock};
      const result = command({op:'play', id, text, lang, rate, ...(timed && {clock:true, offset}),
        ...(voice && {voice,next,after}), ...(upcoming.length && {upcoming})});
      if (result !== 'queued' && result !== 'timed') {
        pending = null;
        throw Error('unavailable');
      }
      const cancel = () => {
        if (pending?.id !== id) return;
        pending = null;
        command({op:'cancel', id});
      };
      cancel.waiting = timed && voice.startsWith('pack:');
      if (result === 'timed') {
        cancel.control = (op, value) => pending?.id === id && command({op, id, value}) === 'queued';
      }
      return cancel;
    },
    receive(secret, id, status, position, duration) {
      if (token !== secret || !pending || pending.id !== id) return;
      if (status === 'ready') { pending.clock?.ready?.(duration); return; }
      if (status === 'boundary') { pending.clock?.boundary?.(position); return; }
      if (status === 'time') {
        if (Number.isFinite(position) && Number.isFinite(duration) && duration > 0 && position >= 0) {
          pending.clock?.(Math.min(position, duration) / 1000, duration / 1000);
        }
        return;
      }
      const {finish} = pending;
      pending = null;
      finish(status);
    },
  });
})();
