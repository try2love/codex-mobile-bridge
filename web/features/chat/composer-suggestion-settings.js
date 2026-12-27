'use strict';

// Loaded with the toolbar editor. Neither opening settings nor loading the catalog requests a sample.
class ComposerSuggestionSettings {
  constructor({scope, current, saved, catalog, effortName, close}) {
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
    const group = node('div', 'suggestion-modes');
    group.setAttribute('role', 'group');
    group.setAttribute('aria-label', t('手动生成'));
    this.native = ComposerUI.textButton('跟随原生配置', () => this.selectMode(false));
    this.custom = ComposerUI.textButton('自定义', () => this.selectMode(true));
    group.append(this.native, this.custom);
    this.summary = node('p', 'muted', t('使用当前账号的原生提示词、模型和思考强度。'));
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
    fields.append(node('small', 'muted', t('仅保存在本机，生成时发送给当前接入。请勿填写密钥或密码。')));
    this.feedback = node('p', 'error');
    this.feedback.setAttribute('role', 'status');
    dialog.append(head, note, group, this.summary, fields, this.feedback);
  }
  open() {
    document.body.append(this.dialog);
    this.dialog.showModal();
    this.selectMode(!!this.saved);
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
      !this.rows?.length ? ComposerUI.t('未读到模型目录，可跟随会话模型或稍后重试') : '';
  }
  commit() {
    if (!this.current() || this.save.disabled) return;
    try {
      if (this.fields.hidden) localStorage.removeItem(this.scope.settingsKey);
      else localStorage.setItem(this.scope.settingsKey, JSON.stringify({
        mode: 'custom', model: this.model.value, effort: this.effort.value, prompt: this.prompt.value.trim(),
      }));
      this.close();
    } catch {
      this.feedback.textContent = ComposerUI.t('无法在本机保存建议设置');
    }
  }
}
