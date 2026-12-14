'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const root=path.resolve(__dirname,'../..');
const source=fs.readFileSync(path.join(root,'mobile/shared/web/mobile-ui.js'),'utf8');

function fixture(initialDialogs=[],frame=false,primaryTabs=false,reply='saved'){
  const prompts=[],observers=[],windowEvents={},documentEvents={};
  const dialogs=[...initialDialogs];
  const classes=new Set();
  const app={hidden:false,classList:new Set(),querySelector:selector=>selector==='.client-picker'&&app.picker};
  app.classList.contains=name=>app.classList.has(name);
  const document={
    hidden:false,
    styleSheets:[{href:'https://gateway.test/style.css',cssRules:[],insertRule(){}}],
    documentElement:{classList:{contains:name=>classes.has(name),add:name=>classes.add(name),toggle:(name,on)=>on?classes.add(name):classes.delete(name)}},
    getElementById:id=>id==='app'?app:null,
    querySelector:selector=>selector==='dialog[open]'?dialogs.find(dialog=>dialog.open)||null:null,
    addEventListener:(name,listener)=>{documentEvents[name]=listener;}
  };
  const window={
    BridgeMobileStorage:{},
    BridgeMobileCapabilities:{primaryTabs},
    prompt:(name,value)=>{prompts.push({name,value});return reply;},
    addEventListener:(name,listener)=>{windowEvents[name]=listener;}
  };
  window.top=frame?{}:window;
  class MutationObserver{
    constructor(callback){this.callback=callback;observers.push(this);}
    observe(target,options){this.target=target;this.options=options;}
  }
  vm.runInNewContext(source,{URL,location:{origin:'https://gateway.test',host:'gateway.test'},document,window,MutationObserver});
  const modalObserver=observers.find(observer=>observer.target===document.documentElement);
  assert.ok(modalObserver,'shared script observes the document for modal changes');
  const changed=()=>modalObserver.callback();
  const pageChanged=()=>observers.filter(observer=>observer.target===app).forEach(observer=>observer.callback());
  return {prompts,dialogs,document,windowEvents,documentEvents,changed,pageChanged,classes,app};
}

test('primary tabs activate after acknowledgement and track only main frame page changes',()=>{
  const pages=fixture=>fixture.prompts.filter(call=>call.name==='codexbridge-page:__BRIDGE_CLIPBOARD_TOKEN__').map(call=>call.value);
  const main=fixture([],false,true);
  assert.ok(main.classes.has('bridge-primary-tabs'));
  main.pageChanged();main.app.classList.add('chat-open');main.pageChanged();main.pageChanged();
  main.app.hidden=true;main.pageChanged();main.document.hidden=true;main.app.hidden=false;main.pageChanged();
  assert.deepEqual(pages(main),['list','detail','login']);
  main.document.hidden=false;main.windowEvents['bridge-chat-foreground']({detail:{foreground:true}});
  assert.deepEqual(pages(main),['list','detail','login','detail']);
  assert.deepEqual(pages(fixture()),[]);
  assert.deepEqual(pages(fixture([],true,true)),[]);
  assert.equal(fixture([],false,true,null).classes.has('bridge-primary-tabs'),false);
  assert.equal(main.classes.has('bridge-client-picker'),false);
  main.app.picker=true;main.pageChanged();
  assert.ok(main.classes.has('bridge-client-picker'));
  main.app.picker=false;main.pageChanged();
  assert.equal(main.classes.has('bridge-client-picker'),false);
  assert.match(source,/bridge-primary-tabs\.bridge-client-picker .*client-switch-dock/);
});

test('iOS retains the active document while changing tabs and validates the page state',()=>{
  const ios=fs.readFileSync(path.join(root,'mobile/ios/BridgePreview/App.swift'),'utf8');
  const signal=ios.slice(ios.indexOf('if prompt == "codexbridge-page:" + clipboardToken'),ios.indexOf('if prompt == "codexbridge-modal:"'));
  for(const boundary of ['webView === web','connectionError == nil','applicationState == .active','frame.isMainFrame','GatewayURL.same(source, documentAddress)','GatewayURL.same(current, documentAddress)','GatewayPage(rawValue: value)','updatePageBottom()']) assert.ok(signal.includes(boundary),boundary);
  const tabs=ios.slice(ios.indexOf('private func selectPrimary('),ios.indexOf('private func navigation(home:'));
  assert.doesNotMatch(tabs,/clear\(\)|stopLoading|loadNative/);
  assert.match(tabs,/page.isHidden = !chat/);
  assert.match(tabs,/populateSettings\(content, sheet: nil\)/);
  assert.match(ios,/overlap == 0 && .*gatewayPage != .detail && !gatewayModal/);
  assert.match(ios,/webView === web, primarySelection == .chats, connectionError == nil, presentedViewController == nil/);
});

test('native menu follows any open dialog through long scrolling, nesting, and close',()=>{
  const f=fixture();
  assert.deepEqual(f.prompts.map(call=>call.value),['closed']);
  assert.equal(f.prompts[0].name,'codexbridge-modal:__BRIDGE_CLIPBOARD_TOKEN__');
  const webhook={open:true},other={open:true};
  f.dialogs.push(webhook);f.changed();
  assert.deepEqual(f.prompts.map(call=>call.value),['closed','open']);
  for(let index=0;index<100;index++)f.changed();
  assert.equal(f.prompts.length,2,'scroll and subtree changes do not reveal the menu');
  f.dialogs.push(other);f.changed();webhook.open=false;f.changed();
  assert.equal(f.prompts.length,2,'menu stays hidden while another modal remains');
  other.open=false;f.changed();
  assert.deepEqual(f.prompts.map(call=>call.value),['closed','open','closed']);
  const late={open:true};f.dialogs.push(late);f.changed();
  assert.equal(f.prompts.at(-1).value,'open','new dialogs are covered without a dialog ID list');
  late.open=false;f.changed();
  assert.equal(f.prompts.at(-1).value,'closed');
});

test('foreground return resends the current modal state to both native shells',()=>{
  const f=fixture(),modal={open:true};f.dialogs.push(modal);f.changed();
  f.windowEvents.focus();
  assert.equal(f.prompts.at(-1).value,'open');
  f.document.hidden=true;f.documentEvents.visibilitychange();
  const before=f.prompts.length;
  f.document.hidden=false;f.documentEvents.visibilitychange();
  assert.equal(f.prompts.length,before+1);
  modal.open=false;f.changed();assert.equal(f.prompts.at(-1).value,'closed');
});
test('an already open modal is reported on initial injection',()=>{
  const f=fixture([{open:true}]);assert.deepEqual(f.prompts.map(call=>call.value),['open']);
});

test('both mobile apps forward only supported theme preferences from the main frame',()=>{
  const f=fixture();
  for(const theme of ['dark','light','system'])f.documentEvents['bridge-theme-change']({detail:{theme,private:'ignored'}});
  const calls=f.prompts.filter(call=>call.name.startsWith('codexbridge-theme:'));
  assert.deepEqual(calls.map(call=>call.value),['dark','light','system']);
  for(const theme of ['',null,'auto','dark\n'])f.documentEvents['bridge-theme-change']({detail:{theme}});
  assert.equal(f.prompts.filter(call=>call.name.startsWith('codexbridge-theme:')).length,3);
  assert.equal(fixture([],true).documentEvents['bridge-theme-change'],undefined);
});

test('both native shells accept only a validated current-page modal signal',()=>{
  const android=fs.readFileSync(path.join(root,'mobile/android/src/io/github/try2love/codexbridge/MainActivity.java'),'utf8');
  const ios=fs.readFileSync(path.join(root,'mobile/ios/BridgePreview/App.swift'),'utf8');
  const a=android.slice(android.indexOf('if(prompt.equals("codexbridge-modal:"'),android.indexOf('if(prompt.equals("codexbridge-session:"'));
  const i=ios.slice(ios.indexOf('if prompt == "codexbridge-modal:"'),ios.indexOf('if prompt == "codexbridge-logout:"'));
  assert.match(a,/view==web&&view\.hasWindowFocus\(\)&&GatewayURL\.sameOrigin\(url,pageOrigin\)&&GatewayURL\.sameOrigin\(view\.getUrl\(\),pageOrigin\)/);
  assert.match(a,/"open"\.equals\(value\)\|\|"closed"\.equals\(value\)/);
  assert.match(a,/menu\.setVisibility\(open\?View\.GONE:View\.VISIBLE\);menu\.setEnabled\(!open\)/);
  assert.match(i,/webView === web, connectionError == nil, UIApplication\.shared\.applicationState == \.active/);
  assert.match(i,/frame\.isMainFrame.*GatewayURL\.same\(source, documentAddress\)/s);
  assert.match(i,/gatewayModal = state == "open"[\s\S]*gatewayMenu\.isHidden = gatewayModal \|\| primarySelection != .chats; gatewayMenu\.isEnabled = !gatewayModal/);
  assert.match(ios,/gatewayMenu\.isHidden = home\s+gatewayMenu\.isEnabled = true/);
});
