'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const {EventEmitter}=require('node:events');
const main=path.resolve(__dirname,'../desktop/main.cjs'),requireMain=require('node:module').createRequire(main);
const state=(dataDir='/fixture',running=false)=>({dataDir,runtime:{running},urls:[],preferences:{},auth:{},notifications:{}});

function clock(){
 let now=0,serial=0;const timers=new Map();
 return {timers,setTimeout(fn,ms){const id={id:++serial,unref(){}};timers.set(id,{fn,due:now+ms});return id;},clearTimeout(id){timers.delete(id);},
  async advance(ms){const target=now+ms;let count=0;for(;;){const next=[...timers].filter(([,timer])=>timer.due<=target).sort((a,b)=>a[1].due-b[1].due)[0];if(!next)break;assert.ok(++count<100,'timer callbacks remain bounded');now=next[1].due;timers.delete(next[0]);next[1].fn();await new Promise(setImmediate);}now=target;},
  delays:()=>[...timers.values()].map(timer=>timer.due-now).sort((a,b)=>a-b)};
}

function fixture(){
 const time=clock(),watchers=[],sent=[],observed=[],reads=[],oneShot=[],handlers={};let read=async options=>state(options.dataDir),selected='/other';
 const watch=(directory,_options,callback)=>{const handle=new EventEmitter();handle.directory=directory;handle.change=callback;handle.close=()=>{handle.closed=true;handle.emit('close');};watchers.push(handle);return handle;};
 const events={exports:{}};
 vm.runInNewContext(fs.readFileSync(path.resolve(__dirname,'../desktop/shared/events.cjs'),'utf8'),{module:events,require:name=>name==='node:fs'?{watch}:requireMain(name),process:{kill(){return true;}},setTimeout:time.setTimeout,clearTimeout:time.clearTimeout});
 const fakeFs={...fs,existsSync:()=>false,mkdirSync(){},writeFileSync(){},renameSync(){},readFileSync(){throw Error('No fixture file');}};
 const app={requestSingleInstanceLock:()=>true,whenReady:()=>({then(){}}),on(){},getPath:()=>'/fixture'};
 const scope=vm.createContext({__dirname:path.dirname(main),process:{env:{},platform:'darwin'},sent,observed,setTimeout:time.setTimeout,clearTimeout:time.clearTimeout,
  require(name){
   if(name==='electron')return {app,ipcMain:{handle:(name,handler)=>handlers[name]=handler},dialog:{showOpenDialog:async()=>({filePaths:[selected]})}};
   if(name==='node:fs')return fakeFs;
   if(name==='./shared/events.cjs')return events.exports;
   if(name==='./shared/controller.cjs')return {
    workerFor:options=>options,
    createSnapshotWorker:()=>({read(options,action='snapshot'){reads.push(options.dataDir);return read(options,action);},close(){}}),
    createManagementWorker:()=>({close(){}}),
    runWorker:async(options,action,payload)=>{oneShot.push({directory:options.dataDir,action,payload});return {sessions:[]};},
   };
   if(name==='./shell/icons.cjs')return {createIconTheme:()=>({dispose(){}})};
   if(name==='./features/connections/qr.cjs')return {};
   if(name==='./features/updates/mac-handoff.cjs')return {relaunchMacUpdate(){}};
   if(name==='./features/connections/network.cjs')return {interfaces:()=>[]};
   if(name==='./shared/gateway-language.cjs')return {publishLanguage(){}};
   if(name==='./login-startup.cjs')return {restoreDevelopmentEnvironment(){},createLoginStartup:()=>({status:()=>({})})};
   return requireMain(name);
  }});
 vm.runInContext(fs.readFileSync(main,'utf8'),scope);
 vm.runInContext("dataDir='/fixture';updater={status:()=>({}),busy:false};tray={observe:value=>observed.push(value),dispose(){}};window={webContents:{mainFrame:{url:entry},send:(channel,value)=>sent.push(value)}};appearance=()=>{};restoreOfficialService=()=>{};",scope);
 scope.register();vm.runInContext('desktopEvents.follow(dataDir)',scope);
 return {scope,time,reads,oneShot,sent,observed,watchers,setRead:fn=>read=fn,change:file=>watchers.at(-1).change('change',file),
  choose:directory=>{selected=directory;const target=vm.runInContext('window.webContents',scope);return handlers['bridge:choose']({sender:target,senderFrame:target.mainFrame},'data');},
  snapshot:()=>{const target=vm.runInContext('window.webContents',scope);return handlers['bridge:snapshot']({sender:target,senderFrame:target.mainFrame});},
  setting:(action,payload,directory)=>{const target=vm.runInContext('window.webContents',scope);return handlers['bridge:'+action]({sender:target,senderFrame:target.mainFrame},payload,directory);},
  devices:(payload,directory)=>{const target=vm.runInContext('window.webContents',scope);return handlers['bridge:devices']({sender:target,senderFrame:target.mainFrame},payload,directory);},
  close:()=>scope.releaseTray()};
}

test('production file events coalesce and publish a read newer than an existing IPC snapshot',async()=>{
 const ui=fixture();await ui.time.advance(75);ui.sent.length=0;
 let finish;ui.setRead(()=>new Promise(resolve=>finish=resolve));const old=ui.snapshot();
 ui.change('config.json');ui.change('desktop.json');ui.change('settings.json');await ui.time.advance(75);
 ui.setRead(async options=>state(options.dataDir,true));finish(state());await old;await new Promise(setImmediate);
 assert.equal(ui.reads.length,3);assert.equal(ui.sent.filter(event=>event.snapshot).length,1);
 assert.equal(ui.sent.find(event=>event.snapshot).snapshot.runtime.running,true);
 assert.equal(ui.sent.filter(event=>event.clients).length,1);ui.close();
});

test('only proof changes request a fresh local pairing snapshot, without exposing a code',async()=>{
 const ui=fixture();
 try{
  await ui.time.advance(75);ui.sent.length=0;
  ui.change('cloud-directory-event.json');await ui.time.advance(75);
  ui.change('cloud-device-proofs.json');ui.change('cloud-device-proofs.json');await ui.time.advance(75);
  assert.deepEqual(JSON.parse(JSON.stringify(ui.sent)),[{directory:true},{directory:true,pairing:true}]);
 }finally{ui.close();}
});

test('client discovery completion invalidates only the client list',async()=>{
 const ui=fixture();
 try{
  await ui.time.advance(75);
  ui.sent.length=0;
  const snapshots=ui.reads.length;
  ui.change('client-status-event.json');
  ui.change('client-status-event.json');
  await ui.time.advance(10);
  assert.equal(ui.reads.length,snapshots);
  assert.deepEqual(ui.sent.map(event=>Object.keys(event)),[['clients']]);
  ui.change('client-status-event.json');
  ui.close();
  await ui.time.advance(75);
  assert.equal(ui.sent.length,1);
 }finally{ui.close();}
});

test('account completion invalidates accounts without reading the gateway snapshot',async()=>{
 const ui=fixture();
 try{
  await ui.time.advance(75);
  ui.sent.length=0;
  const snapshots=ui.reads.length;
  ui.change('account-status-event.json');
  ui.change('account-status-event.json');
  await ui.time.advance(10);
  assert.equal(ui.reads.length,snapshots);
  assert.deepEqual(ui.sent.map(event=>Object.keys(event)),[['accounts']]);
 }finally{ui.close();}
});

test('device requests from the previous directory cannot reach the new gateway',async()=>{
 const ui=fixture(),save={action:'save',policy:{allowlist:[]}};
 try{
  await ui.choose('/other');
  await assert.rejects(ui.devices(save),/资料目录已变化/);
  await assert.rejects(ui.devices(save,'/fixture'),/资料目录已变化/);
  await assert.rejects(ui.devices({action:'list'},'/fixture'),/资料目录已变化/);
  assert.equal(ui.oneShot.length,0);
  await ui.devices(save,'/other');
  assert.equal(ui.oneShot[0].directory,'/other');
 }finally{ui.close();}
});

test('only an ordinary live device list uses the snapshot process',async()=>{
 const ui=fixture(),list={action:'list'},revoke={action:'revoke',id:'phone'};
 try{
  await ui.devices(list);
  const statusReads=[];
  ui.setRead(async(options,action)=>{
   statusReads.push(action);
   return action==='devices'?{sessions:[{id:'phone'}]}:state(options.dataDir,true);
  });
  await ui.snapshot();
  assert.deepEqual(await ui.devices(list),{sessions:[{id:'phone'}]});
  await ui.devices(revoke,'/fixture');
  ui.setRead(async()=>null);
  await ui.devices(list);
  assert.deepEqual(statusReads,['snapshot','devices']);
  assert.deepEqual(ui.oneShot.map(({action,payload})=>[action,payload]),[
    ['devices',list],['devices',revoke],['devices',list],
  ]);
 }finally{ui.close();}
});

test('a failed production event snapshot retries without requiring another file event',async()=>{
 const ui=fixture();ui.setRead(async()=>{throw Error('Synthetic IPC read failure');});await ui.time.advance(75);
 assert.equal(ui.reads.length,1);assert.equal(ui.observed.at(-1),undefined);
 await ui.time.advance(999);assert.equal(ui.reads.length,1,'read failures back off');
 ui.setRead(async options=>state(options.dataDir,true));await ui.time.advance(76);
 assert.equal(ui.reads.length,2);assert.equal(ui.sent.at(-1).snapshot.runtime.running,true);
 assert.equal(ui.time.timers.size,0,'successful state clears the retry');ui.close();
});

test('repeated snapshot read failures back off to a bounded thirty-second interval',async()=>{
 const ui=fixture();ui.setRead(async()=>{throw Error('Synthetic repeated read failure');});await ui.time.advance(75);
 for(const delay of [1000,2000,4000,8000,16000,30000,30000]){
  assert.deepEqual(ui.time.delays(),[delay]);const before=ui.reads.length;await ui.time.advance(delay+75);assert.equal(ui.reads.length,before+1);
 }
 ui.close();assert.equal(ui.time.timers.size,0);
});

test('directory changes and controller close cancel failed-snapshot retries',async()=>{
 const ui=fixture();ui.setRead(async()=>{throw Error('Synthetic old-directory failure');});await ui.time.advance(75);
 ui.setRead(async options=>state(options.dataDir,true));await ui.choose('/other');await ui.time.advance(75);
 assert.equal(ui.watchers[0].closed,true);assert.equal(ui.sent.at(-1).snapshot.dataDir,'/other');
 const before=ui.reads.length;await ui.time.advance(50000);assert.equal(ui.reads.length,before,'old-directory retry was cancelled');
 ui.setRead(async()=>{throw Error('Synthetic final failure');});ui.change('config.json');await ui.time.advance(75);
 ui.close();await ui.time.advance(50000);assert.equal(ui.reads.length,before+1);
});

test('an old in-flight snapshot cannot publish or arrange retries after a directory change',async()=>{
 const ui=fixture();let finish;ui.setRead(()=>new Promise(resolve=>finish=resolve));await ui.time.advance(75);
 ui.setRead(async options=>state(options.dataDir,true));await ui.choose('/other');await ui.time.advance(75);
 finish(state('/fixture'));await new Promise(setImmediate);
 assert.equal(ui.sent.filter(event=>event.snapshot).length,1);assert.equal(ui.sent.at(-1).snapshot.dataDir,'/other');
 assert.equal(ui.time.timers.size,0);ui.close();
});

test('startup, transfer and log IPC reject stale profiles before dispatch',async()=>{
  const ui=fixture();
  try{
    for(const [action,payload] of [['startup-settings',{autoStart:true}],['transfer-settings',{clickDownloadMiB:128}],['logs',undefined]]){
      for(const directory of [undefined,'/stale'])await assert.rejects(ui.setting(action,payload,directory),/资料目录已变化/);
      await ui.setting(action,payload,'/fixture');
    }
    assert.deepEqual(ui.oneShot.map(item=>item.action),['startup-settings','transfer-settings','logs']);
  }finally{ui.close();}
});
