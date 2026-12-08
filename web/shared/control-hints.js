'use strict';
(() => {
  const selector='.message-actions button[aria-label],.wb-workspace-entry,[data-workspace-tool],[data-control-hint]';
  let trigger,tip,timer,title;
  function hide(){
    clearTimeout(timer);
    if(trigger){if(title)trigger.title=title;const ids=(trigger.getAttribute('aria-describedby')||'').split(/\s+/).filter(id=>id&&id!=='bridge-control-hint');if(ids.length)trigger.setAttribute('aria-describedby',ids.join(' '));else trigger.removeAttribute('aria-describedby');}
    const old=tip;if(old){old.id='';old.classList.remove('is-visible');setTimeout(()=>old.remove(),120);}
    trigger=tip=null;title='';
  }
  function show(target){
    const next=target.closest?.(selector);if(next===trigger)return;hide();if(!next||next.disabled)return;
    trigger=next;title=next.title;next.removeAttribute('title');
    timer=setTimeout(()=>{
      if(trigger!==next||!next.isConnected)return;
      tip=document.createElement('div');tip.className='bridge-control-hint';tip.id='bridge-control-hint';tip.setAttribute('role','tooltip');tip.textContent=next.getAttribute('aria-label')||next.dataset.controlHint;
      (next.closest('dialog[open]')||document.body).append(tip);next.setAttribute('aria-describedby',[next.getAttribute('aria-describedby'),tip.id].filter(Boolean).join(' '));
      const r=next.getBoundingClientRect(),b=tip.getBoundingClientRect();tip.style.left=Math.max(8,Math.min(innerWidth-b.width-8,r.left+(r.width-b.width)/2))+'px';tip.style.top=(r.top>b.height+12?r.top-b.height-8:Math.min(innerHeight-b.height-8,r.bottom+8))+'px';
      requestAnimationFrame(()=>tip?.classList.add('is-visible'));
    },250);
  }
  document.addEventListener('pointerover',e=>{if(e.pointerType==='mouse')show(e.target);});
  document.addEventListener('pointerout',e=>{if(trigger&&!trigger.contains(e.relatedTarget))hide();});
  document.addEventListener('focusin',e=>{if(e.target.matches?.(':focus-visible'))show(e.target);});
  document.addEventListener('focusout',hide);document.addEventListener('pointerdown',hide,true);
  document.addEventListener('scroll',hide,true);window.addEventListener('resize',hide);window.addEventListener('blur',hide);
  document.addEventListener('keydown',e=>{if(e.key==='Escape'&&tip){e.preventDefault();e.stopPropagation();hide();}},true);
})();
