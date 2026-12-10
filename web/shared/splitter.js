'use strict';

// Shared pointer and keyboard interaction; each pane owns its limits and storage.
const BridgeSplitter=(()=>{
  function bind({handle,container,axis=()=> 'x',getRatio,setRatio,enabled=()=>true,onDrag=()=>{}}){
    let pointer=null;
    const finish=()=>{pointer=null;onDrag(false);};
    const release=()=>{if(pointer!==null&&handle.hasPointerCapture(pointer))handle.releasePointerCapture(pointer);finish();};
    handle.onpointerdown=event=>{
      if(event.button!==0||pointer!==null||!enabled())return;
      event.preventDefault();handle.focus?.({preventScroll:true});pointer=event.pointerId;handle.setPointerCapture(pointer);onDrag(true);
    };
    handle.onpointermove=event=>{
      if(pointer!==event.pointerId||!handle.hasPointerCapture(pointer))return;
      const bounds=container.getBoundingClientRect(),vertical=axis()==='y',size=vertical?bounds.height:bounds.width;
      if(size>0)setRatio(((vertical?event.clientY:event.clientX)-(vertical?bounds.top:bounds.left))/size);
    };
    handle.onpointerup=handle.onpointercancel=event=>{if(event.pointerId===pointer)release();};handle.onlostpointercapture=finish;
    handle.onkeydown=event=>{
      if(!enabled())return;
      const previous=axis()==='y'?'ArrowUp':'ArrowLeft',next=axis()==='y'?'ArrowDown':'ArrowRight';
      if(![previous,next,'Home'].includes(event.key))return;
      event.preventDefault();setRatio(event.key==='Home'?.5:getRatio()+(event.key===previous?-.025:.025));
    };
    return ()=>{release();for(const name of ['pointerdown','pointermove','pointerup','pointercancel','lostpointercapture','keydown'])handle['on'+name]=null;};
  }
  return {bind};
})();
if(typeof module!=='undefined')module.exports=BridgeSplitter;
