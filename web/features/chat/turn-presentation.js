'use strict';

function chatProcessIcon(kind){
  const controls={wrap:'M4 6h16M4 11h12a4 4 0 0 1 0 8h-4m3-3-3 3 3 3M4 16h3',chevron:'m9 5 7 7-7 7'};
  if(!Object.hasOwn(controls,kind))return window.BridgeProcessIcons.create(kind);
  const svg=window.BridgeProcessIcons.create('process');svg.removeAttribute('data-process-icon');
  svg.querySelector('path').setAttribute('d',controls[kind]);return svg;
}
function chatActivityIconKind(row,provider='codex'){
  return ChatActivityIcons.classify(row,provider);
}
function chatActivityParts(text,meta){
  const length=meta.activityInputLength,offset=meta.activityOutputOffset;
  if(!Number.isSafeInteger(length)||!Number.isSafeInteger(offset)||length<0||offset<length)return {body:text};
  // Protocol offsets count Unicode characters, not JavaScript UTF-16 units.
  const chars=Array.from(text);return {input:chars.slice(0,length).join(''),output:chars.slice(offset).join('')};
}
function renderChatActivityBody(node,text,meta,readFull,presentationRoot=node){
  const parts=chatActivityParts(text,meta),split=parts.input!==undefined;
  if(node.__split!==split){node.replaceChildren();node.__split=split;}
  const sections=split?[...(meta.activityInputLength>0?[['input',meta.kind==='commandExecution'?'命令':'输入']]:[]),['output','输出']]:[['body','内容']];
  for(const card of node.querySelectorAll('.chat-activity-card'))if(!sections.some(([key])=>key===card.dataset.part))card.remove();
  for(const [key,label] of sections){
    let card=node.querySelector('[data-part="'+key+'"]');
    if(!card){
      card=document.createElement(split?'details':'section');card.className='chat-activity-card';card.dataset.part=key;
      const preferences=window.BridgeChatCustomization?.preferences(presentationRoot);
      if(split){card.open=key==='input'?preferences?.inputOpen!==false:preferences?.outputOpen!==false;}
      const head=document.createElement(split?'summary':'div');head.className='chat-activity-card-head';
      const title=document.createElement('span');title.textContent=BridgeI18n.t(label);head.append(title);
      if(split)head.prepend(chatProcessIcon('chevron'));
      const wrap=document.createElement('button');wrap.type='button';wrap.className='plain chat-process-action';wrap.append(chatProcessIcon('wrap'));
      const paintWrap=()=>{const on=card.dataset.wrap!=='false';wrap.setAttribute('aria-label',BridgeI18n.t(on?'取消自动换行':'自动换行'));wrap.title=wrap.getAttribute('aria-label');wrap.setAttribute('aria-pressed',String(on));};
      card.dataset.wrap=String(preferences?.codeWrap!==false);paintWrap();wrap.onclick=event=>{event.preventDefault();card.dataset.wrap=String(card.dataset.wrap==='false');paintWrap();};
      const copy=document.createElement('button');copy.type='button';copy.className='plain code-copy chat-process-action chat-process-copy';copy.textContent=BridgeI18n.t(key==='input'&&meta.kind==='commandExecution'?'复制命令':key==='output'?'复制输出':'复制内容');copy.setAttribute('aria-label',copy.textContent);copy.title=copy.textContent;
      copy.onclick=event=>{event.preventDefault();window.BridgeClipboard?.copyWithFeedback(()=>node.__readPart(key),copy,()=>{copy.dataset.copied='true';clearTimeout(copy.__feedback);copy.__feedback=setTimeout(()=>delete copy.dataset.copied,2500);});};
      head.append(wrap,copy);
      const pre=document.createElement('pre');pre.className='activity-body';card.append(head,pre);node.append(card);
      if(split)animateChatDisclosure(card);
    }
    const pre=card.querySelector('.activity-body');if(pre.textContent!==parts[key])pre.textContent=parts[key];
  }
  node.__readPart=async key=>chatActivityParts(await readFull(),meta)[key]||'';
}
function chainChatProcessScroll(body){
  const handoff=(event,delta)=>{
    if(!delta||body.scrollHeight<=body.clientHeight)return;
    body.__chatScrolled=true;
    if(!event.cancelable)return;
    const innerRoom=Math.max(0,delta<0?body.scrollTop:body.scrollHeight-body.clientHeight-body.scrollTop);
    if(Math.abs(delta)<=innerRoom)return;
    for(let parent=body.parentElement;parent;parent=parent.parentElement){
      if(!/^(auto|scroll)$/.test(getComputedStyle(parent).overflowY))continue;
      const room=delta<0?parent.scrollTop:parent.scrollHeight-parent.clientHeight-parent.scrollTop;
      if(room<=0)continue;
      event.preventDefault();body.scrollTop+=Math.sign(delta)*innerRoom;parent.scrollTop+=delta-Math.sign(delta)*innerRoom;return;
    }
  };
  body.addEventListener('wheel',event=>{if(Math.abs(event.deltaX)>Math.abs(event.deltaY))return;handoff(event,event.deltaY*(event.deltaMode===1?16:event.deltaMode===2?body.clientHeight:1));},{passive:false});
  let touch=null;
  body.addEventListener('touchstart',event=>{touch=event.touches.length===1?{x:event.touches[0].clientX,y:event.touches[0].clientY}:null;},{passive:true});
  body.addEventListener('touchmove',event=>{
    if(!touch||event.touches.length!==1)return;
    const next=event.touches[0],dy=touch.y-next.clientY,dx=touch.x-next.clientX;touch={x:next.clientX,y:next.clientY};
    if(Math.abs(dy)>Math.abs(dx)&&document.getSelection()?.isCollapsed!==false)handoff(event,dy);
  },{passive:false});
  body.addEventListener('touchend',()=>{touch=null;},{passive:true});
}

function chatSetDisclosure(details,open){
  details.__disclosureTarget=open;details.__disclosureAnimation?.cancel();
  if(open)details.__loadActivityBody?.();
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
  details.addEventListener('toggle',()=>{
    if(!details.__disclosureAnimation&&details.__chatAutoOpen!==undefined&&details.open!==details.__chatAutoOpen)details.__chatChooseOpen?.(details.open);
  });
  details.querySelector('summary')?.addEventListener('click',event=>{
    if(event.defaultPrevented||event.target.closest('button,a'))return;
    const open=!(details.__disclosureAnimation?details.__disclosureTarget:details.open);
    event.preventDefault();details.__chatChooseOpen?.(open);chatSetDisclosure(details,open);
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
    const button=document.createElement(onAgent?'button':'span');if(onAgent)button.type='button';button.className='chat-agent-link';
    const dot=chatProcessIcon('agent');dot.classList.add('chat-agent-symbol');
    const identity=agent.id||agent.threadId||agent.name;let hash=0;for(const char of identity)hash=(hash*31+char.codePointAt(0))>>>0;
    const shapes=['M12 3 21 12 12 21 3 12zM12 7l5 5-5 5-5-5z','M7 3h10l5 9-5 9H7l-5-9zM7 3l5 9-5 9m10-18-5 9 5 9M2 12h20','M4 4h16v16H4zM4 4l16 16M20 4 4 20M12 4v16M4 12h16','M12 2 22 18H2zM12 8l6 10M12 8 6 18M2 18l10-4 10 4'];
    dot.querySelector('path').setAttribute('d',shapes[hash%shapes.length]);
    const name=document.createElement('span');name.className='chat-agent-name';name.textContent=agent.name.split('/').filter(Boolean).at(-1)||agent.name;
    const status=document.createElement('span');status.className='chat-agent-status';status.textContent=chatAgentLabel(row.agentEvent,agent);
    button.dataset.state=row.agentEvent.event==='observed'?agent.status:row.agentEvent.event;
    button.append(dot,name,status);if(onAgent)button.onclick=()=>onAgent(agent,row);node.append(button);
  }
  return node;
}

// Shared presentation only. Controllers retain native reads, write authority,
// request identity and attachment URLs; a row never invents those capabilities.
function createChatMessagePresentation(row,{open=false,agentName='',provider='codex',onProcess,onAgent,onFile,toolImages=false}={}){
  if(row.kind==='syncProcessPage'){
    const node=renderChatProcessPager(row,onProcess);node.__chatMessage=row;return {node,complete:true};
  }
  if(row.agentEvent)return {node:renderChatAgentEvent(row,onAgent),complete:true};
  if(row.kind==='contextCompaction'){
    const node=document.createElement('p');node.className='chat-compaction timeline-row';node.__chatMessage=row;
    node.append(chatProcessIcon('compact'),BridgeI18n.t(row.title||'上下文已自动压缩'));return {node,complete:true};
  }
  const activity=chatActivityKind(row)==='reasoning'||row.role==='activity'||row.role==='fileChanges'||!!row.fileSummary;
  toolImages=activity&&toolImages;
  const node=document.createElement(activity&&!toolImages?'details':'div');node.__chatMessage=row;
  node.className=toolImages?'tool-images timeline-row':activity?'activity timeline-row':'message timeline-row '+row.role;
  const content=toolImages?document.createElement('details'):node;
  if(toolImages){content.className='activity';node.append(content);}
  const heading=document.createElement(activity?'summary':'span');heading.className=activity?'':'who';
  heading.textContent=activity?chatActivityLabel(row):chatMessageHeading(row,agentName);content.append(heading);
  if(activity&&!row.fileSummary)renderChatActivityLabel(heading,row,provider);
  if(row.fileSummary){
    renderChatFileSummary(content,row,onFile);content.open=!!open;animateChatDisclosure(content);
    return {node,content,activity,complete:true};
  }
  const body=document.createElement('div');body.className=activity?'chat-activity-detail':'message-body';
  return {node,content,body,activity,toolImages};
}
function setChatMessageAction(bar,{className,label,onClick,disabled=false}){
  let button=bar.querySelector('.'+className);
  if(!button){button=document.createElement('button');button.type='button';button.className='plain '+className;bar.insertBefore(button,bar.querySelector('.message-time'));}
  button.textContent=BridgeI18n.t(label);button.disabled=disabled;button.onclick=onClick;return button;
}
function renderChatMessageActions(node,row,{readText,onQuote,actions=[]}){
  const bar=document.createElement('div');bar.className='message-actions';
  const copy=setChatMessageAction(bar,{className:'message-copy',label:'复制',onClick:()=>window.BridgeMessageUI?.copy(readText,copy)});
  if(['user','assistant'].includes(row.role))setChatMessageAction(bar,{className:'message-quote',label:'引用',onClick:onQuote||(()=>node.dispatchEvent(new CustomEvent('bridge-compose-quote',{bubbles:true,detail:{getText:readText,source:row.key}})))});
  if(window.BridgeReadAloud?.reply(row))setChatMessageAction(bar,{className:'message-speak',label:'朗读',onClick:()=>window.BridgeReadAloud.read(node,row,readText)});
  for(const action of actions)setChatMessageAction(bar,action);
  renderChatMessageTime(bar,row.timestamp);node.append(bar);window.BridgeMessageUI?.label(node);return bar;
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
function applyChatStepDefaults(group){
  const control=group.__chatTurnControl;
  if(!control||group.__prose)return;
  const choices=control.__chatDetailChoices??=new Map(),mode=control.__chatDefaults.details;
  const visible=control.__chatOpen&&!group.__region.inert;
  for(const node of group.__body.children){
    const details=node.matches('details.activity')?node:node.querySelector('details.activity');
    if(!details)continue;
    const key=node.dataset.key;
    details.__chatChooseOpen=open=>choices.set(key,open);
    if(details.__disclosureAnimation)continue;
    const active=/^(?:in_?progress|running|active|executing)$/i.test(node.__chatMessage?.status);
    const open=choices.get(key)??(mode==='open'||mode==='active'&&active);
    // Do not eagerly fetch bodies below a closed parent. Manual disclosures
    // stay mounted, including their individual input/output and scroll state.
    if(control.__chatRetained)continue;
    details.__chatAutoOpen=open&&(!node.hidden&&visible||details.open);
    if(details.open===details.__chatAutoOpen)continue;
    const selected=document.getSelection();
    if(!open&&(!selected?.isCollapsed&&details.contains(selected?.anchorNode)||details.matches(':focus-within')||details.querySelector('[data-copied=true]')))continue;
    if(open)details.__loadActivityBody?.();
    details.open=details.__chatAutoOpen;
  }
}
function groupChatProcessNodes(container,nodes,{compact}){
  const groups=container.__chatGroups||new Map(),next=new Map(),result=[];
  // A changed first row creates a new group. Restore its children's offsets
  // only after that group is attached; detached layouts clamp them to zero.
  const previous=new Map([...container.querySelectorAll('[data-key]')].map(node=>[node.dataset.key,node]));
  // Retained nodes already own their open and scroll state. Reapplying it
  // writes thousands of attributes during live updates on long conversations.
  container.__chatPendingReading=new Map();
  for(const node of nodes){
    const old=previous.get(node.dataset.key);
    if(old&&old!==node)container.__chatPendingReading.set(node,captureChatActivityState(old));
  }
  // Read the old inner windows together. Measuring between insertions forces
  // a fresh layout for every process group on a long, partially loaded turn.
  const windows=new Map(),restore=[];
  for(const group of groups.values()){
    if(group.__prose)continue;
    const body=group.__body,top=body.scrollTop,left=body.scrollLeft;
    const anchor=body.scrollHeight>body.clientHeight?captureChatScrollAnchor(body,body):null;
    windows.set(body,{top,left,anchor});
  }
  let run=[];
  const flush=(prose=false)=>{
    if(!run.length)return;
    const key='process-group:'+run[0].dataset.key;
    let group=groups.get(key)||run.map(node=>node.__chatProcessGroup).find(value=>value&&value.__prose===prose&&![...next.values()].includes(value));
    // Commentary has one persistent message and no nested disclosure. Avoid
    // forcing layout for every prior paragraph while streaming the next one.
    if(prose&&group?.__prose&&group.__compact===compact&&group.__body.firstChild===run[0]&&
       group.__chatTurnControl===run[0].__chatTurnControl&&group.__turnStatus===group.__chatTurnControl?.__chatTurn?.status){
      next.set(key,group);result.push(group);run=[];return;
    }
    if(!group){
      group=document.createElement('div');group.className='chat-process-group';group.dataset.key=key;
      const inner=document.createElement('div');inner.className='chat-process-group-inner';
      const toggle=document.createElement('button');toggle.type='button';toggle.className='chat-process-group-toggle';
      const region=document.createElement('div');region.className='chat-process-group-region';
      const body=document.createElement('div');body.className='chat-process-group-body';region.append(body);inner.append(toggle,region);group.append(inner);
      chainChatProcessScroll(body);
      Object.assign(group,{__body:body,__toggle:toggle,__region:region,__open:true});
      group.__preferredOpen=()=>{
        const owner=group.__chatTurnControl;
        return owner?.__chatGroupChoices?.get(group.__choiceKey)??group.__manual??owner?.__chatDefaults.group??true;
      };
      group.__applyDefaults=()=>{
        const open=group.__preferredOpen();
        if(open!==group.__open){group.__open=open;group.__paint();}
        applyChatStepDefaults(group);
      };
      toggle.onclick=()=>{
        const owner=group.__chatTurnControl;
        if(owner)(owner.__chatGroupChoices??=new Map()).set(group.__choiceKey,!group.__open);
        else group.__manual=!group.__open;
        group.__applyDefaults();
        owner?.__chatPaintClock?.();
      };
    }
    group.dataset.key=key;group.__prose=prose;
    if(group.__compact&&!compact)group.__compactScroll=windows.get(group.__body)?.top||0;
    const resized=group.__compact!==compact;group.__compact=compact;
    group.__paint=()=>{
      const open=!group.__compact||group.__prose||group.__count<2||group.__open;
      group.classList.toggle('is-wide',!group.__compact);group.classList.toggle('is-closed',!open);
      group.__toggle.setAttribute('aria-expanded',String(open));group.__region.inert=!open;
      const text=group.__label=BridgeI18n.t('思考与执行')+' '+group.__count;
      if(group.__toggle.lastElementChild?.textContent!==text){
        const label=document.createElement('span');label.textContent=text;group.__toggle.replaceChildren(chatProcessIcon('process'),label);
      }
    };
    group.__count=run.filter(node=>!node.hidden&&node.__chatMessage?.kind!=='syncProcessPage').length;
    group.classList.toggle('is-prose',prose);group.classList.toggle('is-single',group.__count<2);
    group.__toggle.hidden=prose||group.__count<2;
    const closed=run.some(node=>node.classList.contains('chat-process-collapsed'));
    const control=run.find(node=>node.__chatTurnControl)?.__chatTurnControl;
    // Keep the original anchor when older steps are prepended. Only the
    // choice, never a cached body or cursor, follows a re-created group.
    group.__choiceKey??=key;
    group.__chatTurnControl=control;
    group.__open=group.__preferredOpen();
    for(const node of run){
      node.__chatProcessGroup=group;
      if(node.hasAttribute('aria-hidden')){
        node.classList.remove('chat-process-collapsed');node.inert=false;node.removeAttribute('aria-hidden');
      }
    }
    const body=group.__body,reading=windows.get(body);
    if(body.childElementCount!==run.length||run.some((node,i)=>body.children[i]!==node)){
      syncChatMessageNodes(body,run);
      if(reading&&!resized)restore.push({body,...reading,step:reading.anchor&&run.find(node=>node.dataset.key===reading.anchor.key)});
    }
    group.__paint();setChatProcessVisibility([group],control?.__chatOpen??!closed);
    if(resized&&compact&&reading)restore.push({body,top:group.__compactScroll||0,left:reading.left});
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
  flush();
  // Settle inner anchors before the timeline restores its outer viewport.
  for(const item of restore){
    const {body,step,anchor}=item;
    if(step&&!step.hidden)item.top=body.scrollTop+step.getBoundingClientRect().top-body.getBoundingClientRect().top-anchor.offset;
  }
  for(const {body,top,left} of restore){body.scrollTop=top;body.scrollLeft=left;}
  container.__chatGroups=next;return result;
}
