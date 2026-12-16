'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs'),path=require('node:path');
const {SessionActivity}=require('../web/features/chat/activity.js');
const storage=()=>{const values=new Map();return {getItem:k=>values.get(k),setItem:(k,v)=>values.set(k,v),removeItem:k=>values.delete(k)};};
const status=(id,host,state,turn='one',result=state==='active'?'inProgress':'completed')=>({id,host,connected:true,status:state,turnId:turn,turnStatus:result});

test('concurrent host-qualified runs become unread completion badges and persist until viewed',()=>{
 const saved=storage(),a=new SessionActivity({storage:saved});
 a.update([status('a','local','active'),status('a','remote','active')]);
 assert.equal(a.indicator('local|a').kind,'running');
 a.update([status('a','local','idle'),status('a','remote','active')]);
 assert.equal(a.indicator('local|a').kind,'completed');assert.equal(a.indicator('remote|a').kind,'running');
 const restored=new SessionActivity({storage:saved});assert.equal(restored.indicator('local|a').kind,'completed');
 restored.read('local|a');restored.update([status('a','local','idle')]);assert.equal(restored.indicator('local|a'),null);
 restored.update([status('a','local','idle','two')]);assert.equal(restored.indicator('local|a').kind,'completed');
});
test('all read only consumes current client badges, even beyond the displayed page',()=>{
 const saved=storage(),a=new SessionActivity({storage:saved});
 const hosts=['local','ssh','codex:another'];
 a.update(hosts.map(host=>status('a',host,'active')));
 a.update([...hosts.map(host=>status('a',host,'idle')),status('running','ssh','active')]);
 assert.equal(a.readAll('codex'),2);
 const restored=new SessionActivity({storage:saved});
 assert.equal(restored.indicator('local|a'),null);
 assert.equal(restored.indicator('ssh|a'),null);
 assert.equal(restored.indicator('ssh|running').kind,'running');
 assert.equal(restored.indicator('codex:another|a').kind,'completed');
 restored.update([status('a','ssh','idle','next')]);
 assert.equal(restored.indicator('ssh|a').kind,'completed');
 assert.equal(restored.readAll('codex:another'),1);
 assert.equal(restored.readAll('claude'),0);
});
test('acknowledging offline dots survives polling and reload without hiding new work or live requests',()=>{
 const saved=storage(),a=new SessionActivity({storage:saved});
 const old=status('done','ssh','idle'),active=status('running','ssh','active'),other=status('other','codex:second','active');
 const offline=[old,active,other].map(row=>({...row,connected:false}));
 a.update([old,active,other]);
 a.update(offline);
 assert.equal(a.indicator('ssh|done').kind,'unknown');
 assert.equal(a.readAll('codex'),2);
 const b=new SessionActivity({storage:saved});
 b.update(offline);
 assert.equal(b.readAll('codex'),0);
 assert.equal(b.indicator('ssh|done'),null);
 assert.equal(b.indicator('ssh|running',true),null);
 assert.equal(b.indicator('codex:second|other').kind,'unknown');
 b.read('codex:second|other');
 assert.equal(b.indicator('codex:second|other'),null);
 b.update([old,active]);
 assert.equal(b.indicator('ssh|running',true).kind,'awaiting');
 assert.equal(b.indicator('ssh|running').kind,'running');
 b.update(offline);
 assert.equal(b.indicator('ssh|done'),null);
 b.update([status('running','ssh','idle'),status('done','ssh','idle','next','failed')]);
 assert.equal(b.indicator('ssh|running').kind,'completed');
 assert.equal(b.indicator('ssh|done').kind,'ended');
});
test('initial history does not flood unread; offline is unknown and stopped/failed are not successes',()=>{
 const a=new SessionActivity({storage:storage()});
 a.update([status('a','local','idle')]);assert.equal(a.indicator('local|a'),null);
 a.update([status('a','local','active','two')]);a.update([{id:'a',host:'local',connected:false,status:'unknown'}]);assert.equal(a.indicator('local|a').kind,'unknown');
 a.update([status('a','local','idle','two','failed')]);assert.equal(a.indicator('local|a').kind,'ended');
 a.update([status('a','local','idle','three','interrupted')],'local|a');assert.equal(a.indicator('local|a'),null);
});
test('temporarily missing turn history does not resurrect a read completion',()=>{
 const a=new SessionActivity({storage:storage()});a.update([status('a','local','idle')]);
 a.update([{id:'a',host:'local',connected:true,status:'idle',turnId:null,turnStatus:null}]);
 a.update([status('a','local','idle')]);assert.equal(a.indicator('local|a'),null);
});
function fixture(){
 let count=0,thumbCalls=[],upload=async(key,id,file)=>({id,name:file.name,size:file.size,image:null});
 const calls=[],saved=storage(),events=new Map();
 const node=tag=>({tag,children:[],dataset:{},append(...values){this.children.push(...values);},replaceChildren(){this.children=[];},setAttribute(){},addEventListener(type,handler){(events.get(type)||events.set(type,new Set()).get(type)).add(handler);}});
 const root=node('div'),button=node('button'),input=node('input'),paste=node('textarea'),drop=node('form');
 const ctx=vm.createContext({document:{createElement:node},sessionStorage:saved,root,button,input,paste,drop,uuid:()=>String(++count),BridgeI18n:{t:v=>v},preview:(key,id)=>key+'/preview/'+id,thumbnail:async(key,id,f)=>{thumbCalls.push([key,id,f.name]);return {id,thumb:'image/webp',thumbWidth:6,thumbHeight:6};},upload:(...args)=>{calls.push(args);return upload(...args);}});
 vm.runInContext(fs.readFileSync(path.join(__dirname,'../web/features/chat/attachments.js'),'utf8'),ctx);
 const panel=vm.runInContext('new ChatAttachments({root,button,input,upload,paste,drop,preview,thumbnail})',ctx);panel.open('local|one');
 return {panel,calls,saved,root,button,input,events,thumbCalls,setUpload:f=>upload=f};
}
const tick=()=>new Promise(setImmediate),file=(name,size=12)=>({name,size});
test('uploaded files use their body hyperlink once and keep a text fallback without a link',()=>{
 const make=tag=>({tag,dataset:{},children:[],append(...nodes){this.children.push(...nodes);}});
 const context=vm.createContext({window:{},BridgeI18n:{t:s=>s},document:{createElement:make,createTextNode:text=>({textContent:text})}});
 vm.runInContext(fs.readFileSync(path.join(__dirname,'../web/features/chat/attachments.js'),'utf8'),context);
 const render=vm.runInContext('renderChatAttachments',context);
 const body=make('article');body.querySelectorAll=()=>[{textContent:'notes.txt',dataset:{chatFilePath:'/uploads/notes.txt',chatFileName:'notes.txt'}}];
 render(body,[{type:'file',name:'notes.txt',path:'/uploads/notes.txt'}],{});
 assert.equal(body.children.length,0,'linked file has no duplicate plain caption');
 body.querySelectorAll=()=>[];render(body,[{type:'file',name:'notes.txt'}],{});
 assert.equal(body.children[0].children[0].children.at(-1).textContent,'notes.txt');
});
test('a same-name external link does not hide the uploaded file fallback',()=>{
 const make=tag=>({tag,dataset:{},children:[],append(...nodes){this.children.push(...nodes);}});
 const context=vm.createContext({window:{},BridgeI18n:{t:s=>s},document:{createElement:make,createTextNode:text=>({textContent:text})}});
 vm.runInContext(fs.readFileSync(path.join(__dirname,'../web/features/chat/attachments.js'),'utf8'),context);
 const body=make('article');body.querySelectorAll=()=>[{textContent:'notes.txt',dataset:{},getAttribute:()=> 'https://example.org/notes.txt'}];
 vm.runInContext('renderChatAttachments',context)(body,[{type:'file',name:'notes.txt',path:'/uploads/notes.txt'}],{});
 assert.equal(body.children[0].children[0].children.at(-1).textContent,'notes.txt');
});
test('multi-select uploads independently and switching chats preserves host-scoped drafts',async()=>{
 const ui=fixture();ui.panel.add([file('a.txt'),file('photo.png')]);await tick();
 assert.equal(ui.calls.length,2);assert.equal(ui.panel.ready(),true);assert.equal(ui.panel.ids().length,2);
 ui.panel.open('remote|one');assert.equal(ui.panel.ids().length,0);ui.panel.add([file('remote.txt')]);await tick();
 ui.panel.open('local|one');assert.equal(ui.panel.rows[0].name,'a.txt');assert.equal(ui.panel.rows[1].name,'photo.png');
 assert.equal(ui.calls[2][0],'remote|one');
});
test('failed uploads block send and retry keeps the same attachment id',async()=>{
 const ui=fixture();ui.setUpload(()=>{throw Error('offline');});ui.panel.add([file('a.txt')]);await tick();
 assert.equal(ui.panel.ready(),false);assert.equal(ui.panel.rows[0].status,'failed');
 ui.setUpload(async(key,id,file)=>({id,name:file.name,size:file.size}));
 const card=ui.root.children[0];card.children.find(n=>n.tag==='button'&&n.textContent==='重试').onclick();await tick();
 assert.equal(ui.calls[0][1],ui.calls[1][1]);assert.equal(ui.panel.ready(),true);
});
test('removing a pending upload or logging out prevents delayed results restoring the draft',async()=>{
 const ui=fixture();let finish;ui.setUpload(()=>new Promise(r=>finish=r));ui.panel.add([file('a.txt')]);
 const id=ui.panel.ids()[0];ui.root.children[0].children.at(-1).onclick();finish({id,name:'a.txt',size:12});await tick();assert.equal(ui.panel.rows.length,0);
 ui.panel.add([file('b.txt')]);ui.panel.reset();finish({id:'2',name:'b.txt',size:12});await tick();assert.equal(ui.panel.rows.length,0);
 assert.equal(ui.saved.getItem('attachments:local|one'),'[]');
});
test('limits reject the selection before upload, and send lock prevents changing attachments',async()=>{
 const ui=fixture();ui.panel.add([file('large',21*1024*1024)]);assert.equal(ui.calls.length,0);
 ui.panel.add(Array.from({length:11},(_,i)=>file(String(i))));assert.equal(ui.calls.length,0);
 ui.panel.add([file('ok')]);await tick();ui.panel.setLocked(true);ui.panel.add([file('other')]);assert.equal(ui.calls.length,1);assert.equal(ui.button.disabled,true);
 ui.panel.clear('local|one',ui.panel.ids());assert.equal(ui.panel.rows.length,0);
});

test('pasted and dropped images upload, preview through authenticated endpoint, and are removable',async()=>{
 const ui=fixture();
 ui.setUpload(async(key,id,f)=>({id,name:f.name,size:f.size,image:'image/png'}));
 const paste={clipboardData:{files:[file('pasted.png')]},preventDefault(){this.prevented=true}};
 ui.events.get('paste').forEach(handler=>handler(paste));
 await tick();
 assert.equal(paste.prevented,true);assert.equal(ui.calls.length,1);assert.equal(ui.thumbCalls.length,1);
 let card=ui.root.children[0];assert.equal(card.children.find(n=>n.tag==='img').src,'local|one/preview/'+ui.panel.ids()[0]);
 const drop={dataTransfer:{files:[file('dropped.png')]},preventDefault(){this.prevented=true}};
 ui.events.get('drop').forEach(handler=>handler(drop));await tick();
 assert.equal(drop.prevented,true);assert.equal(ui.calls.length,2);assert.equal(ui.panel.ids().length,2);
 const remove=ui.root.children[0].children.at(-1);remove.onclick();
 assert.equal(ui.panel.ids().length,1);assert.equal(ui.root.children[0].children.some(n=>n.tag==='img'),true);
});

test('ready image uploads use their authenticated preview even without a thumbnail or local object URL',()=>{
 for(const thumb of [undefined,false]){
  const ui=fixture();ui.panel.rows.push({id:'ready-image',name:'ready.png',size:12,status:'ready',image:'image/png',thumb});
  ui.panel.render();const image=ui.root.children[0].children.find(node=>node.tag==='img');
  assert.equal(image.src,'local|one/preview/ready-image');assert.equal(image.dataset.imagePreview,'local|one/preview/ready-image?variant=original');
 }
});

test('asynchronous historical baseline is not a new completion, observed running still is',()=>{
 const a=new SessionActivity({storage:storage()});
 a.update([{id:'a',host:'claude',connected:true,status:'idle'}]);
 a.update([status('a','claude','idle','old')]);assert.equal(a.indicator('claude|a'),null);
 a.update([status('a','claude','active','old')]);a.update([status('a','claude','idle','new')]);assert.equal(a.indicator('claude|a').kind,'completed');
 a.update([{id:'a',host:'claude',connected:false,status:'idle'}]);assert.equal(a.indicator('claude|a').kind,'unknown');
});

test('host references keep structured identity without uploading, survive reload and stay chat-scoped',()=>{
 const ui=fixture(),info={path:'中文/file.txt',absolutePath:'D:\\project\\中文\\file.txt',name:'file.txt',size:900*1024*1024,kind:'file'};
 assert.equal(ui.panel.addReference(info),true);assert.equal(ui.calls.length,0);assert.equal(ui.panel.ids().length,0);
 assert.deepEqual(JSON.parse(JSON.stringify(ui.panel.references())),[{path:info.path,absolutePath:info.absolutePath}]);
 const id=ui.panel.rows[0].id;assert.equal(ui.panel.addReference(info),true);assert.equal(ui.panel.rows.length,1);
 ui.panel.open('other|chat');assert.equal(ui.panel.references().length,0);ui.panel.open('local|one');assert.equal(ui.panel.references().length,1);
 ui.panel.drafts.clear();ui.panel.open('local|one');assert.equal(ui.panel.rows[0].id,id);
 ui.panel.setLocked(true);assert.equal(ui.panel.addReference({...info,path:'elsewhere'}),false);
 ui.panel.clear('local|one',[id]);assert.equal(ui.panel.references().length,0);
});


test('large host references do not consume upload bytes; upload capability does not disable references',async()=>{
 const ui=fixture(),info={path:'data.bin',absolutePath:'/project/data.bin',name:'data.bin',size:900*1024*1024,kind:'file'};
 ui.panel.canUpload=()=>false;assert.equal(ui.panel.addReference(info),true);
 ui.panel.add([file('blocked.png')]);assert.equal(ui.calls.length,0);
 ui.panel.canUpload=()=>true;ui.panel.add([file('photo.png')]);await tick();
 assert.equal(ui.calls.length,1);assert.equal(ui.panel.references().length,1);assert.equal(ui.panel.ids().length,1);
});

test('an add menu without upload capability cannot retry a failed attachment',()=>{
 const ui=fixture();ui.panel.rows.push({id:'failed',name:'old.png',size:5,status:'failed',error:'failed'});
 ui.panel.canUpload=()=>false;ui.panel.render();
 const retry=ui.root.children[0].children.find(n=>n.textContent==='重试');
 assert.equal(retry.disabled,true);retry.onclick();assert.equal(ui.calls.length,0);assert.equal(ui.panel.rows[0].status,'failed');
});
