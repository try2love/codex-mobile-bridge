'use strict';

class OverviewWidgets {
  constructor({root, api, selectTab, manageClient}) {
    Object.assign(this, {root, api, selectTab, manageClient});
    this.events = [];
    this.quotaClients = [{id: 'codex', name: 'Codex', icon: 'codex', mode: 'codex'}];
    this.selectedQuotaId = 'codex';
    this.find('#overview-manage-account').onclick = () => {
      const active = this.activeQuotaClient();
      selectTab('accounts');
      if (active.mode === 'client' && active.raw && this.manageClient) {
        void this.manageClient(active.raw);
      } else {
        window.GatewayLayout.selectClient('codex');
      }
    };
    this.transferButton = this.find('#overview-transfer-code');
    this.transferButton.onclick = () => openNetworkPairing(this.lanUrl, {transfer: true});
  }

  activeQuotaClient() {
    return this.quotaClients.find(item => item.id === this.selectedQuotaId) || this.quotaClients[0];
  }

  find(selector) { return this.root.querySelector(selector); }
  visible() { return !document.hidden && !this.root.hidden; }

  syncVisibility() {
    if (!this.visible()) {
      clearInterval(this.poll);
      this.poll = null;
      clearTimeout(this.identityRetry);
      return;
    }
    this.poll ??= setInterval(() => this.refresh(), 30000);
    this.refresh();
  }

  render(snapshot) {
    const {dataDir, runtime, preferences, urls} = snapshot;
    const previous = this.gateway;
    // Configured external addresses can be listed before this gateway has a working tunnel.
    const unverified = new Set(preferences.connections.filter(row => ['external', 'nas'].includes(row.accessMode))
      .map(row => row.publicUrl?.replace(/\/$/, '')));
    const remote = runtime.running ? (snapshot.notificationUrls || [])
      .filter(url => url.startsWith('https://') && !snapshot.lanUrls?.includes(url + '/') && !unverified.has(url)) : [];
    const directoryChanged = !previous || previous.dataDir !== dataDir;
    const runtimeChanged = directoryChanged || previous.instanceId !== runtime.instanceId || previous.running !== runtime.running;
    const accountChanged = directoryChanged || previous.codexHome !== preferences.codexHome;
    this.gateway = {dataDir, codexHome: preferences.codexHome, instanceId: runtime.instanceId,
      running: runtime.running, port: preferences.port, remote};
    if (directoryChanged) {
      this.events = [];
      this.clientStatus = null;
    } else {
      if (runtime.running && (!previous.running || previous.instanceId !== runtime.instanceId)) {
        this.record('网关已启动，监听端口 {port}', {port: preferences.port});
      } else if (!runtime.running && previous.running) {
        this.record('网关已停止');
      } else if (preferences.port !== previous.port) {
        this.record('监听端口改为 {port}', {port: preferences.port}, 'blue');
      }
      if (remote.some(url => !previous.remote.includes(url))) this.record('远程 HTTPS 入口已就绪', {}, 'jade');
    }

    this.lanUrl = runtime.running && preferences.lan
      ? connectionEntrances(urls, preferences.connections, snapshot).find(entry => entry.kind === 'lan')?.url : undefined;
    const address = this.find('.transfer-addr');
    address.textContent = this.lanUrl ? new URL(this.lanUrl).host : '';
    address.title = address.textContent;
    address.hidden = !this.lanUrl;
    const badge = this.find('.widget-transfer-badge');
    badge.textContent = t(this.lanUrl ? '就绪' : '待机');
    badge.classList.toggle('is-jade', !!this.lanUrl);
    this.transferButton.disabled = !this.lanUrl;

    if (runtimeChanged || accountChanged) {
      clearTimeout(this.identityRetry);
      // A reply from an old gateway instance or data directory cannot replace the current data.
      const {accounts, quota, sessions, clientQuotas} = this.data || {};
      this.data = {accounts: accountChanged ? null : accounts, quota: accountChanged ? null : quota,
        clientQuotas: directoryChanged ? {} : (clientQuotas || {}),
        sessions: directoryChanged ? null : sessions};
      this.syncVisibility();
    }
    this.renderAccount();
    this.renderDevices();
    this.renderActivity();
  }

  refresh() {
    if (!this.data || !this.visible()) return;
    void this.readActiveQuota(this.data);
    void this.readDevices(this.data);
  }

  readActiveQuota(data) {
    if (!data || !this.visible()) return;
    const active = this.activeQuotaClient();
    if (active.mode === 'client') return this.readClientQuota(data, active);
    return this.readAccount(data);
  }

  quotaVisible(data, id) {
    return this.data === data && this.visible() && this.activeQuotaClient().id === id;
  }

  async readClientQuota(data, client) {
    if (!this.quotaVisible(data, client.id)) return;
    data.clientQuotas ??= {};
    const entry = data.clientQuotas[client.id] ??= {value: null, loading: false, error: false, retryAt: 0};
    if (entry.reading) return;
    entry.reading = true;
    entry.loading = !entry.value;
    if (this.data === data) this.renderAccount();
    const scope = client.entry ? {entry: client.entry} : {};
    try {
      const value = await this.api.desktopSessions({
        action: 'accounts', provider: client.provider, ...scope, operation: 'list',
      });
      if (!this.quotaVisible(data, client.id)) return;
      entry.value = value;
      entry.error = false;
      const row = this.activeClientRow(value);
      const usage = row?.usage || row?.quota;
      const age = Date.now() / 1000 - (usage?.checkedAt || 0);
      const canDetails = Boolean(
        row && !['antigravity', 'claude'].includes(client.provider) && value.capabilities?.quota !== false
        && row.canReadQuota !== false && (row.kind !== 'api' || client.provider === 'deepseek' || usage?.balance)
      );
      if (canDetails && age >= (usage?.status === 'error' ? 60 : 300) && Date.now() >= (entry.retryAt || 0)) {
        entry.loading = !this.hasClientQuotaData(usage);
        this.renderAccount();
        try {
          const next = await this.api.desktopSessions({
            action: 'accounts', provider: client.provider, ...scope, operation: 'details', id: row.id, refresh: false,
          });
          if (this.data !== data) return;
          const nextRow = this.activeClientRow(next);
          const nextUsage = nextRow?.usage || nextRow?.quota;
          if (this.hasClientQuotaData(nextUsage) || !this.hasClientQuotaData(usage)) {
            entry.value = next;
          }
          entry.retryAt = Date.now() + (this.hasClientQuotaData(nextUsage) ? 300000 : 60000);
        } catch {
          entry.retryAt = Date.now() + 60000;
        }
      }
    } catch {
      if (this.data === data) entry.error = true;
    } finally {
      entry.reading = false;
      entry.loading = false;
      if (this.data === data) this.renderAccount();
    }
  }

  activeClientRow(value) {
    if (!value?.accounts?.length) return null;
    return value.accounts.find(row => row.id === value.activeId) || value.accounts[0];
  }

  hasClientQuotaData(usage) {
    return Boolean(usage?.limits?.some(b => b.windows?.some(w => Number.isFinite(w.remainingPercent)))
      || usage?.balance?.wallets?.length);
  }

  accountStatusChanged() {
    const data = this.data;
    if (!data || !this.visible() || this.activeQuotaClient().mode !== 'codex') return;
    if (data.accountReading) data.accountRefreshQueued = true;
    else if (data.accountWaiting) void this.readAccount(data);
  }

  async readAccount(data) {
    if (data.accountReading || !this.quotaVisible(data, 'codex')) return;
    data.accountReading = true;
    data.accountWaiting = false;
    clearTimeout(this.identityRetry);
    try {
      const accounts = await this.api.accounts({entry: 'desktop', action: 'list'});
      if (!this.quotaVisible(data, 'codex')) return;
      const sameRevision = Boolean(accounts.managementRevision
        && accounts.managementRevision === data.accounts?.managementRevision);
      if (accounts.current?.status === 'checking' && data.accounts?.current?.status === 'ready' && sameRevision) {
        this.scheduleAccountRetry(data);
        return;
      }
      data.accounts = accounts;
      data.accountError = false;
      const login = this.currentLogin(accounts);
      const key = login?.accountKey && JSON.stringify([accounts.managementRevision, login.id, login.accountKey]);
      if (data.quota?.key !== key) data.quota = null;
      const cached = login?.details?.usage;
      if (key && cached?.limits?.length
          && (!data.quota?.value?.limits?.length || (cached.updatedAt || 0) >= (data.quota.value.updatedAt || 0))) {
        data.quota = {key, value: cached, retryAt: data.quota?.retryAt || 0};
      }

      const waitingBackend = accounts.current?.status === 'checking' || cached?.status === 'loading';
      if (waitingBackend) {
        this.scheduleAccountRetry(data);
      } else {
        data.identityRetries = 0;
      }

      const cachedAge = Date.now() / 1000 - (cached?.checkedAt || 0);
      const shouldRequest = Boolean(key && cached?.status !== 'loading'
        && cachedAge >= (cached?.error ? 60 : 300) && Date.now() >= (data.quota?.retryAt || 0));
      data.quotaLoading = shouldRequest;
      this.renderAccount();
      if (!shouldRequest) return;
      // Trigger the backend's non-blocking usage fetch so managementWorker stays free for gateway controls.
      try {
        const next = await this.api.accounts({
          entry: 'desktop', action: 'details', id: login.id, section: 'usage', refresh: false,
        });
        if (this.data !== data) return;
        const nextLogin = this.currentLogin(next);
        const nextKey = nextLogin?.accountKey
          && JSON.stringify([next.managementRevision, nextLogin.id, nextLogin.accountKey]);
        const nextUsage = nextLogin?.details?.usage;
        if (nextKey === key) {
          data.accounts = next;
          const hasLimits = Boolean(nextUsage?.limits?.length);
          const nextValue = hasLimits ? nextUsage : data.quota?.value || null;
          data.quota = {key, value: nextValue, retryAt: Date.now() + (hasLimits ? 300000 : 60000)};
          if (nextUsage?.status === 'loading') {
            this.scheduleAccountRetry(data);
          } else {
            data.identityRetries = 0;
          }
        } else {
          data.quota = {key, value: data.quota?.value || null, retryAt: Date.now() + 60000};
        }
      } catch {
        data.quota = {key, value: data.quota?.value || null, retryAt: Date.now() + 60000};
      } finally {
        data.quotaLoading = false;
      }
      if (this.data === data) this.renderAccount();
    } catch {
      if (this.data === data) {
        data.accountError = true;
        this.renderAccount();
      }
    } finally {
      data.accountReading = false;
      if (data.accountRefreshQueued) {
        data.accountRefreshQueued = false;
        if (this.data === data) this.accountStatusChanged();
      }
    }
  }

  scheduleAccountRetry(data) {
    data.accountWaiting = true;
    if ((data.identityRetries || 0) >= 12 || !this.quotaVisible(data, 'codex')) return;
    const retry = (data.identityRetries || 0) + 1;
    data.identityRetries = retry;
    const delay = retry === 1 ? 75 : retry <= 3 ? 1000 : retry <= 7 ? 1500 : 2000;
    this.identityRetry = setTimeout(() => this.readAccount(data), delay);
  }

  currentLogin(accounts) {
    const {current, loginAccount, activeId} = accounts || {};
    if (current?.status !== 'ready' || current.kind !== 'chatgpt' || !loginAccount) return null;
    return (!activeId && loginAccount.transient || activeId === loginAccount.id) ? loginAccount : null;
  }

  renderQuotaSwitcher() {
    const switcher = this.find('.quota-switcher');
    if (!switcher) return;
    const items = this.quotaClients;
    const signature = JSON.stringify([items.map(item => [item.id, item.name, item.icon]), this.selectedQuotaId, BridgeI18n.language()]);
    if (switcher.dataset.clients === signature) return;
    switcher.dataset.clients = signature;
    switcher.setAttribute('aria-label', t('切换客户端额度'));
    switcher.hidden = items.length <= 1;
    if (switcher.hidden) {
      switcher.replaceChildren();
      return;
    }
    switcher.replaceChildren(...items.map(client => {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'quota-switch-btn' + (client.id === this.selectedQuotaId ? ' is-active' : '');
      button.setAttribute('role', 'tab');
      button.setAttribute('aria-selected', String(client.id === this.selectedQuotaId));
      button.title = client.name;
      button.setAttribute('aria-label', client.name);
      const img = document.createElement('img');
      img.src = '../web/client-icons/' + client.icon + '.png';
      img.alt = '';
      img.width = 14;
      img.height = 14;
      button.append(img);
      button.onclick = () => {
        if (this.selectedQuotaId === client.id) return;
        this.selectedQuotaId = client.id;
        this.renderAccount();
        void this.readActiveQuota(this.data);
      };
      return button;
    }));
  }

  clientQuotaBars(usage) {
    const rows = [];
    for (const bucket of usage?.limits || []) {
      for (const window of bucket.windows || []) {
        if (!Number.isFinite(window.remainingPercent)) continue;
        const duration = window.windowDurationMins;
        const label = duration === 300 ? t('5 小时额度')
          : duration === 10080 ? t('每周额度')
          : this.clean(window.label || bucket.name || t('额度'));
        rows.push({
          label,
          percent: Math.max(0, Math.min(100, Math.round(window.remainingPercent))),
          reset: window.resetsAt || window.resetAt || null,
        });
      }
    }
    return rows.slice(0, 2);
  }

  renderAccount() {
    this.renderQuotaSwitcher();
    const active = this.activeQuotaClient();
    const hasSwitcher = this.quotaClients.length > 1;
    let name = '';
    let plan = '';
    let emptyCopy = '正在读取…';
    let bars = [];
    let wallets = [];

    if (active.mode === 'codex') {
      const {accounts, accountError, quota} = this.data;
      const current = accounts?.current;
      const official = current?.status === 'ready' && current.kind === 'chatgpt' && !accountError;
      const login = this.currentLogin(accounts);
      const row = official ? login || accounts.accounts?.find(row => row.id === accounts.activeId) : null;
      const cached = row?.details?.usage;
      const usage = quota?.value && (!cached?.limits?.length || (quota.value.updatedAt || 0) >= (cached.updatedAt || 0))
        ? quota.value : cached;
      name = official ? this.clean(row?.email || current.name || row?.name || 'ChatGPT') : '';
      plan = official ? this.clean(usage?.planType || row?.planType) : '';
      const windows = official ? QuotaDisplay.windows(QuotaDisplay.accountWindows({visible: true, limits: usage?.limits})) : [];
      bars = [[300, '5 小时额度'], [10080, '每周额度']].flatMap(([duration, key]) => {
        const win = windows.find(r => r.duration === duration && r.percent !== null);
        return win ? [{label: t(key), percent: win.percent, reset: win.reset}] : [];
      });
      const loadingQuota = official && !bars.length && (cached?.status === 'loading' || this.data.quotaLoading);
      emptyCopy = accountError || current?.status === 'error' ? '额度暂不可用'
        : !accounts || current?.status === 'checking' || loadingQuota ? '正在读取…'
        : current?.kind === 'api' ? 'API 接入模式'
        : current?.kind === 'external' ? '外部管理模式'
        : official ? '暂未提供额度信息' : '未登录 Codex';
    } else {
      const entry = this.data.clientQuotas?.[active.id];
      const value = entry?.value;
      const row = this.activeClientRow(value);
      const usage = row?.usage || row?.quota;
      name = this.clean(row?.email || row?.name || active.name);
      plan = this.clean(usage?.planType || row?.planType);
      bars = this.clientQuotaBars(usage);
      wallets = (usage?.balance?.wallets || []).slice(0, 2).map(w => ({
        currency: this.clean(w.currency),
        remaining: this.clean(QuotaDisplay.walletAmount(w.remaining)),
      }));
      emptyCopy = entry?.error ? '额度暂不可用'
        : !entry || entry.loading || (!value && entry.reading) ? '正在读取…'
        : !row ? '未登录'
        : row.kind === 'api' && !wallets.length && !bars.length ? 'API 接入模式'
        : usage?.status === 'error' ? '额度暂不可用'
        : '暂未提供额度信息';
    }

    const displayName = name || (hasSwitcher ? active.name : '');
    const signature = JSON.stringify([active.id, active.icon, displayName, plan, emptyCopy, bars, wallets, hasSwitcher,
      BridgeI18n.language(), Math.floor(Date.now() / 60000)]);
    if (this.quotaSignature === signature) return;
    this.quotaSignature = signature;
    const planBadge = this.find('.widget-plan');
    planBadge.hidden = !plan;
    planBadge.textContent = plan.replace(/^[a-z]/, letter => letter.toUpperCase());
    this.find('.quota-account-row').hidden = !displayName;
    const icon = this.find('.quota-client-icon');
    if (icon) icon.src = '../web/client-icons/' + active.icon + '.png';
    const email = this.find('.quota-email');
    email.textContent = email.title = displayName;

    const tiles = this.find('.quota-tiles');
    const template = document.getElementById('overview-quota-tile');
    if (bars.length) {
      tiles.replaceChildren(...bars.map(bar => {
        const tile = template.content.firstElementChild.cloneNode(true);
        tile.querySelector('.quota-tile-label').textContent = bar.label;
        tile.querySelector('.quota-tile-pct').textContent = bar.percent + '%';
        const reset = tile.querySelector('.quota-tile-reset');
        reset.textContent = this.resetLabel(bar.reset);
        if (reset.textContent) reset.title = QuotaDisplay.time(bar.reset);
        const progress = tile.querySelector('progress');
        progress.value = bar.percent;
        progress.setAttribute('aria-label', bar.label);
        progress.classList.toggle('is-low', bar.percent === 0);
        progress.classList.toggle('is-warn', bar.percent > 0 && bar.percent < 20);
        return tile;
      }));
    } else if (wallets.length) {
      tiles.replaceChildren(...wallets.map(wallet => {
        const rowNode = document.createElement('div');
        rowNode.className = 'quota-balance-row';
        const label = document.createElement('span');
        label.className = 'quota-balance-label';
        label.textContent = t('账户余额');
        const val = document.createElement('span');
        val.className = 'quota-balance-value tabular';
        val.textContent = [wallet.currency, wallet.remaining].filter(Boolean).join(' ');
        rowNode.append(label, val);
        return rowNode;
      }));
    } else {
      tiles.replaceChildren();
    }
    tiles.hidden = !tiles.childElementCount;
    const isLoading = tiles.hidden && emptyCopy === '正在读取…';
    const skeleton = this.find('.quota-skeleton');
    if (skeleton) skeleton.hidden = !isLoading;
    const quotaCard = tiles.closest('.widget-card');
    if (quotaCard) quotaCard.setAttribute('aria-busy', String(isLoading));
    const empty = this.find('.quota-empty');
    empty.hidden = !tiles.hidden || isLoading;
    delete empty.dataset.i18n;
    empty.textContent = t(emptyCopy);
  }

  resetLabel(reset) {
    if (!reset) return '';
    const minutes = Math.ceil((reset * 1000 - Date.now()) / 60000);
    if (minutes <= 0) return t('等待刷新');
    const format = (value, unit) => {
      const text = new Intl.NumberFormat(BridgeI18n.locale(), {style: 'unit', unit}).format(value);
      return BridgeI18n.language() === 'zh' ? text.replace(/^(\d+)/, '$1 ') : text;
    };
    const days = Math.floor(minutes / 1440), hours = Math.floor(minutes % 1440 / 60);
    const time = [days && format(days, 'day'), hours && format(hours, 'hour')].filter(Boolean).join(' ');
    return t('{time}后重置').replace('{time}', time || format(minutes, 'minute'));
  }

  async readDevices(data) {
    if (data.devicesReading) return;
    if (this.api.capabilities?.devices === false || (this.api.capabilities?.devices !== true && this.api.desktopServiceMode === 'cli-only')) {
      data.sessions = [];
      data.devicesError = false;
      this.renderDevices();
      this.renderActivity();
      return;
    }
    data.devicesReading = true;
    try {
      const {sessions} = await this.api.devices({action: 'list'}, this.gateway.dataDir);
      if (this.data !== data) return;
      data.sessions = [...sessions].sort((a, b) => (b.lastSeen || b.created) - (a.lastSeen || a.created));
      data.devicesError = false;
    } catch {
      if (this.data === data) data.devicesError = true;
    } finally {
      data.devicesReading = false;
      if (this.data === data) {
        this.renderDevices();
        this.renderActivity();
      }
    }
  }

  deviceName({name, ip, clientInfo = {}}) {
    return this.clean(name || clientInfo.model || clientInfo.browser || clientInfo.platform || ip) || t('未知设备');
  }

  renderDevices() {
    const {sessions: logins, devicesError} = this.data;
    const sessions = logins && groupDeviceSessions(logins);
    const count = this.find('.widget-device-count');
    count.hidden = !sessions;
    if (sessions) count.textContent = t(sessions.length === 1 ? '1 台' : '{count} 台').replace('{count}', sessions.length);
    const empty = this.find('.device-empty');
    empty.hidden = !!sessions?.length;
    delete empty.dataset.i18n;
    empty.textContent = t(devicesError ? '设备列表读取失败' : sessions ? '暂无已连接设备' : '正在读取…');
    const list = this.find('.device-pills');
    list.hidden = !empty.hidden;
    const activeSince = Date.now() / 1000 - 300;
    const devices = (sessions || []).slice(0, 6).map(row => {
      const {kind, platform} = row.clientInfo || {};
      return {
        id: row.id,
        name: this.deviceName(row),
        mobile: kind === 'app' || ['Android', 'iOS', 'iPadOS', 'HarmonyOS'].includes(platform),
        active: this.gateway.running && (row.lastSeen || row.created) >= activeSince,
      };
    });
    const {dataDir} = this.gateway;
    const signature = JSON.stringify([dataDir, devices, BridgeI18n.language()]);
    if (this.deviceSignature === signature) return;
    this.deviceSignature = signature;
    const template = document.getElementById('overview-device-pill');
    list.replaceChildren(...devices.map(({id, name, mobile, active}) => {
      const button = template.content.firstElementChild.cloneNode(true);
      button.classList.toggle('is-idle', !active);
      button.classList.toggle('is-mobile', mobile);
      button.querySelector('.device-pill-name').textContent = name;
      button.title = name + ' (' + t(active ? '近期活跃' : '非活跃') + ')';
      button.setAttribute('aria-label', button.title);
      button.onclick = () => {
        if (dataDir === this.gateway.dataDir) this.selectTab('devices', id);
      };
      return button;
    }));
  }

  observeClients(clients) {
    const status = JSON.stringify(clients.map(({id, installed, enabled, connected}) => [id, installed, enabled, connected])
      .sort(([a], [b]) => a.localeCompare(b)));
    if (this.clientStatus !== null && this.clientStatus !== status) this.record('客户端状态已更新', {}, 'blue');
    this.clientStatus = status;
    const supported = [];
    const seen = new Set();
    for (const client of clients) {
      if (!client.enabled) continue;
      if (client.id === 'codex' || (client.parentId === 'codex' && client.kind === 'desktop')) {
        if (!seen.has('codex')) {
          seen.add('codex');
          supported.push({id: 'codex', name: 'Codex', icon: 'codex', mode: 'codex', raw: client});
        }
        continue;
      }
      const isQuotaClient = ['claude', 'deepseek', 'zcode', 'antigravity'].includes(client.id)
        || (client.capabilities?.accounts === true && !['codex-local', 'wsl-cli', 'wsl-claude-cli'].includes(client.kind));
      if (!isQuotaClient || seen.has(client.id)) continue;
      seen.add(client.id);
      supported.push({
        id: client.id,
        name: this.clean(client.name || client.id),
        icon: client.icon || client.family || client.id,
        provider: client.family || client.id,
        entry: client.kind === 'desktop-profile' ? client.id : null,
        mode: 'client',
        raw: client,
      });
    }
    this.quotaClients = supported.length ? supported : [{id: 'codex', name: 'Codex', icon: 'codex', mode: 'codex'}];
    if (!this.quotaClients.some(item => item.id === this.selectedQuotaId)) {
      this.selectedQuotaId = this.quotaClients[0].id;
    }
    if (this.data) {
      this.renderAccount();
      const active = this.activeQuotaClient();
      if (active.mode === 'client' && !this.data.clientQuotas?.[active.id]?.value) {
        void this.readClientQuota(this.data, active);
      }
    }
    this.renderActivity();
  }

  record(key, values = {}, tone = '') {
    this.events.unshift({key, values, tone, at: Date.now()});
    this.events.length = Math.min(this.events.length, 3);
  }

  renderActivity() {
    const sessions = (this.data?.sessions || []).filter(row => row.created > 0);
    const logins = sessions.sort((a, b) => b.created - a.created).slice(0, 3).map(row => ({
      key: '{device} 已登录', values: {device: this.deviceName(row)}, tone: 'blue', at: row.created * 1000,
    }));
    const events = [...this.events, ...logins].sort((a, b) => b.at - a.at).slice(0, 3);
    const signature = JSON.stringify([events, BridgeI18n.language()]);
    if (this.activitySignature === signature) return;
    this.activitySignature = signature;
    const list = this.find('.activity-list');
    list.hidden = !events.length;
    this.find('.activity-empty').hidden = !list.hidden;
    const format = new Intl.DateTimeFormat(BridgeI18n.locale(), {hour: '2-digit', minute: '2-digit', hourCycle: 'h23'});
    list.replaceChildren(...events.map(({key, values, tone, at}) => {
      const item = document.createElement('li');
      item.className = 'activity-item';
      const dot = document.createElement('span');
      dot.className = 'activity-dot' + (tone ? ' is-' + tone : '');
      dot.setAttribute('aria-hidden', 'true');
      const time = document.createElement('time');
      time.className = 'activity-time tabular';
      time.dateTime = new Date(at).toISOString();
      time.textContent = format.format(at);
      time.title = new Date(at).toLocaleString(BridgeI18n.locale());
      const text = document.createElement('span');
      text.className = 'activity-text';
      text.textContent = text.title = t(key).replace(/\{(\w+)\}/g, (_, name) => values[name]);
      item.append(dot, time, text);
      return item;
    }));
  }

  clean(value) { return (value || '').replace(/\s*[·\n]\s*/g, ' ').trim(); }
}
