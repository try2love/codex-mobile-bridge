'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const vm=require('node:vm');
const fs=require('node:fs');
const Diff=vm.runInNewContext(fs.readFileSync('web/features/chat/turn-diff.js','utf8')+'\nChatTurnDiff');
const contents=rows=>Array.from(rows,r=>r.source);
const never=()=>{throw Error('unexpected request');};

test('file-level headers are hidden, plus and minus signs inside source survive',async()=>{
 const raw='diff --git a/x b/x\nindex 1..2\n--- a/x\n+++ b/x\n@@ -1,2 +1,3 @@ name\n first\n--- gone\n+++ now\n+\n\\ No newline at end of file\n';
 const diff=new Diff(raw,{gaps:[0,0],complete:true});
 assert.equal(diff.complete,true);
 assert.equal(diff.parts.length,1);
 assert.deepEqual(contents(diff.parts[0].rows),['first','-- gone','++ now','']);
 assert.deepEqual(contents(await diff.file(0,5,never)),['first','++ now','']);
 assert.deepEqual(Array.from(diff.parts[0].rows,r=>[r.old,r.current]),[[1,1],[2,null],[null,2],[null,3]]);
});

test('confirmed creation and deletion expose the right side, never a fragment',async()=>{
 for(const kind of ['add','delete']){
  const add=kind==='add',prefix=add?'+':'-';
  const fragment=prefix+'one\n'+prefix+'two';
  const git='diff --git a/x b/x\n'+(add?'--- /dev/null\n+++ b/x\n@@ -0,0 +1,2 @@':'--- a/x\n+++ /dev/null\n@@ -1,2 +0,0 @@')+'\n'+fragment;
  for(const d of [new Diff(git),new Diff(fragment,{contentKind:kind,complete:true,gaps:[0,0]})]){
   assert.equal(d.complete,true);assert.equal(d.deleted,!add);
   assert.deepEqual(contents(await d.file(0,2,never)),['one','two']);
  }
  assert.equal(new Diff(fragment).complete,false);
  assert.equal(new Diff(git.split('\n').slice(0,-1).join('\n')).complete,false);
 }
});

test('long inline context folds to three rows on each edge, with exact old and new coordinates',async()=>{
 const rows=Array.from({length:33},(_,i)=>' line '+(i+1));
 rows.splice(23,1,'-before','+after');rows.splice(8,1,'-a','+b','+c');
 const diff=new Diff('@@ -1,33 +1,34 @@\n'+rows.join('\n'),{complete:true,gaps:[0,0]});
 const gaps=diff.parts.filter(p=>p.count);
 assert.deepEqual(Array.from(gaps,p=>p.count),[5,8,6]);
 assert.deepEqual(contents(diff.lines(gaps[1],0,2)),['line 13','line 14']);
 assert.equal(diff.lines(gaps[1],0,1)[0].current,14);
 assert.equal(diff.size,0);
 const file=await diff.file(0,34,never);
 assert.equal(file.length,34);
 assert.deepEqual(contents(file).slice(7,11),['line 8','b','c','line 10']);
 assert.deepEqual(contents(file).slice(-2),['line 32','line 33']);
});

test('unknown positions and independent edits do not gain absolute numbers or a full view',()=>{
 const diff=new Diff('@@ @@\n-a\n+b\n@@ @@\n-b\n+c',{gaps:[10,20,30],complete:true});
 assert.equal(diff.complete,false);
 const row=diff.parts.find(p=>p.rows).rows[0];
 assert.ok(!row.old&&!row.current);
 assert.ok(!diff.lines(diff.parts[0],0,1)[0].old);
 const repeated=new Diff('@@ -3 +3 @@\n-a\n+b\n@@ -3 +3 @@\n-b\n+c');
 assert.equal(repeated.parts[1].divider,true);
 assert.equal(repeated.complete,false);
 for(const gaps of [[1,0],[2,-1],[2],[2,50001]]){
  assert.equal(new Diff('@@ -3 +3 @@\n-a\n+b',{gaps,complete:true}).complete,false);
 }
});

test('full view fetches bounded pages, handles long lines and reuses the same cached interval',async()=>{
 const hidden=Array.from({length:400},(_,i)=>i===0?'🚀'.repeat(15999):'line '+(i+1));
 const diff=new Diff('@@ -101,0 +102 @@\n+extra',{gaps:[101,299],complete:true});
 const calls=[];
 const read=async offset=>{
  calls.push(offset);
  const end=offset===0?1:offset+20-offset%20;
  return {available:true,offset,fileContext:1,text:hidden.slice(offset,end).join('\n')+'\n',next:end===400?null:end};
 };
 const first=await diff.file(0,200,read);
 assert.equal(first.length,200);assert.equal(first[0].source,hidden[0]);
 assert.equal(first[101].source,'extra');assert.equal(first.at(-1).source,hidden[198]);
 assert.deepEqual(calls,[0,1,20,40,60,80,100,120,140,160,180]);
 assert.deepEqual(contents(await diff.file(85,123,never)),contents(first.slice(85,123)));
 const tail=await diff.file(200,401,read);
 assert.deepEqual(contents(tail),hidden.slice(199));
 assert.equal(tail.at(-1).current,401);
 assert.ok(new Set(calls).size===calls.length);
});

test('wrong offset, missing version stream and incomplete data cannot be drawn as context',async()=>{
 const diff=new Diff('@@ -2 +2 @@\n-x\n+y',{gaps:[1,0],complete:true});
 for(const invalid of [{fileContext:undefined},{offset:1},{next:2},{text:''},{text:'x'},{text:'x\ny\n'}]){
  await assert.rejects(()=>diff.file(0,2,async()=>({available:true,fileContext:1,offset:0,text:'x\n',next:null,...invalid})),/不可用/);
  assert.equal(diff.saved.size,0);
 }
});
