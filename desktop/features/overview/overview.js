'use strict';

class DesktopOverview {
  constructor({root, hero, api, connections, selectTab, reportError}) {
    Object.assign(this, {root, hero, api, connections, selectTab, reportError});
    this.pills = root.querySelector('#overview-client-pills');
    this.widgets = new OverviewWidgets({
      root, api, selectTab,
      manageClient: client => this.connections?.manageClient(client),
    });
    root.querySelector('#overview-manage-clients').onclick = () => {
      selectTab('accounts');
      window.GatewayLayout.selectClient(null);
    };
  }

  render(snapshot, {starting, stopping, failure, blocked}) {
    const {runtime, dataDir, preferences} = snapshot;
    const {root: panel, hero} = this;
    const running = runtime.running;
    const state = running ? 'running' : starting ? 'starting' : failure ? 'error' : 'stopped';
    hero.dataset.state = state;
    panel.dataset.gatewayRunning = String(running);
    const label = hero.querySelector('#hero-title');
    const title = t(stopping ? '正在停止网关' : {
      stopped: '网关已停止', starting: '正在启动', running: '网关运行中', error: '启动失败',
    }[state]);
    if (label.textContent !== title) label.textContent = title;
    const port = hero.querySelector('#hero-port-chip');
    port.disabled = blocked || starting;
    hero.querySelector('#hero-chip-text').textContent = t('端口') + ' ' + preferences.port
      + (failure?.portOccupied ? ' ' + t('冲突') : '');
    hero.querySelector('.hero-error-row').hidden = state !== 'error';
    const error = hero.querySelector('#hero-error-text');
    const message = failure ? t(failure.message).replace(/\s*[·\n]\s*/g, ' ') : '';
    if (error.textContent !== message) error.textContent = message;

    this.renderPrimaryAction(running, starting, t(starting ? '启动中' : failure ? '重试启动' : '启动网关'));
    hero.querySelector('#stop').hidden = !running;
    const fix = hero.querySelector('#hero-fix-port');
    fix.hidden = !failure?.portOccupied;
    fix.disabled = blocked;

    this.renderAddressStatus(snapshot);
    const profile = JSON.stringify([dataDir, runtime.instanceId, running]);
    if (this.clientProfile?.key !== profile) {
      this.clientProfile = {key: profile, fastRetryUsed: false};
      this.clients = null;
      this.clientError = '';
      this.refreshClients();
    }
    this.renderClients();
  }

  renderAddressStatus(snapshot) {
    this.renderAddresses(snapshot);
    this.widgets.render(snapshot);
  }

  renderPrimaryAction(running, starting, text) {
    const start = this.hero.querySelector('#start');
    const workbench = this.hero.querySelector('#overview-workbench');
    const spinner = this.hero.querySelector('#hero-spinner');
    const label = this.hero.querySelector('#hero-start-label');
    const morph = start.parentElement;
    const changing = start.dataset.inactive !== String(running)
      || (!running && (label.textContent !== text || spinner.hidden === starting));
    const previousWidth = changing && morph.offsetWidth ? getComputedStyle(morph).width : '';

    start.dataset.inactive = String(running);
    workbench.dataset.inactive = String(!running);
    spinner.hidden = !starting;
    if (label.textContent !== text) label.textContent = text;
    if (!changing) return;

    this.primaryWidthAnimation?.cancel();
    if (!previousWidth || window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    // Read the intrinsic width after the inactive button has left the grid flow.
    const style = getComputedStyle(morph);
    if (style.width === previousWidth) return;
    this.primaryWidthAnimation = morph.animate([{width: previousWidth}, {width: style.width}], {
      duration: 380,
      easing: style.getPropertyValue('--ui-ease-out').trim(),
    });
  }

  refreshClients() {
    if (document.hidden || this.root.hidden || !this.connections || !this.clientProfile) return;
    clearTimeout(this.clientTimer);
    if (this.clientRead) {
      this.clientRefreshQueued = true;
      return;
    }
    const profile = this.clientProfile;
    this.clientRead = Promise.resolve().then(() => this.api.desktopSessions({action: 'list'}))
      .then(value => {
        if (profile !== this.clientProfile) return;
        this.clientError = value.refreshError || '';
        if (value.clients?.length || (!value.pending && !this.clientError)) {
          this.clients = this.connections.visibleClients(value.clients || []);
          if (!value.pending && !this.clientError) this.widgets.observeClients(this.clients);
        }
        if (value.pending && !document.hidden && !this.root.hidden) {
          // Give an empty first load one quick retry while the file event reaches the desktop.
          const fast = !this.clients?.length && !profile.fastRetryUsed;
          if (fast) profile.fastRetryUsed = true;
          this.clientTimer = setTimeout(() => this.refreshClients(), fast ? 70 : 1500);
        }
      })
      .catch(error => {
        if (profile === this.clientProfile) this.clientError = error.message;
      })
      .finally(() => {
        this.clientRead = null;
        this.renderClients();
        if (!this.clientRefreshQueued) return;
        this.clientRefreshQueued = false;
        this.refreshClients();
      });
  }

  renderClients() {
    const rows = this.clients || [];
    const signature = JSON.stringify([this.clients, this.clientError, BridgeI18n.language()]);
    if (this.pills.dataset.clients === signature) return;
    this.pills.dataset.clients = signature;
    const chips = rows.map(client => {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'client-pill';
      button.dataset.clientId = client.id;
      button.classList.toggle('is-inactive', !client.enabled);
      button.classList.toggle('is-connected', !!(client.enabled && client.connected));
      const clientName = t(client.name).replace(/\s*·\s*/g, ' ');
      const state = t(!client.enabled ? '未启用' : client.connected ? '已接入' : '尚未连接');
      button.title = state;
      button.setAttribute('aria-label', clientName + ' (' + state + ')');

      const badge = document.createElement('span');
      const iconKey = client.icon || client.parentId || client.family || client.id;
      badge.className = 'client-pill-icon';
      badge.setAttribute('aria-hidden', 'true');
      const img = document.createElement('img');
      img.src = '../web/client-icons/' + iconKey + '.png';
      img.alt = '';
      img.onerror = () => {
        img.remove();
        badge.classList.add('tile-client');
        badge.textContent = [...clientName].slice(0, 2).join('');
      };
      badge.append(img);
      const name = document.createElement('span');
      name.className = 'client-pill-name';
      name.textContent = clientName;
      const dot = document.createElement('span');
      dot.className = 'client-pill-dot';
      dot.setAttribute('aria-hidden', 'true');
      button.append(badge, name, dot);
      button.onclick = () => {
        this.selectTab('accounts');
        void this.connections.manageClient(client);
      };
      return button;
    });
    if (!chips.length && (this.clients || this.clientError)) {
      const empty = document.createElement('span');
      empty.className = 'client-empty';
      empty.textContent = t(this.clientError ? '客户端状态读取失败' : '未接入客户端');
      if (this.clientError) empty.title = this.clientError.replace(/\s*·\s*/g, ' ');
      chips.push(empty);
    }
    this.pills.replaceChildren(...chips);
  }

  renderAddresses({urls, preferences, runtime}) {
    const list = this.root.querySelector('#addresses');
    const addresses = connectionEntrances(urls, preferences.connections);
    const language = BridgeI18n.language();
    const signature = JSON.stringify([addresses, runtime.running, language]);
    if (list.dataset.addresses === signature) return;
    list.dataset.addresses = signature;
    const previous = this.addressRows || new Map();
    this.addressRows = new Map(addresses.map(({url, kind, label}) => {
      const key = JSON.stringify([url, kind, label, runtime.running, language]);
      return [key, previous.get(key) || this.addressRow(url, kind, label, runtime.running)];
    }));
    for (const [key, row] of previous) {
      if (!this.addressRows.has(key)) row.remove();
    }
    let next = list.firstElementChild;
    for (const row of this.addressRows.values()) {
      if (row === next) next = row.nextElementSibling;
      else list.insertBefore(row, next);
    }
  }

  addressRow(url, kind, label, running) {
    const row = createOverviewAddressRow({
      url, kind, title: t(label), copyAddress: () => this.api.copy(url),
      openAddress: () => this.api.open(url), reportError: this.reportError,
    });
    const open = row.querySelector('.ghost-icon-btn');
    const qr = row.querySelector('.qr-pill-btn');
    if (kind === 'local') {
      open.className = 'open-pill-btn';
      const text = document.createElement('span');
      text.textContent = t('打开');
      open.append(text);
      qr.remove();
    } else {
      qr.querySelector('.entry-action-label').textContent = t('扫码');
      bindPairingAction(qr, url);
      qr.disabled = !running;
      qr.title = t(running ? '手机配对二维码' : '网关启动后可用');
    }
    return row;
  }
}

function createOverviewAddressRow({url, kind, title, copyAddress, openAddress, reportError}) {
  const t = BridgeI18n.t;
  const row = document.getElementById('overview-address-row').content.firstElementChild.cloneNode(true);
  row.dataset.kind = kind;
  row.querySelector('.row-title').textContent = title;
  const copy = row.querySelector('.url-copy-btn');
  copy.title = t('点击复制地址');
  copy.setAttribute('aria-label', t('复制地址') + ' ' + url);
  const copyLabel = copy.querySelector('.url-copy-label');
  const copyStatus = row.querySelector('.url-copy-status');
  const copyText = t('复制');
  const copiedText = t('已复制');
  copyLabel.textContent = copyText;
  const parts = /^(https?:\/\/)([^/?#]+)(.*)$/.exec(url);
  const host = document.createElement('span');
  host.className = 'url-host';
  host.textContent = parts[2];
  copy.querySelector('.url-value').append(parts[1], host, parts[3]);
  let copyTimer;
  copy.onclick = async () => {
    try {
      await copyAddress();
      copy.classList.add('is-copied');
      copyLabel.textContent = copyStatus.textContent = copiedText;
      clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copy.classList.remove('is-copied');
        copyLabel.textContent = copyText;
        copyStatus.textContent = '';
      }, 1500);
    } catch (error) {
      reportError(error);
    }
  };
  const open = row.querySelector('.ghost-icon-btn');
  open.title = t('在浏览器打开');
  open.setAttribute('aria-label', t('打开') + ' ' + title);
  open.onclick = () => openAddress().catch(reportError);
  return row;
}
