'use strict';
function DesktopDevices({$, t, request, setWriting, navigate, feedback, formatSize, login, availableOnHost = true}) {
  const devices = DesktopDeviceState({request, feedback, setWriting, redraw: draw});
  const {load, change, editPolicy} = devices;
  const root = $('device-content'),
    modal = $('device-dialog'),
    up = $('page-back');
  const template = document.createElement('template');
  let current = {screen: 'home'},
    rows = new Map(),
    visible = false,
    pendingDevice,
    pendingFocus,
    lastSignature,
    usage;
  const pages = {
    home: {title: '登录与设备', render: home},
    device: {title: '设备详情', render: detail, act: deviceAction},
    login: {title: '登录详情', render: detail, act: deviceAction},
    auth: {title: '登录验证', render: auth, act: authAction},
    ip: {title: 'IP 访问管理', render: ipPage, act: ipAction},
  };
  const funnelNote = 'Funnel 公网入口需要启用网关登录验证；手机仍可扫码配对。';
  const proxyNote = '网关只收到代理地址。封禁它会影响所有通过该代理访问的设备。';
  const emptyAllowlist = '启用白名单前，请至少添加一个允许访问的 IP';
  const rules = {
    allowlist: {
      name: '白名单',
      icon: 'shield',
      summary: '仅允许白名单中的 IP',
      tip: '启用后仅允许白名单地址登录。黑名单和自动封禁优先。',
    },
    blocklist: {
      name: '黑名单',
      icon: 'ban',
      summary: '拒绝来自这些地址的登录',
      tip: '封禁 IP 会撤销关联登录，使用同一公网 IP 的其他设备也会受到影响。',
    },
    trustedProxies: {
      name: '可信代理',
      icon: 'pc',
      summary: '识别代理转发的真实 IP',
      tip: '仅在使用 NAS 等 HTTPS 反向代理时填写直连网关的代理 IP。代理必须覆盖或追加 X-Forwarded-For；本机 HTTPS 隧道自动受信任。未正确转发时显示代理 IP，封禁它会影响所有经该代理访问的设备。',
    },
    autoBlocks: {
      name: '自动封禁',
      icon: 'lock',
      summary: '连续 5 次输错账号或密码后封禁',
      tip: '同一 IP 连续 5 次输错账号或密码后永久封禁。重启或加入白名单都不会解封。',
    },
  };
  for (const [key, rule] of Object.entries(rules)) pages[key] = {...pages.ip, title: rule.name};
  const title = (view) => t(pages[view.screen].title);
  function session(state = devices.state()) {
    if (current.screen === 'login') return state.data?.sessions.find((s) => s.id === current.id);
    if (current.screen === 'device') return state.devices.find((d) => d.logins.some((s) => s.id === current.id));
  }
  const count = (label, n) => t(label).replace('{n}', n);
  const join = (...parts) => parts.filter(Boolean).join(' ');
  const esc = (value) =>
    String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
  let artwork = 0;
  function portrait({icon}, id = 'device-detail-') {
    if (!['phone', 'tablet'].includes(icon)) {
      const symbol =
        icon === 'browser'
          ? '<rect x="2" y="4" width="28" height="24" rx="5"/><path d="M3 11h26M7 7.5h.2m3 0h.2M13 17l-3 3 3 3m6-6 3 3-3 3"/>'
          : '<rect x="5" y="3" width="22" height="26" rx="6"/><path d="M12 12a4 4 0 1 1 6 3.5Q16 17 16 19m0 4v.2"/>';
      return `<span class="illustration generic" aria-hidden="true"><svg viewBox="0 0 32 32">${symbol}</svg></span>`;
    }

    const mobile = icon === 'phone';
    const [w, h, r] = mobile ? [48, 94, 11] : [64, 85, 8];
    const x = 50 - w / 2,
      y = (100 - h) / 2,
      pad = mobile ? 3 : 4;
    const [sky, peak, ice, base] = mobile
      ? ['#9de4ff', '#4c86ff', '#ebfcff', '#123fac']
      : ['#a9f4ec', '#00a693', '#f2ffda', '#005669'];
    return `<span class="illustration" aria-hidden="true"><svg viewBox="0 0 100 100">
 <defs>
 <linearGradient id="${id}rim" x2="0" y2="1"><stop stop-color="#c9d0db"/><stop offset=".18" stop-color="#546170"/><stop offset=".72" stop-color="#91a2b2"/><stop offset="1" stop-color="#485360"/></linearGradient>
 <linearGradient id="${id}sky" x2=".3" y2="1"><stop stop-color="${ice}"/><stop offset=".4" stop-color="${sky}"/><stop offset="1" stop-color="${peak}"/></linearGradient>
 <linearGradient id="${id}wave" x1="0" y1="1" x2="1" y2=".15"><stop stop-color="${base}"/><stop offset=".55" stop-color="${peak}"/><stop offset="1" stop-color="${ice}"/></linearGradient>
 <clipPath id="${id}clip"><rect x="${x + pad}" y="${y + pad}" width="${w - 2 * pad}" height="${h - 2 * pad}" rx="${r - pad}"/></clipPath>
 </defs>
 <rect x="${x}" y="${y}" width="${w}" height="${h}" rx="${r}" fill="#151a23" stroke="url(#${id}rim)" stroke-width="2"/>
 <g clip-path="url(#${id}clip)"><g transform="translate(${x} ${y}) scale(${w / 100} ${h / 100})">
 <rect width="100" height="100" fill="url(#${id}sky)"/>
 <path d="M-5 2Q82 53 14 110H-5Z" fill="${ice}" opacity=".6"/>
 <path d="M-5 87C48 63 36 40 105 14V110H-5Z" fill="url(#${id}wave)"/>
 <path d="M-5 105Q10 63 78 55Q101 52 105 36V110Z" fill="${base}" opacity=".65"/>
 <path d="M10 106Q29 65 75 61Q98 57 104 49V110Z" fill="url(#${id}wave)"/>
 </g></g>
 ${mobile ? '<circle cx="50" cy="10" r="2.2" fill="#12192b"/><rect x="41" y="90" width="18" height="1.4" rx=".7" fill="white"/>' : ''}
 </svg></span>`;
  }
  const shapes = {
    refresh: '<path d="M20 12a8 8 0 1 1-2.34-5.66L20 8M20 3v5h-5"/>',
    user: '<circle cx="12" cy="8" r="4"/><path d="M4 21v-2a8 5 0 0 1 16 0v2"/>',
    key: '<circle cx="8" cy="14" r="5"/><path d="m12 11 8-8m-4 4 3 3m-1-5 3 3"/>',
    file: '<rect x="5" y="3" width="14" height="18" rx="3"/><path d="M9 9h6m-6 4h6m-6 4h3"/>',
    clock: '<circle cx="12" cy="12" r="9"/><path d="M12 6v6l4 2"/>',
    chart: '<path d="M4 19V9m8 10V4m8 15v-7"/>',
    exit: '<path d="M10 4H5v16h5m-1-8h12m-5-5 5 5-5 5"/>',
    phone: '<use href="#ui-phone"/>',
    pc: '<use href="#ui-pc"/>',
    lock: '<rect x="5" y="10" width="14" height="11" rx="3"/><path d="M8 10V7a4 4 0 0 1 8 0v3m-4 4v3"/>',
    shield: '<path d="M12 3l7 3v5c0 4.5-3 8.3-7 10-4-1.7-7-5.5-7-10V6l7-3zM9 11l2 2 4-4"/>',
    ban: '<circle cx="12" cy="12" r="9"/><path d="M6 6l12 12"/>',
  };
  const svg = (icon) => `<svg aria-hidden="true" viewBox="0 0 24 24">${shapes[icon]}</svg>`;
  const button = (action, label, cls = 'btn is-pill is-soft') =>
    `<button type="button" class="${cls}" data-act="${action}">${action === 'refresh' ? svg('refresh') : ''}${t(label)}</button>`;
  const card = (body, cls = '') => `<div class="ui-card squircle ${cls}">${body}</div>`;
  const group = (name, body, tip = '') =>
    `<div class="group"><p class="ui-small-title caption">${t(name)}</p>${card(body)}${tip && `<p class="ui-field-help tip">${tip}</p>`}</div>`;
  const notice = (text) => `<div class="notice">${t(text)}</div>`;
  const sub = (text) => `<p class="ui-field-help">${t(text)}</p>`;
  const toggle = (label, attrs = '') =>
    `<label class="ui-field-row between">${t(label)}<input class="ui-switch" role="switch" type="checkbox" ${attrs}></label>`;
  function tileColor(action, icon) {
    if (action === 'mode' || ['shield', 'phone'].includes(icon)) return 'is-jade';
    if (['lock', 'chart', 'key'].includes(icon)) return 'is-iris';
    return ['ban', 'exit'].includes(icon) ? 'is-neutral' : 'is-blue';
  }
  function rowContent(icon, label, hint, value, interactive) {
    const end = value + (interactive ? '<span aria-hidden="true" class="chevron">›</span>' : '');
    return `<span class="row-leading">${icon}<span class="row-text"><span class="row-title">${label}</span>${hint && `<small>${hint}</small>`}</span></span>
      ${end && `<span class="row-end">${end}</span>`}`;
  }
  function row(action, label, icon, value = '', hint = '', cls = '') {
    const tile = `<span class="icon-tile squircle ${tileColor(action, icon)}">${svg(icon)}</span>`;
    const tag = action ? 'button' : 'div';
    const content = rowContent(
      tile,
      t(label),
      hint && t(hint),
      value && `<span class="value tabular">${esc(value)}</span>`,
      action,
    );
    return `<${tag} class="entity-row ${cls}" ${action ? `type="button" data-act="${action}"` : ''}>${content}</${tag}>`;
  }
  const date = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString(BridgeI18n.locale()) : '—');
  function recent(seconds) {
    const minutes = Math.floor((Date.now() / 1000 - seconds) / 60);
    return !seconds || minutes >= 60 ? date(seconds) : minutes < 1 ? t('刚刚') : count('{n} 分钟前', minutes);
  }
  function describe({clientInfo: i, name, ip, source, trustedDevice, remembered}) {
    i ||= {};
    const app = i.kind === 'app' || trustedDevice,
      tablet = i.platform === 'iPadOS' || /ipad|tablet/i.test(i.model);
    const phone = app || ['iOS', 'Android', 'HarmonyOS'].includes(i.platform);
    const build = i.build && !i.appVersion?.endsWith('.' + i.build) ? '(' + i.build + ')' : '';
    const version = app ? join(i.appVersion, build) : '';
    return {
      title: name || i.model || i.browser || ip,
      platform: join(i.platform, i.osVersion),
      version,
      icon: tablet ? 'tablet' : phone ? 'phone' : i.browser ? 'browser' : 'unknown',
      client: app
        ? join(t('手机 App'), version)
        : join(i.browser || t('浏览器'), i.browserVersion),
      source: t(
        source === 'proxy' ? '代理 IP（未提供客户端地址）' : source === 'forwarded' ? '经可信代理转发' : '直连地址',
      ),
      kind: t(trustedDevice ? '已绑定' : remembered ? '记住登录' : app ? '手机 App' : '网页登录'),
    };
  }
  function setText(node, text) {
    if (node.textContent !== text) node.textContent = text;
  }
  function updateRows(sessions) {
    const list = root.querySelector('.home-devices'),
      previous = rows;
    rows = new Map();
    sessions.forEach((s, index) => {
      const {id} = s,
        info = describe(s);
      const node = previous.get(id) || document.createElement('button');
      rows.set(id, node);
      if (!previous.has(id)) {
        node.className = 'entity-row device';
        node.onclick = () => go('device', id);
        node.type = 'button';
        node.innerHTML = rowContent(
          '',
          `<span></span><span class="kind ui-badge">${svg('shield')}<span></span></span>`,
          '<span></span><span class="device-break"></span>',
          '<span class="value tabular"></span>',
          true,
        );
      }
      if (node.dataset.icon !== info.icon) {
        node.dataset.icon = info.icon;
        node.querySelector('.illustration')?.remove();
        node.querySelector('.row-leading').insertAdjacentHTML('afterbegin', portrait(info, 'device-art-' + ++artwork));
      }
      const kind = node.querySelector('.kind');
      kind.classList.toggle('is-jade', !!s.trustedDevice);
      setText(kind.lastElementChild, s.confirmationPending ? t('等待确认') : info.kind);
      setText(node.querySelector('.row-title span'), info.title);
      const meta = [info.platform, info.version && join('App', info.version),
        s.logins.length > 1 && count('{n} 条登录记录', s.logins.length), s.source === 'proxy' && t('代理 IP')];
      setText(node.querySelector('small span'), meta.filter(Boolean).join(' · ') || info.client);
      setText(node.querySelector('.device-break'), s.ip);
      setText(node.querySelector('.value'), recent(s.lastSeen));
      const before = list.children[index] || null;
      if (node === before) return;
      if (node.parentNode === list && list.moveBefore) list.moveBefore(node, before);
      else list.insertBefore(node, before);
    });
    for (const [id, node] of previous) if (!rows.has(id)) node.remove();
  }
  function home({data, devices: groups, dirty, busy, error, login: {saved}}) {
    const available = data && !error;
    const total = data?.autoBlocks?.length;
    const blocked = total ? count('自动封禁 {n} 个 IP', total) : '';
    function status() {
      if (dirty) return t('有未保存的修改');
      if (!available) return t('暂不可用');
      if (blocked) return blocked;
      const {allowlistEnabled, blocklist} = data.policy;
      if (allowlistEnabled) return t('仅限白名单');
      return blocklist.length ? count('黑名单 {n} 个 IP', blocklist.length) : t('暂无封禁');
    }
    const access = dirty ? 'dirty' : blocked && available ? 'blocked' : '';
    const method = saved ? t(saved.auth.mode === 'none' ? '免密访问' : '账号密码') : '—';
    const refresh = !availableOnHost ? '' : busy ? t('正在读取…') : button('refresh', '刷新', 'btn is-pill is-surface');
    const empty = error
      ? esc(t(error)) + '<small>' + t('设备列表读取失败') + '</small>'
      : t(busy ? '正在读取…' : '暂无有效登录记录。');
    return [
      `<h2 class="ui-small-title caption">${t('安全设置')}</h2>`,
      card(
        row(saved && 'auth', '登录验证', 'lock', method) +
          row(available && 'ip', 'IP 访问管理', 'shield', status(), dirty ? blocked : '', access),
        'security',
      ),
      `<div class="ui-small-title-row"><h2 class="ui-small-title">${t('登录设备')}${available ? ' · ' + groups.length : ''}</h2><div class="ui-small-title-actions">${refresh}</div></div>`,
      card(available && groups.length ? '' : `<div class="empty" role="status">${empty}</div>`, 'home-devices'),
    ];
  }
  function loginList(logins) {
    const items = logins.map((entry) => {
      const label = describe(entry).version || t('手机 App');
      const hint = [entry.ip, join(t('登录时间'), date(entry.created))].filter(Boolean).join(' · ');
      const tile = `<span class="icon-tile squircle is-blue">${svg('clock')}</span>`;
      const seen = `<span class="value tabular">${esc(recent(entry.lastSeen))}</span>`;
      return `<button type="button" class="entity-row" data-act="login-${esc(entry.id)}">
        ${rowContent(tile, esc(label), esc(hint), seen, true)}</button>`;
    });
    return group('登录记录', items.join(''), '选择一条记录可查看用量或单独撤销登录。');
  }
  function detail({policy, device: d}) {
    const multiple = d.logins?.length > 1, individual = current.screen === 'login';
    const info = describe(d),
      client = d.clientInfo || {},
      app = client.kind === 'app' || d.trustedDevice;
    const identity = [
      ...(app || client.model ? [['设备型号', client.model]] : []),
      ['操作系统', info.platform],
      app ? ['App 版本', info.version] : ['浏览器', join(client.browser, client.browserVersion)],
    ].map(([key, value]) => `<div><small>${t(key)}</small><b>${esc(value || t('未上报'))}</b></div>`).join('');
    const props = [
      [info.source, d.ip],
      [t('最近访问'), recent(d.lastSeen)],
      [t('登录时间'), date(d.created)],
      [t('有效期至'), d.expires ? date(d.expires) : t('不自动过期')],
    ];
    if (d.source === 'forwarded' && d.peer) props.push([t('直连代理'), d.peer]);
    const meta = [...new Set([app ? t('手机 App') : t('网页登录'), info.kind,
      multiple && count('{n} 条登录记录', d.logins.length)])]
      .filter(Boolean)
      .map((text) => `<span>${esc(text)}</span>`)
      .join('');
    const grid = props
      .map(([key, value], i) => `<div class="${i ? '' : 'ip-address'}"><small>${key}</small><b>${esc(value)}</b></div>`)
      .join('');
    return [
      !multiple && d.source === 'proxy' ? notice(proxyNote) : '',
      card(
        `<div class="ui-field-row summary">${portrait(info)}<div class="grow"><h3>${esc(info.title)}</h3>
        <small class="device-meta ui-field-row">${meta}</small></div>${individual ? '' : button('rename', '重命名')}</div>
        <div class="pair identity">${identity}</div>${multiple ? '' : `<div class="pair">${grid}</div>`}`,
        'box',
      ),
      d.confirmationPending ? card(row('approve-device', '确认原手机', 'shield', t('输入确认码'))) : '',
      multiple ? loginList(d.logins) : card(
        row('usage', '传输用量', 'chart', usage?.id === d.id ? formatSize(usage.total) : t('查看明细')) +
          row('allow', policy.allowlist.includes(d.ip) ? '查看白名单' : '加入白名单', 'shield', d.ip),
      ),
      card(
        row('revoke', revokeLabel(d), 'exit', '', revokeHint(d), 'risk') +
          (multiple ? '' : row('block', '封禁此 IP', 'ban', d.ip, '所有共用此 IP 的设备都将退出登录。', 'risk')),
      ),
    ];
  }
  const lifetimes = {
    hours: {key: 'sessionHours', fallback: 12, title: '网页登录有效期',
      hint: '默认 12 小时，最多 87600 小时。填 0 表示网关不设到期时间，浏览器仍可能清理登录凭据。'},
    rememberHours: {key: 'rememberHours', fallback: 168, title: '记住登录有效期',
      hint: '按闲置时间计算，访问网页时自动续期。默认 168 小时（7 天），最多 87600 小时。填 0 表示不自动过期。'},
    mobileHours: {key: 'mobileHours', fallback: 0, title: '手机 App 登录有效期',
      hint: '从登录或扫码绑定时起算，使用中也会到期。到期后需重新登录或扫码。最多 87600 小时，默认 0 表示不自动过期。'},
  };
  function auth({login: {saved, funnel}}) {
    const {mode, username} = saved.auth;
    const duration = ({key, fallback}) => BridgeI18n.loginDuration(saved.auth[key] ?? fallback);
    const none = mode === 'none';
    return [
      group(
        '登录设置',
        row('mode', '登录方式', 'lock', t(none ? '免密访问' : '账号密码'), funnel ? funnelNote : '') +
          (none ? '' :
            row('username', '账号', 'user', username) +
            (saved.credentialsAvailable ? row('creds', '查看密码', 'key') : '') +
            row('password', '设置新密码', 'lock', '', saved.credentialsAvailable ? '' : '当前密码未保留，无法查看。可设置新密码。')),
        (none ? t('能访问网关的人无需密码即可登录。') + ' ' : '') +
          t('登录方式、账号和有效期保存后，在下次启动网关时生效。'),
      ),
      group(
        '登录有效期',
        row('hours', '普通网页登录', 'clock', duration(lifetimes.hours)) +
          row('rememberHours', '记住登录', 'pc', duration(lifetimes.rememberHours),
            saved.auth.rememberHours === 0 ? '' : '访问网页时自动续期') +
          row('mobileHours', '手机 App', 'phone', duration(lifetimes.mobileHours), '从登录或扫码绑定时起算'),
        t('新有效期适用于网关重启后的新登录和新绑定。'),
      ),
    ];
  }
  function ipPage({data, policy, dirty}) {
    const save = dirty
      ? `<div class="ui-field-row between save-row"><div><small>${t('IP 规则有未保存的修改。')}</small>${button('reset', '放弃修改', 'card-action-link')}</div>
      ${button('save', '保存 IP 规则', 'btn is-pill is-primary')}</div>`
      : '';
    const lists = {...policy, autoBlocks: data.autoBlocks || []};
    const key = current.screen;
    if (key === 'ip') {
      function rule(key) {
        const {name, icon, summary} = rules[key],
          n = lists[key].length;
        const hint = key === 'allowlist' && !policy.allowlistEnabled ? '未启用白名单限制' : summary;
        return row(key, name, icon, count('{n} 个', n), hint, key === 'autoBlocks' && n ? 'blocked' : '');
      }
      const note = t('黑名单优先。规则保存后立即生效，被排除的登录会被撤销。规则不影响电脑端管理，可在这里解除限制。');
      return [
        save,
        group('访问规则', rule('allowlist') + rule('blocklist') + rule('trustedProxies'), note),
        group('登录保护', rule('autoBlocks')),
      ];
    }
    const {tip} = rules[key],
      auto = key === 'autoBlocks';
    const items = lists[key]
      .map((entry, i) => {
        const address = auto ? esc(entry.ip) + '<small>' + date(entry.blockedAt) + '</small>' : esc(entry);
        const remove = button('remove' + i, auto ? '解除封禁' : '移除', 'btn is-pill is-secondary');
        return `<li class="ui-field-row between"><span>${address}</span>${remove}</li>`;
      })
      .join('');
    const add = auto
      ? ''
      : `<div class="ui-field-row between"><h3>${t('地址列表')}</h3>${button('add', '添加 IP')}</div>`;
    const only =
      key === 'allowlist'
        ? toggle('仅允许白名单中的 IP', 'id="device-only" ' + (policy.allowlistEnabled ? 'checked' : ''))
        : '';
    return [
      save,
      card(
        `${add}${only}${sub(tip)}<ul class="list">${items || '<li class="empty">' + t('暂无记录') + '</li>'}</ul>`,
        'box',
      ),
    ];
  }
  function restore(target) {
    pendingFocus = root.inert ? target : null;
    if (!target || root.inert) return;
    const node = typeof target === 'string' ? root.querySelector(`[data-act="${target}"]`) : target;
    (node?.isConnected ? node : root.querySelector('[data-act="refresh"]'))?.focus({preventScroll: true});
  }
  function renderSections(next) {
    if (root.firstChild?.dataset.screen !== current.screen) {
      rows.clear();
      const cls = join(root.firstChild && 'enter', ['device', 'login'].includes(current.screen) && 'ui-stack');
      root.innerHTML = `<div data-screen="${current.screen}" class="${cls}"></div>`;
    }
    const part = root.firstChild;
    next.forEach((html, i) => {
      const previous = part.childNodes[i];
      if (previous?.sourceHTML === html) return;
      template.innerHTML = html || '<!---->'; // Preserve the slot of an optional card.
      const node = template.content.firstChild;
      node.sourceHTML = html;
      if (previous) previous.replaceWith(node);
      else part.append(node);
    });
  }
  function draw() {
    if (!visible) return;
    const state = devices.state();
    if (pendingDevice && !state.busy) {
      const id = pendingDevice;
      pendingDevice = null;
      if (!state.error && state.data?.sessions.some((item) => item.id === id)) return go('device', id);
      if (!state.error) feedback('登录设备已失效', true);
    }
    const active = document.activeElement, d = session(state);
    if (current.screen === 'login' && !d && !state.error) {
      const remaining = state.data?.sessions.find((s) => current.parent.members.includes(s.id));
      if (remaining) {
        current.parent.id = remaining.id;
        return back();
      }
    }
    const released = active === document.body || (!modal.open && modal.contains(active));
    let focus = released ? pendingFocus : root.contains(active) ? active.dataset.act || active : null;
    if (
      (['device', 'login'].includes(current.screen) && !d) ||
      (!['home', 'auth'].includes(current.screen) && (!state.data || state.error))
    ) {
      if (released || active === up || root.contains(active) || modal.contains(active)) focus = 'refresh';
      clearNavigation();
    }
    const {parent, screen} = current;
    navigate(title(current), parent && title(parent), back);
    const draft = login.read();
    renderSections(pages[screen].render({...state, login: draft, device: d}));
    if (screen === 'home') updateRows(state.error ? [] : state.devices);
    lastSignature = signature(draft);
    setText($('device-progress'), state.writing ? t('正在保存…') : '');
    root.inert = state.busy;
    root.setAttribute('aria-busy', String(state.busy));
    restore(focus);
  }
  const signature = ({saved, saving, ...draft}) =>
    JSON.stringify([draft, saved?.auth, saved?.credentialsAvailable, saved?.passwordRevision, BridgeI18n.language()]);
  function go(screen, id, focus = screen) {
    current = {screen, id, parent: current, focus, y: window.scrollY};
    draw();
    window.scrollTo(0, 0);
    up.focus({preventScroll: true});
  }
  function back() {
    const {parent, focus, id, y} = current;
    if (!parent) return;
    current = parent;
    draw();
    window.scrollTo(0, y);
    if (parent.screen === 'device' && id) restore(root.querySelector(`[data-act="${focus}"]`) || 'rename');
    else restore(id ? (rows.get(id) ?? 'refresh') : focus);
  }
  function clearNavigation() {
    modal.close();
    clearDialog();
    rows.clear();
    pendingDevice = pendingFocus = usage = null;
    current = {screen: 'home'};
    root.replaceChildren();
  }
  function clearDialog() {
    devices.cancelUsage();
    clearRevealedPassword();
    modal.replaceChildren();
    modal.onclose = null;
  }
  modal.oncancel = (event) => {
    if (modal.firstChild?.inert) event.preventDefault();
  };
  function ask(heading, body, ok = '完成', submit, danger = false) {
    const focus = document.activeElement?.dataset.act;
    const {node} = DesktopUI;
    const form = node('form', 'ui-stack'),
      headingNode = node('h2', 'ui-form-title', heading);
    headingNode.id = 'device-question';
    form.append(headingNode);
    for (const part of [body].flat()) {
      if (typeof part === 'string') form.insertAdjacentHTML('beforeend', part);
      else form.append(part);
    }
    const {error, cancel, save} = DesktopUI.formActions(form, ok, submit && '取消', danger);
    if (cancel) cancel.onclick = () => modal.close();
    modal.replaceChildren(form);
    modal.onclose = () => {
      if (modal.open) return;
      clearDialog();
      if (visible && focus) restore(focus);
    };
    form.onsubmit = async (event) => {
      event.preventDefault();
      if (form.inert) return;
      let result = submit?.(form);
      if (result?.then) {
        error.textContent = '';
        form.inert = true;
        save.textContent = t('正在保存…');
        try {
          result = await result;
        } finally {
          form.inert = false;
          save.textContent = t(ok);
        }
        if (!form.isConnected || !modal.open) return;
        if (result === false) return save.focus();
      }
      if (!result) return modal.close();
      error.textContent = result;
      form.querySelector('input')?.focus();
    };
    modal.showModal();
    return form;
  }
  function field(name, label, attrs, input) {
    return DesktopUI.field('device-' + name, label, {name, ...attrs}, input).block;
  }
  function editLogin(name, saved) {
    const isName = name === 'username';
    const duration = lifetimes[name];
    const current = isName ? saved.auth.username : saved.auth[duration.key] ?? duration.fallback;
    const attrs = isName
      ? {required: true, maxlength: 200, autocomplete: 'off', value: current || ''}
      : {type: 'number', min: 0, max: 87600, step: 1, required: true, value: String(current)};
    const hint = isName
      ? '修改账号会使现有登录失效，包括已绑定的手机。'
      : duration.hint;
    const block = field(name, isName ? '账号' : '登录有效期（小时）', attrs);
    const input = block.querySelector('input');
    ask(isName ? '修改账号' : duration.title, [block, sub(hint)], '保存', (form) => {
      const raw = form.elements[name].value.trim();
      if (isName) {
        if (!raw) return t('请填写账号');
        if (raw === saved.auth.username) return;
        return login.saveAuth(saved, {username: raw});
      }
      const hours = Number(raw);
      if (!raw || !Number.isInteger(hours) || hours < 0 || hours > 87600) return t('请输入 0～87600 之间的整数');
      if (hours === current) return;
      return login.saveAuth(saved, {[duration.key]: hours});
    });
    input.focus();
    input.select();
  }
  let reveal;
  function clearRevealedPassword() {
    if (!reveal) return;
    reveal.input.value = '';
    reveal = null;
  }
  function hidePassword() {
    if (!reveal) return;
    clearRevealedPassword();
    modal.close();
  }
  window.addEventListener('blur', hidePassword);
  function stillCurrent(saved) {
    const current = login.read().saved;
    return current?.dataDir === saved.dataDir && current.passwordRevision === saved.passwordRevision &&
      current.credentialsAvailable && current.auth.mode === 'password';
  }
  async function viewPassword(saved) {
    const form = ask('查看密码', field('initial', '密码', {
      readOnly: true, autocomplete: 'off', spellcheck: false, placeholder: t('正在读取…'),
    }));
    const input = form.elements.initial;
    reveal = {saved, input};
    try {
      const {password} = await login.credentials(saved);
      if (!password) throw Error();
      if (reveal?.input !== input || !modal.open) return;
      if (!stillCurrent(saved)) return hidePassword();
      input.value = password;
      input.select();
    } catch {
      if (reveal?.input !== input || !modal.open) return;
      hidePassword();
      feedback('无法读取当前密码，请刷新登录设置后重试。', true);
    }
  }
  function authAction(action) {
    const {saving, saved, funnel} = login.read();
    if (saving || !saved) return;
    if (action === 'creds' && saved.credentialsAvailable && saved.auth.mode === 'password') return viewPassword(saved);
    if (action === 'username' || Object.hasOwn(lifetimes, action)) return editLogin(action, saved);
    if (action === 'mode') {
      const mode = saved.auth.mode;
      const hint = funnel ? funnelNote : '切换登录方式会使现有登录失效。免密访问时，能访问网关的人无需密码即可登录。';
      const options = ['password', 'none'].map((value) => {
        const label = value === 'none' ? '免密访问' : '账号密码';
        return `<label class="ui-field-row between">${t(label)}<input type="radio" name="method" value="${value}"
          ${mode === value ? 'checked' : ''} ${value === 'none' && funnel ? 'disabled' : ''}></label>`;
      });
      return ask('登录方式', options.join('') + sub(hint), '保存', (form) => {
        const value = form.elements.method.value;
        if (value === 'none' && login.read().funnel) return t(funnelNote);
        if (value === mode) return;
        return login.saveAuth(saved, {mode: value});
      });
    }
    if (action !== 'password') return;
    const {auth, running} = saved;
    const preserve = auth.mode === 'password';
    const hint = preserve
      ? '网页登录会失效。关闭此选项后，手机也需要重新登录或扫码绑定。'
      : '当前仍为免密访问。请另行保存登录方式以启用密码。';
    const body = [
      `<p class="ui-field-help">${esc(t('当前账号：{name}').replace('{name}', () => auth.username))}</p>`,
      field('password', '新密码', {type: 'password', autocomplete: 'new-password', placeholder: t('12～1000 个字符')}),
      preserve ? toggle('保留已绑定手机', 'name="preserve"') : '',
      sub(hint),
      running ? sub('保存时会自动重启网关，连接将短暂中断。') : '',
    ];
    const form = ask('设置新密码', body, running ? '保存并重启' : '保存密码', (form) => {
      const password = form.elements.password.value,
        length = Array.from(password).length;
      if (length < 12 || length > 1000) return t('密码长度应为 12～1000 个字符');
      return login.changePassword(saved, password, !form.elements.preserve?.checked);
    });
    secretControl(form.elements.password);
  }
  function showUsage({id}) {
    const box = ask('传输用量', '<div class="usage tabular ui-stack" role="status"></div>').querySelector('.usage');
    const valid = () => box.isConnected && modal.open && session()?.id === id;
    const methods = {app: 'APP', cli: 'CLI', ide: 'IDE', code: 'Code', cowork: 'Cowork'};
    const providers = {
      codex: 'Codex',
      claude: 'Claude',
      deepseek: 'DeepSeek',
      zcode: 'ZCode',
      antigravity: 'Antigravity',
    };
    async function read() {
      box.textContent = t('正在读取…');
      try {
        const data = await devices.usage(id);
        if (!data || !valid()) return;
        const {totalBytes: total, totalReusedBytes: reused, sessions} = data;
        usage = {id, total};
        let offset = 0,
          segments = '';
        const items = sessions.map(({bytes, method, provider, hostLabel, host, title, sessionId}, i) => {
          const tone = 'usage-tone-' + Math.min(i, 3),
            width = total > 0 ? (100 * bytes) / total : 0;
          if (width > 0) segments += `<rect class="${tone}" x="${offset}" width="${width}" height="8"/>`;
          offset += width;
          const family = provider.split(':')[0],
            machine = hostLabel || host;
          const source = [
            providers[family] || family,
            methods[method] || method,
            ['local', '此电脑'].includes(machine) ? t('此电脑') : machine,
          ]
            .filter(Boolean)
            .join(' · ');
          return `<div class="ui-field-row"><span class="usage-dot ${tone}" aria-hidden="true"></span>
            <div class="grow">${esc(title || sessionId)}<small>${esc(source)}</small></div>
            <span title="${Number(bytes).toLocaleString(BridgeI18n.locale())} B">${formatSize(bytes)}</span></div>`;
        });
        const meter =
          segments &&
          `<svg class="usage-meter" aria-hidden="true" viewBox="0 0 100 8" preserveAspectRatio="none">${segments}</svg>`;
        const cache = Number.isFinite(reused) ? `<small>${t('缓存复用')} ${formatSize(reused)}</small>` : '';
        box.innerHTML = items.length
          ? `<div class="ui-field-row between"><b>${t('累计传输')} ${formatSize(total)}</b>${cache}</div>${meter}
              <small class="transfer-total">${t('统计网关发送的会话数据，重复传输会累加。实际占用请查看设备的存储空间。')}</small>${items.join('')}`
          : t('暂无会话传输记录。');
        draw();
      } catch (error) {
        if (!valid()) return;
        box.innerHTML = esc(t(error.message)) + button('retry', '重试');
        box.querySelector('button').onclick = read;
      }
    }
    void read();
  }
  function canonical(ip) {
    if (ip.split('.').length === 4 && ip.split('.').every((n) => /^(0|[1-9]\d{0,2})$/.test(n) && +n < 256)) return ip;
    if (!ip.includes(':') || !/^[\da-f:.]+$/i.test(ip)) return '';
    try {
      const addr = new URL('http://[' + ip + ']/').hostname.slice(1, -1);
      const mapped = addr.match(/^::ffff:([0-9a-f]+):([0-9a-f]+)$/);
      return mapped
        ? mapped
            .slice(1)
            .flatMap((n) => [parseInt(n, 16) >> 8, parseInt(n, 16) & 255])
            .join('.')
        : addr;
    } catch {
      return '';
    }
  }
  function write(payload, message, confirmed) {
    void change(payload, confirmed).then((saved) => {
      if (saved) feedback(message);
    });
  }
  function append(policy, key, ips) {
    const list = [...new Set([...policy[key], ...ips])];
    if (list.length > 256) return t('IP 列表最多允许 256 个地址');
    if (list.length !== policy[key].length) editPolicy({...policy, [key]: list});
  }
  function ipAction(action, {policy, data, dirty}) {
    if (action === 'reset') return editPolicy(null);
    if (action === 'save') {
      if (policy.allowlistEnabled && !policy.allowlist.length) return feedback(emptyAllowlist, true);
      const body = sub('规则立即生效。被排除的登录将被撤销，电脑端仍可管理网关。');
      return ask('保存 IP 规则？', body, '保存 IP 规则', () => write({action}, 'IP 规则已保存并生效。'));
    }
    const key = current.screen;
    if (action === 'add') {
      const body = field(
        'ips',
        '每行一个 IP',
        {rows: 4, placeholder: '192.168.1.20\n2001:db8::1'},
        document.createElement('textarea'),
      );
      return ask(t('添加 IP') + ' · ' + title(current), body, '添加', (form) => {
        const lines = form.elements.ips.value
          .split(/\r?\n/)
          .map((s) => s.trim())
          .filter(Boolean);
        const ips = lines.map(canonical);
        return ips.length && !ips.includes('')
          ? append(policy, key, ips)
          : t('请填写有效的 IPv4 或 IPv6 地址，每行一个');
      });
    }
    if (!action.startsWith('remove')) return;
    const index = Number(action.slice(6));
    if (key !== 'autoBlocks') return editPolicy({...policy, [key]: policy[key].filter((_, i) => i !== index)});
    if (dirty) return feedback('请先保存 IP 规则。', true);
    const {ip} = data.autoBlocks[index],
      payload = {action: 'unblock', ip};
    const impact = devices.impact(payload);
    const warning = impact.manual ? notice('这个地址也在手动黑名单中。解封会同时移除黑名单记录。') : '';
    ask(
      '解除自动封禁？',
      `<p>${esc(ip)} · ${t('解除封禁并重置次数')}</p>${warning}${impact.restricted ? '<small>' + t('该地址仍受白名单限制。') + '</small>' : ''}`,
      '解除封禁',
      () => write(payload, 'IP 已解封，剩余尝试次数已重置。', impact),
      impact.manual,
    );
  }
  function revokeLabel(d) {
    if (current.screen === 'login') return '撤销这次登录';
    return d.trustedDevice ? '解除绑定' : '撤销登录';
  }
  function revokeHint(d) {
    if (current.screen === 'login') return '这台设备的其他登录不受影响。';
    if (d.logins?.length > 1) return count('这台设备的 {n} 条直连登录都会失效，云服务绑定不受影响。', d.logins.length);
    return d.trustedDevice
      ? '这台设备下次访问时需要重新登录或扫码绑定。'
      : '仅撤销这次网页登录，其他登录不受影响。';
  }
  function deviceAction(action, state) {
    const {policy, dirty} = state, d = session(state);
    if (!d) return;
    if (action.startsWith('login-') && d.logins) {
      const member = d.logins.find((s) => 'login-' + s.id === action);
      if (!member) return;
      current.members = d.logins.map((s) => s.id);
      return go('login', member.id, action);
    }
    if (action === 'usage') return showUsage(d);
    if (action === 'allow') {
      const error = append(policy, 'allowlist', [d.ip]);
      return error ? feedback(error, true) : go('allowlist', null, 'allow');
    }
    if (dirty) return feedback('请先保存 IP 规则。', true);
    const {id, ip, trustedDevice} = d;
    if (action === 'approve-device' && d.confirmationPending) {
      const body = [
        field('entry', '手机确认码', {maxLength: 6, inputMode: 'numeric', autocomplete: 'off', placeholder: t('六位数字')}),
        sub('仅输入你正在使用的手机上显示的确认码。确认后，这台手机将继续使用原来的登录。'),
      ];
      return ask('确认原手机', body, '确认', async (form) => {
        const code = form.elements.entry.value.trim();
        if (!/^[0-9]{6}$/.test(code)) return t('请输入手机上显示的六位确认码');
        let error;
        if (!await change({action, id, code}, undefined, (message) => { error = message; })) {
          form.elements.entry.select();
          return error ? t(error) : false;
        }
        feedback('已确认原手机。');
      }).elements.entry.focus();
    }
    if (action === 'rename') {
      const body = field('entry', '设备名称', {maxLength: 80, placeholder: t('留空恢复默认名称'), value: d.name || ''});
      const rename = (form) => write({action, id, name: form.elements.entry.value.trim()}, '设备名称已保存。');
      return ask('重命名设备', body, '保存名称', rename).elements.entry.select();
    }
    const target = (name, summary, note) =>
      `<div class="target"><b>${esc(name)}</b><small>${esc(summary)}</small></div>${sub(note)}`;
    if (action === 'revoke') {
      const label = revokeLabel(d), info = describe(d);
      const unlink = trustedDevice && current.screen === 'device';
      const payload = unlink && d.deviceId
        ? {action: 'revoke-device', id, ids: d.logins.map((s) => s.id)}
        : {action, id};
      const summary = d.logins?.length > 1 ? info.platform : [info.client, ip, date(d.created)].join(' · ');
      const body = target(info.title, summary, revokeHint(d));
      return ask(label, body, label, () => write(payload, unlink ? '已解除绑定。' : '登录已撤销。'), true);
    }
    if (action !== 'block') return;
    const payload = {action, id},
      impact = devices.impact(payload);
    const names = impact.sessions.map((s) => describe(s).title).join('、');
    const hint =
      d.source === 'proxy' ? proxyNote : '使用此 IP 的所有设备都会退出登录。移出黑名单前，无法通过这个地址重新登录。';
    const body = target(ip, count('当前关联 {n} 条登录记录', impact.sessions.length) + ' · ' + names, hint);
    ask('封禁此 IP', body, '封禁此 IP', () => write(payload, 'IP 已封禁，关联登录已撤销。', impact), true);
  }
  root.onclick = (event) => {
    const action = event.target.closest('[data-act]')?.dataset.act,
      state = devices.state();
    if (!availableOnHost || !action || state.busy) return;
    if (action === 'refresh') return load();
    if (Object.hasOwn(pages, action)) return go(action);
    pages[current.screen].act?.(action, state);
  };
  root.onchange = ({target}) => {
    if (target.id !== 'device-only') return;
    const {policy} = devices.state();
    if (target.checked && !policy.allowlist.length) {
      target.checked = false;
      return feedback(emptyAllowlist, true);
    }
    editPolicy({...policy, allowlistEnabled: target.checked});
    $('device-only').focus();
  };
  return {
    refresh: () => availableOnHost && load(),
    hasDraft: () => devices.state().dirty,
    home: clearNavigation,
    sync() {
      if (reveal && !stillCurrent(reveal.saved)) hidePassword();
      if (visible && signature(login.read()) !== lastSignature) draw();
    },
    enter(deviceId) {
      visible = true;
      pendingDevice = deviceId;
      if (!availableOnHost || devices.state().busy) draw();
      else void load();
    },
    leave() {
      visible = false;
      clearNavigation();
    },
    reset() {
      devices.reset();
      clearNavigation();
    },
  };
}
