'use strict';

// A read-only view of native turn evidence. No workspace or Git endpoint is used.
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
    tab.body.addEventListener('keydown',event=>{if(event.key==='Escape'){event.stopPropagation();workbench.close(tab.id);}});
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
      const entry={card,content,file,index,text:'',next:0};this.files.set(index,entry);
      card.addEventListener('toggle',()=>{if(card.open&&entry.next===0&&!entry.loaded)this.loadPatch(entry);});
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
      entry.text+=result.text;entry.next=result.next;entry.loaded=true;entry.available=result.available;entry.error=null;entry.missing=false;
    }catch(error){if(!this.disposed){entry.error=error.message;entry.missing=error.code==='offline_patch_missing';}}
    finally{entry.loading=false;if(!this.disposed)this.paintPatch(entry);}
  }
  paintPatch(entry){
    const {content}=entry,states=[...content.querySelectorAll('.chat-diff-hunk')].map(node=>node.open),top=this.body.scrollTop;
    content.replaceChildren();
    content.append(this.node('div','chat-diff-full-path',entry.file.path));
    if(entry.text){
      const chunks=entry.text.split(/(?=^@@ )/m);
      chunks.forEach((chunk,index)=>{
        const hunk=this.node('details','chat-diff-hunk'),lines=chunk.split('\n');hunk.open=states[index]??true;
        const header=lines[0].startsWith('@@')?lines.shift():'';
        const heading=this.node('summary','chat-diff-hunk-heading',header&&header!=='@@ @@'?header:BridgeI18n.t('补丁'));
        const code=this.node('div','chat-diff-lines');
        let old=0,current=0;const match=heading.textContent.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)/);if(match){old=Number(match[1]);current=Number(match[2]);}
        const headers=/^(diff --git |index |--- |\+\+\+ |new file mode |deleted file mode |rename (from|to) )/;
        const inHunk=!!match||header==='@@ @@';
        const patch=inHunk||lines.some(line=>line.startsWith('+')||line.startsWith('-'))&&lines.every(line=>!line||/^[ +\-\\]/.test(line)||headers.test(line));
        const records=[];
        code.classList.toggle('is-unlocated',!match);
        if(lines.at(-1)==='')lines.pop();
        for(const line of lines){
          const meta=(!inHunk&&headers.test(line))||line.startsWith('\\ No newline');
          const type=meta?'meta':patch&&line.startsWith('+')?'added':patch&&line.startsWith('-')?'removed':patch&&!line.startsWith(' ')?'meta':'context';
          const prefix=patch&&!meta&&/^[ +\-]/.test(line)?line[0]:'',source=prefix?line.slice(1):line;
          const row=this.node('div','chat-diff-line '+type);
          const a=this.node('span','chat-diff-number',old&&['removed','context'].includes(type)?String(old++):'');
          const b=this.node('span','chat-diff-number',current&&['added','context'].includes(type)?String(current++):'');
          a.setAttribute('aria-hidden','true');b.setAttribute('aria-hidden','true');
          const text=this.node('code','',source);
          row.append(a,b,this.node('span','chat-diff-sign',prefix),text);code.append(row);
          records.push({type,source,node:text});
        }
        hunk.append(heading,code);animateChatDisclosure(hunk);content.append(hunk);
        this.highlightPatch(code,records,entry.file.path);
      });
    }else if(entry.loaded&&!entry.available)content.append(this.node('p','chat-review-state',BridgeI18n.t('此记录未保存补丁')));
    const actions=this.node('div','chat-review-actions');
    if(entry.error){actions.append(this.node('span','error',BridgeI18n.t(entry.error)));}
    if(entry.next!==null&&!entry.missing){
      const more=this.button(BridgeI18n.t(entry.loading?'正在读取…':entry.error?'重试':entry.loaded?'加载后续补丁':'读取补丁'),()=>this.loadPatch(entry));more.disabled=entry.loading;actions.append(more);
    }
    if(entry.text){const copy=this.button(BridgeI18n.t('复制补丁'),()=>window.BridgeClipboard?.copy(()=>entry.text,copy));copy.disabled=entry.next!==null;actions.append(copy);}
    content.append(actions);this.body.scrollTop=top;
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
      summary.append(this.node('strong','',this.agent.name),this.node('span','chat-agent-status',BridgeI18n.t('最近记录')+' '+BridgeI18n.t(state)));this.body.append(summary);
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
