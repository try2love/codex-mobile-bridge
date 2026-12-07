'use strict';

// A read-only view of native turn evidence. No workspace or Git endpoint is used.
class ChatTurnReview {
  constructor(workbench,session,tab,{row,readPatch,agent,readAgent}){
    Object.assign(this,{workbench,session,tab,row,readPatch,agent,readAgent});
    this.node=(...args)=>workbench.node(...args);this.button=(...args)=>workbench.button(...args);
    this.controller=new AbortController();this.files=new Map();
    const head=this.node('div','chat-review-head');
    head.append(this.node('strong','',BridgeI18n.t(agent?'子智能体':'本轮文件变更')));
    const info=this.button('ⓘ',()=>chatInfo(agent?'状态来自原生事件或最近保存的任务记录，不代表实时心跳。查看详情不会启动或接管任务。':row.fileSummary.basis==='recorded'?'补丁来自这一轮原生记录，可能包含多次修改的累计结果。不会读取当前工作区差异。':'补丁来自这一轮原生变更，不会读取当前工作区差异。'),BridgeI18n.t('关于此记录'));
    info.className='plain chat-review-icon';head.append(info);
    if(!agent){
      const collapse=this.button('⇤',()=>{for(const value of this.files.values())chatSetDisclosure(value.card,false);},BridgeI18n.t('收起所有文件'));collapse.className='plain chat-review-icon';head.append(collapse);
    }
    const close=this.button('×',()=>workbench.close(tab.id),BridgeI18n.t('关闭'));close.className='plain chat-review-icon';head.append(close);
    this.body=this.node('div','chat-review-body');tab.body.append(head,this.body);
    tab.body.addEventListener('keydown',event=>{if(event.key==='Escape'){event.stopPropagation();workbench.close(tab.id);}});
    if(agent)this.loadAgent();else this.renderFiles();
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
      entry.text+=result.text;entry.next=result.next;entry.loaded=true;entry.available=result.available;entry.error=null;
    }catch(error){if(!this.disposed)entry.error=error.message;}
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
        const heading=this.node('summary','chat-diff-hunk-heading',lines[0].startsWith('@@')?lines.shift():BridgeI18n.t('补丁'));
        const code=this.node('div','chat-diff-lines');
        let old=0,current=0;const match=heading.textContent.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)/);if(match){old=Number(match[1]);current=Number(match[2]);}
        for(const line of lines){
          const type=line.startsWith('+')&&!line.startsWith('+++')?'added':line.startsWith('-')&&!line.startsWith('---')?'removed':line.startsWith(' ')?'context':'meta';
          const row=this.node('div','chat-diff-line '+type);
          const a=this.node('span','chat-diff-number',old&&['removed','context'].includes(type)?String(old++):'');
          const b=this.node('span','chat-diff-number',current&&['added','context'].includes(type)?String(current++):'');
          a.setAttribute('aria-hidden','true');b.setAttribute('aria-hidden','true');
          row.append(a,b,this.node('code','',line||' '));code.append(row);
        }
        hunk.append(heading,code);animateChatDisclosure(hunk);content.append(hunk);
      });
    }else if(entry.loaded&&!entry.available)content.append(this.node('p','chat-review-state',BridgeI18n.t('此记录未保存补丁')));
    const actions=this.node('div','chat-review-actions');
    if(entry.error){actions.append(this.node('span','error',BridgeI18n.t(entry.error)));}
    if(entry.next!==null){
      const more=this.button(BridgeI18n.t(entry.loading?'正在读取…':entry.error?'重试':entry.loaded?'加载后续补丁':'读取补丁'),()=>this.loadPatch(entry));more.disabled=entry.loading;actions.append(more);
    }
    if(entry.text){const copy=this.button(BridgeI18n.t('复制补丁'),()=>window.BridgeClipboard?.copy(()=>entry.text,copy));copy.disabled=entry.next!==null;actions.append(copy);}
    content.append(actions);this.body.scrollTop=top;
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
