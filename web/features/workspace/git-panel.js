'use strict';

class GitPanel {
  constructor(workbench, session, tab) {
    this.workbench = workbench; this.session = session; this.tab = tab; this.mode = 'history'; this.historyLimit = 40; this.windowStates = {}; this.offset = 0; this.untrackedPath = ''; this.pageSize = 200;
    this.node = (...args) => workbench.node(...args);
    this.button = (...args) => workbench.button(...args);
    this.diffVersions=new Map();
  }
  read(url,signal) {
    return this.workbench.reads?.read(this.session,url,signal) ?? this.workbench.request(url,undefined,signal);
  }
  dispose() { this.workbench.reads?.stopWatching?.(this.tab);this.tab.controller?.abort();this.clearDetail(); }
  observation() { return this.workbench.reads?.observeQuery?.(this.session)||''; }
  clearDetail() {
    this.diffController?.abort();this.historyDiffController?.abort();
    this.diffFont?.dispose();this.diffFont=null;this.floating?.destroy();this.floating=null;
    this.patchVersion=null;
  }
  lockActions(locked) {
    const selector='.wb-git-actions button,.wb-branch-card button,.wb-git-row-action';
    for(const button of this.tab.body.querySelectorAll(selector)){
      if(locked&&!button.disabled){button.dataset.refreshLock='';button.disabled=true;}
      if(!locked&&button.dataset.refreshLock!==undefined){delete button.dataset.refreshLock;button.disabled=false;}
    }
  }
  async readPage(previous,pageVersion,signal) {
    const history=this.mode==='history',branches=this.mode==='branches';
    const url=history?this.workbench.url(this.session,'git-history')+'&limit='+this.historyLimit+'&ref='+(this.historyRef||'all')
      :this.statusUrl({version:pageVersion})+(branches?'&includeBranches=true':'');
    const result=await this.read(url+'&view='+(previous?.version||'1')+this.observation(),signal);
    if(result.unchanged&&(!previous?.version||result.viewVersion!==previous.version))throw Error(BridgeI18n.t('请求失败'));
    if(result.unchanged&&!history&&!/^[a-f0-9]{64}$/.test(result.version))throw Error(BridgeI18n.t('请求失败'));
    if(!signal.aborted&&branches&&result.available&&!result.branches){
      const legacy=await this.read(this.workbench.url(this.session,'git-branches'),signal);
      return {...result,branches:legacy.branches};
    }
    return result;
  }
  counts(state = this.state) {
    if (state.counts) return state.counts;
    const rows = state.entries;
    return {total:rows.length, staged:rows.filter(e=>!e.conflict&&!e.untracked&&e.index!=='.').length,
      unstaged:rows.filter(e=>!e.conflict&&!e.untracked&&e.worktree!=='.').length,
      untracked:rows.filter(e=>e.untracked).length, conflict:rows.filter(e=>e.conflict).length};
  }
  diffHints() {
    return Array.from(this.diffVersions.keys(),key=>'&keepDiff='+key).join('');
  }
  trackDiff(version) {
    if(!/^[a-f0-9]{24}$/.test(version))return;
    this.diffVersions.delete(version);
    this.diffVersions.set(version,Date.now());
    if(this.diffVersions.size>16)this.diffVersions.delete(this.diffVersions.keys().next().value);
  }
  statusUrl({offset=this.offset, untrackedPath=this.untrackedPath, section=untrackedPath?'untracked':'all', version} = {}) {
    const params = new URLSearchParams({limit:String(this.pageSize), offset:String(offset), collapseUntracked:'true', section});
    if (untrackedPath) params.set('untrackedPath', untrackedPath);
    if (version) params.set('version', version);
    return this.workbench.url(this.session,'git-status')+'&'+params+(section==='staged'?'':this.diffHints());
  }
  page(offset) {
    this.offset=offset;this.pageVersion=this.state.version;return this.load();
  }
  openUntracked(path) {
    this.untrackedPath=path;this.offset=0;this.pageVersion=this.state.version;return this.load();
  }
  pagination(result) {
    if (!result.offset && result.nextOffset == null) return;
    const pager=this.node('div','wb-git-actions wb-git-pages'),previous=this.button(BridgeI18n.t('上一页'),()=>this.page(Math.max(0,result.offset-this.pageSize))),next=this.button(BridgeI18n.t('下一页'),()=>this.page(result.nextOffset));
    previous.disabled=!result.offset;next.disabled=result.nextOffset==null;
    pager.setAttribute('aria-label',BridgeI18n.t('Git 变更分页'));
    pager.append(previous,this.node('span','wb-status',(result.offset+1)+'–'+(result.offset+result.entries.length)+' / '+result.total),next);this.tab.body.append(pager);
  }
  changed() {
    this.observedAt=0;
    if(this.busy)return;
    if(this.loading)return false;
    if(!this.floating&&!this.openDialog?.open)return this.load();
    // A diff or commit form is an active reader. Keep it intact, but no
    // action on the obsolete version can proceed before another check.
    this.deferred=true;
    this.lockActions(true);
    if(this.floating&&!this.detail.querySelector('.wb-preview-refresh')){
      const refresh=this.button('有新变更，刷新',()=>this.load());
      refresh.className='wb-preview-refresh';
      this.detail.prepend(refresh);
    }
  }
  resumeChanges() {
    if(this.deferred&&!this.floating&&!this.openDialog?.open&&this.workbench.isVisible(this.session,this.tab))this.load();
  }
  changeMode(mode) {
    const age=Date.now()-this.observedAt;
    const reusable=this.ready&&this.mode!==mode&&mode!=='history'&&this.mode!=='history'&&
      !this.offset&&!this.untrackedPath&&this.state?.available&&this.state.section==='all'&&
      this.tab.watch?.key===this.state.workspaceWatch&&this.observation()&&age>=0&&age<3000&&
      (mode==='changes'?this.state.changesView:this.state.branches&&this.state.branchView);
    this.mode=mode;this.offset=0;this.untrackedPath='';this.pageVersion=null;
    return this.load(reusable?{...this.state,viewVersion:mode==='changes'?this.state.changesView:this.state.branchView}:undefined);
  }
  async load(confirmedState,afterWrite=false) {
    if(this.busy)return;
    const pageVersion=this.pageVersion;this.pageVersion=null;
    const key=JSON.stringify([this.mode,this.offset,this.untrackedPath,this.historyRef||'all']);
    const previous=this.rendered?.key===key?this.rendered:null,body=this.tab.body;
    this.tab.controller?.abort();
    const controller=this.tab.controller=new AbortController();
    this.ready=false;this.loading=true;this.deferred=false;
    body.setAttribute('aria-busy','true');
    const head = this.node('div', 'wb-tool-head wb-git-head'), title = this.node('div', 'wb-git-heading');
    title.append(this.node('strong', '', 'Git'), this.node('span', '', BridgeI18n.t(this.mode === 'history' ? '提交历史' : '当前项目的变更')));
    const refresh = this.button('↻', () => {this.pageVersion=null;this.load();}, '刷新 Git 状态');
    head.append(title, refresh);
    const modes = this.node('div', 'wb-git-modes');
    for (const [key, label] of [['changes', BridgeI18n.t('变更')], ['history', BridgeI18n.t('历史')], ['branches', BridgeI18n.t('分支')]]) {
      const button = this.button(label, () => this.changeMode(key)); button.setAttribute('aria-pressed', String(this.mode === key)); modes.append(button);
    }
    const status=this.node('p','wb-status',BridgeI18n.t(this.mode==='history'?'正在读取历史…':'正在读取 Git 状态…'));
    status.setAttribute('role','status');
    const mount=(retain=false)=>{
      this.rendered=null;
      if(retain){
        // Keep the active reader mounted so focus, wrapping, scroll and a
        // text selection survive changes to other files or branch labels.
        for(const node of [...body.children])if(node!==this.floating.element)node.remove();
        body.prepend(head,modes,status);
      }else{
        this.clearDetail();
        body.replaceChildren(head,modes,status);
      }
    };
    if(previous)this.lockActions(true);else mount();
    body.querySelector('.wb-git-head button').disabled=true;
    let scroll;
    try {
      const result=confirmedState||await this.readPage(afterWrite?null:previous,pageVersion,controller.signal);
      if (controller.signal.aborted) return;
      this.detail?.querySelector('.wb-preview-refresh')?.remove();
      this.workbench.reads?.observe?.(this.session,this.tab,result.workspaceWatch);
      if(!confirmedState||afterWrite)this.observedAt=result.workspaceWatch?Date.now():0;
      if(this.mode!=='history'){
        this.diffVersions.clear();
        for(const version of result.keptDiffs||[])this.trackDiff(version);
      }
      if(result.unchanged){
        if(this.mode!=='history'){
          this.state={...this.state,version:result.version,keptDiffs:result.keptDiffs,workspaceWatch:result.workspaceWatch};
          if(this.mode==='branches')this.state.changesView=result.changesView;
          else delete this.state.branchView;
          if(this.mode==='changes'&&this.floating&&!this.diffVersions.has(this.patchVersion)){
            const row=this.list.querySelector('.wb-git-file.selected');
            const entry=row&&this.state.entries.find(item=>item.path===row.dataset.path);
            if(entry)this.show(entry,row.dataset.section,row);
          }
        }
        body.querySelector('.wb-refresh-error')?.remove();
        this.ready=true;this.lockActions(false);
        return;
      }
      if(previous){
        scroll=body.querySelector('.wb-git-list,.wb-branch-list')?.scrollTop;
        const keep=this.floating&&previous.scope===result.scope&&(
          this.mode==='changes'&&result.available&&this.diffVersions.has(this.patchVersion)||
          this.mode==='history'&&result.commits.some(item=>item.id===this.selectedCommit));
        mount(keep);
      }
      if(this.mode!=='history'&&!result.available){
        this.workbench.reads?.invalidate(this.session);
        status.textContent=result.message;return;
      }
      this.ready=true;
      this.rendered={key,version:result.viewVersion,scope:result.scope};
      if(this.mode==='history'){status.hidden=true;this.history(result);return;}
      this.state = result;this.offset=result.offset||0;
      if(this.mode==='branches')this.state.branchView=result.viewVersion;
      const counts=this.counts(result);
      const branch = result.branch === '(detached)' ? BridgeI18n.t('分离 HEAD · ') + result.commit.slice(0, 8) : result.branch;
      title.replaceChildren(this.workbench.raw(this.node('strong', '', branch || 'Git')), this.node('span', '', result.project + ' · ' + (this.session.host === 'local' ? BridgeI18n.t('此电脑') : 'SSH')));
      title.firstChild.title = branch;
      const notes = [];
      if (result.operation) notes.push(result.operation === 'merge' ? BridgeI18n.t('合并进行中：解决冲突后暂存并提交，或中止合并') : BridgeI18n.t('仓库正在变基或拣选，请在电脑上完成'));
      if (result.commit === '(initial)') notes.push(BridgeI18n.t('尚无提交'));
      if (result.scope !== '.') notes.push(BridgeI18n.t('文件差异仅限当前项目目录'));
      if (result.upstream) notes.push(result.upstream + (result.ahead === null ? '' : BridgeI18n.t(' · 领先 ') + result.ahead + BridgeI18n.t(' / 落后 ') + result.behind) + BridgeI18n.t('（本地记录）'));
      status.textContent = notes.join(' · '); status.hidden = !notes.length;
      if (this.actionError) this.tab.body.append(this.node('p', 'wb-status error', this.actionError));
      if (this.mode === 'branches') { this.branches(result); return; }
      if(this.untrackedPath)this.tab.body.append(this.button(BridgeI18n.t('返回项目变更'),()=>this.openUntracked('')),this.workbench.raw(this.node('p','wb-status',this.untrackedPath)));
      if(!result.readOnly&&(result.nextOffset!=null||this.offset||this.untrackedPath||result.entries.some(e=>e.directory)))this.tab.body.append(this.node('p','wb-status',BridgeI18n.t('全部暂存、取消暂存和提交作用于整个项目')));
      const actions = this.node('div', 'wb-git-actions wb-git-changes');
      const stage = this.button(BridgeI18n.t('全部暂存'), () => this.execute({action:'stage-all'}).catch(()=>{}));
      const unstage = this.button(BridgeI18n.t('全部取消暂存'), () => this.execute({action:'unstage-all'}).catch(()=>{}));
      stage.disabled = !counts.untracked&&!counts.unstaged&&!counts.conflict;unstage.disabled=!counts.staged;
      const commit = this.button((result.operation === 'merge' ? BridgeI18n.t('完成合并') : BridgeI18n.t('提交')) + (counts.staged ? ' · ' + counts.staged : ''), () => this.commitDialog()); commit.className = 'primary';
      commit.disabled = (!counts.staged && result.operation !== 'merge') || result.scope !== '.' || counts.conflict>0 || result.branch === '(detached)';
      actions.append(stage, unstage, commit);
      if (result.operation === 'merge') actions.append(this.button(BridgeI18n.t('中止合并'), () => this.confirm(BridgeI18n.t('中止本次合并'), BridgeI18n.t('将恢复合并前的状态，本次合并中的冲突处理也会被撤销。'), {action:'abort-merge'}, BridgeI18n.t('中止合并'))));
      if (result.readOnly) for (const button of actions.children) button.disabled = true;
      const layout = this.node('div', 'wb-git-layout'); this.list = this.node('div', 'wb-git-list'); this.list.setAttribute("data-i18n-aria-label",'Git 变更文件');this.list.setAttribute('aria-label', BridgeI18n.t('Git 变更文件'));
      this.layoutHost = layout; layout.classList.add('wb-float-host');
      layout.append(this.list); this.tab.body.append(layout);
      const groups = [['conflict', BridgeI18n.t('冲突'), e => e.conflict], ['unstaged', BridgeI18n.t('未暂存'), e => !e.conflict && !e.untracked && e.worktree !== '.'], ['staged', BridgeI18n.t('已暂存'), e => !e.conflict && !e.untracked && e.index !== '.'], ['untracked', BridgeI18n.t('未跟踪'), e => e.untracked]];
      let restored;
      for (const [section, name, filter] of groups) {
        const entries = result.entries.filter(filter); if (!entries.length) continue;
        const group = this.node('section', 'wb-git-group'); group.append(this.node('h3', '', name + ' · ' + ((result.viewCounts||counts)[section]??entries.length)));
        for (const entry of entries) {
          const row = this.button('', () => entry.directory?this.openUntracked(entry.path):this.show(entry, section, row), entry.path); row.className = 'wb-git-file'; row.dataset.section = section; row.dataset.path = entry.path;
          const code = section === 'conflict' ? 'U' : section === 'untracked' ? '?' : entry[section === 'staged' ? 'index' : 'worktree'];
          const labels = {M: BridgeI18n.t('修改'), A: BridgeI18n.t('新增'), D: BridgeI18n.t('删除'), R: BridgeI18n.t('重命名'), C: BridgeI18n.t('复制'), T: BridgeI18n.t('类型变化'), U: BridgeI18n.t('冲突'), '?': BridgeI18n.t('新文件')};
          const badge = this.node('span', 'wb-git-badge', code); badge.dataset.change = code; badge.title = labels[code] || code; badge.setAttribute('aria-label', badge.title);
          const path = entry.path.replace(/\/$/, ''), split = path.lastIndexOf('/');
          const file = {name:path.slice(split+1),kind:entry.directory?'directory':'file'};
          const paths = this.node('span', 'wb-git-path');
          paths.append(this.workbench.fileName(file,'strong'));
          if(split>0)paths.append(this.workbench.raw(this.node('small','',path.slice(0,split))));
          if(entry.directory)paths.append(this.node('small','',entry.count+' · '+BridgeI18n.t('展开未跟踪目录')));
          if (entry.oldPath) paths.append(this.node('small', '', BridgeI18n.t('原路径：') + entry.oldPath));
          row.append(this.workbench.fileIcon(file), paths, badge);
          const rowGroup = this.node('div', 'wb-git-row'), action = entry.directory
            ?this.button(BridgeI18n.t('展开'),()=>this.openUntracked(entry.path),BridgeI18n.t('展开未跟踪目录')+' '+entry.path)
            :this.button(section === 'staged' ? '−' : '＋', () => this.execute({action:section === 'staged' ? 'unstage' : 'stage', path:entry.path}).catch(()=>{}), (section === 'staged' ? BridgeI18n.t('取消暂存 ') : BridgeI18n.t('暂存 ')) + entry.path);
          action.className = 'wb-git-row-action' + (entry.directory ? ' wb-git-folder-action' : '');
          action.disabled = !!entry.submodule || (!entry.directory && result.readOnly === true);
          rowGroup.append(row, action); group.append(rowGroup);
          if (!entry.directory&&this.selected === section + ':' + entry.path) restored = [entry, section, row];
        }
        this.list.append(group);
      }
      if (!result.entries.length) {
        layout.replaceChildren(this.node('div', 'wb-git-clean', BridgeI18n.t(counts.total?'当前筛选没有变更':'当前项目没有未提交的改动')));
        this.selected = null;
      }else if(restored&&this.floating){
        restored[2].classList.add('selected');restored[2].setAttribute('aria-pressed','true');
      }else if(restored)this.show(...restored);
      if(!restored&&this.floating)this.clearDetail();
      this.pagination(result);
      this.tab.body.append(actions);
    } catch (error) {
      if(controller.signal.aborted)return;
      this.ready=false;this.observedAt=0;
      if([400,401,403,404,410].includes(error.status))this.workbench.reads?.stopWatching?.(this.tab);
      if(previous&&this.rendered===previous&&!afterWrite&&(!error.status||error.status>=500)){
        // A failed background read may leave a readable view, never writable controls.
        body.querySelector('.wb-refresh-error')?.remove();
        const warning=this.node('p','wb-status wb-refresh-error error',error.message);
        warning.setAttribute('role','alert');body.querySelector('.wb-git-modes').after(warning);
      }else{
        mount();status.textContent=BridgeI18n.t(error.message);status.classList.add('error');
      }
    } finally {
      if(!controller.signal.aborted){
        this.loading=false;
        body.setAttribute('aria-busy','false');
        body.querySelector('.wb-git-head button').disabled=false;
        const list=body.querySelector('.wb-git-list,.wb-branch-list');
        if(list&&scroll)list.scrollTop=scroll;
      }
    }
  }
  openDetail(title) {
    this.diffFont?.dispose();this.diffFont=null;
    this.floating?.destroy();
    this.detail = this.node('div', 'wb-git-detail');
    this.floating = new FloatingPanel({host:this.tab.body, content:this.detail, title,
      state:this.windowStates[this.mode] ||= {}, node:this.node, button:this.button,
      close:() => {
        this.diffFont?.dispose();this.diffFont=null;
        this.diffController?.abort(); this.historyDiffController?.abort();
        this.selected = this.selectedCommit = null; this.floating = null;
        this.resumeChanges();
        for (const row of this.layoutHost.querySelectorAll('.selected')) { row.classList.remove('selected'); row.setAttribute('aria-pressed', 'false'); }
      }});
  }
  async show(entry, section, row) {
    this.diffController?.abort(); const controller = this.diffController = new AbortController();
    this.patchVersion=null;
    this.selected = section + ':' + entry.path;
    for (const button of this.list.querySelectorAll('.wb-git-file')) { button.classList.toggle('selected', button === row); button.setAttribute('aria-pressed', String(button === row)); }
    this.openDetail(entry.path);
    const header = this.node('div', 'wb-git-diff-head');
    const labels = {staged: BridgeI18n.t('已暂存 · HEAD → 暂存区'), unstaged: BridgeI18n.t('未暂存 · 暂存区 → 工作区'), untracked: BridgeI18n.t('未跟踪 · 新文件'), conflict: BridgeI18n.t('冲突 · 当前工作区内容')};
    header.append(this.workbench.raw(this.node('strong', '', entry.path)), this.node('small', '', labels[section]));
    const content = this.node('div', 'wb-git-diff'); content.setAttribute('tabindex', '0'); content.setAttribute("data-i18n-aria-label",'文件差异');content.setAttribute('aria-label', BridgeI18n.t('文件差异'));
    content.append(this.node('p', 'wb-status', BridgeI18n.t('正在读取差异…'))); this.detail.replaceChildren(header, content);
    try {
      const url=this.workbench.url(this.session,'git-diff',entry.path)+'&section='+section+'&versioned=true';
      const pool=this.workbench.reads, saved=pool?.recent(this.session,url);
      const age=Date.now()-this.diffVersions.get(saved?.diffVersion);
      // A short revisit may use a verified patch. Every status refresh
      // replaces the set, even on old gateways that return no validators.
      const reuse=!!saved&&age>=0&&age<10000;
      const result=reuse?saved:await this.read(url,controller.signal);
      if (controller.signal.aborted) return;
      if(!reuse&&result.diffVersion&&result.path===entry.path&&result.section===section){
        this.trackDiff(result.diffVersion);
        pool?.remember(this.session,'diff',url,result);
      }
      this.patchVersion=result.diffVersion;
      this.renderDiff(result, content, header);
    } catch (error) { if (!controller.signal.aborted) content.replaceChildren(this.node('p', 'wb-status error', error.message), this.button(BridgeI18n.t('重试'), () => this.show(entry, section, row))); }
  }
  renderDiff(result, content, header) {
      content.replaceChildren();
      this.diffFont?.dispose();
      header.querySelector('.wb-git-reading')?.remove();
      const settings=this.node('details','wb-git-reading'),label=this.node('summary','',BridgeI18n.t('阅读设置'));
      this.diffFont=FileFont.control(this.workbench);
      let wrapped=false;try{wrapped=localStorage.getItem('bridge-git-wrap')==='true';}catch{}
      const wrap=this.button('',()=>{
        const top=content.scrollTop,left=content.scrollLeft;
        wrapped=!wrapped;paint();try{localStorage.setItem('bridge-git-wrap',String(wrapped));}catch{}
        content.scrollTop=top;content.scrollLeft=left;
      });
      const paint=()=>{content.dataset.wrap=String(wrapped);wrap.textContent=BridgeI18n.t(wrapped?'原始行宽':'自动换行');wrap.setAttribute('aria-pressed',String(wrapped));};
      paint();settings.append(label,this.diffFont.element,wrap);header.append(settings);
      const messages = {binary: BridgeI18n.t('二进制或非 UTF-8 文件，暂不提供文本差异。'), large: BridgeI18n.t('文件超过差异预览限制，请在电脑上查看。'), submodule: BridgeI18n.t('此项为子模块，请在电脑上查看子模块内部的改动。')};
      if (messages[result.kind]) { content.append(this.node('p', 'wb-status', messages[result.kind])); return; }
      if (result.kind === 'conflict') { const pre = this.node('pre', 'wb-git-conflict', result.text); content.append(pre); return; }
      if (!result.text) { content.append(this.node('p', 'wb-status', BridgeI18n.t('没有文本差异，可能是权限变化、重命名或空文件。'))); return; }
      const lines = result.text.split('\n'); if (lines[lines.length - 1] === '') lines.pop();
      let oldLine = 0, newLine = 0, added = 0, removed = 0, inHunk = false;
      const fragment = document.createDocumentFragment();
      for (const text of lines) {
        const hunk = text.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/);
        const line = this.node('div', 'wb-diff-line'); let old = '', next = '';
        if (hunk) { oldLine = Number(hunk[1]); newLine = Number(hunk[2]); inHunk = true; line.classList.add('hunk'); }
        else if (inHunk && text.startsWith('+')) { next = newLine++; added++; line.classList.add('added'); }
        else if (inHunk && text.startsWith('-')) { old = oldLine++; removed++; line.classList.add('removed'); }
        else if (inHunk && text.startsWith(' ')) { old = oldLine++; next = newLine++; }
        else line.classList.add('meta');
        const oldCell = this.node('span', 'wb-diff-number', old), nextCell = this.node('span', 'wb-diff-number', next);
        oldCell.setAttribute('aria-hidden', 'true'); nextCell.setAttribute('aria-hidden', 'true');
        line.append(oldCell, nextCell, this.node('code', '', text)); fragment.append(line);
      }
      content.append(fragment); header.append(this.node('span', 'wb-diff-summary', '+' + added + ' / −' + removed));
  }

  actionPage(result) {
    // The server reports the first, unfiltered page. Older gateways can omit
    // it or return an unpaged state. A directory or later page needs a GET.
    const page=result?.state;
    if(result?.outcome!=='success'||this.mode!=='changes'||this.offset||this.untrackedPath||
       !page?.available||page.offset!==0||page.section!=='all'||page.untrackedPath!==''||
       page.scope!==this.state.scope||page.repository!==this.state.repository||page.project!==this.state.project||
       !/^[a-f0-9]{64}$/.test(page.version)||!Array.isArray(page.entries)||!page.counts||
       !Number.isSafeInteger(page.total)||page.entries.length!==Math.min(page.total,this.pageSize)||
       page.nextOffset!==(page.total>this.pageSize?this.pageSize:null))return;
    return page;
  }
  async execute(params, version = this.state.version) {
    if (this.state.readOnly) return;
    const controller=this.tab.controller;
    const current=()=>this.session.files?.includes(this.tab)&&controller===this.tab.controller&&!controller?.signal.aborted;
    if(this.deferred)throw Error(BridgeI18n.t('仓库已发生变化，请刷新并核对后继续查看'));
    if (this.busy||!this.ready||!current()) return;
    this.busy = true; this.actionError = '';
    let confirmed;
    // A validated patch can survive the write. Keep its close, wrap and
    // font controls usable while repository actions are locked.
    for (const button of this.tab.body.querySelectorAll('button')) {
      if(!this.floating?.element.contains(button))button.disabled=true;
    }
    try {
      const result = await this.workbench.request(this.workbench.url(this.session,'git-action')+this.diffHints()+this.observation(), {...params, version, limit:this.pageSize});
      if(!current())return result;
      confirmed=this.actionPage(result);
      if(confirmed&&result.workspaceWatch)confirmed={...confirmed,workspaceWatch:result.workspaceWatch};
      this.workbench.notify(result.message);
      if (result.outcome !== 'success') this.actionError = result.message;
      return result;
    } catch (error) { this.actionError = error.message; throw error; }
    finally {
      this.busy = false;
      this.workbench.reads?.invalidate(this.session,'list');
      if(current())await this.load(confirmed,true);
    }
  }
  dialog(title, description, label, action, fields = []) {
    const dialog = this.node('dialog', 'picker wb-git-dialog'), form = this.node('form');
    const head = this.node('div', 'picker-head'), close = this.button('×', () => dialog.close(), BridgeI18n.t('关闭'));
    head.append(this.node('h2', '', title), close);
    const error = this.node('p', 'error'); error.setAttribute('role', 'alert');
    const submit = this.node('button', 'primary', label); submit.type = 'submit';
    form.append(head, this.node('p', 'muted', description), ...fields, error, submit); dialog.append(form);
    let pending = false;
    dialog.addEventListener('cancel', event => { if (pending) event.preventDefault(); });
    this.openDialog=dialog;
    dialog.addEventListener('close',()=>{
      dialog.remove();
      if(this.openDialog===dialog){this.openDialog=null;this.resumeChanges();}
    });
    form.onsubmit = async event => {
      event.preventDefault(); if (pending) return; pending = true; submit.disabled = close.disabled = true; error.textContent = BridgeI18n.t('正在执行…');
      try { await action(); dialog.close(); }
      catch (failure) { error.textContent=BridgeI18n.t(failure.message); }
      finally { pending = false; submit.disabled = close.disabled = false; }
    };
    document.body.append(dialog); dialog.showModal(); return dialog;
  }
  confirm(title, description, params, label) {
    const version = this.state.version;
    this.dialog(title, description, label, () => this.execute(params, version));
  }
  commitDialog() {
    const version=this.state.version,count=this.counts().staged,list=this.node('ul','wb-commit-files');
    const message=this.node('textarea');message.required=true;message.rows=4;message.setAttribute('data-i18n-placeholder','提交说明');message.placeholder=BridgeI18n.t('提交说明');message.setAttribute('aria-label',BridgeI18n.t('提交说明'));
    const progress=this.node('p','wb-status'),more=this.button(BridgeI18n.t('加载更多'),()=>load());
    let offset=0,loading=false,ready=false;const controller=new AbortController();
    const dialog=this.dialog(BridgeI18n.t('提交到 ')+this.state.branch,
      BridgeI18n.t('提交整个项目全部已暂存内容，保留未暂存改动。')+' '+count+' '+BridgeI18n.t('个文件'),
      BridgeI18n.t('确认提交'),()=>{if(!ready||loading||!dialog.open||this.tab.controller?.signal.aborted)throw Error(BridgeI18n.t('请等待暂存列表加载完成'));return this.execute({action:'commit',message:message.value},version);},[list,progress,more,message]);
    const submit=dialog.querySelector('.primary');submit.disabled=true;
    dialog.addEventListener('close',()=>controller.abort());
    const load=async()=>{
      if(loading||controller.signal.aborted)return;loading=true;more.disabled=true;submit.disabled=true;
      try{
        const result=await this.read(this.statusUrl({offset,section:'staged',untrackedPath:'',version}),controller.signal);
        if(controller.signal.aborted||!dialog.open)return;
        if(result.version!==version)throw Error(BridgeI18n.t('仓库已发生变化，请刷新并核对后继续查看'));
        for(const entry of result.entries)list.append(this.workbench.raw(this.node('li','',entry.path)));
        if(!result.entries.length&&this.state.operation==='merge')list.append(this.node('li','',BridgeI18n.t('文件内容不变，本次提交记录分支合并关系。')));
        offset=result.nextOffset;more.hidden=offset==null;ready=true;progress.className='wb-status';
        progress.textContent=list.children.length+' / '+count;
      }catch(error){if(!controller.signal.aborted){ready=false;progress.className='wb-status error';progress.textContent=BridgeI18n.t(error.message);}}
      finally{loading=false;if(dialog.open){more.disabled=false;submit.disabled=!ready;}}
    };
    load();return dialog;
  }

  graph(commit, lanes) {
    let lane = lanes.indexOf(commit.id), incoming = lane >= 0;
    if (lane < 0) { lane = lanes.length; lanes.push(commit.id); }
    const before = [...lanes]; lanes.splice(lane, 1);
    for (const [index, parent] of commit.parents.entries()) if (!lanes.includes(parent)) lanes.splice(index === 0 ? Math.min(lane, lanes.length) : lanes.length, 0, parent);
    const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg'), width = Math.max(before.length, lanes.length, 1) * 16 + 8;
    svg.setAttribute('viewBox', '0 0 ' + width + ' 76'); svg.setAttribute('width', width); svg.setAttribute('height', '76'); svg.setAttribute('class', 'wb-history-graph'); svg.setAttribute('aria-hidden', 'true');
    const x = column => 12 + column * 16;
    const line = (start, from, end, to, color) => { const p = document.createElementNS(ns, 'path'); p.setAttribute('d', 'M' + x(start) + ' ' + from + ' C' + x(start) + ' ' + ((from+to)/2) + ' ' + x(end) + ' ' + ((from+to)/2) + ' ' + x(end) + ' ' + to); p.setAttribute('class', 'wb-graph-lane lane-' + color % 5); svg.append(p); };
    before.forEach((id, index) => { if (id !== commit.id) line(index, 0, lanes.indexOf(id), 76, index); });
    if (incoming) line(lane, 0, lane, 30, lane);
    for (const parent of commit.parents) line(lane, 30, lanes.indexOf(parent), 76, lane);
    const dot = document.createElementNS(ns, 'circle'); dot.setAttribute('cx', x(lane)); dot.setAttribute('cy', '30'); dot.setAttribute('r', commit.parents.length > 1 ? '5' : '4'); dot.setAttribute('class', 'wb-graph-dot lane-' + lane % 5); svg.append(dot);
    return svg;
  }
  history(result) {
    const toolbar = this.node('div', 'wb-history-toolbar'), scope = this.node('select'); scope.setAttribute("data-i18n-aria-label",'历史范围');scope.setAttribute('aria-label', BridgeI18n.t('历史范围'));
    for (const [value, label] of [['all',BridgeI18n.t('所有分支与标签')],['current',BridgeI18n.t('当前分支')]]) { const option = this.node('option', '', label); option.value = value; scope.append(option); }
    scope.value = this.historyRef || 'all'; scope.onchange = () => { this.historyRef = scope.value; this.historyLimit = 40; this.load(); };
    toolbar.append(scope, this.node('span', 'muted', BridgeI18n.t('本地提交记录')));
    const layout = this.historyLayout = this.node('div', 'wb-git-layout wb-history-layout'), list = this.node('div', 'wb-git-list wb-history-list');
    this.layoutHost = layout; layout.classList.add('wb-float-host'); layout.append(list);
    this.tab.body.append(toolbar,layout);
    const lanes=[];
    for (const commit of result.commits) {
      const row = this.button('', () => this.showCommit(commit), commit.subject || commit.id.slice(0, 8)); row.className = 'wb-history-row'; row.dataset.commit = commit.id;
      if(this.floating&&this.selectedCommit===commit.id){row.classList.add('selected');row.setAttribute('aria-pressed','true');}
      const text = this.node('span', 'wb-history-text'); text.append(this.workbench.raw(this.node('strong', '', commit.subject || BridgeI18n.t('(无提交标题)'))), this.node('small', '', commit.id.slice(0, 8) + ' · ' + commit.author + ' · ' + commit.date.slice(0, 10)));
      if (commit.refs) text.append(this.workbench.raw(this.node('span', 'wb-history-refs', commit.refs)));
      row.append(this.graph(commit, lanes), text); list.append(row);
    }
    if (!result.commits.length) list.append(this.node('p', 'wb-status', BridgeI18n.t('尚无提交记录')));
    if (result.hasMore && this.historyLimit < 1000) list.append(this.button(BridgeI18n.t('加载更早的提交'), () => { this.historyLimit += 40; this.load(); }));
    else if (result.hasMore) list.append(this.node('p', 'wb-status', BridgeI18n.t('已显示最近 1,000 条提交')));
    if (this.selectedCommit&&!this.floating) { const selected = result.commits.find(c => c.id === this.selectedCommit); if (selected) this.showCommit(selected); }
  }
  async historyRead(url,signal) {
    const pool=this.workbench.reads;
    const saved=pool?.recent(this.session,url);
    if(saved)return saved;
    const value=await this.read(url,signal);
    if(!signal.aborted&&!value.firstDiffError)pool?.remember(this.session,'history',url,value);
    return value;
  }
  async showCommit(commit) {
    this.diffController?.abort(); this.historyDiffController?.abort(); const controller = this.diffController = new AbortController();
    this.selectedCommit = commit.id; this.openDetail(BridgeI18n.t('提交 · ') + commit.id.slice(0, 8));
    for (const row of this.tab.body.querySelectorAll('.wb-history-row')) { row.classList.toggle('selected', row.dataset.commit === commit.id); row.setAttribute('aria-pressed', String(row.dataset.commit === commit.id)); }
    this.detail.replaceChildren(this.node('p', 'wb-status', BridgeI18n.t('正在读取提交…')));
    try {
      const url=this.workbench.url(this.session,'git-commit')+'&revision='+encodeURIComponent(commit.id)+'&firstDiff=true';
      const result=await this.historyRead(url,controller.signal);
      if (controller.signal.aborted) return;
      if(result.id!==commit.id)throw Error(BridgeI18n.t('提交详情不可读取'));
      const info = this.node('details', 'wb-commit-info'), summary = this.node('summary', '', result.message.split('\n')[0] || commit.id.slice(0, 8));
      info.append(summary, this.workbench.raw(this.node('p', '', result.message)), this.node('small', '', result.author + ' · ' + result.date), this.node('code', '', result.id));
      const parents = this.node('div', 'wb-commit-parents');
      for (const parent of result.parents) parents.append(this.button(BridgeI18n.t('父提交 ') + parent.slice(0, 8), () => this.showCommit({id:parent})));
      info.append(parents);
      const picker = this.node('select', 'wb-history-file'); picker.setAttribute("data-i18n-aria-label",'提交中的文件');picker.setAttribute('aria-label', BridgeI18n.t('提交中的文件'));
      for (const entry of result.entries) { const option = this.node('option', '', entry.change + ' · ' + entry.path); option.value = entry.path; picker.append(option); }
      const label = this.node('p', 'wb-status', result.entries.length + BridgeI18n.t(' 个文件') + (result.parents.length > 1 ? BridgeI18n.t(' · 与第一父提交比较') : ''));
      const diffArea = this.node('div', 'wb-history-diff-area');
      picker.onchange = () => this.showHistoricalDiff(commit.id,picker.value,diffArea,
        result.firstDiff?.path===picker.value?result.firstDiff:null);
      this.detail.replaceChildren(info, label);
      if (result.entries.length) {
        this.detail.append(picker, diffArea);
        if(result.firstDiffError)diffArea.append(this.node('p','wb-status error',result.firstDiffError));
        else await picker.onchange();
      }
      else this.detail.append(this.node('p', 'wb-empty', BridgeI18n.t('此提交没有当前项目范围内的文件变更')));
    } catch (error) { if (!controller.signal.aborted) this.detail.replaceChildren(this.node('p', 'wb-status error', error.message)); }
  }
  async showHistoricalDiff(revision, path, area, included) {
    this.historyDiffController?.abort(); const controller = this.historyDiffController = new AbortController();
    const header = this.node('div', 'wb-git-diff-head'), content = this.node('div', 'wb-git-diff'); content.tabIndex = 0;
    content.append(this.node('p', 'wb-status', BridgeI18n.t('正在读取差异…'))); area.replaceChildren(header, content);
    try {
      const url=this.workbench.url(this.session,'git-history-diff',path)+'&revision='+encodeURIComponent(revision);
      const result=included || await this.historyRead(url,controller.signal);
      if (!controller.signal.aborted) this.renderDiff(result, content, header);
    } catch (error) { if (!controller.signal.aborted) content.replaceChildren(this.node('p', 'wb-status error', error.message)); }
  }
  branches(result) {
    const toolbar = this.node('div', 'wb-git-actions'), create = this.button(BridgeI18n.t('创建分支'), () => {
      const name = this.node('input'); name.required = true; name.setAttribute("data-i18n-placeholder",'例如 feature/new-work');name.placeholder = BridgeI18n.t('例如 feature/new-work'); name.setAttribute("data-i18n-aria-label",'新分支名称');name.setAttribute('aria-label', BridgeI18n.t('新分支名称'));
      const version = this.state.version;
      this.dialog(BridgeI18n.t('创建并切换分支'), BridgeI18n.t('新分支从当前提交开始。'), BridgeI18n.t('创建并切换'), () => this.execute({action:'create-branch', branch:name.value.trim()}, version), [name]);
    });
    const locked = this.state.readOnly === true || this.state.scope !== '.' || !!this.state.operation;
    create.disabled = locked; toolbar.append(create); this.tab.body.append(toolbar);
    const list=this.node('div','wb-branch-list');this.tab.body.append(list);
    for (const branch of result.branches) {
      const card = this.node('div', 'wb-branch-card'), name = this.node('div');
      name.append(this.workbench.raw(this.node('strong', '', branch.name)), this.node('small', '', (branch.current ? BridgeI18n.t('当前分支 · ') : '') + branch.id.slice(0, 8) + (branch.upstream ? ' · ' + branch.upstream : '')));
      const actions = this.node('div', 'wb-git-actions');
      if (!branch.current) {
        const change = this.button(BridgeI18n.t('切换'), () => this.confirm(BridgeI18n.t('切换分支'), BridgeI18n.t('从 ') + this.state.branch + BridgeI18n.t(' 切换到 ') + branch.name + BridgeI18n.t('。工作区文件会更新为目标分支的内容。'), {action:'switch-branch', branch:branch.name}, BridgeI18n.t('确认切换')));
        const merge = this.button(BridgeI18n.t('合并到当前分支'), () => this.confirm(BridgeI18n.t('合并分支'), BridgeI18n.t('将 ') + branch.name + BridgeI18n.t(' 合并到 ') + this.state.branch + BridgeI18n.t('。可能产生合并提交或需要处理冲突。'), {action:'merge', branch:branch.name}, BridgeI18n.t('开始合并')));
        change.disabled = merge.disabled = locked; actions.append(change, merge);
      }
      card.append(name, actions); list.append(card);
    }
    if (!result.branches.length) list.append(this.node('p', 'wb-status', BridgeI18n.t('首次提交后会显示分支记录')));
    if (this.counts().total) list.prepend(this.node('p', 'wb-status', BridgeI18n.t('切换和合并前，请先提交或在电脑上保存未提交的改动。')));
  }

}
