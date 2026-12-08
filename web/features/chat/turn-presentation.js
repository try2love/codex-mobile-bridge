'use strict';

function chatSetDisclosure(details,open){
  details.__disclosureTarget=open;details.__disclosureAnimation?.cancel();
  const from=details.getBoundingClientRect().height;
  details.open=true;
  const to=open?details.scrollHeight:details.querySelector('summary').getBoundingClientRect().height;
  if(!details.animate||matchMedia('(prefers-reduced-motion: reduce)').matches){details.open=open;return;}
  details.style.overflow='hidden';
  const animation=details.animate([{height:from+'px'},{height:to+'px'}],{duration:200,easing:'ease-out'});
  details.__disclosureAnimation=animation;
  animation.onfinish=()=>{if(details.__disclosureAnimation===animation){details.open=open;details.style.overflow='';details.__disclosureAnimation=null;}};
}
function animateChatDisclosure(details){
  details.querySelector('summary')?.addEventListener('click',event=>{
    if(event.defaultPrevented||event.target.closest('button,a'))return;
    event.preventDefault();chatSetDisclosure(details,!(details.__disclosureAnimation?details.__disclosureTarget:details.open));
  });
}

function chatFilename(node,path){
  const full=String(path),name=/^(?:[\\/]|[A-Za-z]:[\\/])/.test(full)?full.split(/[\\/]/).at(-1):full;
  const slash=Math.max(name.lastIndexOf('/'),name.lastIndexOf('\\')),dot=name.lastIndexOf('.');
  const suffix=dot>slash+1?name.slice(dot):'',stem=suffix?name.slice(0,dot):name;
  const base=document.createElement('span');base.className='chat-filename-base';base.textContent=stem;
  const extension=document.createElement('span');extension.className='chat-filename-extension';extension.textContent=suffix;
  node.classList.add('chat-filename');node.title=full;node.replaceChildren(base,extension);
}
function chatInfo(text){
  const dialog=document.createElement('dialog');dialog.className='chat-review-info';
  const body=document.createElement('p');body.textContent=BridgeI18n.t(text);
  const close=document.createElement('button');close.type='button';close.textContent=BridgeI18n.t('关闭');close.onclick=()=>dialog.close();
  dialog.append(body,close);dialog.addEventListener('close',()=>dialog.remove());document.body.append(dialog);dialog.showModal();
}
function chatAgentLabel(event,agent){
  const label={started:'已启动',completed:'已完成',interrupted:'已停止',interacted:'协作记录'}[event.event]||
    {pendingInit:'等待启动',running:'运行中',completed:'已完成',errored:'失败',shutdown:'已停止',notFound:'状态未知'}[agent.status]||'状态未知';
  return BridgeI18n.t(label);
}
function renderChatAgentEvent(row,onAgent){
  const node=document.createElement('div');node.className='chat-agent-event timeline-row';node.__chatMessage=row;
  for(const agent of row.agentEvent.agents){
    const button=document.createElement('button');button.type='button';button.className='chat-agent-link';
    const dot=document.createElement('span');dot.className='chat-agent-dot';dot.setAttribute('aria-hidden','true');
    const name=document.createElement('span');name.className='chat-agent-name';name.textContent=agent.name.split('/').filter(Boolean).at(-1)||agent.name;
    const status=document.createElement('span');status.className='chat-agent-status';status.textContent=chatAgentLabel(row.agentEvent,agent);
    button.dataset.state=row.agentEvent.event==='observed'?agent.status:row.agentEvent.event;
    button.append(dot,name,status);button.onclick=()=>onAgent?.(agent,row);node.append(button);
  }
  return node;
}
function setChatProcessVisibility(nodes,open){
  const targets=new Set(nodes.map(node=>node.__chatProcessGroup||node));
  for(const node of targets){
    if(!open&&node.contains(document.activeElement))node.__chatTurnControl?.focus({preventScroll:true});
    node.classList.toggle('chat-process-collapsed',!open);
    // Keep expanded tools mounted and their scroll offsets intact.
    node.inert=!open;
    node.setAttribute('aria-hidden',String(!open));
  }
}
function groupChatProcessNodes(container,nodes,{compact}){
  const groups=container.__chatGroups||new Map(),next=new Map(),result=[];
  // A changed first row creates a new group. Restore its children's offsets
  // only after that group is attached; detached layouts clamp them to zero.
  const previous=new Map([...container.querySelectorAll('[data-key]')].map(node=>[node.dataset.key,node]));
  container.__chatPendingReading=new Map(nodes.filter(node=>previous.has(node.dataset.key)).map(node=>[node,captureChatActivityState(previous.get(node.dataset.key))]));
  let run=[];
  const flush=(prose=false)=>{
    if(!run.length)return;
    const key='process-group:'+run[0].dataset.key;
    let group=groups.get(key)||run.map(node=>node.__chatProcessGroup).find(value=>value&&value.__prose===prose&&![...next.values()].includes(value));
    if(!group){
      group=document.createElement('div');group.className='chat-process-group';group.dataset.key=key;
      const inner=document.createElement('div');inner.className='chat-process-group-inner';
      const toggle=document.createElement('button');toggle.type='button';toggle.className='chat-process-group-toggle';
      const region=document.createElement('div');region.className='chat-process-group-region';
      const body=document.createElement('div');body.className='chat-process-group-body';region.append(body);inner.append(toggle,region);group.append(inner);
      Object.assign(group,{__body:body,__toggle:toggle,__region:region,__open:true});
      toggle.onclick=()=>{group.__open=!group.__open;group.__paint();};
    }
    group.dataset.key=key;group.__prose=prose;
    if(group.__compact&&!compact)group.__compactScroll=group.__body.scrollTop;
    const resized=group.__compact!==compact;group.__compact=compact;
    group.__paint=()=>{
      const open=!group.__compact||group.__prose||group.__count<2||group.__open;
      group.classList.toggle('is-wide',!group.__compact);group.classList.toggle('is-closed',!open);
      group.__toggle.setAttribute('aria-expanded',String(open));group.__region.inert=!open;
      group.__toggle.textContent=BridgeI18n.t('思考与执行')+' '+group.__count;
    };
    group.__count=run.filter(node=>!node.hidden&&node.__chatMessage?.kind!=='syncProcessPage').length;
    group.classList.toggle('is-prose',prose);group.classList.toggle('is-single',group.__count<2);
    group.__toggle.hidden=prose||group.__count<2;
    const closed=run.some(node=>node.classList.contains('chat-process-collapsed'));
    const control=run.find(node=>node.__chatTurnControl)?.__chatTurnControl;
    for(const node of run){node.__chatProcessGroup=group;node.classList.remove('chat-process-collapsed');node.inert=false;node.removeAttribute('aria-hidden');}
    group.__chatTurnControl=control;
    const top=group.__body.scrollTop,left=group.__body.scrollLeft;
    syncChatMessageNodes(group.__body,run);group.__body.scrollTop=top;group.__body.scrollLeft=left;
    group.__paint();if(resized&&compact)group.__body.scrollTop=group.__compactScroll||0;setChatProcessVisibility([group],control?.__chatOpen??!closed);
    next.set(key,group);result.push(group);run=[];
  };
  for(const node of nodes){
    const row=node.__chatMessage;
    if(row&&chatTurnProcessRow(row)){
      // Commentary is readable prose between action groups, never an extra
      // nested task. A partial history window must not group across turns.
      if(row.role==='assistant'&&row.phase==='commentary'){flush();run.push(node);flush(true);}
      else{if(run.length&&run[0].__chatMessage.turnId!==row.turnId)flush();run.push(node);}
    }else{flush();result.push(node);}
  }
  flush();container.__chatGroups=next;return result;
}
