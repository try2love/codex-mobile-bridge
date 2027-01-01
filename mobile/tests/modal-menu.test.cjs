'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const root=path.resolve(__dirname,'../..');
const source=fs.readFileSync(path.join(root,'mobile/shared/web/mobile-ui.js'),'utf8');

function fixture(initialDialogs=[],frame=false){
  const prompts=[],observers=[],windowEvents={},documentEvents={};
  const dialogs=[...initialDialogs];
  const app={hidden:false};
  const document={
    hidden:false,
    styleSheets:[{href:'https://gateway.test/style.css',cssRules:[],insertRule(){}}],
    documentElement:{classList:{contains:()=>false,add(){},toggle(){}}},
    getElementById:id=>id==='app'?app:null,
    querySelector:selector=>selector==='dialog[open]'?dialogs.find(dialog=>dialog.open)||null:
      selector==='dialog[open][data-mobile-immersive="true"]'?dialogs.find(dialog=>dialog.open&&dialog.immersive)||null:null,
    addEventListener:(name,listener)=>{documentEvents[name]=listener;}
  };
  const window={
    BridgeMobileStorage:{},
    prompt:(name,value)=>{prompts.push({name,value});return 'saved';},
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
  return {prompts,dialogs,document,windowEvents,documentEvents,changed};
}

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
  assert.equal(f.prompts.length,2,'menu stays unavailable while another modal remains');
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
test('immersive media hides the native overlay until returning to the underlying modal',()=>{
  const f=fixture([{open:true}]);
  const preview={open:true,immersive:true};
  f.dialogs.push(preview);f.changed();f.changed();
  preview.open=false;f.changed();
  f.dialogs[0].open=false;f.changed();
  assert.deepEqual(f.prompts.map(call=>call.value),['open','immersive','open','closed']);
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

test('native menus use only validated document states and keep inactive controls out of focus',()=>{
  const android=fs.readFileSync(path.join(root,'mobile/android/src/io/github/try2love/codexbridge/MainActivity.java'),'utf8');
  const ios=fs.readFileSync(path.join(root,'mobile/ios/BridgePreview/App.swift'),'utf8');
  const a=android.slice(android.indexOf('if(prompt.equals("codexbridge-modal:"'),android.indexOf('if(prompt.equals("codexbridge-session:"'));
  const i=ios.slice(ios.indexOf('if prompt == "codexbridge-modal:"'),ios.indexOf('if prompt == "codexbridge-logout:"'));
  assert.match(a,/view==web&&view\.hasWindowFocus\(\)&&GatewayURL\.sameOrigin\(url,pageOrigin\)&&GatewayURL\.sameOrigin\(view\.getUrl\(\),pageOrigin\)/);
  assert.match(a,/"open"\.equals\(value\)\|\|"closed"\.equals\(value\)/);
  assert.match(a,/"immersive"\.equals\(value\)\)\)\{\s*updateGatewayMenu\(menu,value\)/);
  assert.match(android,/menu\.setEnabled\(available\);menu\.setClickable\(available\);menu\.setFocusable\(available\)/);
  assert.match(android,/menu\.setImportantForAccessibility\(available\?.*IMPORTANT_FOR_ACCESSIBILITY_NO\)/);
  assert.match(i,/webView === web, connectionError == nil, UIApplication\.shared\.applicationState == \.active/);
  assert.match(i,/frame\.isMainFrame.*GatewayURL\.same\(source, documentAddress\)/s);
  assert.match(i,/\["open", "closed", "immersive"\]\.contains\(state\).*\n\s*updateGatewayMenu\(state\)/);
  assert.match(ios,/gatewayMenu\.isHidden = state == "immersive"\s+gatewayMenu\.isEnabled = available\s+gatewayMenu\.isUserInteractionEnabled = available\s+gatewayMenu\.accessibilityElementsHidden = !available/);
  assert.match(ios,/updateGatewayMenu\("closed"\)\s+gatewayMenu\.isHidden = home/);
  const ets=path.join(root,'mobile/harmony/entry/src/main/ets');
  const bridge=fs.readFileSync(path.join(ets,'services/NativeBridge.ets'),'utf8');
  const page=fs.readFileSync(path.join(ets,'pages/Index.ets'),'utf8');
  assert.match(bridge,/this\.guard\.accepts\(url, this\.controller\.getUrl\(\)\).*?message\.endsWith.*?action === 'codexbridge-modal' && \['open', 'closed', 'immersive'\]\.includes\(value\).*?this\.modalChanged/s);
  assert.match(page,/available: this\.webModal === 'closed'[\s\S]*?HitTestMode\.None[\s\S]*?'no-hide-descendants'/);
});
