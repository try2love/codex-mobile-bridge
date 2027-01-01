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
  const context=vm.createContext({window, document, location:new URL(menu.current),
    performance:{now:()=>now}, setTimeout:(fn,ms)=>{timers.set(++serial,{fn,at:now+ms});return serial;},
    clearTimeout:id=>timers.delete(id), URL, Request, Response, Headers, Event, DOMException, AbortController, ReadableStream,
    csrf:'fixture-csrf'});
  vm.runInContext(source,context);
  function advance(ms) {
    now += ms;
    for (const [id, t] of timers) if (now>=t.at) {timers.delete(id);t.fn();}
  }
  return {link:window.BridgeChannelLink, window, document, calls, advance, context};
}

test('a silent route probes a verified candidate before a full proof timeout without declaring loss',()=>{
  for(const mode of ['auto','manual']){
    const f=fixture({current:lan,localNetwork:true,mode,rows:[lan,pub].map(url=>({url}))});
    f.link.check();f.advance(4000);
    assert.equal(f.calls.includes('retry:'+JSON.stringify([pub])),mode==='auto');
    assert.equal(f.link.down,false);assert.equal(f.link.address,lan);
    f.link.result(1,true);f.advance(12000);assert.equal(f.link.down,false);
  }
});
test('a stalled direct response is monitored through the body, never a write or a long poll',async()=>{
  for(const [path,method,expected] of [
    ['/api/sessions/t/sync?mode=recent','GET',true],['/api/sessions/t/sync?mode=body','HEAD',true],
    ['/api/sessions/t/sync?mode=watch','GET',false],['/api/updates','GET',false],
    ['/api/mobile/events?wait=30','GET',false],['/api/terminal/read?waitMs=10000','GET',false],
    ['/api/sessions/t/respond','POST',false]]){
    const f=handoverFixture(lan);
    let end;
    f.window.BridgeDirect.send=()=>new Promise(resolve=>end=resolve);
    const pending=f.window.fetch(lan+path,{method});
    let stream;
    if(method==='GET')end(new Response(new ReadableStream({start(controller){stream=controller;}})));
    await new Promise(setImmediate);f.advance(4000);
    assert.equal(f.calls.filter(call=>call.startsWith('verify:')).length,Number(expected),path);
    assert.equal(f.calls.some(call=>call.startsWith('retry:')),false,path);
    if(expected){f.link.result(1,true,20);f.advance(8000);assert.equal(f.link.switching,false);}
    assert.equal(f.link.down,false);
    if(stream)stream.close();else end(new Response(null));
    await (await pending).text();
  }
});
test('stalls are coalesced, background and canceled operations never start a race',async()=>{
  for(const mode of ['active','hidden','cancel','complete']){
    const f=handoverFixture(lan),abort=new AbortController(),pending=[];
    let ends=[];
    f.window.BridgeDirect.send=()=>new Promise(resolve=>ends.push(()=>resolve(new Response(null))));
    for(let i=0;i<6;i++)pending.push(f.window.fetch(lan+'/api/sessions',{signal:abort.signal}));
    if(mode==='hidden')f.document.hidden=true;
    if(mode==='cancel')abort.abort();
    if(mode==='complete'){ends.forEach(end=>end());await Promise.all(pending);}
    f.advance(4100);
    assert.equal(f.calls.filter(call=>call.startsWith('verify:')).length,mode==='active'?1:0,mode);
    ends.forEach(end=>end());await Promise.allSettled(pending);
  }
});
test('a slow history read cannot move a healthy route or interrupt a parallel response',async()=>{
  for(const proof of ['activity','request','verification','silent']){
    const f=handoverFixture(lan);
    let end;
    f.window.BridgeDirect.send=url=>url.includes('/sync?')?new Promise(resolve=>end=resolve):Promise.resolve(new Response(null));
    const pending=f.window.fetch(lan+'/api/sessions/t/sync?mode=older&limit=100');
    f.advance(2500);
    if(proof==='activity')f.link.activity();
    if(proof==='request')await f.window.fetch(lan+'/api/sessions');
    f.advance(1500);
    if(proof==='verification')f.link.result(1,true,12);
    f.advance(4000);
    assert.equal(f.calls.some(v=>v.startsWith('retry:')),proof==='silent',proof);
    assert.equal(f.calls.some(v=>v.startsWith('verify:')),['silent','verification'].includes(proof),proof);
    end(new Response('ok'));assert.equal(await (await pending).text(),'ok');
  }
});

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

test('a stalled peer is covered before headers and during body reads without redirecting writes',async()=>{
  for(const stage of ['headers','body','write']){
    const f=qualityFixture(lan),popup={},posted=[],original=f.window.prompt;
    const port={postMessage:m=>posted.push(m),close:()=>{}};
    f.window.open=()=>popup;
    f.window.prompt=(key,action)=>action==='ready:away'?'accepted':original(key,action);
    f.link.start();f.link.prepare(pub,'away','mobile');
    f.menu.current=pub;
    f.window.dispatchEvent(Object.assign(new Event('message'),{origin:pub,source:popup,
      data:{kind:'bridge-route-ready',nonce:'away',csrf:'fixture-csrf'},ports:[port]}));
    assert.equal(f.link.address,pub);
    const signal=new AbortController();
    const answer=f.window.fetch(lan+'/api/sessions',{signal:signal.signal,method:stage==='write'?'POST':'GET'})
      .then(r=>r.text()).catch(e=>e.name);
    await new Promise(setImmediate);
    const id=posted[0].id;
    if(stage==='body')port.onmessage({target:port,data:{type:'head',id,status:200,headers:[],body:true}});
    await new Promise(setImmediate);f.advance(4000);
    assert.equal(f.calls.some(call=>call.startsWith('verify:')),stage!=='write',stage);
    assert.equal(f.calls.includes('retry:'+JSON.stringify([lan])),false,stage);
    signal.abort();assert.equal(await answer,'AbortError');
    assert.equal(posted.filter(m=>m.type==='fetch').length,1);
  }
});
test('non-cooperative readers cannot deliver a stale body after a verified move',async()=>{
  const f=handoverFixture(lan),send=f.window.BridgeDirect.send;
  let cancelled=0;
  f.window.BridgeDirect.send=(path,options,nonce)=>nonce?send():Promise.resolve(new Response(
    new ReadableStream({cancel(){cancelled++;}})));
  const r=await f.window.fetch(lan+'/api/sessions');
  const outcome=r.text().catch(e=>e.name);
  await f.move(pub);
  assert.equal(await outcome,'AbortError');assert.equal(cancelled,1);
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

function qualityFixture(current=pub){
  const menu={current,localNetwork:true,mode:'auto',rows:[pub,other,lan].map(url=>({url}))};
  const f=fixture(menu);let id=0;
  const proof=ms=>{f.link.check();f.link.result(++id,ms>=0,ms);};
  return {...f,menu,proof};
}

test('automatic preference requires a stable LAN or a clear gain and forgets stale measurements',()=>{
  const f=qualityFixture();
  f.proof(160);
  assert.equal(f.link.sample(lan,150),false);
  assert.equal(f.link.sample(lan,20),false,'the new route still has high jitter');
  assert.equal(f.link.sample(lan,-1),false);
  assert.equal(f.link.sample(lan,10),false,'one quick reply cannot erase a recent failure');
  f.advance(180001);
  assert.equal(f.link.sample(lan,10),true);
  f.menu.mode='manual';assert.equal(f.link.sample(lan,10),false);
  f.menu.mode='auto';f.menu.localNetwork=false;assert.equal(f.link.sample(lan,10),false);
  f.menu.localNetwork=true;f.menu.rows=f.menu.rows.filter(row=>row.url!==lan);
  assert.equal(f.link.sample(lan,10),false);
  assert.equal(f.link.sample(other,10),false);
  assert.equal(f.link.sample(pub,10),false);
});

test('only persistent slow verified LAN challenges open a bounded alternate race, never a single long request',()=>{
  const f=qualityFixture(lan),races=()=>f.calls.filter(v=>v.startsWith('adaptive:'));
  f.proof(920);assert.equal(races().length,0);
  f.advance(30000);f.proof(980);assert.deepEqual(races(),['adaptive:'+JSON.stringify([pub,other])]);
  assert.equal(f.link.sample(pub,875),false);
  assert.equal(f.link.sample(other,120),true);
  f.advance(30000);f.proof(1100);assert.equal(races().length,1);
  f.advance(61000);f.proof(1160);assert.equal(races().length,2);
  f.proof(35);assert.equal(f.link.sample(other,20),false,'a recovered LAN cancels the recommendation');
  f.menu.mode='manual';f.advance(92000);f.proof(1100);f.proof(1300);
  assert.equal(races().length,2);
  assert.equal(f.link.down,false);
});

test('foreground event traffic can skip idle probes but cannot grant trust or mask an outage',()=>{
  const f=qualityFixture(lan);f.proof(16);
  for(let i=1;i<=3;i++){f.advance(29990);f.link.activity();f.advance(10);f.link.check('tick');}
  assert.deepEqual(f.calls,['verify:1','verify:2']);
  f.link.result(2,false);f.link.activity();f.advance(1200);f.link.result(3,false);
  assert.ok(f.link.down);f.link.activity();assert.ok(f.link.down);
  f.window.BridgeCloudWorkbench=true;assert.equal(f.link.sample(pub,12),false);
});

test('a response from the former route settles the write once without healing the new route',async()=>{
  let finish,posts=0;
  const menu={current:lan,localNetwork:true,mode:'auto',rows:[{url:lan}]};
  const f=fixture(menu,async url=>{
    if(url==='/api/auth')return new Response(JSON.stringify({authenticated:true,csrf:'fixture-csrf',mobileRoutes:{deviceId:'fixture-device'}}));
    ++posts;return new Promise(resolve=>{finish=resolve;});
  });
  const prompt=f.window.prompt;
  f.window.prompt=(key,value)=>value==='ready:nonce'?'accepted':prompt(key,value);
  f.link.start();const response=f.window.fetch(lan+'/api/send',{method:'POST',body:'once'});
  f.link.prepare(lan,'nonce','fixture-device');await new Promise(setImmediate);
  f.link.check();f.link.result(2,false);f.advance(1200);f.link.result(3,false);
  assert.ok(f.link.down);finish(new Response('done'));
  assert.equal(await (await response).text(),'done');assert.equal(posts,1);assert.ok(f.link.down);
  assert.equal(f.calls.some(call=>call.startsWith('traffic:')),false);
});

test('a moderate LAN sample cannot claim a relative gain without a fresh public baseline',()=>{
  const f=qualityFixture();
  assert.equal(f.link.sample(lan,135),false);
  f.proof(200);
  assert.equal(f.link.sample(lan,135),true);
  f.advance(180001);
  assert.equal(f.link.sample(lan,135),false);
  assert.equal(qualityFixture().link.sample(lan,80),true);
});

function handoverFixture(current=lan) {
  const f=qualityFixture(current), prompt=f.window.prompt, commits=[];
  const reply={authenticated:true,trustedDevice:true,csrf:'fixture-csrf',mobileRoutes:{deviceId:'mobile'}};
  f.window.prompt=(key,action)=>action.startsWith('ready:')?'accepted':prompt(key,action);
  f.window.BridgeDirect={
    send:async()=>new Response(JSON.stringify(reply)),
    select:nonce=>{commits.push(nonce);f.menu.current=nonce==='home'?lan:pub;}
  };
  f.window.BridgeRelayPath=path=>path;
  const move=async url=>{f.link.prepare(url,url===lan?'home':'away','mobile');await new Promise(setImmediate);};
  const preferences=()=>f.calls.filter(c=>c.startsWith('prefer:'));
  f.link.start();
  return {...f,commits,move,preferences};
}

test('a real network return bypasses performance dwell and old failure samples in both directions',async()=>{
  const f=handoverFixture();
  f.link.sample(lan,-1);
  f.menu.localNetwork=false;f.link.check('network');
  assert.ok(f.calls.includes('retry:'+JSON.stringify([pub,other])));
  await f.move(pub);
  f.advance(5000);
  f.menu.localNetwork=true;f.link.check('network');
  assert.deepEqual(f.preferences(),['prefer:'+JSON.stringify([lan])]);
  assert.equal(f.link.sample(lan,125),true,'a verified healthy LAN should regain priority even before a public timing arrives');
  await f.move(lan);
  f.advance(30000);f.link.check('tick');
  assert.deepEqual(f.commits,['away','home']);
  assert.equal(f.link.address,lan);
  assert.equal(f.preferences().length,1);
  assert.equal(f.link.sample(pub,1),false,'late public results cannot switch back');
});

test('a delayed Wi-Fi route gets just one quick retry without pinning a failed sample for three minutes',()=>{
  const f=handoverFixture(pub);
  f.link.check('network');f.link.result(1,true,85);
  assert.equal(f.link.sample(lan,-1),false);
  f.advance(4000);
  assert.equal(f.preferences().length,2);
  assert.equal(f.link.sample(lan,23),true);
  const g=handoverFixture(pub);
  g.link.check('network');g.link.result(1,true,25);
  g.link.sample(lan,-1);g.advance(4000);g.link.sample(lan,-1);
  for(let i=0;i<2;i++){g.advance(30000);g.link.activity();g.link.check('tick');}
  assert.equal(g.link.down,false);
  assert.equal(g.preferences().length,2);
  assert.equal(g.link.address,pub);
});

test('recovery probes stay bounded, reject slow LAN and respect a disabled route or background before retry',()=>{
  for(const change of [f=>f.menu.mode='manual',f=>f.menu.rows=[{url:pub}],f=>f.menu.localNetwork=false,
                       f=>f.document.hidden=true,f=>f.window.BridgeChatForeground=false,f=>f.window.BridgeCloudWorkbench=true]){
    const f=handoverFixture(pub);
    f.link.check('network');f.link.result(1,true,47);
    f.link.sample(lan,-1);change(f);f.advance(4000);
    assert.equal(f.preferences().length,1);
    assert.equal(f.link.sample(lan,15),false);
  }
  const f=handoverFixture(pub);
  f.link.check('network');f.link.result(1,true,47);
  assert.equal(f.link.sample(lan,1100),false);
  f.advance(4000);
  assert.equal(f.preferences().length,1);
});

test('cold entry checks LAN once after authentication and foreground rechecks without waiting for the idle interval',()=>{
  const f=handoverFixture(pub);
  for(let i=0;i<3;i++)f.document.dispatchEvent(new Event('bridge-authenticated'));
  assert.equal(f.preferences().length,1);
  assert.equal(f.calls.filter(c=>c.startsWith('verify:')).length,0,'entry already verified its active route');
  f.link.sample(lan,-1);
  f.document.hidden=true;f.advance(5000);
  f.link.check('network');
  assert.equal(f.preferences().length,1);
  f.document.hidden=false;f.document.dispatchEvent(new Event('visibilitychange'));
  assert.equal(f.preferences().length,2);
  assert.equal(f.link.sample(lan,5),true);
});

test('foreground renewal does not inherit a failed attempt or a suspended peer from the previous network',async()=>{
  const f=handoverFixture(pub);
  f.link.check('network');f.link.result(1,true,85);
  f.link.sample(lan,-1);
  let complete;
  f.window.BridgeDirect.send=()=>new Promise(resolve=>complete=resolve);
  await f.move(lan);
  f.advance(1000);f.link.check('foreground');
  assert.equal(f.preferences().length,2);
  complete(new Response(JSON.stringify({authenticated:true,trustedDevice:true,csrf:'fixture-csrf',mobileRoutes:{deviceId:'mobile'}})));
  await new Promise(setImmediate);
  assert.equal(f.commits.length,0,'the previous foreground cannot commit a candidate');
  assert.equal(f.link.sample(lan,17),true);
});

test('a failed verification from an obsolete path is not a failure of this network',()=>{
  const f=handoverFixture(lan);
  f.link.check();f.link.check('network');
  assert.deepEqual(f.calls,['verify:1']);
  f.link.result(1,false);
  assert.deepEqual(f.calls,['verify:1','verify:2']);
  f.link.result(2,false);assert.equal(f.link.down,false);
  f.advance(1200);f.link.result(3,true,20);
  assert.equal(f.link.down,false);
});

test('legacy startup without a catalog throttles bridge reads, then a fresh binding immediately checks local reachability',async()=>{
  const f=handoverFixture(pub);
  let reads=0,bound=false;
  const prompt=f.window.prompt;
  f.window.prompt=(key,command)=>{
    if(command==='read'){++reads;if(!bound)return '{}';}
    return prompt(key,command);
  };
  for(let n=0;n<50;n++)await (await f.window.fetch(pub+'/api/sessions')).json();
  assert.equal(reads,1);
  assert.equal(f.preferences().length,0);
  bound=true;
  f.link.check('bound');
  assert.equal(f.preferences().length,1);
  for(let n=0;n<50;n++)await (await f.window.fetch(pub+'/api/sessions')).json();
  assert.equal(reads,2);
  assert.equal(f.preferences().length,1);
});

test('a local proof that is still pending does not trigger an early duplicate sweep',()=>{
  const f=handoverFixture(pub);
  const another='https://10.0.0.2:8788';
  f.menu.rows.push({url:another});
  f.link.check('network');f.link.result(1,true,100);
  f.link.sample(lan,-1);
  f.advance(6000);
  assert.equal(f.preferences().length,1);
  assert.equal(f.link.sample(another,90),true);
  f.advance(6000);
  assert.equal(f.preferences().length,1);
});

test('an obsolete same-address request completes without healing the replacement network',async()=>{
  const f=handoverFixture(pub);
  let finish,posts=0;
  f.window.BridgeDirect.send=()=>{++posts;return new Promise(resolve=>finish=resolve);};
  const write=f.window.fetch(pub+'/api/send',{method:'POST',body:'one'});
  f.menu.localNetwork=false;f.link.check('network');
  f.link.result(1,false);f.advance(1200);f.link.result(2,false);
  assert.equal(f.link.down,true);
  finish(new Response('ok'));
  assert.equal(await (await write).text(),'ok');
  assert.equal(f.link.down,true);
  assert.equal(posts,1);
});

test('preferred LAN still requires the authenticated device and the same session before commit',async()=>{
  for(const override of [{authenticated:false},{trustedDevice:false},{csrf:'other'},{mobileRoutes:{deviceId:'different'}}]){
    const f=handoverFixture(pub);
    f.link.check('network');
    assert.equal(f.link.sample(lan,12),true);
    f.window.BridgeDirect.send=async()=>new Response(JSON.stringify({
      authenticated:true,trustedDevice:true,csrf:'fixture-csrf',mobileRoutes:{deviceId:'mobile'},...override
    }));
    await f.move(lan);
    assert.deepEqual(f.commits,[]);
    assert.equal(f.link.address,pub);
    assert.ok(f.calls.includes('failed:home'));
  }
});

test('a pending network notification coalesces entry and foreground traffic into one verified LAN attempt',async()=>{
  const f=handoverFixture(pub);
  f.menu.settling=true;
  f.document.dispatchEvent(new Event('bridge-authenticated'));
  f.advance(75);await (await f.window.fetch(pub+'/api/sessions')).json();
  assert.deepEqual(f.preferences(),[]);
  f.advance(325);f.menu.settling=false;f.link.check('network');f.link.result(1,true,60);
  assert.deepEqual(f.preferences(),['prefer:'+JSON.stringify([lan])]);
  assert.equal(f.link.sample(lan,18),true);
  await f.move(lan);
  assert.deepEqual(f.commits,['home']);
});

test('a slow verified LAN leaves the current recovery open for another fast one, with no duplicate race',async()=>{
  const f=handoverFixture(lan),later='https://192.168.1.21:8788';
  await f.move(pub);f.menu.rows.push({url:later});
  f.advance(5000);f.link.check('network');f.link.result(2,true,80);
  assert.equal(f.link.sample(lan,330),false);
  assert.equal(f.link.sample(later,20),true);
  f.advance(4000);assert.equal(f.preferences().length,1);
  const g=handoverFixture(pub);g.menu.rows.push({url:later});
  g.link.check('network');g.link.result(1,true,80);
  assert.equal(g.link.sample(lan,330),false);
  assert.equal(g.link.sample(later,-1),false);
  g.advance(4000);assert.equal(g.preferences().length,1,'a slow proof is not a total failure');
});

test('a refreshed verified catalog probes only new LAN routes, including after an empty catalog',()=>{
  const f=handoverFixture(pub),later='https://192.168.1.21:8788';
  f.menu.rows=[{url:pub}];f.link.check('network');f.link.result(1,true,60);
  f.advance(600);f.menu.rows.push({url:lan});
  f.link.check('bound');
  assert.deepEqual(f.preferences(),['prefer:'+JSON.stringify([lan])]);
  f.link.sample(lan,420);
  f.menu.rows.reverse();f.menu.rows.push({url:other});
  f.link.check('bound');f.link.check('bound');
  assert.equal(f.preferences().length,1);
  f.menu.rows.push({url:later});f.link.check('bound');
  assert.deepEqual(f.preferences(),[lan,later].map(url=>'prefer:'+JSON.stringify([url])));
  assert.equal(f.link.sample(later,123),true);
  f.advance(30000);f.link.check('tick');f.link.result(2,true,60);
  assert.equal(f.preferences().length,2);
});

test('catalog additions never revive disabled, cellular, cloud or background probes',()=>{
  for(const change of [f=>f.menu.mode='manual',f=>f.menu.localNetwork=false,
                       f=>f.document.hidden=true,f=>f.window.BridgeCloudWorkbench=true]){
    const f=handoverFixture(pub);
    f.menu.rows=[{url:pub}];f.link.check('network');f.link.result(1,true,60);
    f.menu.rows.push({url:lan});change(f);f.link.check('bound');
    assert.deepEqual(f.preferences(),[]);
  }
});

test('catalog changes do not interrupt pending proofs and retry only the new addresses',()=>{
  const f=handoverFixture(pub),later='https://10.0.1.9:8788';
  f.link.check('network');f.link.result(1,true,90);
  f.menu.rows.push({url:later});f.link.check('bound');f.link.check('bound');
  assert.equal(f.preferences().length,1,'do not invalidate the original ticket');
  f.link.sample(lan,340);f.advance(1);
  assert.deepEqual(f.preferences(),[lan,later].map(url=>'prefer:'+JSON.stringify([url])));
  f.link.sample(later,-1);f.advance(4000);
  assert.deepEqual(f.preferences(),[lan,later,later].map(url=>'prefer:'+JSON.stringify([url])));
});

test('a winner based on a large measured gain cancels a queued catalog probe',()=>{
  const f=handoverFixture(pub);
  f.link.check('network');f.link.result(1,true,1000);
  f.menu.rows.push({url:'https://10.0.2.3:8788'});f.link.check('bound');
  assert.equal(f.link.sample(lan,330),true);
  f.advance(1);
  assert.equal(f.preferences().length,1,'an accepted peer retains the native ticket while being staged');
});

test('catalog refresh preserves the approved candidate until the native peer starts or staging expires',async()=>{
  const late='https://10.0.0.2:8788';
  for(const finish of ['commit','timeout','network','manual','reject']){
    const f=handoverFixture(pub);
    f.link.check('network');f.link.result(1,true,60);
    assert.equal(f.link.sample(lan,20),true);
    f.menu.rows.push({url:late});f.link.check('bound');
    f.advance(3000);f.link.check('bound');
    assert.equal(f.preferences().length,1,'a catalog must not invalidate the approved ticket');
    if(finish==='commit')await f.move(lan);
    if(finish==='network'){f.link.check('network');assert.equal(f.preferences().length,2);}
    if(finish==='manual')f.menu.mode='manual';
    if(finish==='reject'){
      f.window.BridgeDirect.send=async()=>new Response('{"authenticated":false}');
      await f.move(lan);f.advance(1);
      assert.equal(f.preferences().length,2,'a rejected peer frees the slot promptly');
    }
    f.advance(3000);
    const targets=finish==='network'?[lan,late]:['timeout','reject'].includes(finish)?[late]:null;
    assert.deepEqual(f.preferences(),[[lan],...targets?[targets]:[]].map(set=>'prefer:'+JSON.stringify(set)),finish);
  }
});

test('one retry includes the previously failed LAN if a catalog update arrived during the delay',()=>{
  const late='https://10.0.0.2:8788';
  for(const retain of [true,false]){
    const f=handoverFixture(pub);
    f.link.check('network');f.link.result(1,true,60);f.link.sample(lan,-1);
    f.menu.rows.push({url:late});f.link.check('bound');
    f.link.sample(late,-1);
    if(!retain)f.menu.rows=f.menu.rows.filter(row=>row.url!==lan);
    f.advance(3300);
    assert.deepEqual(f.preferences(),[[lan],[late],retain?[lan,late]:[late]].map(set=>'prefer:'+JSON.stringify(set)));
    f.link.sample(lan,-1);f.link.sample(late,-1);
    f.advance(10000);
    assert.equal(f.preferences().length,3);
  }
});

test('the switching hint covers only active automatic candidates and never reads the native menu',async()=>{
  const f=handoverFixture(lan);
  assert.equal(f.link.switching,false);
  f.menu.localNetwork=false;f.link.check('network');
  assert.equal(f.link.switching,true,'Wi-Fi loss has enabled public alternatives');
  await f.move(pub);assert.equal(f.link.switching,false);
  f.menu.localNetwork=true;f.link.check('network');
  assert.equal(f.link.switching,true);
  f.link.sample(lan,12);assert.equal(f.link.switching,true);
  const prompt=f.window.prompt;f.window.prompt=()=>assert.fail('reading a hint must not perform a native prompt');
  f.document.hidden=true;assert.equal(f.link.switching,false);
  f.document.hidden=false;assert.equal(f.link.switching,true);
  f.window.prompt=prompt;f.link.check('manual');assert.equal(f.link.switching,false);
  f.menu.mode='manual';f.link.check('network');assert.equal(f.link.switching,false);
  f.menu.mode='auto';f.menu.rows=[{url:pub}];f.link.check('network');assert.equal(f.link.switching,false);
  f.menu.rows.push({url:lan});f.link.check('bound');assert.equal(f.link.switching,true);
  f.link.sample(lan,-1);assert.equal(f.link.switching,false,'no automatic handoff while waiting for a retry');
  f.advance(3300);assert.equal(f.link.switching,true);
  f.advance(13000);assert.equal(f.link.switching,false,'lost callbacks cannot hold up live updates forever');
});

test('a user pick reserves priority over automatic catalog races without reporting automatic switching',async()=>{
  const f=handoverFixture(pub);
  f.link.check('network');f.link.result(1,true,45);f.link.sample(lan,15);
  f.link.check('manual');f.menu.rows.push({url:'https://10.0.0.8:8788'});f.link.check('bound');
  assert.equal(f.link.switching,false);assert.equal(f.preferences().length,1);
  f.link.check('network');
  assert.equal(f.preferences().length,2,'a new network always takes precedence over the old path');
});

test('a missing original probe cannot strand catalog additions for the idle interval',()=>{
  const f=handoverFixture(pub),late='https://10.0.0.2:8788';
  f.link.check('network');f.link.result(1,true,50);
  f.menu.rows.push({url:late});f.link.check('bound');
  f.advance(1000);f.link.check('bound');
  assert.equal(f.preferences().length,1);
  f.advance(11001);
  assert.deepEqual(f.preferences(),[lan,late].map(url=>'prefer:'+JSON.stringify([url])));
});

function mobileFailures(){
  const f=handoverFixture(),prompt=f.window.prompt,signals=[];
  f.window.prompt=(key,action)=>{
    if(!key.startsWith('codexbridge-channel-failure:'))return prompt(key,action);
    signals.push(f.link.address);f.link.check('signal');return '';
  };
  const ui=fs.readFileSync(require.resolve('../shared/web/mobile-ui.js'),'utf8').split('// Only a proven route')[1];
  vm.runInContext(ui.slice(ui.indexOf('(() =>')),f.context);
  return {...f,signals,lost:f.window.BridgeMobileHandoff.unreachable};
}

test('a second established stream dropping 12.56 seconds later verifies the newly committed route immediately',async()=>{
  const f=mobileFailures(),tick=()=>new Promise(setImmediate);
  let stream;
  Object.assign(f.context,{navigator:{onLine:true},TextDecoder,fetch:async()=>new Response(
    new ReadableStream({start(c){stream=c;}}),{headers:{'Content-Type':'text/event-stream'}})});
  vm.runInContext(fs.readFileSync(require.resolve('../../web/shared/updates.js'),'utf8'),f.context);
  const updates=f.window.BridgeUpdates;
  updates.listen({kind:'list'},()=>{});updates.bind('fixture-csrf',()=>assert.fail('binding lost'),['list'],1);
  f.advance(80);await tick();
  const cut=async()=>{
    stream.enqueue(new TextEncoder().encode(': heartbeat\n\n'));await tick();
    stream.close();await tick();
  };
  await cut();assert.deepEqual(f.signals,[lan]);
  f.link.result(1,false);f.advance(1200);f.link.result(2,false);
  assert.ok(f.link.down);
  f.advance(2170);await f.move(pub);
  assert.equal(f.link.address,pub);
  f.advance(9190);await cut();
  assert.deepEqual(f.signals,[lan,pub]);
  assert.equal(f.calls.at(-1),'verify:4');
  f.lost();f.lost();assert.equal(f.signals.length,2,'coalesce other errors on the new address');
  f.link.result(4,false);assert.equal(f.link.down,false,'one failure cannot switch routes');
  f.advance(1200);f.link.result(5,false);
  assert.equal(f.calls.at(-1),'outage:'+JSON.stringify([lan]));
  await f.move(lan);assert.deepEqual(f.commits,['away','home']);
  // A late concurrent error after returning to a healthy route can only
  // request a check. It cannot send traffic back to the previous address.
  f.lost();f.link.result(7,true,20);
  for(let i=0;i<20;i++){f.advance(700);f.lost();}
  assert.deepEqual(f.signals,[lan,pub,lan]);
  assert.equal(f.calls.filter(cmd=>cmd.startsWith('outage:')).length,2);
  assert.deepEqual(f.commits,['away','home']);
  updates.suspend();
});

test('stale events and failed authorization cannot reset the same-route signal guard',async()=>{
  const f=mobileFailures();
  f.lost();f.link.result(1,true,40);
  f.window.dispatchEvent(new Event('bridge-channel-changed'));
  f.window.BridgeDirect.send=async()=>new Response(JSON.stringify({
    authenticated:true,trustedDevice:true,csrf:'wrong',mobileRoutes:{deviceId:'mobile'}
  }));
  await f.move(pub);
  assert.equal(f.link.address,lan);assert.deepEqual(f.commits,[]);
  f.advance(14999);f.lost();assert.deepEqual(f.signals,[lan]);
  f.advance(1);f.document.hidden=true;f.lost();
  f.document.hidden=false;f.window.BridgeChatForeground=false;f.lost();
  assert.deepEqual(f.signals,[lan]);
  f.window.BridgeChatForeground=true;f.lost();
  assert.deepEqual(f.signals,[lan,lan]);
  assert.equal(f.calls.at(-1),'verify:2');
});
