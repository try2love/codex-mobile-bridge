'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const source=file=>fs.readFileSync('web/'+file,'utf8');
test('generated images stay in the conversation when process rows are hidden',()=>{
 const ctx=vm.createContext({window:{}});
 for(const name of ['activity','timeline'])vm.runInContext(source('features/chat/'+name+'.js'),ctx);
 const {Type,isProcess}=vm.runInContext('({Type:ChatTimeline,isProcess:chatTurnProcessRow})',ctx);
 const view=Object.assign(Object.create(Type.prototype),{showProcess:false,showToolImages:true});
 const row={kind:'imageGeneration',role:'activity',attachments:[{type:'toolImage',desktopId:'image'}]};
 assert.equal(isProcess(row),false);
 assert.equal(view.rowVisible(row),true);
 assert.equal(view.rowVisible({kind:'imageGeneration',role:'activity'}),false);
 view.showToolImages=false;
 assert.equal(view.rowVisible(row),false);
});
test('ordinary chat uses the bounded native timeline and the shared flat renderer',async()=>{
 const ctx=vm.createContext({window:{},AbortController,URLSearchParams,clearTimeout,setTimeout,BridgeI18n:{t:s=>s}});
 for(const name of ['activity','timeline'])vm.runInContext(source('features/chat/'+name+'.js'),ctx);
 const Type=vm.runInContext('ChatTimeline',ctx),reads=[];
 const view=Object.assign(Object.create(Type.prototype),{abort:new AbortController(),sequence:-1,older:{},
  read:async(action,params)=>{reads.push({action,params});return {rows:[],meta:{},hasMore:false};},apply(){},updates(){}});
 await view.start();assert.equal(reads[0].action,'timeline');assert.equal(reads[0].params.limit,20);
 assert.doesNotMatch(source('features/chat/timeline.js'),/this\.url\('process'\)|projection:'conversation'|renderChatProcessPage\b/);
});
test('desktop details and history use native rows and a separate unfolded cache generation',async()=>{
 const ctx=vm.createContext({window:{},URLSearchParams});vm.runInContext(source('features/clients/desktop-sessions.js'),ctx);
 const Type=vm.runInContext('DesktopSessionsView',ctx),requests=[];
 const view=Object.assign(Object.create(Type.prototype),{readEpoch:1,providerReadEpochs:new Map(),readTasks:new Map(),
  path:(action,sid)=>'/'+action+'?sessionId='+sid,request:async url=>{requests.push(url);return {};}});
 await view.sharedRead('zcode','detail','sess_new');assert.equal(requests[0],'/detail?sessionId=sess_new');
 const text=source('features/clients/desktop-sessions.js');assert.doesNotMatch(text,/historyMode:'conversation'|renderChatProcessPage\b|conversation-recent-v1/);
 assert.match(text,/timeline-recent-v1/);
});
test('message synchronization keeps direct chronological siblings and does not invent grouping',()=>{
 const text=source('features/chat/activity.js');assert.doesNotMatch(text,/function (?:groupChatTasks|groupChatActivities|renderChatProcessPage)\(/);
 const container={children:[],get firstChild(){return this.children[0]||null;},insertBefore(node,next){node.remove();const i=this.children.indexOf(next);this.children.splice(i<0?this.children.length:i,0,node);node.parentElement=this;}};
 const row=(key,role)=>({tagName:'ARTICLE',dataset:{key},hidden:false,parentElement:null,__chatMessage:{role,turnId:'same',turnStatus:'inProgress'},
  querySelector(){return null;},remove(){const p=this.parentElement;if(p){p.children.splice(p.children.indexOf(this),1);this.parentElement=null;}},
  get nextSibling(){const p=this.parentElement;return p?.children[p.children.indexOf(this)+1]||null;}});
 const nodes=[row('user','user'),row('reason','reasoning'),row('tool-a','activity'),row('progress','assistant'),row('tool-b','activity'),row('final','assistant')];
 const ctx=vm.createContext({window:{},document:{createElement(){throw Error('must not create group wrappers');}},container,nodes});vm.runInContext(text,ctx);
 vm.runInContext('syncChatMessageNodes(container,nodes)',ctx);assert.deepEqual(container.children,nodes);
 for(const node of nodes)node.__chatMessage.turnStatus='completed';
 vm.runInContext('syncChatMessageNodes(container,nodes)',ctx);assert.deepEqual(container.children,nodes);
});

test('closed details skip body scroll queries while open details retain scroll offsets across restore',()=>{
 const ctx=vm.createContext({window:{},BridgeI18n:{t:s=>s}});
 vm.runInContext(source('features/chat/activity.js'),ctx);
 let queries=0,topReads=0;
 const closed={tagName:'DETAILS',open:false,querySelector(){queries++;return null;},querySelectorAll(){queries++;return [];}};
 const capturedClosed=ctx.captureChatActivityState(closed);
 assert.equal(capturedClosed?.open,false);assert.equal(Object.keys(capturedClosed).length,1);
 assert.equal(queries,0);
 ctx.restoreChatActivityState(closed,{open:false});
 assert.equal(queries,0);
 const body={_top:0,_left:0,get scrollTop(){topReads++;return this._top;},set scrollTop(v){this._top=v;},get scrollLeft(){return this._left;},set scrollLeft(v){this._left=v;}};
 body._top=42;
 const opened={tagName:'DETAILS',open:true,querySelector:sel=>sel==='.activity-body'?body:null,querySelectorAll:()=>[]};
 const state=ctx.captureChatActivityState(opened);
 assert.equal(topReads,1);
 assert.equal(state.open,true);assert.equal(state.top,42);
 body._top=0;opened.open=false;
 ctx.restoreChatActivityState(opened,state);
 assert.equal(opened.open,true);assert.equal(body._top,42);
});

test('captureChatScrollAnchor ignores sticky locators and collapsed trailing groups during binary search',()=>{
 const ctx=vm.createContext({window:{},BridgeI18n:{t:s=>s}});
 vm.runInContext(source('features/chat/activity.js'),ctx);
 const viewport={scrollTop:1000,getBoundingClientRect:()=>({top:0,bottom:600})};
 const makeNode=(key,{top,bottom,classes=[],hidden=false}={})=>({
  hidden,dataset:{key},
  classList:{contains:cls=>classes.includes(cls)},
  getBoundingClientRect:()=>({top,bottom}),
 });
 const children=[];
 for(let i=0;i<10;i++)children.push(makeNode('row-'+i,{top:-1000+i*100,bottom:-900+i*100}));
 // Sticky locator pinned at viewport top=0 would trick naive binary search.
 children.push(makeNode('turn-completion:t1',{top:0,bottom:32,classes:['chat-turn-completion','chat-turn-locator']}));
 children.push(makeNode('row-10',{top:-40,bottom:80}));
 for(let i=11;i<22;i++)children.push(makeNode('row-'+i,{top:80+(i-11)*100,bottom:180+(i-11)*100}));
 children.push(makeNode('process-group:collapsed',{top:0,bottom:0,classes:['chat-process-group','chat-process-collapsed']}));
 const anchor=ctx.captureChatScrollAnchor(viewport,{children});
 assert.equal(anchor?.key,'row-10');
 assert.equal(anchor?.offset,-40);
 // Subpixel delta <= 0.5 px must not write scrollTop; collapsed ancestor must fail restore.
 let writes=0;
 const trackedViewport={_st:1000,get scrollTop(){return this._st;},set scrollTop(v){writes++;this._st=v;},getBoundingClientRect:()=>({top:0})};
 const ok=ctx.restoreChatScrollAnchor(trackedViewport,{hidden:false,closest:()=>null,getBoundingClientRect:()=>({top:-40.3})},anchor);
 assert.equal(ok,true);assert.equal(writes,0);
 assert.equal(ctx.restoreChatScrollAnchor(trackedViewport,{hidden:false,closest:()=>({})},anchor),false);
});

test('wide process groups preserve body scroll offset only when custom processHeight > 0',()=>{
 let customHeight=0,topReads=0;
 const ctx=vm.createContext({
  window:{BridgeChatCustomization:{preferences:()=>({processHeight:customHeight})}},
  BridgeI18n:{t:s=>s},
 });
 vm.runInContext(source('features/chat/activity.js'),ctx);
 const body={_top:55,_left:0,children:[],get scrollTop(){topReads++;return this._top;},set scrollTop(v){this._top=v;},get scrollLeft(){return this._left;},set scrollLeft(v){this._left=v;}};
 const wideGroup={__body:body,__compact:false,classList:{contains:()=>false}};
 assert.equal(ctx.captureChatActivityState(wideGroup),null,'default wide group skips scrollTop layout read');
 assert.equal(topReads,0);
 customHeight=35;
 const captured=ctx.captureChatActivityState(wideGroup);
 assert.equal(topReads,1);
 assert.equal(captured?.groupTop,55);
 body._top=0;
 ctx.restoreChatActivityState(wideGroup,captured);
 assert.equal(body._top,55);
});
