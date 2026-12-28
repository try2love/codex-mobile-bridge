'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const root=path.resolve(__dirname,'../..');
const app=fs.readFileSync(path.join(root,'web/shell/app.js'),'utf8');
const host=fs.readFileSync(path.join(root,'mobile/shared/cloud/src/host.js'),'utf8');
const functions=app.slice(app.indexOf('function listAuthIdentity('),app.indexOf('function restoreCodexFilters('));
function storage(map=new Map()){return {get length(){return map.size;},key:i=>[...map.keys()][i],getItem:k=>map.get(k)??null,setItem:(k,v)=>map.set(k,String(v)),removeItem:k=>map.delete(k)};}
function page(port,disk){
 const localStorage=storage(),sessionStorage=storage();
 class XHR{open(method,url,async){assert.equal(async,false);assert.equal(url,'/cmb-cloud-state');this.method=method;}setRequestHeader(k,v){assert.equal(k,'X-CMB-Cloud-View');assert.equal(v,'a'.repeat(32));}send(raw){this.status=200;if(raw){const op=JSON.parse(raw);if(op.value===null)disk.delete(op.key);else disk.set(op.key,op.value);}this.responseText=JSON.stringify(this.method==='GET'?Object.fromEntries(disk):{});}}
 const context=vm.createContext({localStorage,sessionStorage,XMLHttpRequest:XHR,Request,Headers,URL,fetch:()=>{},console,
  location:{origin:'http://127.0.0.1:'+port,pathname:'/',search:'',hash:'#cmb-cloud='+'a'.repeat(32)},history:{replaceState(){}},
  listIdentity:'a'.repeat(64),listSource:'all',selectedCodexEntry:null,listRows:[],availableSources:[],listHostIds:[],listHasMore:false,
  $:id=>({search:{value:''},archived:{checked:false},'list-mode':{value:'recent'}}[id]),
  pinRow:r=>r,renderSourceFilter(){},renderList(){}});
 context.window=context;vm.runInContext(host+'\n'+functions,context);return context;
}
test('cloud list snapshot is available after reopening on a different loopback port',()=>{
 const disk=new Map(),first=page(41001,disk);first.listRows=[{id:'cached',host:'local',title:'Saved chat',recency:1}];
 first.saveListSnapshot(first.currentListFilter());
 const next=page(41002,disk);
 assert.equal(next.restoreListSnapshot(),true);
 assert.equal(next.listRows[0].id,'cached');
});
test('cloud list identity follows the stable account scope rather than temporary session authorization',()=>{
 const ui=page(41001,new Map()),sync={version:1,gatewayId:'b'.repeat(32),identity:'a'.repeat(64)};
 const first=ui.listAuthIdentity({authenticated:true,listCacheIdentity:'c'.repeat(64),sessionSync:sync});
 const next=ui.listAuthIdentity({authenticated:true,listCacheIdentity:'d'.repeat(64),sessionSync:sync});
 assert.equal(first,next);
 assert.notEqual(first,ui.listAuthIdentity({authenticated:true,listCacheIdentity:'d'.repeat(64),sessionSync:{...sync,identity:'e'.repeat(64)}}));
 assert.equal(ui.listAuthIdentity({authenticated:false,sessionSync:sync}),'');
 ui.BridgeCloudWorkbench=false;
 assert.equal(ui.listAuthIdentity({authenticated:true,listCacheIdentity:'c'.repeat(64),sessionSync:sync}),'c'.repeat(64));
});

function previewPage({delayedNative=false,platform='Android'}={}){
 const ui=page(41003,new Map()),listeners=new Map(),events=[];
 const on=(name,fn)=>{if(!listeners.has(name))listeners.set(name,new Set());listeners.get(name).add(fn);};
 const emit=event=>{for(const fn of listeners.get(event.type)||[])fn(event);};
 Object.assign(ui,{URLSearchParams,AbortController,navigator:{userAgent:'BridgeMobile/0603-'+platform,onLine:true},
  setTimeout:(fn,ms)=>{const timer=setTimeout(fn,ms);timer.unref();return timer;},clearTimeout,
  Event:class{constructor(type){this.type=type;}},CustomEvent:class{constructor(type,options){this.type=type;this.detail=options?.detail;}},
  document:{hidden:false,documentElement:{dataset:{},hasAttribute:()=>false},addEventListener:on,dispatchEvent:emit},
  addEventListener:on,removeEventListener:(name,fn)=>listeners.get(name)?.delete(fn),dispatchEvent:emit,
  BridgeChatSyncCache:{owner:null},BridgeChatForeground:!delayedNative,
  browserNavigation:{read:()=>null},csrf:'',showLogin(){events.push('login');},clearListSnapshot(){events.push('cleared');},authLost(){events.push('rejected');},
  enter:async(auth,options)=>{events.push(options?.preview?'preview':'live');ui.display=auth;},
 });
 const owner={version:1,gatewayId:'b'.repeat(32),identity:'a'.repeat(64)};
 let resolveAuth,rejectAuth,resolveNative;const auth=new Promise((resolve,reject)=>{resolveAuth=resolve;rejectAuth=reject;});
 ui.api=async(path,body,signal,current,onlineOnly)=>{assert.equal(path,'/api/auth');assert.equal(onlineOnly,true);return auth;};
 const nativeResult={sessions:[{id:JSON.stringify(['codex','local','saved']),title:'Saved',syncedAt:1}],lang:'zh'};
 ui.CodexBridgeNativeOffline={request:async command=>{
  assert.equal(command.type,'preview');assert.equal(command.gatewayId,owner.gatewayId);assert.equal(command.identity,owner.identity);
  if(command.action==='list')return delayedNative?new Promise(resolve=>resolveNative=resolve):nativeResult;
  if(command.action==='session')return {id:command.sessionId,turns:[],before:null};
  throw Error('Not a local read');
 }};
 ui.BridgeLocalStateStorage.setItem('cloud-list-owner-v1',JSON.stringify({owner,name:'Cached computer'}));
 for(const file of ['offline-reader.js','hot-offline.js'])vm.runInContext(fs.readFileSync(path.join(root,'web/features/chat/offline-reader',file),'utf8'),ui);
 return {ui,events,owner,nativeResult,live:(scope=owner)=>resolveAuth({authenticated:true,csrf:'fresh',sessionSync:scope}),reject:status=>rejectAuth(Object.assign(Error('network'),{status})),
  attach(){ui.BridgeChatForeground=true;emit({type:'codexbridge-native-offline-state'});},completeNative:()=>resolveNative(nativeResult)};
}
const tick=()=>new Promise(setImmediate);
test('cloud entry presents a read-only cached list while real authentication is pending',async()=>{
 const f=previewPage(),pending=f.ui.BridgeHotOffline.startCloud();await tick();
 assert.deepEqual(f.events,['preview']);assert.equal(f.ui.BridgeChatSyncCache.owner,null);
 assert.equal(f.ui.OfflineChatReader.enabled,true);
 const list=await f.ui.OfflineChatReader.request('/api/sessions');assert.equal(list.sessions[0].title,'Saved');
 await assert.rejects(f.ui.OfflineChatReader.request('/api/sessions/saved/send',{text:'must not send'}),/Read only/);
 const history=await f.ui.OfflineChatReader.request('/api/sessions/saved/sync');assert.equal(history.readOnly,true);
 f.live();assert.equal(await pending,true);assert.deepEqual(f.events,['preview','live']);assert.equal(f.ui.csrf,'fresh');assert.equal(f.ui.OfflineChatReader.enabled,false);
});
test('late native cache reply cannot replace a page that has already authenticated',async()=>{
 const f=previewPage({delayedNative:true}),pending=f.ui.BridgeHotOffline.startCloud();f.attach();await tick();
 f.live();assert.equal(await pending,true);f.completeNative();await tick();
 assert.deepEqual(f.events,['live']);assert.equal(f.ui.OfflineChatReader.enabled,false);
});
test('connection failure preserves the local view and does not fabricate online authorization',async()=>{
 const f=previewPage(),pending=f.ui.BridgeHotOffline.startCloud();await tick();f.reject();
 assert.equal(await pending,true);assert.deepEqual(f.events,['preview']);assert.equal(f.ui.BridgeChatSyncCache.owner,null);
 assert.equal(f.ui.csrf,'');assert.equal(f.ui.OfflineChatReader.enabled,true);
 f.ui.document.dispatchEvent({type:'bridge-auth-lost'});
 assert.equal(f.ui.OfflineChatReader.enabled,false);
});
test('persisted cloud display metadata contains no live authorization or CSRF token',()=>{
 const f=previewPage();f.ui.BridgeHotOffline.rememberCloud({authenticated:true,csrf:'secret',sessionSync:{...f.owner,extra:'secret'},computer:{name:'Test'},uiLanguage:'zh',password:'secret'});
 const saved=f.ui.BridgeLocalStateStorage.getItem('cloud-list-owner-v1');assert(!saved.includes('secret'));assert(!saved.includes('authenticated'));
 f.ui.BridgeHotOffline.forgetCloud();assert.equal(f.ui.BridgeLocalStateStorage.getItem('cloud-list-owner-v1'),null);
});

test('a changed online account clears the previous preview before entering the live account',async()=>{
 const f=previewPage(),pending=f.ui.BridgeHotOffline.startCloud();await tick();f.live({...f.owner,identity:'f'.repeat(64)});
 await pending;assert.deepEqual(f.events,['preview','cleared','login','live']);
});

for(const platform of ['iOS','HarmonyOS'])test(platform+' uses the same cache-first cloud page without granting writes',async()=>{
 const f=previewPage({platform}),pending=f.ui.BridgeHotOffline.startCloud();await tick();
 assert.deepEqual(f.events,['preview']);assert.equal(f.ui.csrf,'');
 await assert.rejects(f.ui.OfflineChatReader.request('/api/sessions/saved/send',{text:'blocked'}),/Read only/);
 f.live();assert.equal(await pending,true);assert.deepEqual(f.events,['preview','live']);
});

for(const platform of ['iOS','HarmonyOS'])test(platform+' admits a scoped snapshot without enumerating native history',async()=>{
 const f=previewPage({platform}),commands=[];
 const key='codex-list-v1:'+f.owner.identity+':'+JSON.stringify(['',false,'all','recent']);
 f.ui.BridgeLocalStateStorage.setItem(key,JSON.stringify({rows:[{id:'fast',title:'Snapshot'}]}));
 f.ui.CodexBridgeNativeOffline.request=async command=>{commands.push(command);return {sessions:[],composerWritable:false};};
 const pending=f.ui.BridgeHotOffline.startCloud();await tick();
 assert.equal(commands.length,1);assert.equal(commands[0].type,'preview');
 assert.equal(commands[0].snapshotOnly,true);assert.equal(commands[0].identity,f.owner.identity);
 assert.equal(commands[0].gatewayId,f.owner.gatewayId);
 assert.deepEqual(f.events,['preview']);assert.equal(f.ui.csrf,'');
 assert.equal((await f.ui.OfflineChatReader.request('/api/sessions')).sessions[0].title,'Snapshot');
 f.live();await pending;assert.deepEqual(f.events,['preview','live']);
});

test('an archive reply after backgrounding cannot reveal the cached list',async()=>{
 const f=previewPage({delayedNative:true,platform:'iOS'}),pending=f.ui.BridgeHotOffline.startCloud();
 f.attach();await tick();f.ui.BridgeChatForeground=false;f.completeNative();await tick();
 assert.deepEqual(f.events,[]);assert.equal(f.ui.OfflineChatReader.enabled,false);
 f.ui.BridgeChatForeground=true;f.live();await pending;assert.deepEqual(f.events,['live']);
});

test('a rejected owner check never displays a stored list even if it has cached rows',async()=>{
 const f=previewPage({platform:'HarmonyOS'});
 f.ui.BridgeLocalStateStorage.setItem('codex-list-v1:'+f.owner.identity+':[]',JSON.stringify({rows:[{id:'cached'}]}));
 f.ui.CodexBridgeNativeOffline.request=async()=>{throw Error('Owner changed');};
 const pending=f.ui.BridgeHotOffline.startCloud();await tick();
 assert.deepEqual(f.events,[]);f.live();await pending;assert.deepEqual(f.events,['live']);
});

test('cloud HTTP denial cancels a pending archive read without waiting or reviving the preview',async()=>{
 const f=previewPage({platform:'HarmonyOS',delayedNative:true}),pending=f.ui.BridgeHotOffline.startCloud();
 f.attach();await tick();f.reject(403);await assert.rejects(pending,{status:403});
 f.completeNative();await tick();assert.deepEqual(f.events,[]);assert.equal(f.ui.OfflineChatReader.enabled,false);
});
