const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = fs.readFileSync(require.resolve('../shared/web/channel-link.js'), 'utf8');

const lan='http://192.168.1.10:8788',pub='https://test.example',other='https://temporary.example';
function fixture(menu={current:pub,rows:[{url:pub}],mode:'auto',localNetwork:false}, fetcher=async()=>new Response('{}')) {
  let now = 0;
  const calls = [], timers = new Map();
  const window = new EventTarget();
  const document = new EventTarget();
  document.documentElement = {classList:{toggle(){}}};
  window.fetch = fetcher;
  window.prompt = (_, action) => {if(action==='read')return JSON.stringify(menu);calls.push(action); return action.startsWith('verify:') ? 'started' : 'ok';};
  let serial = 0;
  vm.runInNewContext(source, {window, document, location:new URL(menu.current),
    performance:{now:()=>now}, setTimeout:(fn,ms)=>{timers.set(++serial,{fn,at:now+ms});return serial;},
    clearTimeout:id=>timers.delete(id), URL, Request, Response, Headers, Event, DOMException, AbortController, ReadableStream,
    csrf:'fixture-csrf'});
  function advance(ms) {
    now += ms;
    for (const [id, t] of timers) if (now>=t.at) {timers.delete(id);t.fn();}
  }
  return {link:window.BridgeChannelLink, window, document, calls, advance};
}

test('ordinary checks verify the current route and debounce an unconfirmed failure', () => {
  const {link,calls,advance} = fixture();
  link.check();link.check();link.result(1,true);
  link.check();link.result(2,false);link.check();
  assert.deepEqual(calls,['verify:1','verify:2']);
  advance(1200);link.result(3,true);
  assert.equal(link.down,false);
  assert.deepEqual(calls,['verify:1','verify:2','verify:3']);
});

test('confirmed outage opens one incident, backs off, and ignores late probe completions', () => {
  const {link,calls,advance} = fixture();
  link.check();link.result(1,false);advance(1200);link.result(2,false);
  assert.equal(link.down,true);
  link.result(1,true);assert.equal(link.down,true);
  advance(6000);link.result(3,false);
  assert.deepEqual(calls.filter(v=>!v.startsWith('verify:')),['unreachable']);
  advance(12000);link.result(4,true);
  assert.equal(link.down,false);
  advance(60000);
  assert.equal(calls.at(-1),'verify:4');
});

test('on a healthy public route only an enabled LAN is considered on Wi-Fi; manual mode stays put',()=>{
  const menu={current:pub,rows:[{url:other},{url:lan},{url:pub}],mode:'auto',localNetwork:false};
  const {link,calls}=fixture(menu);
  link.check();link.result(1,true);
  menu.localNetwork=true;link.check('network');link.result(2,true);
  link.check('tick');link.result(3,true);
  menu.mode='manual';link.check('network');link.result(4,true);
  menu.mode='auto';menu.rows=menu.rows.filter(x=>x.url!==lan);
  link.check('network');link.result(5,true);
  assert.deepEqual(calls.filter(v=>!v.startsWith('verify:')),['prefer:'+JSON.stringify([lan])]);
});

test('on confirmed loss only a LAN can fail over to another public address',()=>{
  for(const [current,localNetwork,expected] of [[lan,false,[other,pub]],[pub,false,[]],[pub,true,[lan]]]){
    const {link,calls,advance}=fixture({current,localNetwork,mode:'auto',rows:[other,lan,pub].map(url=>({url}))});
    link.check();link.result(1,false);advance(1200);link.result(2,false);
    assert.equal(calls.at(-1),expected.length?'outage:'+JSON.stringify(expected):'unreachable');
  }
});

test('leaving Wi-Fi starts a verified public candidate without waiting for two LAN timeouts',()=>{
  const {link,calls}=fixture({current:lan,localNetwork:false,mode:'auto',rows:[lan,pub].map(url=>({url}))});
  link.check('network');
  assert.ok(calls.includes('retry:'+JSON.stringify([pub])), 'network loss must not wait 12s + 1.2s + 12s before checking the public route');
  assert.equal(link.down,false,'network change alone does not declare the gateway offline');
  assert.equal(link.address,lan,'the candidate still requires native proof and handoff');
});

test('a network change bypasses old confirmation and retry waits without duplicating a pending proof',()=>{
  for(const phase of ['pending','confirmation','backoff']){
    const {link,calls,advance}=fixture({current:lan,localNetwork:false,mode:'auto',rows:[lan,pub].map(url=>({url}))});
    link.check();
    if(phase!=='pending')link.result(1,false);
    if(phase==='backoff'){advance(1200);link.result(2,false);}
    const before=calls.length;
    link.check('network');
    assert.equal(calls[before],'retry:'+JSON.stringify([pub]),phase);
    assert.equal(calls.slice(before).filter(value=>value.startsWith('verify:')).length,phase==='pending'?0:1,phase);
    assert.equal(link.down,phase==='backoff','network availability never substitutes for a gateway proof');
  }
});

test('early network candidates respect manual mode, local availability, public-route pinning and background state',()=>{
  for(const [current,localNetwork,mode,hidden] of [[lan,false,'manual',false],[lan,true,'auto',false],[pub,false,'auto',false],[lan,false,'auto',true]]){
    const {link,document,calls}=fixture({current,localNetwork,mode,rows:[lan,pub,other].map(url=>({url}))});
    document.hidden=hidden;link.check('network');
    assert.equal(calls.some(value=>/^(?:prefer|outage|retry|unreachable)/.test(value)),false);
    assert.equal(link.down,false);
    if(hidden)assert.equal(calls.length,0);
  }
});

test('a verified handoff cancels a direct read even after its headers arrived',async()=>{
  let controller,signal;
  const f=fixture({current:lan,rows:[{url:lan}],mode:'auto',localNetwork:true},async(url,options)=>{
    if(url==='/api/auth')return new Response(JSON.stringify({authenticated:true,csrf:'fixture-csrf',mobileRoutes:{deviceId:'fixture-device'}}));
    signal=options.signal;
    return new Response(new ReadableStream({start(stream){controller=stream;stream.enqueue(new TextEncoder().encode('{"partial":'));signal.addEventListener('abort',()=>stream.error(new DOMException('Channel changed','AbortError')),{once:true});}}),{headers:{'Content-Type':'application/json'}});
  });
  f.window.prompt=(_,action)=>action==='ready:fixture-nonce'?'accepted':null;
  f.link.start();
  const response=await f.window.fetch(lan+'/api/sessions');
  const body=response.json().then(()=>null,error=>error);
  try{
    f.link.prepare(lan,'fixture-nonce','fixture-device');
    await new Promise(setImmediate);
    assert.equal(signal.aborted,true,'a partial old response must not block the next refresh indefinitely');
    assert.equal((await body).name,'AbortError');
  }finally{if(!signal.aborted)controller.error(new Error('fixture cleanup'));await body;}
});

test('completed and cancelled reads release their route while a submitted message is never aborted or replayed',async()=>{
  const calls=[];let posted;
  const f=fixture({current:lan,rows:[{url:lan}],mode:'auto',localNetwork:true},async(url,options)=>{
    if(url==='/api/auth')return new Response(JSON.stringify({authenticated:true,csrf:'fixture-csrf',mobileRoutes:{deviceId:'fixture-device'}}));
    calls.push({url,options});
    if(options.method==='POST')return new Promise(resolve=>posted=resolve);
    const result=new Response('{"ok":true}',{status:202,statusText:'Accepted',headers:{'Content-Type':'application/json','ETag':'fixture'}});
    Object.defineProperty(result,'url',{value:lan+'/api/sessions'});return result;
  });
  f.window.prompt=(_,action)=>action==='ready:fixture-nonce'?'accepted':null;f.link.start();
  const response=await f.window.fetch(lan+'/api/sessions');
  assert.equal(response.url,lan+'/api/sessions');assert.equal(response.status,202);assert.equal(response.statusText,'Accepted');
  assert.equal(response.headers.get('ETag'),'fixture');assert.deepEqual(await response.json(),{ok:true});
  const cancelled=await f.window.fetch(lan+'/api/sessions');await cancelled.body.cancel();
  const writeAbort=new AbortController(),write=f.window.fetch(lan+'/api/send',{method:'POST',body:'one message',signal:writeAbort.signal});
  f.link.prepare(lan,'fixture-nonce','fixture-device');await new Promise(setImmediate);
  assert.equal(calls.length,3);assert.equal(calls[0].options.signal.aborted,false);assert.equal(calls[1].options.signal.aborted,false);
  assert.equal(writeAbort.signal.aborted,false);assert.equal(calls[2].options.signal.aborted,false);
  posted(new Response('{}'));await write;assert.equal(calls.length,3);
});

test('successful foreground traffic suppresses a redundant timer proof but never a network-change check',async()=>{
  const {link,window,calls,advance}=fixture();link.start();link.check();link.result(1,true);
  advance(29000);await window.fetch(pub+'/api/sessions');link.check('tick');
  assert.deepEqual(calls.filter(v=>v.startsWith('verify:')),['verify:1']);link.check('network');
  assert.equal(calls.at(-1),'verify:2');link.result(2,true);
  advance(90000);await window.fetch(pub+'/api/sessions');link.check('tick');
  assert.equal(calls.at(-1),'verify:3');
});


test('successful protected GET or POST heals a false outage and enables LAN preference without reload', async()=>{
  for(const method of ['GET','POST']) {
    const menu={current:pub,rows:[{url:pub},{url:lan}],mode:'auto',localNetwork:false};
    const {link,window,calls,advance}=fixture(menu);link.start();
    link.check();link.result(1,false);advance(1200);link.result(2,false);
    assert.equal(link.down,true);menu.localNetwork=true;
    await window.fetch(pub+'/api/sessions', {method});
    assert.equal(link.down,false);
    assert.ok(calls.some(v=>v.startsWith('traffic:')));
    assert.ok(calls.includes('prefer:'+JSON.stringify([lan])));
  }
});
test('traffic invalidates older proof failure and public or rejected responses never heal an outage',async()=>{
  const f=fixture();f.link.start();f.link.check();await f.window.fetch(pub+'/api/sessions');
  f.link.result(1,false);f.advance(1200);assert.equal(f.calls.filter(v=>v.startsWith('verify:')).length,1);
  for(const [path,status] of [['auth',200],['connection/prove',200],['login',200],['pair',200],['sessions',401],['sessions',503]]){
    const {link,window,advance}=fixture(undefined,async()=>new Response('{}',{status}));link.start();
    link.check();link.result(1,false);advance(1200);link.result(2,false);
    await window.fetch(pub+'/api/'+path);assert.equal(link.down,true,path+' '+status);
  }
});

test('document-start routing preserves the cloud host installed before DOMContentLoaded', async () => {
  const local='http://127.0.0.1:41981', grant='b'.repeat(32), seen=[];
  const {window,link,calls}=fixture({current:local,rows:[]},async(input,options)=>{
    const request=new Request(input,options);
    seen.push([request.url,request.headers.get('X-CMB-Cloud-View')]);
    return new Response('{}');
  });
  // ArkWeb injects channel-link before the page parses the cloud host. The
  // mobile UI starts routing later, after the host has wrapped fetch.
  const host=fs.readFileSync(require.resolve('../shared/cloud/src/host.js'),'utf8');
  vm.runInNewContext(host,{window,URL,Request,Headers,location:new URL(local+'/#cmb-cloud='+grant),
    history:{replaceState(){}},sessionStorage:{setItem(){}}});
  link.start();link.check('network');
  await window.fetch(local+'/api/auth');
  await window.fetch('https://other.invalid/api/auth');
  assert.deepEqual(seen,[[local+'/api/auth',grant],['https://other.invalid/api/auth',null]]);
  assert.deepEqual(calls,[]);
});

test('the first failed verification starts a parallel race while the debounce only delays the down state', () => {
  const menu={current:lan,rows:[{url:lan},{url:other}],mode:'auto',localNetwork:true};
  const {link,calls,advance}=fixture(menu);
  link.check();link.result(1,false);
  assert.equal(link.down,false,'one failed proof does not declare an outage yet');
  assert.deepEqual(calls.filter(v=>/^(retry|outage):/.test(v)),['retry:'+JSON.stringify([other])],
    'candidates race as soon as the first proof fails, without waiting for a second 12s round');
  advance(1200);link.check();link.result(2,false);
  assert.equal(link.down,true);
  assert.equal(calls.at(-1),'outage:'+JSON.stringify([other]));
});

test('a routed GET that hangs on the current channel races candidates after five seconds', async () => {
  const menu={current:pub,rows:[{url:pub},{url:other},{url:lan}],mode:'auto',localNetwork:true};
  const {link,window,calls,advance}=fixture(menu);
  const popup={close(){}};window.open=()=>popup;
  const posted=[],port={postMessage(m){posted.push(m);},close(){}};
  window.prompt=(_,action)=>{calls.push(action);return action==='ready:n1'?'accepted':action==='read'?JSON.stringify(menu):'ok';};
  link.start();
  link.prepare(other,'n1','fixture-device');
  const event=new Event('message');
  Object.assign(event,{source:popup,origin:other,data:{kind:'bridge-route-ready',nonce:'n1',csrf:'fixture-csrf'},ports:[port]});
  window.dispatchEvent(event);
  assert.equal(link.address,other);
  const pending=window.fetch(pub+'/api/sessions');
  assert.equal(posted.length,1);
  advance(4999);
  assert.deepEqual(calls.filter(v=>v.startsWith('retry:')),[]);
  advance(1);
  assert.deepEqual(calls.filter(v=>v.startsWith('retry:')),['retry:'+JSON.stringify([lan])],
    'a request hanging past five seconds is evidence enough to probe other candidates');
  port.onmessage({data:{type:'error',id:posted[0].id},target:port});
  await pending.catch(()=>{});
});
