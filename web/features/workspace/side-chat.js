'use strict';

// Only navigate children here. Their composer, requests, attachments and
// lifecycle all use the normal session controller, never a second chat stack.
class SideChatPanel {
  constructor(workbench, session, tab) {
    Object.assign(this, {workbench, session, tab});
    this.creationId = uuid();
    this.temporaryCreationId = uuid();
    const n = (...args) => workbench.node(...args);
    this.toolbar = n('div', 'wb-side-actions');
    this.createButton = workbench.button('新建侧边聊天', () => this.create());
    this.temporaryButton = workbench.button('临时侧聊', () => this.create(true), '新建临时侧聊');
    this.refreshButton = workbench.button('↻', () => this.load(), '刷新');
    const head = n('div', 'wb-tool-head');
    head.append(n('strong', '', '侧边聊天'), this.refreshButton);
    this.toolbar.append(this.createButton, this.temporaryButton);
    this.help = n('p', 'wb-status', '临时侧聊会在结束或网关重启后清除。');
    if (session.provider && workbench.createSideQuestion) {
      this.temporaryButton.remove();
      this.help = n('div', 'wb-question');
      this.question = n('textarea');
      this.question.rows = 3;
      this.question.placeholder = BridgeI18n.t('输入侧边问题，保留主聊天的上下文');
      this.question.setAttribute('aria-label', BridgeI18n.t('侧边问题'));
      const send = workbench.button('发送', () => this.ask());
      this.help.append(this.question, send);
      this.help.hidden = true;
    }
    this.status = n('p', 'wb-status'); this.status.setAttribute('role', 'status');
    this.list = n('div', 'wb-agents-list');
    tab.body.append(this.toolbar, this.help, head, this.status, this.list);
    this.load();
  }
  url() { return this.workbench.endpoint(this.session, 'side-chat') + (this.question ? '' : '&view=native'); }
  relabel() { this.paint(); }
  async load() {
    if (this.disposed || this.loading) return;
    const controller = this.controller = new AbortController(); this.loading = true;
    this.refreshButton.disabled = true; this.status.textContent = BridgeI18n.t('正在读取聊天…');
    try {
      const result = await this.workbench.request(this.url(), undefined, controller.signal);
      if (this.disposed) return;
      this.chats = result.chats || []; this.paint();
    } catch (error) {
      if (!this.disposed && !controller.signal.aborted) this.status.textContent = BridgeI18n.t(error.message);
    } finally {
      this.loading = false; this.refreshButton.disabled = false;
    }
  }
  paint() {
    if (this.disposed || !this.chats) return;
    const n = (...args) => this.workbench.node(...args), scroll = this.list.scrollTop;
    this.list.replaceChildren(); this.status.textContent = '';
    for (const chat of this.chats) {
      const row = n('div', 'wb-agent-card wb-side-chat-row'), title = chat.title || '未命名聊天';
      const open = this.workbench.raw(this.workbench.button('', () => this.open(chat), title));
      row.classList.toggle('temporary', !!chat.temporary);
      open.append(this.workbench.raw(n('strong', '', title)));
      const meta = [chatListTime(chat.lastUserInputAt), chat.temporary ? BridgeI18n.t('临时侧聊') : '', chat.archived ? BridgeI18n.t('已归档') : ''].filter(Boolean);
      if (meta.length) open.append(n('small', '', meta.join(' · ')));
      const more = chat.temporary ? this.workbench.button('结束', () => this.end(chat), '结束临时侧聊') :
        this.workbench.button('⋯', () => this.workbench.openSessionMenu?.(chat, more), '聊天菜单');
      row.append(open);
      if (!this.question) row.append(more);
      this.list.append(row);
    }
    if (!this.chats.length) this.list.append(n('p', 'wb-empty', '此聊天还没有侧边聊天。'));
    this.list.scrollTop = scroll;
  }
  open(chat) {
    if (!this.disposed && this.session === this.workbench.current) return this.workbench.openChat(chat.id, chat.host || this.session.host, chat.title);
  }
  async ask() {
    if (this.disposed || this.creating || this.session !== this.workbench.current) return;
    const text = this.question.value;
    if (!text.trim()) return this.question.focus();
    this.creating = true;
    this.question.disabled = this.help.lastElementChild.disabled = true;
    try {
      if (await this.workbench.createSideQuestion(this.session, text)) {
        this.question.value = '';
        this.help.hidden = true;
        await this.load();
      }
    } finally {
      this.creating = false;
      this.question.disabled = this.help.lastElementChild.disabled = false;
    }
  }
  async create(temporary = false) {
    if (this.disposed || this.creating) return;
    if (this.question) {
      this.help.hidden = false;
      return this.question.focus();
    }
    this.creating = true; this.createButton.disabled = this.temporaryButton.disabled = true;
    this.status.textContent = BridgeI18n.t('正在创建侧边聊天…');
    try {
      const key = temporary ? 'temporaryCreationId' : 'creationId';
      const result = await this.workbench.request(this.url(), {action: temporary ? 'create-temporary' : 'create', creationId: this[key]});
      this[key] = uuid();
      if (this.disposed) return;
      await this.load(); await this.open(result);
    } catch (error) {
      if (!this.disposed) this.status.textContent = BridgeI18n.t(error.message);
    } finally {
      this.creating = false; this.createButton.disabled = this.temporaryButton.disabled = false;
    }
  }
  async end(chat) {
    if (this.creating || this.ending || !confirm(BridgeI18n.t('结束临时侧聊并清除内容？主聊天不受影响。'))) return;
    const cleanup = this.workbench.temporaryCleanup?.(chat.id, chat.host || this.session.host);
    this.ending = true;
    try {
      await this.workbench.request(this.url(), {action: 'close', id: chat.id});
      try {
        if (this.workbench.current === this.session) await this.workbench.close('child:' + chat.id);
      } finally { cleanup?.(); }
      await this.load();
    } catch (error) { if (!this.disposed) this.status.textContent = BridgeI18n.t(error.message); }
    finally { this.ending = false; }
  }
  // Closing a view never sends stop/archive/delete and never destroys history.
  dispose() { this.disposed = true; this.controller?.abort(); }
}
