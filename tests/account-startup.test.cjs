'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const official={visible:true,loginType:'chatgpt',accountKey:'a'.repeat(64),limits:[],resetCredits:null,canReset:false,updatedAt:1900000000};

async function fixture(read,kind='chatgpt',catalog=null,gatewayLanguage,accountSnapshot=null){
  const nodes=new Map(),timers=new Map(),requests=[],intervals=[],events={},responses=[];let timerId=0,delayNextSkill=null,failNextSkill=false;
  const node=(tag='div')=>({tagName:tag.toUpperCase(),getBoundingClientRect(){return {width:0};},value:'',checked:false,disabled:false,hidden:false,open:false,textContent:'',dataset:{},options:[],children:[],style:{setProperty(k,v){this[k]=v;}},scrollTop:0,parentElement:{},
    classList:{add(){},remove(){},toggle(){},contains(){return false;}},addEventListener(){},setAttribute(k,v){this[k]=v;},removeAttribute(k){delete this[k];},before(child){this.previousSibling=child;},closest(selector){return selector==='dialog'?nodes.get('accounts-dialog'):selector==='.picker-head'?this:null;},
    replaceChildren(...children){for(const child of this.children)child.parentElement=null;this.children=[];this.append(...children);},append(...children){for(const child of children){child.remove?.();child.parentElement=this;this.children.push(child);}},insertBefore(child,before){if(child===before)return child;child.remove?.();const index=before?this.children.indexOf(before):-1;this.children.splice(index<0?this.children.length:index,0,child);child.parentElement=this;return child;},remove(){const parent=this.parentElement;if(parent?.children)parent.children=parent.children.filter(child=>child!==this);this.parentElement=null;},after(child){const parent=this.parentElement;if(parent?.children){parent.children.splice(parent.children.indexOf(this)+1,0,child);child.parentElement=parent;}},querySelectorAll(){return [];},querySelector(){return null;},
    showModal(){this.open=true;},close(){this.open=false;}});
  const html=fs.readFileSync(path.join(__dirname,'../web/index.html'),'utf8');
  for(const match of html.matchAll(/<([a-z]+)\b([^>]*\bid="([^"]+)"[^>]*)>/g)){
    const n=node(match[1]);n.hidden=/\bhidden\b/.test(match[2]);nodes.set(match[3],n);
  }
  const storage=()=>({getItem(){return null;},setItem(){},clear(){}});
  const response=(data,status=200)=>({ok:status===200,status,json:async()=>data});
  const context=vm.createContext({MutationObserver:class{observe(){}},ComposerToolbar:class{requestSync(){}actionMode(){return this.controls?.sendMode?.value||'send';}sync(){}},CliConnectionsPanel:class{clear(){}},ClientNavigation:class{constructor(){this.provider="codex";this.clients=[];}async refresh(){}async openChatLink(hash){assert.equal(hash,'','This fixture enters without a chat deep link');return false;}},DesktopSessionsView:class{bindListCache(){}previewCachedList(){return false;}clear(){}},Workbench:class{open(){}reset(){}setThumbnails(){}relabel(){}},AbortController,Event:class{constructor(type){this.type=type;}},navigator:{userAgent:'test'},Date,Option:function(text,value){return {...node('option'),textContent:text,value};},document:{addEventListener(){},dispatchEvent(){},documentElement:{classList:{contains(){return false;}}},getElementById:id=>nodes.get(id),querySelector:()=>({classList:{toggle(){}}}),querySelectorAll:()=>[],createElement:node,createElementNS:(_,tag)=>node(tag)},
    window:{addEventListener:(name,fn)=>events[name]=fn,removeEventListener:(name,fn)=>{if(events[name]===fn)delete events[name];}},localStorage:storage(),sessionStorage:storage(),
    URL,location:{href:'http://fixture/',hash:'',pathname:'/',search:''},history:{state:null,replaceState(state){this.state=state;},pushState(state){this.state=state;},back(){}},
    setTimeout(fn,delay){timers.set(++timerId,{fn,delay});return timerId;},clearTimeout(id){timers.delete(id);},setInterval(fn,delay){intervals.push({fn,delay});},
    fetch:async(url,options={})=>{
      requests.push(url);
      if(url==='/api/auth')return response({authenticated:true,csrf:'fixture',uiLanguage:gatewayLanguage});
      if(url.startsWith('/api/sessions?'))return response({sessions:[]});
      if(url.startsWith('/api/accounts?entry='))return response({accounts:[],current:{status:'ready',kind:'external',name:'Fixture WSL'},management:{external:true},canSwitch:false,canManageDesktop:false});
      if(url==='/api/accounts')return response(accountSnapshot||{accounts:[],activeId:null,current:{kind,status:'ready',name:'Fixture'},switch:{phase:'idle'}});
      if(url.includes('/catalog?kind=skills')){
        if(failNextSkill){failNextSkill=false;return response({error:'Skill fixture error'},500);}
        if(delayNextSkill){const wait=delayNextSkill;delayNextSkill=null;await wait.promise;}
        const params=new URL(url,'http://fixture').searchParams;const rows=catalog.skills||[];const query=(params.get('q')||'').toLowerCase();
        const filtered=rows.filter(row=>[row.name,row.displayName,row.description].join(' ').toLowerCase().includes(query));
        const offset=Number(params.get('offset')||0),limit=Number(params.get('limit')||200),ids=params.getAll('id');
        return response({skills:filtered.slice(offset,offset+limit),selectedSkills:rows.filter(row=>ids.includes(row.id)),errors:[],total:filtered.length,offset,limit,cache:{state:'fresh',updatedAt:1,bucketId:'fixture-bucket'}});
      }
      if(url.includes('/catalog?kind=models'))return response(catalog);
      if(url.includes('/catalog'))return response(catalog);
      if(url.includes('/settings')){responses.push(JSON.parse(options.body));return response({confirmed:true});}
      if(url.includes('/respond')){responses.push(JSON.parse(options.body));return response({});}
      throw Error('Unexpected request '+url);
    }});
  vm.runInContext(fs.readFileSync(path.join(__dirname,'../web/features/clients/client-navigation.js'),'utf8').match(/^function isCodex(?:Entry|Client).*$/gm).join('\n'),context);
  for(const file of ['web/features/clients/client-lifecycle.js','web/hosts/environment.js','web/hosts/browser-navigation.js','web/shared/i18n.js','web/features/accounts/quota-display.js','web/features/chat/list-sync.js','web/shared/creation-model-picker.js','web/features/accounts/account.js','web/features/accounts/api-editor.js','web/features/accounts/accounts.js','web/features/chat/modes.js','web/features/chat/attachments.js','web/features/chat/activity.js','web/features/chat/fast-mode.js','web/features/chat/message-actions.js','web/shared/composer-icons.js','web/features/chat/permissions.js','web/features/chat/composer-commands.js','web/shared/quota-continuation.js','web/shared/process-icons.js','web/features/chat/approval-ui.js','web/shell/app.js'])vm.runInContext(fs.readFileSync(path.join(__dirname,'..',file),'utf8'),context);
  await new Promise(setImmediate);
  return {nodes,requests,timers,intervals,events,responses,run:code=>vm.runInContext(code,context),
    failNextSkill(){failNextSkill=true;},
    delayNextSkill(){let release;const promise=new Promise(resolve=>release=resolve);delayNextSkill={promise,release};return release;},
    async retry(){const entry=[...timers.entries()].find(([,t])=>t.delay<=5000);assert.ok(entry,'Account read should retry promptly without user input');timers.delete(entry[0]);await entry[1].fn();await new Promise(setImmediate);}};
}

test('WSL account URLs follow the selected environment within a single Codex page',async()=>{
 const ui=await fixture(r=>r(official));
 ui.run("clientNavigation.wslSupported=true;clientNavigation.clients=[{id:'codex',entries:[{id:'desktop',enabled:true},{id:'wsl:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',kind:'wsl-cli',enabled:true},{id:'wsl:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',kind:'wsl-cli',enabled:true}]}];currentId='fixture';currentHost='wsl:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';refreshEntryAccounts();renderAccountEntries();");
 assert.equal(ui.run("accountUrl('/api/accounts')"),'/api/accounts?entry=wsl%3Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
 assert.equal(ui.run("accountUrl('/api/account?cached=1')"),'/api/account?cached=1&entry=wsl%3Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
 ui.run("accountEntrySelect.value='wsl:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';accountEntrySelect.onchange();");assert.equal(ui.run("accountUrl('/api/accounts')"),'/api/accounts?entry=wsl%3Abbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb');
 assert.equal(ui.run('codexCliDetails.hidden'),true);
 ui.run("accountEntrySelect.value='desktop';accountEntrySelect.onchange();");assert.equal(ui.run("accountUrl('/api/accounts')"),'/api/accounts');assert.equal(ui.run('codexCliDetails.hidden'),false);
 await new Promise(setImmediate);
});

test('official and API connections have no current-account fallback outside saved cards',async()=>{
 const desktopHtml=fs.readFileSync(path.join(__dirname,'../desktop/index.html'),'utf8');
 assert.doesNotMatch(desktopHtml,/id="account-(?:details|button|content)"/);
 for(const kind of ['chatgpt','api']){
  const ui=await fixture(r=>r(official),kind);
  assert.equal(ui.nodes.get('accounts-button').textContent,'账号管理');
  for(const id of ['account-status','account-dialog','account-details','account-button','account-content'])assert.equal(ui.nodes.has(id),false,id);
  assert.equal(ui.requests.filter(url=>url==='/api/account').length,0);
  ui.nodes.get('accounts-button').onclick();await new Promise(setImmediate);
  assert.equal(ui.nodes.get('accounts-dialog').open,true);
  assert.equal(ui.requests.some(url=>url==='/api/account'||url==='/api/account?cached=1'),false);
 }
});
test('saved official card retains its direct reset action without a second quota panel',async()=>{
 const account={id:'official',kind:'chatgpt',name:'Official',details:{usage:{status:'ready',checkedAt:Date.now()/1000,limits:[],resetCredits:{availableCount:1}}}};
 const ui=await fixture(r=>r(official),'chatgpt',null,null,{accounts:[account],activeId:account.id,current:{id:account.id,kind:'chatgpt',status:'ready',name:account.name},switch:{phase:'idle'},blockers:[]});
 ui.nodes.get('accounts-button').onclick();await new Promise(setImmediate);
 const all=node=>[node,...node.children.flatMap(all)];
 const card=all(ui.nodes.get('accounts-content')).find(node=>node.className==='account-bucket');
 assert.ok(card);assert.ok(all(card).some(node=>node.tagName==='BUTTON'&&node.textContent==='使用重置卡'));
 assert.equal(ui.nodes.has('account-details'),false);
 assert.equal(ui.requests.some(url=>url==='/api/account'||url==='/api/account?cached=1'),false);
});
test('opening, refreshing and logging out never read the old current-account endpoint',async()=>{
 const ui=await fixture(r=>r(official));
 ui.nodes.get('accounts-button').onclick();await new Promise(setImmediate);
 await ui.run('accountsPanel.refresh()');ui.run('showLogin()');
 assert.equal(ui.requests.some(url=>url==='/api/account'||url==='/api/account?cached=1'),false);
});
test('async answer receipts distinguish unknown or ignored from sent and recheck without another POST',async()=>{
 for(const status of ['unknown','ignored','accepted']){
  const ui=await fixture(r=>r(official));
  ui.run(`currentId='11111111-1111-4111-8111-111111111111';currentHost='local';
   window.sends=0; window.reads=0; window.confirmed=0;
   api=async()=>{window.sends++;return {status:'${status}',duplicate:true};};
   chatTimeline={sync:{afterWrite(){window.confirmed++;},readChange(){window.reads++;}}};
   const oldQuestion=ChatApprovalUI.question;
   ChatApprovalUI.question=q=>Object.assign(oldQuestion(q),{answer:()=> 'yes'});
   renderApprovals([{id:'ask',method:'bridge/requestUserInputAsync',supported:true,params:{questions:[{id:'q',question:'Choose'}]}}]);`);
  const all=n=>[n,...n.children.flatMap(all)],card=ui.nodes.get('approvals').children[0];
  const submit=async()=>{all(card).find(n=>n.tagName==='FORM').onsubmit({preventDefault(){}});await new Promise(setImmediate);};
  await submit();await submit();
  assert.equal(ui.run('window.sends'),1);assert.equal(ui.run('window.confirmed'),1);
  assert.equal(card.replyStatus==='accepted',status==='accepted');
  const notice=all(card).map(n=>n.textContent).join(' ');
  if(status==='accepted'){assert.match(notice,/等待桌面确认/);continue;}
  assert.doesNotMatch(notice,/已发送/);assert.match(notice,status==='ignored'?/已忽略/:/尚未确认/);
  await all(card).find(n=>n.dataset.action==='check-reply').onclick();
  assert.equal(ui.run('window.reads'),1);assert.equal(ui.run('window.sends'),1);
  await submit();assert.equal(ui.run('window.sends'),2);
 }
});
test('an old answer receipt cannot lock the replacement card with the same ID',async()=>{
 const ui=await fixture(r=>r(official));
 ui.run(`currentId='11111111-1111-4111-8111-111111111111';currentHost='local';
  api=()=>new Promise(resolve=>{window.finish=resolve;});
  const buildQuestion=ChatApprovalUI.question;
  ChatApprovalUI.question=q=>Object.assign(buildQuestion(q),{answer:()=> 'yes'});
  const question=text=>[{id:'same',method:'bridge/requestUserInputAsync',supported:true,params:{questions:[{id:'q',question:text}]}}];
  renderApprovals(question('First')); `);
 ui.nodes.get('approvals').children[0].children.find(n=>n.tagName==='FORM').onsubmit({preventDefault(){}});
 ui.run("renderApprovals(question('Second'));window.finish({status:'accepted'});");
 await new Promise(setImmediate);
 assert.equal(ui.run("codexReceipts.records.size"),0);
 assert.equal(ui.nodes.get('approvals').children[0].replyStatus,null);
});
test('computer approval buttons send precisely the selected persistence and retain their original chat',async()=>{
 const ui=await fixture(r=>r(official));
 for(const [label,persist] of [['始终允许','always'],['允许此对话','session'],['拒绝',undefined]]){
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';renderApprovals([{id:'computer-'+Math.random(),method:'mcpServer/elicitation/request',supported:true,params:{computerUse:{app:'Fixture app',persistModes:['session','always']}}}])");
  const all=n=>[n,...n.children.flatMap(all)],card=ui.nodes.get('approvals');
  assert.equal(all(card).some(n=>n.textContent==='本次允许'),false);
  const button=all(card).find(n=>n.textContent===label);assert.ok(button);
  ui.run("currentId='22222222-2222-4222-8222-222222222222'");await button.onclick();
  const reply=ui.responses.at(-1).response;assert.equal(reply.persist,persist);assert.equal(reply.action,persist?'accept':'decline');
  assert.match(ui.requests.at(-1),/11111111-1111-4111-8111-111111111111/);
 }
});

test('API chat picker shows upstream Gemini models and requires replacing the unavailable old model explicitly',async()=>{
 const catalog={models:[{id:'gemini-fixture',name:'gemini-fixture',efforts:[]}],skills:[],modelSource:'api',currentModel:'gpt-old',fastMode:{allowed:false}};
 const ui=await fixture(r=>r(official),'api',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={model:'gpt-old',provider:'bridge_api',connected:true,effort:'high'}");
 await ui.nodes.get('model-button').onclick();
 const select=ui.nodes.get('model-select');assert.ok(select.children.some(o=>o.value==='gemini-fixture'));
 assert.equal(select.children.some(o=>o.value.startsWith('gpt')),false);assert.equal(select.value,'');
 assert.match(ui.nodes.get('model-error').textContent,/当前聊天模型不在上游/);assert.equal(ui.nodes.get('model-save').disabled,true);
 assert.equal(ui.responses.length,0);
 const modelChoice=ui.nodes.get('model-options').children.find(row=>row.children[0].value==='gemini-fixture').children[0];
 modelChoice.checked=true;modelChoice.onchange();assert.equal(select.value,'gemini-fixture');
 const effort=ui.nodes.get('custom-effort');
 assert.equal(ui.nodes.get('effort-options').children.length,0);assert.equal(effort.hidden,false);assert.equal(effort.value,'');
 effort.value='xhigh';effort.oninput();
 assert.equal(ui.nodes.get('model-save').disabled,false);assert.equal(ui.nodes.get('fast-mode-control').hidden,true);
 await ui.nodes.get('model-form').onsubmit({preventDefault(){}});
 assert.equal(ui.responses[0].model,'gemini-fixture');assert.equal(ui.responses[0].effort,'xhigh');
 assert.equal(ui.responses[0].fastMode,undefined);
});
test('API model discovery failure shows its error with manual input instead of stale GPT options',async()=>{
 const ui=await fixture(r=>r(official),'api',{models:[],skills:[],modelSource:'api',modelError:'上游拒绝访问，请检查 API Key 和模型列表权限',fastMode:{allowed:false}});
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={model:'gpt-old',provider:'openai',connected:true}");
 await ui.nodes.get('model-button').onclick();
 assert.match(ui.nodes.get('model-updated').textContent,/上游拒绝/);assert.equal(ui.nodes.get('custom-model-label').hidden,false);
 assert.equal(ui.nodes.get('model-select').children.some(o=>o.value.startsWith('gpt')),false);
 assert.equal(ui.responses.length,0);
});

test('Codex Fast follows the model catalog, retaining native and future efforts across refresh',async()=>{
 const model='gpt-6.3-astra',efforts=['medium','persistent','future-7'];
 const catalog={models:[{id:model,name:'Astra',efforts,defaultEffort:'medium',fastTier:'fast'}],modelSource:'codex',fastMode:{allowed:true}};
 const ui=await fixture(r=>r(official),'chatgpt',catalog),get=id=>ui.nodes.get(id);
 ui.run("currentId='thread';state={model:'gpt-6.3-astra',provider:'openai',connected:true,effort:'persistent',serviceTier:'default'}");
 await get('model-button').onclick();
 assert.deepEqual(get('effort-select').children.map(option=>option.value),efforts);
 assert.equal(get('effort-select').value,'persistent');
 const fast=get('fast-mode-enabled');fast.checked=true;fast.onchange();
 await get('model-refresh').onclick();assert.equal(fast.checked,true);
 await get('model-form').onsubmit({preventDefault(){}});
 assert.deepEqual(ui.responses.pop(),{model,effort:'persistent',fastMode:true});
 ui.run("state.serviceTier='fast'");
 await get('model-button').onclick();
 const future=get('effort-options').children[2].children[0];future.checked=true;future.onchange();
 fast.checked=false;fast.onchange();
 await get('model-form').onsubmit({preventDefault(){}});
 assert.deepEqual(ui.responses.pop(),{model,effort:'future-7',fastMode:false});
});
test('a refresh that drops an edited effort requires an explicit choice before applying Fast',async()=>{
 const row={id:'chosen',name:'Model',efforts:['low','future-7'],fastTier:'fast'};
 const catalog={models:[row],modelSource:'codex',fastMode:{allowed:true}};
 const ui=await fixture(r=>r(official),'chatgpt',catalog),get=id=>ui.nodes.get(id);
 ui.run("currentId='thread';state={model:'chosen',provider:'openai',connected:true,effort:'low',serviceTier:'default'}");
 await get('model-button').onclick();
 const choice=get('effort-options').children[1].children[0];choice.checked=true;choice.onchange();
 const fast=get('fast-mode-enabled');fast.checked=true;fast.onchange();
 row.efforts=['low'];await get('model-refresh').onclick();
 assert.equal(get('model-save').disabled,true);assert.match(get('model-error').textContent,/思考强度已不可用/);
 await get('model-form').onsubmit({preventDefault(){}});assert.equal(ui.responses.length,0);
 const low=get('effort-options').children[0].children[0];low.checked=true;low.onchange();
 assert.equal(get('model-save').disabled,false);assert.equal(get('model-error').textContent,'');
 await get('model-form').onsubmit({preventDefault(){}});
 assert.deepEqual(ui.responses.pop(),{model:'chosen',effort:'low',fastMode:true});
});
test('a native aggregate route exposes Fast and submits the full routed model ID',async()=>{
 const route='route/gpt-fixture',other='route/other-fixture',catalog={models:[{id:route,name:'GPT fixture',efforts:['high'],fastTier:'priority'},{id:other,name:'Other fixture',efforts:['low']}],modelSource:'codex',fastMode:{allowed:true,provider:'custom'}};
 const ui=await fixture(r=>r(official),'api',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={model:'route/gpt-fixture',provider:'custom',connected:true,effort:'high',serviceTier:'default'}");
 await ui.nodes.get('model-button').onclick();assert.equal(ui.nodes.get('fast-mode-control').hidden,false);assert.equal(ui.nodes.get('fast-mode-enabled').checked,false);
 const choices=ui.nodes.get('model-options').children;
 const choose=id=>{const input=choices.find(row=>row.children[0].value===id).children[0];input.checked=true;input.onchange();};
 choose(other);assert.equal(ui.nodes.get('model-select').value,other);assert.equal(ui.nodes.get('fast-mode-control').hidden,true);
 choose(route);assert.equal(ui.nodes.get('model-select').value,route);assert.equal(ui.nodes.get('fast-mode-control').hidden,false);
 assert.equal(ui.nodes.get('effort-options').children[0].children[0].value,'high');
 ui.nodes.get('fast-mode-enabled').checked=true;ui.nodes.get('fast-mode-enabled').onchange();
 await ui.nodes.get('model-form').onsubmit({preventDefault(){}});
 assert.deepEqual(ui.responses[0],{model:route,effort:'high',fastMode:true});
});
test('selected skill pills render before the catalog response arrives',async()=>{
  const ui=await fixture(r=>r(official));
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';catalogData={models:null,skills:null};selectedSkills=new Set(['fixture-skill']);renderSkillPills()");
  assert.equal(ui.nodes.get('skill-count').textContent,'(1)');
  assert.equal(ui.nodes.get('skill-pills').children[0].textContent,'已选 Skill ×');
});
test('cached async model catalog still renders the picker instead of returning raw rows',async()=>{
  const catalog={models:[{id:'fixture-model',name:'Fixture',efforts:['high']}],skills:[],modelSource:'codex',currentModel:'fixture-model',fastMode:{allowed:false}};
  const ui=await fixture(r=>r(official),'api',catalog);
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true,model:'fixture-model'}");
  ui.run("catalogData.models=[{id:'fixture-model',name:'Fixture',efforts:['high']}];catalogResults.models=null");
  await ui.nodes.get('model-button').onclick();
  assert.equal(ui.nodes.get('model-error').textContent,'');
  assert.ok(ui.nodes.get('model-select').children.some(o=>o.value==='fixture-model'));
  assert.equal(ui.nodes.get('model-save').disabled,false);
  await ui.nodes.get('model-button').onclick();
  assert.equal(ui.nodes.get('model-error').textContent,'');
  assert.ok(ui.nodes.get('model-select').children.some(o=>o.value==='fixture-model'));
});
test('model catalog accepts legacy array payloads and reports invalid payload types',async()=>{
  const catalog={data:[{id:'legacy-model',name:'Legacy',efforts:[]}],modelSource:'api',fastMode:{allowed:false}};
  const ui=await fixture(r=>r(official),'api',catalog);
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true,model:'fixture-model'}");
  await ui.nodes.get('model-button').onclick();
  assert.ok(ui.nodes.get('model-select').children.some(o=>o.value==='legacy-model'));
  const bad=await fixture(r=>r(official),'api',{...catalog,models:'invalid'});
  bad.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true,model:'fixture-model'}");
  await bad.nodes.get('model-button').onclick();
  assert.match(bad.nodes.get('model-updated').textContent,/models: string/);
});
test('skill catalog preloads one page, renders full descriptions, and repeated opens do not refetch',async()=>{
  const rows=Array.from({length:5000},(_,i)=>({id:'skill-'+i,name:'skill-'+i,displayName:'Skill '+i,description:'Fixture skill '+i}));
  const ui=await fixture(r=>r(official),'api',{models:[],skills:rows,modelSource:'codex',fastMode:{allowed:false}});
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true}");
  await ui.nodes.get('skills-button').onclick();
  const count=ui.requests.filter(url=>url.includes('/catalog?kind=skills')).length;
  assert.equal(count,1);
  assert.equal(ui.nodes.get('skill-list').children.length,200);
  const all=n=>[n,...n.children.flatMap(all)];assert.ok(all(ui.nodes.get('skill-list')).some(node=>node.textContent==='Skill 0'));
  assert.equal(all(ui.nodes.get('skill-list')).some(node=>node.textContent==='Skill 4000'),false);
  await ui.nodes.get('skills-button').onclick();
  assert.equal(ui.requests.filter(url=>url.includes('/catalog?kind=skills')).length,1);
});
test('Codex keeps skills out of suggestions but resolves typed names across pages in the current account',async()=>{
  const rows=Array.from({length:211},(_,i)=>({id:'key-'+i,name:'skill-'+i,displayName:'Skill '+i,description:'Fixture '+i}));
  const ui=await fixture(r=>r(official),'api',{models:[],skills:rows,modelSource:'codex',fastMode:{allowed:false}});
  ui.run("uuid=()=>'fixture';currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true,draftAccountIdentity:'a'};desktopSessions.provider='codex';$('chat').hidden=false;$('skills-button').hidden=false;");
  await ui.run('loadSkills()');
  const hits=()=>ui.requests.filter(url=>url.includes('kind=skills')).length;
  assert.equal(ui.run("composerCommands.actions().some(row=>row.category==='skill')"),false);
  assert.equal(ui.run("composerCommands.actions().filter(row=>row.id==='skills').length"),1);
  const find=id=>ui.run("composerCommands.actions('"+id+"').find(row=>row.id==='"+id+"')?.skillId");
  assert.equal(find('skill-50'),'key-50');assert.equal(find('skill-209'),undefined);
  assert.equal(hits(),1);
  const search=text=>ui.run("lookupCommandSkill('"+text+"')");
  await search('skill-209');
  assert.equal(find('skill-209'),'key-209');assert.equal(hits(),2);
  assert.equal(ui.run("composerCommands.actions().some(row=>row.category==='skill')"),false);
  assert.equal(ui.run("skillQuery.q"),'');assert.equal(ui.run("skillPages.length"),200);
  assert.equal(ui.run("composerCommands.actions('skill-209').find(s=>s.id==='skill-209').select()"),true);
  assert.equal(ui.run("selectedSkills.has('key-209')"),true);
  await search('skill-50');
  assert.equal(ui.run("selectCodexSkill(skillPages[50],true)"),true);
  assert.equal(ui.run("selectedSkills.has('key-50')"),true);
  const previous=ui.nodes.get('skill-list').children[25].children[0];
  const release=ui.delayNextSkill(),stale=search('skill-210');
  ui.run("state.draftAccountIdentity='other'");
  release();await stale;
  assert.equal(find('skill-210'),undefined);assert.equal(find('skill-209'),undefined);
  await ui.run('loadSkills()');
  previous.checked=true;previous.onchange();
  assert.equal(ui.run("selectedSkills.has('key-25')"),false);
  ui.run("state.access={source:'history',readOnly:true}");
  assert.equal(find('skill-50'),undefined);
});
test('skill search debounces to a new SQLite-backed page and refresh is explicit',async()=>{
  const rows=Array.from({length:3},(_,i)=>({id:'skill-'+i,name:'skill-'+i,displayName:'Skill '+i,description:'Fixture '+i}));
  const ui=await fixture(r=>r(official),'api',{models:[],skills:rows,modelSource:'codex',fastMode:{allowed:false}});
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true}");
  await ui.nodes.get('skills-button').onclick();
  const search=ui.nodes.get('skill-search');search.value='fixture';search.oninput();
  const timer=[...ui.timers.entries()].find(([,t])=>t.delay===200);assert.ok(timer);
  ui.timers.delete(timer[0]);await timer[1].fn();
  const searched=ui.requests.filter(url=>url.includes('/catalog?kind=skills')).at(-1);
  assert.match(searched,/q=fixture/);assert.match(searched,/limit=200/);assert.match(searched,/offset=0/);
  await ui.nodes.get('skills-refresh').onclick();
  assert.match(ui.requests.filter(url=>url.includes('/catalog?kind=skills')).at(-1),/refresh=true/);
});
test('a stale skill append cannot overwrite a newer search result',async()=>{
  const rows=Array.from({length:500},(_,i)=>({id:'skill-'+i,name:i===0?'needle skill':'skill-'+i,displayName:i===0?'Needle Skill':'Skill '+i,description:'Fixture '+i}));
  const ui=await fixture(r=>r(official),'api',{models:[],skills:rows,modelSource:'codex',fastMode:{allowed:false}});
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true}");
  await ui.nodes.get('skills-button').onclick();
  const releaseAppend=ui.delayNextSkill();
  const stale=ui.run('loadSkills({append:true})');
  ui.nodes.get('skill-search').value='needle';ui.nodes.get('skill-search').oninput();
  const timer=[...ui.timers.entries()].find(([,t])=>t.delay===200);assert.ok(timer);ui.timers.delete(timer[0]);
  await timer[1].fn();await new Promise(setImmediate);
  releaseAppend();await stale;await new Promise(setImmediate);
  assert.equal(ui.run('skillTotal'),1);
  assert.deepEqual(Array.from(ui.run('catalogData.skills.map(row=>row.id)')),['skill-0']);
  assert.equal(ui.run('skillQuery.offset'),1);
});
test('skill search and refresh reset the list scroll position',async()=>{
  const rows=Array.from({length:500},(_,i)=>({id:'skill-'+i,name:'skill-'+i,displayName:'Skill '+i,description:'Fixture '+i}));
  const ui=await fixture(r=>r(official),'api',{models:[],skills:rows,modelSource:'codex',fastMode:{allowed:false}});
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true}");
  await ui.nodes.get('skills-button').onclick();
  ui.nodes.get('skill-list').scrollTop=20000;ui.run('renderSkills()');
  ui.nodes.get('skill-search').value='skill-499';ui.nodes.get('skill-search').oninput();
  const timer=[...ui.timers.entries()].find(([,t])=>t.delay===200);assert.ok(timer);ui.timers.delete(timer[0]);
  await timer[1].fn();
  assert.equal(ui.nodes.get('skill-list').scrollTop,0);
  assert.ok(ui.nodes.get('skill-list').children.length<=34);
  await ui.nodes.get('skills-refresh').onclick();
  assert.equal(ui.nodes.get('skill-list').scrollTop,0);
});
test('a missing selected skill is visibly invalid and blocks submission',async()=>{
  const rows=[{id:'available',name:'available',displayName:'Available',description:'Available'}];
  const ui=await fixture(r=>r(official),'api',{models:[],skills:rows,modelSource:'codex',fastMode:{allowed:false}});
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true};selectedSkills=new Set(['available','missing']);attachments.ready=()=>true;attachments.ids=()=>[]");
  await ui.nodes.get('skills-button').onclick();
  assert.equal(ui.nodes.get('skill-count').textContent,'(2)');
  assert.ok([...ui.nodes.get('skill-pills').children].some(node=>node.textContent==='已失效 Skill ×'));
  ui.nodes.get('message').value='fixture';
  await ui.nodes.get('composer').onsubmit({preventDefault(){}});
  assert.equal(ui.nodes.get('send-error').textContent,'已选 Skill 已失效，请刷新列表后重新选择');
  assert.equal(ui.responses.length,0);
});
test('a skill selected during pagination is not invalidated by older hydration',async()=>{
  const rows=Array.from({length:500},(_,i)=>({id:'skill-'+i,name:'skill-'+i,displayName:'Skill '+i,description:'Fixture'}));
  const ui=await fixture(r=>r(official),'api',{models:[],skills:rows,modelSource:'codex',fastMode:{allowed:false}});
  ui.run("currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true}");
  await ui.nodes.get('skills-button').onclick();
  const release=ui.delayNextSkill(),pending=ui.run('loadSkills({append:true})');
  const all=n=>[n,...n.children.flatMap(all)];
  const checkbox=all(ui.nodes.get('skill-list')).find(n=>n.tagName==='INPUT');
  assert.ok(checkbox);checkbox.checked=true;checkbox.onchange();
  release();await pending;
  assert.deepEqual(Array.from(ui.run('[...selectedSkills]')),['skill-0']);
  assert.equal(ui.run('invalidSkills.size'),0);
});


test('Skill failure clears the loading state and refresh can recover',async()=>{
  const ui=await fixture(r=>r(official),'chatgpt',{skills:[{id:'skill',name:'sample',displayName:'Sample',description:'fixture'}]});
  ui.run("currentId='thread';currentHost='local'");
  ui.failNextSkill();
  await ui.run('openSkills()');
  assert.equal(ui.nodes.get('skill-list').textContent,'Skill 加载失败，请点击刷新重试');
  assert.equal(ui.nodes.get('skills-error').textContent,'Skill fixture error');
  await ui.run('openSkills(true)');
  assert.equal(ui.run('skillPages.length'),1);
  assert.equal(ui.nodes.get('skills-error').textContent,'');
});


test('Skill pagination uses actual scroll geometry and keeps complete descriptions',async()=>{
  const description='Full multiline Skill description. '.repeat(30);
  const rows=Array.from({length:220},(_,i)=>({id:'skill-'+i,name:'skill-'+i,displayName:'Skill '+i,description}));
  const ui=await fixture(r=>r(official),'api',{skills:rows});
  ui.run("currentId='thread';currentHost='local'");await ui.run('openSkills()');
  assert.equal(ui.nodes.get('skill-list').children[0].children[1].children[1].textContent,description);
  Object.assign(ui.nodes.get('skill-list'),{scrollHeight:30000,clientHeight:400,scrollTop:1000});
  ui.run('skillScroll()');assert.equal(ui.requests.filter(x=>x.includes('kind=skills')).length,1);
  ui.nodes.get('skill-list').scrollTop=29500;ui.run('skillScroll()');await new Promise(setImmediate);
  assert.equal(ui.run('skillPages.length'),220);
});

test('entering a gateway follows its language, and manual switching remains available',async()=>{
 const ui=await fixture(r=>r(official),'chatgpt',null,'en');assert.equal(ui.run('BridgeI18n.language()'),'en');
 ui.nodes.get('phone-language').value='zh';ui.nodes.get('phone-language').onchange();assert.equal(ui.run('BridgeI18n.language()'),'zh');
 await ui.run('start()');assert.equal(ui.run('BridgeI18n.language()'),'en');
 const chinese=await fixture(r=>r(official),'chatgpt',null,'zh');assert.equal(chinese.run('BridgeI18n.language()'),'zh');
});


test('account switch discards API model capabilities before opening the official picker',async()=>{
 const catalog={models:[{id:'gpt-6-astra',name:'Astra',efforts:[]}],modelSource:'api'};
 const ui=await fixture(r=>r(official),'api',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,model:'gpt-6-astra',effort:'minimal'}");
 await ui.nodes.get('model-button').onclick();
 catalog.modelSource='codex';catalog.models=[{id:'gpt-6-astra',name:'Astra',efforts:['low','medium','high','xhigh','max','ultra'],defaultEffort:'low'}];
 ui.run("accountsPanel.accept({accounts:[],activeId:'official',current:{kind:'chatgpt',name:'Official'},switch:{phase:'complete'}})");
 await ui.nodes.get('model-button').onclick();
 assert.deepEqual(ui.nodes.get('effort-select').children.map(o=>o.value),catalog.models[0].efforts);
 assert.equal(ui.nodes.get('effort-select').value,'low');
 await ui.nodes.get('model-form').onsubmit({preventDefault(){}});
 assert.equal(ui.responses.at(-1).effort,'low');
});
test('official model with unknown capabilities keeps explicit model and optional native effort',async()=>{
 const catalog={models:[{id:'official-missing',name:'Missing',efforts:[]},{id:'official-ready',name:'Ready',efforts:['high']}],modelSource:'codex'};
 const ui=await fixture(r=>r(official),'chatgpt',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,model:'official-missing',effort:'minimal'}");
 await ui.nodes.get('model-button').onclick();
 assert.equal(ui.nodes.get('custom-effort').hidden,false);
 assert.equal(ui.nodes.get('custom-effort').value,'minimal');
 assert.equal(ui.nodes.get('model-save').disabled,false);
 assert.equal(ui.nodes.get('model-error').textContent,'');
 ui.nodes.get('model-select').value='official-ready';ui.nodes.get('model-select').onchange();
 assert.equal(ui.nodes.get('model-error').textContent,'');assert.equal(ui.nodes.get('model-save').disabled,false);
});
test('model default must belong to its supported efforts',async()=>{
 const catalog={models:[{id:'official-fixture',name:'Fixture',efforts:['low','high'],defaultEffort:'minimal'}],modelSource:'codex'};
 const ui=await fixture(r=>r(official),'chatgpt',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,model:'official-fixture',effort:'none'}");
 await ui.nodes.get('model-button').onclick();
 assert.equal(ui.nodes.get('effort-select').value,'low');
});


test('model picker uses the backend cache on every open and only explicit refresh bypasses it',async()=>{
 const catalog={models:[{id:'gpt-fixture',name:'GPT',efforts:[]}],modelSource:'api',modelAccessName:'Old access'};
 const ui=await fixture(r=>r(official),'api',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,model:'gpt-fixture',effort:'high'}");
 await ui.nodes.get('model-button').onclick();
 const modelReads=()=>ui.requests.filter(r=>r.includes('catalog?kind=models'));
 assert.equal(modelReads().length,1);assert.equal(modelReads()[0].includes('refresh=true'),false);
 ui.nodes.get('model-dialog').close();await ui.nodes.get('model-button').onclick();assert.equal(modelReads().length,2);
 assert.equal(modelReads()[1].includes('refresh=true'),false);
 catalog.models=[{id:'gemini-pro',name:'Gemini',efforts:[]}];catalog.modelAccessName='suopan-antigravity';
 await ui.nodes.get('model-refresh').onclick();
 assert.equal(ui.nodes.get('model-select').children.some(o=>o.value==='gpt-fixture'),false);
 assert.equal(ui.nodes.get('model-select').children.some(o=>o.value==='gemini-pro'),true);
 assert.equal(ui.responses.length,0);
 assert.equal(modelReads().length,3);assert.equal(modelReads()[2].includes('refresh=true'),true);
});


test('a provider change replaces its model list and discards an old in-flight response',async()=>{
 const catalog={models:[{id:'old',name:'Old'}],modelSource:'api'},ui=await fixture(r=>r(official),'api',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,provider:'old',model:'old'};var releaseOld;const readApi=api;api=(url,body)=>url.includes('catalog?kind=models')&&state.provider==='old'?new Promise(resolve=>releaseOld=resolve):readApi(url,body)");
 const pending=ui.nodes.get('model-button').onclick();
 catalog.models=[{id:'new',name:'New'}];ui.run("state.provider='new';state.model='new'");
 await ui.nodes.get('model-button').onclick();
 ui.run("releaseOld({modelSource:'api',models:[{id:'old',name:'Old'}]})");await pending;
 assert.deepEqual(ui.nodes.get('model-select').children.map(row=>row.value),['','new','__custom__']);
 assert.equal(ui.nodes.get('model-error').textContent,'');
});

test('reopening a failed model query reads the recovered backend result',async()=>{
 const catalog={models:[],modelSource:'api',modelError:'Temporary failure'},ui=await fixture(r=>r(official),'api',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,provider:'api'}");
 await ui.nodes.get('model-button').onclick();assert.match(ui.nodes.get('model-updated').textContent,/Temporary failure/);
 delete catalog.modelError;catalog.models=[{id:'ready',name:'Ready'}];
 await ui.nodes.get('model-button').onclick();
 assert.equal(ui.requests.filter(url=>url.includes('catalog?kind=models')).length,2);
 assert.ok(ui.nodes.get('model-select').children.some(row=>row.value==='ready'));
 assert.doesNotMatch(ui.nodes.get('model-updated').textContent,/Temporary failure/);
});
test('same chat reopens model rows before a delayed catalog read',async()=>{
 const catalog={models:[{id:'ready',name:'Ready',efforts:['low']}],modelSource:'codex',cache:{identity:'a'.repeat(64),updatedAt:1000}},ui=await fixture(r=>r(official),'chatgpt',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,provider:'chatgpt',model:'ready',modelCatalogIdentity:'"+'a'.repeat(64)+"'}");
 await ui.nodes.get('model-button').onclick();assert.match(ui.nodes.get('model-updated').textContent,/更新于：/);
 ui.run("var releaseCatalog;const originalApi=api;api=(url,body)=>url.includes('catalog?kind=models')?new Promise(resolve=>releaseCatalog=resolve):originalApi(url,body)");
 const pending=ui.nodes.get('model-button').onclick();assert.ok(ui.nodes.get('model-options').children.some(row=>row.children[0].value==='ready'));
 ui.run("releaseCatalog({models:[{id:'ready',name:'Ready',efforts:['low']}],modelSource:'codex',cache:{identity:'"+'a'.repeat(64)+"',updatedAt:1000}})");await pending;
 assert.match(ui.nodes.get('model-updated').textContent,/更新于：/);
});
test('a late catalog from another gateway cannot populate the current cache',async()=>{
 const identity='a'.repeat(64),catalog={models:[{id:'ready',efforts:['low']}],cache:{identity,updatedAt:1000}},ui=await fixture(r=>r(official),'chatgpt',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';listIdentity='gateway-a';state={connected:true,provider:'chatgpt',model:'ready',modelCatalogIdentity:'"+identity+"'};var releaseGateway;const originalApi=api;api=(url,body)=>url.includes('catalog?kind=models')?new Promise(resolve=>releaseGateway=resolve):originalApi(url,body)");
 const pending=ui.nodes.get('model-button').onclick();ui.run("listIdentity='gateway-b';releaseGateway({models:[{id:'ready',efforts:['low']}],cache:{identity:'"+identity+"',updatedAt:1000}})");await pending;
 assert.equal(ui.run('modelCatalogs.size'),0);assert.equal(ui.run('catalogResults.models'),null);
});

test('legacy model fields are normalized and a failed directory ends the loading state',async()=>{
 const ui=await fixture(r=>r(official),'api',{modelSource:'api',models:[{model:'legacy',displayName:'Legacy name'},'string-model']});
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,provider:'api'}");
 await ui.nodes.get('model-button').onclick();
 assert.ok(ui.nodes.get('model-select').children.some(row=>row.value==='legacy'&&row.textContent==='Legacy name'));
 assert.ok(ui.nodes.get('model-select').children.some(row=>row.value==='string-model'));
 ui.run("api=async()=>{throw Error('Offline')}");await ui.nodes.get('model-refresh').onclick();
 assert.ok(ui.nodes.get('model-options').children.some(row=>row.children[0].value==='legacy'),'failed refresh keeps visible rows');
 assert.match(ui.nodes.get('model-updated').textContent,/Offline|离线/);
 assert.equal(ui.nodes.get('model-save').disabled,true);assert.equal(ui.nodes.get('model-refresh').disabled,false);
});

test('a failed model save retains the selected effort and pending Fast preference',async()=>{
 const ui=await fixture(r=>r(official),'chatgpt',{modelSource:'codex',models:[{id:'model',name:'Model',efforts:['low','high'],fastTier:'priority'}],fastMode:{allowed:true,provider:'openai'}});
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,provider:'openai',model:'model',effort:'high',serviceTier:'default'}");
 await ui.nodes.get('model-button').onclick();ui.nodes.get('effort-select').value='low';
 ui.nodes.get('fast-mode-enabled').checked=true;ui.nodes.get('fast-mode-enabled').onchange();
 ui.run("api=async()=>{throw Error('Save failed')}");await ui.nodes.get('model-form').onsubmit({preventDefault(){}});
 assert.equal(ui.nodes.get('effort-select').value,'low');assert.equal(ui.nodes.get('fast-mode-enabled').checked,true);
 assert.equal(ui.run('fastModeControl.payload().fastMode'),true);assert.match(ui.nodes.get('model-error').textContent,/Save failed/);
});

test('large model lists resolve display metadata with linear work',async()=>{
 const catalog={modelSource:'api',models:Array.from({length:1000},(_,i)=>({id:'model-'+i,name:'Model '+i}))};
 const ui=await fixture(r=>r(official),'api',catalog);
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,provider:'api'}");
 await ui.nodes.get('model-button').onclick();
 const reads=ui.run("var idReads=0;for(const row of catalogData.models){const id=row.id;Object.defineProperty(row,'id',{get(){idReads++;return id;}});}renderModelChoices();idReads");
 assert.ok(reads<=catalog.models.length*3,'rendering should scale with the model count');
 assert.equal(ui.nodes.get('model-options').children.length,1001);
});

test('authenticated notification renders its target before client scans and account refreshes',async()=>{
 const ui=await fixture(r=>r(official));
 const opening=ui.run(`
  window.routeOrder=[];
  location.hash='#target';
  clientNavigation.chatTarget=hash=>hash==='#target'?{id:'target',host:'local',provider:'codex'}:null;
  clientNavigation.openChatLink=()=>{window.routeOrder.push('chat');return new Promise(resolve=>window.finishRoute=resolve);};
  clientNavigation.refresh=async()=>{window.routeOrder.push('clients');};
  accountsPanel.refresh=async()=>{window.routeOrder.push('accounts');};
  enter({authenticated:true,csrf:'fixture',enabledClients:['codex']});
 `);
 await new Promise(setImmediate);
 assert.deepEqual(Array.from(ui.run('window.routeOrder')),['chat']);
 ui.run('window.finishRoute()');await opening;
 assert.deepEqual(Array.from(ui.run('window.routeOrder')),['chat']);
 const entry=[...ui.timers.entries()].find(([,timer])=>timer.delay===0);assert.ok(entry);
 await entry[1].fn();await new Promise(setImmediate);
 assert.deepEqual(Array.from(ui.run('window.routeOrder')).slice(0,3),['chat','clients','accounts']);
});

test('a notification for the current Codex chat retains its timeline and draft',async()=>{
 const ui=await fixture(r=>r(official));
 ui.run(`currentId='11111111-1111-4111-8111-111111111111';currentHost='local';state={connected:true};
  window.selections=[];workbench.select=value=>window.selections.push(value);
  $('app').classList.add=key=>window.selections.push(key);
  window.BridgeUpdates={sync(){window.selections.push('subscribe');}};
  renderChatTitle=()=>window.selections.push('title');
  chatTimeline={abort:new AbortController(),dispose(){throw Error('timeline disposed');}};`);
 ui.nodes.get('message').value='unsent draft';
 ui.nodes.get('chat').hidden=true;
 await ui.run(`openChat('11111111-1111-4111-8111-111111111111','local')`);

 assert.equal(ui.nodes.get('message').value,'unsent draft');
 assert.deepEqual(Array.from(ui.run('window.selections')),['chat','chat-open','subscribe','title']);
});

test('native chat routing rejects login screens and malformed targets',async()=>{
 const ui=await fixture(r=>r(official));
 ui.run(`clientNavigation.chatTarget=hash=>hash==='#target'?{id:'target',host:'local'}:null;
  window.nativeRoutes=[];clientNavigation.openChatLink=async hash=>window.nativeRoutes.push(hash);`);
 assert.equal(ui.run(`window.BridgeOpenChatLink('#invalid')`),false);
 ui.nodes.get('app').hidden=true;
 assert.equal(ui.run(`window.BridgeOpenChatLink('#target')`),false);
 ui.nodes.get('app').hidden=false;
 assert.equal(ui.run(`window.BridgeOpenChatLink('#target')`),true);
 assert.deepEqual(Array.from(ui.run('window.nativeRoutes')),['#target']);
});

test('opening a chat reads its timeline before starting model or skill catalogs',async()=>{
 const ui=await fixture(r=>r(official),'chatgpt',{models:[],skills:[]});
 ui.nodes.get('app').classList.contains=()=>true;
 const opening=ui.run(`
  workbench.open=(id,host)=>workbench.current={id,host,active:'chat'};
  workModes.open=()=>{};attachments.open=()=>{};
  listRows=[{id:'11111111-1111-4111-8111-111111111111',host:'local',access:{source:'desktop',canChangeModel:true,canSelectSkills:true}}];
  globalThis.ChatTimeline=class{
   constructor({active}){this.active=active;this.abort=new AbortController();}
   start(){window.timelineStarted=true;return new Promise(resolve=>window.rendered=resolve);}
  };
  openChat('11111111-1111-4111-8111-111111111111','local');
 `);
 if(!ui.run('window.timelineStarted'))await opening;
 assert.equal(ui.run('window.timelineStarted'),true);
 assert.equal(ui.requests.some(url=>url.includes('/catalog')),false);
 assert.equal([...ui.timers.values()].some(timer=>timer.delay===0),false);
 ui.run('window.rendered()');await opening;
 assert.equal(ui.requests.some(url=>url.includes('/catalog')),false);
 ui.run('scheduleCatalog();scheduleCatalog()');
 const scheduled=[...ui.timers.values()].filter(timer=>timer.delay===0);assert.equal(scheduled.length,1);
 await scheduled[0].fn();await new Promise(setImmediate);
 assert.equal(ui.requests.filter(url=>url.includes('/catalog?kind=models')).length,1);
 assert.equal(ui.requests.filter(url=>url.includes('/catalog?kind=skills')).length,1);
 ui.run('catalogStarted=false;scheduleCatalog();chatOpenGeneration++');
 const stale=[...ui.timers.values()].filter(timer=>timer.delay===0).at(-1);await stale.fn();
 assert.equal(ui.requests.filter(url=>url.includes('/catalog?')).length,2);
});

test('deferred startup refresh is discarded after leaving the authenticated page',async()=>{
 const ui=await fixture(r=>r(official));
 await ui.run("location.hash='#target';clientNavigation.chatTarget=()=>({id:'target'});clientNavigation.openChatLink=async()=>true;enter({authenticated:true,enabledClients:['codex']})");
 ui.run("clientNavigation.refresh=()=>{throw Error('stale refresh')};csrf='';");
 const timer=[...ui.timers.values()].find(timer=>timer.delay===0);assert.ok(timer);await timer.fn();
});

test('first model read failure preserves custom input and the exact submitted model',async()=>{
 const ui=await fixture(r=>r(official),'chatgpt',{models:[]});
 ui.run("const originalApi=api;api=(url,body)=>url.includes('/catalog?kind=models')?Promise.reject(Error('Offline')):originalApi(url,body)");
 ui.run("currentId='11111111-1111-4111-8111-111111111111';state={connected:true,model:'exact/custom-model',provider:'openai'}");
 await ui.nodes.get('model-button').onclick();
 assert.equal(ui.nodes.get('custom-model-label').hidden,false);
 assert.equal(ui.nodes.get('model-error').textContent,'');
 assert.equal(ui.nodes.get('model-save').disabled,false);
 await ui.nodes.get('model-form').onsubmit({preventDefault(){}});
 assert.equal(ui.responses.at(-1).model,'exact/custom-model');
 assert.equal(ui.responses.at(-1).effort,undefined);
});


test('model identity change is not treated as an editable directory outage',async()=>{
 const catalog={models:[{id:'old-model',efforts:[]}],cache:{identity:'account-a'}};
 const ui=await fixture(r=>r(official),'chatgpt',catalog);ui.run("currentId='thread';state={connected:true,model:'old-model',modelCatalogIdentity:'account-a'}");
 await ui.nodes.get('model-button').onclick();catalog.cache.identity='account-b';await ui.nodes.get('model-refresh').onclick();
 assert.equal(ui.nodes.get('model-save').disabled,true);assert.match(ui.nodes.get('model-error').textContent,/账号已切换/);assert.doesNotMatch(ui.nodes.get('model-updated').textContent,/手动/);
 ui.nodes.get('custom-model').value='old-model';ui.nodes.get('custom-model').oninput();assert.equal(ui.nodes.get('model-save').disabled,true);
 await ui.nodes.get('model-form').onsubmit({preventDefault(){}});assert.equal(ui.responses.length,0);
});
test('model submission rejects a changed account even before its detail repaint',async()=>{
 const ui=await fixture(r=>r(official),'chatgpt',{models:[{id:'old-model',efforts:[]}],cache:{identity:'account-a'}});
 ui.run("currentId='thread';state={connected:true,model:'old-model',modelCatalogIdentity:'account-a'}");await ui.nodes.get('model-button').onclick();
 ui.run("state.modelCatalogIdentity='account-b'");await ui.nodes.get('model-form').onsubmit({preventDefault(){}});assert.equal(ui.responses.length,0);
});

test('model catalog refresh preserves the exact manual draft instead of restoring the running model',async()=>{
 const catalog={models:[{id:'running-model',efforts:['low']}],cache:{identity:'account'}};const ui=await fixture(r=>r(official),'chatgpt',catalog);
 ui.run("currentId='thread';state={connected:true,model:'running-model',effort:'low',modelCatalogIdentity:'account'}");await ui.nodes.get('model-button').onclick();
 ui.nodes.get('model-select').value='__custom__';ui.nodes.get('custom-model').value='exact/manual-draft';ui.nodes.get('custom-model').oninput();ui.nodes.get('custom-effort').value='high';ui.nodes.get('custom-effort').oninput();
 await ui.nodes.get('model-refresh').onclick();assert.equal(ui.nodes.get('custom-model').value,'exact/manual-draft');assert.equal(ui.nodes.get('model-select').value,'__custom__');assert.equal(ui.nodes.get('custom-effort').value,'high');
 await ui.nodes.get('model-form').onsubmit({preventDefault(){}});assert.equal(ui.responses.at(-1).model,'exact/manual-draft');assert.equal(ui.responses.at(-1).effort,'high');
});

test('refresh cannot unlock a catalog whose account was already invalidated',async()=>{
 const catalog={models:[{id:'old-model',efforts:[]}],cache:{identity:'account-a'}};
 const ui=await fixture(r=>r(official),'chatgpt',catalog);ui.run("currentId='thread';state={connected:true,model:'old-model',modelCatalogIdentity:'account-a'}");await ui.nodes.get('model-button').onclick();
 catalog.cache.identity='account-b';await ui.nodes.get('model-refresh').onclick();assert.equal(ui.nodes.get('model-save').disabled,true);
 ui.run("const readModels=api;api=(url,body)=>url.includes('/catalog?kind=models')?new Promise(resolve=>window.finishModelRead=()=>resolve({models:[],cache:{identity:'account-b'}})):readModels(url,body)");
 const refresh=ui.nodes.get('model-refresh').onclick();assert.equal(ui.nodes.get('model-save').disabled,true);await ui.nodes.get('model-form').onsubmit({preventDefault(){}});assert.equal(ui.responses.length,0);ui.run('window.finishModelRead()');await refresh;assert.equal(ui.nodes.get('model-save').disabled,true);
});
