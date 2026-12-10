'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {bind}=require('../web/shared/splitter.js');

for(const axis of ['x','y'])test('shared '+axis+' splitter keeps capture, keyboard access and cancellation',()=>{
  let capture=null,value=.5,enabled=true;const dragging=[];
  const handle={setPointerCapture:id=>capture=id,hasPointerCapture:id=>capture===id,releasePointerCapture:()=>capture=null};
  const dispose=bind({handle,container:{getBoundingClientRect:()=>({left:100,top:200,width:1000,height:500})},axis:()=>axis,getRatio:()=>value,setRatio:v=>value=Math.max(.2,Math.min(.8,v)),enabled:()=>enabled,onDrag:v=>dragging.push(v)});
  const event={button:0,pointerId:1,clientX:800,clientY:550,preventDefault(){this.prevented=true;}};
  handle.onpointermove(event);assert.equal(value,.5);
  handle.onpointerdown({...event,button:2});assert.equal(capture,null);
  handle.onpointerdown(event);assert.equal(capture,1);assert.equal(event.prevented,true);
  handle.onpointerdown({...event,pointerId:2});handle.onpointerup({...event,pointerId:2});assert.equal(capture,1);
  handle.onpointermove({...event,pointerId:2});assert.equal(value,.5);
  handle.onpointermove(event);assert.equal(value,.7);
  handle.onpointermove({...event,clientX:4000,clientY:4000});assert.equal(value,.8);
  handle.onpointercancel(event);assert.equal(capture,null);assert.deepEqual(dragging,[true,false]);
  handle.onpointermove(event);assert.equal(value,.8);
  handle.onkeydown({...event,key:'Home'});assert.equal(value,.5);
  handle.onkeydown({...event,key:axis==='x'?'ArrowLeft':'ArrowUp'});assert.equal(value,.475);
  handle.onkeydown({...event,key:axis==='x'?'ArrowRight':'ArrowDown'});assert.equal(value,.5);
  enabled=false;handle.onpointerdown(event);handle.onkeydown({...event,key:'Home'});assert.equal(capture,null);
  enabled=true;handle.onpointerdown(event);dispose();assert.equal(capture,null);assert.equal(handle.onpointermove,null);assert.equal(dragging.at(-1),false);
});
