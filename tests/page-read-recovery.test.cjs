'use strict';
const {test}=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const tick=()=>new Promise(setImmediate);
const app=fs.readFileSync('web/shell/app.js','utf8');
function fixture(){
  const window=new EventTarget(),document=new EventTarget(),timers=new Map(),frames=new Map(),sockets=[],requests=[],notices=[],painted=[];
  let serial=0,authorized=true;
  document.hidden=false;
  window.requestAnimationFrame=fn=>{frames.set(++serial,fn);return serial;};window.cancelAnimationFrame=id=>frames.delete(id);
  const context=vm.createContext({window,document,Event,URL,URLSearchParams,TextEncoder,TextDecoder,AbortController,Error,
    location:new URL('https://fixture.invalid/'),navigator:{onLine:true},csrf:'fixture',hostUrl:x=>x,t:x=>x,timelineText:x=>x,
    setTimeout(fn,ms){timers.set(++serial,{fn,ms});return serial;},clearTimeout:id=>timers.delete(id),
    authLost(){authorized=false;window.BridgeUpdates.suspend();},
    WebSocket:class{constructor(){sockets.push(this);}send(){}close(){this.closed=true;}push(){this.onmessage({data:'{"changed":[0],"unavailable":[]}'});}},
    fetch(url,options){return new Promise(resolve=>requests.push({url,options,resolve}));},
  });
  for(const path of ['web/shared/page-lifecycle.js','web/shared/updates.js','web/features/chat/sync-transport.js'])vm.runInContext(fs.readFileSync(path,'utf8'),context);
  vm.runInContext(app.slice(app.indexOf('async function api('),app.indexOf('const workbench='))+'\nwindow.apiForTest=api;',context);
  const Type=vm.runInContext(fs.readFileSync('web/features/chat/timeline-sync.js','utf8')+';ChatTimelineSync',context);
  const host={abort:new AbortController(),active:()=>authorized,cached:false,following:false,status:value=>notices.push(value),renderSync:page=>painted.push(page.value?.meta?.revision)};
  const target={url:'/api/sessions/fixture/sync',updates:{kind:'session'},authorized:()=>authorized,request:window.apiForTest};
  const chat=new Type({host,target});chat.enabled=true;
  const page=revision=>({sourceVersion:String(revision),index:[],rows:[],turns:[],meta:{revision,connected:true,requests:[]}});
  chat.accept(page(0));chat.updates();window.BridgeUpdates.bind('fixture',()=>{authorized=false;});
  return {window,document,context,chat,notices,painted,requests,sockets,timers,page,
    async open(){const next=[...timers].find(([,x])=>x.ms===80);assert.ok(next);timers.delete(next[0]);next[1].fn();await tick();},
    async frame(){const next=[...frames.values()];frames.clear();for(const fn of next)fn();await tick();},
    respond(request,value,status=200){request.resolve({ok:status<400,status,json:()=>Promise.resolve(value)});},
    close(){chat.dispose();window.BridgeUpdates.suspend();},
  };
}

test('production subscription, sync transport and API resume after a cancelled navigation',async()=>{
  const f=fixture();await f.open();f.sockets[0].push();await tick();assert.equal(f.requests.length,1);
  let finishBody;f.respond(f.requests[0],new Promise(resolve=>finishBody=resolve));await tick();
  f.window.dispatchEvent(new Event('beforeunload'));
  assert.equal(f.requests[0].options.signal.aborted,true);assert.equal(f.sockets[0].closed,true);
  await f.frame();assert.equal(f.requests.length,1,'the body is still owned by one reader');
  finishBody(f.page(1));await tick();
  assert.deepEqual(f.painted,[0],'the cancelled body cannot update the page after recovery');
  assert.equal(f.requests.length,2,'resume preserves a pending refresh while the old read settles');
  f.respond(f.requests[1],f.page(2));await tick();
  assert.deepEqual(f.painted,[0,2]);assert.deepEqual(f.notices,[]);f.close();
});

test('rapid route changes keep one read active and eventually render the newest revision',async()=>{
  const f=fixture();await f.open();f.sockets[0].push();await tick();
  for(let i=0;i<5;i++)f.window.dispatchEvent(new Event('bridge-channel-changed'));
  await tick();assert.equal(f.requests.length,1);
  f.respond(f.requests[0],f.page(1));await tick();assert.equal(f.requests.length,2);
  f.respond(f.requests[1],f.page(2));await tick();assert.deepEqual(f.painted,[0,1,2]);f.close();
});

test('actual pagehide cannot be undone by native foreground or channel success',async()=>{
  const f=fixture();await f.open();
  f.window.dispatchEvent(new Event('pagehide'));
  f.window.dispatchEvent(new Event('bridge-chat-foreground'));f.window.dispatchEvent(new Event('bridge-channel-changed'));await f.frame();
  assert.equal(f.requests.length,0);assert.equal(f.timers.size,0);
  f.window.dispatchEvent(new Event('pageshow'));await f.open();f.sockets.at(-1).push();await tick();
  assert.equal(f.requests.length,1);f.respond(f.requests[0],f.page(1));await tick();f.close();
});

test('a resumed document may check auth but revoked authorization never restarts chat reads',async()=>{
  const f=fixture();await f.open();f.window.dispatchEvent(new Event('beforeunload'));await f.frame();
  const pending=f.window.apiForTest('/api/auth'),failure=assert.rejects(pending,{status:401});
  const auth=f.requests.find(request=>request.url==='/api/auth');assert.ok(auth);
  f.respond(auth,{error:'expired',authStatus:'expired'},401);await failure;await tick();
  const count=f.requests.length;
  f.window.dispatchEvent(new Event('bridge-channel-changed'));f.window.dispatchEvent(new Event('pageshow'));await f.frame();
  assert.equal(f.requests.length,count);assert.equal(f.timers.size,0);f.close();
});

test('background page restoration does not resume subscriptions until native foreground',async()=>{
  const f=fixture();await f.open();f.window.BridgeChatForeground=false;
  f.window.dispatchEvent(new Event('pagehide'));f.window.dispatchEvent(new Event('pageshow'));
  await f.frame();assert.equal(f.requests.length,0);assert.equal(f.timers.size,0);
  f.window.BridgeChatForeground=true;f.window.dispatchEvent(new Event('bridge-chat-foreground'));
  await f.open();f.sockets.at(-1).push();await tick();assert.equal(f.requests.length,1);
  f.respond(f.requests[0],f.page(1));await tick();f.close();
});

test('lifecycle cancellation is silent while genuine failures still reach the toast',()=>{
  const f=fixture(),node={hidden:true};
  f.document.querySelectorAll=()=>[];f.context.$=()=>node;
  vm.runInContext(app.slice(app.indexOf('function toast('),app.indexOf('function renderHostErrors(')),f.context);
  f.context.toast(Object.assign(Error('Page read cancelled'),{name:'AbortError',code:'page_read_cancelled'}));
  assert.equal(node.hidden,true);
  f.context.toast(Object.assign(Error('read timed out'),{name:'AbortError',code:'timeout'}));
  assert.equal(node.textContent,'read timed out');assert.equal(node.hidden,false);f.close();
});
