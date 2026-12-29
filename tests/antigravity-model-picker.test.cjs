'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path'),{webcrypto}=require('node:crypto');

function fixture({nowMs=()=>Date.now()}={}){
  const listeners={},storage=new Map(),sessionStore=new Map();
  let document;
  class Node {
    constructor(tag='div'){
      this.nodeType=tag==='#text'?3:1;
      this.tagName=tag.toUpperCase();
      this.children=[];
      this.parentElement=null;
      this.dataset={};
      this.attributes={};
      this.hidden=false;
      this.disabled=false;
      this.value='';
      this.className='';
      this._text='';
      this.style={setProperty(){}};
      this.scrollHeight=100;
      this.scrollTop=0;
      this.clientHeight=100;
      this.clientWidth=1000;
      this.open=false;
      this.options=this.children;
      this.classList={
        contains:n=>this.className.split(' ').includes(n),
        add:(...ns)=>this.className=[...new Set([...this.className.split(' ').filter(Boolean),...ns])].join(' '),
        remove:(...ns)=>this.className=this.className.split(' ').filter(n=>!ns.includes(n)).join(' '),
        toggle:(n,v)=>{v=v??!this.classList.contains(n);this.classList[v?'add':'remove'](n);return v;},
      };
    }
    get textContent(){return this._text+this.children.map(n=>n.textContent).join('');}
    set textContent(v){this._text=String(v??'');this.children=[];this.options=this.children;}
    getBoundingClientRect(){return {width:this.clientWidth,top:0,bottom:this.clientHeight};}
    get ownerDocument(){return document;}
    get firstElementChild(){return this.children[0];}
    get firstChild(){return this.children[0]||null;}
    get nextSibling(){return this.parentElement?.children[this.parentElement.children.indexOf(this)+1]||null;}
    get lastChild(){return this.children.at(-1);}
    get childNodes(){return this.children;}
    get isConnected(){return !!this.parentElement;}
    append(...nodes){for(let n of nodes){if(typeof n==='string')n=document.createTextNode(n);n.remove();n.parentElement=this;this.children.push(n);}}
    prepend(...nodes){for(const n of [...nodes].reverse()){n.remove();n.parentElement=this;this.children.unshift(n);}}
    replaceChildren(...nodes){for(const n of this.children)n.parentElement=null;this.children=[];this.options=this.children;this._text='';this.append(...nodes);}
    remove(){if(this.parentElement){const p=this.parentElement;p.children.splice(p.children.indexOf(this),1);this.parentElement=null;}}
    after(...nodes){const p=this.parentElement;if(!p)return;let i=p.children.indexOf(this)+1;for(const n of nodes){n.remove();n.parentElement=p;p.children.splice(i++,0,n);}}
    insertBefore(n,next){n.remove();n.parentElement=this;const i=this.children.indexOf(next);this.children.splice(i<0?this.children.length:i,0,n);}
    add(option){this.append(option);if(this.children.length===1)this.value=option.value;}
    setAttribute(k,v){this.attributes[k]=String(v);if(k==='class')this.className=v;if(k.startsWith('data-'))this.dataset[k.slice(5).replace(/-([a-z])/g,(_,c)=>c.toUpperCase())]=v;}
    getAttribute(k){return this.attributes[k];}
    removeAttribute(k){delete this.attributes[k];}
    addEventListener(type,fn){(this._listeners??={})[type]??=[];this._listeners[type].push(fn);}
    removeEventListener(type,fn){const list=this._listeners?.[type];if(list){const i=list.indexOf(fn);if(i>=0)list.splice(i,1);}}
    matches(selector){
      return selector.split(',').some(s=>{
        s=s.trim();
        if(s==='input:checked')return this.tagName==='INPUT'&&this.checked;
        if(s.startsWith('.'))return s.slice(1).split('.').every(name=>this.classList.contains(name));
        if(s.startsWith('#'))return this.id===s.slice(1);
        const tagCls=s.match(/^([a-z]+)((?:\.[a-z0-9_-]+)+)$/i);
        if(tagCls)return this.tagName===tagCls[1].toUpperCase()&&tagCls[2].slice(1).split('.').every(name=>this.classList.contains(name));
        const attr=s.match(/^([a-z]+)?\[([^=\]]+)(?:="?([^"\]]+)"?)?\]$/i);
        if(attr){
          const tagOk=!attr[1]||this.tagName===attr[1].toUpperCase();
          const val=this.attributes[attr[2]]??(attr[2]==='value'?this.value:undefined);
          return tagOk&&(attr[3]===undefined?val!==undefined:String(val)===attr[3]);
        }
        return this.tagName===s.toUpperCase();
      });
    }
    closest(selector){return this.matches(selector)?this:this.parentElement?.closest(selector)||null;}
    querySelectorAll(selector){return this.children.flatMap(n=>[...(n.matches(selector)?[n]:[]),...n.querySelectorAll(selector)]);}
    querySelector(selector){return this.querySelectorAll(selector)[0]||null;}
    showModal(){this.open=true;}
    close(){this.open=false;this.onclose?.();for(const fn of [...(this._listeners?.close||[])])fn();}
    focus(){document.activeElement=this;}
    select(){}
    setSelectionRange(start,end){this.selectionStart=start;this.selectionEnd=end;}
    click(){return this.onclick?.({preventDefault(){}});}
    contains(n){return n===this||this.children.some(c=>c.contains(n));}
  }
  document={
    body:new Node('body'),
    documentElement:new Node('html'),
    hidden:false,
    activeElement:null,
    getSelection:()=>null,
    createElement:tag=>new Node(tag),
    createElementNS:(_,tag)=>new Node(tag),
    createTextNode:text=>{const n=new Node('#text');n.textContent=text;return n;},
    querySelectorAll:s=>document.body.querySelectorAll(s),
    querySelector:s=>document.body.querySelector(s),
    getElementById:id=>document.body.querySelector('#'+id),
    addEventListener:(type,fn)=>listeners[type]=fn,
    dispatchEvent:event=>listeners[event.type]?.(event),
  };
  const root=new Node('div');root.className='app';document.body.append(root);
  const select=new Node('select'),calls=[];
  let handler=async()=>({sessions:[]});
  const DateShim=class extends Date{
    constructor(...args){super(...(args.length?args:[nowMs()]));}
    static now(){return nowMs();}
  };
  const context=vm.createContext({
    Date:DateShim,
    ComposerToolbar:class{
      addChoices(){return [];}requestSync(){}resizeInput(){}
      actionMode(){return this.sendState?.().running?this.controls.sendMode.value:'send';}
      constructor({input,controls,sendState}){this.input=input;this.controls=controls;this.sendState=sendState;}
      sync(){}setCollapsed(value){this.input.closest('.ds-composer-body').hidden=value;}
      anchor(id){return this.controls[id];}
    },
    document,
    window:{addEventListener(){},removeEventListener(){},dispatchEvent(){}},
    navigator:{},
    location:{pathname:'/'},
    history:{replaceState(){}},
    localStorage:{get length(){return storage.size;},key:i=>[...storage.keys()][i],getItem:k=>storage.get(k),setItem:(k,v)=>storage.set(k,v),removeItem:k=>storage.delete(k)},
    sessionStorage:{get length(){return sessionStore.size;},key:i=>[...sessionStore.keys()][i],getItem:k=>sessionStore.get(k),setItem:(k,v)=>sessionStore.set(k,v),removeItem:k=>sessionStore.delete(k)},
    crypto:{getRandomValues:array=>webcrypto.getRandomValues(array)},
    Uint8Array,TextEncoder,
    Option:class extends Node{constructor(text,value){super('option');this.textContent=text;this.value=value;this.setAttribute('value',value);}},
    ResizeObserver:class{observe(){}},MutationObserver:class{observe(){}},AbortController,URLSearchParams,
    requestAnimationFrame:fn=>fn(),cancelAnimationFrame(){},getComputedStyle:()=>({getPropertyValue:()=>8}),
    setTimeout(){return 1;},clearTimeout(){},
    renderMarkdown:(node,text)=>node.textContent=text,
    CustomEvent:class{constructor(type,options){this.type=type;Object.assign(this,options);}},
  });
  vm.runInContext(fs.readFileSync(path.join(__dirname,'../web/shell/app.js'),'utf8').match(/^function uuid\(\).*$/m)[0],context);
  for(const file of ['web/shared/interface-icons.js','web/layouts/viewport.js','web/features/chat/activity.js','web/shared/process-icons.js','web/features/chat/activity-icons.js','web/features/chat/turn-presentation.js','web/features/chat/approval-ui.js','web/features/chat/composer-drafts.js','web/features/chat/composer-quotes.js','web/features/chat/attachments.js','web/shared/i18n.js','web/features/accounts/quota-display.js','web/features/clients/client-lifecycle.js','web/features/chat/message-actions.js','web/shared/composer-icons.js','web/features/chat/permissions.js','web/features/chat/modes.js','web/shared/splitter.js','web/features/workspace/workbench.js','web/features/chat/list-sync.js','web/shared/creation-model-picker.js','web/features/clients/desktop-sessions.js']){
    vm.runInContext(fs.readFileSync(path.join(__dirname,'..',file),'utf8'),context);
  }
  require('./fixtures/codex-entry-predicates.cjs')(context);
  const View=vm.runInContext('DesktopSessionsView',context);
  const view=new View({root,select,request:(url,body,signal)=>{calls.push({url,body});return handler(url,body,signal);},notify(){},onSelect(){},csrf:()=>'csrf-test',onUnauthorized(){}});
  return {view,document,calls,setHandler:fn=>handler=fn,run:s=>vm.runInContext(s,context)};
}

function sampleCatalog(updatedAt=Math.floor(Date.now()/1000)){
  const windows=[{windowDurationMins:300,remainingPercent:65},{windowDurationMins:10080,remainingPercent:88}];
  return {
    models:[
      {id:'gemini-4-neon',name:'Gemini 4 Neon',efforts:['low','medium','high','xhigh'],defaultEffort:'medium',supportsEffort:true,quotaWindows:windows},
      {id:'gemini-4-hydrogen',name:'Gemini 4 Hydrogen',efforts:['low','high'],defaultEffort:'low',supportsEffort:true,quotaWindows:windows},
      {id:'orchestrator:gemini-4-neon',name:'Orchestrator · Gemini 4 Neon',plannerName:'Gemini 4 Neon',plannerModelId:'gemini-4-neon',orchestrator:true,efforts:['low','medium','high','xhigh'],defaultEffort:'high',supportsEffort:true,quotaWindows:windows},
      {id:'orchestrator:claude-opus-5-5',name:'Orchestrator · Claude Opus 5.5',plannerName:'Claude Opus 5.5',plannerModelId:'claude-opus-5-5',orchestrator:true,efforts:['low','medium','high'],defaultEffort:'medium',supportsEffort:true,quotaWindows:[windows[1]]},
    ],
    currentModel:'gemini-4-neon',
    currentEffort:'medium',
    capabilities:{models:true,effort:true,manualModels:true,manualEffort:false},
    cache:{identity:'agy-account-1',updatedAt},
  };
}

test('model dialog visually groups Antigravity Orchestrator models and syncs hidden optgroup without changing non-orchestrator dialogs',async()=>{
  const nowSec=1_800_000_000;
  const ui=fixture({nowMs:()=>nowSec*1000});
  const catalog=sampleCatalog(nowSec);
  ui.setHandler(async(url,body)=>{
    if(url.includes('/settings'))return {status:'accepted',model:body.model,effort:body.effort};
    if(url.includes('/catalog'))return catalog;
    if(url.includes('/detail'))return {session:{id:'s1',title:'AGY',status:'idle',model:'orchestrator:gemini-4-neon',modelDisplayName:'Orchestrator · Gemini 4 Neon',effort:'high',requests:[]},capabilities:{send:true,models:true,effort:true,manualModels:true,manualEffort:false},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'s1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');
  await ui.view.open('s1');
  await ui.view.models();

  const dialog=ui.document.querySelector('dialog.ds-model-dialog');
  const optionsRoot=dialog.querySelector('.model-options');
  assert.equal(optionsRoot.classList.contains('is-grouped'),true);

  const directRegular=optionsRoot.children.filter(n=>n.classList.contains('model-choice')&&!n.classList.contains('is-orchestrator')&&n.querySelector('input')?.value!=='__custom__');
  assert.deepEqual(directRegular.map(n=>n.querySelector('.model-choice-name').textContent),['Gemini 4 Neon','Gemini 4 Hydrogen']);

  const group=optionsRoot.querySelector('.ds-model-group');
  assert.ok(group);
  assert.equal(group.querySelector('.ds-model-group-title').textContent,'Orchestrator');
  assert.equal(group.querySelector('.ds-model-group-subtitle').textContent,'规划 + 执行');

  const orchChoices=group.querySelectorAll('.model-choice');
  assert.equal(orchChoices.length,2);
  assert.deepEqual(orchChoices.map(n=>n.querySelector('.model-choice-name').textContent),['Gemini 4 Neon','Claude Opus 5.5']);
  assert.equal(orchChoices[0].querySelector('input:checked').value,'orchestrator:gemini-4-neon');
  assert.equal(orchChoices[0].querySelector('.model-choice-check').textContent,'✓');
  assert.equal(orchChoices[0].querySelectorAll('.quota-pie-ring').length,2);
  assert.equal(orchChoices[1].querySelectorAll('.quota-chip.is-placeholder').length,1);

  const manualChoice=optionsRoot.children.at(-1);
  assert.equal(manualChoice.querySelector('input').value,'__custom__');

  const hiddenSelect=dialog.querySelector('select');
  assert.deepEqual(hiddenSelect.children.slice(0,2).map(n=>n.value),['gemini-4-neon','gemini-4-hydrogen']);
  const optgroup=hiddenSelect.querySelector('optgroup[label="Orchestrator"]');
  assert.ok(optgroup);
  assert.deepEqual(optgroup.children.map(n=>({value:n.value,text:n.textContent})),[
    {value:'orchestrator:gemini-4-neon',text:'Gemini 4 Neon'},
    {value:'orchestrator:claude-opus-5-5',text:'Claude Opus 5.5'},
  ]);

  const xhigh=dialog.querySelector('.effort-options').querySelectorAll('input').find(i=>i.value==='xhigh');
  assert.ok(xhigh);
  xhigh.checked=true;xhigh.onchange();
  await dialog.querySelector('form').onsubmit({preventDefault(){}});
  const write=ui.calls.filter(c=>c.body&&c.url.includes('/settings')).at(-1);
  assert.equal(write.body.model,'orchestrator:gemini-4-neon');
  assert.equal(write.body.effort,'xhigh');

  ui.run("BridgeI18n.setLanguage('en')");
  await ui.view.open('s1');
  await ui.view.models();
  const enDialog=ui.document.querySelector('dialog.ds-model-dialog');
  assert.equal(enDialog.querySelector('.ds-model-group-subtitle').textContent,'Plan + Execute');
  enDialog.close();
  ui.run("BridgeI18n.setLanguage('zh')");

  // Non-orchestrator providers keep exact flat DOM without .is-grouped, .ds-model-group, or <optgroup>.
  await ui.view.choose('claude');
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return {models:[{id:'claude-sonnet',name:'Claude Sonnet',efforts:['low','high']}],currentModel:'claude-sonnet',currentEffort:'low',capabilities:{models:true,effort:true}};
    if(url.includes('/detail'))return {session:{id:'c1',title:'Claude',status:'idle',model:'claude-sonnet',effort:'low'},capabilities:{send:true,models:true,effort:true},messages:[]};
    return {sessions:[{id:'c1',title:'Claude'}]};
  });
  await ui.view.open('c1');
  await ui.view.models();
  const claudeDialog=ui.document.querySelector('dialog.ds-model-dialog');
  assert.equal(claudeDialog.querySelector('.model-options').classList.contains('is-grouped'),false);
  assert.equal(claudeDialog.querySelector('.ds-model-group'),null);
  assert.equal(claudeDialog.querySelector('optgroup'),null);
  assert.equal(claudeDialog.querySelector('.is-orchestrator'),null);
  claudeDialog.close();
});

test('opening Antigravity model dialog refreshes stale or missing cache immediately while keeping cached UI and manual edits',async()=>{
  let nowSec=1_800_000_000;
  const ui=fixture({nowMs:()=>nowSec*1000});
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const freshCatalog=sampleCatalog(nowSec);
  let resolveCatalog;
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return new Promise(resolve=>resolveCatalog=resolve);
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');
  await ui.view.open('a1');

  // 1. Missing cache: triggers refresh=true immediately.
  const firstOpen=ui.view.models();
  assert.match(ui.calls.at(-1).url,/section=models&refresh=true/);
  resolveCatalog(freshCatalog);
  await firstOpen;
  ui.view.modelDialog.close();

  // 2. Fresh cache (<60s old): paints cached models and reads without refresh=true.
  nowSec+=30;
  const freshOpen=ui.view.models();
  assert.match(ui.calls.at(-1).url,/section=models$/);
  assert.doesNotMatch(ui.calls.at(-1).url,/refresh=true/);
  assert.equal(ui.view.modelDialog.querySelectorAll('.model-choice').length,5);
  resolveCatalog(sampleCatalog(nowSec));
  await freshOpen;
  ui.view.modelDialog.close();

  // 3. Stale cache (>=60s old): paints cached choices immediately AND requests refresh=true.
  // Also verifies preserve=false adopts newly added models when unedited, and edited=true is preserved.
  const olderCatalog=sampleCatalog(nowSec-60);
  olderCatalog.models=olderCatalog.models.filter(m=>m.id!=='orchestrator:claude-opus-5-5');
  ui.view.modelCatalogs.clear();
  // Seed cache directly with timestamp 65s in the past relative to current nowSec.
  nowSec+=65;
  ui.view.modelCatalogs.set(
    ui.run(`window.BridgeModelCatalogCache.key(['gw','local','antigravity'],'agy-account-1')`),
    {...sampleCatalog(nowSec-65),models:olderCatalog.models}
  );
  ui.view.state.model='orchestrator:claude-opus-5-5';
  const staleOpen=ui.view.models();
  const dialog=ui.view.modelDialog;
  // Cached UI opens immediately even before upstream finishes, and triggers refresh=true.
  assert.equal(dialog.open,true);
  assert.equal(dialog.querySelector('.model-options').querySelectorAll('.model-choice').length,4);
  assert.match(ui.calls.at(-1).url,/section=models&refresh=true/);
  resolveCatalog(sampleCatalog(nowSec));
  await staleOpen;
  // Because edited===false and preserve===false, fresh upstream model 'orchestrator:claude-opus-5-5' is now selected instead of staying on '__custom__'.
  assert.equal(dialog.querySelector('.model-options').querySelector('input:checked').value,'orchestrator:claude-opus-5-5');
  dialog.close();

  // 4. Stale cache + user edits selection while refresh=true is in flight -> preserves user choice!
  nowSec+=70;
  const editedOpen=ui.view.models();
  const editedDialog=ui.view.modelDialog;
  assert.match(ui.calls.at(-1).url,/section=models&refresh=true/);
  const picked=editedDialog.querySelector('.model-options').querySelector('input[value="gemini-4-hydrogen"]');
  picked.checked=true;picked.onchange();
  resolveCatalog(sampleCatalog(nowSec));
  await editedOpen;
  assert.equal(editedDialog.querySelector('.model-options').querySelector('input:checked').value,'gemini-4-hydrogen');
  editedDialog.close();

  // 5. Non-Antigravity provider with stale cache still calls refresh=false on open.
  await ui.view.choose('claude');
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return {models:[{id:'claude-sonnet',efforts:['low']}],cache:{identity:'claude-id',updatedAt:nowSec-600},currentModel:'claude-sonnet',capabilities:{models:true,effort:true}};
    if(url.includes('/detail'))return {session:{id:'c2',title:'Claude',status:'idle',model:'claude-sonnet',effort:'low'},capabilities:{send:true,models:true,effort:true},modelCatalogIdentity:'claude-id',messages:[]};
    return {sessions:[{id:'c2',title:'Claude'}]};
  });
  await ui.view.open('c2');
  await ui.view.models();
  assert.doesNotMatch(ui.calls.at(-1).url,/refresh=true/);
  ui.view.modelDialog.close();
});

test('CreationModelPicker groups Orchestrator entries in <optgroup label="Orchestrator"> without altering selection or efforts contract',async()=>{
  const ui=fixture(),Picker=ui.run('window.BridgeCreationModelPicker'),root=ui.document.createElement('section');
  const picker=new Picker({root,cache:new Map()});
  const catalog=sampleCatalog(1_800_000_000);
  await picker.load('agy:app',async()=>catalog);

  assert.equal(picker.model.children[0].value,'');
  assert.deepEqual(picker.model.children.slice(1,3).map(n=>({value:n.value,text:n.textContent})),[
    {value:'gemini-4-neon',text:'Gemini 4 Neon'},
    {value:'gemini-4-hydrogen',text:'Gemini 4 Hydrogen'},
  ]);
  const group=picker.model.querySelector('optgroup[label="Orchestrator"]');
  assert.ok(group);
  assert.deepEqual(group.children.map(n=>({value:n.value,text:n.textContent})),[
    {value:'orchestrator:gemini-4-neon',text:'Gemini 4 Neon'},
    {value:'orchestrator:claude-opus-5-5',text:'Claude Opus 5.5'},
  ]);
  assert.equal(picker.model.children.at(-1).value,'__manual__');

  picker.model.value='orchestrator:gemini-4-neon';
  picker.model.onchange();
  assert.deepEqual(picker.effort.children.slice(1,5).map(n=>n.value),['low','medium','high','xhigh']);
  assert.equal(picker.effort.value,'high');
  assert.equal(picker.valid(),true);
  assert.deepEqual(JSON.parse(JSON.stringify(picker.selection())),{
    model:'orchestrator:gemini-4-neon',
    modelCatalogIdentity:'agy-account-1',
    effort:'high',
  });

  // Non-orchestrator catalog keeps flat <option> structure without <optgroup>.
  await picker.load('claude:code',async()=>({
    models:[{id:'claude-sonnet',name:'Claude Sonnet',efforts:['low','high'],defaultEffort:'low'}],
    currentModel:'claude-sonnet',
    cache:{identity:'claude-id'},
    capabilities:{models:true,effort:true},
  }));
  assert.equal(picker.model.querySelector('optgroup'),null);
  assert.deepEqual(picker.model.children.map(n=>n.value),['','claude-sonnet']);

  // Orchestrator-only catalog without plannerName falls back to row.name.
  await picker.load('agy:only-orch',async()=>({
    models:[{id:'orchestrator:fallback',name:'Orchestrator · Fallback',orchestrator:true,efforts:['low'],defaultEffort:'low'}],
    currentModel:'orchestrator:fallback',
    cache:{identity:'agy-id-2'},
    capabilities:{models:true,effort:true,manualModels:false},
  }));
  const onlyGroup=picker.model.querySelector('optgroup[label="Orchestrator"]');
  assert.ok(onlyGroup);
  assert.deepEqual(onlyGroup.children.map(n=>({value:n.value,text:n.textContent})),[{value:'orchestrator:fallback',text:'Orchestrator · Fallback'}]);
  assert.equal(picker.model.children.length,2);
  picker.dispose();
});

test('Antigravity create dialog passes Orchestrator model and effort through CreationModelPicker',async()=>{
  const ui=fixture(),catalog=sampleCatalog(1_800_000_000);
  ui.setHandler(async(url,body)=>{
    if(url.endsWith('/projects'))return {createModels:true,environments:[{key:'app',surface:'app',host:'local',name:'APP',createRequiresMessage:true,createTitle:false}],projects:[{key:'app:/repo',name:'Repo',cwd:'/repo',environment:'app',surface:'app',host:'local'}],browseDirectories:false};
    if(url.includes('/create-models?'))return catalog;
    if(url.endsWith('/create'))return {status:'accepted',result:{id:'created-orch'}};
    if(url.includes('/detail'))return {session:{id:'created-orch',title:'New',status:'idle',model:'orchestrator:gemini-4-neon',effort:'high'},capabilities:{send:true},messages:[]};
    return {sessions:[]};
  });
  await ui.view.choose('antigravity');
  await ui.view.create();
  await new Promise(setImmediate);
  const dialog=ui.document.querySelector('dialog.project-picker');
  const group=dialog.querySelector('optgroup[label="Orchestrator"]');
  assert.ok(group);
  const modelSelect=group.parentElement;
  modelSelect.value='orchestrator:gemini-4-neon';
  modelSelect.onchange();
  dialog.querySelector('textarea').value='Build orchestrator plan';
  await dialog.querySelector('form').onsubmit({preventDefault(){}});
  const createWrite=ui.calls.find(c=>c.url.endsWith('/create'));
  assert.equal(createWrite.body.model,'orchestrator:gemini-4-neon');
  assert.equal(createWrite.body.effort,'high');
  assert.equal(createWrite.body.modelCatalogIdentity,'agy-account-1');
});

test('grouped model-options CSS matches presentation-controls.css specificity so group blocks do not collapse into 42px grid rows',()=>{
  const dsCss=fs.readFileSync(path.join(__dirname,'../web/features/clients/desktop-sessions.css'),'utf8');
  const sharedCss=fs.readFileSync(path.join(__dirname,'../web/shared/presentation-controls.css'),'utf8');
  assert.match(sharedCss,/:is\(#model-dialog,\.ds-model-dialog\)\s+\.model-options\{[^}]*grid-auto-rows:42px/);
  assert.match(dsCss,/:is\(#model-dialog,\.ds-model-dialog\)\s+\.model-options\.is-grouped\{[^}]*display:flex;[^}]*flex-direction:column;[^}]*grid-auto-rows:auto/);
  assert.match(dsCss,/:is\(#model-dialog,\.ds-model-dialog\)\s+\.model-options\.is-grouped>\*\{flex:none\}/);
  assert.match(dsCss,/@media\(max-height:700px\)\{:is\(#model-dialog,\.ds-model-dialog\)\s+\.model-options\.is-grouped\{max-height:/);
});


test('unknown orchestrator markers keep every model selectable in both pickers',async()=>{
  const ui=fixture(),catalog=sampleCatalog();
  catalog.models.push({id:'legacy-orch',name:'Legacy Orchestrator',orchestrator:'true'},
    {id:'future-marker',name:'Unknown marker',orchestrator:{planner:'opaque'}});
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return catalog;
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');await ui.view.models();
  const dialog=ui.view.modelDialog,expected=catalog.models.map(row=>row.id).sort();
  assert.deepEqual(dialog.querySelector('.model-options').querySelectorAll('input').map(n=>n.value).filter(id=>id!=='__custom__').sort(),expected);
  assert.deepEqual(dialog.querySelector('select').querySelectorAll('option').map(n=>n.value).sort(),expected);
  const Picker=ui.run('window.BridgeCreationModelPicker'),picker=new Picker({root:ui.document.createElement('section')});
  await picker.load('legacy-app',async()=>catalog);
  assert.deepEqual(picker.model.querySelectorAll('option').map(n=>n.value).filter(id=>id&&id!=='__manual__').sort(),expected);
});

test('background refresh never substitutes a model removed after the user selected it',async()=>{
  const ui=fixture();let resolveCatalog;
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return new Promise(resolve=>resolveCatalog=resolve);
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  ui.view.modelCatalogs.set(ui.run("window.BridgeModelCatalogCache.key(['gw','local','antigravity'],'agy-account-1')"),sampleCatalog(1));
  const pending=ui.view.models(),dialog=ui.view.modelDialog;
  const chosen=dialog.querySelector('input[value="gemini-4-hydrogen"]');chosen.checked=true;chosen.onchange();
  const newer=sampleCatalog();newer.models=newer.models.filter(row=>row.id!=='gemini-4-hydrogen');
  resolveCatalog(newer);await pending;
  assert.equal(!!dialog.querySelector('.model-options').querySelector('input:checked'),false);
  assert.equal(dialog.querySelector('button.primary').disabled,true);
  await dialog.querySelector('form').onsubmit({preventDefault(){}});
  assert.equal(ui.calls.some(call=>call.url.endsWith('/settings')),false);
  const select=dialog.querySelector('input[value="gemini-4-neon"]');select.checked=true;select.onchange();
  assert.equal(dialog.querySelector('button.primary').disabled,false);
});


test('background refresh does not replace an edited effort removed from the catalog',async()=>{
  const ui=fixture();let resolveCatalog;
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return new Promise(resolve=>resolveCatalog=resolve);
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  ui.view.modelCatalogs.set(ui.run("window.BridgeModelCatalogCache.key(['gw','local','antigravity'],'agy-account-1')"),sampleCatalog(1));
  const pending=ui.view.models(),dialog=ui.view.modelDialog;
  const high=dialog.querySelector('.effort-options').querySelector('input[value="high"]');high.checked=true;high.onchange();
  const newer=sampleCatalog();newer.models[0].efforts=['low','medium'];
  resolveCatalog(newer);await pending;
  assert.equal(!!dialog.querySelector('.effort-options').querySelector('input:checked'),false);
  assert.equal(dialog.querySelector('button.primary').disabled,true);
  const low=dialog.querySelector('.effort-options').querySelector('input[value="low"]');low.checked=true;low.onchange();
  assert.equal(dialog.querySelector('button.primary').disabled,false);
});

test('refresh removing every effort explains the disabled choice and lets users recover',async()=>{
  const ui=fixture();let resolveCatalog;
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return new Promise(resolve=>resolveCatalog=resolve);
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  ui.view.modelCatalogs.set(ui.run("window.BridgeModelCatalogCache.key(['gw','local','antigravity'],'agy-account-1')"),sampleCatalog(1));
  const pending=ui.view.models(),dialog=ui.view.modelDialog;
  const high=dialog.querySelector('.effort-options').querySelector('input[value="high"]');high.checked=true;high.onchange();
  const newer=sampleCatalog();newer.models[0].efforts=[];
  resolveCatalog(newer);await pending;
  assert.equal(!!dialog.querySelector('.effort-options').querySelector('input:checked'),false);
  assert.equal(dialog.querySelector('button.primary').disabled,true);
  assert.equal(dialog.querySelector('.effort-options').parentElement.hidden,false);
  assert.match(dialog.querySelector('.ds-effort-error').textContent,/所选思考强度已不可用/);
  const model=dialog.querySelector('input[value="gemini-4-hydrogen"]');model.checked=true;model.onchange();
  assert.equal(dialog.querySelector('.ds-effort-error').hidden,true);
  assert.equal(dialog.querySelector('button.primary').disabled,false);
});

test('cached model picker falls back to catalog.currentModel when state.model is empty and activeTaskCount pill opens agents',async()=>{
  let nowSec=1_800_000_000;
  const ui=fixture({nowMs:()=>nowSec*1000});
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const catalog=sampleCatalog(nowSec);
  catalog.currentModel='orchestrator:gemini-4-neon';
  let agentsOpened=0;
  ui.view.workbench.agents=()=>{agentsOpened++;};
  let resolveCatalog;
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return new Promise(resolve=>resolveCatalog=resolve);
    if(url.includes('/detail'))return {session:{id:'s1',title:'AGY',status:'active',activeTaskCount:2,model:'',effort:'',requests:[]},capabilities:{send:true,models:true,effort:true,manualModels:true,tasks:true},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'s1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');
  await ui.view.open('s1');
  const pill=ui.view.activeTasksButton;
  assert.equal(pill.hidden,false);
  assert.equal(pill.textContent,'子任务 (2)');
  pill.onclick();
  assert.equal(agentsOpened,1);

  ui.view.modelCatalogs.set(
    ui.run(`window.BridgeModelCatalogCache.key(['gw','local','antigravity'],'agy-account-1')`),
    catalog
  );
  const opening=ui.view.models();
  const dialog=ui.view.modelDialog;
  assert.equal(dialog.querySelector('.model-options').querySelector('input:checked').value,'orchestrator:gemini-4-neon');
  resolveCatalog(catalog);
  await opening;
  dialog.close();
});

test('recently failed model is marked and disabled in the creation picker and reply model dialog',async()=>{
  const ui=fixture();
  const pickerScope=JSON.stringify(['','local','','agy-account-1']);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon[1m]',{scope:${JSON.stringify(pickerScope)}})`);
  assert.equal(ui.run(`window.BridgeModelAvailability.is('gemini-4-neon',{scope:${JSON.stringify(pickerScope)}})`),true);
  const Picker=ui.run('window.BridgeCreationModelPicker'),picker=new Picker({root:ui.document.createElement('section')});
  await picker.load('agy:app',async()=>sampleCatalog());
  const option=picker.model.querySelector('option[value="gemini-4-neon"]');
  assert.equal(option.disabled,true);
  assert.match(option.textContent,/不可用/);

  ui.run('window.BridgeModelAvailability.clearAll()');
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return sampleCatalog();
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[{id:'err',role:'error',timestamp:Date.now()-60000,text:"There's an issue with the selected model (gemini-4-neon)."}]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  const viewScope=JSON.stringify(['gw','local','antigravity','agy-account-1']);
  assert.equal(ui.run(`window.BridgeModelAvailability.is('gemini-4-neon',{scope:${JSON.stringify(viewScope)}})`),true);
  await ui.view.models();
  const dialog=ui.view.modelDialog,choice=dialog.querySelector('input[value="gemini-4-neon"]');
  assert.equal(choice.disabled,true);
  assert.match(choice.parentElement.querySelector('.model-choice-name').textContent,/不可用/);
  assert.equal(dialog.querySelector('button.primary').disabled,true);
  assert.match(dialog.textContent,/当前模型可能不可用/);
});

test('model failure marks stay scoped to the account and are dropped when the account changes',async()=>{
  const ui=fixture();
  const scopeA=JSON.stringify(['gw','local','antigravity','account-a']);
  const scopeB=JSON.stringify(['gw','local','antigravity','account-b']);
  const scopeClaude=JSON.stringify(['gw','local','claude','account-a']);
  const q=value=>JSON.stringify(value);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon',{scope:${q(scopeA)}})`);
  assert.equal(ui.run(`window.BridgeModelAvailability.is('gemini-4-neon',{scope:${q(scopeA)}})`),true);
  assert.equal(ui.run(`window.BridgeModelAvailability.is('gemini-4-neon',{scope:${q(scopeB)}})`),false);
  ui.run(`window.BridgeModelAvailability.mark('claude-sonnet',{scope:${q(scopeClaude)}})`);
  const Picker=ui.run('window.BridgeCreationModelPicker'),picker=new Picker({root:ui.document.createElement('section'),namespace:()=>['gw','local','antigravity']});
  const catalog=sampleCatalog();catalog.cache.identity='account-b';
  await picker.load('b',async()=>catalog);
  assert.equal(picker.model.querySelector('option[value="gemini-4-neon"]').disabled,false);
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  ui.setHandler(async()=>({sessions:[]}));
  await ui.view.accountChanged('antigravity',{activeId:'a'},{activeId:'b'});
  assert.equal(ui.run(`window.BridgeModelAvailability.is('gemini-4-neon',{scope:${q(scopeA)}})`),false);
  assert.equal(ui.run(`window.BridgeModelAvailability.is('claude-sonnet',{scope:${q(scopeClaude)}})`),true);
});

test('blocked default model is not preselected and cannot be submitted from the creation picker',async()=>{
  const ui=fixture();
  const scope=JSON.stringify(['','local','','agy-account-1']);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon',{scope:${JSON.stringify(scope)}})`);
  const Picker=ui.run('window.BridgeCreationModelPicker'),picker=new Picker({root:ui.document.createElement('section')});
  await picker.load('agy:app',async()=>sampleCatalog());
  assert.equal(picker.model.value,'');
  assert.equal(picker.valid(),false);
  assert.throws(()=>picker.selection(),/请先选择新会话的模型与思考强度/);
  picker.model.value='__manual__';picker.model.onchange();picker.manualModel.value='gemini-4-neon';picker.manualModel.oninput();
  assert.equal(picker.valid(),false);
  assert.throws(()=>picker.selection(),/请先选择新会话的模型与思考强度/);
  picker.model.value='gemini-4-hydrogen';picker.model.onchange();
  assert.equal(picker.valid(),true);
  assert.equal(picker.selection().model,'gemini-4-hydrogen');
});

test('history replay does not extend a model failure mark and a later successful reply clears it',async()=>{
  let now=1_800_000_000_000;
  const ui=fixture({nowMs:()=>now});
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const error={id:'step-2-error',role:'error',timestamp:now-60*60*1000,text:"There's an issue with the selected model (gemini-4-neon)."};
  let detail={session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[error]};
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return sampleCatalog(Math.floor(now/1000));
    if(url.includes('/detail'))return detail;
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  const scope=JSON.stringify(['gw','local','antigravity','agy-account-1']);
  const at=()=>ui.run(`window.BridgeModelAvailability.at('gemini-4-neon',{scope:${JSON.stringify(scope)}})`);
  const isMarked=()=>ui.run(`window.BridgeModelAvailability.is('gemini-4-neon',{scope:${JSON.stringify(scope)}})`);
  const first=at();assert.equal(first,error.timestamp);
  now+=12*60*60*1000;
  await ui.view.open('a1');
  assert.equal(at(),first);
  assert.equal(isMarked(),true);
  now+=13*60*60*1000;
  await ui.view.open('a1');
  assert.equal(isMarked(),false);
  const fresh={...error,id:'step-3-error',timestamp:now};
  detail={...detail,messages:[fresh]};
  await ui.view.open('a1');
  assert.equal(at(),now);
  assert.equal(isMarked(),true);
  now+=2000;
  detail={...detail,messages:[fresh,{id:'step-3-assistant',role:'assistant',timestamp:now-1500,text:'All good'}]};
  await ui.view.open('a1');
  assert.equal(isMarked(),false);
});

test('ordinary chat text mentioning a model error does not mark the model unavailable',async()=>{
  const ui=fixture();
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return sampleCatalog();
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[
      {id:'u1',role:'user',text:"There's an issue with the selected model (gemini-4-neon)."},
      {id:'a1',role:'assistant',text:"There's an issue with the selected model (gemini-4-neon)."},
      {id:'t1',role:'activity',text:'model gemini-4-neon not found'},
    ]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  assert.equal(ui.run("window.BridgeModelAvailability.is('gemini-4-neon',{scope:JSON.stringify(['gw','local','antigravity','agy-account-1'])})"),false);
});

test('reply model dialog rejects a marked manual model id',async()=>{
  const ui=fixture();ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const scope=JSON.stringify(['gw','local','antigravity','agy-account-1']);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon',{scope:${JSON.stringify(scope)}})`);
  ui.setHandler(async(url,body)=>{
    if(url.includes('/settings'))return {status:'accepted',model:body.model};
    if(url.includes('/catalog'))return sampleCatalog();
    if(url.includes('/detail'))return {session:{id:'s1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true,manualEffort:false},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'s1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('s1');await ui.view.models();
  const dialog=ui.view.modelDialog,custom=dialog.querySelector('input[value="__custom__"]');
  assert.equal(custom.disabled,false);custom.checked=true;custom.onchange();
  const manual=dialog.querySelector('.ds-manual-model');
  manual.value='gemini-4-neon';manual.oninput();
  assert.equal(dialog.querySelector('button.primary').disabled,true);
  await dialog.querySelector('form').onsubmit({preventDefault(){}});
  assert.equal(ui.calls.filter(call=>call.body&&call.url.includes('/settings')).length,0);
  manual.value='gemini-4-hydrogen';manual.oninput();
  assert.equal(dialog.querySelector('button.primary').disabled,false);
});

test('settings receipt does not clear the model mark of another account scope',async()=>{
  const ui=fixture();ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const scopeB=JSON.stringify(['gw','local','antigravity','account-b']);
  let resolve;
  ui.setHandler(async(url,body)=>{
    if(url.includes('/settings'))return new Promise(done=>resolve=done);
    if(url.includes('/catalog'))return sampleCatalog();
    if(url.includes('/detail'))return {session:{id:'s1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true,manualEffort:false},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'s1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('s1');await ui.view.models();
  const dialog=ui.view.modelDialog;
  const submitting=dialog.querySelector('form').onsubmit({preventDefault(){}});
  assert.ok(resolve);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon',{scope:${JSON.stringify(scopeB)}})`);
  ui.view.state.modelCatalogIdentity='account-b';
  resolve({status:'accepted'});
  await submitting;
  assert.equal(ui.run(`window.BridgeModelAvailability.is('gemini-4-neon',{scope:${JSON.stringify(scopeB)}})`),true);
});

function variantCatalog(updatedAt=Math.floor(Date.now()/1000)){
  const catalog=sampleCatalog(updatedAt);
  catalog.models[0].variants={
    low:{id:'gemini-4-neon-low',nativeModel:'gemini-4-neon-low',label:'Low'},
    medium:{id:'gemini-4-neon-medium',nativeModel:'gemini-4-neon-medium',label:'Medium'},
    high:{id:'gemini-4-neon-high',nativeModel:'gemini-4-neon-high',label:'High'},
    xhigh:{id:'gemini-4-neon-xhigh',nativeModel:'gemini-4-neon-xhigh',label:'XHigh'},
  };
  return catalog;
}

test('native effort variants are checked against availability marks in both pickers',async()=>{
  const ui=fixture();
  const pickerScope=JSON.stringify(['','local','','agy-account-1']);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon-high',{scope:${JSON.stringify(pickerScope)}})`);
  const Picker=ui.run('window.BridgeCreationModelPicker'),picker=new Picker({root:ui.document.createElement('section')});
  await picker.load('agy:app',async()=>variantCatalog());
  assert.equal(picker.model.querySelector('option[value="gemini-4-neon"]').disabled,false);
  const highOption=picker.effort.querySelector('option[value="high"]');
  assert.equal(highOption.disabled,true);
  assert.match(highOption.textContent,/不可用/);
  assert.equal(picker.effort.value,'medium');
  assert.equal(picker.valid(),true);
  picker.effort.value='high';picker.effort.onchange();
  assert.equal(picker.valid(),false);
  assert.throws(()=>picker.selection(),/请先选择新会话的模型与思考强度/);
  picker.effort.value='low';picker.effort.onchange();
  assert.equal(picker.valid(),true);
  assert.equal(picker.selection().effort,'low');

  ui.run('window.BridgeModelAvailability.clearAll()');
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const viewScope=JSON.stringify(['gw','local','antigravity','agy-account-1']);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon-high',{scope:${JSON.stringify(viewScope)}})`);
  ui.setHandler(async(url,body)=>{
    if(url.includes('/settings'))return {status:'accepted',model:body.model,effort:body.effort};
    if(url.includes('/catalog'))return variantCatalog();
    if(url.includes('/detail'))return {session:{id:'s1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'high'},capabilities:{send:true,models:true,effort:true,manualModels:true,manualEffort:false},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'s1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('s1');await ui.view.models();
  const dialog=ui.view.modelDialog;
  assert.equal(dialog.querySelector('input[value="gemini-4-neon"]').disabled,false);
  const highChoice=dialog.querySelector('input[value="high"]');
  assert.equal(highChoice.disabled,true);
  assert.match(highChoice.parentElement.textContent,/不可用/);
  assert.equal(dialog.querySelector('button.primary').disabled,true);
  assert.match(dialog.textContent,/当前模型可能不可用/);
  const mediumChoice=dialog.querySelector('input[value="medium"]');
  assert.equal(mediumChoice.disabled,false);
  mediumChoice.checked=true;mediumChoice.onchange();
  assert.equal(dialog.querySelector('button.primary').disabled,false);
  await dialog.querySelector('form').onsubmit({preventDefault(){}});
  const settings=ui.calls.filter(call=>call.body&&call.url.includes('/settings'));
  assert.equal(settings.length,1);
  assert.equal(settings[0].body.model,'gemini-4-neon');
  assert.equal(settings[0].body.effort,'medium');
});

test('sync rows reconcile availability and legacy history rendering does not restore cleared marks',async()=>{
  let now=1_800_000_000_000;
  const ui=fixture({nowMs:()=>now});
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const scope=JSON.stringify(['gw','local','antigravity','agy-account-1']);
  const isMarked=()=>ui.run(`window.BridgeModelAvailability.is('gemini-4-neon',{scope:${JSON.stringify(scope)}})`);
  const error={id:'err',role:'error',timestamp:now-60000,text:"There's an issue with the selected model (gemini-4-neon)."};
  const reply={id:'reply',role:'assistant',timestamp:now-30000,text:'Recovered'};
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return sampleCatalog(Math.floor(now/1000));
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[error]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  assert.equal(isMarked(),true);
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return sampleCatalog(Math.floor(now/1000));
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[error,reply]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.open('a1');
  assert.equal(isMarked(),false);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon',{scope:${JSON.stringify(scope)},at:${error.timestamp}})`);
  assert.equal(isMarked(),true);
  ui.view.stopSync();
  ui.run(`window.syncHosts=[];globalThis.ChatTimelineSync=class{constructor({host}){this.host=host;window.syncHosts.push(host);}updates(){}async start(){}};`);
  await ui.view.startHistorySync({},null,()=>true,ui.view.generation,ui.view.detailRevision);
  const host=ui.run('window.syncHosts.at(-1)');
  host.renderSync({rows:[error,reply],files:[],before:null,hasMore:false,value:{session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true},modelCatalogIdentity:'agy-account-1',connected:true},cached:false,history:false,process:false});
  assert.equal(isMarked(),false);
});

test('missing-model error parser accepts quoted model ids',async()=>{
  const ui=fixture();
  for(const text of [
    "The model 'gemini-4-neon' does not exist",
    'The model "gemini-4-neon" does not exist',
    'The model `gemini-4-neon` does not exist',
    'model: gemini-4-neon not found',
  ])assert.equal(ui.run(`modelUnavailableId(${JSON.stringify(text)})`),'gemini-4-neon');
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return sampleCatalog();
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages:[{id:'err',role:'error',timestamp:Date.now()-60000,text:"The model 'gemini-4-neon' does not exist"}]};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  assert.equal(ui.run("window.BridgeModelAvailability.is('gemini-4-neon',{scope:JSON.stringify(['gw','local','antigravity','agy-account-1'])})"),true);
});

test('only a successful reply from the failed model clears its mark',async()=>{
  let now=1_800_000_000_000;
  const ui=fixture({nowMs:()=>now});
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const scope=JSON.stringify(['gw','local','antigravity','agy-account-1']);
  const isMarked=id=>ui.run(`window.BridgeModelAvailability.is(${JSON.stringify(id)},{scope:${JSON.stringify(scope)}})`);
  const error={id:'err',role:'error',timestamp:now-60000,text:"There's an issue with the selected model (gemini-4-neon)."};
  let messages=[error];
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return sampleCatalog(Math.floor(now/1000));
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  assert.equal(isMarked('gemini-4-neon'),true);
  messages=[error,{id:'reply-b',role:'assistant',timestamp:now-30000,text:'B reply',model:'gemini-4-hydrogen'}];
  await ui.view.open('a1');
  assert.equal(isMarked('gemini-4-neon'),true);
  messages=[error,{id:'reply-b2',role:'assistant',timestamp:now-25000,text:'B reply',model:'Gemini 4 Hydrogen'}];
  await ui.view.open('a1');
  assert.equal(isMarked('gemini-4-neon'),true);
  messages=[error,{id:'reply-a',role:'assistant',timestamp:now-20000,text:'A reply',model:'Gemini 4 Neon'}];
  ui.view.modelCatalogs.set(ui.run("window.BridgeModelCatalogCache.key(['gw','local','antigravity'],'agy-account-1')"),sampleCatalog(Math.floor(now/1000)));
  await ui.view.open('a1');
  assert.equal(isMarked('gemini-4-neon'),false);
});

test('variant-level marks clear only for a reply with the same effort variant',async()=>{
  let now=1_800_000_000_000;
  const ui=fixture({nowMs:()=>now});
  ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const scope=JSON.stringify(['gw','local','antigravity','agy-account-1']);
  const isMarked=id=>ui.run(`window.BridgeModelAvailability.is(${JSON.stringify(id)},{scope:${JSON.stringify(scope)}})`);
  ui.view.modelCatalogs.set(ui.run("window.BridgeModelCatalogCache.key(['gw','local','antigravity'],'agy-account-1')"),variantCatalog(Math.floor(now/1000)));
  const error={id:'err',role:'error',timestamp:now-60000,text:"There's an issue with the selected model (gemini-4-neon-high)."};
  let messages=[error];
  ui.setHandler(async url=>{
    if(url.includes('/catalog'))return variantCatalog(Math.floor(now/1000));
    if(url.includes('/detail'))return {session:{id:'a1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'high'},capabilities:{send:true,models:true,effort:true,manualModels:true},modelCatalogIdentity:'agy-account-1',messages};
    return {sessions:[{id:'a1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('a1');
  assert.equal(isMarked('gemini-4-neon-high'),true);
  messages=[error,{id:'reply-low',role:'assistant',timestamp:now-30000,text:'Low reply',model:'Gemini 4 Neon',effort:'low'}];
  await ui.view.open('a1');
  assert.equal(isMarked('gemini-4-neon-high'),true);
  messages=[error,{id:'reply-high',role:'assistant',timestamp:now-20000,text:'High reply',model:'Gemini 4 Neon',effort:'high'}];
  await ui.view.open('a1');
  assert.equal(isMarked('gemini-4-neon-high'),false);
});

test('model dialog submission rechecks availability recorded after it opened',async()=>{
  const ui=fixture();ui.view.listCacheIdentity='gw';ui.view.listCacheHost='local';
  const scope=JSON.stringify(['gw','local','antigravity','agy-account-1']);
  ui.setHandler(async(url,body)=>{
    if(url.includes('/settings'))return {status:'accepted',model:body.model,effort:body.effort};
    if(url.includes('/catalog'))return sampleCatalog();
    if(url.includes('/detail'))return {session:{id:'s1',title:'AGY',status:'idle',model:'gemini-4-neon',effort:'medium'},capabilities:{send:true,models:true,effort:true,manualModels:true,manualEffort:false},modelCatalogIdentity:'agy-account-1',messages:[]};
    return {sessions:[{id:'s1',title:'AGY'}]};
  });
  await ui.view.choose('antigravity');await ui.view.open('s1');await ui.view.models();
  const dialog=ui.view.modelDialog;
  assert.equal(dialog.querySelector('button.primary').disabled,false);
  ui.run(`window.BridgeModelAvailability.mark('gemini-4-neon',{scope:${JSON.stringify(scope)}})`);
  await dialog.querySelector('form').onsubmit({preventDefault(){}});
  assert.equal(ui.calls.filter(call=>call.body&&call.url.includes('/settings')).length,0);
  assert.equal(dialog.querySelector('button.primary').disabled,true);
  assert.equal(dialog.open,true);
});
