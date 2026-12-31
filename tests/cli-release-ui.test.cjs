'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
function fixture(snapshot){
 class Node{
  constructor(tag){this.tag=tag;this.children=[];this.parent=null;this._text='';this.dataset={};this.attributes={};this.className='';this.disabled=false;this.open=false;this.events={};this.scrollTop=0;this.classList={contains:name=>this.className.split(' ').includes(name)};}
  set textContent(value){this._text=String(value??'');this.children=[];}get textContent(){return this._text+this.children.map(node=>node.textContent).join('');}append(...nodes){for(const node of nodes){node.parent=this;this.children.push(node);}}replaceChildren(...nodes){this.children.forEach(node=>node.parent=null);this.children=[];this._text='';this.append(...nodes);}remove(){if(this.parent)this.parent.children=this.parent.children.filter(node=>node!==this);this.parent=null;}setAttribute(key,value){this.attributes[key]=value;}addEventListener(name,fn){this.events[name]=fn;}showModal(){this.open=true;}close(){this.open=false;this.events.close?.();}
  matches(selector){return selector.split(',').some(part=>{const [tag,...classes]=part.trim().split('.');return (!tag||tag===this.tag)&&classes.every(name=>this.className.split(' ').includes(name));});}querySelectorAll(selector){return this.children.flatMap(node=>[...(node.matches(selector)?[node]:[]),...node.querySelectorAll(selector)]);}querySelector(selector){return this.querySelectorAll(selector)[0]||null;}
 }
 const calls=[],timers=new Map(),notices=[];let data=snapshot,client='codex',identity='gateway-a',id=0,timerId=0,handler=async body=>data;
 const c=vm.createContext({ClientIdentity:require('../web/features/clients/client-lifecycle.js').ClientIdentity,document:{body:new Node('body'),hidden:false,createElement:tag=>new Node(tag),addEventListener(){}},setTimeout:(fn,ms)=>{timers.set(++timerId,{fn,ms});return timerId;},clearTimeout:key=>timers.delete(key)});vm.runInContext(fs.readFileSync('web/features/chat/session-menu.js','utf8'),c);const Panel=vm.runInContext('CliConnectionsPanel',c);
 const panel=new Panel({request:async(_url,body,_signal,current)=>{assert.equal(_url,'/api/cli-connections');assert.equal(current(),true);calls.push(body===undefined?undefined:JSON.parse(JSON.stringify(body)));return handler(body);},notify:message=>notices.push(message),identity:()=>identity,currentClient:()=>client,newId:()=>`00000000-0000-4000-8000-${String(++id).padStart(12,'0')}`});
 const click=label=>{const button=panel.dialog.querySelectorAll('button').find(node=>node.textContent===label);assert.ok(button,`Missing button: ${label}`);assert.equal(button.disabled,false,`Disabled button: ${label}`);return button.onclick();};
 const select=key=>{const row=panel.dialog.querySelectorAll('.cli-release-row').find(node=>node.dataset.cliConnection===key),input=row?.querySelector('input');assert.ok(input,`Missing connection: ${key}`);assert.equal(input.disabled,false);input.checked=true;input.onchange();};
 const runTimer=async ms=>{const entry=[...timers].find(([,timer])=>timer.ms===ms);assert.ok(entry,`Missing ${ms}ms timer`);timers.delete(entry[0]);await entry[1].fn();await new Promise(setImmediate);};
 return {panel,calls,timers,notices,click,select,runTimer,setData:value=>data=value,setHandler:fn=>handler=fn,setClient:value=>client=value,setIdentity:value=>identity=value,setHidden:value=>c.document.hidden=value,settle:()=>new Promise(setImmediate),text:()=>panel.dialog?.textContent||''};
}
const connection=(key,host='local',scope='home-a',provider='codex')=>({key,sessionId:'session-'+key,provider,host,title:key,location:host,scopeKey:scope,scopeLabel:host+' · '+scope,sharedHome:true,canForce:true});
const receipt=(id,row,status,extra={})=>({id,mode:'wait',results:[{...row,status,...extra}]});
test('a replaced CLI key clears selection, reads once and never replays the write',async()=>{
 const original=connection('old'),data={connections:[original],operations:[]},ui=fixture(data);
 ui.setHandler(async body=>{
  if(!body)return data;
  data.connections=[{...original,key:'replacement'}];
  throw Object.assign(Error('stale'),{code:'cli_connection_changed'});
 });
 ui.panel.open({provider:'codex',sessionId:original.sessionId});await ui.settle();
 await ui.click('释放连接…');await ui.click('确认释放');
 assert.equal(ui.calls.length,3);assert.equal(ui.panel.confirmation,null);
 assert.equal(ui.panel.rows[0].key,'replacement');assert.equal(ui.panel.selected.size,0);
 assert.match(ui.text(),/连接已更新/);assert.doesNotMatch(ui.text(),/stale/);
});
test('an obsolete receipt cannot prevent fresh checks or release of another current key',async()=>{
 const data={connections:[connection('live')],operations:[receipt('previous',connection('old'),'detached')]},ui=fixture(data);
 let offline=true;
 ui.setHandler(async body=>{
  if(offline)throw Error('offline');
  if(!body)return data;
  throw Object.assign(Error('changed'),{code:'cli_connection_changed'});
 });
 ui.panel.open();await ui.settle();assert.match(ui.text(),/offline/);
 offline=false;await ui.panel.refresh();assert.doesNotMatch(ui.text(),/offline/);
 await ui.runTimer(5000);assert.equal(ui.timers.size,0);
 assert.match(ui.text(),/请在原客户端核对结果/);assert.doesNotMatch(ui.text(),/已更新，请重新选择/);
 ui.select('live');await ui.click('释放所选连接…');assert.equal(ui.panel.confirmation.keys[0],'live');
 assert.deepEqual(ui.calls.filter(Boolean).map(b=>b.mode),['check']);
});
test('shared selected release uses exact-key wait even when whole-scope inspection fails and leaves its sibling alone',async()=>{
 const a=connection('a'),b=connection('b'),data={connections:[a,b],operations:[]},ui=fixture(data),originalB=JSON.stringify(b);
 ui.setHandler(async body=>{if(!body)return data;if(body.mode==='scopePreview')throw Error('Whole-scope inspection failed');assert.equal(body.mode,'wait');const job=receipt(body.id,a,'detached');data.operations.push(job);data.connections=[b];return job;});
 ui.panel.open();await ui.settle();await ui.click('释放此配置全部连接…');assert.match(ui.text(),/Whole-scope inspection failed/);ui.select('a');await ui.click('释放所选连接…');assert.equal(ui.panel.confirmation?.mode,'wait');assert.equal(ui.panel.error,'');assert.match(ui.text(),/逐条等待所选 CLI 任务安全结束/);await ui.click('确认释放');
 assert.deepEqual(ui.calls.filter(Boolean),[{mode:'scopePreview',scopeKey:'home-a',all:true},{mode:'wait',id:'00000000-0000-4000-8000-000000000001',connections:['a']}]);assert.equal(JSON.stringify(b),originalB);assert.equal(ui.panel.rows.find(row=>row.key==='b').status,'connected');assert.equal(ui.panel.rows.find(row=>row.key==='a').status,'detached');
});
test('a different unresolved shared connection blocks whole-scope release while selected healthy keys remain available',async()=>{
 const a=connection('a'),b=connection('b'),data={connections:[a,b],operations:[receipt('unresolved-b',b,'unknown')]},ui=fixture(data);ui.panel.open();await ui.settle();ui.select('a');await ui.click('释放所选连接…');assert.equal(ui.panel.confirmation?.mode,'wait');ui.panel.back();
 const all=ui.panel.dialog.querySelectorAll('button').find(button=>button.textContent==='释放此配置全部连接…');assert.equal(all.disabled,true);assert.equal(ui.panel.selected.has('b'),false);assert.equal(ui.calls.filter(Boolean).length,0);
});
test('an unresolved whole-scope operation keeps every connection in that shared scope protected',async()=>{
 for(const mode of ['scopeWait','scopeForce'])for(const status of ['waiting','releasing','unknown']){
  const a=connection('a'),b=connection('b'),data={connections:[a,b],operations:[{...receipt('scope-b',b,status),mode}]},ui=fixture(data);ui.panel.open();await ui.settle();ui.select('a');assert.equal(ui.panel.dialog.querySelectorAll('button').find(button=>button.textContent==='释放所选连接…').disabled,true);assert.equal(ui.calls.filter(Boolean).length,0);ui.panel.open({provider:'codex',sessionId:a.sessionId,host:'local'});await ui.settle();assert.equal(ui.panel.dialog.querySelectorAll('button').find(button=>button.textContent==='释放连接…').disabled,true);
 }
});
test('a scope receipt superseded by a completed explicit force cannot block a healthy new connection',async()=>{
 const a=connection('a'),b=connection('b'),data={connections:[b],operations:[{...receipt('old-scope',a,'unknown',{supersededBy:'new-force'}),mode:'scopeWait'},{...receipt('new-force',a,'released'),mode:'scopeForce'}]},ui=fixture(data);ui.panel.open();await ui.settle();ui.select('b');await ui.click('释放所选连接…');assert.equal(ui.panel.confirmation.mode,'wait');assert.equal(ui.calls.filter(Boolean).length,0);
});
test('selected-session entry releases its own local key without including a sibling or same-id SSH connection',async()=>{
 const a=connection('a'),b=connection('b'),ssh={...connection('ssh','ssh:server','remote-home'),sessionId:a.sessionId},data={connections:[a,b,ssh],operations:[]},ui=fixture(data);ui.setHandler(async body=>!body?data:receipt(body.id,a,'released'));ui.panel.open({provider:'codex',sessionId:a.sessionId,host:'local'});await ui.settle();await ui.click('释放连接…');await ui.click('确认释放');assert.deepEqual(ui.calls.filter(Boolean).map(body=>({mode:body.mode,connections:body.connections})),[{mode:'wait',connections:['a']}]);
});
test('detached receipts receive at most four visible read-only checks with backoff across panel reopening',async()=>{
 const row=connection('a'),data={connections:[],operations:[receipt('release-a',row,'detached')]},ui=fixture(data);ui.setHandler(async body=>{if(!body)return data;assert.equal(body.mode,'check');const job={...receipt(body.id,row,'detached'),mode:'check'};data.operations.push(job);return job;});
 ui.panel.open();await ui.settle();assert.equal(ui.calls.filter(Boolean).length,0);
 for(const delay of [5000,10000,20000,30000]){await ui.runTimer(delay);assert.equal(ui.panel.rows[0].status,'detached');}
 assert.equal(ui.calls.filter(body=>body?.mode==='check').length,4);assert.equal(ui.timers.size,0);ui.panel.close();ui.panel.open();await ui.settle();assert.equal(ui.timers.size,0);assert.equal(ui.calls.filter(Boolean).length,4);await ui.click('核对结果');assert.equal(ui.calls.filter(body=>body?.mode==='check').length,5);
});
test('read-only verification becomes released without replay and terminal or uncertain checks stop automatic attempts',async()=>{
 for(const status of ['released','failed','unknown']){
  const row=connection('a'),data={connections:[],operations:[receipt('release-a',row,'detached')]},ui=fixture(data);ui.setHandler(async body=>{if(!body)return data;const job={...receipt(body.id,row,status),mode:'check'};data.operations.push(job);return job;});ui.panel.open();await ui.settle();await ui.runTimer(5000);
  assert.deepEqual(ui.calls.filter(Boolean).map(body=>body.mode),['check']);assert.equal(ui.timers.size,0);if(status==='released')assert.equal(ui.panel.rows.length,0);else{assert.equal(ui.panel.rows[0].status,'detached');assert.ok(ui.text().includes('核对结果'));}
 }
});
test('an in-progress check is only observed and a native release delayed beyond one minute still converges',async()=>{
 const row=connection('a'),data={connections:[],operations:[receipt('release-a',row,'detached')]},ui=fixture(data);let checks=0;ui.setHandler(async body=>{if(!body)return data;assert.equal(body.mode,'check');const job={...receipt(body.id,row,++checks===1?'waiting':checks===4?'released':'detached'),mode:'check'};data.operations.push(job);return job;});ui.panel.open();await ui.settle();await ui.runTimer(5000);assert.equal(checks,1);assert.equal(ui.panel.rows[0].checking,true);await ui.runTimer(5000);assert.equal(checks,1);data.operations.at(-1).results[0].status='detached';await ui.runTimer(5000);
 for(const delay of [10000,20000,30000])await ui.runTimer(delay);assert.equal(checks,4);assert.equal(ui.panel.rows.length,0);assert.equal(ui.timers.size,0);assert.deepEqual(ui.calls.filter(Boolean).map(body=>body.mode),['check','check','check','check']);
});
test('automatic checks preserve an unrelated selection and never follow it into a user confirmation',async()=>{
 const a=connection('a'),b=connection('b'),data={connections:[b],operations:[receipt('release-a',a,'detached')]},ui=fixture(data);ui.setHandler(async body=>{if(!body)return data;const job={...receipt(body.id,a,'detached'),mode:'check'};data.operations.push(job);return job;});ui.panel.open();await ui.settle();ui.select('b');await ui.runTimer(5000);assert.equal(ui.panel.selected.has('b'),true);await ui.click('释放所选连接…');assert.equal(ui.panel.confirmation.mode,'wait');assert.equal(ui.timers.size,0);assert.deepEqual(ui.calls.filter(Boolean).map(body=>body.mode),['check']);
});
test('automatic checks stop at close, hidden view or changed identity and late results do not enter a new panel',async()=>{
 for(const change of ['close','gateway','agent','hidden']){
  const row=connection('a'),data={connections:[],operations:[receipt('release-a',row,'detached')]},ui=fixture(data);ui.panel.open();await ui.settle();if(change==='close'){ui.panel.close();assert.equal(ui.timers.size,0);continue;}if(change==='gateway')ui.setIdentity('gateway-b');else if(change==='agent')ui.setClient('claude');else ui.setHidden(true);
  await ui.runTimer(5000);assert.equal(ui.calls.filter(Boolean).length,0);assert.equal(ui.timers.size,0);
 }
 for(const change of ['close','gateway','agent']){
  const row=connection('a'),data={connections:[],operations:[receipt('release-a',row,'detached')]},ui=fixture(data);let finish;ui.setHandler(async body=>!body?data:new Promise(resolve=>finish=resolve));ui.panel.open();await ui.settle();const checking=ui.runTimer(5000);assert.equal(typeof finish,'function');ui.panel.close();if(change==='gateway')ui.setIdentity('gateway-b');if(change==='agent')ui.setClient('claude');ui.setData({connections:[],operations:[]});ui.setHandler(async()=>({connections:[],operations:[]}));ui.panel.open();await ui.settle();finish({...receipt('old-check',row,'released'),mode:'check'});await checking;assert.equal(ui.panel.rows.length,0);assert.equal(ui.panel.data.operations.length,0);assert.equal(ui.timers.size,0);
 }
});
test('a late close event from the dismissed dialog cannot cancel the new panel verification timer',async()=>{
 const row=connection('a'),ui=fixture({connections:[],operations:[receipt('release-a',row,'detached')]});ui.panel.open();await ui.settle();const old=ui.panel.dialog;ui.panel.open();await ui.settle();old.events.close();assert.equal(ui.timers.size,1);assert.ok(ui.panel.dialog?.open);ui.panel.close();assert.equal(ui.timers.size,0);
});
test('CLI panel filters the current Agent and groups actual host/home without guessing missing configuration',async()=>{
 const rows=[connection('a'),connection('b'),connection('other-home','local','home-b'),connection('remote','ssh:server','home-a'),connection('wsl','wsl:ubuntu','home-a')];
 const claude=(key,configurationKey)=>({key,sessionId:key,provider:'claude',host:'local',title:key,location:'same visible location',...(configurationKey?{configurationKey,configurationLabel:'Claude · '+configurationKey}:{})});rows.push(claude('c1','profile-a'),claude('c2','profile-a'),claude('c3','profile-b'),claude('unknown-1'),claude('unknown-2'));
 const ui=fixture({connections:rows,operations:[]});ui.panel.open();await ui.settle();assert.equal(ui.panel.rows.length,5);assert.equal(ui.panel.groups.length,4);assert.deepEqual(Array.from(ui.panel.groups.find(group=>group.scopeKey==='home-a'&&group.runtime==='local').rows,row=>row.key),['a','b']);
 ui.setClient('claude');ui.panel.open();await ui.settle();assert.equal(ui.panel.groups.length,4);assert.deepEqual(Array.from(ui.panel.groups.find(group=>group.kind==='configuration'&&group.label==='Claude · profile-a').rows,row=>row.key),['c1','c2']);assert.equal(ui.panel.groups.filter(group=>group.kind==='connection').length,2);assert.equal(ui.panel.groups.some(group=>group.kind==='shared'),false);
});
test('latest CLI status appears once per connection while all historical and unresolved receipts stay available',async()=>{
 const row=connection('current'),unknown=connection('missing'),old=connection('old');const operations=Array.from({length:40},(_,i)=>receipt('old-'+i,row,'failed'));operations.push(receipt('latest',row,'waiting',{canCancel:true}),receipt('unknown',unknown,'unknown'),receipt('finished',old,'released'));
 const ui=fixture({connections:[row],operations});ui.panel.open();await ui.settle();assert.equal(ui.panel.rows.length,2);assert.equal(ui.panel.rows.find(item=>item.key==='current').status,'waiting');assert.equal(ui.panel.rows.find(item=>item.key==='missing').status,'unknown');assert.equal(ui.panel.dialog.querySelectorAll('.cli-release-row').length,2);const history=ui.panel.dialog.querySelector('details.cli-release-history');assert.equal(history.open,false);assert.equal(history.querySelectorAll('p').length,0);history.open=true;history.events.toggle();assert.equal(history.querySelectorAll('p').length,43);assert.ok(ui.text().includes('old-0'));
 await ui.panel.refresh();assert.equal(ui.panel.dialog.querySelector('details.cli-release-history').open,true);const unknownLine=ui.panel.dialog.querySelectorAll('.cli-release-row').find(node=>node.dataset.cliConnection==='missing');assert.deepEqual(unknownLine.querySelectorAll('button').map(button=>button.textContent),['核对结果']);
});
test('shared-home all release previews and confirms only the returned exact keys and generation then cancels the same job',async()=>{
 const rows=[connection('a'),connection('b'),connection('foreign','ssh:server','ssh-home')],data={connections:rows,operations:[]},ui=fixture(data);ui.setHandler(async body=>{
  if(!body)return data;if(body.mode==='scopePreview')return {scopeKey:'home-a',scopeLabel:'Local · /fixture/.codex',canRelease:true,canForce:true,generation:'preview-binding',connections:['a','b'],impact:[{sessionId:'session-a'},{sessionId:'session-b'},{sessionId:'unlisted-known'}]};
  if(body.mode==='scopeCancel'){data.operations[0].results.forEach(row=>Object.assign(row,{status:'cancelled',canCancel:false}));return data.operations[0];}
  const job={...body,results:rows.slice(0,2).map(row=>({...row,status:'waiting',canCancel:true}))};data.operations=[job];return job;
 });ui.panel.open();await ui.settle();await ui.panel.previewRelease(ui.panel.groups.find(group=>group.scopeKey==='home-a'),['a','b'],true);assert.deepEqual(ui.calls[1],{mode:'scopePreview',scopeKey:'home-a',all:true});assert.ok(ui.text().includes('unlisted-known'));assert.equal(ui.calls.some(body=>body?.mode==='scopeWait'),false);await ui.panel.confirm();const body=ui.calls.find(body=>body?.mode==='scopeWait');assert.deepEqual(body,{mode:'scopeWait',id:'00000000-0000-4000-8000-000000000001',scopeKey:'home-a',connections:['a','b'],generation:'preview-binding'});
 const cancel=ui.panel.dialog.querySelectorAll('button').find(button=>button.textContent==='取消此范围等待');assert.ok(cancel);await cancel.onclick();assert.deepEqual(ui.calls.find(body=>body?.mode==='scopeCancel'),{mode:'scopeCancel',id:body.id});assert.equal(ui.panel.rows.find(row=>row.key==='a').status,'cancelled');assert.equal(ui.panel.selectable(ui.panel.rows[0],ui.panel.groups[0]),true);
});
test('fresh shared force is a separate explicit intent and never replays the old unknown receipt',async()=>{
 const row=connection('a'),data={connections:[row],operations:[receipt('old-unknown',row,'unknown')]},ui=fixture(data);ui.setHandler(async body=>!body?data:body.mode==='scopePreview'?{scopeKey:'home-a',scopeLabel:'Local home',generation:'force-binding',connections:['a'],impact:[{sessionId:'a'},{sessionId:'other'}],canRelease:false,canForce:true}:{...body,results:[{...row,status:'unknown',notice:'New force result unconfirmed'}]});
 ui.panel.open();await ui.settle();assert.equal(ui.panel.selected.size,0);await ui.panel.previewRelease(ui.panel.groups[0],['a'],true,true);assert.ok(ui.text().includes('未列出的会话'));ui.panel.back();assert.equal(ui.calls.some(body=>body?.mode==='scopeForce'),false);await ui.panel.previewRelease(ui.panel.groups[0],['a'],true,true);await ui.panel.confirm();const body=ui.calls.find(body=>body?.mode==='scopeForce');assert.equal(body.generation,'force-binding');assert.notEqual(body.id,'old-unknown');assert.equal(data.operations[0].id,'old-unknown');assert.equal(data.operations[0].results[0].status,'unknown');
});
test('Claude configuration metadata groups ordinary exact-key releases without masquerading as shared scope or force',async()=>{
 const row=key=>({key,provider:'claude',sessionId:key,host:'local',title:key,configurationKey:key==='other'?'other-profile':'same-profile',configurationLabel:key==='other'?'Other Claude home':'Current Claude home',canForce:true});const rows=['a','b','other'].map(row),ui=fixture({connections:rows,operations:[]});ui.setClient('claude');ui.setHandler(async body=>!body?{connections:rows,operations:[]}:body.mode==='forcePreview'?{canForce:true,generation:'process-binding',scopeLabel:'Current Claude home',impact:[{sessionId:'a'}]}:{...body,results:body.connections.map(key=>({...row(key),status:'released'}))});
 ui.panel.open();await ui.settle();const group=ui.panel.groups.find(group=>group.label==='Current Claude home');await ui.panel.previewRelease(group,['a','b'],true);assert.equal(ui.calls.length,1);await ui.panel.confirm();assert.deepEqual(ui.calls[1],{mode:'wait',id:'00000000-0000-4000-8000-000000000001',connections:['a','b']});assert.equal(ui.calls.some(body=>body?.mode?.startsWith('scope')),false);await ui.panel.previewForce(ui.panel.rows.find(row=>row.key==='a'));await ui.panel.confirm();const force=ui.calls.find(body=>body?.mode==='force');assert.deepEqual(force.connections,['a']);assert.equal(force.generation,'process-binding');
});
test('CLI confirmation Back and Close remain available during writes and stale Agent or gateway responses are ignored',async()=>{
 const row=connection('a'),data={connections:[row],operations:[]},ui=fixture(data);let finish;
 ui.setHandler(async body=>!body?data:body.mode==='scopePreview'?{scopeKey:'home-a',scopeLabel:'Home',generation:'binding',canRelease:true,connections:['a'],impact:[{sessionId:'a'}]}:new Promise(resolve=>finish=resolve));ui.panel.open();await ui.settle();await ui.panel.previewRelease(ui.panel.groups[0],['a']);const writing=ui.panel.confirm();assert.equal(ui.panel.dialog.querySelectorAll('button').find(button=>button.dataset.cliClose).disabled,false);const back=ui.panel.dialog.querySelectorAll('button').find(button=>button.textContent==='返回连接列表');assert.equal(back.disabled,false);back.onclick();assert.equal(ui.panel.confirmation,null);ui.panel.close();ui.setClient('claude');ui.panel.open();await ui.settle();finish({id:'old',results:[{...row,status:'released'}]});await writing;assert.equal(ui.panel.provider,'claude');assert.equal(ui.panel.rows.length,0);
 const guarded=fixture(data);guarded.panel.open();await guarded.settle();guarded.setIdentity('gateway-b');const count=guarded.calls.length;await guarded.panel.submitLegacy('check',['a']);assert.equal(guarded.calls.length,count);
});
test('independent client and selected-session views cannot include another home or same-id SSH connection',async()=>{
 const id='codex:'+ 'a'.repeat(32),rows=[connection('local'),connection('independent',id,'independent-home'),{...connection('ssh','ssh:server','ssh-home'),sessionId:'session-local'}],ui=fixture({connections:rows,operations:[]});ui.setClient(id);ui.panel.open();await ui.settle();assert.deepEqual(Array.from(ui.panel.rows,row=>row.key),['independent']);ui.setClient('codex');ui.panel.open({provider:'codex',sessionId:'session-local',host:'local'});await ui.settle();assert.deepEqual(Array.from(ui.panel.rows,row=>row.key),['local']);
});
test('failed scope cancellation and malformed preview never imply native release or cancellation',async()=>{
 const row=connection('a'),job={id:'waiting-job',mode:'scopeWait',results:[{...row,status:'waiting',canCancel:true}]},data={connections:[row],operations:[job]},ui=fixture(data);ui.setHandler(async body=>!body?data:body.mode==='scopeCancel'?Promise.reject(Error('Cancellation was not accepted')):{scopeKey:'home-a',scopeLabel:'Home',canRelease:true,connections:['a'],impact:[{sessionId:'a'}]});
 ui.panel.open();await ui.settle();const cancel=ui.panel.dialog.querySelectorAll('button').find(button=>button.textContent==='取消此范围等待');await cancel.onclick();assert.match(ui.text(),/Cancellation was not accepted/);assert.equal(ui.panel.rows[0].status,'waiting');await ui.panel.previewRelease(ui.panel.groups[0],['a'],true);assert.equal(ui.panel.confirmation,null);assert.equal(ui.calls.some(body=>body?.mode==='scopeWait'),false);
});
test('old read-only checks cannot regress a released control or overwrite a newer connection generation',async()=>{
 const old=connection('old-key'),current={...connection('new-key'),sessionId:old.sessionId};
 const operations=[receipt('old-operation',old,'unknown'),receipt('new-release',old,'released'),{...receipt('late-check',old,'unknown',{operationId:'old-operation'}),mode:'check',updatedAt:999999}];
 const ui=fixture({connections:[current],operations});ui.panel.open();await ui.settle();assert.deepEqual(Array.from(ui.panel.rows,row=>[row.key,row.status]),[['new-key','connected']]);const history=ui.panel.dialog.querySelector('details.cli-release-history');history.open=true;history.events.toggle();assert.equal(history.querySelectorAll('p').length,3);assert.match(history.textContent,/late-check/);assert.match(history.textContent,/结果待核对/);
});
test('failed or pending read-only checks preserve the unresolved write and offer no resend',async()=>{
 const row=connection('a'),operations=[receipt('unconfirmed-write',row,'unknown'),{...receipt('check',row,'waiting'),mode:'check'}],ui=fixture({connections:[row],operations});ui.panel.open();await ui.settle();assert.equal(ui.panel.rows[0].status,'unknown');assert.equal(ui.panel.rows[0].checking,true);assert.equal(ui.panel.dialog.querySelectorAll('.cli-release-row')[0].querySelectorAll('button')[0].disabled,true);
 operations[1].results[0].status='failed';await ui.panel.refresh();assert.equal(ui.panel.rows[0].status,'unknown');assert.equal(ui.panel.rows[0].checking,false);assert.equal(ui.panel.dialog.querySelectorAll('.cli-release-row')[0].querySelectorAll('button')[0].textContent,'核对结果');assert.equal(ui.panel.selected.size,0);assert.equal(ui.panel.status({...operations[1].results[0],job:operations[1]}),'核验未完成');
});
