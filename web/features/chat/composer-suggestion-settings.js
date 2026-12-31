'use strict';

// Loaded with the toolbar editor. Neither opening settings nor loading the catalog requests a sample.
class ComposerSuggestionSettings {
  constructor({scope, current, saved, autoDisplay, catalog, effortName, close}) {
    Object.assign(this, {scope, current, saved, catalog, effortName});
    const {node, t} = ComposerUI;
    const dialog = this.dialog = node('dialog', 'picker suggestion-settings');
    dialog.setAttribute('aria-label', t('输入建议设置'));
    dialog.addEventListener('close', () => {
      this.pause();
      this.events?.abort();
      dialog.remove();
      close();
    }, {once: true});
    const head = node('div', 'picker-head');
    const cancel = ComposerUI.textButton('取消', () => this.close());
    const save = this.save = ComposerUI.textButton('保存', () => this.commit());
    save.className = 'primary';
    head.append(cancel, node('h2', '', t('输入建议设置')), save);
    const note = node('p', 'muted', t('优先显示已有建议。只有手动生成才使用下列设置，可能消耗模型额度。'));
    const context = node('p', 'suggestion-source', [scope.name,
      t(scope.account ? '当前账号' : '此应用的默认设置')].filter(Boolean).join(' · '));
    if (scope.nativeOnly) {
      cancel.remove();
      save.textContent = t('完成');
      dialog.append(head, context, node('p', 'muted',
        t('使用 ZCode 原生输入建议。模型、思考强度和提示词由 ZCode 决定，自定义设置仍会保留。')));
      return;
    }
    const source = {
      'claude-code': '手动生成使用本机 Claude Code。',
      'claude-code-confirm': '手动生成可使用本机 Claude Code，每次都会先征求你的同意。',
      agy: '手动生成使用同一 Google 账号的 Antigravity CLI。',
    }[scope.source];
    const status = node('p', 'muted', t(scope.reason || source || ''));
    status.hidden = !scope.reason && !source;
    const automatic = node('label', 'display-option');
    this.automatic = node('input');
    this.automatic.type = 'checkbox';
    this.automatic.checked = autoDisplay !== false;
    automatic.append(node('span', '', t('自动显示已有建议')), this.automatic);
    automatic.hidden = !scope.reuseNative;
    const group = node('div', 'suggestion-modes');
    group.setAttribute('role', 'group');
    group.setAttribute('aria-label', t('手动生成'));
    this.native = ComposerUI.textButton(scope.independent ? '跟随会话' : '跟随原生配置', () => this.selectMode(false));
    this.custom = ComposerUI.textButton('自定义', () => this.selectMode(true));
    group.append(this.native, this.custom);
    this.summary = node('p', 'muted', t(scope.independent ?
      '使用会话模型和最近对话生成建议，不向原会话发送消息。' : '使用当前账号的原生提示词、模型和思考强度。'));
    const fields = this.fields = node('div', 'suggestion-fields');
    const field = (label, kind) => {
      const wrapper = node('label'), input = node(kind);
      input.setAttribute('aria-label', t(label));
      wrapper.append(node('span', '', t(label)), input);
      fields.append(wrapper);
      return input;
    };
    const model = this.model = field('建议模型', 'select');
    model.onchange = () => this.changeModel('');
    const effort = this.effort = field('思考强度', 'select');
    effort.onchange = () => this.validate();
    effort.parentElement.hidden = !scope.supportsEffort;
    const prompt = this.prompt = field('提示词', 'textarea');
    prompt.maxLength = 4000;
    prompt.rows = 4;
    prompt.spellcheck = false;
    prompt.value = saved?.prompt || '';
    this.mode = prompt.value ? 'custom' : saved?.followPrompt ? 'codex' : saved ? 'gateway' : 'auto';
    this.seen = saved?.promptRevision;
    const bar = node('div', 'suggestion-prompt-bar');
    this.source = node('span', 'muted');
    this.restore = ComposerUI.textButton('恢复默认提示词', async () => {
      const before = prompt.value;
      if (!this.latest) await this.readDefault(true);
      if (this.latest && this.dialog.open && this.current() && before === prompt.value) this.adopt();
    });
    this.check = ComposerUI.textButton('检查更新', () => this.readDefault(true));
    this.notice = node('div', 'suggestion-prompt-bar');
    this.notice.setAttribute('role', 'status');
    this.comparison = node('section', 'suggestion-comparison');
    this.comparison.hidden = true;
    this.newText = node('p');
    const actions = node('div', 'suggestion-prompt-bar');
    actions.append(ComposerUI.textButton('保留我的', () => {
      this.seen = this.latest.revision;
      this.showDefault();
    }), ComposerUI.textButton('采用并跟随更新', () => this.adopt()));
    this.comparison.append(node('strong', '', t('最新默认')), this.newText, actions);
    bar.append(this.source, this.restore, this.check);
    fields.append(bar, this.notice, this.comparison);
    prompt.oninput = () => {
      this.mode = 'custom';
      clearTimeout(this.timer);
      this.showDefault();
    };
    this.events = new AbortController();
    const resume = () => this.readDefault();
    for (const event of ['visibilitychange', 'bridge-chat-foreground', 'bridge-page-read-state', 'online', 'offline']) {
      (event === 'visibilitychange' ? document : window).addEventListener(event, resume, {signal: this.events.signal});
    }
    fields.append(node('small', 'muted', t('仅保存在本机，生成时发送给当前接入。请勿填写密钥或密码。')));
    this.feedback = node('p', 'error');
    this.feedback.setAttribute('role', 'status');
    dialog.append(head, context, status, automatic, note, group, this.summary, fields, this.feedback);
  }
  open() {
    document.body.append(this.dialog);
    this.dialog.showModal();
    if (!this.scope.nativeOnly) this.selectMode(!!this.saved);
  }
  close() {
    this.dialog.close();
  }
  selectMode(custom) {
    this.native.setAttribute('aria-pressed', String(!custom));
    this.custom.setAttribute('aria-pressed', String(custom));
    this.summary.hidden = custom;
    this.fields.hidden = !custom;
    if (custom && !this.rows && !this.loading) void this.load();
    if (custom) void this.readDefault();
    else this.pause();
    this.validate();
  }
  pause() {
    clearTimeout(this.timer);
    this.reading?.abort();
    this.reading = null;
  }
  async readDefault(refresh = false) {
    const {promptSession, account, readPrompt} = this.scope;
    if (this.fields.hidden || !this.dialog.open || !this.current() || !chatSyncForeground()) {
      this.pause();
      return;
    }
    if (this.reading || !refresh && this.latest && !this.failed && (this.mode === 'custom' || !this.latest.checkAfter)) return;
    clearTimeout(this.timer);
    const controller = this.reading = new AbortController();
    this.check.disabled = true;
    this.showDefault();
    try {
      const value = await readPrompt(promptSession ? {sessionId: promptSession, account, refresh,
        ...(this.mode === 'custom' && !refresh ? {cached: true} : {})} : {},
        controller.signal, this.current);
      if (controller.signal.aborted || !this.current()) return;
      if (value?.cached === false) return;
      if (!value?.prompt || !value.revision || !['codex', 'gateway'].includes(value.source)) throw Error();
      this.failed = false;
      this.latest = value;
      if (this.mode === 'auto' || this.mode === value.source) this.adopt();
      else if (this.mode === 'gateway') this.prompt.value = value.gateway.prompt;
      else if (this.mode === 'codex') this.failed = true;
    } catch {
      if (!controller.signal.aborted) this.failed = true;
    } finally {
      if (this.reading === controller) {
        this.reading = null;
        this.check.disabled = false;
        this.showDefault(refresh);
        this.scheduleCheck();
      }
    }
  }
  scheduleCheck() {
    clearTimeout(this.timer);
    if (this.latest?.checkAfter > 0 && this.mode !== 'custom' && !this.reading)
      this.timer = setTimeout(() => this.readDefault(), this.latest.checkAfter * 1000);
  }
  adopt() {
    if (!this.latest) return;
    this.prompt.value = this.latest.prompt;
    this.mode = this.latest.source;
    this.seen = this.latest.revision;
    this.showDefault();
    this.scheduleCheck();
  }
  showDefault(checked = false) {
    const {t} = ComposerUI;
    const changed = this.latest && this.seen !== this.latest.revision && this.mode !== this.latest.source;
    this.source.textContent = t({gateway:'跟随网关默认', codex:'跟随 Codex 默认',
      custom:'已自定义', auto:this.failed ? '默认提示词' : '读取默认提示词…'}[this.mode]);
    this.restore.hidden = this.mode === 'auto' || this.mode === this.latest?.source;
    this.restore.disabled = !!this.reading;
    this.check.hidden = !this.scope.promptSession && !this.failed;
    this.comparison.hidden = true;
    const message = this.failed ? '暂时无法核对默认提示词' : changed ? '默认提示词有更新' :
      this.scope.promptSession && this.latest?.source === 'gateway' ? '当前接入未提供独立提示词' :
      checked ? '已是最新默认提示词' : '';
    this.notice.hidden = !message;
    this.notice.replaceChildren(t(message));
    this.validate();
    if (changed && !this.failed) this.notice.append(ComposerUI.textButton('对比', () => {
      this.newText.textContent = this.latest.prompt;
      this.comparison.hidden = false;
      this.comparison.scrollIntoView({block:'nearest'});
    }));
  }
  async load() {
    const {t} = ComposerUI;
    this.loading = true;
    this.model.disabled = this.effort.disabled = true;
    this.model.replaceChildren(new Option(t('读取模型列表…'), ''));
    try {
      const catalog = await this.catalog();
      if (!this.dialog.open || !this.current()) return;
      this.rows = catalog?.models?.filter(row => row.id) || [];
      if (this.scope.modelRoute && this.scope.model?.includes('/')) {
        const prefix = this.scope.model.split('/')[0] + '/';
        this.rows = this.rows.filter(row => row.id.startsWith(prefix));
      }
      this.currentModel = this.scope.model || catalog?.currentModel;
    } catch {
      this.rows = [];
    } finally {
      this.loading = false;
    }
    if (!this.dialog.open || !this.current()) return;
    this.model.disabled = false;
    this.choices(this.model, '跟随会话模型', this.rows.map(row => [row.id, row.name || row.id]), this.saved?.model);
    this.changeModel(this.saved?.effort);
  }
  choices(select, label, choices, value) {
    select.replaceChildren(new Option(ComposerUI.t(label), ''), ...choices.map(([id, name]) => new Option(name, id)));
    if (value && !choices.some(([id]) => id === value)) {
      const missing = new Option(value + ' · ' + ComposerUI.t('已不可用'), value);
      missing.disabled = true;
      select.append(missing);
    }
    select.value = value || '';
  }
  changeModel(selected) {
    const model = this.rows.find(row => row.id === (this.model.value || this.currentModel));
    const levels = this.scope.supportsEffort && model?.supportsEffort !== false && Array.isArray(model?.efforts)
      ? model.efforts : [];
    this.choices(this.effort, '自动', levels.map(id => [id, this.effortName?.(id) || id]), selected);
    this.effort.disabled = !levels.length && !selected;
    this.validate();
  }
  validate() {
    const missing = this.model.selectedOptions[0]?.disabled || this.effort.selectedOptions[0]?.disabled;
    this.save.disabled = !this.fields.hidden && !!(this.loading || missing || this.mode === 'auto' && this.reading);
    this.feedback.textContent = this.fields.hidden || this.loading ? '' :
      missing ? ComposerUI.t('原选项已不可用，请重新选择') :
      !this.scope.session ? ComposerUI.t('进入会话后可选择该账号的模型和思考强度。') :
      !this.rows?.length ? ComposerUI.t('未读到模型目录，可跟随会话模型或稍后重试') : '';
  }
  commit() {
    if (this.scope.nativeOnly) return this.close();
    if (!this.current() || this.save.disabled) return;
    try {
      const {settingsKey, defaultsKey} = this.scope;
      if (this.scope.reuseNative && defaultsKey) {
        if (this.automatic.checked) localStorage.removeItem(defaultsKey + ':display');
        else localStorage.setItem(defaultsKey + ':display', 'off');
      }
      if (this.fields.hidden && defaultsKey !== settingsKey && localStorage.getItem(defaultsKey))
        localStorage.setItem(settingsKey, JSON.stringify({mode: 'native'}));
      else if (this.fields.hidden) localStorage.removeItem(settingsKey);
      else localStorage.setItem(this.scope.settingsKey, JSON.stringify({
        mode: 'custom', model: this.model.value, effort: this.effort.value,
        prompt: this.mode === 'custom' ? this.prompt.value.trim() : '',
        ...(this.mode === 'codex' ? {followPrompt: true} : {}),
        ...(this.seen ? {promptRevision: this.seen} : {}),
      }));
      window.BridgeLocalChatSettings?.save(settingsKey,
        this.scope.reuseNative && defaultsKey ? defaultsKey + ':display' : null);
      this.close();
    } catch {
      this.feedback.textContent = ComposerUI.t('无法在本机保存建议设置');
    }
  }
}
