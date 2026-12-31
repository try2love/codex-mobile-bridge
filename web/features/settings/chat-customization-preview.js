'use strict';

// A local rehearsal, rendered with the same timeline as a real chat. It has no
// session identity, transport, history cache or connection to the real composer.
class ChatCustomizationPreview {
  constructor({surface,node,button,layout}){
    Object.assign(this,{surface,node,button,layout});this.state='completed';this.started=Date.now()-46000;
    this.viewport=node('div','chat-preview-timeline');this.messages=node('div','chat-preview-messages');
    const older=button('加载更多',()=>{}),newer=button('回到最新',()=>{});older.hidden=newer.hidden=true;
    this.viewport.append(older,this.messages,newer);
    this.tabs=node('div','chat-preview-tabs');this.tools=node('div','chat-preview-tools');
    this.tools.hidden=true;
    this.workspace=button('工作区',()=>{this.tools.hidden=!this.tools.hidden;});this.workspace.replaceChildren(BridgeUIIcons.create('workspace'));
    this.workspace.className='wb-workspace-entry';this.workspace.setAttribute('aria-label',BridgeI18n.t('工作区'));
    this.tabs.append(node('strong','','聊天'),this.workspace);
    this.composer=node('form','chat-preview-composer');
    this.input=node('textarea');this.input.rows=2;this.input.placeholder=BridgeI18n.t('输入消息');this.input.setAttribute('aria-label',BridgeI18n.t('示例消息'));
    this.send=button('发送',()=>{});this.send.type='submit';this.send.classList.add('primary');
    this.composer.append(this.input,this.send);
    this.composer.onsubmit=event=>{event.preventDefault();if(this.state==='inProgress'){this.setState('interrupted');return;}if(!this.input.value.trim())return;this.prompt=this.input.value.trim();this.input.value='';this.started=Date.now();this.setState('inProgress');};
    surface.append(this.tabs,this.tools,this.viewport,this.composer);
    this.timeline=new ChatTimeline({url:()=>'',request:()=>Promise.reject(Error('Preview has no transport')),renderText:renderMarkdown,
      elements:{viewport:this.viewport,container:this.messages,older,newer},active:()=>true,
      onAction:(action,row)=>{this.input.value=action==='fork'?BridgeI18n.t('继续检查无障碍体验。'):row.text;this.input.focus();},
      onFile:(_path,row,index)=>this.review(row,index),onAgent:agent=>this.agent(agent)});
    this.timeline.compactLayout=()=>this.layout()==='narrow';this.timeline.sequence=1;this.timeline.following=false;
    this.quote=async event=>{event.stopPropagation();this.input.value='> '+await event.detail.getText()+'\n\n';this.input.focus();};
    surface.addEventListener('bridge-compose-quote',this.quote);
    this.paint();
  }
  rows(){
    const t=text=>BridgeI18n.t(text),running=['inProgress','needsInput','needsApproval'].includes(this.state);
    const failed=this.state==='failed',stopped=failed||this.state==='interrupted';
    const command='npm test -- --runInBand',output=failed?'FAIL  tests/chat-layout.test.js\nTimeout':running?'RUNS  tests/chat-layout.test.js':'PASS  tests/chat-layout.test.js\n  ✓ preserves the reading position\n  ✓ keeps the draft when changing tabs\n\nTests:  12 passed, 12 total';
    const common={turnId:'layout-preview',turnStatus:running?'inProgress':this.state,turnStartedAt:this.started,turnCompletedAt:running?null:this.started+46000,timestamp:new Date(this.started).toISOString(),version:this.state};
    const rows=[
      {key:'preview-user',role:'user',text:this.prompt||t('请优化移动端会话布局，并检查文件变更和子智能体状态。'),editable:true},
      {key:'preview-reasoning',role:'activity',kind:'reasoning',text:t('保留用户输入和阅读位置，让窄屏和宽屏分别使用适合的布局。')},
      {key:'preview-command',role:'activity',kind:'commandExecution',status:running?'inProgress':this.state,text:command+'\n\n'+output,activityInputLength:command.length,activityOutputOffset:command.length+2},
      {key:'preview-commentary',role:'assistant',phase:'commentary',text:t('接下来检查横屏切换时的阅读位置。')},
      {key:'preview-agent',role:'activity',text:'',agentEvent:{event:'observed',agents:[{id:'layout-preview-reviewer',name:'reviewer',status:running?'running':this.state==='completed'?'completed':'interrupted'}]}},
      {key:'preview-answer',role:'assistant',phase:'final_answer',model:'GPT',effort:'medium',forkable:true,text:running?t('正在核对窄屏布局和键盘操作。'):this.state==='interrupted'?t('运行已停止，可以继续修改并发送消息。'):t('已完成布局调整。\n\n- 输入与操作按钮分别排列。\n- 运行过程可以独立展开。\n- 文件变更和子智能体状态可直接查看。')},
      {key:'preview-files',role:'fileChanges',fileSummary:{count:2,added:14,removed:3,basis:'net',files:[{path:'src/chat-layout.css',added:10,removed:2},{path:'tests/chat-layout.test.js',added:4,removed:1}]}},
      {key:'preview-next',role:'user',turnId:'layout-preview-next',turnStatus:'completed',text:t('再检查一下宽屏上的显示效果。'),editable:false}
    ];
    if(failed)rows.push({key:'preview-error',role:'error',text:t('测试超时，请检查运行日志。')});
    return rows.filter(row=>!((running||stopped)&&['preview-files','preview-next'].includes(row.key)||failed&&row.key==='preview-answer')).map((row,index)=>({...common,...row,order:index}));
  }
  paint(){
    const timeline=this.timeline,top=this.viewport.scrollTop,rows=this.rows();
    this.closePanel();this.messages.replaceChildren();timeline.rows.clear();timeline.nodes.clear();timeline.details.clear();
    // A new sample state uses the selected defaults. Reusing detached groups
    // would restore their old detail state over the freshly rendered controls.
    delete this.messages.__chatGroups;delete this.messages.__chatControls;delete this.messages.__chatPendingReading;
    timeline.compact=timeline.compactLayout();timeline.meta={latestUserTurnId:'layout-preview',status:this.state==='inProgress'?'active':'idle'};
    for(const row of rows){
      timeline.rows.set(row.key,{row});
      if(row.role==='activity')timeline.details.set(row.key,{version:row.version,text:row.text,next:null,activityInputLength:row.activityInputLength,activityOutputOffset:row.activityOutputOffset});
      const element=timeline.renderRow(row);element.dataset.key=row.key;timeline.nodes.set(row.key,{node:element});
    }
    syncChatMessageNodes(this.messages,chatNodesWithTurnCompletions(this.messages,rows.map(row=>timeline.nodes.get(row.key).node),rows,timeline.foldOptions(false)));
    timeline.refreshActions();this.requestCard();this.viewport.scrollTop=top;this.send.textContent=BridgeI18n.t(this.state==='inProgress'?'停止':'发送');this.refresh();
  }
  setState(state){this.state=state;this.paint();this.onState?.(state);}
  previewFolding(phase,key){
    if(this.state!==phase)this.setState(phase);
    const turn=this.messages.querySelector('.chat-turn-completion');
    if(!turn)return;
    const group=this.messages.querySelector('.chat-process-group:not(.is-prose)');
    const target=phase==='completed'&&this.layout()==='wide'&&turn.__chatOpen&&key!=='processDefault'&&group?group:turn;
    // Measure in normal flow so a pinned clock doesn't obscure the preview.
    const position=turn.style.position;turn.style.position='static';
    const top=target.getBoundingClientRect().top-this.viewport.getBoundingClientRect().top;
    turn.style.position=position;
    this.viewport.scrollTop+=top-12;
    // The sample can be within the normal follow-latest threshold. Keep the
    // selected tier in view through the resize caused by opening its details.
    this.timeline.following=false;
    this.timeline.restore(null,false);
  }
  refresh(){
    const p=BridgeChatCustomization.preferences(this.surface);
    const compact=this.layout()==='narrow';
    if(this.timeline.compact!==compact){this.paint();return;}
    this.tabs.dataset.pinned=String(p.workspaceMode==='pinned');
    const labels={files:'文件',terminal:'终端',git:'Git',sideChat:'侧边聊天',agents:'子智能体'};
    this.tools.replaceChildren(...p.toolOrder.map(id=>{const b=this.button(labels[id],()=>this.tool(id));b.dataset.workspaceTool=id;b.prepend(BridgeUIIcons.create(id));return b;}));
  }
  requestCard(){
    if(!['needsInput','needsApproval'].includes(this.state))return;
    const question=this.state==='needsInput',card=this.node('section','approval');
    ChatApprovalUI.heading(card,question?'问题':'允许运行此命令？',question);
    if(question)card.append(ChatApprovalUI.question({id:'sample-choice',question:BridgeI18n.t('优先检查哪一种布局？'),options:[{label:BridgeI18n.t('窄屏')},{label:BridgeI18n.t('宽屏')}]}));
    else card.append(this.node('pre','','npm test -- --runInBand'));
    const actions=this.node('div','actions'),no=this.button(question?'跳过':'拒绝',()=>this.setState('interrupted')),yes=this.button(question?'发送':'本次允许',()=>this.setState('completed'));
    no.className='secondary';yes.className='primary';actions.append(no,yes);card.append(actions);this.messages.append(card);
  }
  tool(id){
    if(id==='agents'){this.agent({name:'reviewer',status:'completed'});return;}
    if(id==='files'||id==='git'){this.review(this.rows().find(row=>row.fileSummary)||{fileSummary:{count:1,added:2,removed:1,basis:'net',files:[{path:'src/chat-layout.css',added:2,removed:1}]}},0);return;}
    const title=id==='terminal'?'终端':'侧边聊天',panel=this.panelBody(title),head=this.node('header','chat-preview-panel-head');
    head.append(BridgeUIIcons.create(id),this.node('strong','',title),this.button('关闭',()=>this.closePanel()));panel.append(head);
    if(id==='terminal')panel.append(this.node('pre','chat-preview-terminal','$ npm test\nPASS tests/chat-layout.test.js\n12 tests passed\n$ '));
    else{const body=this.node('div','message-body');renderMarkdown(body,BridgeI18n.t('已检查布局、键盘操作和阅读位置，未发现阻塞问题。'));panel.append(body);}
  }
  closePanel(){this.reviewView?.dispose();this.reviewView=null;this.panel?.remove();this.panel=null;}
  panelBody(title){
    this.closePanel();const panel=this.node('section','chat-preview-panel');panel.setAttribute('aria-label',BridgeI18n.t(title));
    this.surface.append(panel);this.panel=panel;return panel;
  }
  review(row,index){
    if(!row)return;const body=this.panelBody('本轮文件变更'),self=this;
    // The sample's wrap control never writes the real diff preference.
    class PreviewReview extends ChatTurnReview{setWrap(value){this.wrapped=value;this.paintWrap();}}
    this.reviewView=new PreviewReview({node:this.node,button:this.button,chat:this.surface,close:()=>{this.closePanel();this.viewport.focus();}},null,{body,id:'preview-diff'},
      {row,readPatch:async(_row,fileIndex)=>({available:true,next:null,text:fileIndex===1?'@@ -1,2 +1,5 @@\n-test("layout", () => {});\n+test("layout", () => {\n+  expect(view.width).toBe(390);\n+  expect(draft.value).toBe("Hello");\n+});\n':'@@ -1,4 +1,5 @@\n .chat {\n-  gap: 16px;\n+  gap: var(--message-gap);\n+  min-width: 0;\n }\n'})});
    this.reviewView.select(index);
  }
  agent(agent){
    const body=this.panelBody('子智能体'),head=this.node('header','chat-preview-panel-head');
    head.append(window.BridgeProcessIcons.agentSymbol(agent),this.node('strong','',agent.name),this.button('关闭',()=>this.closePanel()));
    const message=this.node('div','message-body');renderMarkdown(message,BridgeI18n.t('已检查布局、键盘操作和阅读位置，未发现阻塞问题。'));
    body.append(head,this.node('p','',this.state==='inProgress'?'运行中':'已完成'),message);
  }
  dispose(){this.closePanel();this.timeline.dispose();this.surface.removeEventListener('bridge-compose-quote',this.quote);}
}
