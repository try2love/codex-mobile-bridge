'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const context=vm.createContext({window:{},BridgeI18n:{t:value=>value}});
vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
for(const file of ['web/shared/process-icons.js','web/features/chat/activity-icons.js','web/features/chat/turn-presentation.js'])vm.runInContext(fs.readFileSync(file,'utf8'),context);
vm.runInContext(fs.readFileSync('web/features/chat/timeline.js','utf8'),context);
const relative=vm.runInContext('timelineFilePath',context);
test('explicit host file actions preserve the captured host and legacy image route',()=>{
 const Type=vm.runInContext('ChatTimeline',context),ui=Object.assign(Object.create(Type.prototype),{url:action=>'/api/sessions/chat/'+action+'?host=remote%3Assh'});
 const url=new URL(ui.fileUrl({id:'host-link',scope:'host',path:'F:/Outside/voice.wav'}),'http://fixture');
 assert.equal(url.searchParams.get('host'),'remote:ssh');assert.equal(url.searchParams.get('scope'),'host');assert.equal(url.searchParams.get('path'),'F:/Outside/voice.wav');
 assert.equal(ui.fileUrl({id:'native-image',image:true}),'/api/sessions/chat/files/native-image?host=remote%3Assh');
});
test('summary paths resolve inside original POSIX, WSL and SSH workspaces',()=>{
 for(const cwd of ['/repo','/home/fixture/项目']){
  assert.equal(relative(cwd+'/space name.py',cwd),'space name.py');
  assert.equal(relative('./src/../space name.py',cwd),'space name.py');
 }
 assert.equal(relative('/file.txt','/'),'file.txt');
 assert.equal(relative('src/<img onerror=alert(1)>.py','/repo'),'src/<img onerror=alert(1)>.py');
});
test('Windows drives and UNC paths retain their selected workspace boundary',()=>{
 assert.equal(relative('c:\\Repo\\src\\file.py','C:\\Repo'),'src/file.py');
 assert.equal(relative('src\\file.py','C:\\Repo'),'src/file.py');
 assert.equal(relative('\\\\server\\share\\repo\\file.py','\\\\server\\share\\repo'),'file.py');
 assert.equal(relative('//SERVER/share/repo/file.py','//server/share/repo'),'file.py');
 assert.throws(()=>relative('D:\\Repo\\file.py','C:\\Repo'));
 assert.throws(()=>relative('\\\\other\\share\\repo\\file.py','\\\\server\\share\\repo'));
});
test('missing context, sibling paths, traversal and URL schemes never become workspace targets',()=>{
 for(const path of ['/repo-other/file.py','/other/file.py','../secret','src/../../secret','https://host/file','file:///repo/file','a\0b'])assert.throws(()=>relative(path,'/repo'));
 assert.throws(()=>relative('/repo/file.py',null));
});
test('summary file controls preserve literal text and only dispatch the supplied path',()=>{
 class Node{
  constructor(tag){this.tagName=tag;this.children=[];this.dataset={};this.classList={add(){}};}
  append(...children){this.children.push(...children);}
  replaceChildren(...children){this.children=children;}
  querySelector(selector){return this.children.find(node=>node.tagName===selector);}
  addEventListener(){}
  setAttribute(name,value){this[name]=value;}
 }
 context.document={createElement:tag=>new Node(tag),createElementNS:(ns,tag)=>new Node(tag)};
 const Type=vm.runInContext('ChatTimeline',context),calls=[];
 const ui=Object.assign(Object.create(Type.prototype),{details:new Map(),onFile:path=>calls.push(path)});
 const path='<img src=x onerror=alert(1)>.py';
 const card=ui.renderRow({role:'fileChanges',fileSummary:{count:1,added:1,removed:0,files:[{path,added:1,removed:0}]}},true);
 assert.equal(card.dataset.chatActivity,undefined,'result summary must stay outside process groups');
 const control=card.children[1].children[0].children[0];
 assert.equal(control.tagName,'button');assert.equal(control.type,'button');assert.equal(control.textContent,path);assert.equal(control.children.length,2);assert.equal(control.children[1].textContent,'.py');
 control.onclick();assert.deepEqual(calls,[path]);
});
test('turn review refuses a response for a different row, version, file or chunk',async()=>{
 const row={key:'edit',detailCursor:'edit',version:'v1'},Type=vm.runInContext('ChatTimeline',context);
 const page={key:row.key,version:row.version,fileIndex:0,offset:0,text:'+ok',available:true,next:null};
 const ui=Object.assign(Object.create(Type.prototype),{rows:new Map([[row.key,{row}]]),abort:{signal:{}},sync:{read:async()=>page}});
 assert.equal(await ui.readPatch(row,0),page);
 for(const other of [{key:'elsewhere'},{version:'v2'},{fileIndex:1},{offset:16000}]){
  ui.sync.read=async()=>({...page,...other});
  await assert.rejects(()=>ui.readPatch(row,0),/文件变更已更新/);
 }
});
test('turn diff callback stays bound to the selected chat and never reads a workspace file',()=>{
 const source=fs.readFileSync('web/shell/app.js','utf8');
 const callback=/onFile:(\(path,row,index,reader\)=>\{[\s\S]*?\}),onAgent:/.exec(source)[1];
 const session={id:'original',host:'wsl:fixture'},calls=[];
 const scope=vm.createContext({id:'original',host:session.host,active:()=>true,workbench:{current:session,reviewTurn:value=>calls.push(value)}});
 const open=vm.runInContext('('+callback+')',scope),row={key:'native-turn-file'},readPatch=()=>{};
 open('/deleted.py',row,2,{readPatch});assert.equal(calls.length,1);assert.equal(calls[0].row,row);assert.equal(calls[0].index,2);
 scope.workbench.current={id:'other',host:'local'};open('/deleted.py',row,0,{readPatch});assert.equal(calls.length,1);
});
