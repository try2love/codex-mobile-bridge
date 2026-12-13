'use strict';

function createNotificationPage() {
  const { node, formActions } = DesktopUI;
  const dialog = $('notice-dialog'),
    form = $('notice-form');
  const actions = formActions(form, '保存', '取消');
  const editorNames = {
    picker: '添加通道',
    guide: '接入指南',
    mobile: '手机 App',
    address: '网关入口通知',
    content: '通知内容',
    links: '通知跳转',
    webhook: 'Webhook',
    bark: 'Bark',
    ntfy: 'ntfy',
    pushplus: 'PushPlus',
  };
  const providers = {
    bark: {
      flag: 'barkEnabled',
      badge: 'iPhone',
      help: '推送到 iPhone 或 iPad',
      secret: 'bark-key',
      present: (n) => n.hasBarkKey || (n.barkServer && n.barkServer !== 'https://api.day.app'),
      remove: { barkEnabled: false, barkServer: 'https://api.day.app', clearBarkKey: true },
    },
    ntfy: {
      flag: 'enabled',
      badge: 'Android',
      help: '通过订阅主题接收通知',
      secret: 'ntfy-token',
      present: (n) => n.topic || n.hasToken || (n.server && n.server !== 'https://ntfy.sh'),
      remove: { enabled: false, server: 'https://ntfy.sh', topic: '', clearToken: true },
    },
    pushplus: {
      flag: 'pushplusEnabled',
      badge: '微信',
      help: '通过微信服务号接收通知',
      secret: 'pushplus-token',
      present: (n) => n.hasPushplusToken,
      remove: { pushplusEnabled: false, clearPushplusToken: true },
    },
  };
  const fields = {
    mobile: { mobileEnabled: 'mobile-enabled', mobileAppLinks: 'mobile-app-links' },
    content: { includeTitle: 'include-title', includeAnswer: 'include-answer' },
    links: { clickBase: 'click-base', mobileAppLinks: 'notice-open-app' },
    address: { addressName: 'address-name' },
    bark: {
      barkEnabled: 'bark-enabled',
      barkServer: 'bark-server',
      barkKey: 'bark-key',
      clearBarkKey: 'clear-bark-key',
    },
    ntfy: {
      enabled: 'ntfy-enabled',
      server: 'ntfy-server',
      topic: 'ntfy-topic',
      token: 'ntfy-token',
      clearToken: 'clear-token',
    },
    pushplus: {
      pushplusEnabled: 'pushplus-enabled',
      pushplusToken: 'pushplus-token',
      clearPushplusToken: 'clear-pushplus-token',
    },
  };
  let editor = '',
    adding = false,
    writing = false,
    generation = 0,
    dialogRevision = 0;
  let signature = '',
    baseline;
  const tests = new Map();
  const gear = () => document.querySelector('[data-tab="advanced"] svg').cloneNode(true);
  const clean = (error) => t(error.message.replace(/^Error invoking remote method '[^']+': (?:Error: )?/, ''));
  const channelKey = (kind, id) => (kind === 'webhook' && id && id !== 'legacy' ? 'webhook:' + id : kind);
  const present = (kind, n) => Boolean(n[providers[kind].flag] || providers[kind].present(n));

  function leave() {
    if (dialog.open) close();
    signature = '';
  }
  function reset() {
    generation++;
    form.inert = false;
    actions.save.disabled = false;
    writing = false;
    tests.clear();
    leave();
    $('notice-channels').replaceChildren();
  }
  function delivery(status, key) {
    const target = snapshot.notifications.deliveryTargets?.[key];
    const record = status?.[key];
    return record && record.target === target ? record : { target };
  }
  function detail(status, key) {
    const data = delivery(status, key);
    let test = tests.get(key);
    if (test && (test.busy ? test.target !== data.target : test.record !== JSON.stringify(data))) {
      tests.delete(key);
      test = null;
    }
    const parts = [];
    if (data.error) parts.push({ failed: true, text: t('最近一次投递失败') + ' · ' + t(data.error) });
    else if (data.lastSent) {
      const date = new Date(data.lastSent * 1000).toLocaleString(BridgeI18n.locale());
      parts.push({ text: t('最近一次发送：') + date });
    }
    if (test?.busy) parts.push({ text: t('正在发送测试通知…') });
    else if (test?.error) parts.push({ failed: true, text: t('测试失败') + ' · ' + test.error });
    else if (test?.accepted) parts.push({ text: t('测试请求已接受') });
    if (!parts.length) parts.push({ text: t('尚无发送记录') });
    return parts;
  }
  function row(kind, name, badge, enabled, data, hook) {
    const id = hook?.webhookId,
      key = channelKey(kind, id);
    const item = node('div', 'entity-row');
    item.dataset.channel = key;
    const text = node('div', 'row-text'),
      title = node('span', 'row-title');
    title.textContent = name;
    if (badge) title.append(node('span', 'ui-badge', badge));
    const status = node('span', 'notice-caption');
    status.setAttribute('role', 'status');
    const parts = kind === 'mobile' ? [{ text: t('同步任务提醒到收件箱') }] : detail(data, key);
    const result = tests.get(key);
    if (!enabled) status.textContent = t('未启用');
    else {
      if (!parts.some(part => part.failed)) status.append(node('span', 'notice-enabled', '已启用'), ' · ');
      parts.forEach((part, index) => {
        if (index) status.append(' · ');
        const label = node('span', part.failed ? 'is-failed' : '');
        label.textContent = part.text;
        status.append(label);
      });
    }
    text.append(title, status);
    item.append(text);
    const edit = node('button', 'ghost-icon-btn');
    edit.type = 'button';
    edit.title = name + ' ' + t('设置');
    edit.setAttribute('aria-label', edit.title);
    edit.append(gear());
    edit.disabled = writing || !!result?.busy;
    edit.onclick = () => {
      if (hook) selectWebhook(id);
      open(kind);
    };
    const toggle = node('input', 'ui-switch');
    toggle.type = 'checkbox';
    toggle.setAttribute('role', 'switch');
    toggle.setAttribute('aria-label', name);
    toggle.checked = enabled;
    toggle.disabled = edit.disabled;
    toggle.onchange = () =>
      hook
        ? save({ action: 'upsert', webhookId: id, webhookEnabled: toggle.checked }, key, true)
        : save({ [kind === 'mobile' ? 'mobileEnabled' : providers[kind].flag]: toggle.checked }, key);
    item.append(edit, toggle);
    return item;
  }
  function render(value) {
    if (!value) return;
    $('security-enabled').checked = value.notifications.securityEnabled !== false;
    $('address-enabled').checked = !!value.notifications.addressEnabled;
    if (activeTab !== 'notifications') return;
    const n = value.notifications,
      status = value.notificationStatus || {};
    $('notice-summary').textContent = t(
      n.includeAnswer
        ? n.includeTitle
          ? '聊天标题和回答预览'
          : '回答预览'
        : n.includeTitle
          ? '仅聊天标题'
          : '隐藏标题和回答'
    );
    $('notice-target').textContent = n.mobileAppLinks
      ? t('优先打开手机 App')
      : n.clickBase || t('自动选择网关入口');
    for (const id of [
      'notice-add',
      'security-enabled',
      'address-enabled',
      'notice-address',
      'notice-content',
      'notice-links',
    ])
      $(id).disabled = writing;
    const next = JSON.stringify([BridgeI18n.language(), n, status, writing, [...tests]]);
    if (next === signature) return;
    signature = next;
    const list = $('notice-channels');
    const focus = document.activeElement,
      prior = focus?.closest('[data-channel]')?.dataset.channel;
    const rows = [row('mobile', t('手机 App'), '', n.mobileEnabled !== false, {})];
    for (const [kind, provider] of Object.entries(providers)) {
      if (!present(kind, n)) continue;
      rows.push(
        row(
          kind,
          editorNames[kind],
          provider.badge,
          !!n[provider.flag],
          status
        )
      );
    }
    for (const hook of webhookRows()) {
      if (hook.webhookId === 'legacy' && !hook.hasWebhookUrl && !hook.webhookEnabled) continue;
      rows.push(
        row(
          'webhook',
          webhookDisplayName(hook),
          'Webhook',
          !!hook.webhookEnabled,
          status,
          hook
        )
      );
    }
    const gatewayError = $('notice-gateway-error');
    gatewayError.textContent = status.error ? t(status.error) : '';
    gatewayError.hidden = !status.error;
    list.replaceChildren(...rows);
    if (prior) {
      const target = rows.find((item) => item.dataset.channel === prior);
      target
        ?.querySelector(focus.matches('input') ? 'input' : '.ghost-icon-btn')
        ?.focus({ preventScroll: true });
    }
  }

  function sync(n) {
    for (const [kind, mapping] of Object.entries(fields)) {
      if (editor === kind) continue;
      for (const [key, id] of Object.entries(mapping)) {
        const field = $(id);
        if (providers[kind]?.secret === id) continue;
        if (field.type === 'checkbox') field.checked = !!n[key];
        else field.value = n[key] ?? ({ server: 'https://ntfy.sh', barkServer: 'https://api.day.app' }[key] || '');
      }
    }
  }
  function read(kind) {
    const changes = {};
    for (const [key, id] of Object.entries(fields[kind] || {})) {
      const field = $(id);
      changes[key] =
        providers[kind]?.secret === id
          ? submittedSecret(id)
          : field.type === 'checkbox'
            ? field.checked
            : field.value.trim();
    }
    return changes;
  }
  function message(text, error) {
    if (!dialog.open) return false;
    actions.error.textContent = t(text.replace(/^Error invoking remote method '[^']+': (?:Error: )?/, ''));
    actions.error.classList.toggle('is-info', !error);
    return true;
  }
  function close() {
    if (!dialog.open) return;
    dialogRevision++;
    dialog.close();
    if (editor === 'webhook') {
      if (webhookCreating) webhookSelectedId = webhookRows()[0]?.webhookId || 'legacy';
      webhookCreating = false;
      renderWebhookEditor(webhookRow());
      syncWebhookDelete();
    }
    editor = '';
    sync(snapshot.notifications);
    for (const { secret } of Object.values(providers)) {
      const field = $(secret);
      if (field.type === 'text') field.parentNode.querySelector('.secret-eye').click();
      field.value = '';
    }
    clearNotificationSecrets();
  }
  function open(kind, create = false) {
    if (!snapshot || writing || webhookSaving) return;
    const picker = kind === 'picker',
      guide = kind === 'guide',
      hook = kind === 'webhook';
    if (editor && editor !== kind && editor !== 'picker') close();
    sync(snapshot.notifications);
    dialogRevision++;
    editor = kind;
    adding = create;
    actions.error.textContent = '';
    $('notice-heading').textContent = t(editorNames[kind]);
    $('notice-picker').hidden = !picker;
    for (const part of form.querySelectorAll('details'))
      part.open = part.parentNode.dataset.editor === 'guide' && !part.classList.contains('guide-more');
    $('notice-close').hidden = picker;
    $('notice-back').hidden = !create;
    $('notice-remove').hidden = create || !providers[kind];
    if (hook || providers[kind]) renderNotificationStatus(snapshot);
    for (const part of form.querySelectorAll('[data-editor]')) part.hidden = part.dataset.editor !== kind;
    for (const item of form.querySelectorAll('[aria-invalid]')) item.removeAttribute('aria-invalid');
    actions.save.hidden = guide || picker || hook;
    actions.cancel.hidden = hook;
    actions.cancel.textContent = t(guide ? '关闭' : '取消');
    actions.save.textContent = t(create ? '添加' : '保存');
    if (picker) {
      for (const [key, provider] of Object.entries(providers)) {
        const used = present(key, snapshot.notifications);
        const option = $(key + '-add');
        option.disabled = used;
        option.replaceChildren(
          node('span', 'row-title', editorNames[key]),
          node('span', 'notice-caption', used ? '已添加' : provider.help)
        );
      }
      $('webhook-add').replaceChildren(
        node('span', 'row-title', 'Webhook'),
        node('span', 'notice-caption', '飞书、钉钉、Discord 或自定义服务')
      );
    }
    if (providers[kind]) {
      const provider = providers[kind];
      if (create) $(fields[kind][provider.flag]).checked = true;
      const send = $(kind === 'ntfy' ? 'test-notification' : 'test-' + kind);
      send.hidden = create;
      const clear = $({ ntfy: 'clear-token', bark: 'clear-bark-key', pushplus: 'clear-pushplus-token' }[kind]);
      const saved = { ntfy: 'hasToken', bark: 'hasBarkKey', pushplus: 'hasPushplusToken' }[kind];
      clear.closest('label').hidden = !snapshot.notifications[saved];
      void loadSavedSecrets();
    }
    if (hook) {
      $('webhook-save').textContent = t(create ? '添加' : '保存');
      $('test-webhook').hidden = create;
      for (const [id, flag] of [
        ['url', 'hasWebhookUrl'],
        ['headers', 'hasWebhookHeaders'],
        ['sign-secret', 'hasWebhookSignSecret'],
      ]) {
        $('clear-webhook-' + id).closest('label').hidden = create || !webhookRow()[flag];
      }
    }
    baseline = read(kind);
    if (!dialog.open) dialog.showModal();
    dialog.scrollTop = 0;
    const target = picker
      ? form.querySelector('#notice-picker button:enabled')
      : form.querySelector('[data-editor]:not([hidden]) input:not([type=checkbox]):enabled');
    (target || $('notice-close')).focus({ preventScroll: true });
  }
  async function save(changes, key, hook = false) {
    if (writing || !snapshot) return;
    const epoch = generation,
      directory = snapshot.dataDir;
    writing = true;
    actions.save.disabled = true;
    if (dialog.open) form.inert = true;
    render(snapshot);
    try {
      const result = unwrapValidation(
        await (hook ? api.webhookEndpoint(changes, directory) : api.notificationSettings(changes, directory))
      );
      if (epoch !== generation) return;
      snapshotEvent++;
      tests.delete(key);
      if (dialog.open) close();
      const notifications = hook ? { ...snapshot.notifications, ...result } : result;
      applySnapshot({ ...snapshot, notifications });
      feedback(t('配置已保存'));
    } catch (error) {
      if (epoch !== generation) return;
      if (dialog.open) {
        form.inert = false;
        showError(error, message);
      } else feedback(clean(error), true);
    } finally {
      if (epoch === generation) {
        writing = false;
        form.inert = false;
        actions.save.disabled = false;
        render(snapshot);
      }
    }
  }
  async function test(kind, id) {
    const key = channelKey(kind, id),
      epoch = generation;
    if (tests.get(key)?.busy || writing) return;
    const origin = dialogRevision;
    function report(text, error = false) {
      if (origin !== dialogRevision) return;
      if (editor === kind && dialog.open) message(text, error);
      else if (!dialog.open && activeTab === 'notifications') feedback(text, error);
    }
    if (
      (kind === 'webhook' && webhookDirty()) ||
      (editor === kind && JSON.stringify(read(kind)) !== JSON.stringify(baseline))
    ) {
      report(t('请先保存通知配置，再发送测试通知。'), true);
      return;
    }
    const data = delivery(snapshot.notificationStatus, key);
    const record = JSON.stringify(data);
    const pending = { busy: true, target: data.target };
    tests.set(key, pending);
    renderNotificationStatus(snapshot);
    try {
      const request = { channel: kind };
      if (id) request.webhookId = id;
      const result = await api.testNotification(request, snapshot.dataDir);
      if (epoch !== generation || tests.get(key) !== pending) return;
      tests.set(key, { accepted: true, record });
      report(result.message);
    } catch (error) {
      if (epoch !== generation || tests.get(key) !== pending) return;
      tests.set(key, { error: clean(error), record });
      report(clean(error), true);
    } finally {
      if (epoch === generation) renderNotificationStatus(snapshot);
    }
  }

  $('notice-address').append(gear());
  $('notice-help').onclick = () => open('guide');
  $('notice-add').onclick = $('notice-back').onclick = () => open('picker');
  $('notice-close').onclick = $('webhook-cancel').onclick = actions.cancel.onclick = () => {
    if (!writing && !webhookSaving) close();
  };
  $('notice-remove').onclick = () => {
    if (window.confirm(t('移除后将清除该通道的配置。确定移除？'))) void save(providers[editor].remove, editor);
  };
  for (const kind of Object.keys(providers)) $(kind + '-add').onclick = () => open(kind, true);
  for (const kind of ['address', 'content', 'links']) $('notice-' + kind).onclick = () => open(kind);
  $('address-enabled').onchange = (event) => save({ addressEnabled: event.target.checked }, 'address');
  $('security-enabled').onchange = (event) => save({ securityEnabled: event.target.checked }, 'security');
  dialog.oncancel = (event) => {
    event.preventDefault();
    if (!writing && !webhookSaving) close();
  };
  form.onsubmit = (event) => {
    event.preventDefault();
    if (editor === 'webhook') return $('webhook-save').click();
    if (!fields[editor]) return;
    const changes = read(editor);
    if (providers[editor]) {
      const server = editor === 'bark' ? 'barkServer' : editor === 'ntfy' ? 'server' : null;
      if (
        !adding &&
        server &&
        snapshot.notifications[server] &&
        baseline[server] !== snapshot.notifications[server]
      ) {
        return message(t('服务地址已变化，请重新打开通道设置。'), true);
      }
      if (adding) {
        if (present(editor, snapshot.notifications))
          return message(t('该通道已添加，请关闭弹窗后从列表编辑。'), true);
        changes.createChannel = editor;
      }
      const { flag } = providers[editor];
      if (
        adding &&
        !changes[flag] &&
        !changes.barkKey &&
        !changes.pushplusToken &&
        !changes.topic &&
        !changes.token
      ) {
        return message(t('请填写接收信息。'), true);
      }
    }
    // Other clients can edit notification settings while this dialog is open.
    if (!adding) {
      for (const key in changes) if (changes[key] === baseline[key]) delete changes[key];
    }
    if (!Object.keys(changes).length) return close();
    return save(changes, editor);
  };
  function webhookChanged(id) {
    tests.delete(channelKey('webhook', id));
    snapshotEvent++;
  }
  return { render, detail, sync, open, close, leave, reset, message, test, webhookChanged };
}
