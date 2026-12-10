'use strict';

// Reading feedback belongs to the viewport, not to the paginated transcript.
class ChatReadingFeedback {
  constructor({viewport,hasContent,retry}){
    this.hasContent=hasContent;
    this.root=document.createElement('div');this.root.className='chat-reading-feedback';
    this.root.setAttribute('role','status');this.root.setAttribute('aria-live','polite');
    this.button=document.createElement('button');this.button.type='button';this.button.className='plain';
    this.button.onclick=()=>{if(this.state==='error')retry();};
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
  finish(){clearTimeout(this.timer);this.state=null;this.root.classList.remove('is-visible');}
  fail(){clearTimeout(this.timer);this.state='error';this.render();}
  dispose(){this.disposed=true;clearTimeout(this.timer);this.root.remove();}
}

// Transport chunks are an implementation detail. Only body identity/version and
// the server's Unicode offsets may advance a reply; never concatenate stale edits.
async function readCompleteChatMessage({row,read,current,initial,onPart}){
  let result=initial?.version===row.version?initial:null;
  if(result?.next===null)return result;
  let offset=result?.next||0;
  while(current()){
    const part=await read(offset);
    if(!current())return null;
    if(!part||part.key!==row.key||part.version!==row.version||part.offset!==offset||
       part.next!==null&&(!Number.isInteger(part.next)||part.next<=offset))
      throw Error(window.BridgeI18n?.t('读取完整正文失败，请重试')||'读取完整正文失败，请重试');
    result={...result,...part,text:(offset?result?.text||'':'')+part.text};
    onPart?.(result,part);
    if(part.next===null)return result;
    offset=part.next;
  }
  return null;
}

window.BridgeChatReading={feedback:options=>new ChatReadingFeedback(options),complete:readCompleteChatMessage};
