'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs');
const context=vm.createContext({AbortController,BridgeI18n:{t:x=>x},window:{}});
vm.runInContext(fs.readFileSync('web/features/workspace/workbench.js','utf8'),context);
const Workbench=vm.runInContext('Workbench',context);
test('host reads and uploads preserve selected host while Git and references retain project scope',()=>{
 const wb=Object.create(Workbench.prototype),session={id:'thread',host:'remote:ssh'};
 for(const action of ['','info','preview','download','upload']){
  const url=new URL(wb.url(session,action,'F:/outside/file.txt'),'http://fixture');
  assert.equal(url.searchParams.get('host'),'remote:ssh');assert.equal(url.searchParams.get('scope'),'host');
  assert.equal(url.searchParams.get('path'),'F:/outside/file.txt');
 }
 for(const action of ['git-status','git-action','references'])assert.ok(!wb.url(session,action).includes('scope='));
 assert.ok(!wb.url(session,'info','folder/file','project').includes('scope='));
});
test('project-only sessions use the verified root for the browser, picker and downloads',()=>{
 const wb=Object.create(Workbench.prototype);
 const session={id:'thread',host:'local',cwd:'/home/work',access:{gateway:'rust',workspaceScope:'project'}};
 for(const action of ['','info','preview','download']){
  const url=new URL(wb.url(session,action,'/home/work/子 目录/item.txt','host'),'http://fixture');
  assert.equal(url.pathname,'/api/sessions/thread/workspace'+(action?'/'+action:''));
  assert.equal(url.searchParams.get('scope'),'project');
  assert.equal(url.searchParams.get('path'),'子 目录/item.txt');
 }
 const outside=new URL(wb.url(session,'info','/home/worker/secret'),'http://fixture');
 assert.equal(outside.searchParams.get('path'),'/home/worker/secret');
 assert.equal(outside.searchParams.get('scope'),'project');
 assert.equal(new URL(wb.url(session,'','/home/work'),'http://fixture').searchParams.get('path'),'');
 assert.equal(wb.url(session,'git-diff','file.txt'),'/api/sessions/thread/workspace/git-diff?host=local&path=file.txt');
});
test('host metadata keeps absolute and project references scoped to the active editable chat',()=>{
 const wb=Object.create(Workbench.prototype),session={},references=[],notices=[];
 Object.assign(wb,{current:session,composer:{focus(){}},select(){},notify:t=>notices.push(t),attachReference:info=>{references.push(info);return true;}});
 assert.equal(wb.referenceFile(session,{path:'/outside/item',absolutePath:'/outside/item',projectPath:null}),true);
 assert.equal(references[0].path,'/outside/item');assert.equal(references[0].scope,'host');
 assert.equal(notices.length,0);
 assert.equal(wb.referenceFile(session,{path:'F:/project/nested/item',absolutePath:'F:/project/nested/item',projectPath:'nested/item'}),true);
 assert.equal(references[1].path,'nested/item');assert.equal(references[1].absolutePath,'F:/project/nested/item');assert.equal(references[1].scope,'project');
 wb.composer.readOnly=true;assert.equal(wb.referenceFile(session,references[0]),false);
 assert.equal(references.length,2);
 assert.equal(wb.referenceFile({},references[0]),false);
});
test('navigation cancels an earlier relative file lookup before it can replace the file tab',async()=>{
 const wb=Object.create(Workbench.prototype),session={id:'thread',host:'local',files:[]};let finish;
 Object.assign(wb,{current:session,request:()=>new Promise(resolve=>finish=resolve)});
 const pending=wb.locate(session,'relative.txt');wb.cancelLocate();
 finish({absolutePath:'/old/relative.txt'});await pending;
 assert.equal(session.files.length,0);assert.equal(wb.locateState,undefined);
});
test('pending back navigation stays on the requested path and stops at native roots',()=>{
 const wb=Object.create(Workbench.prototype);
 for(const [path,parent] of [['/project/src/lib','/project/src'],['/project/','/'],['/',null],
   ['F:\\project\\src','F:/project'],['F:/project','F:/'],['F:/',null],
   ['//server/share/folder','//server/share'],['//server/share/',null],['relative/path',null]]){
  assert.equal(wb.directoryParent(path),parent,path);
 }
});
