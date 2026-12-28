'use strict';

// Loaded with the toolbar editor. Neither opening settings nor loading the catalog requests a sample.
class ComposerSuggestionSettings {
  constructor({scope, current, saved, autoDisplay, catalog, effortName, close}) {
    Object.assign(this, {scope, current, saved, catalog, effortName});
    const {node, t} = ComposerUI;
    const dialog = this.dialog = node('dialog', 'picker suggestion-settings');
    dialog.setAttribute('aria-label', t('输入建议设置'));
    dialog.addEventListener('close', () => { dialog.remove(); close(); }, {once: true});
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
    prompt.placeholder = t('留空使用默认提示词。例如，可要求用简短中文提出下一步。');
    prompt.value = saved?.prompt || '';
    const restore = ComposerUI.textButton('恢复默认提示词', () => {
      prompt.value = '';
      prompt.focus();
    });
    fields.append(restore);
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
    this.validate();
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
    this.save.disabled = !this.fields.hidden && !!(this.loading || missing);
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
        mode: 'custom', model: this.model.value, effort: this.effort.value, prompt: this.prompt.value.trim(),
      }));
      window.BridgeLocalChatSettings?.save(settingsKey,
        this.scope.reuseNative && defaultsKey ? defaultsKey + ':display' : null);
      this.close();
    } catch {
      this.feedback.textContent = ComposerUI.t('无法在本机保存建议设置');
    }
  }
}
