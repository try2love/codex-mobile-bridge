'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const root=path.resolve(__dirname,'..'),html=fs.readFileSync(path.join(root,'web/index.html'),'utf8');
const {back:workbenchBack,directoryUp:workbenchUp}=vm.runInNewContext(fs.readFileSync(path.join(root,'web/features/workspace/workbench.js'),'utf8')+'\nWorkbench.prototype');

async function fixture({missing='',auth='anonymous',hash='',language='zh',pairPending=false,navigationPending=false,allDisabled=false,cachedProvider=null}={}){
  const nodes=new Map(),timers=new Map(),listeners=new Map(),requests=[],writes=[],navigation=[];let clock=0,reloads=0,error=null,releaseNavigation;
  const node=(tag='div')=>({tagName:tag.toUpperCase(),value:'',checked:false,disabled:false,hidden:false,open:false,textContent:'',dataset:{},options:[],children:[],parentElement:{},style:{setProperty(){}},scrollTop:0,
    classList:(()=>{const classes=new Set();return {add(...names){names.forEach(name=>classes.add(name));},remove(...names){names.forEach(name=>classes.delete(name));},toggle(name,force){const enabled=force??!classes.has(name);if(enabled)classes.add(name);else classes.delete(name);return enabled;},contains(name){return classes.has(name);}};})(),click(){this.onclick?.();},getBoundingClientRect(){return {width:0};},addEventListener(){},setAttribute(k,v){this[k]=v;},removeAttribute(k){delete this[k];},before(child){this.previousSibling=child;},closest(){return nodes.get('accounts-dialog');},
    replaceChildren(...values){for(const child of this.children)child.parentElement=null;this.children=[];this.append(...values);},append(...values){for(const child of values){child.remove?.();child.parentElement=this;this.children.push(child);}},insertBefore(child,before){if(child===before)return child;child.remove?.();const index=before?this.children.indexOf(before):-1;this.children.splice(index<0?this.children.length:index,0,child);child.parentElement=this;return child;},remove(){const parent=this.parentElement;if(parent?.children)parent.children=parent.children.filter(child=>child!==this);this.parentElement=null;},after(){},querySelectorAll(){return [];},querySelector(){return null;},showModal(){this.open=true;},close(){this.open=false;}});
  for(const match of html.matchAll(/<([a-z][a-z0-9]*)\b([^>]*\bid="([^"]+)"[^>]*)>/g)){
    const n=node(match[1]);n.hidden=/\bhidden\b/.test(match[2]);nodes.set(match[3],n);
  }
  nodes.get('bridge-shell-style').sheet={cssRules:[{}]};
  const startupScripts=[...html.matchAll(/<script\b([^>]*)>/g)].map(([,attrs])=>{
    const attributes=Object.fromEntries([...attrs.matchAll(/([\w-]+)="([^"]*)"/g)].map(([,key,value])=>[key,value]));
    return {src:attributes.src,dataset:{bridgeFeature:attributes['data-bridge-feature']},getAttribute:key=>attributes[key]};
  });
  let current=new URL('https://gateway.test/?view=phone'+hash);
  const location={get href(){return current.href;},get hash(){return current.hash;},get pathname(){return current.pathname;},get search(){return current.search;},host:current.host,reload(){reloads++;}};
  const cacheIdentity='a'.repeat(64),cachedRow={id:'cached',title:'Cached chat',backend:'code',cwd:'/work',updatedAt:9};
  const storage={getItem(key){if(key==='bridge-language')return language;if(key==='bridge-client')return cachedProvider;if(cachedProvider&&key===`desktop-list-v1:${cacheIdentity}:gateway.test:${cachedProvider}`)return JSON.stringify({rows:[cachedRow]});return null;},setItem(){throw Error('No startup writes to storage');},removeItem(){},clear(){}};
  const window={addEventListener(name,fn){if(!listeners.has(name))listeners.set(name,new Set());listeners.get(name).add(fn);},removeEventListener(name,fn){listeners.get(name)?.delete(fn);}};
  const dispatch=(name,event)=>{for(const fn of listeners.get(name)||[])fn(event);};
  const response=data=>({ok:true,status:200,json:async()=>data});
  const context=vm.createContext({MutationObserver:class{observe(){}},ComposerToolbar:class{addChoices(){return [];}requestSync(){}actionMode(){return this.controls?.sendMode?.value||'send';}sync(){}},CliConnectionsPanel:class{},window,location,history:{replaceState(_a,_b,url){current=new URL(url,current);}},localStorage:storage,sessionStorage:storage,navigator:{userAgent:'fixture'},
    document:{currentScript:{src:'/bootstrap.js'},readyState:'complete',documentElement:{classList:node().classList,dataset:{}},getElementById:id=>nodes.get(id),addEventListener(){},dispatchEvent(){},querySelectorAll(selector){return selector==='script[data-bridge-src], #bridge-clipboard-script'?startupScripts:[];},querySelector(){return {classList:{toggle(){}}};},createElement:node},
    AbortController,URL,URLSearchParams,Event:class{},CustomEvent:class{},Option:function(text,value){return {...node('option'),textContent:text,value};},
    Workbench:class{constructor(){this.current=null;this.panel={querySelector(){return null;}};this.backCalls=0;this.locateCancels=0;}get splitMode(){return false;}get isFileVisible(){return !!this.current&&this.current.active!=='chat';}back(){this.backCalls++;return workbenchBack.call(this);}cancelLocate(){this.locateCancels++;}directoryUp(session,tab){return workbenchUp.call(this,session,tab);}directory(session,tab,dir){session.directory=dir;tab.parentPath=dir.includes('/')?dir.slice(0,dir.lastIndexOf('/')):'';}select(id){this.current.active=id;}rememberScroll(){}stopThumbnails(){}reset(){}relabel(){}},DesktopSessionsView:class{bindListCache(identity,host){this.snapshot=storage.getItem(`desktop-list-v1:${identity}:${host}:${cachedProvider}`);}previewCachedList(provider){if(provider!==cachedProvider||!this.snapshot)return false;const row=node('button');row.textContent=JSON.parse(this.snapshot).rows[0].title;row.disabled=true;row.dataset.provider=provider;nodes.get('app').append(row);navigation.push('preview');return true;}refresh(){}clear(){}},ClientNavigation:class{constructor(){this.provider=storage.getItem('bridge-client')||'codex';}paint(){navigation.push('paint');}refresh(){navigation.push('refresh');if(navigationPending)return new Promise(resolve=>{releaseNavigation=()=>{if(allDisabled)this.provider=null;resolve();};});if(allDisabled)this.provider=null;}async openChatLink(){navigation.push('open');}acknowledgeList(){}},
    setTimeout(fn,delay){timers.set(++clock,{fn,delay});return clock;},clearTimeout(id){timers.delete(id);},setInterval(){},clearInterval(){},
    fetch:async(url,options={})=>{
      requests.push(url);if(options.method==='POST')writes.push({url,body:options.body});
      if(url==='/api/auth'){
        if(auth==='pending')return new Promise(()=>{});
        if(auth==='forbidden'){window.BridgeCloudWorkbench=true;return {ok:false,status:403,json:async()=>({error:'private-token'})};}
        if(auth==='reject')throw Error('private-token-in-network-message');
        return response({authenticated:auth==='signed-in',csrf:'fixture',listCacheIdentity:cacheIdentity});
      }
      if(url==='/api/pair')return pairPending?new Promise(()=>{}):response({csrf:'paired'});
      if(url==='/api/accounts')return response({accounts:[],current:{kind:'api'}});
      if(url.startsWith('/api/sessions?'))return allDisabled?{ok:false,status:400,json:async()=>({error:'此应用已关闭，请在应用管理中开启'})}:response({sessions:[]});
      throw Error('Unexpected fixture request');
    }});
  require('./fixtures/codex-entry-predicates.cjs')(context);
  const run=file=>vm.runInContext(fs.readFileSync(path.join(root,file),'utf8'),context,{filename:file});
  if(missing!=='bootstrap')run('web/shared/bootstrap.js');
  const dependencies=['web/hosts/environment.js','web/hosts/browser-navigation.js','web/shared/i18n.js','web/features/accounts/quota-display.js','web/features/chat/list-sync.js','web/features/accounts/account.js','web/features/accounts/api-editor.js','web/features/accounts/accounts.js','web/features/chat/modes.js','web/features/chat/attachments.js','web/features/chat/activity.js','web/features/chat/fast-mode.js','web/features/chat/message-actions.js','web/shared/composer-icons.js','web/features/chat/permissions.js','web/features/chat/composer-commands.js'];
  for(const file of dependencies){if(file.endsWith('/'+missing+'.js'))continue;run(file);}
  run('web/shared/quota-continuation.js');
  try{run('web/shell/app.js');}catch(e){error=e;dispatch('error',{target:window,filename:'https://gateway.test/app.js',error:e,message:e.message});}
  await new Promise(setImmediate);
  return {nodes,requests,writes,location,error,timers,listeners,dispatch,window,navigation,releaseNavigation(){releaseNavigation?.();},
    get reloads(){return reloads;},timeout(){for(const [id,timer] of timers)if(timer.delay===30000){timers.delete(id);timer.fn();break;}}};
}

test('HTML applies the CSP-safe bootstrap before styles and provides status without revealing login',()=>{
  assert.match(html,/<section id="bootstrap-status"[^>]*aria-busy="true"/);
  assert.doesNotMatch(html.match(/<section id="bootstrap-status"[^>]*>/)[0],/\bhidden\b/);
  assert.match(html,/<section id="login" class="login" hidden>/);
  assert.ok(html.indexOf('src="/bootstrap.js"')<html.indexOf('id="bridge-shell-style"'));
  assert.ok(html.indexOf('src="/bootstrap.js"')<html.indexOf('src="/host.js"'));
  assert.doesNotMatch(html,/<script[^>]*>\s*[^<\s]|\son(?:click|error|load)=/);
});

test('missing dependency fails in the real synchronous app chain before auth and produces a visible error',async()=>{
  for(const missing of ['i18n','activity']){
    const ui=await fixture({missing});assert.ok(ui.error);assert.equal(ui.requests.length,0);
    assert.equal(ui.nodes.get('login').hidden,true);assert.equal(ui.nodes.get('app').hidden,true);
    assert.equal(ui.nodes.get('bootstrap-status').hidden,false);assert.match(ui.nodes.get('bootstrap-message').textContent,/页面组件/);
  }
});

test('auth hard deadline reports failure without submitting writes',async()=>{
  const ui=await fixture({auth:'pending'});ui.timeout();ui.timeout();
  assert.deepEqual(ui.requests,['/api/auth']);assert.equal(ui.writes.length,0);assert.equal(ui.nodes.get('login').hidden,true);
  assert.match(ui.nodes.get('bootstrap-message').textContent,/等待网关/);
  ui.nodes.get('bootstrap-retry').onclick();assert.equal(ui.reloads,1);assert.equal(ui.location.href,'https://gateway.test/?view=phone');
});

test('cloud validation denial shows the status without leaking details or claiming a slow connection',async()=>{
  const ui=await fixture({auth:'forbidden'});
  assert.match(ui.nodes.get('bootstrap-message').textContent,/云连接验证未通过/);
  const details=ui.nodes.get('bootstrap-diagnostics').textContent;
  assert.match(details,/HTTP 403/);
  assert.doesNotMatch(details,/private-token/);
});

test('auth rejection reports generic localized text without exposing the exception',async()=>{
  const ui=await fixture({auth:'reject',language:'en'});
  assert.match(ui.nodes.get('bootstrap-message').textContent,/gateway/);
  assert.doesNotMatch(ui.nodes.get('bootstrap-message').textContent,/private-token/);
  assert.equal(ui.nodes.get('login').hidden,true);
});

test('startup diagnostics show script path and error type without URL secrets or exception text',async()=>{
  const ui=await fixture({auth:'pending',hash:'#pair=private-pairing-token'});
  ui.dispatch('error',{target:ui.window,filename:'https://gateway.test/app.js?token=private-query#private-fragment',lineno:17,
    error:{name:'TypeError',message:'private-exception-text'},message:'private-event-text'});
  const text=ui.nodes.get('bootstrap-diagnostics').textContent;
  assert.match(text,/启动诊断/);assert.match(text,/TypeError @ \/app\.js:17/);assert.match(text,/auth/);
  assert.doesNotMatch(text,/private-|gateway\.test/);
});

test('unmanaged resource failures are ignored and rejection diagnostics redact untrusted messages',async()=>{
  const ui=await fixture({auth:'pending'});
  ui.dispatch('error',{target:{tagName:'SCRIPT',src:'https://gateway.test/i18n.js?private-query'}});
  assert.equal(ui.nodes.get('bootstrap-diagnostics').textContent,'');
  ui.dispatch('unhandledrejection',{reason:{name:'private-error-name',message:'private-rejection',sourceURL:'https://gateway.test/app.js?private-query'}});
  assert.match(ui.nodes.get('bootstrap-diagnostics').textContent,/Error/);
  assert.doesNotMatch(ui.nodes.get('bootstrap-message').textContent,/private-/);
  assert.doesNotMatch(ui.nodes.get('bootstrap-diagnostics').textContent,/private-/);
});

test('normal login and authenticated workspace hide startup status and cancel its error listeners',async()=>{
  for(const auth of ['anonymous','signed-in']){
    const ui=await fixture({auth});assert.equal(ui.error,null);assert.equal(ui.nodes.get('bootstrap-status').hidden,true);
    assert.equal(ui.nodes.get(auth==='anonymous'?'login':'app').hidden,false);
    assert.equal([...ui.timers.values()].some(timer=>timer.delay===30000),false);
    assert.equal(ui.listeners.get('error').size,0);ui.dispatch('error',{target:{tagName:'SCRIPT'},message:'late error'});
    assert.equal(ui.nodes.get('bootstrap-status').hidden,true);
  }
});

test('authenticated list starts before client discovery while a deep link waits for discovery',async()=>{
  const ui=await fixture({auth:'signed-in',hash:'#11111111-1111-4111-8111-111111111111',navigationPending:true});
  assert.deepEqual(ui.navigation,['refresh']);
  assert.ok(ui.requests.some(url=>url.startsWith('/api/sessions?scope=host')));
  ui.releaseNavigation();await new Promise(setImmediate);
  assert.deepEqual(ui.navigation,['refresh','open']);
});

test('cached Claude and DeepSeek rows appear before delayed client discovery',async()=>{
  for(const provider of ['claude','deepseek']){
    const hash=`#cached~desktop%3A${provider}`,ui=await fixture({auth:'signed-in',hash,cachedProvider:provider,navigationPending:true});
    assert.equal(ui.error,null);
    assert.deepEqual(ui.navigation,['preview','paint','refresh']);
    assert.equal(ui.location.hash,hash);
    const row=ui.nodes.get('app').children.find(node=>node.dataset.provider===provider);
    assert.equal(row?.textContent,'Cached chat');assert.equal(row.disabled,true);
    ui.releaseNavigation();await new Promise(setImmediate);
    assert.deepEqual(ui.navigation,['preview','paint','refresh','open']);
  }
});

test('all-disabled gateway login keeps the management shell without a Codex list error',async()=>{
  const ui=await fixture({auth:'signed-in',navigationPending:true,allDisabled:true});
  assert.equal(ui.nodes.get('app').hidden,false);
  ui.releaseNavigation();await new Promise(setImmediate);
  assert.equal(ui.nodes.get('toast').hidden,true);
});

test('manual retry preserves an unsubmitted pairing fragment after app.js has already removed it',async()=>{
  for(const mode of [{missing:'activity'},{auth:'pending'}]){
    const ui=await fixture({...mode,hash:'#pair=unsubmitted-token'});
    assert.equal(ui.location.hash,'');assert.equal(ui.writes.length,0);
    assert.doesNotMatch(ui.nodes.get('bootstrap-message').textContent,/unsubmitted-token/);
    ui.nodes.get('bootstrap-retry').onclick();
    assert.equal(ui.location.href,'https://gateway.test/?view=phone#pair=unsubmitted-token');assert.equal(ui.reloads,1);
  }
});

test('unknown pairing writes are not replayed by reload and instead request a new scan',async()=>{
  const ui=await fixture({hash:'#pair=submitted-token',pairPending:true});ui.timeout();
  assert.equal(ui.location.hash,'');assert.equal(ui.writes.length,1);assert.equal(ui.writes[0].url,'/api/pair');
  assert.match(ui.nodes.get('bootstrap-message').textContent,/重新扫描新的配对码/);
  ui.nodes.get('bootstrap-retry').onclick();assert.equal(ui.location.hash,'');assert.equal(ui.writes.length,1);assert.equal(ui.reloads,1);
});

test('the standalone app can reveal login without the optional bootstrap API',async()=>{
  const waiting=await fixture({missing:'bootstrap',auth:'pending'});assert.equal(waiting.nodes.get('bootstrap-status').hidden,false);
  const loaded=await fixture({missing:'bootstrap'});assert.equal(loaded.nodes.get('login').hidden,false);assert.equal(loaded.nodes.get('bootstrap-status').hidden,true);
});

test('Codex header Back returns to list; native Back walks file parents and chat',async()=>{
  const ui=await fixture({auth:'signed-in'}),app=ui.nodes.get('app'),back=ui.nodes.get('back'),workbench=ui.window.BridgeWorkbench;
  const session={active:'files',directory:'src/lib',files:[{id:'files',parentPath:'src',initialDirectory:''}]};workbench.current=session;app.classList.add('chat-open');
  const listRequests=()=>ui.requests.filter(url=>url.startsWith('/api/sessions?')).length;
  const initialLists=listRequests();
  back.click();assert.equal(session.directory,'src/lib');assert.equal(session.active,'files');
  assert.equal(workbench.backCalls,0);assert.equal(workbench.locateCancels,1);
  assert.equal(app.classList.contains('chat-open'),false);assert.equal(listRequests(),initialLists+1);

  session.directory='src/lib';session.active='files';app.classList.add('chat-open');
  assert.equal(ui.window.BridgeNavigation.back(),true);
  assert.equal(workbench.backCalls,1);assert.equal(session.directory,'src');assert.equal(listRequests(),initialLists+1);
  assert.equal(ui.window.BridgeNavigation.back(),true);
  assert.equal(workbench.backCalls,2);assert.equal(session.directory,'');assert.equal(session.active,'files');
  assert.equal(ui.window.BridgeNavigation.back(),true);
  assert.equal(workbench.backCalls,3);assert.equal(session.active,'chat');assert.equal(app.classList.contains('chat-open'),true);
  assert.equal(ui.window.BridgeNavigation.back(),true);
  assert.equal(workbench.backCalls,4);assert.equal(workbench.locateCancels,2);
  assert.equal(app.classList.contains('chat-open'),false);assert.equal(listRequests(),initialLists+2);
});
