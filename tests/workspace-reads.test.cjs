'use strict';
const test=require('node:test'), assert=require('node:assert/strict'), vm=require('node:vm'), fs=require('node:fs');
const context=vm.createContext({AbortController,window:{}});
vm.runInContext(fs.readFileSync('web/features/workspace/workbench.js','utf8'),context);
const Workbench=vm.runInContext('Workbench',context);
function fixture(){
  const calls=[],session={key:'provider|local|root',cwd:'/here',files:[]};
  const wb=Object.assign(Object.create(Workbench.prototype),{current:session,paint(){},request(url,body,signal){
    assert.equal(body,undefined);
    return new Promise((resolve,reject)=>calls.push({url,signal,resolve,reject}));
  }});
  return {wb,calls,session,reads:wb.reads};
}
test('identical workspace reads share transport but cancellation belongs to the subscriber',async()=>{
  const {reads,calls,session}=fixture(),one=new AbortController(),two=new AbortController();
  const a=reads.read(session,'/workspace/git-status',one.signal),b=reads.read(session,'/workspace/git-status',two.signal);
  one.abort();
  await assert.rejects(a,{name:'AbortError'});
  assert.equal(calls.length,1);
  assert.equal(calls[0].signal.aborted,false);
  calls[0].resolve('status');assert.equal(await b,'status');
  const c=reads.read(session,'/workspace/git-status');
  assert.equal(calls.length,2);
  calls[1].reject(Error('unavailable'));await assert.rejects(c,/unavailable/);
  assert.equal(reads.pending.size,0);
});
test('a same-event view replacement takes the outstanding read, leaving the last view cancels it',async()=>{
  const {reads,calls,session}=fixture(),a=new AbortController(),b=new AbortController();
  const first=reads.read(session,'/workspace?path=A',a.signal);a.abort();
  const next=reads.read(session,'/workspace?path=A',b.signal);
  await assert.rejects(first,{name:'AbortError'});
  assert.equal(calls.length,1);
  assert.equal(calls[0].signal.aborted,false);
  b.abort();await assert.rejects(next,{name:'AbortError'});
  assert.equal(calls[0].signal.aborted,true);assert.equal(reads.pending.size,0);
  calls[0].resolve('late');
  await assert.rejects(reads.read(session,'/workspace?path=A',a.signal),{name:'AbortError'});
  assert.equal(calls.length,1);
});
test('targets, parameters and authority changes cannot exchange cached or late data',async()=>{
  const {wb,reads,calls,session}=fixture(),remote={...session,key:'provider|ssh|root'};
  wb.bindWorkspace('/here','one','site');
  const local=reads.read(session,'/workspace?sort=size-asc'),other=reads.read(remote,'/workspace?sort=size-asc'),
    sorted=reads.read(session,'/workspace?sort=size-desc');
  assert.equal(calls.length,3);
  reads.remember(session,'list','folder',{path:'local'});
  assert.equal(reads.recent(remote,'folder',1000),undefined);
  const terminal={id:'terminal'};session.files.push({id:'files'},{id:'file:old'},{id:'git'},terminal);
  wb.bindWorkspace('/here','two','site');
  assert.deepEqual(session.files,[terminal]);
  assert.equal(reads.saved.size,0);
  for(const call of calls)call.resolve('late');
  await assert.rejects(local,{name:'AbortError'});await assert.rejects(sorted,{name:'AbortError'});
  assert.equal(await other,'late');
  reads.remember(session,'list','folder',{path:'new'});
  wb.bindWorkspace('/there','two','site');
  assert.equal(reads.recent(session,'folder',1000),undefined);
});
test('display cache is bounded across sessions and cleared on denied access',async()=>{
  const {reads,calls,session}=fixture();
  for(let k=0;k<40;k++)reads.remember(session,'history',String(k),{path:k});
  assert.equal(reads.saved.size,32);
  assert.equal(reads.recent(session,'0',1000),undefined);
  assert.equal(reads.recent(session,'39',1000).path,39);
  reads.remember(session,'diff','big',{text:'a'.repeat(2200000)});
  assert.equal(reads.recent(session,'big',1000),undefined);
  const denied=reads.read(session,'/workspace');
  calls[0].reject(Object.assign(Error('denied'),{status:403}));
  await assert.rejects(denied,/denied/);
  assert.equal(reads.bytes,0);
});

test('only a fresh complete folder in the observed scope can be sorted or searched locally',()=>{
  const {wb,reads,session}=fixture(),tab={loaded:true,watch:{key:'a'.repeat(32)}};
  context.window.crypto={getRandomValues:array=>array.fill(0x7c)};
  context.window.BridgeUpdates={canObserveWorkspace:()=>true};
  wb.directoryUrl=(s,path,offset,search,sort)=>[path,s.hidden,offset,search,sort].join(':');
  session.directory='/here';session.hidden=false;
  const project=()=>reads.projectDirectory(session,tab,'/here');
  const result={path:'/here',total:4,nextOffset:null,workspaceWatch:tab.watch.key,viewVersion:'original',
    entries:[{name:'Folder',kind:'directory'},{name:'A',size:3},{name:'b',size:3},{name:'中文',size:5}]};
  reads.remember(session,'list',wb.directoryUrl(session,'/here',0,'','name-asc'),{result,checked:Date.now()});
  assert.match(reads.observeQuery(session),/^&observe=[a-f0-9]{16}$/);
  session.sort='size-desc';
  assert.deepEqual([...project().entries].map(e=>e.name),['Folder','中文','b','A']);
  assert.equal(project().viewVersion,undefined);
  session.search='中';
  assert.deepEqual([...project().entries].map(e=>e.name),['中文']);
  result.entries[1].name='Straße';
  assert.equal(project(),undefined);
  session.search='';session.sort='name-asc';
  assert.equal(project(),result);
  result.nextOffset=200;assert.equal(project(),undefined);result.nextOffset=null;
  session.hidden=true;assert.equal(project(),undefined);session.hidden=false;
  session.host='ssh';assert.equal(project(),undefined);
  session.host='local';tab.watch.key='b'.repeat(32);assert.equal(project(),undefined);
  delete context.window.BridgeUpdates;delete context.window.crypto;
});

test('a workspace change belongs to its visible panel only and late changes cannot reopen a retired one',async()=>{
  const {wb,reads,session}=fixture(),calls=[];
  const tab={id:'files',body:{}};session.files.push(tab);
  context.window.crypto={getRandomValues:array=>array.fill(0x12)};
  context.window.BridgeUpdates={canObserveWorkspace:()=>true,listen:(spec,read,options)=>{
    const current={spec,read,options};calls.push(current);return ()=>current.closed=true;
  }};
  session.directory='/here';let visible=true,count=0;
  wb.directory=async()=>{count++;};wb.isVisible=()=>visible;
  reads.observe(session,tab,'a'.repeat(32));reads.observe(session,tab,'a'.repeat(32));
  assert.equal(calls.length,1);
  visible=false;await calls[0].read();assert.equal(count,0);
  visible=true;await calls[0].read();assert.equal(count,1);
  reads.observe(session,tab,'b'.repeat(32));
  assert.equal(calls[0].closed,true);
  await calls[0].read();assert.equal(count,1);
  reads.clear(session);
  assert.equal(calls[1].closed,true);
  await calls[1].read();assert.equal(count,1);
  delete context.window.BridgeUpdates;delete context.window.crypto;
});
