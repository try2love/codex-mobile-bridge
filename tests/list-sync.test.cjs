'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');

function fixture(){
  let now=0,id=0,calls=0,ready=true,visible=true,refresh=async()=>{};
  const timers=new Map(),frames=new Map(),events={};
  const node=()=>({hidden:true,textContent:'',scrollTop:0,style:{setProperty(key,value){this[key]=value;}},classList:{values:new Set(),add(key){this.values.add(key);},remove(key){this.values.delete(key);},toggle(key,on){on?this.add(key):this.remove(key);}},setAttribute(key,value){this[key]=value;},addEventListener(type,fn){(events[type]??=[]).push(fn);}});
  const root=node(),status=node();root.children=[];let writes=0,text='';Object.defineProperty(status,'textContent',{get:()=>text,set:value=>{writes++;text=value;}});
  const context=vm.createContext({BridgeI18n:{t:value=>value},document:{hidden:false,addEventListener(){}},window:{addEventListener(){}},
    setTimeout:(fn,delay)=>{timers.set(++id,{fn,at:now+delay});return id;},clearTimeout:key=>timers.delete(key),requestAnimationFrame:fn=>{frames.set(++id,fn);return id;},cancelAnimationFrame:key=>frames.delete(key)});
  vm.runInContext(fs.readFileSync(require.resolve('../web/features/chat/list-sync.js'),'utf8'),context);
  const sync=new (vm.runInContext('ListSync',context))({root,status,visible:()=>visible,ready:()=>ready,refresh:async()=>{calls++;return await refresh();}});
  const frame=()=>{const tasks=[...frames.values()];frames.clear();for(const fn of tasks)fn();};
  const advance=ms=>{const end=now+ms;while(true){const next=[...timers].filter(([,timer])=>timer.at<=end).sort((a,b)=>a[1].at-b[1].at)[0];if(!next)break;now=next[1].at;timers.delete(next[0]);next[1].fn();}now=end;};
  const touch=(type,y,x=30,count=1)=>{const event={touches:['touchend','touchcancel'].includes(type)?[]:Array.from({length:count},()=>({clientX:x,clientY:y})),preventDefault(){this.prevented=true;}};for(const fn of events[type]||[])fn(event);return event;};
  return {sync,root,status,frame,advance,touch,get calls(){return calls;},get writes(){return writes;},setReady:value=>{ready=value;},setVisible:value=>{visible=value;},setRefresh:fn=>{refresh=fn;}};
}
const settled=()=>new Promise(setImmediate);

test('incomplete list reads reach the subscription retry without claiming refresh success',async()=>{
  const ui=fixture();ui.setRefresh(async()=>false);
  assert.equal(await ui.sync.invalidate(),false);assert.doesNotMatch(ui.status.textContent,/已更新/);
  ui.setRefresh(async()=>{throw Error('temporary failure');});assert.equal(await ui.sync.invalidate(),false);
  ui.setRefresh(async()=>true);assert.notEqual(await ui.sync.invalidate(),false);
});

test('an update arriving during a pending list read remains retryable after both reads fail',async()=>{
  const ui=fixture();let reject;ui.setRefresh(()=>new Promise((_,fail)=>reject=fail));
  const pending=ui.sync.update();assert.equal(await ui.sync.invalidate(),false);
  ui.setRefresh(async()=>{throw Error('second temporary failure');});reject(Error('first temporary failure'));
  await pending;await settled();assert.equal(ui.calls,2);assert.equal(ui.sync.busy,false);
  ui.setRefresh(async()=>true);assert.notEqual(await ui.sync.invalidate(),false);assert.equal(ui.calls,3);
});

test('pull feedback is coalesced per frame and only changes text at the release threshold',()=>{
  const ui=fixture();ui.touch('touchstart',20);
  for(let y=32;y<=70;y++)ui.touch('touchmove',y);
  assert.equal(ui.writes,0);ui.frame();assert.equal(ui.writes,1);assert.match(ui.status.textContent,/下拉/);
  for(let y=71;y<=90;y++)ui.touch('touchmove',y);
  ui.frame();assert.equal(ui.writes,1);
  ui.touch('touchmove',110);ui.frame();assert.equal(ui.writes,2);assert.match(ui.status.textContent,/松开/);
});

test('successful refresh dismisses its hint within 800ms and resets pull offset',async()=>{
  const ui=fixture();await ui.sync.update(true);assert.match(ui.status.textContent,/已更新/);
  ui.advance(800);assert.equal(ui.status.hidden,true);assert.equal(ui.root.style['--list-pull'],'0px');
});

test('a new pull is not hidden by the previous success timer and background refresh waits for release',async()=>{
  const ui=fixture();await ui.sync.update(true);ui.advance(400);
  ui.touch('touchstart',20);ui.touch('touchmove',110);ui.frame();
  await ui.sync.update();assert.equal(ui.calls,1);
  ui.advance(3000);assert.equal(ui.status.hidden,false);assert.match(ui.status.textContent,/松开/);
  ui.touch('touchend',110);await settled();assert.equal(ui.calls,2);
});

test('cancelling, reversing or switching to multiple fingers never refreshes or leaves stale feedback',async()=>{
  for(const end of ['cancel','reverse','multi','multiStart','horizontal']){
    const ui=fixture();ui.touch('touchstart',20);ui.touch('touchmove',110);ui.frame();
    if(end==='cancel')ui.touch('touchcancel',110);
    if(end==='reverse')ui.touch('touchmove',25);
    if(end==='multi')ui.touch('touchmove',110,30,2);
    if(end==='multiStart')ui.touch('touchstart',110,30,2);
    if(end==='horizontal')ui.touch('touchmove',110,180);
    ui.touch('touchend',110);ui.frame();ui.advance(800);await settled();
    assert.equal(ui.calls,0,end);assert.equal(ui.status.hidden,true,end);assert.equal(ui.root.style['--list-pull'],'0px',end);
  }
});

test('busy, hidden and unavailable lists reject pull gestures and failure remains retryable',async()=>{
  const ui=fixture();ui.setReady(false);ui.touch('touchstart',20);ui.touch('touchmove',110);ui.frame();assert.equal(ui.status.hidden,true);ui.touch('touchend',110);
  ui.setReady(true);ui.setVisible(false);ui.touch('touchstart',20);ui.touch('touchmove',110);ui.frame();assert.equal(ui.status.hidden,true);ui.touch('touchend',110);assert.equal(ui.calls,0);
  ui.setVisible(true);let finish;ui.setRefresh(()=>new Promise(resolve=>{finish=resolve;}));const pending=ui.sync.update(true);ui.touch('touchstart',20);ui.touch('touchmove',110);ui.touch('touchend',110);assert.equal(ui.calls,1);finish();await pending;
  ui.setRefresh(async()=>{throw Error('offline');});await ui.sync.update(true);ui.advance(5000);assert.equal(ui.status.hidden,false);assert.match(ui.status.textContent,/点击重试/);
  ui.setRefresh(async()=>{});ui.status.onclick();await settled();assert.equal(ui.calls,3);ui.advance(800);assert.equal(ui.status.hidden,true);
});

test('pulling in the middle of the list does not intercept normal scrolling',async()=>{
 const ui=fixture();ui.root.scrollTop=120;ui.touch('touchstart',20);const event=ui.touch('touchmove',120);ui.touch('touchend',120);ui.frame();await settled();assert.equal(event.prevented,undefined);assert.equal(ui.calls,0);assert.equal(ui.status.hidden,true);
});
test('only travel after reaching the top counts toward a refresh',async()=>{
  for(const top of [1,50,200]){
    const ui=fixture();ui.root.scrollTop=top;ui.touch('touchstart',10);
    assert.equal(ui.touch('touchmove',15).prevented,undefined);
    ui.root.scrollTop=0;
    const edge=30+top;
    ui.touch('touchmove',edge);ui.frame();assert.equal(ui.status.hidden,true);
    ui.touch('touchmove',edge+50);ui.frame();assert.match(ui.status.textContent,/下拉/);
    ui.touch('touchmove',edge+72);ui.frame();assert.match(ui.status.textContent,/松开/);
    ui.touch('touchend',edge+72);ui.touch('touchend',edge+72);await settled();
    assert.equal(ui.calls,1);
  }
});
test('ordinary scrolling does not block a pending read or convert inertia into a pull',async()=>{
  const ui=fixture();ui.root.scrollTop=110;ui.touch('touchstart',50);
  ui.root.scrollTop=8;await ui.sync.invalidate();assert.equal(ui.calls,1);
  ui.root.scrollTop=0;ui.touch('touchmove',200);ui.touch('touchend',200);
  await settled();assert.equal(ui.calls,1);
  ui.touch('touchstart',50);ui.touch('touchmove',48);ui.touch('touchmove',140);
  ui.setReady(false);ui.touch('touchend',140);await settled();assert.equal(ui.calls,1);
});
test('small finger jitter at the top still allows a pull, horizontal movement never does',async()=>{
  const ui=fixture();
  ui.root.scrollTop=1;ui.touch('touchstart',20);ui.touch('touchmove',22,60);
  ui.root.scrollTop=0;ui.touch('touchmove',80);ui.touch('touchmove',170);ui.touch('touchend',170);
  assert.equal(ui.calls,0);
  ui.touch('touchstart',20);ui.touch('touchmove',18);ui.touch('touchmove',110);ui.touch('touchend',110);
  await settled();assert.equal(ui.calls,1);
});
test('reset discards old feedback and keeps a newer refresh busy',async()=>{
 const ui=fixture();let finishOld,finishNew;ui.setRefresh(()=>new Promise(resolve=>finishOld=resolve));const old=ui.sync.update(true);ui.sync.reset();assert.equal(ui.status.hidden,true);
 ui.setRefresh(()=>new Promise(resolve=>finishNew=resolve));const current=ui.sync.update(true);finishOld();await old;assert.equal(ui.sync.busy,true);assert.match(ui.status.textContent,/正在刷新/);finishNew();await current;assert.equal(ui.sync.busy,false);assert.match(ui.status.textContent,/已更新/);
});

test('transient automatic failures preserve an old list quietly, then offer retry',async()=>{
 const ui=fixture();ui.root.children.push({});ui.setRefresh(async()=>{throw Error('offline');});
 await ui.sync.update();await ui.sync.update();assert.equal(ui.status.hidden,true);
 await ui.sync.update();assert.equal(ui.status.hidden,false);assert.match(ui.status.textContent,/点击重试/);
 ui.setRefresh(async()=>{});await ui.sync.update();ui.advance(200);assert.equal(ui.status.hidden,true);
});

test('manual failure clears on another authoritative success and auth failure uses login flow',async()=>{
 const ui=fixture();ui.root.children.push({});ui.setRefresh(async()=>{throw Error('offline');});await ui.sync.update(true);assert.equal(ui.status.hidden,false);
 ui.sync.acknowledgeSuccess();ui.advance(200);assert.equal(ui.status.hidden,true);
 ui.setRefresh(async()=>{throw Object.assign(Error('login'),{status:401});});await ui.sync.update(true);assert.equal(ui.status.hidden,false);ui.advance(200);assert.equal(ui.status.hidden,true);
});

test('automatic success hides an old error when the list reader acknowledges success before returning',async()=>{
 const ui=fixture();ui.root.children.push({});ui.setRefresh(async()=>{throw Error('offline');});await ui.sync.update(true);assert.equal(ui.status.hidden,false);
 ui.setRefresh(async()=>{ui.sync.acknowledgeSuccess();});await ui.sync.update();ui.advance(200);
 assert.equal(ui.status.hidden,true);
});

test('stale refresh results never dismiss current feedback or claim success',async()=>{
 const ui=fixture();let finish;ui.setRefresh(()=>new Promise(resolve=>finish=resolve));const stale=ui.sync.update(true);ui.sync.reset();ui.setRefresh(async()=>{throw Error('new failure');});await ui.sync.update(true);finish(false);await stale;
 assert.equal(ui.status.hidden,false);assert.match(ui.status.textContent,/点击重试/);
});
