'use strict';

// All reads stay bound to a turn, version and file index, including context.
class ChatTurnReview {
  constructor(workbench,session,tab,{row,readPatch,agent,readAgent}){
    Object.assign(this,{workbench,session,tab,row,readPatch,agent,readAgent});
    this.node=(...args)=>workbench.node(...args);this.button=(...args)=>workbench.button(...args);
    this.controller=new AbortController();this.files=new Map();
    const head=this.node('div','chat-review-head');
    head.append(this.node('strong','',BridgeI18n.t(agent?'子智能体':'本轮文件变更')));
    const info=this.iconButton('<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7h.01"/>',()=>chatInfo(agent?'状态来自原生事件或最近保存的任务记录，不代表实时心跳。查看详情不会启动或接管任务。':row.fileSummary.basis==='recorded'?'补丁来自这一轮原生记录，可能包含多次修改的累计结果。不会读取当前工作区差异。':'补丁来自这一轮原生变更，不会读取当前工作区差异。'),BridgeI18n.t('关于此记录'));
    head.append(info);
    if(!agent){
      this.wrapped=workbench.chat.clientWidth<=720;
      try{const saved=localStorage.getItem('bridge-git-wrap');if(saved!==null)this.wrapped=saved==='true';}catch{}
      this.wrap=this.iconButton('<path d="M4 6h16M4 11h12a4 4 0 0 1 0 8h-4m3-3-3 3 3 3M4 16h3"/>',()=>this.setWrap(!this.wrapped),BridgeI18n.t('自动换行'));head.append(this.wrap);
      const collapse=this.iconButton('<path d="m8 10 4-4 4 4M8 18l4-4 4 4"/>',()=>{for(const value of this.files.values())chatSetDisclosure(value.card,false);},BridgeI18n.t('收起所有文件'));head.append(collapse);
    }
    const close=this.iconButton('<path d="m6 6 12 12M18 6 6 18"/>',()=>workbench.close(tab.id),BridgeI18n.t('关闭'));head.append(close);
    this.body=this.node('div','chat-review-body');tab.body.append(head,this.body);
    if(this.wrap)this.paintWrap();
    tab.body.addEventListener('keydown',event=>{
      if(event.key!=='Escape')return;
      event.stopPropagation();
      if(this.menu)this.closeMenu(true);else workbench.close(tab.id);
    });
    document.addEventListener('pointerdown',event=>{
      if(this.menu&&!this.menu.root.contains(event.target))this.closeMenu();
    },{signal:this.controller.signal});
    if(agent)this.loadAgent();else this.renderFiles();
  }
  iconButton(markup,action,label){
    const button=this.button('',action,label);button.className='plain chat-review-icon';
    const icon=document.createElementNS('http://www.w3.org/2000/svg','svg');icon.setAttribute('viewBox','0 0 24 24');icon.setAttribute('aria-hidden','true');
    icon.innerHTML=markup;button.append(icon);return button;
  }
  paintWrap(){
    this.tab.body.dataset.wrap=String(this.wrapped);
    const label=this.wrapped?'原始行宽':'自动换行';
    this.wrap.dataset.i18nTitle=this.wrap.dataset.i18nAriaLabel=label;
    this.wrap.title=BridgeI18n.t(label);this.wrap.setAttribute('aria-label',BridgeI18n.t(label));
    this.wrap.setAttribute('aria-pressed',String(this.wrapped));
  }
  setWrap(wrapped){
    const bounds=this.body.getBoundingClientRect();
    const anchor=[...this.body.querySelectorAll('.chat-diff-line')].find(line=>{const rect=line.getBoundingClientRect();return rect.bottom>bounds.top&&rect.top<bounds.bottom;});
    const offset=anchor?.getBoundingClientRect().top;
    const blocks=[...this.body.querySelectorAll('.chat-diff-lines')];
    if(wrapped)for(const block of blocks)block.__unwrappedLeft=block.scrollLeft;
    this.wrapped=wrapped;this.paintWrap();
    if(!wrapped)for(const block of blocks)block.scrollLeft=block.__unwrappedLeft||0;
    if(anchor)this.body.scrollTop+=anchor.getBoundingClientRect().top-offset;
    try{localStorage.setItem('bridge-git-wrap',String(wrapped));}catch{}
  }
  renderFiles(){
    this.row.fileSummary.files.forEach((file,index)=>{
      const card=this.node('details','chat-diff-file'),heading=this.node('summary','chat-diff-heading');
      const path=this.node('span','chat-diff-path');chatFilename(path,file.path);
      const stats=this.node('span','edited-files-stats');
      stats.append(this.node('span','edited-files-added','+'+file.added),this.node('span','edited-files-removed','−'+file.removed));
      heading.append(path,stats);const content=this.node('div','chat-diff-content');
      card.append(heading,content);animateChatDisclosure(card);this.body.append(card);
      const entry={card,content,path,file,index,text:'',next:0};this.files.set(index,entry);
      card.addEventListener('toggle',()=>{
        if(!card.open&&this.menu?.entry===entry)this.closeMenu();
        if(card.open&&entry.next===0&&!entry.loaded)this.loadPatch(entry);
      });
    });
  }
  select(index){
    const value=this.files.get(index);if(!value)return;
    value.card.open=true;
    if(!value.loaded)this.loadPatch(value);
    requestAnimationFrame(()=>{if(!this.disposed)value.card.scrollIntoView({block:'nearest'});});
  }
  async loadPatch(entry){
    if(this.disposed||entry.loading||entry.next===null)return;
    entry.loading=true;this.paintPatch(entry);
    try{
      const result=await this.readPatch(this.row,entry.index,entry.next);
      if(this.disposed)return;
      if(!entry.next)entry.context=result.context;
      entry.text+=result.text;entry.next=result.next;entry.loaded=true;entry.available=result.available;entry.error=null;entry.missing=false;
      entry.diff=new ChatTurnDiff(entry.text,entry.next===null?entry.context:null);
    }catch(error){if(!this.disposed){entry.error=error.message;entry.missing=error.code==='offline_patch_missing';}}
    finally{entry.loading=false;if(!this.disposed)this.paintPatch(entry);}
  }
  closeMenu(focus=false){
    if(!this.menu)return;
    const {panel,toggle}=this.menu;this.menu=null;panel.remove();toggle.setAttribute('aria-expanded','false');
    if(focus)toggle.focus({preventScroll:true});
  }
  fileOptions(entry){
    const root=this.node('div','chat-diff-options');
    const toggle=this.iconButton('<path d="M5 12h.01M12 12h.01M19 12h.01" stroke-width="3.5"/>',()=>{
      if(this.menu?.entry===entry)return this.closeMenu(true);
      this.closeMenu();
      const panel=this.node('div','chat-diff-menu');
      this.menu={entry,panel,toggle,root};toggle.setAttribute('aria-expanded','true');
      const add=(name,action,disabled=false)=>{
        const button=this.button(BridgeI18n.t(name),()=>{this.closeMenu(true);action(button);});
        button.disabled=disabled;panel.append(button);
      };
      if(entry.diff.complete&&!entry.fileRows)add(entry.diff.deleted?'查看删除前的文件':'查看完整文件',()=>this.showFile(entry),entry.busy);
      if(!entry.fileRows&&entry.diff.parts.some(p=>p.top||p.bottom))add('收起未修改的行',()=>{
        for(const part of entry.diff.parts)if(part.count)part.top=part.bottom=0;
        this.paintPatch(entry);
      },entry.busy);
      add('复制差异文本',button=>{
        // Clipboard implementations temporarily replace the target's text.
        // Keep the menu icon intact and announce success only after the copy.
        const feedback=message=>{
          const status=this.node('span','chat-diff-copied',message);
          status.setAttribute('role','status');root.append(status);
          setTimeout(()=>status.remove(),2500);
        };
        window.BridgeClipboard?.copyWithFeedback(()=>entry.text,button,feedback);
      },entry.next!==null);
      root.append(panel);panel.querySelector('button:enabled')?.focus({preventScroll:true});
    },BridgeI18n.t('文件选项'));
    toggle.setAttribute('aria-expanded','false');root.append(toggle);
    root.addEventListener('keydown',event=>{
      if(event.key==='Tab')setTimeout(()=>{
        if(this.menu?.root===root&&!root.contains(document.activeElement))this.closeMenu();
      },0);
    });
    return root;
  }
  async contextAction(entry,action,control,part){
    if(this.disposed||entry.busy)return;
    entry.busy=true;entry.contextError=null;
    entry.content.setAttribute('aria-busy','true');
    if(control){control.textContent=BridgeI18n.t('正在读取…');control.disabled=true;}
    const read=offset=>{
      if(this.disposed)throw Error('已关闭');
      return this.readPatch(this.row,entry.index,offset,1);
    };
    try{await action(read);}
    catch(error){
      if(part){
        part.error=error.message;
        if(error.code==='offline_patch_missing')part.missing=control.dataset.direction;
      }else entry.contextError=error.message;
    }
    finally{
      entry.busy=false;entry.content.removeAttribute('aria-busy');
      if(!this.disposed)this.paintPatch(entry);
    }
  }
  showFile(entry,more=false){
    this.contextAction(entry,async read=>{
      const start=more?entry.fileRows.length:0;
      const rows=await entry.diff.file(start,Math.min(start+200,entry.diff.length),read);
      if(!more)entry.diffScroll=this.body.scrollTop;
      entry.fileRows=more?entry.fileRows.concat(rows):rows;
    },more?entry.content.querySelector('.chat-review-actions button'):null);
  }
  gapBar(entry,part,index){
    const bar=this.node('div','chat-diff-gap');
    const remaining=part.count-part.top-part.bottom,amount=Math.min(20,remaining);
    const expand=(up,label)=>{
      const direction=up?'up':'down';
      if(part.missing===direction)return;
      const button=this.button(BridgeI18n.t(label).replace('{n}',String(amount)),()=>{
        this.contextAction(entry,async read=>{
          const start=up?part.count-part.bottom-amount:part.top;
          await entry.diff.load(part,start,start+amount,read);
          if(up)part.bottom+=amount;else part.top+=amount;
          part.error=part.missing=null;
        },button,part);
      });
      button.className='plain';button.dataset.direction=direction;
      bar.append(button);
    };
    if(index===0)expand(true,'展开上方 {n} 行');
    else if(index===entry.diff.parts.length-1)expand(false,'展开下方 {n} 行');
    else if(remaining<=20)expand(false,'展开中间 {n} 行');
    else{expand(false,'向下展开 {n} 行');expand(true,'向上展开 {n} 行');}
    if(part.error)bar.append(this.node('span','chat-diff-note',BridgeI18n.t(part.error)));
    return bar;
  }
  paintLines(entry,rows){
    if(!rows.length)return;
    const code=this.node('div','chat-diff-lines'),records=[];
    code.classList.toggle('is-unlocated',!rows.some(r=>r.old||r.current));
    code.classList.toggle('is-file',!!entry.fileRows);
    const digits=String(rows.reduce((n,r)=>Math.max(n,r.old||0,r.current||0),0)).length;
    code.style.setProperty('--number-width',(digits+1.5)+'ch');
    for(const record of rows){
      const {source,type,old,current,prefix}=record;
      const row=this.node('div','chat-diff-line '+type);
      for(const number of entry.fileRows?[current]:[old,current]){
        const cell=this.node('span','chat-diff-number',number?String(number):'');
        cell.setAttribute('aria-hidden','true');row.append(cell);
      }
      const text=this.node('code','',source);
      if(!entry.fileRows)row.append(this.node('span','chat-diff-sign',prefix));
      row.append(text);code.append(row);records.push({source,type,node:text});
    }
    entry.content.append(code);
    this.highlightPatch(code,records,entry.file.path);
  }
  paintPatch(entry){
    const {content,diff}=entry,top=this.body.scrollTop;
    if(this.menu?.entry===entry)this.closeMenu();
    const horizontal=Array.from(content.querySelectorAll('.chat-diff-lines'),block=>block.scrollLeft);
    const tools=this.node('div','chat-diff-tools');
    if(entry.text&&!entry.options)entry.options=this.fileOptions(entry);
    const base=entry.path.firstElementChild;
    if(entry.path.textContent!==entry.file.path||base.scrollWidth>base.clientWidth){
      const path=this.node('div','chat-diff-full-path');path.textContent=entry.file.path;tools.append(path);
    }
    if(entry.fileRows){
      const back=this.button(BridgeI18n.t('返回差异'),()=>{
        if(entry.busy)return;
        entry.fileRows=null;entry.contextError=null;this.paintPatch(entry);this.body.scrollTop=entry.diffScroll;
      });
      back.className='plain chat-diff-back';tools.append(back);
    }
    content.replaceChildren(tools);
    if(entry.options)content.prepend(entry.options);
    if(entry.fileRows){
      this.paintLines(entry,entry.fileRows);
    }else if(entry.text){
      let rows=[];
      diff.parts.forEach((part,i)=>{
        if(part.rows){rows=rows.concat(part.rows);return;}
        if(part.count)rows=rows.concat(diff.lines(part,0,part.top));
        if(part.divider||part.count>part.top+part.bottom){
          this.paintLines(entry,rows);rows=[];
          content.append(part.divider?this.node('div','chat-diff-divider','⋯'):this.gapBar(entry,part,i));
        }
        if(part.count)rows=rows.concat(diff.lines(part,part.count-part.bottom,part.count));
      });
      this.paintLines(entry,rows);
    }else if(entry.loaded&&!entry.available)content.append(this.node('p','chat-review-state',BridgeI18n.t('此记录未保存补丁')));
    const actions=this.node('div','chat-review-actions');
    if(entry.error)actions.append(this.node('span','error',BridgeI18n.t(entry.error)));
    if(entry.contextError)tools.after(this.node('p','chat-diff-note',BridgeI18n.t(entry.contextError)));
    if(entry.fileRows&&entry.fileRows.length<diff.length)actions.append(this.button(BridgeI18n.t('加载更多'),()=>this.showFile(entry,true)));
    if(entry.next!==null&&!entry.missing){
      const more=this.button(BridgeI18n.t(entry.loading?'正在读取…':entry.error?'重试':entry.loaded?'加载后续补丁':'读取补丁'),()=>this.loadPatch(entry));more.disabled=entry.loading;actions.append(more);
    }
    if(actions.childElementCount)content.append(actions);
    content.querySelectorAll('.chat-diff-lines').forEach((block,i)=>{block.scrollLeft=horizontal[i]||0;});
    this.body.scrollTop=top;
  }
  highlightPatch(container,records,path){
    const syntax=window.BridgeCodeSyntax,language=syntax?.languageFor(path.split('.').pop());
    if(!language||!syntax.eligible(records.map(row=>row.source).join('\n')))return;
    const highlight=()=>{
      if(this.disposed||!container.isConnected)return;
      // Tokenize each side independently so a removed multiline string/comment
      // cannot leak its syntax state into the added version.
      for(const removed of [true,false]){
        const rows=records.filter(row=>row.type!=='meta'&&row.type!==(removed?'added':'removed'));
        const targets=rows.map(row=>removed&&row.type==='context'?null:row.node);
        for(const node of targets)node?.replaceChildren();
        let index=0;
        const append=(tokens,classes=[])=>{
          for(const token of Array.isArray(tokens)?tokens:[tokens]){
            if(typeof token!=='string'){append(token.content,[...classes,['token',token.type,...[].concat(token.alias||[])].join(' ')]);continue;}
            const parts=token.split('\n');
            parts.forEach((part,i)=>{
              if(i)index++;
              let parent=targets[index];if(!parent||!part)return;
              for(const cls of classes){const span=this.node('span',cls);parent.append(span);parent=span;}
              parent.append(document.createTextNode(part));
            });
          }
        };
        append(syntax.tokenize(rows.map(row=>row.source).join('\n'),language));
      }
    };
    if(window.Prism)highlight();
    else window.BridgeFeatures?.load('syntax').then(highlight).catch(()=>{});
  }
  async loadAgent(){
    this.body.replaceChildren(this.node('p','chat-review-state',BridgeI18n.t('正在读取任务记录…')));
    try{
      const result=await this.readAgent(this.agent.id,this.controller.signal);if(this.disposed)return;
      this.body.replaceChildren();
      const labels={inProgress:'运行中',completed:'已完成',interrupted:'已停止',failed:'失败'};
      const state=labels[result.turns?.at(-1)?.status]||'状态未知';
      const summary=this.node('div','chat-review-agent-summary');
      summary.append(window.BridgeProcessIcons.agentSymbol(this.agent),this.node('strong','',this.agent.name),this.node('span','chat-agent-status',BridgeI18n.t('最近记录')+' '+BridgeI18n.t(state)));this.body.append(summary);
      for(const turn of result.turns||[])for(const message of turn.messages||[]){
        const text=message.output||message.text||'';if(!text)continue;
        const main=['user','assistant'].includes(message.role),node=this.node(main?'section':'details',main?'chat-review-agent-message':'activity');
        node.append(this.node(main?'small':'summary','',BridgeI18n.t(main?message.role==='user'?'任务输入':'回复':message.title||message.kind||'工具记录')));
        const body=this.node(main?'div':'pre',main?'message-body':'activity-body');
        if(main)renderMarkdown(body,text,[],()=>'');else body.textContent=text;
        node.append(body);this.body.append(node);
      }
      if(!result.turns?.length)this.body.append(this.node('p','chat-review-state',BridgeI18n.t('任务尚未写入聊天记录。')));
    }catch(error){if(!this.disposed)this.body.replaceChildren(this.node('p','error',BridgeI18n.t(error.message)),this.button(BridgeI18n.t('重试'),()=>this.loadAgent()));}
  }
  dispose(){this.disposed=true;this.controller.abort();}
}
