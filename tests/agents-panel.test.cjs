'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');

function fixture(){
  class Node {
    constructor(tag='div'){this.tagName=tag.toUpperCase();this.children=[];this.parentElement=null;this.dataset={};this.attributes={};this.className='';this.hidden=false;this.disabled=false;this.style={};this._text='';this.scrollTop=0;this.scrollHeight=100;this.clientHeight=100;}
    get textContent(){return this._text+this.children.map(n=>n.textContent).join('');}
    set textContent(v){this._text=String(v??'');this.children=[];}
    append(...nodes){for(const n of nodes){n.parentElement=this;this.children.push(n);}}
    replaceChildren(...nodes){this.children=[];this._text='';this.append(...nodes);}
    setAttribute(k,v){this.attributes[k]=String(v);}
    getAttribute(k){return this.attributes[k];}
    click(){return this.onclick?.();}
    querySelectorAll(pred){const out=[];const walk=n=>{if(pred(n))out.push(n);for(const c of n.children||[])walk(c);};walk(this);return out;}
  }
  const i18n=require('../web/shared/i18n.js');
  const {ClientIdentity}=require('../web/features/clients/client-lifecycle.js');
  const floating=[];
  class FloatingPanel {
    constructor(opts){Object.assign(this,opts);this.destroyed=false;floating.push(this);}
    destroy(){this.destroyed=true;}
  }
  const requests=[],notices=[],stops=[];
  let handler=async()=>({tasks:[]});
  const workbench={
    node(tag,cls='',text){const n=new Node(tag);n.className=cls;if(text!==undefined)n.textContent=text;return n;},
    button(label,fn){const b=new Node('button');b.textContent=label;b.onclick=fn;return b;},
    raw(node){node.dataset.raw='1';return node;},
    isVisible:()=>true,
    request:async(url,body,signal)=>{requests.push({url,body});return handler(url,body,signal);},
    notify:text=>notices.push(text),
    stopTask:async(session,taskId)=>{stops.push({session,taskId});return {status:'accepted'};},
  };
  const context=vm.createContext({
    window:{BridgeClipboard:{copy(){}},BridgeProcessIcons:{create:()=>new Node('svg'),agentSymbol:()=>new Node('svg')}},
    BridgeI18n:i18n,ClientIdentity,FloatingPanel,AbortController,URLSearchParams,
    renderMarkdown:(el,text)=>{el.textContent=text;},
  });
  vm.runInContext(fs.readFileSync('web/features/workspace/agents-panel.js','utf8'),context);
  const AgentsPanel=vm.runInContext('AgentsPanel',context);
  return {AgentsPanel,workbench,tab:{body:new Node('div')},floating,requests,notices,stops,i18n,setHandler:fn=>handler=fn};
}

test('AgentsPanel marks task titles raw, expands swarm board & background task detail, and preserves stop button',async()=>{
  const ui=fixture();
  ui.setHandler(async url=>{
    if(url.includes('id=swarm%3Aboard')){
      return {
        task:{id:'swarm:board',kind:'swarm',title:'Phase 2 Swarm',status:'running'},
        detail:{kind:'swarm',truncated:true,entries:[{seq:101,agent:'coordinator',time:'2026-12-03',text:'Assigned fix-frontend'}]},
      };
    }
    if(url.includes('id=bg-1')){
      return {
        task:{id:'bg-1',kind:'background',title:'关闭',status:'running'},
        detail:{kind:'background',truncated:false,text:'line 1\nline 2'},
      };
    }
    return {
      tasks:[
        {id:'swarm:board',kind:'swarm',title:'Phase 2 Swarm',status:'running',cancellable:false,expandable:true},
        {id:'bg-1',kind:'background',title:'关闭',status:'running',cancellable:true,expandable:true},
      ],
    };
  });
  ui.i18n.setLanguage('en');
  try{
    const panel=new ui.AgentsPanel(ui.workbench,{provider:'antigravity',id:'agy-app:1',host:'local'},ui.tab);
    await new Promise(setImmediate);
    const titles=panel.list.querySelectorAll(n=>n.tagName==='STRONG');
    assert.equal(titles.length,2);
    assert.equal(titles[1].textContent,'关闭','raw task title must not be translated');
    assert.equal(titles[1].dataset.raw,'1');
    const triggers=panel.list.querySelectorAll(n=>n.className==='wb-task-trigger');
    assert.equal(triggers.length,2);
    triggers[0].click();
    await new Promise(setImmediate);
    assert.equal(ui.floating.length,1);
    assert.match(ui.requests.at(-1).url,/\/api\/desktop-sessions\/antigravity\/tasks\?id=swarm%3Aboard&sessionId=agy-app%3A1$/);
    assert.match(panel.detail.textContent,/#101 · coordinator/);
    assert.match(panel.detail.textContent,/Assigned fix-frontend/);
    assert.match(panel.detail.textContent,/Output is long/);
    triggers[1].click();
    await new Promise(setImmediate);
    assert.equal(ui.floating.length,2);
    const logNode=panel.detail.querySelectorAll(n=>n.className==='wb-task-log')[0];
    assert.equal(logNode.textContent,'line 1\nline 2');
    const stopBtn=panel.list.querySelectorAll(n=>n.tagName==='BUTTON'&&n.className!=='wb-task-trigger')[0];
    await stopBtn.click();
    assert.deepEqual(ui.stops,[{session:{provider:'antigravity',id:'agy-app:1',host:'local'},taskId:'bg-1'}]);
  }finally{
    ui.i18n.setLanguage('zh');
  }
});

test('AgentsPanel renders task subtitles, swarm plan.json overview alongside entries, and formatted timestamps',async()=>{
  const ui=fixture();
  ui.setHandler(async url=>{
    if(url.includes('id=swarm%3Aboard')){
      return {
        task:{id:'swarm:board',kind:'swarm',title:'AGY 2.38 Swarm',status:'running',subtitle:'3 名成员 · 2 条留言'},
        detail:{
          kind:'swarm',
          truncated:false,
          text:'### AGY 2.38 Swarm\nAdapt 2.38 features.\n\n**工作分组**\n- **Perf**：Read latency (perf-store)',
          entries:[{seq:1,agent:'coordinator',kind:'brief',time:'2026-12-06 06:41:57',text:'Start audit'}],
        },
      };
    }
    if(url.includes('id=sub-1')){
      return {
        task:{id:'sub-1',kind:'subagent',title:'agy238-features',status:'running',subtitle:'worker · gemini-4-hydrogen-high · 27 步'},
        detail:{
          kind:'subagent',
          truncated:false,
          text:'Swarm 成员：@agy238-features (worker · gemini-4-hydrogen-high)\nAudit 2.38',
          entries:[{id:'step-1',role:'assistant',title:'回复',text:'Done check',timestamp:1796568000000}],
        },
      };
    }
    return {
      tasks:[
        {id:'swarm:board',kind:'swarm',title:'AGY 2.38 Swarm',status:'running',cancellable:false,expandable:true,subtitle:'3 名成员 · 2 条留言'},
        {id:'sub-1',kind:'subagent',title:'agy238-features',status:'running',cancellable:true,expandable:true,subtitle:'worker · gemini-4-hydrogen-high · 27 步'},
      ],
    };
  });
  const panel=new ui.AgentsPanel(ui.workbench,{provider:'antigravity',id:'agy-app:1',host:'local'},ui.tab);
  await new Promise(setImmediate);
  const subtitles=panel.list.querySelectorAll(n=>n.className==='wb-task-subtitle');
  assert.equal(subtitles.length,2);
  assert.equal(subtitles[0].textContent,'3 名成员 · 2 条留言');
  assert.equal(subtitles[0].dataset.raw,'1');

  const triggers=panel.list.querySelectorAll(n=>n.className==='wb-task-trigger');
  triggers[0].click();
  await new Promise(setImmediate);
  const overview=panel.detail.querySelectorAll(n=>n.className==='wb-task-overview');
  assert.equal(overview.length,1);
  assert.match(overview[0].textContent,/AGY 2\.38 Swarm/);
  assert.match(overview[0].textContent,/工作分组/);
  assert.match(panel.detail.textContent,/#1 · coordinator · brief · 2026-12-06 06:41:57/);
  assert.match(panel.detail.textContent,/Start audit/);

  triggers[1].click();
  await new Promise(setImmediate);
  assert.match(panel.detail.textContent,/Swarm 成员：@agy238-features/);
  assert.match(panel.detail.textContent,/Done check/);
  assert.doesNotMatch(panel.detail.textContent,/1796568000000/);
});
