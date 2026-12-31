'use strict';

class AgentsPanel {
  constructor(workbench,session,tab){Object.assign(this,{workbench,session,tab});this.node=(...a)=>workbench.node(...a);this.button=(...a)=>workbench.button(...a);this.windowState={};
    const client=session.provider||'codex',provider=ClientIdentity.family(client),host=session.host||'local';
    this.unlisten=window.BridgeUpdates?.listen({kind:'agents',provider,host,id:session.id,
      entry:provider==='codex'?(host.startsWith('codex:')?host:''):(client===provider?'':client)},()=>this.load(),{
      active:()=>!this.disposed&&this.workbench.isVisible(session,tab),
    });
    this.load();
  }
  url(id=''){return this.session.provider?ClientIdentity.path(this.session.provider,'tasks',this.session.id,id?{id}:{}):'/api/sessions/'+this.session.id+'/subagents?host='+encodeURIComponent(this.session.host)+(id?'&id='+encodeURIComponent(id):'');}
  async load(){
    this.controller?.abort();const controller=this.controller=new AbortController();
    if(!this.list){
      const head=this.node('div','wb-tool-head');
      this.title=this.node('strong','','子智能体');this.count=this.node('span');
      head.append(this.title,this.count,this.button('↻',()=>this.load(),'刷新'));
      this.status=this.node('p','wb-status','');this.status.setAttribute('role','status');this.list=this.node('div','wb-agents-list');
      this.tab.body.append(head,this.status,this.list);
    }
    try{
      const result=await this.workbench.request(this.url(),undefined,controller.signal);if(controller.signal.aborted)return;
      if(Array.isArray(result.tasks)){this.renderTasks(result.tasks);if(this.selectedTask)return await this.readTaskDetail();return;}
      this.count.textContent=' · '+result.agents.length;
      this.status.textContent=result.limited?BridgeI18n.t('当前聊天派生的任务 · 已保存记录')+BridgeI18n.t(' · 显示前 128 项'):'';
      const stamp=JSON.stringify(result);if(stamp!==this.stamp){
        this.stamp=stamp;const scroll=this.list.scrollTop;this.list.replaceChildren();
        const children=new Map();for(const agent of result.agents){if(!children.has(agent.parentId))children.set(agent.parentId,[]);children.get(agent.parentId).push(agent);}
        const draw=(parent,depth)=>{for(const agent of children.get(parent)||[]){
          const name=agent.nickname||agent.title||agent.id.slice(0,8);
          const row=this.workbench.raw(this.button('',()=>this.show(agent),[name,agent.title!==name?agent.title:''].filter(Boolean).join(' · ')));
          row.className='wb-agent-card';row.style.paddingLeft=(12+Math.min(depth,6)*16)+'px';row.dataset.agent=agent.id;
          const identity=this.node('span','wb-agent-identity');
          identity.append(this.workbench.raw(this.node('strong','',name)));
          if(agent.title&&agent.title!==name)identity.append(this.workbench.raw(this.node('small','',agent.title)));
          row.append(window.BridgeProcessIcons.agentSymbol(agent),identity,this.node('small','',agent.archived?'已归档':'已保存'));
          this.list.append(row);draw(agent.id,depth+1);
        }};draw(this.session.id,0);
        if(!result.agents.length)this.list.append(this.node('p','wb-empty',BridgeI18n.t('此聊天还没有已保存的子智能体任务。')));this.list.scrollTop=scroll;
      }
      if(this.selected)return await this.readDetail();
    }catch(e){if(!controller.signal.aborted){this.status.textContent=BridgeI18n.t(e.message);return false;}}
  }
  taskStatusLabel(status){
    const labels={running:'运行中',stopping:'正在停止',completed:'已完成',resultPending:'等待交付结果',failed:'失败',cancelled:'已取消',killed:'已停止',idle:'空闲',unknown:'状态未知'};
    return BridgeI18n.t(labels[status]||'状态未知');
  }
  renderTasks(tasks){
    this.title.textContent=BridgeI18n.t('后台任务');this.title.dataset.i18n='后台任务';this.count.textContent=' · '+tasks.length;
    this.status.textContent='';const stamp=JSON.stringify([tasks,BridgeI18n.language()]);if(stamp===this.stamp)return;this.stamp=stamp;
    const scroll=this.list.scrollTop;this.list.replaceChildren();
    for(const task of tasks){
      const expandable=task.expandable===true||task.kind==='swarm';
      const row=this.node('div','wb-agent-card'+(expandable?' wb-task-expandable':''));row.dataset.task=task.id;
      if(task.kind==='subagent')row.append(window.BridgeProcessIcons.agentSymbol(task));
      else if(task.kind==='swarm')row.append(window.BridgeProcessIcons.create('agent'));
      else row.className+=' wb-background-task';
      const title=this.workbench.raw(this.node('strong','',task.title||task.id));
      const meta=this.node('small','wb-task-state',[this.taskStatusLabel(task.status),task.kind==='swarm'?BridgeI18n.t('协作面板'):''].filter(Boolean).join(' · '));
      meta.dataset.state=task.status;
      const subtitle=task.subtitle?this.workbench.raw(this.node('small','wb-task-subtitle',task.subtitle)):null;
      const content=expandable?this.button('',()=>this.showTask(task)):this.node('div');
      content.className=expandable?'wb-task-trigger':'wb-task-summary';
      content.append(title,meta,...(subtitle?[subtitle]:[]));row.append(content);
      if(task.cancellable&&this.workbench.stopTask){const stop=this.button(BridgeI18n.t('停止此任务'),async()=>{
        if(this.stopping||this.disposed)return;this.stopping=true;stop.disabled=true;
        try{const result=await this.workbench.stopTask(this.session,task.id);if(result)this.workbench.notify(BridgeI18n.t('已提交停止请求'));}
        finally{this.stopping=false;this.stamp=null;if(!this.disposed)this.load();}
      });row.append(stop);}this.list.append(row);
    }
    if(!tasks.length)this.list.append(this.node('p','wb-empty',BridgeI18n.t('当前会话没有后台任务。')));this.list.scrollTop=scroll;
  }
  showTask(task){
    this.window?.destroy();this.detailController?.abort();this.selected=null;this.selectedTask=task;this.detailStamp=null;
    this.detail=this.node('div','wb-agent-detail');this.detail.textContent=BridgeI18n.t('正在读取任务记录…');
    this.window=new FloatingPanel({host:this.tab.body,content:this.detail,title:task.title||task.id,state:this.windowState,node:this.node,button:this.button,close:()=>{this.detailController?.abort();this.selectedTask=null;this.window=null;}});
    this.readTaskDetail();
  }
  async readTaskDetail(){
    this.detailController?.abort();const controller=this.detailController=new AbortController(),task=this.selectedTask;
    if(!task)return;
    try{
      const result=await this.workbench.request(this.url(task.id),undefined,controller.signal);if(controller.signal.aborted)return;
      const stamp=JSON.stringify([result,BridgeI18n.language()]);if(stamp===this.detailStamp)return;this.detailStamp=stamp;
      const scroll=this.detail.scrollTop,follow=this.detail.scrollHeight-this.detail.clientHeight-scroll<60;this.detail.replaceChildren();
      const summary=result.task||task,detail=result.detail||{},kind=detail.kind||summary.kind;
      if(kind==='subagent')this.appendAgentStatus(task,this.taskStatusLabel(summary.status));
      else this.detail.append(this.node('p','wb-status',this.taskStatusLabel(summary.status)));
      if(detail.truncated)this.detail.append(this.node('p','wb-status',BridgeI18n.t('内容较长，仅展示最新部分。')));
      const hasText=typeof detail.text==='string'&&detail.text.length>0;
      const hasEntries=Array.isArray(detail.entries)&&detail.entries.length>0;
      if(hasText){
        if(kind==='swarm'||kind==='subagent'){
          const overview=this.workbench.raw(this.node('div','wb-task-overview'));
          if(typeof renderMarkdown==='function')renderMarkdown(overview,detail.text,[],()=>'');
          else overview.textContent=detail.text;
          this.detail.append(overview);
        }else this.detail.append(this.workbench.raw(this.node('pre','wb-task-log',detail.text)));
      }
      if(hasEntries){
        for(const entry of detail.entries){
          const body=this.node('div','wb-agent-message');
          const stampText=entry.time||(typeof entry.timestamp==='number'&&Number.isFinite(entry.timestamp)?new Date(entry.timestamp).toLocaleString(typeof BridgeI18n==='undefined'?'zh-CN':BridgeI18n.locale()):entry.timestamp||'');
          const header=[entry.seq!=null?'#'+entry.seq:'',entry.agent||entry.sender||entry.role||'',entry.kind||'',stampText].filter(Boolean).join(' · ');
          if(header)body.append(this.workbench.raw(this.node('small','',header)));
          const content=String(entry.text??entry.message??entry.content??'');
          if(content){
            const text=this.workbench.raw(this.node('div','message-body'));
            if(typeof renderMarkdown==='function')renderMarkdown(text,content,[],()=>'');else text.textContent=content;
            body.append(text);
            const actions=this.node('div','message-actions'),copy=this.button(BridgeI18n.t('复制'),()=>window.BridgeClipboard?.copy(()=>content,copy));copy.className='plain message-copy';
            actions.append(copy);body.append(actions);
          }
          this.detail.append(body);
        }
      }else if(!hasText){
        this.detail.append(this.node('p','wb-empty',BridgeI18n.t('暂无可展示的任务详情。')));
      }
      this.detail.scrollTop=follow?this.detail.scrollHeight:scroll;
    }catch(e){if(!controller.signal.aborted){this.detail.textContent=BridgeI18n.t(e.message);return false;}}
  }
  appendAgentStatus(agent,label){
    const status=this.node('div','wb-agent-state');
    status.append(window.BridgeProcessIcons.agentSymbol(agent),this.node('span','',label));
    this.detail.append(status);
  }
  show(agent){
    this.window?.destroy();this.detailController?.abort();this.selectedTask=null;this.selected=agent;this.detailStamp=null;
    this.detail=this.node('div','wb-agent-detail');this.detail.textContent=BridgeI18n.t('正在读取任务记录…');
    this.window=new FloatingPanel({host:this.tab.body,content:this.detail,title:agent.nickname||agent.title,state:this.windowState,node:this.node,button:this.button,close:()=>{this.detailController?.abort();this.selected=null;this.window=null;}});this.readDetail();
  }
  async readDetail(){
    this.detailController?.abort();const controller=this.detailController=new AbortController(),agent=this.selected;
    try{
      const result=await this.workbench.request(this.url(agent.id),undefined,controller.signal);if(controller.signal.aborted)return;
      const stamp=JSON.stringify(result);if(stamp===this.detailStamp)return;this.detailStamp=stamp;
      const scroll=this.detail.scrollTop,follow=this.detail.scrollHeight-this.detail.clientHeight-scroll<60;this.detail.replaceChildren();
      const latest=result.turns.at(-1),labels={inProgress:BridgeI18n.t('最近记录：运行中（非实时确认）'),completed:BridgeI18n.t('最近记录：已完成'),interrupted:BridgeI18n.t('最近记录：已中断'),failed:BridgeI18n.t('最近记录：失败')};
      this.appendAgentStatus(agent,labels[latest?.status]||BridgeI18n.t('尚无任务状态记录'));
      const meta=[agent.role,agent.path,agent.id.slice(0,8)].filter(Boolean);
      if(meta.length)this.detail.append(this.workbench.raw(this.node('small','wb-agent-meta',meta.join(' / '))));
      if(!result.historyComplete)this.detail.append(this.node('p','wb-status',BridgeI18n.t('仅展示最近 10 轮记录。')));
      for(const turn of result.turns)for(const message of turn.messages){
        const body=this.node('div','wb-agent-message');
        if(message.role==='assistant'||message.role==='user'){
          body.append(this.node('small','',message.role==='user'?BridgeI18n.t('任务输入'):BridgeI18n.t('回复')));const text=this.node('div','message-body');renderMarkdown(text,message.text||'',[],()=> '');body.append(text);
          const actions=this.node('div','message-actions'),copy=this.button(BridgeI18n.t('复制'),()=>window.BridgeClipboard?.copy(()=>message.text||'',copy));copy.className='plain message-copy';
          const quote=this.button(BridgeI18n.t('引用'),()=>{if(this.selected===agent&&this.workbench.current===this.session)this.workbench.quoteMessage?.(message.text||'','agent:'+agent.id+':'+turn.id+':'+message.id,{id:this.session.id,host:this.session.host,provider:this.session.provider||'codex'});});quote.className='plain message-quote';quote.disabled=!this.workbench.quoteMessage;
          actions.append(copy,quote);renderChatMessageTime(actions,message.timestamp);body.append(actions);
        }else{
          const details=this.node('details');details.append(this.node('summary','',message.name||message.kind||BridgeI18n.t('工具记录')),this.node('pre','',message.output||message.text||''));body.append(details);
        }
        this.detail.append(body);
      }
      if(!result.turns.length)this.detail.append(this.node('p','wb-empty',BridgeI18n.t('任务尚未写入聊天记录。')));
      this.detail.scrollTop=follow?this.detail.scrollHeight:scroll;
    }catch(e){if(!controller.signal.aborted){this.detail.textContent=BridgeI18n.t(e.message);return false;}}
  }
  dispose(){this.disposed=true;this.unlisten?.();this.controller?.abort();this.detailController?.abort();this.window?.destroy();}
}
