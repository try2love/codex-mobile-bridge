'use strict';
// Native clocks are epoch milliseconds or ISO instants with an explicit zone.
// Missing historical evidence stays missing; never substitute receipt/wall time.
function chatMessageDate(value){
  if(typeof value==='number'&&Number.isFinite(value)&&value>0)return new Date(value);
  if(typeof value==='string'&&/^\d{4}-\d\d-\d\dT.*(?:Z|[+-]\d\d:\d\d)$/.test(value))return new Date(value);
  return null;
}
function chatListTime(value){
  const date=chatMessageDate(value);if(!date||!Number.isFinite(date.getTime()))return '';
  const pad=n=>String(n).padStart(2,'0');
  return pad(date.getHours())+':'+pad(date.getMinutes())+' '+pad(date.getMonth()+1)+'/'+pad(date.getDate());
}
function renderChatMessageTime(container,value,now=new Date()){
  const date=chatMessageDate(value);if(!date||!Number.isFinite(date.getTime()))return;
  const locale=typeof BridgeI18n==='undefined'?'zh-CN':BridgeI18n.locale();
  const clock=[date.getHours(),date.getMinutes()].map(n=>String(n).padStart(2,'0')).join(':');
  const sameYear=date.getFullYear()===now.getFullYear(),sameDay=sameYear&&date.getMonth()===now.getMonth()&&date.getDate()===now.getDate();
  const prefix=sameDay?'':(/^zh/.test(locale)?`${sameYear?'':date.getFullYear()+'年'}${date.getMonth()+1}月${date.getDate()}日`:new Intl.DateTimeFormat(locale,{...(sameYear?{}:{year:'numeric'}),month:'numeric',day:'numeric'}).format(date))+' ';
  const time=document.createElement('time');time.className='message-time';time.dateTime=date.toISOString();time.textContent=prefix+clock;
  time.title=new Intl.DateTimeFormat(locale,{year:'numeric',month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',second:'2-digit',hourCycle:'h23',timeZoneName:'short'}).format(date);
  time.setAttribute('aria-label',time.title);container.append(time);
}
function chatTurnStopped(status){return ['failed','interrupted','cancelled','canceled'].includes(status);}
function dismissibleChatNotice(notice,scope){
  const close=document.createElement('button');close.type='button';close.className='plain chat-notice-close';close.textContent='×';
  let dismissed=null,hidden=notice.hidden;
  const key=()=>JSON.stringify([scope(),[...notice.childNodes].filter(node=>node!==close&&node.nodeName!=='BUTTON')
    .map(node=>node.textContent).join('').trim()]);
  const refresh=()=>{
    if(notice.hidden&&!hidden)dismissed=null;
    hidden=notice.hidden;
    const current=key();
    if(dismissed!==current){dismissed=null;delete notice.dataset.noticeDismissed;}
    const label=typeof BridgeI18n==='undefined'?'关闭提示':BridgeI18n.t('关闭提示');
    if(close.getAttribute('aria-label')!==label)close.setAttribute('aria-label',label);
    if(!notice.hidden&&close.parentElement!==notice)notice.append(close);
  };
  close.onclick=()=>{dismissed=key();notice.dataset.noticeDismissed='true';};
  notice.classList.add('chat-notice-dismissible');
  new MutationObserver(refresh).observe(notice,{childList:true,subtree:true,characterData:true,attributes:true,attributeFilter:['hidden']});
}
function chatTurnCompletionLabel(turn,{live=false,now=Date.now(),requireDuration=false}={}){
  const t=source=>typeof BridgeI18n==='undefined'?source:BridgeI18n.t(source);
  if(chatTurnStopped(turn.status))return t(turn.status==='failed'?'运行失败':'已停止');
  if(!['completed','inProgress'].includes(turn.status))return '';
  const done=turn.status==='completed';
  const start=chatMessageDate(turn.start),end=chatMessageDate(done?turn.end:live?now:turn.observedAt??turn.answerAt);
  if(!start||!end||!Number.isFinite(start.getTime())||!Number.isFinite(end.getTime())||end<start)return done&&!requireDuration?t('已完成'):'';
  const seconds=Math.floor((end-start)/1000),hours=Math.floor(seconds/3600),minutes=Math.floor(seconds/60)%60;
  const doneLabel=hours?'已完成，用时 {hours} 小时 {minutes} 分钟 {seconds} 秒':minutes?'已完成，用时 {minutes} 分钟 {seconds} 秒':'已完成，用时 {seconds} 秒';
  const liveLabel=hours?'用时 {hours} 小时 {minutes} 分钟 {seconds} 秒':minutes?'用时 {minutes} 分钟 {seconds} 秒':'用时 {seconds} 秒';
  return t(done?doneLabel:liveLabel).replace('{hours}',hours).replace('{minutes}',minutes).replace('{seconds}',seconds%60);
}
function chatClockOffline(){
  const host=globalThis.window;
  return !!host?.OfflineChatReader?.enabled||!(host?.BridgeHotOffline?.canReadOnline?.()??globalThis.navigator?.onLine!==false);
}
function chatSleepDuration(ms,countdown=false,precise=true){
  const en=typeof BridgeI18n!=='undefined'&&BridgeI18n.language?.()==='en';
  const total=countdown?Math.ceil(ms/1000):Math.floor(ms/1000);
  const h=Math.floor(total/3600),m=Math.floor(total/60)%60;
  const s=!countdown&&(precise||ms<1000)?ms%60000/1000:total%60;
  const pad=n=>String(n).padStart(2,'0');
  return [h?h+(en?'h':'小时'):'',
    m||countdown&&h?(countdown&&h?pad(m):m)+(en?'m':countdown?'分':'分钟'):'',
    s||countdown||!total?(countdown&&(m||h)?pad(s):s)+(en?'s':'秒'):''].filter(Boolean).join(en?' ':'');
}
function chatSleepLabel(row){
  const sleep=row.sleep,t=s=>typeof BridgeI18n==='undefined'?s:BridgeI18n.t(s);
  if(!Number.isSafeInteger(sleep?.durationMs)||sleep.durationMs<=0)return '';
  const plan=chatSleepDuration(sleep.durationMs),elapsed=sleep.elapsedMs;
  if(Number.isSafeInteger(elapsed)&&elapsed>=0){
    const actual=chatSleepDuration(elapsed,false,sleep.durationMs%1000!==0);
    return t('已等待 {time}').replace('{time}',actual)+(actual===plan?'':' · '+t('计划 {time}').replace('{time}',plan));
  }
  const active=sleep.running&&(!row.turnStatus||row.turnStatus==='inProgress');
  const label=t(active?'等待 {time}':'计划等待 {time}').replace('{time}',plan);
  return label+(!active&&sleep.prefix&&row.kind==='commandExecution'&&row.text?' · '+row.text.split('\n')[0]:'');
}
function chatSleepRemaining(sleep,now,offline){
  if(!sleep?.running||!Number.isSafeInteger(sleep.durationMs)||sleep.durationMs<=0||
     !Number.isSafeInteger(sleep.startedAt)||sleep.startedAt<=0||now<sleep.startedAt)return '';
  const t=s=>typeof BridgeI18n==='undefined'?s:BridgeI18n.t(s);
  const ms=sleep.durationMs-(now-sleep.startedAt);
  if(ms<=0)return t(offline?'等待时间已到 · 待同步':'等待时间已到');
  return t(offline?'预计剩余 {time}':'剩余 {time}').replace('{time}',chatSleepDuration(ms,true));
}
function chatClockText(node,base,remaining='',foldedSleep){
  if(remaining&&foldedSleep)base=(base?base+' · ':'')+chatSleepLabel({sleep:foldedSleep});
  const text=base+(remaining?' · '+remaining:'');
  if(remaining){
    if(!node.classList.contains('chat-clock-parts')){
      node.classList.add('chat-clock-parts');
      const part=document.createElement('span'),separator=document.createElement('span');
      separator.textContent=' · ';
      part.append(separator,document.createTextNode(''));
      node.replaceChildren(document.createElement('span'),part);
    }
    if(node.firstChild.textContent!==base)node.firstChild.textContent=base;
    const part=node.lastChild;
    // Keep the same line break when hours or minutes disappear. No layout read.
    if(!part.dataset.reserve||remaining.length>part.dataset.reserve.length)part.dataset.reserve=remaining;
    if(part.lastChild.data!==remaining)part.lastChild.data=remaining;
  }else if(node.textContent!==text||node.classList.contains('chat-clock-parts')){
    node.classList.remove('chat-clock-parts');
    node.textContent=text;
  }
  if(node.title!==text)node.title=text;
  return text;
}
function chatElapsedShort(start,now,estimate){
  const ms=now-chatMessageDate(start)?.getTime();
  if(!Number.isFinite(ms)||ms<0)return '';
  const seconds=Math.floor(ms/1000),hours=Math.floor(seconds/3600);
  const pad=n=>String(n).padStart(2,'0');
  const time=(hours?hours+':':'')+pad(Math.floor(seconds/60)%60)+':'+pad(seconds%60);
  const text=estimate?'预计用时 {time}':'用时 {time}';
  return (typeof BridgeI18n==='undefined'?text:BridgeI18n.t(text)).replace('{time}',time);
}
// A page can start mid-turn. Only the original input can anchor an estimate;
// never promote a process timestamp or a follow-up to a native turn start.
function chatInputClock(turn,now,verified=false){
  if(turn.start!=null||turn.end!=null||turn.status!=='inProgress'||(turn.answerKey&&!verified))return;
  const first=turn.rows[0]?.row;
  if(first?.role!=='user'||first.originalQuestion===false||first.kind==='steeringUserMessage'||
     ['steer','response','supplement'].includes(first.interaction))return;
  const at=chatMessageDate(first.timestamp)?.getTime();
  if(at>0&&at<=now)return at;
}
// One local display clock. Network loss changes certainty, never the start
// instant or the state of an Agent. A detached archive has no running clock.
const chatTurnClocks=(()=>{
  const controls=new Map();let timer,installed=false,pageHidden=false;
  const visible=()=>!pageHidden&&!globalThis.document?.hidden&&globalThis.window?.BridgeChatForeground!==false&&
    !globalThis.window?.OfflineChatReader?.historyOnly;
  const tick=()=>{
    clearTimeout(timer);timer=null;
    for(const [node,update] of controls){
      if(!node.isConnected)controls.delete(node);
      else if(visible()&&!node.closest?.('[hidden]'))update();
    }
    if(controls.size&&visible())timer=setTimeout(tick,1000);
  };
  return (node,update)=>{
    if(update)controls.set(node,update);else controls.delete(node);
    if(!installed&&globalThis.document?.addEventListener){
      installed=true;document.addEventListener('visibilitychange',tick);
      document.addEventListener('bridge-hot-offline',tick);
      for(const name of ['bridge-chat-foreground','online','offline'])window.addEventListener(name,tick);
      window.addEventListener('pageshow',()=>{pageHidden=false;tick();});
      window.addEventListener('pagehide',()=>{pageHidden=true;tick();});
    }
    if(!controls.size&&timer){clearTimeout(timer);timer=null;}
    if(!timer&&controls.size&&visible()&&typeof setTimeout==='function')timer=setTimeout(tick,1000);
  };
})();
function stopChatTurnClocks(container){
  for(const control of container?.__chatControls?.values()||[])chatTurnClocks(control,null);
}
function chatMessageHeading(row,agent){
  const t=source=>typeof BridgeI18n==='undefined'?source:BridgeI18n.t(source);
  if(row.role==='user')return t('你');
  if(row.role==='error')return t('执行错误');
  const model=typeof row.model==='string'?row.model.trim():'',effort=typeof row.effort==='string'?row.effort.trim():'';
  const label=model?[model,effort&&!/^(none|off|disabled|false|0|关闭|无)$/i.test(effort)?effort:''].filter(Boolean).join(' '):'';
  return [agent,label].filter(Boolean).join(' ');
}
function chatProcessPagerLabel(row){
  const t=source=>typeof BridgeI18n==='undefined'?source:BridgeI18n.t(source);
  return t(row.pageError?'读取失败，点击重试':row.pageDirection==='earlier'?'加载更早过程':'加载后续过程');
}
function renderChatPartialOfflineNote(){
  const node=document.createElement('p');node.className='muted';node.textContent=BridgeI18n.t('本机仅保存了部分内容');
  return node;
}
function renderChatProcessPager(row,activate){
  const node=document.createElement(row.pageLoading?'span':'button');
  if(row.pageLoading){node.className='muted timeline-row chat-process-page';node.textContent=typeof BridgeI18n==='undefined'?'正在读取中间过程…':BridgeI18n.t('正在读取中间过程…');node.setAttribute('role','status');return node;}
  node.type='button';node.className='plain timeline-row chat-process-page';
  node.textContent=chatProcessPagerLabel(row);node.onclick=()=>activate(row.processKey,row.pageDirection);
  return node;
}
function chatFinalAnswer(row){
  return row.role==='assistant'&&(row.phase==='final_answer'||row.forkable===true&&row.phase!=='commentary')&&
    (row.text?.trim()||row.attachments?.length);
}
// Use native turn and answer identities. Missing evidence keeps the flat rows visible.
function chatTurnProcessRow(row){
  if(row.kind==='contextCompaction'||row.agentEvent&&row.agentEvent.event!=='interacted')return false;
  if(row.kind==='imageGeneration'&&row.attachments?.length)return false;
  return !row.fileSummary&&(row.role==='user'&&row.interaction==='response'||row.role==='activity'||chatActivityKind(row)==='reasoning'||
    row.role==='assistant'&&row.phase==='commentary');
}
function refreshChatStickyLocator(viewport){
  if(!viewport?.addEventListener||typeof requestAnimationFrame==='undefined')return;
  if(!viewport.__chatLocatorUpdate){
    viewport.__chatLocatorUpdate=()=>{
      const top=viewport.getBoundingClientRect().top+viewport.clientTop+(parseFloat(getComputedStyle(viewport).paddingTop)||0);
      for(const control of viewport.querySelectorAll('.chat-turn-locator')){
        const edge=top+(parseFloat(getComputedStyle(control).top)||0);
        control.classList.toggle('is-stuck',viewport.scrollTop>0&&control.getBoundingClientRect().top<=edge+1);
      }
    };
    viewport.addEventListener('scroll',viewport.__chatLocatorUpdate,{passive:true});
  }
  // Turn controls are assembled before insertion. Read geometry next frame.
  requestAnimationFrame(viewport.__chatLocatorUpdate);
}
// Legacy "auto" keeps the desktop process visible after completion.
function chatProcessDefaults(p={},compact,status){
  const running=status==='inProgress',mode=p.processDefault||'auto',stopped=chatTurnStopped(status);
  return {
    turn:stopped||mode==='open'||mode===(running?'running':'completed')||mode==='auto'&&(running||!compact),
    group:stopped||(running?p.runningGroupsOpen!==false:p.expandProcessGroups===true),
    details:running?p.runningDetails||'closed':p.completedDetailsOpen?'open':'closed'
  };
}
function chatNodesWithTurnCompletions(container,nodes,rows,{viewport,following=true,onDisclosure,live=false,offline=false,responsive=false,compact=true}={}){
  container.classList.toggle('chat-compact-layout',responsive&&compact);
  const turns=new Map(),nodeByKey=new Map(nodes.map(node=>[node.dataset.key,node])),managed=new Set();
  let latest;
  for(const [index,row] of rows.entries()){
    // Legacy Agent views can key the rendered node by its native id while
    // sync tracks a separate row key. Anchor the clock to the visible node.
    const key=nodes[index]?.dataset.key??String(row.key??row.id??index);
    // A trailing unscoped notice or history row is not a new turn.
    if(row.turnId===undefined||row.turnId===null||row.turnId===''||row.turnId==='history')continue;
    const id=String(row.turnId);latest=id;
    // A status-only completion can reuse a running step without an end
    // timestamp or even a completion label. Retire its countdown as well.
    if(row.sleep?.running&&row.kind!=='syncProcessPage'&&row.turnStatus&&row.turnStatus!=='inProgress'){
      const step=nodeByKey.get(key)?.querySelector?.('.chat-activity-text');
      if(step)chatClockText(step,chatSleepLabel(row));
    }
    if(row.turnCompletionKnown===false&&row.turnStatus!=='inProgress')continue;
    const turn=turns.get(id)||{id,rows:[]};
    turn.last=key;turn.rows.push({row,key,index});
    if(row.turnStatus)turn.status=row.turnStatus;
    if(row.turnStartedAt!==undefined)turn.start=row.turnStartedAt;
    if(row.turnCompletedAt!==undefined)turn.end=row.turnCompletedAt;
    if(row.turnError||row.role==='error'&&row.text)turn.error=String(row.turnError||row.text).slice(0,500);
    if(chatFinalAnswer(row)){
      turn.answerKey=key;turn.answerIndex=index;turn.answerAt=row.timestamp;
    }
    turns.set(id,turn);
  }
  const existing=new Map([...container.querySelectorAll('[data-key]')].map(node=>[node.dataset.key,node]));
  if(responsive)for(const [key,node] of container.__chatControls||[])existing.set(key,node);
  const controls=new Map();
  const preferences=window.BridgeChatCustomization?.preferences(container);
  const before=new Map(),after=new Map(),outcomes=new Set();
  for(const turn of turns.values()){
    const running=turn.status==='inProgress',stopped=chatTurnStopped(turn.status);
    // The final_answer phase can start while text is still streaming, and
    // more tool steps can follow it. Only a settled turn has an answer boundary.
    const process=turn.rows.filter(({row,index})=>chatTurnProcessRow(row)&&
      (running||turn.answerIndex===undefined||index<turn.answerIndex));
    const directAnswer=turn.status==='completed'&&!process.length;
    if(directAnswer&&!turn.answerKey)continue;
    // A live receipt or bound offline reader can confirm the last known
    // running state. A cached answer alone cannot restart that clock.
    const locate=running;
    const key='turn-completion:'+turn.id;
    const verified=live||offline;
    const ticking=running&&latest===turn.id&&!turn.end&&!window.OfflineChatReader?.historyOnly&&
      !window.BridgeHotOffline?.cloudPreview&&(verified||(!turn.answerKey&&chatClockOffline()));
    turn.observedAt=ticking?Date.now():existing.get(key)?.__chatTurn?.observedAt;
    const inputAt=ticking?chatInputClock(turn,turn.observedAt,verified):undefined;
    const duration=chatTurnCompletionLabel(turn,{live:ticking,requireDuration:directAnswer});
    const runningLabel=typeof BridgeI18n==='undefined'?'正在思考与执行…':BridgeI18n.t('正在思考与执行…');
    const label=running?duration||runningLabel:duration;
    if(!label)continue;
    const foldable=process.length>0&&(responsive&&running||turn.status==='completed'&&!!turn.answerKey||stopped);
    const control=existing.get(key)||document.createElement('button');
    controls.set(key,control);
    const finished=control.__chatTurn?.status==='inProgress'&&turn.status==='completed';
    // Keep the pinned surface across live patches. Geometry is measured next
    // frame, so resetting className here exposes a transparent frame in WebKit.
    control.type='button';control.classList.add('chat-turn-completion');control.dataset.key=key;control.__chatTurn=turn;
    control.classList.toggle('chat-turn-locator',locate);
    if(!locate)control.classList.remove('is-stuck','is-locating');
    if(responsive){
      control.__chatLayoutOpen||={};
      if(control.__chatAnswer&&turn.answerKey&&control.__chatAnswer!==turn.answerKey){
        control.__chatLayoutOpen={};
        control.__chatDetailChoices?.clear();control.__chatGroupChoices?.clear();
      }
      control.__chatLayout=compact?'compact':'wide';
      control.__chatProcessOpen=control.__chatLayoutOpen[control.__chatLayout];
    }else if(control.__chatAnswer!==turn.answerKey||running)control.__chatProcessOpen=undefined;
    control.__chatAnswer=turn.answerKey;
    const processNodes=process.map(({key})=>nodeByKey.get(key)).filter(Boolean);
    for(const node of processNodes){managed.add(node);if(responsive)node.__chatTurnControl=control;}
    let outcome;
    if(stopped&&!turn.answerKey&&process.length){
      const tail=process.findLast(({row,key})=>row.kind!=='syncProcessPage'&&!nodeByKey.get(key)?.hidden)||process.at(-1);
      const error=turn.rows.findLast(({row})=>row.role==='error'&&row.text?.slice(0,500)===turn.error);
      const native=error&&nodeByKey.get(error.key),key='turn-outcome:'+turn.id;
      outcome=native||existing.get(key)||document.createElement('p');
      if(!native){
        outcome.dataset.key=key;
        const text=turn.error||label;
        if(outcome.textContent!==text)outcome.textContent=text;
      }
      outcome.classList.add('chat-turn-outcome');outcomes.add(outcome);managed.add(outcome);
      after.set(tail.key,outcome);
    }
    const selected=document.getSelection?.();
    const selecting=selected&&!selected.isCollapsed&&processNodes.some(node=>{
      const prior=existing.get(node.dataset.key)||node;
      return !prior.hidden&&!prior.closest?.('.chat-process-collapsed,.is-closed')&&prior.contains(selected.anchorNode);
    });
    const region=finished&&viewport?.getBoundingClientRect();
    const reading=region&&processNodes.some(node=>{
      const prior=existing.get(node.dataset.key);
      if(!prior||prior.hidden||prior.closest?.('.chat-process-collapsed,.is-closed'))return false;
      const body=prior.__chatProcessGroup?.__body;
      if(following&&!(body?.__chatScrolled&&body.scrollTop)&&!prior.querySelector?.('[data-copied=true]'))return false;
      const rect=prior.getBoundingClientRect();
      return rect.bottom>region.top&&rect.top<region.bottom;
    });
    if(finished&&(reading||selecting))control.__chatRetained=true;
    if(running)control.__chatRetained=false;
    const defaults=chatProcessDefaults(preferences,!responsive||compact,turn.status);
    if(!control.__chatRetained||!control.__chatDefaults)control.__chatDefaults=defaults;
    if(!control.__chatLabel){control.__chatLabel=document.createElement('span');control.__chatLabel.className='chat-turn-label';control.replaceChildren(control.__chatLabel);}
    const waits=running?process.filter(({row})=>row.sleep?.running&&row.kind!=='syncProcessPage'):[];
    const summary=running?process.findLast(({row})=>row.sleep?.running)?.row.sleep:undefined;
    // Only update existing text. No disclosure, scroll measurement or fetch
    // belongs in the per-second path. The nearest visible level owns the wait.
    const paintClock=()=>{
      const now=Date.now(),estimate=offline||!live||chatClockOffline();
      let text=label,shown=false;
      if(ticking){
        turn.observedAt=now;
        text=chatTurnCompletionLabel(turn,{live:true,now})||runningLabel;
      }
      for(const {key,row} of waits){
        const node=nodeByKey.get(key),group=node?.__chatProcessGroup;
        const visible=ticking&&control.__chatOpen&&node&&!node.hidden;
        const folded=group?.classList.contains('is-closed');
        const remaining=visible?chatSleepRemaining(row.sleep,now,estimate):'';
        if(remaining)shown=true;
        if(folded&&group.__toggle.lastElementChild)
          chatClockText(group.__toggle.lastElementChild,group.__label,remaining,row.sleep);
        const step=node?.querySelector?.('.chat-activity-text');
        if(step){
          const base=chatSleepLabel(row);
          chatClockText(step,base,folded?'':remaining);
        }
      }
      const remaining=ticking&&!shown&&document.documentElement?.dataset?.showProcess!=='false'
        ?chatSleepRemaining(summary,now,estimate):'';
      if(inputAt)text=chatElapsedShort(inputAt,now,true)||text;
      else if(ticking&&(remaining||estimate))text=chatElapsedShort(turn.start,now,estimate&&!remaining)||text;
      text=chatClockText(control.__chatLabel,remaining&&text===runningLabel?'':text,remaining,summary);
      if(control.getAttribute('aria-label')!==text)control.setAttribute('aria-label',text);
    };
    control.__chatPaintClock=paintClock;
    const update=()=>{
      const open=!foldable||control.__chatRetained||(control.__chatProcessOpen??control.__chatDefaults.turn);control.__chatOpen=open;
      if(responsive)setChatProcessVisibility(processNodes,open);
      else for(const node of processNodes)node.classList.toggle('chat-process-collapsed',!open);
      // A failure reason remains accessible even with every process level closed.
      outcome?.classList.remove('chat-process-collapsed');
      control.disabled=!foldable&&!locate;
      if(foldable)control.setAttribute('aria-expanded',String(open));else control.removeAttribute('aria-expanded');
      paintClock();
      if(locate)refreshChatStickyLocator(viewport);
    };
    const groups=()=>new Set(processNodes.map(node=>node.__chatProcessGroup).filter(group=>group?.__chatTurnControl===control));
    const refresh=()=>{
      const previous=control.__chatOpen;
      update();
      for(const group of groups())group.__applyDefaults();
      if(waits.length)paintClock();
      if(previous!==control.__chatOpen)onDisclosure?.(turn.id,control.__chatOpen);
    };
    const toggle=open=>{
      if(responsive)control.__chatLayoutOpen[control.__chatLayout]=open;
      control.__chatProcessOpen=open;control.__chatRetained=false;control.__chatDefaults=defaults;
      refresh();
    };
    control.__chatRefreshFolding=(p,sample)=>{
      const next=chatProcessDefaults(p,compact,turn.status);
      if(sample){
        if(next.turn!==defaults.turn){delete control.__chatLayoutOpen[control.__chatLayout];control.__chatProcessOpen=undefined;}
        if(next.group!==defaults.group)control.__chatGroupChoices?.clear();
        if(next.details!==defaults.details)control.__chatDetailChoices?.clear();
      }
      Object.assign(defaults,next);
      if(!control.__chatRetained)control.__chatDefaults=defaults;
      refresh();
    };
    control.__chatCollapse=()=>{control.__chatRetained=false;control.__chatDefaults=defaults;refresh();};
    control.onclick=()=>{
      if(locate&&(!foldable||control.classList.contains('is-stuck'))){
        const target=processNodes.find(node=>!node.hidden);
        if(viewport&&control.isConnected&&typeof getComputedStyle==='function'){
          // Measure the original flow position, not its currently pinned box.
          // Restore sticky positioning before the browser can paint a frame.
          const position=control.style.position;control.style.position='static';
          const top=control.getBoundingClientRect().top,spacing=parseFloat(getComputedStyle(control).marginTop)||6;
          control.style.position=position;
          viewport.scrollTop+=top-viewport.getBoundingClientRect().top-viewport.clientTop-(parseFloat(getComputedStyle(viewport).paddingTop)||0)-spacing;
          refreshChatStickyLocator(viewport);
        }else target?.scrollIntoView({block:'start'});
        control.classList.add('is-locating');clearTimeout(control.__locateFeedback);
        control.__locateFeedback=setTimeout(()=>control.classList.remove('is-locating'),2500);
        return;
      }
      toggle(!control.__chatOpen);
    };
    const previousOpen=control.__chatOpen;update();
    chatTurnClocks(control,ticking&&(turn.start||inputAt||summary)?paintClock:null);
    // A new process page may arrive before there are visible steps. Replay
    // the current choice for that page without reopening an older one.
    const pages=process.filter(({row})=>row.kind==='syncProcessPage'&&row.pageDirection==='earlier').map(({row})=>row.processKey);
    if(responsive&&(previousOpen!==control.__chatOpen||pages.some(key=>!control.__chatPages?.has(key))))onDisclosure?.(turn.id,control.__chatOpen,false);
    else if(!responsive&&finished&&foldable&&!control.__chatProcessOpen)onDisclosure?.(turn.id,false);
    control.__chatPages=new Set(pages);
    const replyFirst=running&&turn.answerKey&&(!process.length||turn.answerIndex<process[0].index);
    if(directAnswer||replyFirst||responsive&&!compact&&turn.answerKey&&!running)before.set(turn.answerKey,control);
    else if(process.length)before.set(process[0].key,control);else after.set(turn.last,control);
  }
  for(const node of nodes){
    if(!managed.has(node)){
      node.classList?.remove('chat-process-collapsed');
      delete node.__chatTurnControl;
    }
    if(!outcomes.has(node))node.classList?.remove('chat-turn-outcome');
  }
  const result=[];
  for(const node of nodes){
    if(before.has(node.dataset.key))result.push(before.get(node.dataset.key));
    if(!outcomes.has(node))result.push(node);
    if(after.has(node.dataset.key))result.push(after.get(node.dataset.key));
  }
  if(responsive){
    container.__chatControls=controls;
    const grouped=groupChatProcessNodes(container,result,{compact});
    for(const control of controls.values())if(control.__chatTurn.status==='inProgress')control.__chatPaintClock();
    return grouped;
  }
  return result;
}
// Reopening a hidden chat can emit a clamped scroll before the first visible
// resize. Restore the previous reading intent before accepting scroll events.
function observeChatViewport(viewport,content,onScroll,onResize){
  let hidden=false;
  const scroll=()=>{if(!hidden&&viewport.clientHeight)onScroll();};
  const resize=new ResizeObserver(()=>{
    hidden=!viewport.clientHeight;
    if(!hidden)onResize();
  });
  viewport.addEventListener('scroll',scroll,{passive:true});
  resize.observe(content);
  resize.observe(viewport);
  return ()=>{resize.disconnect();viewport.removeEventListener('scroll',scroll);};
}
function chatFollowsLatest(viewport,previousTop=viewport.scrollTop){
  const gap=viewport.scrollHeight-viewport.scrollTop-viewport.clientHeight;
  // Removing a send preview or closing the keyboard can clamp scrollTop to a smaller maximum.
  return gap<=1||viewport.scrollTop>=previousTop&&gap<110;
}
function chatShouldSlideHistory(count,following){
  return following&&count>240&&document.getSelection?.()?.isCollapsed!==false;
}
function captureChatScrollAnchor(viewport,container,accept=()=>true){
  const {top,bottom}=viewport.getBoundingClientRect();
  // A clipped step behind the sticky clock may be in the preceding page.
  // Keep the first readable row steady while that page fills above it.
  const clock=container.querySelector?.('.chat-turn-locator.is-stuck')?.getBoundingClientRect();
  const edge=clock&&clock.bottom>top&&clock.bottom<bottom?clock.bottom:top;
  let anchor=null,lastBody,clip;
  for(const node of container.__chatGroups?container.querySelectorAll('.timeline-row[data-key]'):container.children){
    // A pager disappears when its read finishes. Anchor to the actual step.
    if(node.__chatMessage?.kind==='syncProcessPage')continue;
    if(node.closest?.('.chat-process-group.chat-process-collapsed,.chat-process-group.is-closed'))continue;
    if(node.hidden||node.dataset.key===undefined||node.classList?.contains('chat-turn-completion')||node.classList?.contains('chat-turn-outcome')||node.classList?.contains('chat-process-collapsed')||!accept(node))continue;
    // A long process may extend thousands of pixels beyond its own scroll
    // window. Only use the visible part to anchor the outer conversation.
    const body=node.__chatProcessGroup?.__body;
    if(body!==lastBody){lastBody=body;clip=body?.getBoundingClientRect();}
    if(clip&&clip.bottom<=edge)continue;
    const rect=node.getBoundingClientRect();
    if(clip&&(rect.bottom<=clip.top||rect.top>=clip.bottom))continue;
    anchor={key:node.dataset.key,offset:rect.top-top};
    if(rect.bottom>edge){
      // A previously offscreen part of a long reply can change height as it
      // comes into view. Keep the visible text steady within the same row.
      if(!body&&rect.top<=edge&&rect.height>bottom-top){
        // Ignore a fraction of the preceding line left by rounded scrollTop.
        const runs=node.querySelectorAll('.markdown-run'),line=Math.min(edge+8,bottom-1);
        let low=0,high=runs.length;
        while(low<high){
          const mid=(low+high)>>1;
          if(runs[mid].getBoundingClientRect().bottom<=line)low=mid+1;
          else high=mid;
        }
        const run=runs[low]?.getBoundingClientRect();
        if(run&&run.top<=line){anchor.run=low;anchor.runOffset=run.top-top;anchor.version=node.__chatMessage?.version;}
      }
      break;
    }
  }
  return anchor;
}
function restoreChatScrollAnchor(viewport,node,anchor){
  if(!node||node.hidden||!anchor)return false;
  const row=node.__chatMessage;
  const same=anchor.run!==undefined&&row?.version&&row.version===anchor.version;
  const run=same&&node.querySelectorAll('.markdown-run')[anchor.run];
  // A short preview cannot restore the saved part yet. The next paint will
  // retry unless the reader scrolls or the reply version changes.
  if(same&&!run&&row.truncated&&node.__replyDisplay&&!node.__replyDisplay.complete)return 'pending';
  viewport.scrollTop+=(run||node).getBoundingClientRect().top-viewport.getBoundingClientRect().top-(run?anchor.runOffset:anchor.offset);
  return true;
}
function captureChatActivityState(node){
  if(node?.__body)return {groupTop:node.__body.scrollTop,groupLeft:node.__body.scrollLeft,
    activities:[...node.__body.children].map(child=>[child.dataset.key,captureChatActivityState(child)])};
  const details=node?.tagName==='DETAILS'?node:node?.querySelector('details.activity');
  if(!details)return null;
  const body=details.querySelector('.activity-body');
  return {open:details.open,top:body?.scrollTop||0,left:body?.scrollLeft||0,cards:[...details.querySelectorAll('.chat-activity-card')].map(card=>({part:card.dataset.part,open:card.open,wrap:card.dataset.wrap,top:card.querySelector('pre').scrollTop,left:card.querySelector('pre').scrollLeft}))};
}
function restoreChatActivityState(node,state){
  if(!state)return;
  if(state.activities&&node.__body){
    for(const [key,reading] of state.activities){const child=[...node.__body.children].find(child=>child.dataset.key===key);if(child)restoreChatActivityState(child,reading);}
    node.__body.scrollTop=state.groupTop;node.__body.scrollLeft=state.groupLeft;return;
  }
  const details=node.tagName==='DETAILS'?node:node.querySelector('details.activity');
  if(!details)return;
  details.open=state.open;
  if(state.open||state.cards?.length)details.__loadActivityBody?.();
  const body=details.querySelector('.activity-body');
  if(body){body.scrollTop=state.top;body.scrollLeft=state.left;}
  for(const saved of state.cards||[]){const card=details.querySelector('[data-part="'+saved.part+'"]');if(!card)continue;if(card.tagName==='DETAILS')card.open=saved.open;card.dataset.wrap=saved.wrap;const wrap=card.querySelector('.chat-process-action');if(wrap){const on=saved.wrap!=='false';wrap.setAttribute('aria-pressed',String(on));wrap.setAttribute('aria-label',BridgeI18n.t(on?'取消自动换行':'自动换行'));wrap.title=wrap.getAttribute('aria-label');}const pre=card.querySelector('pre');pre.scrollTop=saved.top;pre.scrollLeft=saved.left;}
}
function renderChatFileSummary(content,row,onFile){
  const translate=source=>typeof BridgeI18n==='undefined'?source:BridgeI18n.t(source),heading=content.children[0];
      content.classList.add('edited-files-card');
      heading.replaceChildren();
      const label=document.createElement('span');label.className='edited-files-label';label.textContent=translate('已编辑 {count} 个文件').replace('{count}',row.fileSummary.count);
      const stats=document.createElement('span');stats.className='edited-files-stats';
      const added=document.createElement('span');added.className='edited-files-added';added.textContent='+'+row.fileSummary.added;
      const removed=document.createElement('span');removed.className='edited-files-removed';removed.textContent='−'+row.fileSummary.removed;
      stats.append(added,removed);heading.append(chatProcessIcon('file-diff'),label);
      if(row.fileSummary.basis==='recorded'){
        const basis=document.createElement('small');basis.className='edited-files-basis';basis.textContent=translate('累计修改');heading.append(basis);
      }
      heading.append(stats);
      const list=document.createElement('ul');list.className='edited-files-list';
      for(const [index,file] of row.fileSummary.files.entries()){
        const item=document.createElement('li'),path=document.createElement(onFile?'button':'span'),counts=document.createElement('span');
        if(onFile){path.type='button';path.onclick=()=>onFile(file.path,row,index);}
        path.textContent=file.path;path.className='edited-files-path';if(typeof chatFilename==='function')chatFilename(path,file.path);
        const added=document.createElement('span');added.className='edited-files-added';added.textContent='+'+file.added;
        const removed=document.createElement('span');removed.className='edited-files-removed';removed.textContent='−'+file.removed;
        counts.className='edited-files-stats';counts.append(added,removed);item.append(path,counts);list.append(item);
        if(onFile)path.classList.add('plain');
      }
      content.append(list);
}
// Classification is presentation-only: a user supplement stays a user message.
function chatActivityKind(row){
  if(row.fileSummary||row.role==='fileChanges')return '';
  if(row.role==='user')return row.interaction==='response'?'tool':'';
  if(row.role==='reasoning'||row.kind==='reasoning')return 'reasoning';
  return row.role==='activity'?'tool':'';
}
function chatHasReasoning(row){
  // A deferred body can still be read even when the preview is empty.
  return !!(row.truncated||row.text?.trim()||row.attachments?.length);
}
function chatActivityLabel(row){
  const t=source=>typeof BridgeI18n==='undefined'?source:BridgeI18n.t(source);
  if(row.interaction==='response')return t('已回答问题');
  if(chatActivityKind(row)==='reasoning')return t('思考摘要');
  const sleep=row.sleep&&chatSleepLabel(row);
  if(sleep)return sleep;
  let text=row.text||'';
  if(row.kind==='storedToolEvent'){
    // Cached rows may already contain the output. Only summarize the input.
    const input=Array.from(text.slice(0,360)).slice(0,row.activityInputLength).join('');
    text=input.split('\n').map(line=>line.trim()).find(line=>line&&!line.startsWith('// @exec:'))||'';
  }else text=text.split('\n',1)[0];
  if(row.activityFiles?.length)return t('已编辑')+' '+row.activityFiles.map(file=>file.path).join('、');
  if(row.kind==='commandExecution'&&text)return t('已运行')+' '+text;
  if(['fileChange','FileChange'].includes(row.kind)&&text)return t('已编辑')+' '+text;
  return t(row.title||'执行过程')+(text?' '+text:'');
}
function renderChatActivityLabel(heading,row,provider='codex'){
  heading.replaceChildren();
  if(typeof chatProcessIcon==='function')heading.append(chatProcessIcon(chatActivityIconKind(row,provider)));
  const label=document.createElement('span');label.className='chat-activity-text';
  label.textContent=chatActivityLabel(row);label.title=label.textContent;
  if(row.activityFiles?.length){
    label.replaceChildren(typeof BridgeI18n==='undefined'?'已编辑 ':BridgeI18n.t('已编辑')+' ');
    for(const [index,file] of row.activityFiles.entries()){
      if(index)label.append('、');
      const path=document.createElement('span');path.className='chat-activity-file';path.textContent=file.path;label.append(path);
    }
    const stats=document.createElement('span');stats.className='chat-activity-stats';
    stats.textContent='+'+row.activityFiles.reduce((sum,file)=>sum+file.added,0)+' −'+row.activityFiles.reduce((sum,file)=>sum+file.removed,0);
    heading.append(label,stats);
  }else heading.append(label);
}
function chatOlderLabel(busy,retry){
  return busy?'正在读取更早内容…':retry?'历史加载失败，点击重试':'查看更早内容';
}
// One history gesture backfills bounded native rows until ordinary dialogue appears.
// Native pages stay bounded; collect before rendering once, preserving a manual
// continuation after four pages or a transport failure.
async function readChatHistoryBatch(read,before,{known=new Set(),current=()=>true}={}){
  const pages=[],seen=new Set([before]);let cursor=before;
  for(let count=0;count<4;count++){
    let page;
    try{page=await read(cursor);}catch(error){return current()?{pages,error}:{pages:[],cancelled:true};}
    if(!current())return {pages:[],cancelled:true};
    if(page.reset||pages.length&&page.epoch!==pages[0].epoch)return {pages:[],reset:page};
    // A bounded rollout window may contain no visible rows. Only cursor progress matters.
    if(page.hasMore&&(page.before==null||page.before===''||seen.has(page.before)))return {pages,stalled:true};
    pages.push(page);seen.add(page.before);
    if(!page.hasMore||page.rows.some(row=>!known.has(row.key??row.id)&&!chatActivityKind(row)))break;
    cursor=page.before;
  }
  return {pages};
}
// Stable row keys are local to this conversation container. Do not detach
// unchanged rows: even reattaching the same node resets nested scroll areas.
function syncChatMessageNodes(container,nodes){
  const previous=new Map([...container.children].filter(node=>node.dataset.key!==undefined).map(node=>[node.dataset.key,node]));
  const reading=new Map(),wanted=new Set(nodes);
  for(const node of nodes){
    const old=previous.get(node.dataset.key);
    if(old&&old!==node)reading.set(node,captureChatActivityState(old));
  }
  for(const node of [...container.children])if(!wanted.has(node))node.remove();
  let position=container.firstChild;
  for(const node of nodes){
    if(node===position)position=position.nextSibling;
    else{
      if(node.isConnected&&!reading.has(node))reading.set(node,captureChatActivityState(node));
      container.insertBefore(node,position);
    }
  }
  // Restore only changed/moved rows, after their new layout exists. Browsers
  // clamp offsets naturally when an updated activity becomes shorter.
  for(const [node,state] of reading)restoreChatActivityState(node,state);
  for(const [node,state] of container.__chatPendingReading||[])restoreChatActivityState(node,state);
  delete container.__chatPendingReading;
  // Reconcile policy after DOM replacement restores the previous scroll and open state.
  for(const group of container.__chatGroups?.values()||[])group.__applyDefaults();
}
// All chat surfaces render native task evidence through this shared indicator.
function renderChatProgress(node,{agentName='',active=false,compacting=false,waiting=false,blocked=false,connected=true,fresh=true,liveProgress=null}={}){
  const state=!connected||!fresh?'unknown':active&&compacting?'compacting':waiting?'waiting':active?'working':blocked?'blocked':'idle';
  const text={unknown:'运行状态暂不可用',compacting:'正在压缩上下文',waiting:'等待你的确认',blocked:'任务受阻，请查看提示',working:'正在工作…',idle:''}[state];
  node.hidden=state==='idle';node.dataset.state=state;node.setAttribute('role','status');node.setAttribute('aria-live','polite');
  const steps=Array.isArray(liveProgress?.steps)?liveProgress.steps:[];
  const focus=state==='working'?(liveProgress?.focus||steps.find(step=>step?.status==='in_progress')?.title||''):'';
  const key=JSON.stringify([state,agentName,focus,BridgeI18n.language()]);if(node.dataset.progress===key)return state;node.dataset.progress=key;
  node.replaceChildren();if(state==='working'||state==='compacting'){const dot=document.createElement('i');dot.setAttribute('aria-hidden','true');node.append(dot);}
  const label=document.createElement('span');label.textContent=[agentName,focus||BridgeI18n.t(text)].filter(Boolean).join(' ');node.append(label);
  return state;
}
class SessionActivity {
  constructor({storage=globalThis.BridgeLocalStateStorage||localStorage,key='bridge-session-activity'}={}){this.storage=storage;this.key=key;try{this.rows=JSON.parse(storage.getItem(key)||'{}');}catch{this.rows={};}}
  id(row){return row.host+'|'+row.id;}
  save(){try{this.storage.setItem(this.key,JSON.stringify(this.rows));}catch{}}
  update(rows,visible=null){
    for(const row of rows){
      const key=this.id(row),previous=this.rows[key],terminal=['completed','failed','interrupted'].includes(row.turnStatus);
      if(!row.connected){
        if(previous){previous.offline=true;if(visible===key)this.acknowledge(previous);}
        continue;
      }
      const token=terminal&&row.turnId?row.turnId+':'+row.turnStatus:previous?.token||null;
      const pending=token&&previous&&(previous.turnKnown||previous.token||previous.status==='active')&&(token!==previous.token||previous.pending)?token:null;
      const turnId=row.turnId||previous?.turnId,turnStatus=row.turnStatus||previous?.turnStatus;
      // An unchanged online snapshot between failed polls is not a new turn.
      const offlineRead=!!previous?.offlineRead&&turnId===previous.turnId&&turnStatus===previous.turnStatus&&row.status===previous.status;
      this.rows[key]={status:row.status,turnId,turnStatus,turnKnown:!!row.turnStatus||previous?.turnKnown||false,token,pending:visible===key?null:pending,offline:false,offlineRead};
    }
    this.save();
  }
  acknowledge(row){
    if(!row?.pending&&(!row?.offline||row.offlineRead))return false;
    row.pending=null;
    if(row.offline)row.offlineRead=true;
    return true;
  }
  read(key){if(this.acknowledge(this.rows[key]))this.save();}
  readAll(client){
    let count=0;
    for(const [key,row] of Object.entries(this.rows)){
      const host=key.split('|',1)[0];
      if((client==='codex'?!host.startsWith('codex:'):host===client)&&this.acknowledge(row))count++;
    }
    if(count)this.save();
    return count;
  }
  indicator(key,awaiting=false){
    const row=this.rows[key];
    if(row?.offline)return row.offlineRead?null:{kind:'unknown',label:'运行状态暂不可用'};
    if(awaiting)return {kind:'awaiting',label:'等待回应'};
    if(!row)return null;
    if(row.status==='active')return {kind:'running',label:'运行中'};
    if(row.pending)return {kind:row.turnStatus==='completed'?'completed':'ended',label:row.turnStatus==='completed'?'已完成，未查看':row.turnStatus==='failed'?'运行失败，未查看':'已停止，未查看'};
    return null;
  }
  clear(){this.rows={};this.storage.removeItem(this.key);}
}
if(typeof module!=='undefined')module.exports={SessionActivity};
