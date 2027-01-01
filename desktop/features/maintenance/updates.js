'use strict';

function DesktopUpdates({ $, api, t, feedback, refresh, read, visible, hideBanner, installBlocker, lock }) {
  function detail(value) {
    if (value.message) return value.message;
    if (value.skipped || value.state === 'skipped') return '已跳过此版本。手动检查仍可更新。';
    if (value.state === 'available' && value.manualRelease)
      return '此版本缺少签名的 Linux 更新包信息，请从官方发布页手动安装。';
    if (value.state === 'downloaded') {
      if (value.canInstall === false || value.manualInstall)
        return '更新包已校验并保存，请手动完成安装或替换。当前版本仍在运行。';
      if (value.selected) return '所选安装包已校验并缓存，点击“切换版本并重启”完成安装。当前版本仍在运行。';
    }
    return {
      preparing: '正在验证并准备更新…',
      'installer-handoff': '更新包已校验并交给系统打开，请在安装器中完成安装。当前版本仍在运行。',
      'manual-release': '已打开官方发布页，请手动下载并安装此版本。',
      unsupported: '当前系统或运行方式不支持应用内更新，请从发布页面下载新版。',
    }[value.state];
  }
  let updateBusy = false,
    updateChannel,
    wasLocked = false;
  const updateCacheState = {
    entries: [],
    totalBytes: 0,
    selected: new Set(),
    loaded: false,
    loading: false,
    deleting: false,
    stale: true,
    error: '',
    message: '',
    listSignature: '',
  };
  let updateCacheSnapshot;
  function updateCacheBusy() {
    return updateBusy || ['checking', 'downloading', 'preparing', 'restarting'].includes(read()?.update?.state);
  }
  function updateCacheSize(value) {
    const bytes = Math.max(0, Number(value) || 0);
    if (bytes < 1024) return bytes + ' B';
    const units = ['KiB', 'MiB', 'GiB'];
    let size = bytes / 1024,
      index = 0;
    while (size >= 1024 && index < units.length - 1) {
      size /= 1024;
      index++;
    }
    return size.toLocaleString(BridgeI18n.locale(), { maximumFractionDigits: 1 }) + ' ' + units[index];
  }
  function renderUpdateCache() {
    const state = updateCacheState,
      busy = updateCacheBusy(),
      locked = busy || state.loading || state.deleting;
    const eligible = state.entries.filter((entry) => !entry.inUse);
    state.selected = new Set([...state.selected].filter((id) => eligible.some((entry) => entry.id === id)));
    const selected = state.selected.size;
    $('update-cache-all').disabled = locked || !eligible.length;
    $('update-cache-all').checked = eligible.length > 0 && selected === eligible.length;
    $('update-cache-all').indeterminate = selected > 0 && selected < eligible.length;
    $('update-cache-refresh').disabled = locked;
    $('update-cache-delete').disabled = locked || !selected;
    $('cache-summary').textContent = state.loaded ? updateCacheSize(state.totalBytes) : '';
    $('update-cache-summary').textContent = state.loaded
      ? t(state.entries.length === 1 ? '1 个更新包，{size}' : '{count} 个更新包，{size}')
          .replace('{count}', state.entries.length)
          .replace('{size}', updateCacheSize(state.totalBytes))
      : '';
    const message = state.deleting
      ? '正在删除所选缓存…'
      : state.loading
        ? '正在读取下载缓存…'
        : state.error
          ? '缓存操作失败，请重试。'
          : busy
            ? '更新进行中，暂时无法删除缓存。'
            : state.message || (!state.entries.length && state.loaded ? '暂无下载缓存。' : '');
    $('update-cache-state').textContent = t(message) + (state.error ? ' ' + t(state.error) : '');
    $('update-cache-state').classList.toggle('state-error', !!state.error);
    const signature = JSON.stringify([state.entries, BridgeI18n.language()]);
    if (signature !== state.listSignature) {
      state.listSignature = signature;
      $('update-cache-list').replaceChildren();
      for (const entry of state.entries) {
        const row = document.createElement('label'),
          box = document.createElement('input'),
          info = document.createElement('span'),
          version = document.createElement('strong'),
          details = document.createElement('small'),
          size = document.createElement('span');
        row.className = 'update-cache-entry';
        box.type = 'checkbox';
        box.dataset.updateCacheId = entry.id;
        info.className = 'update-cache-info';
        version.textContent = entry.version || t('未知版本');
        const platform = { darwin: 'macOS', win32: 'Windows', linux: 'Linux' }[entry.platform] || entry.platform;
        details.textContent =
          [platform, entry.arch].filter(Boolean).join(' / ') + ' / ' + String(entry.format || '').toUpperCase();
        info.append(version, details);
        size.className = 'update-cache-size';
        size.textContent = updateCacheSize(entry.size);
        if (entry.inUse) {
          const status = document.createElement('small');
          status.textContent = t('使用中');
          status.className = 'update-cache-in-use';
          size.append(status);
        }
        box.onchange = () => {
          if (updateCacheBusy() || state.loading || state.deleting || entry.inUse) return;
          if (box.checked) state.selected.add(entry.id);
          else state.selected.delete(entry.id);
          state.message = '';
          renderUpdateCache();
        };
        row.append(box, info, size);
        $('update-cache-list').append(row);
      }
    }
    for (const box of $('update-cache-list').querySelectorAll('input')) {
      box.checked = state.selected.has(box.dataset.updateCacheId);
      box.disabled = locked || !!state.entries.find((entry) => entry.id === box.dataset.updateCacheId)?.inUse;
    }
  }
  function acceptUpdateCache(value) {
    const state = updateCacheState;
    state.entries = value.entries || [];
    state.totalBytes = value.totalBytes || 0;
    state.loaded = true;
    state.stale = false;
  }
  async function loadUpdateCache(force = false) {
    const state = updateCacheState;
    if (
      typeof api.updateCache !== 'function' ||
      state.loading ||
      state.deleting ||
      updateCacheBusy() ||
      (!force && state.loaded && !state.stale)
    )
      return;
    state.loading = true;
    state.error = '';
    state.message = '';
    renderUpdateCache();
    try {
      acceptUpdateCache(await api.updateCache({ action: 'list' }));
    } catch (error) {
      state.error = error.message;
      state.stale = false;
    } finally {
      state.loading = false;
      renderUpdateCache();
    }
  }
  $('update-cache-all').onchange = () => {
    const state = updateCacheState;
    if (updateCacheBusy() || state.loading || state.deleting) return;
    state.selected = $('update-cache-all').checked
      ? new Set(state.entries.filter((entry) => !entry.inUse).map((entry) => entry.id))
      : new Set();
    state.message = '';
    renderUpdateCache();
  };
  $('update-cache-refresh').onclick = () => loadUpdateCache(true);
  $('update-cache-delete').onclick = async () => {
    const state = updateCacheState;
    if (updateCacheBusy() || state.loading || state.deleting || !state.selected.size) return;
    state.deleting = true;
    state.error = '';
    state.message = '';
    renderUpdate();
    try {
      const result = await api.updateCache({ action: 'delete', ids: [...state.selected] });
      if (result.entries) acceptUpdateCache(result);
      if (result.cancelled) state.message = '已取消删除，缓存已保留。';
      else {
        state.selected.clear();
        state.message = '所选下载缓存已删除。';
      }
    } catch (error) {
      state.error = error.message;
    } finally {
      state.deleting = false;
      renderUpdate();
    }
  };
  const updateVersionsState = {
    value: null,
    loading: false,
    selecting: false,
    error: '',
    filter: 'all',
    version: '',
    assetId: '',
    candidateId: '',
    signature: '',
  };
  function updateVersionRelease() {
    return updateVersionsState.value?.releases?.find((release) => release.version === updateVersionsState.version);
  }
  function updateVersionAsset() {
    return updateVersionRelease()?.assets?.find((asset) => asset.id === updateVersionsState.assetId);
  }
  function renderUpdateVersions() {
    const state = updateVersionsState,
      value = read()?.update || {},
      busy = updateCacheBusy() || updateCacheState.deleting || state.loading || state.selecting;
    const releases = (state.value?.releases || []).filter(
      (release) => state.filter === 'all' || release.channel === state.filter,
    );
    const signature = JSON.stringify([
      state.value,
      state.filter,
      state.version,
      state.assetId,
      BridgeI18n.language(),
    ]);
    if (signature !== state.signature) {
      state.signature = signature;
      $('update-versions-channel').value = state.filter;
      $('update-versions-version').replaceChildren(
        new Option(t('请选择版本'), ''),
        ...releases.map(
          (release) =>
            new Option(
              release.version +
                ' / ' +
                t(release.channel === 'preview' ? '预览版（Preview）' : '稳定版（Stable）'),
              release.version,
            ),
        ),
      );
      $('update-versions-version').value = state.version;
      $('update-versions-asset').replaceChildren(
        ...(updateVersionRelease()?.assets || []).map(
          (asset) =>
            new Option(String(asset.format).toUpperCase() + ' / ' + updateCacheSize(asset.size), asset.id),
        ),
      );
      $('update-versions-asset').value = state.assetId;
    }
    const platform =
      state.value &&
      [
        { darwin: 'macOS', win32: 'Windows', linux: 'Linux' }[state.value.platform] || state.value.platform,
        state.value.arch,
      ]
        .filter(Boolean)
        .join(' ');
    $('update-versions-platform').textContent =
      platform ||
      [{ darwin: 'macOS', win32: 'Windows', linux: 'Linux' }[api.platform], api.arch].filter(Boolean).join(' ');
    $('update-versions-refresh').disabled = busy;
    $('update-versions-channel').disabled = busy;
    $('update-versions-version').disabled = busy || !releases.length;
    $('update-versions-asset').disabled = busy || !updateVersionRelease();
    $('update-versions-package').textContent = updateVersionAsset()?.name || '';
    const message = state.loading
      ? '正在读取官方历史版本…'
      : state.selecting
        ? '正在读取所选安装包…'
        : state.error
          ? '历史版本操作失败，请重试。'
          : state.value && !releases.length
            ? '此渠道暂无适用于此电脑的安装包。'
            : '';
    $('update-versions-state').textContent = t(message) + (state.error ? ' ' + t(state.error) : '');
    $('update-versions-state').classList.toggle('state-error', !!state.error);
    const selected =
      value.selected && state.candidateId && state.candidateId === value.candidateId && !!updateVersionAsset();
    $('update-versions-download').disabled = busy || !selected;
    $('update-versions-install').disabled = busy || !selected || value.canInstall === false;
    $('update-versions-install').hidden = value.canInstall === false;
    $('update-versions-install').textContent = t(selected ? installLabel(value) : '切换版本并重启');
  }
  async function loadUpdateVersions(force = false) {
    const state = updateVersionsState;
    if (
      typeof api.updateVersions !== 'function' ||
      state.loading ||
      state.selecting ||
      updateCacheBusy() ||
      updateCacheState.deleting ||
      (state.value && !force)
    )
      return;
    const previousAsset = updateVersionAsset();
    let reselect = false;
    state.loading = true;
    state.error = '';
    renderUpdateVersions();
    try {
      state.value = await api.updateVersions({ action: 'list' });
      if (state.version) {
        const asset = updateVersionRelease()?.assets?.find((asset) => asset.name === previousAsset?.name);
        state.candidateId = '';
        if (asset) {
          state.assetId = asset.id;
          reselect = true;
        } else {
          state.version = '';
          state.assetId = '';
        }
      }
    } catch (error) {
      state.error = error.message;
    } finally {
      state.loading = false;
      renderUpdateVersions();
    }
    if (reselect) await selectUpdateVersion();
  }
  async function selectUpdateVersion() {
    const state = updateVersionsState;
    if (updateCacheBusy() || updateCacheState.deleting || state.selecting || !updateVersionAsset()) return;
    state.selecting = true;
    state.error = '';
    state.candidateId = '';
    updateBusy = true;
    renderUpdate();
    try {
      const value = await api.updateVersions({ action: 'select', id: state.assetId });
      state.candidateId = value.candidateId;
      await refresh();
    } catch (error) {
      state.error = error.message;
    } finally {
      state.selecting = false;
      updateBusy = false;
      renderUpdate();
    }
  }
  $('update-versions-channel').onchange = () => {
    const state = updateVersionsState;
    state.filter = $('update-versions-channel').value;
    if (state.version && state.filter !== 'all' && updateVersionRelease()?.channel !== state.filter) {
      state.version = '';
      state.assetId = '';
      state.candidateId = '';
    }
    renderUpdateVersions();
  };
  $('update-versions-version').onchange = () => {
    const state = updateVersionsState;
    state.version = $('update-versions-version').value;
    const assets = updateVersionRelease()?.assets || [];
    state.assetId = (assets.find((asset) => asset.format === 'zip') || assets[0])?.id || '';
    if (state.assetId) return selectUpdateVersion();
    renderUpdateVersions();
  };
  $('update-versions-asset').onchange = () => {
    updateVersionsState.assetId = $('update-versions-asset').value;
    return selectUpdateVersion();
  };
  $('update-versions-refresh').onclick = () => loadUpdateVersions(true);
  async function downloadUpdateCandidate(candidateId) {
    if (
      updateCacheBusy() ||
      updateCacheState.deleting ||
      !candidateId ||
      candidateId !== read()?.update?.candidateId
    )
      return;
    updateBusy = true;
    renderUpdate();
    try {
      await api.downloadUpdate({ candidateId });
      await refresh();
    } catch (error) {
      feedback(error.message, true);
    } finally {
      updateBusy = false;
      updateCacheState.stale = true;
      renderUpdate();
    }
  }
  $('update-versions-download').onclick = () => downloadUpdateCandidate(updateVersionsState.candidateId);
  $('update-versions-install').onclick = () => {
    if (updateVersionsState.candidateId && updateVersionsState.candidateId === read()?.update?.candidateId)
      return $('install-update').onclick();
  };
  function renderUpdateBanner(value) {
    if (!value) return;
    const banner = $('update-banner'),
      hidden = value.state !== 'available' || !!value.selected || hideBanner();
    if (banner.hidden !== hidden) banner.hidden = hidden;
  }
  function renderUpdate() {
    const value = read()?.update;
    if (!value) return;
    const busy =
      ['downloading', 'preparing', 'restarting'].includes(value.state) || updateBusy || updateCacheState.deleting;
    if (!updateBusy && value.channel) updateChannel = value.channel;
    updateChannel ??= value.current.includes('-') ? 'preview' : 'stable';
    renderMaintenanceUpdate($, t, value, updateChannel, busy, updateCacheSize);
    $('update-state').textContent = [
      value.canInstall === false && t('Test 版支持下载和缓存管理，请手动安装所选版本。'),
      t(detail(value) || ''),
      value.path,
    ]
      .filter(Boolean)
      .join('\n');
    $('update-badge').hidden = value.state !== 'available' || !!value.selected;
    renderUpdateBanner(value);
    $('update-banner').textContent = t('发现新版本，点击查看：') + (value.version || '');
    $('update-notes').hidden = !value.notes;
    $('update-notes').textContent = value.notes || '';
    $('update-download').hidden = $('update-progress').hidden = value.state !== 'downloading';
    $('update-progress').value = value.total ? (100 * value.received) / value.total : 0;
    let result = read().updateResult;
    // A successful record describes the app that was installed at that time.
    // Manual app replacement preserves this data file, so an old success cannot
    // claim that the newly deployed binary is still that older release.
    if (result?.state === 'updated' && result.version !== value.current) result = null;
    $('update-result').hidden = !result;
    $('update-result').classList.toggle('is-warn', !!result && result.state !== 'updated');
    $('update-result').textContent = result
      ? result.state === 'updated'
        ? t('已更新到 ') + result.version
        : result.recovered
          ? t('上次更新未完成，已恢复原版本。') + ' ' + t(result.message)
          : t('更新恢复未完成，请查看数据目录中的 desktop-update.log。')
      : '';
    if (busy || wasLocked) {
      wasLocked = busy;
      lock(busy);
    }
    const cacheSnapshot = JSON.stringify([value.state, value.path]);
    if (
      updateCacheSnapshot !== undefined &&
      updateCacheSnapshot !== cacheSnapshot &&
      ['downloading', 'preparing', 'restarting', 'downloaded', 'installer-handoff', 'error'].includes(value.state)
    )
      updateCacheState.stale = true;
    updateCacheSnapshot = cacheSnapshot;
    renderUpdateCache();
    renderUpdateVersions();
    if (visible()) {
      if (updateCacheState.stale) loadUpdateCache();
      if (!updateVersionsState.value && !updateVersionsState.error) loadUpdateVersions();
    }
  }
  async function checkUpdateChannel(channel) {
    if (updateBusy || updateCacheState.deleting) return;
    updateChannel = channel;
    updateBusy = true;
    renderUpdate();
    try {
      await api.checkUpdate({ channel: updateChannel });
      await refresh();
    } catch (error) {
      feedback(error.message, true);
    } finally {
      updateBusy = false;
      renderUpdate();
    }
  }
  $('refresh-update').onclick = $('check-update').onclick = () => checkUpdateChannel(updateChannel);
  for (const channel of ['stable', 'preview']) {
    $('channel-' + channel).onclick = () => channel !== updateChannel && checkUpdateChannel(channel);
  }
  $('skip-update').onclick = async () => {
    if (updateBusy || updateCacheState.deleting) return;
    updateBusy = true;
    renderUpdate();
    try {
      await api.skipUpdate();
      await refresh();
    } catch (error) {
      feedback(error.message, true);
    } finally {
      updateBusy = false;
      renderUpdate();
    }
  };
  $('install-update').onclick = async () => {
    const update = read()?.update;
    if (updateCacheBusy() || updateCacheState.deleting) return;
    if (update?.canInstall === false) {
      if (canDownloadChannel(update)) await downloadUpdateCandidate(update.candidateId);
      return;
    }
    const blocked = installBlocker();
    if (blocked) {
      feedback(blocked, true);
      return;
    }
    updateBusy = true;
    renderUpdate();
    try {
      await api.installUpdate({ candidateId: read()?.update?.candidateId });
      await refresh();
    } catch (error) {
      feedback(error.message, true);
    } finally {
      updateBusy = false;
      updateCacheState.stale = true;
      renderUpdate();
    }
  };
  $('update-releases').onclick = () => api.open('releases').catch((error) => feedback(error.message, true));

  return {
    render: renderUpdate,
    banner: renderUpdateBanner,
    formatSize: updateCacheSize,
    get busy() {
      return updateBusy;
    },
    get catalogue() {
      return {
        value: updateVersionsState.value,
        loading: updateVersionsState.loading,
        error: updateVersionsState.error,
      };
    },
  };
}

function canDownloadChannel(value) {
  return value.canInstall === false && value.canDownload === true && value.manualInstall === true &&
    !value.selected && !!value.candidateId && ['available', 'error'].includes(value.state);
}

function installLabel(value) {
  if (canDownloadChannel(value)) return '下载所选版本';
  if (value.manualRelease) return '打开官方发布页';
  if (value.manualInstall) return value.path ? '打开安装包' : '下载并打开安装包';
  if (value.selected) return '切换版本并重启';
  if (value.state === 'downloaded') return '重启并安装';
  if (value.intent === 'return-stable') return '返回稳定版并重启';
  if (value.intent === 'opt-in-preview') return '安装预览版并重启';
  return '更新并重启';
}

function renderMaintenanceUpdate($, t, value, channel, busy, size) {
  const { state, version, current, manualInstall, selected } = value;
  const ready = state === 'downloaded';
  const available = state === 'available';
  const locked = busy || state === 'checking' || state === 'unsupported';
  const labels = {
    idle: '尚未检查',
    checking: '正在检查',
    current: '已是最新',
    skipped: '已跳过',
    available: selected ? '已选择版本' : '有新版本',
    downloading: '下载中',
    preparing: '正在准备',
    restarting: '正在重启',
    error: '更新失败',
    downloaded: manualInstall || value.canInstall === false ? '已下载' : '待重启',
    'installer-handoff': '已打开安装包',
    'manual-release': '已打开发布页',
    unsupported: '不支持应用内更新',
  };
  const badge = $('update-status');
  badge.textContent = t(labels[state] || '');
  badge.className = 'ui-badge ' + (state === 'current' ? 'is-jade' : state === 'error' ? 'is-amber' : 'is-blue');
  $('update-version').textContent = 'v' + current + (version && version !== current ? ' → v' + version : '');
  $('home-upd-badge').hidden = !available || !!selected;
  $('home-upd-badge').setAttribute('aria-label', t('有新版本'));
  for (const key of ['stable', 'preview']) {
    const button = $('channel-' + key);
    button.disabled = locked;
    button.setAttribute('aria-pressed', String(key === channel));
  }
  $('refresh-update').disabled = $('check-update').disabled = locked;
  $('check-update').hidden = available || ready || ['downloading', 'preparing', 'restarting'].includes(state);
  $('skip-update').hidden = !available || value.skipped === true || !!selected;
  $('skip-update').disabled = locked;
  const install = $('install-update');
  install.hidden = (value.canInstall === false && !canDownloadChannel(value)) ||
    !version || !['available', 'downloaded', 'error'].includes(state);
  install.disabled = locked;
  install.textContent = t(installLabel(value));
  if (state === 'downloading') {
    const total = value.total
      ? ' / ' + size(value.total) + ' (' + Math.floor(((value.received || 0) / value.total) * 100) + '%)'
      : '';
    $('update-progress-label').textContent = [value.assetName, size(value.received) + total]
      .filter(Boolean)
      .join(' ');
  }
}
