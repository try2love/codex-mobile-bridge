'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const {stripTypeScriptTypes}=require('node:module');
const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/pages/Index.ets','utf8');
function load(name,context){
 const text=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/'+name+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replace(/export (class|interface)/g,'$1');
 vm.runInContext(stripTypeScriptTypes(text)+';globalThis.'+name+'='+name,context);return context[name];
}
function fixture(){
 const timers=new Map(),loaded=[],scripts=[],published=[],messages=[],closed=[];let tick=0,current='https://gateway.example/#chat~local',dialog=null,handled=false,delay=null;
 const web=vm.createContext({Event,document:{querySelector:()=>dialog,getElementById:()=>null},window:{BridgeNavigation:{back:()=>handled}}});
 const context=vm.createContext({URL,Promise,clearTimeout:id=>timers.delete(id),setTimeout:fn=>{timers.set(++tick,fn);return tick;},
  getContext:()=>({}),url:{URL:{parseURL:value=>new URL(value)}},webview:{WebCookieManager:{saveCookieAsync:async()=>{}}},
  WebScriptLoader:{load:(_context,_token,_lang,base)=>base}});
 load('GatewayUrl',context);load('WebNavigation',context);const Guard=load('DocumentGuard',context);
 const methods=source.slice(source.indexOf('  private async backFromWeb'),source.indexOf('  private async openDsh'))+
  source.slice(source.indexOf('  onBackPress()'),source.indexOf('  private async records()'))+
  source.slice(source.indexOf('  private async resumeOffline('),source.indexOf('  private async reconnectOffline('));
 vm.runInContext(stripTypeScriptTypes('class Page { '+methods+' };globalThis.Page=Page;'),context);
 const page=new context.Page();Object.assign(page,{controllerAttached:true,inWeb:true,appForeground:true,webReady:true,webBackPending:false,webBackRevision:0,
  activeOrigin:'https://gateway.example',addresses:[],archiveDeadline:-1,navigationTarget:current,connectionDeadline:-1,recoveryOpen:false,errorText:'',cloudConnection:null,
  prefs:{read:()=>''},store:{name:base=>base},network:{available:true},guard:new Guard(),
  channel:{reset:()=>{},check:()=>{},enroll:()=>{}},channels:{record:()=>null},offline:{publish:()=>published.push(true)}});
 page.guard.navigate(page.activeOrigin);page.animate=fn=>fn();page.closeMenu=()=>{};page.home=()=>{closed.push(true);page.inWeb=false;};page.toast=value=>messages.push(value);
 page.controller={getUrl:()=>current,loadUrl:value=>loaded.push(value),runJavaScript:async text=>{
  scripts.push(text);const result=JSON.stringify(vm.runInContext(text,web));if(delay)await delay;return result;
 }};
 return {page,context,web,timers,loaded,scripts,published,messages,closed,url:value=>current=value,dialog:value=>dialog=value,handled:value=>handled=value,delay:value=>delay=value};
}
test('Harmony system Back closes the current dialog before navigating and honors a prevented cancel',async()=>{
 const f=fixture();let closes=0,cancels=0,allow=false;
 f.dialog({dispatchEvent:event=>{assert.equal(event.type,'cancel');assert.equal(event.cancelable,true);cancels++;return allow;},close:()=>closes++});
 await f.page.backFromWeb();assert.equal(cancels,1);assert.equal(closes,0);assert.equal(f.closed.length,0);
 allow=true;await f.page.backFromWeb();assert.equal(closes,1);assert.equal(f.closed.length,0);
 f.dialog(null);f.handled(true);await f.page.backFromWeb();assert.equal(f.closed.length,0);
 f.handled(false);await f.page.backFromWeb();assert.equal(f.closed.length,1);
});
test('Harmony system Back ignores repeated taps and late callbacks from another document or background',async()=>{
 for(const change of [f=>f.page.guard.navigate(f.page.activeOrigin),f=>f.url('https://gateway.example/other'),f=>f.page.guard.foreground=false,f=>f.page.inWeb=false,f=>f.page.webBackRevision++]){
  const f=fixture();let release;f.delay(new Promise(resolve=>release=resolve));const pending=f.page.backFromWeb();
  await f.page.backFromWeb();assert.equal(f.scripts.length,1);change(f);release();await pending;assert.equal(f.closed.length,0);
 }
});
test('offline and older online readers keep their own Back destination',()=>{
 const f=fixture();delete f.web.window.BridgeNavigation;let workspace=0,chat=0,offline=0;
 f.web.window.BridgeWorkbench={back:()=>{workspace++;return true;}};
 assert.equal(vm.runInContext(f.context.WebNavigation.back(),f.web),true);assert.equal(workspace,1);
 f.web.window.BridgeWorkbench.back=()=>false;
 f.web.document.getElementById=id=>id==='app'?{classList:{contains:()=>true}}:{click:()=>chat++};
 assert.equal(vm.runInContext(f.context.WebNavigation.back(),f.web),true);assert.equal(chat,1);
 f.web.window.OfflineChatReader={back:()=>{offline++;return true;}};
 assert.equal(vm.runInContext(f.context.WebNavigation.back(true),f.web),true);assert.equal(offline,1);
});
test('system Back delegates the offline reader and closes native recovery before leaving the computer',()=>{
 const f=fixture(),events=[];f.context.getContext=()=>({eventHub:{emit:name=>events.push(name)}});
 f.page.offlineAccount={id:1};assert.equal(f.page.onBackPress(),true);assert.deepEqual(events,['bridge-offline-back']);assert.equal(f.closed.length,0);
 f.page.offlineAccount=null;f.page.recoveryOpen=true;assert.equal(f.page.onBackPress(),true);assert.equal(f.page.recoveryOpen,false);assert.equal(f.closed.length,0);
});
test('offline refresh retains the loaded page and publishes native network facts',()=>{
 const f=fixture();f.page.network.available=false;f.page.refreshPage();
 assert.equal(f.loaded.length,0);assert.equal(f.published.length,1);assert.equal(f.page.webReady,true);assert.equal(f.page.guard.generation,1);
});
test('online refresh follows the selected channel while retaining the path and chat fragment',()=>{
 const f=fixture();f.page.activeOrigin='https://public.example';f.url('https://gateway.example/?client=claude#chat~desktop%3Aclaude');
 f.page.refreshPage();assert.deepEqual(f.loaded,['https://public.example/?client=claude#chat~desktop%3Aclaude']);
 assert.equal(f.page.scripts[0].script,'https://public.example');assert.equal(f.page.guard.base,'https://public.example');assert.equal(f.page.webReady,false);
});
test('failed navigation stays recoverable after page end and stale errors cannot replace another page',()=>{
 const f=fixture();f.page.navigationStarted('https://gateway.example/');
 f.page.navigationError('https://elsewhere.example/','wrong');assert.equal(f.page.recoveryOpen,false);
 f.page.navigationError('https://gateway.example/','暂时无法连接电脑');assert.equal(f.page.recoveryOpen,true);
 f.page.navigationFinished('https://gateway.example/');assert.equal(f.page.recoveryOpen,true);assert.equal(f.page.webReady,false);
 f.page.navigationStarted('https://gateway.example/?login=password');f.page.navigationFinished('https://gateway.example/');
 assert.equal(f.page.recoveryOpen,false);assert.equal(f.page.webReady,true);assert.equal(f.timers.size,0);
});
test('ArkWeb HTTP failure before page begin survives page end but a new retry clears it',()=>{
 const f=fixture(),target='https://gateway.example/unavailable';
 assert.equal(f.page.interceptNavigation(target,true),false);
 f.page.navigationError('https://gateway.example/','late old page');assert.equal(f.page.recoveryOpen,false);
 f.page.navigationError(target,'暂时无法连接电脑');assert.equal(f.page.recoveryOpen,true);
 f.page.guard.navigate(f.page.activeOrigin);f.page.navigationBeginning(target);f.page.navigationFinished(target);
 assert.equal(f.page.recoveryOpen,true);assert.equal(f.page.webReady,false);assert.equal(f.timers.size,0);
 assert.equal(f.page.interceptNavigation('https://elsewhere.example/',true),true);assert.equal(f.page.recoveryOpen,true);
 assert.equal(f.page.interceptNavigation(target,false),false);assert.equal(f.page.recoveryOpen,true);
 assert.equal(f.page.interceptNavigation(target,true),false);assert.equal(f.page.recoveryOpen,false);
 f.page.guard.navigate(f.page.activeOrigin);f.page.navigationBeginning(target);f.page.navigationFinished(target);
 assert.equal(f.page.webReady,true);assert.equal(f.page.navigationFailed,false);assert.equal(f.timers.size,0);
});
test('native entry recovery keeps the requested thread, refuses protected links and never loops',async()=>{
 for(const mode of ['normal','stale','auth','password','pair','tls','cloud','manual','user']){
  const f=fixture(),next='https://alias.example',p=f.page;
  let attempts=0,opened=[];
  p.channels={record:()=>({}),mode:()=>mode==='manual'?'manual':'auto',enabled:()=>[next]};
  p.channel.first=async()=>{attempts++;return next;};
  f.context.DirectTransport={direct:()=>false,close:()=>{}};
  p.loadConnection=(address,target)=>opened.push(target);p.channelChanged=()=>{};
  if(mode==='password')p.navigationTarget=p.activeOrigin+'/?login=password';
  if(mode==='pair')p.navigationTarget=p.activeOrigin+'/#pair='+'a'.repeat(43);
  if(mode==='tls')p.errorText='HTTPS 证书校验失败';
  if(mode==='cloud')p.cloudConnection={};
  p.navigationError(p.navigationTarget,'暂时无法连接电脑',mode!=='auth');
  if(mode==='stale')p.guard.navigate(p.activeOrigin);
  if(mode==='user')p.recoveryOpen=false;
  await new Promise(setImmediate);
  assert.deepEqual(opened,mode==='normal'?[next+'/#chat~local']:[],mode);
  if(mode==='normal'){await p.retryFailedEntry();assert.equal(attempts,1);}
 }
});

test('connection timeout is bound to the current foreground page and does not erase its data',()=>{
 const f=fixture();f.page.webReady=false;f.page.watchConnection();const old=[...f.timers.values()][0];
 f.page.guard.navigate(f.page.activeOrigin);old();assert.equal(f.page.recoveryOpen,false);
 f.page.watchConnection();[...f.timers.values()].at(-1)();assert.equal(f.page.recoveryOpen,true);assert.equal(f.loaded.length,0);
});
test('a stalled saved home can open only the current readable archive before the document timeout',async()=>{
 for(const change of ['same','later','password','different','expired','empty','foreground','tls','cloud','ready','pair','thread','manual','unknown']){
  const f=fixture(),p=f.page,base=p.activeOrigin;
  const account={id:29,status:change==='expired'?'expired':'valid'};
  p.addresses=change==='unknown'?[]:[base];p.offlineAccount=null;p.recoveryOpen=false;
  p.archive={serial:fn=>fn(),readable:async addr=>addr===base&&change!=='empty'?account:null};
  p.channels={record:()=>change==='manual'?{}:null,mode:()=> 'manual'};
  p.updateForeground=()=>{};
  const url=base+'/'+({password:'?login=password',pair:'#pair=code',thread:'#thread~local'}[change]||'');
  if(change==='cloud')p.cloudConnection={};
  p.navigationStarted(url);const first=[...f.timers.values()][0];
  if(change==='foreground')p.appForeground=false;
  if(change==='ready')p.navigationFinished(url);
  if(change==='tls')p.errorText='HTTPS 证书校验失败';
  if(change==='different')p.guard.navigate('https://other.example');
  if(change==='later')p.navigationStarted(url);
  first();await new Promise(setImmediate);
  assert.equal(p.offlineAccount===account,['same','manual'].includes(change),change);
  if(['same','manual'].includes(change))assert.equal(p.webReady,false);
 }
});
test('route discovery yields a cold saved home to the archive without applying a late channel',async()=>{
 for(const change of ['same','empty','password','pair','foreground','other','expired','disabled','unsaved','newer','ready','stale','warm','thread']){
  const f=fixture(),p=f.page,base=p.activeOrigin,account={id:23,status:change==='expired'?'expired':'valid'};
  const url=base+'/'+({password:'?login=password',pair:'#pair=token',thread:'#thread~local'}[change]||'');
  let finish,release,active;
  p.webUrl=change==='warm'?base+'/':'';p.inWeb=false;p.opening=true;p.webReady=false;
  p.updateForeground=()=>{};p.offlineAccount=null;p.addresses=change==='unsaved'?[]:[base];
  p.archive={serial:fn=>fn(),readable:addr=>new Promise(resolve=>{assert.equal(addr,base);release=()=>resolve(change==='empty'?null:account);})};
  p.channels={revision:4,record:()=>({deviceId:'test'}),enabled:()=>change==='disabled'?[]:[base],mode:()=> 'auto'};
  p.channel={first:(addr,current)=>new Promise(resolve=>{active=current;finish=()=>resolve(addr);})};
  const pending=p.entryChannel(base,url);
  const timer=[...f.timers.values()][0];
  if(change==='ready')finish();
  await new Promise(setImmediate);
  timer?.();await new Promise(setImmediate);
  if(change==='newer')p.channels.revision++;
  if(change==='foreground')p.appForeground=false;
  if(change==='other')p.guard.navigate('https://other.example');
  if(change==='stale')p.opening=false;
  release?.();await new Promise(setImmediate);
  if(change==='same'){
   assert.equal(active(),false);assert.equal(p.offlineAccount,account);assert.equal(p.inWeb,true);
  }
  finish();
  assert.equal(await pending,change==='same'?'':base,change);
  assert.equal(p.offlineAccount===account,change==='same',change);
  assert.equal(f.timers.size,0);
 }
});
test('Harmony offline routes honor provider instances and reject fabricated cross-provider targets',()=>{
 const f=fixture(),g=f.context.GatewayUrl,base=f.page.activeOrigin,id='00000000-0000-4000-8000-000000000073';
 const target=(...parts)=>g.offlineTarget(base,JSON.stringify(parts));
 assert.equal(target('codex','ssh:one+two',id)[0],base+'/#'+id+'~ssh%3Aone%2Btwo');
 assert.match(target('wsl','wsl:Ubuntu',id)[1],/indexOnly=1.*host=wsl%3AUbuntu/);
 const provider='claude:'+'a'.repeat(32);
 assert.match(target(provider,'local','message+1')[1],/\/claude\/sync\?.*sessionId=message%2B1&entry=claude%3A/);
 assert.match(target('antigravity','local','group/1')[0],/#group%2F1~desktop%3Aantigravity/);
 for(const bad of [['codex','desktop:claude',id],['codex','local','../wrong'],['other','local',id],['wsl:bad','local',id],['claude:bad','local','x'],[null,5,{}]]){
  assert.throws(()=>target(...bad));
 }
});
test('offline reconnect checks the login and requested session, then rechecks the reader before navigating',async()=>{
 for(const change of ['ok','identity','gateway','cookie','epoch','rebind','background','manual-disabled','list','index','decline','other','delay']){
  const {page:p,context,loaded}=fixture(),base=p.activeOrigin,id='00000000-0000-4000-8000-000000000073';
  const saved={status:'valid',gateway:'g',identity:'i',epoch:1,id:1},proof={gatewayId:saved.gateway,identity:saved.identity,version:1},requests=[];
  let cookie='saved';
  p.offlineAccount=saved;p.addresses=[base];p.channels.revision=2;
  p.updateForeground=()=>{};p.loadConnection=(address,target)=>{assert.equal(address,base);loaded.push(target);};
  p.archive={serial:fn=>fn(),forAddress:async()=>({...saved,...(change==='epoch'?{epoch:2}:{}),...(change==='rebind'?{id:2}:{})})};
  if(change==='manual-disabled')p.channels={record:()=>({}),mode:()=> 'manual',enabled:()=>[]};
  if(change==='identity')proof.identity='changed';
  if(change==='gateway')proof.gatewayId='changed';
  context.DeviceBinding={cookies:()=>cookie};
  context.DirectTransport={direct:()=>false,close:()=>{}};
  context.GatewayHttp=class {
   async json(origin,path,credential){
    assert.equal(origin,base);assert.equal(credential,'saved');requests.push(path);
    if(change==='cookie')cookie='replaced';
    if(change==='other')p.activeOrigin='https://elsewhere.example';
    if(change==='background')p.appForeground=false;
    return path==='/api/auth'?{authenticated:true,sessionSync:proof}:change==='index'?{}:{index:[]};
   }
  };
  const success=await p.resumeOffline(change==='list'?'':JSON.stringify(['codex','ssh:one+two',id]),
    {key:'first',offset:30,password:'unused'},async()=>{if(change==='delay')p.guard.navigate(base);return change!=='decline';});
  assert.equal(success,['ok','list'].includes(change),change);
  assert.equal(loaded.length,Number(success),change);assert.equal(!p.offlineAccount,success,change);
  if(change==='ok'){
   assert.equal(requests.length,2);assert.match(requests[1],/indexOnly=1.*host=ssh%3Aone%2Btwo/);
   const url=new URL(loaded[0]);assert.equal(url.hash,'#'+id+'~ssh%3Aone%2Btwo');
   assert.deepEqual(JSON.parse(url.searchParams.get('offlineAnchor')),{key:'first',offset:30});
  }else if(change==='list'){assert.deepEqual(loaded,[base+'/']);assert.deepEqual(requests,['/api/auth']);}
  else if(['gateway','identity','cookie','other','background'].includes(change))assert.deepEqual(requests,['/api/auth']);
  else if(change==='manual-disabled')assert.deepEqual(requests,[]);
 }
});
test('password recovery keeps the chat destination, drops pairing tokens, and does not change bindings',()=>{
 const f=fixture();f.page.passwordLogin();assert.deepEqual(f.loaded,['https://gateway.example/?login=password#chat~local']);
 f.loaded.length=0;f.page.cloudConnection={};f.page.passwordLogin();assert.equal(f.loaded.length,0);
 assert.equal(f.context.GatewayUrl.passwordLogin('https://gateway.example','https://gateway.example/#pair='+'a'.repeat(43)),'https://gateway.example/?login=password');
 assert.throws(()=>f.context.GatewayUrl.passwordLogin('https://gateway.example','https://other.example/#chat'));
});
test('recovery opens only this computer cache and ignores a late cache lookup',async()=>{
 const f=fixture(),account={id:1};let opened=0,release;
 f.page.recoveryOpen=true;f.page.browse=async()=>opened++;
 f.page.archive={serial:fn=>fn(),forAddress:async address=>{assert.equal(address,'https://gateway.example');if(release)await release;return account;}};
 await f.page.recoveryRecords();assert.equal(opened,1);
 let finish;release=new Promise(resolve=>finish=resolve);const pending=f.page.recoveryRecords();f.page.guard.navigate('https://other.example');finish();await pending;assert.equal(opened,1);
});
test('cloud retry renews its capability without reusing the previous secret or losing the chat',()=>{
 const f=fixture(),context=vm.createContext({GatewayUrl:f.context.GatewayUrl});load('CloudAccount',context);
 const Cloud=vm.runInContext('CloudConnection',context),old='a'.repeat(32),next='b'.repeat(32),connection=new Cloud({entry:'http://127.0.0.1:1234/#cmb-cloud='+next,archiveOrigin:'https://'+'c'.repeat(64)+'.cloud.codexbridge.invalid'},'profile','binding','computer');
 for(const previous of ['http://127.0.0.1:5678/#chat~local','http://127.0.0.1:5678/#cmb-cloud='+old+'&chat=chat~local']){
  const target=connection.resume(previous);assert.equal(target,'http://127.0.0.1:1234/#cmb-cloud='+next+'&chat=chat~local');assert.equal(target.includes(old),false);
 }
 assert.equal(connection.resume('http://127.0.0.1:5678/?client=claude#cmb-cloud='+old),'http://127.0.0.1:1234/?client=claude#cmb-cloud='+next);
});

test('Harmony returns to computers only for a foreground main-frame home tap on this gateway',()=>{
 const {page,closed,url:setUrl}=fixture(),url='codexbridge://home';
 assert.equal(page.interceptNavigation(url,true),true);
 page.guard.touch();page.interceptNavigation(url,false);
 page.interceptNavigation(url+'?from=other',true);
 page.guard.foreground=false;page.interceptNavigation(url,true);
 assert.deepEqual(closed,[]);
 page.guard.foreground=true;setUrl('https://different.example');page.guard.touch();page.interceptNavigation(url,true);
 assert.deepEqual(closed,[]);
 setUrl('https://gateway.example');page.guard.touch();page.interceptNavigation(url+'/',true);
 assert.equal(closed.length,1);assert.equal(page.inWeb,false);
 page.inWeb=true;page.interceptNavigation(url,true);assert.equal(closed.length,1);
});
