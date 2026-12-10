'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
function fixture(){
 const timers=new Map();let serial=0;
 const element=()=>{const classes=new Set();return {classList:{add:key=>classes.add(key),remove:key=>classes.delete(key),contains:key=>classes.has(key)},setAttribute(){},append(){},remove(){this.removed=true;}};};
 const context=vm.createContext({window:{},document:{createElement:element},setTimeout:fn=>{timers.set(++serial,fn);return serial;},clearTimeout:id=>timers.delete(id)});
 vm.runInContext(fs.readFileSync('web/features/chat/reading-state.js','utf8'),context);
 return {...context.window.BridgeChatReading,tick(){const jobs=[...timers.values()];timers.clear();jobs.forEach(fn=>fn());}};
}
test('quick refresh stays silent and a delayed refresh changes label when cache arrives',()=>{
 const f=fixture();let content=false,retries=0;
 const hint=f.feedback({viewport:{prepend(){}},hasContent:()=>content,retry:()=>retries++});
 hint.begin();hint.finish();f.tick();assert.equal(hint.root.classList.contains('is-visible'),false);
 hint.begin();f.tick();assert.equal(hint.button.textContent,'正在加载…');
 content=true;hint.contentChanged();assert.equal(hint.button.textContent,'正在刷新…');
 hint.button.onclick();assert.equal(retries,0);
 hint.fail();assert.equal(hint.button.disabled,false);hint.button.onclick();assert.equal(retries,1);
 hint.begin();hint.dispose();f.tick();assert.equal(hint.root.removed,true);
});
test('live synchronization stays quiet but its failed read remains retryable',()=>{
 const f=fixture();let retries=0;
 const hint=f.feedback({viewport:{prepend(){}},hasContent:()=>true,retry:()=>retries++});
 hint.begin('live');f.tick();assert.equal(hint.root.classList.contains('is-visible'),false);
 hint.fail();hint.button.onclick();assert.equal(retries,1);
 hint.begin('live');f.tick();assert.equal(hint.root.classList.contains('is-visible'),true,'keep the failure until recovery is verified');
 hint.finish();assert.equal(hint.root.classList.contains('is-visible'),false);
 hint.begin('manual');f.tick();assert.equal(hint.button.textContent,'正在刷新…');
});
test('complete reply reads all Unicode chunks automatically and resumes partial progress',async()=>{
 const f=fixture(),row={key:'answer',version:'v1'},texts=['开头🧭','中文内容\n'.repeat(8000),'完整结尾'],calls=[],rendered=[];
 let offset=0;const parts=texts.map((text,index)=>{const at=offset;offset+=Array.from(text).length;return {...row,text,offset:at,next:index===texts.length-1?null:offset};});
 const initial={...parts[0]};
 const result=await f.complete({row,initial,current:()=>true,read:async offset=>{calls.push(offset);return parts.find(p=>p.offset===offset);},onPart:value=>rendered.push(value.text)});
 assert.equal(result.text,texts.join(''));assert.equal(result.next,null);assert.deepEqual(calls,parts.slice(1).map(p=>p.offset));assert.equal(rendered.at(-1),texts.join(''));
});
test('a switched chat or changed row cannot receive late body chunks',async()=>{
 const f=fixture(),row={key:'answer',version:'v1'};let active=true,painted=0;
 const result=await f.complete({row,current:()=>active,read:async()=>{active=false;return {...row,offset:0,text:'stale',next:null};},onPart:()=>painted++});
 assert.equal(result,null);assert.equal(painted,0);
 for(const part of [{key:'other',version:'v1',offset:0,next:null},{key:'answer',version:'v2',offset:0,next:null},{...row,offset:2,next:null},{...row,offset:0,next:0}]){
  await assert.rejects(f.complete({row,current:()=>true,read:async()=>({...part,text:'invalid'}),onPart:()=>painted++}));
 }
 assert.equal(painted,0);
});
