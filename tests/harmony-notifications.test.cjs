'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),crypto=require('node:crypto');
const {stripTypeScriptTypes}=require('node:module');
function fixture(){
 const saved=new Map(),posted=[],requests=[],cookieReads=[],timers=new Map();let serial=0,cookieError=null,cookie='session=fixture',streamStatus=200,inboxStatus=200,auth={authenticated:true,sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)}},reply={enabled:true,streamId:'fixture-stream',cursor:10,events:[],longPoll:60,revision:'c'.repeat(32)},permission=0,receive;
 const context=vm.createContext({Error,CloudDiagnostics:{record:()=>{}},url:{URL:{parseURL:value=>new URL(value)}},clearTimeout:id=>timers.delete(id),setTimeout:callback=>{timers.set(++serial,callback);return serial;},util:{TextEncoder:class{encodeInto(value){return new TextEncoder().encode(value);}},TextDecoder:{create:()=>({decodeToString:data=>new TextDecoder().decode(data)})}},Digest:{sha256:async data=>crypto.createHash('sha256').update(data).digest('hex')},
  preferences:{getPreferences:async()=>({getSync:(key,fallback)=>saved.get(key)??fallback,putSync:(key,value)=>saved.set(key,value),deleteSync:key=>saved.delete(key),flush:async()=>{}})},
  DeviceBinding:{cookies:base=>{
    cookieReads.push(base);
    if(cookieError)throw cookieError;
    if(!base)throw Object.assign(new Error('No valid cookie found for the specified URL'),{code:17100002});
    return cookie;
  }},GatewayHttp:class{
    cancel(){this.stop?.();}
    async request(base,path,_cookie,_limit,consume,body,headers){requests.push({base,path,body,headers});if(body!==undefined)return {status:inboxStatus};if(streamStatus!==200){consume(new TextEncoder().encode('{"error":"Unavailable"}\n').buffer);return {status:streamStatus};}receive=consume;return new Promise(resolve=>{this.stop=()=>{receive=null;resolve({status:200});};receive(new TextEncoder().encode('data: changed\n\n').buffer);});}
    async json(base,path){requests.push({base,path});if(path==='/api/auth')return auth;if(inboxStatus!==200)throw new Error('网关请求失败 '+inboxStatus);return await reply;}
  },
  notificationManager:{isNotificationEnabled:async()=>true,SlotType:{SOCIAL_COMMUNICATION:1},ContentType:{NOTIFICATION_CONTENT_BASIC_TEXT:0},requestEnableNotification:async()=>{permission++;},publish:async request=>posted.push(request),cancel:async()=>{}},
  bundleManager:{BundleFlag:{GET_BUNDLE_INFO_DEFAULT:0},getBundleInfoForSelfSync:()=>({name:'io.github.fixture'})},wantAgent:{getWantAgent:async value=>value,OperationType:{START_ABILITY:0},WantAgentFlags:{UPDATE_PRESENT_FLAG:0}}
 });
 const gateway=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/GatewayUrl.ets','utf8').replace(/^import .*;\r?\n/gm,'').replaceAll('export class','class');
 vm.runInContext(stripTypeScriptTypes(gateway),context);
 const identity=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/PushIdentity.ets','utf8').replace(/^import .*;\r?\n/gm,'').replace('export class','class');
 vm.runInContext(stripTypeScriptTypes(identity),context);
 const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/TaskNotifications.ets','utf8').replace(/^import .*;\r?\n/gm,'').replace('export class','class');
 vm.runInContext(stripTypeScriptTypes(source)+';globalThis.TaskNotifications=TaskNotifications;',context);
 const notifications=new context.TaskNotifications(),flush=()=>new Promise(setImmediate);
 return {notifications,saved,posted,requests,cookieReads,timers,flush,permission:()=>permission,cookie:value=>cookie=value,cookieError:value=>cookieError=value,status:value=>streamStatus=value,inboxStatus:value=>inboxStatus=value,auth:value=>auth=value,reply:value=>reply=value,
  async tick(){assert.equal(timers.size,1);const [id,callback]=timers.entries().next().value;timers.delete(id);callback();await flush();},
  configure:()=>notifications.configure({gateway:'a'.repeat(32),identity:'b'.repeat(64)},'https://gateway.example',cookie),
  async change(){assert(receive);receive(new TextEncoder().encode('data: changed\n\n').buffer);await flush();}};
}
test('Harmony update notices wait for a bound gateway and a captured credential',async()=>{
 const f=fixture();
 await f.notifications.init({});
 f.notifications.updatesEnabled=()=>true;
 f.notifications.recover();
 f.notifications.visibility(true);
 f.cookie('');
 f.configure();
 await f.flush();
 assert.deepEqual(f.cookieReads,[]);
 assert.deepEqual(f.requests,[]);

 f.cookie('session=fixture');
 f.configure();
 await f.flush();
 assert.equal(f.notifications.enabled(),false);
 assert.equal(f.requests[0].path,'/api/auth');
 assert.ok(f.requests.some(row=>row.path==='/api/updates'));
 const reads=f.cookieReads.length,requests=f.requests.length;
 f.notifications.detach();
 f.notifications.recover();
 await f.flush();
 assert.equal(f.cookieReads.length,reads);
 assert.equal(f.requests.length,requests);
});
test('Harmony foreground recovery safely pauses on Cookie API errors and resumes with the same binding',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 const saved=JSON.stringify([...f.saved]),requests=f.requests.length;
 f.cookieError(Object.assign(Error('Web engine unavailable'),{code:17100001}));
 assert.doesNotThrow(()=>f.notifications.recover());await f.flush();
 f.notifications.visibility(false);assert.doesNotThrow(()=>f.notifications.visibility(true));await f.flush();
 assert.equal(f.requests.length,requests);assert.equal(f.timers.size,0);assert.equal(JSON.stringify([...f.saved]),saved);
 f.cookieError(null);f.cookie('session=changed');f.notifications.recover();await f.flush();
 assert.equal(f.requests.length,requests);assert.equal(f.posted.length,0);
 f.cookie('session=fixture');f.notifications.recover();await f.flush();assert(f.requests.length>requests);f.notifications.detach();
});
test('Harmony foreground notifications baseline old events, resume incrementally and retain only binding hashes',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();assert.equal(f.requests.length,0);await f.notifications.enable(true);await f.flush();
 assert.equal(f.permission(),1);assert.equal(f.posted.length,0);assert.match(f.requests[0].path,/api\/auth/);
 f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Completed',body:'Result ready',unread:true}],longPoll:60,revision:'c'.repeat(32)});
 assert.equal(f.timers.size,0);
 await f.change();assert.equal(f.posted.length,1);assert.match(f.requests.at(-1).path,/\?after=10$/);assert.equal(f.posted[0].appMessageId.length,64);assert.equal(f.posted[0].isAlertOnce,true);
 assert.equal([...f.saved.values()].some(value=>String(value).includes('session=fixture')),false);
 f.notifications.visibility(false);assert.equal(f.timers.size,0);const count=f.requests.length;await f.flush();assert.equal(f.requests.length,count);
 f.notifications.visibility(true);await f.flush();assert.equal(f.posted.length,1);f.notifications.detach();
});
test('Harmony falls back only for absent subscriptions and preserves legacy notification checkpoints',async()=>{
 for(const status of [404,405,501]){
  const f=fixture();f.status(status);await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
  const checkpoint=()=>JSON.parse(f.saved.get('checkpoint:direct:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb')||'{}');
  assert.equal(checkpoint().cursor,10,`HTTP ${status} still loads the initial legacy inbox`);assert.equal(f.posted.length,0);
  f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Completed',unread:true}],longPoll:60,revision:'d'.repeat(32)});
  await f.tick();assert.equal(f.posted.length,1);assert.equal(checkpoint().cursor,11);
  assert.match(f.requests.at(-1).path,/after=10&wait=60&streamId=fixture-stream&revision=c{32}$/);
  assert.equal(f.requests.filter(row=>row.path==='/api/updates').length,1,'Legacy polling does not reprobe a known absent stream');
  f.reply({enabled:true,streamId:'fixture-stream',cursor:12,events:[{sequence:12,unread:false}],longPoll:60,revision:'e'.repeat(32)});
  await f.tick();assert.equal(f.posted.length,1,'Already read events never alert on fallback');assert.equal(checkpoint().cursor,12);
  f.notifications.visibility(false);assert.equal(f.timers.size,0);f.notifications.detach();
 }
});
test('Harmony refuses subscription authentication failures and retries temporary failures as subscriptions',async()=>{
 for(const status of [401,403]){
  const f=fixture();f.status(status);await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
  assert.equal(f.requests.some(row=>row.path.startsWith('/api/mobile/events')),false);assert.equal(f.timers.size,0);f.notifications.detach();
 }
 const f=fixture();f.status(500);await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 assert.equal(f.requests.some(row=>row.path.startsWith('/api/mobile/events')),false);
 f.status(200);await f.tick();assert.equal(f.requests.filter(row=>row.path==='/api/updates').length,2);assert.equal(f.timers.size,0);f.notifications.detach();
});
test('Harmony fallback stops on inbox authentication rejection and drops late results after detach',async()=>{
 for(const status of [401,403]){
  const f=fixture();f.status(404);f.inboxStatus(status);await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
  assert.equal(f.timers.size,0,'An expired legacy login requires a new binding');f.notifications.detach();
 }
 const f=fixture();f.status(404);await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 let resolve;f.reply(new Promise(done=>resolve=done));await f.tick();f.notifications.detach();
 resolve({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Late',unread:true}]});await f.flush();
 assert.equal(f.posted.length,0);assert.equal(JSON.parse(f.saved.get('checkpoint:direct:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb')).cursor,10);assert.equal(f.timers.size,0);
});
test('Harmony drops late notification reads after logout and refuses a replaced gateway identity',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 let resolve;f.reply(new Promise(done=>resolve=done));const tick=f.change();await f.flush();f.cookie('');f.notifications.detach();
 resolve({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Late'}]});await tick;assert.equal(f.posted.length,0);assert.equal(f.timers.size,0);
 f.cookie('session=other');f.auth({authenticated:true,sessionSync:{version:1,gatewayId:'d'.repeat(32),identity:'b'.repeat(64)}});f.configure();await f.flush();
 assert.equal(f.requests.at(-1).path,'/api/auth');assert.equal(f.timers.size,0);f.notifications.detach();
});

test('Harmony notification taps carry an opaque local route and retain the original chat',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Ready',threadId:'12345678-1234-4234-9234-123456789012',host:'local'}]});
 await f.change();assert.equal(f.posted.length,1);
 const want=f.posted[0].wantAgent.wants[0],key=want.parameters.bridgeNotification;
 assert.deepEqual(Object.keys(want.parameters),['bridgeNotification']);
 const route=f.notifications.route(key);assert.equal(route.thread,'12345678-1234-4234-9234-123456789012');
 assert.equal(route.base,'https://gateway.example');assert.equal(route.identity,'b'.repeat(64));
 assert.equal(f.notifications.route('https://untrusted.example'),null);f.notifications.detach();
});
test('Harmony cloud notifications survive a loopback grant replacement without replaying the inbox',async()=>{
 const f=fixture(),archiveOrigin='https://'+'a'.repeat(64)+'.cloud.codexbridge.invalid';await f.notifications.init({});
 f.auth({authenticated:true,notifications:true});
 const source={origin:'http://127.0.0.1:32123',authority:'a'.repeat(32),archiveOrigin,profile:'profile',binding:'binding',name:'computer'};
 f.cookie('cloud:'+source.authority);f.notifications.configureCloud(source);await f.notifications.enable(true);await f.flush();
 f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Ready'}]});await f.change();assert.equal(f.posted.length,1);
 f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[]});
 f.cookie('cloud:'+'c'.repeat(32));f.notifications.configureCloud({...source,origin:'http://127.0.0.1:32124',authority:'c'.repeat(32)});await f.flush();
 f.reply({enabled:true,streamId:'fixture-stream',cursor:12,events:[{sequence:12,title:'Next'}]});await f.change();
 assert.equal(f.posted.length,2);assert.equal(f.notifications.route(f.posted[1].appMessageId).base,archiveOrigin);
 assert.equal([...f.saved.values()].some(value=>String(value).includes('http://127.0.0.1:')),false);f.notifications.detach();
});

test('verified self-hosted handoff preserves enabled state and unread cursor across a derived cookie',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 f.cookie('session=derived-route');f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Ready after switch',unread:true}]});
 await f.notifications.move('http://192.168.1.2:8787','session=derived-route');await f.flush();
 assert.equal(f.notifications.enabled(),true);assert.equal(f.permission(),1);assert.equal(f.posted.length,1);
 assert.ok(f.requests.some(r=>r.base==='http://192.168.1.2:8787'&&r.path==='/api/mobile/events?after=10'));
 f.notifications.detach();
});

test('a different gateway or account cannot inherit self-hosted notification settings on handoff',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 f.auth({authenticated:true,sessionSync:{version:1,gatewayId:'f'.repeat(32),identity:'b'.repeat(64)}});
 await f.notifications.move('https://foreign.example','session=fixture');await f.flush();
 assert.equal(f.requests.some(r=>r.base==='https://foreign.example'&&r.path.startsWith('/api/mobile/events')),false);
 f.notifications.detach();
});

test('Harmony update catch-up is independent of task opt-in and never advances task sequence itself',async()=>{
 const f=fixture(),updates=[];await f.notifications.init({});
 f.notifications.updatesEnabled=()=>true;f.notifications.appUpdate=value=>updates.push(value);
 f.reply({enabled:true,streamId:'fixture-stream',cursor:10,events:[],appUpdate:{schema:1,platform:'HarmonyOS',releases:[]}});f.configure();await f.flush();
 assert.equal(updates.length,1);assert.match(f.requests.at(-1).path,/appUpdates=1/);assert.equal(f.posted.length,0);
 const checkpoint=[...f.saved.entries()].filter(([k])=>k.startsWith('checkpoint:'));
 await f.notifications.postUpdate('2.2.4');assert.equal(f.posted.length,1);assert.equal(f.notifications.route(f.posted[0].appMessageId).appUpdate,true);
 assert.deepEqual([...f.saved.entries()].filter(([k])=>k.startsWith('checkpoint:')),checkpoint);
 f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,kind:'attention',title:'Needs attention'}],appUpdate:{schema:1,platform:'HarmonyOS',releases:[]}});
 await f.change();assert.equal(f.posted.length,1,'Task notifications remain disabled');
 f.notifications.visibility(false);await f.flush();const count=f.requests.length;await f.flush();assert.equal(f.requests.length,count);f.notifications.detach();
});

test('Harmony interrupted update delivery is not acknowledged as shown',async()=>{
 const f=fixture();await f.notifications.init({});f.notifications.updatesEnabled=()=>true;f.configure();await f.flush();
 const posted=f.notifications.postUpdate('2.2.4').then(()=>true,()=>false);
 await Promise.resolve();f.notifications.visibility(false);
 assert.equal(await posted,false);assert.equal(f.posted.length,0);f.notifications.detach();
});

test('Harmony home summaries and notification history retain only current authenticated results',async()=>{
 const f=fixture(),summaries=[];await f.notifications.init({});f.notifications.summary=(base,row)=>summaries.push({base,row});f.configure();await f.notifications.enable(true);await f.flush();
 const before=summaries.length;f.reply({enabled:true,streamId:'fixture-stream',cursor:11,clients:[{id:'codex',enabled:true,unread:1}],events:[{sequence:11,title:'Finished',body:'File ready',threadId:'12345678-1234-4234-9234-123456789012',host:'local'}]});
 await f.change();assert.equal(summaries.length,before+1);assert.equal(summaries.at(-1).row.clients[0].unread,1);
 const history=f.notifications.history();assert.equal(history.length,1);assert.equal(history[0].title,'Finished');assert.equal(history[0].body,'File ready');assert.equal(typeof history[0].time,'number');assert.equal(history[0].key.length,64);
 assert.equal(JSON.stringify(history).includes('session=fixture'),false);
 let release;f.reply(new Promise(resolve=>release=resolve));const pending=f.change();await f.flush();f.notifications.detach();const count=summaries.length;
 release({clients:[{id:'codex',enabled:true,unread:97}],events:[]});await pending;assert.equal(summaries.length,count);assert.equal(f.notifications.history().length,1);
});

test('global task preference can be set before login and retains per-source choices',async()=>{
 const f=fixture();await f.notifications.init({});await f.notifications.enableTasks(true);await f.flush();
 assert.equal(f.notifications.tasksEnabled(),true);assert.equal(f.requests.length,0);
 f.configure();await f.flush();assert.equal(f.notifications.enabled(),true);
 await f.notifications.enableSource(false);assert.equal(f.notifications.enabled(),false);
 await f.notifications.enableTasks(false);await f.notifications.enableTasks(true);
 assert.equal(f.notifications.enabled(),false,'global switch must not reset source opt-out');
 await f.notifications.enableSource(true);assert.equal(f.notifications.enabled(),true);f.notifications.detach();
});
test('an existing notification opt-in migrates to the home switch without overriding an explicit opt-out',async()=>{
 const f=fixture();f.saved.set('enabled:https://gateway.example',true);await f.notifications.init({});f.configure();await f.flush();
 assert.equal(f.saved.get('tasks-enabled'),true);f.notifications.detach();assert.equal(f.notifications.tasksEnabled(),true);
 await f.notifications.enableTasks(false);f.configure();await f.flush();assert.equal(f.notifications.enabled(),false);f.notifications.detach();
});
test('server inbox is readable with alerts disabled and never emits old notifications',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();
 f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Earlier task',createdAt:1700000000,threadId:'12345678-1234-4234-9234-123456789012',host:'local'}]});
 const data=await f.notifications.inbox();assert.equal(data.rows.length,1);assert.equal(data.rows[0].title,'Earlier task');
 assert.equal(data.rows[0].time,1700000000000);assert.equal(f.posted.length,0);
 assert.equal([...f.saved.keys()].some(key=>key.startsWith('checkpoint:')),false);
 assert.equal(JSON.stringify(data.rows).includes('session=fixture'),false);f.notifications.detach();
});
test('inbox ignores late results after identity loss and clear needs current CSRF proof',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();
 let done;f.reply(new Promise(resolve=>done=resolve));const reading=f.notifications.inbox();await f.flush();f.notifications.detach();
 done({enabled:true,streamId:'fixture-stream',cursor:1,events:[{sequence:1,title:'Late'}]});await assert.rejects(reading);assert.equal(f.notifications.history().length,0);
 f.configure();f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Done'}]});
 const data=await f.notifications.inbox();await assert.rejects(f.notifications.clearInbox(data));assert.equal(f.requests.some(row=>row.body),false);
 f.auth({authenticated:true,csrf:'test-csrf',sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)}});
 await f.notifications.clearInbox(data);const post=f.requests.find(row=>row.body);
 assert.deepEqual(JSON.parse(post.body),{provider:'all',streamId:'fixture-stream',through:11});assert.equal(post.headers['X-CSRF-Token'],'test-csrf');
 assert.equal((await f.notifications.inbox()).rows.length,0);assert.equal(f.notifications.history().length,0);f.notifications.detach();
});

test('reading a full server inbox retains every route without evicting delivered notifications',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();
 f.reply({enabled:true,streamId:'fixture-stream',cursor:200,events:Array.from({length:200},(_,i)=>({sequence:i+1,title:'Task '+i,threadId:'12345678-1234-4234-9234-123456789012',host:'local'}))});
 const before=[...f.saved.entries()],data=await f.notifications.inbox();
 assert.equal(data.rows.length,200);assert.equal(new Set(data.rows.map(r=>r.key)).size,200);
 for(const row of data.rows){assert.equal(row.thread,'12345678-1234-4234-9234-123456789012');assert.equal(row.gateway,'a'.repeat(32));assert.equal(row.identity,'b'.repeat(64));}
 assert.deepEqual([...f.saved.entries()],before);assert.equal(f.posted.length,0);f.notifications.detach();
});

test('system push enrollment uses fresh direct auth and never widens notification-only cloud grants',async()=>{
 const f=fixture(),registered=[];await f.notifications.init({});f.notifications.registerPush=(...args)=>registered.push(args);
 f.configure();await f.notifications.enable(true);await f.flush();assert.equal(registered.length,1);
 assert.equal(registered[0][0],'direct:'+'a'.repeat(32)+':'+'b'.repeat(64));assert.equal(registered[0][4](),true);
 f.notifications.visibility(false);assert.equal(registered[0][4](),false);
 f.notifications.visibility(true);f.auth({authenticated:true,notifications:true});f.cookie('cloud:'+'a'.repeat(32));
 f.notifications.configureCloud({origin:'http://127.0.0.1:32123',authority:'a'.repeat(32),archiveOrigin:'https://'+'a'.repeat(64)+'.cloud.codexbridge.invalid',profile:'profile',binding:'binding',name:'computer'});
 await f.flush();assert.equal(registered.length,1);f.notifications.detach();
});
test('push tap resolves only an existing authenticated event in its saved source and current stream',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 const route=crypto.createHash('sha256').update(f.notifications.sourceKey()).digest('hex');
 const thread='12345678-1234-4234-9234-123456789012';
 f.reply({enabled:true,streamId:'fixture-stream',cursor:12,events:[{sequence:12,threadId:thread,host:'local',title:'Ready'}]});
 assert.equal(await f.notifications.pushRoute('f'.repeat(64),'fixture-stream',12),null);
 assert.equal(await f.notifications.pushRoute(route,'wrong-stream',12),null);
 assert.equal(await f.notifications.pushRoute(route,'fixture-stream',99),null);
 const resolved=await f.notifications.pushRoute(route,'fixture-stream',12);assert.equal(resolved.thread,thread);
 const expected=crypto.createHash('sha256').update(route+':fixture-stream:12').digest('hex');assert.equal(resolved.key,expected);
 f.auth({authenticated:true,sessionSync:{gatewayId:'d'.repeat(32),identity:'b'.repeat(64)}});
 await assert.rejects(f.notifications.pushRoute(route,'fixture-stream',12));f.notifications.detach();
});

function pageFixture() {
 const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/pages/Index.ets','utf8');
 function methods(start,end) {
  const a=source.indexOf('  private '+start), b=source.indexOf('  private '+end,a);
  assert.ok(a>=0 && b>a);return source.slice(a,b);
 }
 const code=methods('notificationSources()', 'openSettings()')+methods('chooseInboxSource()', 'closeMenu()')+
   methods('async receiveAppUpdate(', 'activeNotifications()')+methods('networkChanged()', 'closeCloud()');
 const calls=[],identity='direct:gateway:user';
 class Receiver {
  constructor(key=identity){this.key=key;}
  sourceKey(){return this.key;}
  directOrigin(){return 'live';}
  recover(){calls.push(this.key);}
  detach(){this.detached=true;}
  async init(){}
  configure(account){this.key='direct:'+account.gateway+':'+account.identity;}
  tasksEnabled(){return true;}
  sourceEnabled(){return true;}
 }
 const context=vm.createContext({getContext:()=>({}),notificationManager:{isNotificationEnabled:async()=>true},
  clearTimeout(){},setTimeout(callback){callback();return 1;},TaskNotifications:Receiver,
  DeviceBinding:{cookies:base=>{if(base==='unavailable')throw Error('ArkWeb not ready');return 'session=fixture';}},
  GatewayHttp:class{async json(base){return {authenticated:base!=='revoked',sessionSync:{gatewayId:base,identity:'user'}};}}});
 const Page=vm.runInContext(stripTypeScriptTypes('class Index { '+code+' }')+';Index',context);
 const page=new Page(),addresses=[];
 Object.assign(page,{appForeground:true,ready:true,inboxOpen:true,sourceRows:[],inboxRevision:0,sourceRevision:0,directRevision:0,
  directNotices:new Map(),cloudNotices:new Map(),notifications:new Receiver(),activeOrigin:'live',
  store:{list:()=>addresses,name:key=>key},archive:{serial:fn=>fn(),forAddress:base=>({gateway:base,identity:'user',status:'valid'})},
  cloud:{directory:()=>({}),route:()=>null,networkChanged(){}},network:{available:true,epoch:'new'},
  channel:{check(){},enroll(){}},connectUpdateReceiver(){},notificationTap(){},refreshCloudNotifications(){},
  animate:fn=>fn(),getUIContext:()=>({animateTo:(_,fn)=>fn()}),updateNotices:{enabled:()=>true,enable:async()=>{},pending:()=>null}});
 return {page,Receiver,calls,addresses};
}
test('Harmony recovers the active, saved direct and cloud receivers on route or update preference changes',async()=>{
 const {page,Receiver,calls}=pageFixture();
 page.directNotices.set('second',new Receiver('direct:second:user'));page.cloudNotices.set('paired',new Receiver('cloud'));
 page.refreshDirectNotifications=()=>{};page.networkChanged();
 const expected=['direct:second:user','direct:gateway:user','cloud'];
 assert.deepEqual(calls,expected);calls.length=0;await page.toggleUpdateNotices();assert.deepEqual(calls,expected);
});
test('a transient ArkWeb error does not strand the other saved computers or retain a revoked receiver',async()=>{
 const {page,addresses,Receiver}=pageFixture();
 addresses.push('unavailable','revoked','second','third','fourth');const old=new Receiver();
 page.directNotices.set('revoked',old);
 await page.refreshDirectNotifications();
 assert.deepEqual([...page.directNotices.keys()].sort(),['fourth','second','third']);assert.equal(old.detached,true);
});
test('switching to an offline notification source invalidates late reads, and Refresh reconnects it',async()=>{
 const {page,Receiver}=pageFixture();let resolve;
 page.notifications.inbox=()=>new Promise(done=>resolve=done);
 const read=page.readInbox('live');await page.readInbox('offline');resolve({rows:['wrong device']});await read;
 assert.equal(page.inboxRows.length,0);assert.equal(page.inboxSnapshot,null);assert.match(page.inboxError,/暂未连接/);
 const saved=new Receiver('direct:offline:user');saved.inbox=async()=>({rows:['offline recovered']});
 page.refreshDirectNotifications=async()=>page.directNotices.set('offline',saved);
 await page.readInbox('offline',true);assert.equal(page.inboxRows[0],'offline recovered');
 page.sourceRows=[{key:'live'},{key:'offline'}];page.closeInbox();assert.equal(page.inboxSource,'');assert.equal(page.inboxOpen,true);
 page.closeInbox();assert.equal(page.inboxOpen,false);
});
test('a delayed clear confirmation cannot clear another account at the same address',async()=>{
 const {page}=pageFixture();let cleared=0,confirm;
 page.notifications.inbox=async()=>({rows:['first account']});page.notifications.clearInbox=async()=>cleared++;
 page.L=s=>s;page.c=s=>s;page.getUIContext=()=>({getPromptAction:()=>({showDialog:()=>new Promise(done=>confirm=done)})});
 await page.readInbox('live');const action=page.clearInbox();page.notifications.key='direct:gateway:replacement';
 confirm({index:1});await action;assert.equal(cleared,0);
});
test('pending foreground notice waits for settings to close when system permission is denied',async()=>{
 const {page}=pageFixture();page.inboxOpen=false;page.settingsOpen=true;let shown=0;
 const row={version:'2.2.4'};
 page.updateNotices={receive:async()=>{},pending:()=>shown?null:row,latest:()=>row,shown:async()=>shown++};
 page.notifications.postUpdate=async()=>{throw Error('denied');};
 await assert.rejects(page.receiveAppUpdate({},page.notifications),/denied/);
 assert.equal(shown,0);assert.equal(page.latestVersion,row.version);
 page.closeSettings();assert.equal(page.releaseNotice,row);assert.equal(shown,1);
 page.closeReleaseNotice();page.showPendingUpdate();assert.equal(page.releaseNotice,null);
});
test('a rejected event snapshot stops a live Harmony stream until an explicit retry',async()=>{
 for(const code of [401,403]){
  const f=fixture();f.inboxStatus(code);await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
  assert.equal(f.timers.size,0,'a rejected inbox must not loop through the subscription endpoint');
  assert.equal(f.notifications.status,'请重新登录');
  f.inboxStatus(200);f.notifications.recover();await f.flush();
  assert.equal(f.notifications.status,'已连接');assert.equal(f.posted.length,0);
  f.inboxStatus(500);await f.change();assert.equal(f.notifications.status,'正在重试');
  f.inboxStatus(200);await f.tick();assert.equal(f.notifications.status,'已连接');f.notifications.detach();
 }
});
test('a late event read from the previous binding cannot cancel the new Harmony stream',async()=>{
 const f=fixture();await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 let reject;f.reply(new Promise((_,fail)=>reject=fail));await f.change();
 f.reply({enabled:true,streamId:'new-stream',cursor:0,events:[]});f.notifications.recover();await f.flush();
 reject(Error('网关请求失败 403'));await f.flush();
 assert.equal(f.timers.size,0);assert.equal(f.notifications.status,'已连接');
 await f.change();f.notifications.detach();
});

function handoffFixture({allowed=true,denied=false}={}) {
 const releases=[],requests=[],closed=[];
 const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/NotificationHandoff.ets','utf8')
   .replace(/^import .*;\r?\n/gm,'').replace('export class','class');
 const context=vm.createContext({notificationManager:{isNotificationEnabledSync:()=>allowed},
  backgroundTaskManager:{requestSuspendDelay(reason,expired){
   if(denied)throw Error('quota');
   requests.push(expired);return {requestId:requests.length,actualDelayTime:180000};
  },cancelSuspendDelay:id=>releases.push(id)}});
 const Handoff=vm.runInContext(stripTypeScriptTypes(source)+';NotificationHandoff',context),handoff=new Handoff();
 return {handoff,requests,releases,closed,pause:(receivers,enabled=true)=>handoff.pause(receivers,enabled,()=>closed.push(true))};
}

test('Harmony background delivery keeps only authenticated task streams and finishes the first batch once',async()=>{
 const f=fixture(),h=handoffFixture(),snapshots=[],updates=[],registrations=[];
 await f.notifications.init({});f.notifications.summary=(base,data)=>snapshots.push(data);
 f.notifications.updatesEnabled=()=>true;f.notifications.appUpdate=data=>updates.push(data);f.notifications.registerPush=(...args)=>registrations.push(args);
 f.configure();await f.notifications.enable(true);await f.flush();
 h.pause([f.notifications]);assert.equal(h.requests.length,1);assert.equal(registrations.at(-1)[4](),false);
 const before=snapshots.length,streamCount=f.requests.filter(r=>r.path==='/api/updates').length;
 f.reply({enabled:true,streamId:'fixture-stream',cursor:10,events:[],appUpdate:{}});await f.change();
 assert.equal(h.releases.length,0);assert.equal(snapshots.length,before);assert.equal(updates.length,0);
 await assert.rejects(f.notifications.inbox());await assert.rejects(f.notifications.postUpdate('2.2.5'));
 f.reply({enabled:true,streamId:'fixture-stream',cursor:12,events:[{sequence:11,unread:false},{sequence:12,title:'Background event'}]});
 await f.change();assert.equal(f.posted.length,1);assert.equal(f.notifications.history()[0].sequence,12);
 assert.deepEqual(h.releases,[1]);assert.equal(h.closed.length,1);assert.equal(f.timers.size,0);
 assert.equal(f.requests.filter(r=>r.path==='/api/updates').length,streamCount);
 assert.equal(f.requests.at(-1).path,'/api/mobile/events?after=10');
 f.reply({enabled:true,streamId:'fixture-stream',cursor:12,events:[]});f.notifications.visibility(true);await f.flush();
 assert.match(f.requests.at(-1).path,/after=12/);assert.equal(f.posted.length,1);
 h.requests[0]();assert.deepEqual(h.releases,[1]);await f.change();f.notifications.detach();
});
test('Harmony direct and cloud notifications share one transient task, expiry discards late responses',async()=>{
 const direct=fixture(),cloud=fixture(),h=handoffFixture();
 await direct.notifications.init({});direct.configure();await direct.notifications.enable(true);
 await cloud.notifications.init({});cloud.auth({authenticated:true,notifications:true});cloud.cookie('cloud:'+'a'.repeat(32));
 cloud.notifications.configureCloud({origin:'http://127.0.0.1:32123',authority:'a'.repeat(32),archiveOrigin:'https://'+'a'.repeat(64)+'.cloud.codexbridge.invalid',profile:'profile',binding:'binding',name:'computer'});
 await cloud.notifications.enable(true);await cloud.flush();
 h.pause([direct.notifications,cloud.notifications]);assert.equal(h.requests.length,1);
 cloud.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Cloud event'}]});await cloud.change();
 assert.equal(cloud.posted.length,1);assert.equal(h.releases.length,0);
 let resolve;direct.reply(new Promise(done=>resolve=done));await direct.change();
 h.requests[0]();resolve({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Late'}]});await direct.flush();
 assert.equal(direct.posted.length,0);assert.deepEqual(h.releases,[1]);assert.equal(h.closed.length,1);
 direct.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Catch-up'}]});
 direct.notifications.visibility(true);await direct.flush();assert.equal(direct.posted.length,1);
 h.pause([direct.notifications]);h.requests[0]();assert.deepEqual(h.releases,[1]);
 h.handoff.end();assert.deepEqual(h.releases,[1,2]);direct.notifications.detach();
});
test('Harmony never retries after background failure, denied quota, disabled alerts or expired credentials',async()=>{
 for(const mode of ['quota','permission','off','source','replaced','updates','disconnect','rejected']){
  const f=fixture(),h=handoffFixture({allowed:mode!=='permission',denied:mode==='quota'});
  await f.notifications.init({});f.notifications.updatesEnabled=()=>true;f.configure();
  if(mode!=='updates')await f.notifications.enable(true);
  if(mode==='source')await f.notifications.enableSource(false);
  await f.flush();if(mode==='replaced')f.cookie('session=replaced');
  h.pause([f.notifications],mode!=='off');
  if(mode==='disconnect'||mode==='rejected'){
   f.inboxStatus(mode==='disconnect'?500:403);await f.change();assert.deepEqual(h.releases,[1]);
  }else assert.equal(h.requests.length,0);
  const n=f.requests.length;f.notifications.recover();await f.flush();assert.equal(f.requests.length,n);
  assert.equal(f.posted.length,0);assert.equal(h.closed.length,1);assert.equal(f.timers.size,0);
  f.notifications.detach();
 }
});
test('Harmony hands off an existing legacy long poll without starting another one',async()=>{
 const f=fixture(),h=handoffFixture();f.status(404);await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 let release;f.reply(new Promise(done=>release=done));await f.tick();
 assert.match(f.requests.at(-1).path,/wait=60/);const n=f.requests.length;h.pause([f.notifications]);assert.equal(h.requests.length,1);
 release({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,title:'Long poll'}]});await f.flush();
 assert.equal(f.posted.length,1);assert.deepEqual(h.releases,[1]);assert.equal(f.requests.length,n);assert.equal(f.timers.size,0);
});
test('Harmony ignores read events during the handoff and never alerts on a stream reset',async()=>{
 const f=fixture(),h=handoffFixture();await f.notifications.init({});f.configure();await f.notifications.enable(true);await f.flush();
 h.pause([f.notifications]);h.pause([f.notifications]);assert.equal(h.requests.length,1);
 f.reply({enabled:true,streamId:'fixture-stream',cursor:11,events:[{sequence:11,unread:false}]});await f.change();
 assert.equal(h.releases.length,0);assert.equal(f.posted.length,0);
 f.reply({enabled:true,streamId:'other-stream',cursor:200,events:[{sequence:200,title:'Past'}]});await f.change();
 assert.equal(f.posted.length,0);assert.deepEqual(h.releases,[1]);assert.equal(h.closed.length,1);
});
