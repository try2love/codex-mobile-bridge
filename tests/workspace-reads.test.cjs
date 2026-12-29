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
