'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const source=fs.readFileSync(path.join(__dirname,'../android/assets/mobile-session.js'),'utf8');
function fixture({authenticated=false,frame=false}={}){
 const events={},listeners={},calls=[],window={prompt:(...args)=>calls.push(args)};window.top=frame?{}:window;
  const document={visibilityState:'visible',addEventListener:(name,fn)=>{events[name]=fn;listeners[name]=(listeners[name]||0)+1;},getElementById:()=>({hidden:!authenticated})};
  const context={window,document};vm.runInNewContext(source,context);
  return {events,listeners,calls,document,window,inject:()=>vm.runInNewContext(source,context)};
}
test('Android persists session immediately after login without exposing credentials',()=>{
 const f=fixture();assert.equal(f.calls.length,0);f.events['bridge-authenticated']();
 assert.deepEqual(f.calls,[['codexbridge-session:__BRIDGE_CLIPBOARD_TOKEN__','']]);
});
test('an already authenticated page persists its renewed session; embedded frames cannot',()=>{
 assert.equal(fixture({authenticated:true}).calls.length,1);const f=fixture({frame:true});assert.equal(f.calls.length,0);assert.equal(f.events['bridge-authenticated'],undefined);
});
test('successful logout asks the native shell to clear only its binding',()=>{
 const f=fixture();f.events['bridge-logged-out']();
 assert.deepEqual(f.calls,[['codexbridge-logout:__BRIDGE_CLIPBOARD_TOKEN__','']]);
});
test('an authenticated page losing authorization asks for one guarded native recovery',()=>{
 const f=fixture({authenticated:true});f.events['bridge-auth-lost']();
 assert.deepEqual(f.calls.at(-1),['codexbridge-auth-lost:__BRIDGE_CLIPBOARD_TOKEN__','']);
});

test('visible chat signals carry only its routing identity and register once',()=>{
 const f=fixture();f.inject();f.events['bridge-chat-visible']({detail:{threadId:'chat',host:'desktop:claude',text:'private'}});
 assert.ok(Object.values(f.listeners).every(count=>count===1));
 assert.deepEqual(f.calls,[['codexbridge-chat-visible:__BRIDGE_CLIPBOARD_TOKEN__','{"threadId":"chat","host":"desktop:claude"}']]);
 for(const detail of [{},{threadId:'',host:'local'},{threadId:'x'.repeat(513),host:'local'},{threadId:'chat',host:null},{threadId:'chat',host:'x'.repeat(257)}])f.events['bridge-chat-visible']({detail});
 f.document.visibilityState='hidden';f.events['bridge-chat-visible']({detail:{threadId:'chat',host:'local'}});
 assert.equal(f.calls.length,1);
});

test('only the currently displayed and loaded chat requests notification cleanup',()=>{
 const appSource=fs.readFileSync(path.join(__dirname,'../../web/shell/app.js'),'utf8');
 const report=appSource.slice(appSource.indexOf('function reportVisibleChat(){'),appSource.indexOf('\ndesktopSessions.onDetailReady='));
 const events=[],app={hidden:false},document={hidden:false,dispatchEvent:event=>events.push(event.detail)};
 const context={document,window:{},$:()=>app,isCodexClient:value=>value==='codex',clientNavigation:{provider:'codex',acknowledgeChat(){}},currentId:'chat-A',currentHost:'local',chatTimeline:{cached:false,meta:{loadingHistory:false}},visibleChat:()=>true,desktopSessions:{sid:'chat-B',provider:'claude',state:{},visibleActivity:()=>true},CustomEvent:class{constructor(type,options){this.detail=options.detail;}}};
 vm.createContext(context);vm.runInContext(report,context);
 const run=()=>vm.runInContext('reportVisibleChat()',context);
 run();assert.deepEqual(JSON.parse(JSON.stringify(events.pop())),{threadId:'chat-A',host:'local'});
 for(const [target,key,value] of [[document,'hidden',true],[context.window,'BridgeChatForeground',false],[app,'hidden',true],[context.chatTimeline,'cached',true],[context.chatTimeline.meta,'loadingHistory',true],[context,'visibleChat',()=>false]]){
  const prior=target[key];target[key]=value;run();target[key]=prior;assert.equal(events.length,0);
 }
 context.clientNavigation.provider='claude';run();assert.deepEqual(JSON.parse(JSON.stringify(events.pop())),{threadId:'chat-B',host:'desktop:claude'});
 context.desktopSessions.state=null;run();assert.equal(events.length,0);
 context.desktopSessions.state={};context.desktopSessions.visibleActivity=()=>false;run();assert.equal(events.length,0);
});


test('voice transfer resubmits only a focus-deferred chunk or its cancellation',()=>{
 const ui=fs.readFileSync(path.join(__dirname,'../shared/web/mobile-ui.js'),'utf8');
 const calls=[], events={}, accepted=[];
 let focused=true;
 const window={addEventListener:(name,handler)=>{events[name]=handler;},prompt(_,value){
  calls.push(value);
  if(!focused)return 'waitForFocus';
  accepted.push(value);return 'queued';
 }};
 window.top=window;
 const document={addEventListener:window.addEventListener,dispatchEvent(){}};
 vm.runInNewContext(ui.slice(ui.indexOf('(function bindVoice()'),ui.indexOf("document.dispatchEvent(new Event('bridge-voice-ready'))"))+'})();',
   {window,document,crypto:require('node:crypto').webcrypto,setTimeout});
 const device=window.BridgeVoiceDevice;
 const start=()=>{
  events.click({isTrusted:true,target:{closest:()=>({dataset:{voiceGesture:'acquire'}})}});
  const job=device.start('acquire',{},()=>{});
  if(!job)return null;
  device.receive(JSON.parse(calls.at(-1)).id,'next','{}');
  return job;
 };
 const job=start();focused=false;
 assert.equal(job.reply({offset:42}),true);
 assert.equal(job.reply({offset:77}),false);
 device.resume();focused=true;device.resume();device.resume();
 assert.equal(accepted.length,2);assert.match(accepted[1],/^pack:.*"offset":42/);
 job.cancel();
 const next=start();focused=false;
 next.reply({offset:88});next.cancel();
 assert.equal(start(),null);
 focused=true;device.resume();
 assert.equal(JSON.parse(accepted.at(-1)).op,'cancel');
 assert.equal(accepted.filter(x=>x.startsWith('pack:')).length,1);
 const other=start();focused=false;other.reply({offset:99});events.pagehide();
 const before=calls.length;focused=true;device.resume();
 assert.equal(calls.length,before);
});

function downloadPage(route,frame=false){
 const ui=fs.readFileSync(path.join(__dirname,'../shared/web/mobile-ui.js'),'utf8');
 const start=ui.indexOf("if (window === window.top) document.addEventListener('click'");
 const calls=[],events={},window={prompt:(...args)=>{calls.push(args);return 'queued';}};
 window.top=frame?{}:window;
 window.BridgeMobileCapabilities={fileDownload:true,diagnosticsExport:true};
 if(route==='direct')window.BridgeDirect={};
 if(route==='cloud')window.BridgeCloudWorkbench=true;
 const base='http://127.0.0.1:1234'+(route==='direct'?'/d/'+'a'.repeat(32):'');
 const document={addEventListener:(name,fn)=>events[name]=fn};
 const context={window,document,location:{href:base+'/'},BridgeDownload:require('../../web/features/workspace/downloads.js')};
 vm.runInNewContext(ui.slice(start,ui.indexOf('let focusedAnswer',start)),context);
 return {base,window,events,calls};
}
for(const route of ['direct','cloud'])test(route+' native file actions send a single checked prompt without navigating the WebView',()=>{
 const f=downloadPage(route),path='/api/sessions/11111111-1111-4111-8111-111111111111/files/'+'b'.repeat(64);
 const anchor={href:f.base+path,hasAttribute:()=>false};
 const event={isTrusted:true,defaultPrevented:false,button:0,target:{closest:()=>anchor},preventDefault(){this.prevented=true;}};
 for(const change of [{isTrusted:false},{defaultPrevented:true},{button:1},{metaKey:true},{ctrlKey:true},{shiftKey:true},{altKey:true},{target:{closest:()=>null}}]){
  f.events.click({...event,...change});assert.equal(f.calls.length,0);
 }
 for(const href of ['https://other.invalid'+path,f.base+'/api/auth',f.base+path+'#preview','http://127.0.0.1:1234/d/'+'c'.repeat(32)+path]){
  anchor.href=href;f.events.click(event);assert.equal(f.calls.length,0);
 }
 anchor.href=f.base+path;
 const capabilities=f.window.BridgeMobileCapabilities;
 f.window.BridgeMobileCapabilities={};f.events.click(event);assert.equal(f.calls.length,0);
 f.window.BridgeMobileCapabilities=capabilities;
 anchor.hasAttribute=()=>true;f.events.click(event);assert.equal(f.calls.length,0);
 anchor.hasAttribute=()=>false;
 for(const [index,url] of [path,'/api/desktop-sessions/claude/workspace/download?path=app.apk','/api/sessions/diagnostics'].entries()){
  anchor.href=f.base+url;anchor.id=index===2?'session-diagnostics-export':'';
  event.prevented=false;f.events.click(event);
  assert.equal(event.prevented,true);assert.equal(f.calls.length,index+1);
  assert.deepEqual(f.calls.at(-1),['codexbridge-download:__BRIDGE_CLIPBOARD_TOKEN__',anchor.href]);
 }
 assert.equal(downloadPage(route,true).events.click,undefined);
 const legacy=downloadPage('legacy');legacy.events.click(event);assert.equal(legacy.calls.length,0);
});

test('Android direct and cloud download gates keep source, token, view and destination checks',()=>{
 const app=fs.readFileSync(path.join(__dirname,'../android/src/io/github/try2love/codexbridge/MainActivity.java'),'utf8');
 const gate=app.slice(app.indexOf('if(prompt.startsWith("codexbridge-download:"))'),app.indexOf('if(prompt.equals("codexbridge-system-bars:"'));
 for(const condition of ['prompt.equals("codexbridge-download:"+clipboardToken)','view!=web','directBase==null','cloudDownloadGrant==null','!resumed','!view.hasWindowFocus()','!pageReady','navigationFailed','scope.equals(ArtifactDownload.documentScope(url,pageOrigin))','value.length()>16384','!ArtifactDownload.accepts(value,scope)'])assert.ok(gate.includes(condition),condition);
 assert.ok(gate.indexOf('result.cancel()')<gate.indexOf('downloadArtifact(value)'));
 assert.match(app,/setDownloadListener[\s\S]*?web==downloadView&&!cloudView&&directBase==null/);
});
