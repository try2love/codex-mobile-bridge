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
    window:{BridgeClipboard:{copy(){}}},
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
