'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const crypto=require('node:crypto');
const {stripTypeScriptTypes}=require('node:module'),{DatabaseSync}=require('node:sqlite');

async function fixture(){
 const sql=new DatabaseSync(':memory:'),queries=[];
 const db={run:async(query,values=[])=>{sql.prepare(query).run(...values);},rows:async(query,values=[])=>{
  queries.push(query);return sql.prepare(query).all(...values).map(row=>Object.values(row));
 }};
 const context=vm.createContext({Uint8Array,Promise,util:{TextEncoder:class{encodeInto(value){return new TextEncoder().encode(value);}}}});
 const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/OfflineArchive.ets','utf8')
  .replace(/^import .*;\r?\n/gm,'').replaceAll('export class','class').replaceAll('export type','type');
 vm.runInContext(stripTypeScriptTypes(source)+'\nglobalThis.Archive=OfflineArchive;',context);
 const archive=new context.Archive(db);await archive.init();
 const account=await archive.bind('https://gateway.example','Fixture computer','a'.repeat(32),'b'.repeat(64));
 const merge=event=>archive.merge(account,{sessionId:'["codex","local","fixture"]',title:'Saved fixture',source:'live',syncedAt:100,clearRevision:account.revision,turns:[],...event});
 return {archive,account,sql,queries,merge,context,session:'["codex","local","fixture"]',close:()=>sql.close()};
}
const message=(key,text,order,extra={})=>({key,version:'v1',role:extra.role||'assistant',text,order,row:{role:'assistant',order,...extra}});

test('viewed diffs are separate by file and offset and disappear with the owning version or turn',async()=>{
 const f=await fixture();
 try{
  const main=message('summary','',1,{role:'fileChanges',fileSummary:{files:[{path:'a'},{path:'b'}]}});
  const save=(version,syncedAt)=>f.merge({syncedAt,turns:[{id:'one',questionTime:25,messages:[{...main,version}]}]});
  const patch={turnId:'one',key:'summary',version:'v1',fileIndex:1,offset:0,text:'+图',next:2,available:true};
  const read=fields=>f.archive.page(f.account,f.session,{mode:'body',key:patch.key,version:'v1',fileIndex:1,offset:0,...fields});
  await f.merge({patch});assert.equal((await f.archive.list(f.account)).sessions.length,0);
  await save('v1',100);
  await f.merge({patch});await f.merge({patch:{...patch,fileIndex:0,text:'+a'}});
  await f.merge({patch:{...patch,offset:2,text:'🙂',next:null}});
  await save('v1',101);
  assert.equal((await read()).text,'+图');assert.equal((await read({fileIndex:0})).text,'+a');
  assert.equal((await read({offset:2})).text,'🙂');assert.equal(await read({fileIndex:2}),null);
  assert.equal(await f.archive.page(f.account,f.session,{mode:'body',key:patch.key,version:'v1',offset:0}),null);
  await save('v2',102);await f.merge({patch});
  assert.equal(await read({version:'v2'}),null);
  const count=()=>f.sql.prepare('SELECT count(*) AS n FROM patches').get().n;
  assert.equal(count(),0);
  await f.merge({patch:{...patch,version:'v2'}});assert.equal(count(),1);
  await f.archive.clear(f.account,10,30);assert.equal(count(),0);
  await assert.rejects(f.merge({patch}));
 }finally{f.close();}
});

test('automatic re-entry needs readable content and a currently linked, valid account',async()=>{
 const f=await fixture(),base='https://gateway.example';
 try{
  assert.equal(await f.archive.readable(base),null);
  await f.archive.catalog(f.account,{clearRevision:f.account.revision,sessions:[{id:f.session,title:'Listed'}]});
  assert.equal((await f.archive.readable(base)).id,f.account.id);
  assert.equal(await f.archive.readable(base+':9100'),null);
  await f.archive.status(f.account,'expired');assert.equal(await f.archive.readable(base),null);
  await f.archive.status(f.account,'revoked');assert.equal(await f.archive.readable(base),null);
 }finally{f.close();}
});

test('listed titles survive without a body and never restore cleared turns',async()=>{
 const f=await fixture();
 try{
  const listing={clearRevision:f.account.revision,sessions:[{id:f.session,title:'Listed'}]};
  await f.archive.catalog(f.account,listing);
  await f.archive.catalog(f.account,listing);
  assert.equal((await f.archive.available()).length,1);
  assert.equal((await f.archive.list(f.account)).sessions.length,1);
  assert.equal((await f.archive.page(f.account,f.session,{})).gaps,true);
  await f.merge({turns:[{id:'one',questionTime:25,messages:[message('key','read this',1)]}]});
  await f.archive.clear(f.account,10,30);
  const account=await f.archive.account(f.account.id);
  await assert.rejects(f.archive.catalog(account,listing));
  await f.archive.catalog(account,{...listing,clearRevision:account.revision});
  assert.equal((await f.archive.list(account)).sessions.length,0);
 }finally{f.close();}
});

test('retained history reports channel and quantities and stays readable without a linked route',async()=>{
 const f=await fixture();
 try{
  await f.merge({turns:[{id:'old',questionTime:10,messages:[message('a','One',0)]},{id:'new',questionTime:30,messages:[message('b','Two',0)]}]});
  const [before]=await f.archive.available();
  const body=f.sql.prepare('SELECT content FROM records').all().reduce((n,row)=>n+Buffer.byteLength(row.content),0);
  assert.equal(before.bytes,body);
  assert.equal(before.summary('zh'),'gateway.example\n1 个会话，2 轮交互，约 '+body+' B');
  const part='附件📄';
  f.sql.prepare('INSERT INTO parts(account,session,key,offset,version,content) VALUES(?,?,?,?,?,?)').run(f.account.id,f.session,'a',0,'v1',part);
  f.sql.prepare('INSERT INTO chunks VALUES(?,?,?,?)').run(f.account.id,'blob',0,Buffer.alloc(1024));
  await f.archive.unlinkRoute('https://gateway.example');
  const [retained]=await f.archive.available();
  assert.equal(retained.bytes,body+Buffer.byteLength(part)+1024);
  const size=(retained.bytes/1024).toFixed(1)+' KB';
  assert.equal(retained.summary('zh'),'gateway.example（已移除）\n1 个会话，2 轮交互，约 '+size);
  assert.equal(retained.summary('en'),'gateway.example (removed)\n1 chat, 2 turns, ~'+size);
  assert.equal((await f.archive.list(retained)).composerWritable,false);
  assert.equal((await f.archive.page(retained,f.session,{})).rows.length,2);
 }finally{f.close();}
});

test('selective cache cleanup preserves bindings, composer drafts and queued messages',async()=>{
 const f=await fixture();
 try{
  await f.merge({turns:[{id:'old',questionTime:10,messages:[message('old-answer','Old',0)]},{id:'new',questionTime:30,messages:[message('new-answer','New',0)]}]});
  const value={title:'Keep',draft:{text:'Unsent draft'},outbox:[{id:'pending',text:'Queued'}]};
  await f.archive.composer(f.account,'composerWrite',{sessionId:f.session,revision:0,value});
  await f.archive.clear(f.account,0,20);
  const retained=await f.archive.account(f.account.id);
  assert.equal(retained.status,'valid');assert.equal((await f.archive.forAddress('https://gateway.example')).id,f.account.id);
  assert.deepEqual(JSON.parse(JSON.stringify((await f.archive.composer(retained,'composerRead',{sessionId:f.session})).value)),value);
  assert.equal(f.sql.prepare('SELECT COUNT(*) AS n FROM records').get().n,1);
 }finally{f.close();}
});

test('Harmony archive pages native records and preserves Unicode body chunks without reading one chat JSON',async()=>{
 const f=await fixture();
 try{
  const text='😀中文'.repeat(16000);
  await f.merge({turns:[{id:'turn',questionTime:123,messages:[message('answer',text,1,{turnStatus:'completed',phase:'final_answer'})]}]});
  const page=await f.archive.page(f.account,f.session,{});assert.equal(page.recordPage,1);assert.equal(page.rows[0].truncated,true);assert(page.rows[0].text.length<=6000);
  let result='',offset=0;
  do{const part=await f.archive.page(f.account,f.session,{mode:'body',key:'answer',version:'v1',offset});assert.equal(part.offset,offset);result+=part.text;offset=part.next;}while(offset!==null);
  assert.equal(result,text);assert(f.queries.some(sql=>sql.includes('LIMIT 41')));
  assert.equal((await f.archive.list(f.account)).sessions.length,1);
 }finally{f.close();}
});
test('Harmony retains a running wait in a folded descriptor and drops it on native completion',async()=>{
 const f=await fixture();
 try{
  const sleep={durationMs:60000,startedAt:1798000000000,running:true};
  const save=async(active)=>{
   const marker=message('group','',1,{role:'activity',kind:'processPage',turnStatus:active?'inProgress':'completed',...(active?{sleep}:{})});
   marker.version=active?'v1':'v2';
   await f.merge({turns:[{id:'turn',questionTime:123,messages:[message('q','Question',0,{role:'user'}),marker]}]});
   return (await f.archive.page(f.account,f.session,{})).turns[0].processes[0];
  };
  assert.deepEqual({... (await save(true)).sleep},sleep);
  assert.equal((await save(false)).sleep,undefined);
 }finally{f.close();}
});
test('Harmony process paging keeps source positions and complete expanded process rows',async()=>{
 const f=await fixture();
 try{
  const messages=[message('question','Question',0,{role:'user'}),...Array.from({length:120},(_,i)=>message('step-'+i,'Step '+i,i+1,{role:'activity',kind:'commandExecution'})),message('answer','Answer',121)];
  await f.merge({turns:[{id:'turn',questionTime:123,messages}]});
  const first=await f.archive.page(f.account,f.session,{}),group=first.turns[0].processes[0];
  assert.equal(first.rows.length,2);assert(group.order>first.rows[0].order&&group.order<first.rows[1].order);
  let after=null,steps=[];
  do{const page=await f.archive.page(f.account,f.session,{mode:'process',key:group.key,...(after?{after}:{})});steps.push(...page.rows.map(row=>row.text));after=page.next;}while(after);
  assert.deepEqual(steps,Array.from({length:120},(_,i)=>'Step '+i));
 }finally{f.close();}
});
test('older local process pages keep the first step and steps displaced past a late final answer',async()=>{
 const f=await fixture();
 try{
  const merge=messages=>f.merge({turns:[{id:'turn',questionTime:123,messages}]});
  const header=(key,order)=>message(key,'',order,{role:'activity',kind:'processPage'});
  const step=(key,order)=>message(key,key,order,{role:'activity',kind:'commandExecution'});
  await merge([message('q','question',-50,{role:'user'}),header('process-a',-49),step('one',-48),
    message('note','changed',-47,{role:'error'}),header('process-b',-46)]);
  await merge(Array.from({length:46},(_,i)=>step('old-'+i,i)));
  await merge([message('a','final',-1,{phase:'final_answer',turnStatus:'completed'})]);
  const read=(key,after)=>f.archive.page(f.account,f.session,{mode:'process',key,after});
  assert.deepEqual(Array.from((await read('process-a')).rows,r=>r.key),['one']);
  const page=await read('process-b');
  assert.equal(page.rows.length,40);
  assert.equal(page.rows[0].key,'old-0');
  assert.equal((await read('process-b',page.next)).rows.at(-1).key,'old-45');
  await merge([header('process-zero',0)]);
  assert.equal((await read('process-zero')).rows[0].key,'old-0');
  assert.equal((await read('process-b')).rows.length,0);
 }finally{f.close();}
});
test('Harmony clearing rejects late writes and stale cursors while retaining other dates and identities',async()=>{
 const f=await fixture();
 try{
  await f.merge({turns:Array.from({length:45},(_,i)=>({id:'turn-'+i,questionTime:i+1,messages:[message('answer-'+i,'Answer '+i,0)]}))});
  const before=(await f.archive.page(f.account,f.session,{})).before;assert(before);
  await f.archive.clear(f.account,1,20);
  await assert.rejects(f.merge({turns:[{id:'turn-1',questionTime:2,messages:[message('answer-1','Late',0)]}]}));
  assert.equal(await f.archive.page(f.account,f.session,{before}),null);
  assert.equal(f.sql.prepare('SELECT COUNT(*) AS n FROM records').get().n,26);
  const other=await f.archive.bind('https://another.example','Other','a'.repeat(32),'c'.repeat(64));assert.equal((await f.archive.list(other)).sessions.length,0);
  await f.archive.status(f.account,'revoked');await assert.rejects(f.archive.page(f.account,f.session,{}));
 }finally{f.close();}
});

test('Harmony composer archive preserves CAS across the offline reader and independent accounts',async()=>{
 const f=await fixture();
 try{
  const call=(action,input={},who=f.account)=>f.archive.serial(()=>f.archive.composer(who,action,input));
  const sessionId=f.session,value={title:'Draft only',draft:{text:'中文📝'},outbox:[{id:'queued'}]};
  assert.equal((await call('composerRead',{sessionId})).value,null);
  const concurrent=await Promise.all(Array.from({length:2},()=>call('composerWrite',{sessionId,revision:0,value})));
  assert.deepEqual(concurrent.map(item=>item.applied),[true,false]);
  assert.equal(concurrent[1].value.draft.text,'中文📝');
  await call('composerWrite',{sessionId:'',revision:0,value});
  assert.equal(JSON.stringify((await call('composerPending')).sessions),JSON.stringify([sessionId]));
  assert.equal((await f.archive.available())[0].id,f.account.id);
  const listing=await f.archive.list(f.account),page=await f.archive.page(f.account,sessionId,{});
  assert.equal(listing.composerWritable,true);assert.equal(listing.sessions.length,1);
  assert.equal(page.title,'Draft only');assert.equal(page.rows.length,0);
  const other=await f.archive.bind('https://another.example','Other','a'.repeat(32),'c'.repeat(64));
  assert.equal((await call('composerRead',{sessionId},other)).value,null);
  assert.equal((await call('composerPending',{},other)).sessions.length,0);
  await f.archive.unlinkRoute('https://gateway.example');
  const retained=await f.archive.account(f.account.id);
  assert.equal((await f.archive.list(retained)).composerWritable,false);
  assert.equal((await call('composerRead',{sessionId},retained)).revision,1);
  await assert.rejects(call('composerWrite',{sessionId,revision:1,value},retained));
  await f.archive.clear(retained,0,Number.MAX_SAFE_INTEGER,true);
  assert.equal((await call('composerRead',{sessionId},retained)).value,null);
  assert.equal((await f.archive.available()).length,0);
 }finally{f.close();}
});

test('Harmony lists attachment-, Skill-, and work-mode-only drafts without chat history',async()=>{
 const f=await fixture();
 try{
  const drafts=[{attachmentDrafts:[{id:'upload',name:'draft.txt',status:'ready'}]},
    {skills:['check-notes']},{workMode:'plan'},{workMode:'goal'},{workMode:'default'}];
  const routes=drafts.map((_,i)=>JSON.stringify(['codex','local','prepared-'+i]));
  for(const [index,draft] of drafts.entries()){
   const value={title:'Draft '+index,draft:{text:'',...draft},outbox:[]};
   await f.archive.serial(()=>f.archive.composer(f.account,'composerWrite',{sessionId:routes[index],revision:0,value}));
  }
  const listing=await f.archive.list(f.account);
  assert.deepEqual(Array.from(listing.sessions,row=>row.id).sort(),routes.slice(0,4));
  for(const [index,route] of routes.slice(0,4).entries()){
   const page=await f.archive.page(f.account,route,{});
   assert.equal(page.title,'Draft '+index);
   assert.equal(page.rows.length,0);
  }
  assert.equal((await f.archive.serial(()=>f.archive.composer(f.account,'composerPending',{}))).sessions.length,0);
 }finally{f.close();}
});

function bridgeFixture(f,base='https://gateway.example'){
 const replies=[];
 f.context.Digest={sha256:async value=>crypto.createHash('sha256').update(value).digest('hex')};
 f.context.url={URL:{parseURL:value=>new URL(value)}};
 f.context.webview={WebCookieManager:{fetchCookieSync:()=> 'session=fixture'}};
 f.context.DeviceBinding={cookies:()=> 'session=fixture',capture:async()=>{},clear:async()=>{}};
 for(const name of ['GatewayUrl','CloudScope','DocumentGuard','GatewayHttp','OfflineBridge']){
  const text=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/'+name+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replaceAll('export class','class').replaceAll('export interface','interface');
  vm.runInContext(stripTypeScriptTypes(text)+'\nglobalThis.'+name+'='+name+';',f.context);
 }
 const guard=new f.context.DocumentGuard();guard.navigate(base);
 f.context.window={CodexBridgeNativeOffline:{receive:(_token,value)=>replies.push(value)}};
 const bridge=new f.context.OfflineBridge(f.archive,guard,{getUrl:()=>base+'/',runJavaScript:async script=>vm.runInContext(script,f.context)},'fixture-token');
 const proof={authenticated:true,sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)}};
 bridge.http.json=async()=>proof;
 const send=value=>bridge.enqueue(JSON.stringify({requestId:String(replies.length+1),gatewayId:'a'.repeat(32),identity:'b'.repeat(64),...value}));
 return {bridge,replies,proof,send,guard};
}
test('Harmony archive requires independent gateway proof and rejects page-supplied account identities',async()=>{
 const f=await fixture();try{
  const b=bridgeFixture(f);b.send({type:'auth',status:'valid',identity:'c'.repeat(64)});await new Promise(setImmediate);
  assert.equal(b.replies[0].ok,false);assert.equal(f.sql.prepare('SELECT COUNT(*) AS n FROM accounts').get().n,1);
  b.send({type:'auth',status:'valid'});await new Promise(setImmediate);assert.equal(b.replies[1].ok,true);
  b.send({type:'merge',identity:'c'.repeat(64),sessionId:f.session,clearRevision:'0',syncedAt:200,turns:[]});await new Promise(setImmediate);
  assert.equal(b.replies[2].ok,false);assert.equal(f.sql.prepare('SELECT COUNT(*) AS n FROM sessions').get().n,0);
 }finally{f.close();}
});
test('a verified Harmony online request reads and updates the same local composer record',async()=>{
 const f=await fixture();try{
  const b=bridgeFixture(f),sessionId=f.session;
  const value={draft:{text:'Draft from offline'},outbox:[{id:'queued'}]};
  await f.archive.serial(()=>f.archive.composer(f.account,'composerWrite',{sessionId,revision:0,value}));
  b.send({type:'composerRead',sessionId});await new Promise(setImmediate);
  assert.equal(b.replies[0].value.value.draft.text,'Draft from offline');
  b.send({type:'composerPending',identity:'c'.repeat(64)});await new Promise(setImmediate);
  assert.equal(b.replies[1].ok,false);
  b.send({type:'composerWrite',sessionId,revision:1,value:{draft:null,outbox:[]}});await new Promise(setImmediate);
  assert.equal(b.replies[2].value.applied,true);
  const pending=await f.archive.serial(()=>f.archive.composer(f.account,'composerPending',{}));
  assert.equal(pending.sessions.length,0);
 }finally{f.close();}
});
test('a late Harmony authentication proof cannot reauthorize an account after logout',async()=>{
 const f=await fixture();try{
  const b=bridgeFixture(f);let release;
  b.bridge.http.json=()=>new Promise(resolve=>{release=resolve;});
  b.send({type:'auth',status:'valid'});await new Promise(setImmediate);
  b.send({requestId:'2',type:'auth',status:'loggedOut'});await new Promise(setImmediate);
  release(b.proof);await new Promise(setImmediate);
  assert.equal(f.sql.prepare('SELECT status FROM accounts').get().status,'loggedOut');
  assert(b.replies.some(reply=>reply.ok===false));assert.equal(b.bridge.account,null);
 }finally{f.close();}
});

test('Harmony cloud preview reads the exact valid archive without establishing write authority',async()=>{
 const f=await fixture();try{
  const base='http://127.0.0.1:32123',address='https://'+'a'.repeat(64)+'.cloud.codexbridge.invalid',rawGateway='a'.repeat(32),identity='b'.repeat(64);
  const b=bridgeFixture(f,base);f.context.CloudScope.add({origin:base,archiveOrigin:address,authority:'c'.repeat(32)});
  const gateway=await f.context.CloudScope.gateway(base,rawGateway),account=await f.archive.bind(address,'Cloud',gateway,identity);
  await f.archive.merge(account,{sessionId:f.session,title:'Saved cloud chat',source:'live',syncedAt:100,clearRevision:account.revision,turns:[{id:'turn',questionTime:100,messages:[message('answer','Saved text',1)]}]});
  let calls=0;b.bridge.http.json=async()=>{calls++;throw Error('Must not authenticate to preview');};
  b.send({type:'preview',action:'list'});await new Promise(setImmediate);
  assert.equal(b.replies.at(-1).ok,true);assert.equal(b.replies.at(-1).value.composerWritable,false);assert.equal(b.replies.at(-1).value.sessions[0].title,'Saved cloud chat');
  assert.equal(b.bridge.account,null);assert.equal(calls,0);
  b.send({type:'preview',action:'composerWrite',sessionId:f.session,value:{draft:{text:'No'}}});await new Promise(setImmediate);assert.equal(b.replies.at(-1).ok,false);
  b.send({type:'preview',action:'list',identity:'d'.repeat(64)});await new Promise(setImmediate);assert.equal(b.replies.at(-1).ok,false);
  await f.archive.status(account,'loggedOut');b.send({type:'preview',action:'list'});await new Promise(setImmediate);assert.equal(b.replies.at(-1).ok,false);
  assert.equal(calls,0);
 }finally{f.close();}
});

test('self-hosted handoff links the existing archive only after fresh native identity verification',async()=>{
 const f=await fixture();try{
  const b=bridgeFixture(f);let target='http://192.168.1.2:8787';b.bridge.route=()=>target;
  const old=await f.archive.forAddress('https://gateway.example');assert.ok(old);
  await b.bridge.move('https://gateway.example');const linked=await f.archive.forAddress(target);assert.equal(linked.id,old.id);
  target='https://other.example';b.bridge.http.json=async()=>({...b.proof,sessionSync:{...b.proof.sessionSync,identity:'c'.repeat(64)}});
  await assert.rejects(b.bridge.move('https://gateway.example'));assert.equal(await f.archive.forAddress(target),null);
 }finally{f.close();}
});

test('a retained record has one last verified channel across migration, switching and removal',async()=>{
 const f=await fixture();
 try{
  await f.merge({turns:[{id:'t',questionTime:1,messages:[message('a','A',0)]}]});
  const bind=url=>f.archive.bind(url,'Computer',f.account.gateway,f.account.identity);
  const local='http://192.168.1.9:8787',domain='https://custom.example',tunnel='https://temporary.example/d/'+'d'.repeat(32);
  await bind(local);await bind(domain);await bind(tunnel);await bind(local);
  f.sql.exec('DROP TABLE archive_channels');
  await f.archive.init();
  const current=async()=>(await f.archive.available())[0].summary('zh').split('\n')[0];
  assert.equal(await current(),'192.168.1.9:8787');
  await bind(tunnel);assert.equal(await current(),'temporary.example');
  for(const url of [local,domain,tunnel,'https://gateway.example'])await f.archive.unlinkRoute(url);
  assert.equal(await current(),'temporary.example（已移除）');
  assert.equal(await f.archive.forAddress(tunnel),null);
  const [saved]=await f.archive.available();
  assert.equal((await f.archive.page(saved,f.session,{})).rows.length,1);
 }finally{f.close();}
});

test('only complete same-turn archive prefixes survive a verified version advance',async()=>{
 for(const scenario of ['verified','missing','different-turn','wrong-version','late']){
  const f=await fixture();
  try{
   const key='running',first='一'.repeat(16000),second='🪐'.repeat(16000);
   const old={...message(key,'一',1,{truncated:true,bodyChars:32001}),bodyParts:{
    0:{offset:0,text:first,next:16000},16000:{offset:16000,text:second,next:32000},32000:{offset:32000,text:'x',next:null}
   }};
   if(scenario==='missing')delete old.bodyParts[16000];
   await f.merge({turns:[{id:'turn',questionTime:1,messages:[old]}]});
   const fresh={...message(key,'一',1,{truncated:true,bodyChars:32002}),version:'v2',
    reuseBody:{version:scenario==='wrong-version'?'other':'v1',before:32000}};
   const next={id:scenario==='different-turn'?'other':'turn',questionTime:1,messages:[fresh]};
   const retained=await f.merge({turns:[next],syncedAt:scenario==='late'?50:101});
   const read=offset=>f.archive.page(f.account,f.session,{mode:'body',key,offset,version:'v2'});
   if(scenario!=='verified'){
    assert.equal(retained?.[key],undefined);
    assert.equal(await read(0),null);continue;
   }
   assert.equal(retained[key],32000);
   assert.equal((await read(0)).text,first);assert.equal((await read(16000)).text,second);
   assert.equal(await read(32000),null);
   await f.merge({turns:[{...next,messages:[{...fresh,bodyPart:{offset:32000,text:'x!',next:null}}]}],syncedAt:102});
   assert.equal((await read(32000)).text,'x!');
   assert.equal(await f.archive.hasGaps(f.account,f.session),false);
  }finally{f.close();}
 }
});
