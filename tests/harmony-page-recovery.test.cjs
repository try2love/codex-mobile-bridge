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
  source.slice(source.indexOf('  onBackPress()'),source.indexOf('  private async records()'));
 vm.runInContext(stripTypeScriptTypes('class Page { '+methods+' };globalThis.Page=Page;'),context);
 const page=new context.Page();Object.assign(page,{controllerAttached:true,inWeb:true,appForeground:true,webReady:true,webBackPending:false,webBackRevision:0,
  activeOrigin:'https://gateway.example',navigationTarget:current,connectionDeadline:-1,recoveryOpen:false,errorText:'',cloudConnection:null,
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
