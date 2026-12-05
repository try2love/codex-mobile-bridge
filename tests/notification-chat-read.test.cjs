'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
function fixture(){
 const app={hidden:false,classList:{contains:()=>true}},calls=[],events=[];
 const context=vm.createContext({document:{hidden:false,getElementById:()=>app,dispatchEvent:e=>events.push(e)},CustomEvent:class{constructor(name,value){this.type=name;this.detail=value.detail;}},window:{},isCodexClient:id=>id==='codex',visibleChat:()=>true,$:()=>app,currentId:'chat-a',currentHost:'local',chatTimeline:{cached:false,meta:{loadingHistory:false,notificationRead:{streamId:'stream',cursor:12,host:'local',threadId:'chat-a'}}},desktopSessions:{},ClientIdentity:require('../web/features/clients/client-lifecycle.js').ClientIdentity});
 vm.runInContext(fs.readFileSync('web/features/clients/client-navigation.js','utf8'),context);
 const C=vm.runInContext('ClientNavigation',context),nav=Object.create(C.prototype);nav.provider='codex';nav.request=async(path,body)=>calls.push({path,body});context.clientNavigation=nav;
 const source=fs.readFileSync('web/shell/app.js','utf8'),start=source.indexOf('function reportVisibleChat(){'),end=source.indexOf('\ndesktopSessions.onDetailReady=',start);vm.runInContext(source.slice(start,end),context);
 return {context,nav,calls,events,app,report:()=>vm.runInContext('reportVisibleChat()',context)};
}
test('production visible-chat entry acknowledges only its displayed history bookmark',async()=>{
 const ui=fixture();ui.report();await new Promise(setImmediate);assert.equal(ui.calls.length,1);
 assert.deepEqual(JSON.parse(JSON.stringify(ui.calls[0])),{path:'/api/mobile/events/read',body:{provider:'codex',streamId:'stream',through:12,host:'local',threadId:'chat-a'}});
 assert.equal(ui.events[0].type,'bridge-chat-visible');ui.report();await new Promise(setImmediate);assert.equal(ui.calls.length,1);
});
test('cached, loading, hidden or mismatched chat content cannot advance unread state',async()=>{
 const ui=fixture();ui.context.chatTimeline.cached=true;ui.report();ui.context.chatTimeline.cached=false;
 ui.context.chatTimeline.meta.loadingHistory=true;ui.report();ui.context.chatTimeline.meta.loadingHistory=false;
 ui.context.document.hidden=true;ui.report();ui.context.document.hidden=false;ui.app.hidden=true;ui.report();ui.app.hidden=false;
 ui.context.chatTimeline.meta.notificationRead.threadId='other';ui.report();await new Promise(setImmediate);assert.equal(ui.calls.length,0);
});
test('desktop chat acknowledgements retain exact client instance and do not reuse a cached bookmark',async()=>{
 const ui=fixture(),provider='claude:'+'a'.repeat(32);ui.nav.provider=provider;
 Object.assign(ui.context.desktopSessions,{provider,sid:'native-chat',state:{},visibleActivity:()=>true,notificationRead:{streamId:'stream',cursor:18,host:'desktop:'+provider,threadId:'native-chat'}});
 ui.report();await new Promise(setImmediate);assert.equal(ui.calls.length,1);assert.equal(ui.calls[0].body.provider,provider);assert.equal(ui.calls[0].body.host,'desktop:'+provider);
 ui.context.desktopSessions.notificationRead=null;ui.report();await new Promise(setImmediate);assert.equal(ui.calls.length,1);
});
test('persisted sync safety projection drops server read bookmarks',()=>{
 const source=fs.readFileSync('web/features/chat/sync-cache.js','utf8');
 const start=source.indexOf('  const fields='),end=source.indexOf('  const dateOf=',start);
 const context=vm.createContext({page:{meta:{title:'Chat',notificationRead:{streamId:'old',cursor:97,host:'local',threadId:'a'}},notificationRead:{streamId:'old',cursor:97},rows:[],index:[]}});
 const stored=vm.runInContext(source.slice(start,end)+';safePage(page)',context);
 assert.equal(stored.meta.title,'Chat');assert.equal(stored.meta.notificationRead,undefined);assert.equal(stored.notificationRead,undefined);
});
