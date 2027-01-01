'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
function fixture(locale='zh-CN'){
 const context=vm.createContext({Date,Intl,BridgeI18n:{locale:()=>locale},document:{createElement:tag=>({tagName:tag,setAttribute(k,v){this[k]=v;}})}});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
 return (value,now)=>{const rows=[];context.value=value;context.now=now;context.target={append:n=>rows.push(n)};vm.runInContext('renderChatMessageTime(target,value,now)',context);return rows;};
}
test('native milliseconds and ISO instants agree; local calendar dates include year only across years',()=>{
 const render=fixture(),now=new Date(2026,10,9,22),date=new Date(2026,10,9,8,7);
 const [time]=render(date.getTime(),now);assert.equal(time.textContent,'08:07');assert.equal(time.dateTime,date.toISOString());
 assert.equal(render(date.toISOString(),now)[0].textContent,time.textContent);
 assert.equal(render(new Date(2026,10,8,8,7).getTime(),now)[0].textContent,'11月8日 08:07');
 assert.equal(render(new Date(2025,10,8,8,7).getTime(),now)[0].textContent,'2025年11月8日 08:07');
 assert.ok(time.title.includes('2026'));assert.equal(time['aria-label'],time.title);
});
test('missing, invalid and ambiguous timestamps never become current time',()=>{
 const render=fixture();for(const value of [null,undefined,0,-1,NaN,Infinity,true,{},'','2026-11-09','2026-11-09T08:07:00','garbage','2026-99-99T00:00:00Z'])assert.equal(render(value).length,0);
});
test('English and timezone offsets preserve the same native instant',()=>{
 const render=fixture('en-US'),now=new Date('2026-11-09T10:00:00Z');
 assert.equal(render('2026-11-08T23:30:00-05:00',now)[0].dateTime,'2026-11-09T04:30:00.000Z');
});

test('completion uses native turn boundaries and never invents a duration or success',()=>{
 const context=vm.createContext({Date,BridgeI18n:{t:s=>s}});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
 const label=vm.runInContext('chatTurnCompletionLabel',context),start=1700000000000;
 assert.equal(label({status:'completed',start,end:start+125000}),'已完成，用时 2 分钟 5 秒');
 assert.equal(label({status:'completed',start,end:start+999}),'已完成，用时 0 秒');
 for(const end of [undefined,null,0,'invalid',start-1])assert.equal(label({status:'completed',start,end}),'已完成');
 assert.equal(label({status:'completed',end:start+125000}),'已完成');
 assert.equal(label({status:'interrupted',start,end:start+125000}),'已停止');
 assert.equal(label({status:'failed',start,end:start+125000}),'运行失败');
 for(const status of ['inProgress','unknown','idle',undefined])assert.equal(label({status,start,end:start+125000}),'');
});

test('only a verified live turn measures elapsed time from its native start',()=>{
 const context=vm.createContext({Date,BridgeI18n:{t:s=>s}});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
 const label=context.chatTurnCompletionLabel,start=1700000000000,turn={status:'inProgress',start,answerAt:start+10000};
 assert.equal(label(turn,{live:true,now:start+61000}),'用时 1 分钟 1 秒');
 assert.equal(label(turn,{live:true,now:start+125000}),'用时 2 分钟 5 秒');
 assert.equal(label(turn,{live:false,now:start+125000}),'用时 10 秒');
 assert.equal(label({status:'inProgress'},{live:true,now:start+125000}),'');
 assert.equal(label({status:'completed',start,end:start+4000},{live:true,now:start+125000}),'已完成，用时 4 秒');
});

test('saved script labels use the first input line and never pick up tool output',()=>{
 const context=vm.createContext({BridgeI18n:{t:s=>s}});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
 const label=(text,activityInputLength)=>context.chatActivityLabel({role:'activity',kind:'storedToolEvent',title:'exec',text,activityInputLength});
 assert.equal(label('\n// @exec: {"yield_time_ms": 1000}\n  const file = "test";\nnext()'),'exec const file = "test";');
 assert.equal(label('  \n\noutput',2),'exec');
 assert.equal(label('\n\noutput',0),'exec');
 assert.equal(label('line 1\nline 2'),'exec line 1');
});

test('sleep labels separate planned duration, estimated remaining and native receipts',()=>{
 const context=vm.createContext({Date,BridgeI18n:{t:s=>s}});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
 const start=1700000000000,sleep={durationMs:5400000,startedAt:start,running:true};
 const label=plan=>context.chatActivityLabel({role:'activity',kind:'sleep',sleep:plan,title:'sleep'});
 assert.equal(label(sleep),'等待 1小时30分钟');
 assert.equal(label({durationMs:500}),'计划等待 0.5秒');
 assert.equal(label({durationMs:1500}),'计划等待 1.5秒');
 assert.equal(label({durationMs:60250}),'计划等待 1分钟0.25秒');
 assert.equal(label({durationMs:90000,elapsedMs:17000}),'已等待 17秒 · 计划 1分钟30秒');
 assert.equal(label({durationMs:60000,elapsedMs:60400}),'已等待 1分钟');
 assert.equal(label({durationMs:'5000'}),'sleep');
 assert.equal(context.chatSleepRemaining(sleep,start+1313000,false),'剩余 1小时08分07秒');
 assert.equal(context.chatSleepRemaining(sleep,start+5305000,true),'预计剩余 1分35秒');
 assert.equal(context.chatSleepRemaining(sleep,start+5399999,false),'剩余 1秒');
 assert.equal(context.chatSleepRemaining(sleep,start+5400000,false),'等待时间已到');
 assert.equal(context.chatSleepRemaining(sleep,start+9400000,true),'等待时间已到 · 待同步');
 assert.equal(context.chatSleepRemaining({...sleep,running:false},start+1000,true),'');
 assert.equal(context.chatSleepRemaining({...sleep,startedAt:null},start+1000,true),'');
 assert.equal(context.chatSleepRemaining(sleep,start-5000,true),'');
 assert.equal(context.chatActivityLabel({role:'activity',kind:'commandExecution',text:'sleep 3 && date',
   sleep:{durationMs:3000,prefix:true}}),'计划等待 3秒 · sleep 3 && date');
});

test('the visible turn clock corrects immediately on foreground return and stops for removed controls',()=>{
 const events=new Map(),timers=new Map();let seq=0,paints=0;
 const on=(name,callback)=>events.set(name,callback),document={hidden:false,addEventListener:on};
 const window={BridgeChatForeground:true,addEventListener:on};
 const context=vm.createContext({document,window,Date,setTimeout:callback=>{timers.set(++seq,callback);return seq;},clearTimeout:id=>timers.delete(id)});
 vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),context);
 const register=vm.runInContext('chatTurnClocks',context),node={isConnected:true};
 register(node,()=>paints++);assert.equal(timers.size,1);
 document.hidden=true;events.get('visibilitychange')();assert.equal(timers.size,0);assert.equal(paints,0);
 document.hidden=false;events.get('visibilitychange')();assert.equal(paints,1);assert.equal(timers.size,1);
 window.BridgeChatForeground=false;events.get('bridge-chat-foreground')();assert.equal(timers.size,0);
 window.BridgeChatForeground=true;events.get('bridge-chat-foreground')();assert.equal(paints,2);
 context.navigator={onLine:false};events.get('offline')();assert.equal(paints,3);assert.equal(timers.size,1);
 window.OfflineChatReader={enabled:true,historyOnly:false};events.get('bridge-hot-offline')();
 assert.equal(timers.size,1);assert.equal(paints,4);
 events.get('pagehide')();assert.equal(timers.size,0);events.get('pageshow')();assert.equal(paints,5);
 window.OfflineChatReader.historyOnly=true;events.get('bridge-hot-offline')();assert.equal(timers.size,0);
 node.isConnected=false;events.get('visibilitychange')();assert.equal(timers.size,0);
});

test('Claude connector preserves native timestamp while sanitizing the transcript',()=>{
 const source=fs.readFileSync('bridge/clients/claude/connector.js','utf8');
 const sanitizer=source.slice(source.indexOf('  function transcriptRecord('),source.indexOf('  function callArgs('));
 const sanitize=vm.runInNewContext(sanitizer+';sanitize');
 const rows=sanitize('getTranscript',[{type:'system',subtype:'internal',timestamp:1},
  {type:'user',uuid:'u',timestamp:'2026-11-09T09:24:00Z',secret:'private',message:{role:'user',content:'Hello'}}]);
 assert.equal(rows.length,1);
 assert.equal(rows[0].timestamp,'2026-11-09T09:24:00Z');assert.equal(rows[0].secret,undefined);
});

test('chat list time always includes HH:mm MM/dd using only a native clock',()=>{
 const ctx=vm.createContext({});vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),ctx);
 const now=new Date();now.setHours(3,4,0,0);const pad=n=>String(n).padStart(2,'0');
 assert.equal(ctx.chatListTime(now.getTime()),'03:04 '+pad(now.getMonth()+1)+'/'+pad(now.getDate()));
 const previous=new Date(2020,0,2,9,8);assert.equal(ctx.chatListTime(previous.getTime()),'09:08 01/02');
 for(const absent of [null,undefined,0,true,'yesterday','2026-11-22T03:04:05'])assert.equal(ctx.chatListTime(absent),'');
});

test('only the original user input anchors a running estimate, regardless of client',()=>{
 const ctx=vm.createContext({Date});vm.runInContext(fs.readFileSync('web/features/chat/activity.js','utf8'),ctx);
 const now=Date.now(),at=now-65000,turn={status:'inProgress'},row={role:'user',timestamp:at};
 const estimate=(change={},fields={},live=false)=>ctx.chatInputClock({...turn,...fields,rows:[{row:{...row,...change}}]},now,live);
 assert.equal(estimate(),at);
 assert.equal(estimate({},{answerKey:'streaming'},true),at);
 assert.equal(estimate({originalQuestion:false},{answerKey:'streaming'},true),undefined);
 assert.equal(estimate({timestamp:new Date(at).toISOString(),originalQuestion:true}),at);
 for(const change of [{originalQuestion:false},{role:'activity'},{role:'assistant'},{interaction:'response'},
    {interaction:'supplement'},{interaction:'steer'},{kind:'steeringUserMessage'},{timestamp:null},{timestamp:now+1},{timestamp:'bad'}])
   assert.equal(estimate(change),undefined);
 for(const fields of [{start:at-1000},{end:now},{status:'completed'},{answerKey:'final'}])
   assert.equal(estimate({},fields),undefined);
});
