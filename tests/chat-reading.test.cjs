'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
function fixture(){
 const timers=new Map();let serial=0;
 const element=()=>{const classes=new Set();return {classList:{add:key=>classes.add(key),remove:key=>classes.delete(key),contains:key=>classes.has(key)},setAttribute(){},append(){},remove(){this.removed=true;}};};
 const context=vm.createContext({window:{},AbortController,document:{createElement:element},setTimeout:fn=>{timers.set(++serial,fn);return serial;},clearTimeout:id=>timers.delete(id)});
 vm.runInContext(fs.readFileSync('web/features/chat/reading-state.js','utf8'),context);
 return {...context.window.BridgeChatReading,tick(){const jobs=[...timers.values()];timers.clear();jobs.forEach(fn=>fn());}};
}
test('only a new successful send on the visible viewport can resume following',()=>{
 const f=fixture(),viewport=Object.assign(new EventTarget(),{clientHeight:600});
 const send=f.trackSend(viewport);
 for(const status of ['accepted','queued','ready'])assert.equal(send.accepted({status}),true);
 for(const status of ['ignored','unknown','uncertain','failed'])assert.equal(send.accepted({status}),false);
 assert.equal(send.accepted({status:'accepted',duplicate:true}),false);
 viewport.clientHeight=0;assert.equal(send.accepted({status:'accepted'}),false);
 viewport.clientHeight=600;send.cancel();assert.equal(send.accepted({status:'queued'}),false);
 for(const type of ['pointerdown','wheel','keydown']){
   const late=f.trackSend(viewport);viewport.dispatchEvent(new Event(type));
   assert.equal(late.accepted({status:'accepted'}),false);
 }
});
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
test('reply display carries only a matching live prefix and never mutates body or preview data',()=>{
 const f=fixture(),row={key:'reply',turnId:'t',role:'assistant',text:'前缀🧭',truncated:true};
 const reply=(node,old,timeline)=>f.reply({node,body:{}},old,timeline);
 const timeline={sync:{clearRevision:1,value:{draftAccountIdentity:'a'}}};
 const node=(overrides={})=>({__chatMessage:{...row,...overrides}});
 const old=node({version:'v1'}),prior=reply(old,null,timeline);
 prior.advance({text:'前缀🧭，原有末尾',next:null});
 const current=node({version:'v2'}),shown=reply(current,old,timeline);
 assert.equal(shown.text,prior.text);assert.equal(current.__chatMessage.text,row.text);
 const part={text:'前缀🧭，',next:4};
 assert.equal(shown.advance(part),false);assert.equal(part.text,'前缀🧭，');
 assert.equal(shown.advance({...part,next:null}),true);assert.equal(shown.text,part.text);
 for(const change of [{turnId:'other'},{key:'other'},{kind:'other'},{truncated:false},{offlinePartial:true},{text:''},{text:'改写'}])
   assert.equal(reply(node(change),old,timeline).text,change.text??row.text);
 assert.equal(reply(node(),old,{...timeline}).text,row.text);
 timeline.sync.value.draftAccountIdentity='b';assert.equal(reply(node(),old,timeline).text,row.text);
 timeline.sync.value.draftAccountIdentity='a';timeline.sync.clearRevision++;assert.equal(reply(node(),old,timeline).text,row.text);
 timeline.sync.clearRevision--;timeline.cached=true;assert.equal(reply(node(),old,timeline).text,row.text);
 timeline.cached=false;timeline.syncTarget={offline:true};assert.equal(reply(node(),old,timeline).text,row.text);
});
test('file and attachment changes rebuild Markdown while plain code keeps the current reader',()=>{
 const {reply}=fixture(),timeline={};
 const make=(version,extra={})=>({node:{__chatMessage:{key:'reply',version,text:'abc',truncated:true,...extra}},body:{}});
 const first=make('a'),initial=reply(first,null,timeline,()=>1,0);
 const read=initial.reader(0);
 initial.advance({text:'abcdef',next:null});
 const next=make('b'),current=reply(next,first.node,timeline,()=>2,0);
 assert.equal(current.body,first.body);assert.equal(read(),2);
 assert.equal(reply(make('c'),next.node,timeline,()=>3,1).reused,false);
 assert.equal(reply(make('c',{attachments:[{type:'file'}]}),next.node,timeline,()=>3,0).reused,false);
 current.reader(1);
 assert.equal(reply(make('d'),next.node,timeline,()=>4,0).reused,false);
 assert.equal(read(),2);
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

test('a large reply keeps every resume offset without repainting every transport chunk',async()=>{
 const f=fixture(),row={key:'reply',version:'long'},chunk='a'.repeat(16000),count=128,painted=[],progress=[];
 const result=await f.complete({row,current:()=>true,read:async offset=>{
   const index=offset/chunk.length,last=index===count-1;
   return {...row,offset,text:last?'结尾🧭':chunk,next:last?null:offset+chunk.length,
     files:index===71?[{id:'extra'}]:[],attachments:[{id:'repeated'}]};
 },onPart:(detail,part,paint)=>{
   progress.push(detail.next);
   if(paint)painted.push(part.offset/chunk.length);
 }});
 assert.deepEqual(progress,Array.from({length:count},(_,i)=>i===count-1?null:(i+1)*chunk.length));
 assert.equal(result.text,chunk.repeat(count-1)+'结尾🧭');
 assert.equal(painted[0],0);assert.ok(painted.includes(71));assert.equal(painted.at(-1),count-1);
 assert.ok(painted.length<20);
});
