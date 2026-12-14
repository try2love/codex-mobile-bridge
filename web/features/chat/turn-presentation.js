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
    if(!event.cancelable||!delta||body.scrollHeight<=body.clientHeight)return;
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
  for(const action of actions)setChatMessageAction(bar,action);
  renderChatMessageTime(bar,row.timestamp);node.append(bar);window.BridgeMessageUI?.label(node);return bar;
}
function setChatProcessVisibility(nodes,open){
  const targets=new Set(nodes.map(node=>node.__chatProcessGroup||node));
  for(const node of targets){
    if(node.__chatVisible===open)continue;
    if(!open&&node.contains(document.activeElement))node.__chatTurnControl?.focus({preventScroll:true});
    node.__chatVisible=open;
    node.classList.toggle('chat-process-collapsed',!open);
    // Keep expanded tools mounted and their scroll offsets intact.
    node.inert=!open;
    node.setAttribute('aria-hidden',String(!open));
  }
}
function groupChatProcessNodes(container,nodes,{compact}){
  const groups=container.__chatGroups||new Map(),next=new Map(),result=[],usedGroups=new Set();
  const previous=new Map();
  if(container.__chatGroups){
    for(const child of container.children||[]){
      if(child.dataset?.key!==undefined)previous.set(child.dataset.key,child);
      if(child.__body)for(const sub of child.__body.children||[])if(sub.dataset?.key!==undefined)previous.set(sub.dataset.key,sub);
    }
  }
  if(!previous.size&&container.querySelectorAll){
    for(const node of container.querySelectorAll('[data-key]'))previous.set(node.dataset.key,node);
  }
  // Capture activity state only for replaced nodes or open disclosures before any DOM writes.
  const pendingReading=new Map();
  for(const node of nodes){
    const prior=previous.get(node.dataset.key);
    if(!prior)continue;
    if(prior===node){
      if(prior.classList?.contains('message'))continue;
      const details=prior.tagName==='DETAILS'?prior:prior.querySelector?.('details.activity');
      if(!details||!details.open)continue;
    }
    const state=captureChatActivityState(prior);
    if(state&&(prior!==node||state.open||state.activities))pendingReading.set(node,state);
  }
  container.__chatPendingReading=pendingReading;

  // Phase 1 (Collect runs + READ ONLY): read scroll offsets across all existing groups before mutating DOM.
  const planned=[];
  let run=[];
  const collect=(prose=false)=>{
    if(!run.length)return;
    const key='process-group:'+run[0].dataset.key;
    let group=groups.get(key)||run.map(node=>node.__chatProcessGroup).find(value=>value&&value.__prose===prose&&!usedGroups.has(value));
    let top=0,left=0,compactScroll;
    if(group){
      usedGroups.add(group);
      const closed=group.classList.contains('is-closed')||group.classList.contains('chat-process-collapsed');
      const customHeight=!group.__compact&&!prose&&!group.classList.contains('is-single')&&window.BridgeChatCustomization?.preferences(container)?.processHeight>0;
      if(!closed&&(group.__compact||customHeight)){top=group.__body.scrollTop;left=group.__body.scrollLeft;}
      if(group.__compact&&!compact)compactScroll=closed?group.__body.scrollTop:top;
    }
    planned.push({key,prose,run,group,top,left,compactScroll});
    run=[];
  };
  for(const node of nodes){
    const row=node.__chatMessage;
    if(row&&chatTurnProcessRow(row)){
      // Commentary is readable prose between action groups, never an extra
      // nested task. A partial history window must not group across turns.
      if(row.role==='assistant'&&row.phase==='commentary'){collect();run.push(node);collect(true);}
      else{if(run.length&&run[0].__chatMessage.turnId!==row.turnId)collect();run.push(node);}
    }else{collect();planned.push({passthrough:node});}
  }
  collect();

  // Phase 2 (WRITE ONLY): apply classes, group bodies, and visibility without interleaved layout reads.
  for(const item of planned){
    if(item.passthrough){result.push(item.passthrough);continue;}
    const {key,prose,run,top,left,compactScroll}=item;
    let {group}=item;
    if(!group){
      group=document.createElement('div');group.className='chat-process-group';group.dataset.key=key;
      const inner=document.createElement('div');inner.className='chat-process-group-inner';
      const toggle=document.createElement('button');toggle.type='button';toggle.className='chat-process-group-toggle';
      const region=document.createElement('div');region.className='chat-process-group-region';
      const body=document.createElement('div');body.className='chat-process-group-body';region.append(body);inner.append(toggle,region);group.append(inner);
      chainChatProcessScroll(body);
      Object.assign(group,{__body:body,__toggle:toggle,__region:region,__open:true});
      group.__setOpen=open=>{group.__open=open;group.__paint();};
      group.__paint=()=>{
        const open=!group.__compact||group.__prose||group.__count<2||group.__open;
        const paintState=group.__compact+'|'+open;
        if(group.__paintState!==paintState){
          group.__paintState=paintState;
          group.classList.toggle('is-wide',!group.__compact);group.classList.toggle('is-closed',!open);
          group.__toggle.setAttribute('aria-expanded',String(open));group.__region.inert=!open;
        }
        const paintLang=typeof BridgeI18n?.language==='function'?BridgeI18n.language():'zh-CN';
        const labelKey=paintLang+'|'+group.__count;
        if(group.__paintLabelKey!==labelKey){
          group.__paintLabelKey=labelKey;
          const label=document.createElement('span');label.textContent=(typeof BridgeI18n==='undefined'?'思考与执行':BridgeI18n.t('思考与执行'))+' '+group.__count;
          group.__toggle.replaceChildren(chatProcessIcon('process'),label);
        }
      };
      toggle.onclick=()=>group.__setOpen(!group.__open);
    }
    group.dataset.key=key;group.__prose=prose;
    if(compactScroll!==undefined)group.__compactScroll=compactScroll;
    const resized=group.__compact!==compact;group.__compact=compact;
    group.__count=run.filter(node=>!node.hidden&&node.__chatMessage?.kind!=='syncProcessPage').length;
    if(group.classList.contains?.('is-prose')!==prose)group.classList.toggle('is-prose',prose);
    const single=group.__count<2;
    if(group.classList.contains?.('is-single')!==single)group.classList.toggle('is-single',single);
    if(group.__toggle.hidden!==(prose||single))group.__toggle.hidden=prose||single;
    const closed=run.some(node=>node.classList.contains('chat-process-collapsed'));
    const control=run.find(node=>node.__chatTurnControl)?.__chatTurnControl;
    const status=control?.__chatTurn?.status;
    // Only initialize at the completion boundary or for a newly loaded group.
    // Routine history refreshes must retain independent manual group choices.
    if(status==='completed'&&!control.__chatRetained&&(group.__turnStatus!==status||group.__chatTurnControl!==control))group.__open=control.__chatGroupOpen??(window.BridgeChatCustomization?.preferences(container)?.expandProcessGroups===true);
    group.__turnStatus=status;
    for(const node of run){
      if(node.__chatProcessGroup!==group){
        node.__chatProcessGroup=group;
        if(node.classList.contains('chat-process-collapsed'))node.classList.remove('chat-process-collapsed');
        if(node.inert)node.inert=false;
        if(node.hasAttribute?.('aria-hidden'))node.removeAttribute('aria-hidden');
        delete node.__chatVisible;
      }
    }
    group.__chatTurnControl=control;
    // Apply toggles, body sync, and visibility in one write pass.
    syncChatMessageNodes(group.__body,run);
    if(top||left){group.__body.scrollTop=top;group.__body.scrollLeft=left;}
    group.__paint();
    if(resized&&compact&&group.__compactScroll!==undefined)group.__body.scrollTop=group.__compactScroll||0;
    setChatProcessVisibility([group],control?.__chatOpen??!closed);
    next.set(key,group);result.push(group);
  }
  container.__chatGroups=next;return result;
}
