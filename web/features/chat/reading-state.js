'use strict';

// Reading feedback belongs to the viewport, not to the paginated transcript.
class ChatReadingFeedback {
  constructor({viewport,hasContent,retry}){
    this.hasContent=hasContent;
    this.root=document.createElement('div');this.root.className='chat-reading-feedback';
    this.root.setAttribute('role','status');this.root.setAttribute('aria-live','polite');
    this.button=document.createElement('button');this.button.type='button';this.button.className='plain';
    this.button.onclick=()=>{
      if(this.state!=='error')return;
      window.BridgeReadDiagnostics?.record('retry');
      retry();
    };
    this.root.append(this.button);viewport.prepend(this.root);
  }
  begin(source='manual'){
    // Automatic catch-up must not pulse a refresh notice on every live event.
    // Keep an existing failure actionable until a successful page clears it.
    if(source==='live')return;
    if(this.disposed||this.state==='loading')return;
    this.state='loading';this.button.disabled=true;
    clearTimeout(this.timer);
    if(this.root.classList.contains('is-visible'))this.render();
    else this.timer=setTimeout(()=>{if(this.state==='loading')this.render();},250);
  }
  render(){
    if(this.disposed||!this.state)return;
    const text=this.state==='error'?'暂未更新，点击重试':this.hasContent()?'正在刷新…':'正在加载…';
    this.button.textContent=window.BridgeI18n?.t(text)||text;
    this.button.disabled=this.state!=='error';
    this.root.classList.add('is-visible');
  }
  contentChanged(){if(this.root.classList.contains('is-visible'))this.render();}
  pending(){
    // A successful empty discovery page has no pending HTTP request left
    // to time out. Keep listening, but give the reader a way to try again.
    if(this.state!=='loading'||this.discovery!=null)return;
    this.discovery=setTimeout(()=>{
      window.BridgeReadDiagnostics?.record('history-timeout');
      this.fail();
    },30000);
  }
  stopTimers(){clearTimeout(this.timer);clearTimeout(this.discovery);this.discovery=null;}
  finish(){this.stopTimers();this.state=null;this.root.classList.remove('is-visible');}
  fail(){this.stopTimers();this.state='error';this.render();}
  dispose(){this.disposed=true;this.stopTimers();this.root.remove();}
}

// Keep the visible reply separate from versioned chunks, copy and offline data.
// A new preview can be much shorter than the last frame of the same reply.
class ChatReplyDisplay {
  constructor({node,body},previous,timeline,readText,hasFiles){
    const row=node.__chatMessage,prior=previous?.__chatMessage,last=previous?.__replyDisplay;
    this.text=row.text||'';
    this.timeline=timeline;
    this.revision=timeline.sync?.clearRevision;
    this.account=timeline.sync?.value?.draftAccountIdentity??timeline.meta?.draftAccountIdentity;
    this.live=!timeline.cached&&!timeline.syncTarget?.offline&&!row.offlinePartial&&!window.OfflineChatReader?.enabled;
    this.language=window.BridgeI18n?.language?.();
    this.body=body;
    if(this.live&&last?.live&&last.timeline===timeline&&last.revision===this.revision&&last.account===this.account&&
       row.truncated&&row.key&&row.key===prior.key&&row.turnId===prior.turnId&&row.kind===prior.kind&&row.phase===prior.phase&&
       this.text&&last.text.startsWith(this.text)){
      this.text=last.text;
      // Move only file-independent Markdown. A code block's copy handler must
      // follow the current reader even while its visible source stays in place.
      if(last.fileIndependent&&!hasFiles&&!row.attachments?.length&&this.language===last.language)
        this.body=last.body;
    }
    this.body.__readReply=readText;
    this.reused=this.body!==body;
    this.fileIndependent=this.reused;
    node.__replyDisplay=this;
  }
  reader(hasFiles){
    const {body}=this;
    this.fileIndependent=!hasFiles&&!body.__chatAttachments?.length;
    return ()=>body.__readReply();
  }
  advance({text,next}){
    this.complete=next===null;
    // A differing prefix is an edit. A final chunk can also confirm a deletion.
    if(this.text===text||next!==null&&this.text.startsWith(text))return false;
    this.text=text;return true;
  }
}

// Transport chunks are an implementation detail. Only body identity/version and
// the server's Unicode offsets may advance a reply; never concatenate stale edits.
async function readCompleteChatMessage({row,read,current,initial,onPart}){
  let result=initial?.version===row.version?initial:null;
  if(result?.next===null)return result;
  let offset=result?.next||0,painted=0,nextPaint=0;
  while(current()){
    let part;
    try{part=await read(offset);}
    catch(error){
      if(!current()||error.code==='sync_cursor_changed'&&error.refreshing)return null;
      throw error;
    }
    if(!current())return null;
    if(!part||part.key!==row.key||part.version!==row.version||part.offset!==offset||
       part.next!==null&&(!Number.isInteger(part.next)||part.next<=offset))
      throw Error(window.BridgeI18n?.t('读取完整正文失败，请重试')||'读取完整正文失败，请重试');
    result={...result,...part,text:(offset?result?.text||'':'')+part.text};
    // Keep every resume cursor. Rebuilding the growing Markdown document on
    // each chunk is quadratic. Attachments belong to the same body version.
    const start=Date.now();
    const paint=painted<65536||part.next===null||part.files?.length>0||start>=nextPaint;
    onPart?.(result,part,paint);
    if(paint){
      painted=result.text.length;
      // Leave more time for input and network work after expensive layouts.
      const end=Date.now();
      nextPaint=end+Math.max(1000,(end-start)*8);
    }
    if(part.next===null)return result;
    offset=part.next;
  }
  return null;
}

// Only a send initiated in this viewport can move it. A newer reading gesture wins over a slow receipt.
function trackChatSend(viewport){
  const controller=new AbortController(),cancel=()=>controller.abort();
  for(const type of ['pointerdown','wheel','keydown'])viewport.addEventListener(type,cancel,{passive:true,signal:controller.signal});
  return {cancel,accepted:result=>!controller.signal.aborted&&['accepted','queued','ready'].includes(result?.status)&&
    !result.duplicate&&!!viewport.clientHeight&&!document.hidden&&window.BridgeChatForeground!==false};
}

window.BridgeChatReading={trackSend:trackChatSend,feedback:options=>new ChatReadingFeedback(options),complete(options){
    const task=readCompleteChatMessage(options),node=options.node;
    if(!node)return task;
    node.__replyPending=task;
    return task.finally(()=>{if(node.__replyPending===task)delete node.__replyPending;});
  },
  reply:(...args)=>new ChatReplyDisplay(...args)};
