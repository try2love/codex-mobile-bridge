'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const main=path.resolve(__dirname,'../desktop/main.cjs'),requireMain=require('node:module').createRequire(main);
function boot(){
 const handlers={},calls=[],clipboard=[],links=[];let instance;
 class Window{constructor(){instance=this;this.webContents={mainFrame:{url:require('node:url').pathToFileURL(path.resolve(__dirname,'../desktop/index.html')).href},setWindowOpenHandler(){},on(){},once(){}};}on(){}loadFile(){}}
 const scope=vm.createContext({URL,__dirname:path.dirname(main),process:{env:{},platform:'darwin'},require(name){
  if(name==='electron')return {clipboard:{writeText:value=>clipboard.push(value)},shell:{openExternal:url=>links.push(url)},dialog:{showOpenDialog:async()=>({filePaths:['/chosen/auth.json']})},app:{requestSingleInstanceLock:()=>true,whenReady:()=>({then(){}}),on(){},getPath:()=>'.tmp'},nativeTheme:{shouldUseDarkColors:false},BrowserWindow:Window,ipcMain:{handle:(name,handler)=>handlers[name]=handler}};
  if(name==='./features/connections/qr.cjs')return {};return requireMain(name);
 }});
 vm.runInContext(fs.readFileSync(main,'utf8'),scope);scope.createWindow();scope.register();
 scope.worker=async(action,payload)=>{calls.push({action,payload});if(action==='snapshot')return {preferences:{connections:[{id:'saved'}]}};if(action==='read-credentials')return {password:'stored'};return {message:'migrated'};};
 return {scope,handlers,calls,clipboard,links,event:{sender:instance.webContents,senderFrame:instance.webContents.mainFrame}};
}
test('account commands must address the displayed gateway profile before sending any secrets',async()=>{
 const {scope,handlers,event,calls}=boot();
 vm.runInContext("dataDir='/fixture'",scope);
 for(const [channel,value] of [
   ['accounts',{entry:'desktop',action:'addApi'}],
   ['accounts',{entry:'other',action:'chooseAuthFile'}],
   ['cli-access',{provider:'claude',action:'login'}],
   ['cli-access',{provider:'codex',action:'wslAccounts',operation:'save-api'}],
   ['desktop-sessions',{provider:'zcode',action:'accounts',operation:'save-api'}],
   ['desktop-sessions',{provider:'deepseek',action:'accounts',operation:'open-client'}],
 ]){
   const call=handlers['bridge:'+channel];
   await assert.rejects(call(event,value,'/previous'),/目录已变化/);
   await assert.rejects(call(event,value),/目录已变化/);
 }
 assert.equal(calls.length,0);
 await handlers['bridge:cli-access'](event,{action:'list'},'/fixture');
 assert.equal(calls.length,1);
});
test('sign-in actions use the local file picker and the pending challenge for the selected Codex profile',async()=>{
 const {scope,handlers,event,clipboard,links}=boot(),request=handlers['bridge:accounts'],calls=[];
 const login={id:'job',phase:'waiting',authUrl:'https://auth.openai.com/codex/device',loginMethod:'chatgptDeviceCode',userCode:'TEST-1234'};
 scope.worker=async(action,payload)=>{calls.push({...payload});return {enrollment:login};};
 const call=action=>request(event,{action,entry:'profile',source:'/ignored',loginId:'job',userCode:'forged'});
 await assert.rejects(call('scanAuth'),/文件选择器/);
 await call('chooseAuthFile');
 assert.deepEqual(calls.shift(),{action:'scanAuth',entry:'profile',source:'/chosen/auth.json'});
 await call('copyLoginCode');await call('copyLoginLink');await call('openLogin');
 assert.ok(calls.every(v=>v.action==='list'&&v.entry==='profile'&&!v.userCode));
 assert.deepEqual(clipboard,['TEST-1234',login.authUrl]);assert.deepEqual(links,[login.authUrl]);
 await assert.rejects(request(event,{action:'copyLoginCode',loginId:'old'}),/过期/);
 login.authUrl='https://auth.openai.com@evil.invalid/device';
 await assert.rejects(call('openLogin'),/过期/);
 login.phase='complete';
 await assert.rejects(call('copyLoginCode'),/过期/);
 assert.equal(clipboard.length,2);assert.equal(links.length,1);
});
test('explicit credential migration traverses the real registered IPC and clears only the old memory value',async()=>{
 const {scope,handlers,calls,event}=boot(),write=handlers['bridge:connection-credentials'],read=handlers['bridge:read-credentials'];
 await write(event,{id:'saved',remember:false,secrets:{password:'memory'}});assert.equal((await read(event,{id:'saved'})).password,'memory');calls.length=0;
 assert.equal((await write(event,{id:'saved',migrate:true})).message,'migrated');
 assert.deepEqual(JSON.parse(JSON.stringify(calls)),[{action:'snapshot'},{action:'connection-credentials',payload:{id:'saved',migrate:true}}]);
 assert.equal((await read(event,{id:'saved'})).password,'stored');
 await assert.rejects(write({...event,senderFrame:{}},{id:'saved',migrate:true}),/不允许的界面来源/);
 await assert.rejects(write(event,{id:'missing',migrate:true}),/先保存/);
 await assert.rejects(write(event,{id:'saved',migrate:true,secrets:{password:'bad'}}),/迁移格式/);
});
test('login reveal needs the local sender, active directory and an exact credential request',async()=>{
 const {scope,handlers,calls,event}=boot(),read=handlers['bridge:read-credentials'];
 vm.runInContext("dataDir='/fixture'",scope);
 const payload={channel:'login',dataDir:'/fixture',passwordRevision:'current'};
 await assert.rejects(read({...event,senderFrame:{}},payload),/不允许的界面来源/);
 await assert.rejects(read(event,{...payload,id:'saved'}));
 await assert.rejects(read(event,{...payload,dataDir:'/stale'}));
 assert.equal(calls.length,0);
 assert.equal((await read(event,payload)).password,'stored');
 assert.deepEqual(calls,[{action:'read-credentials',payload}]);
});
test('a late migration response cannot erase a newer in-memory credential',async()=>{
 const {scope,handlers,event}=boot(),original=scope.worker;let finish;
 scope.worker=async(action,payload)=>action==='connection-credentials'&&payload.migrate?new Promise(resolve=>finish=resolve):original(action,payload);
 const pending=handlers['bridge:connection-credentials'](event,{id:'saved',migrate:true});await new Promise(setImmediate);
 await handlers['bridge:connection-credentials'](event,{id:'saved',remember:false,secrets:{password:'new-memory'}});
 finish({message:'migrated'});await pending;
 assert.equal((await handlers['bridge:read-credentials'](event,{id:'saved'})).password,'new-memory');
});
test('notification mutations and tests reject stale directories before worker dispatch',async()=>{
 const {scope,handlers,event,calls}=boot();
 vm.runInContext("dataDir='/current'",scope);
 for(const action of ['notification-settings','test-notification','webhook-endpoint']){
   await assert.rejects(handlers['bridge:'+action](event,{action:'update'},'/old'),/资料目录已变化/);
 }
 assert.equal(calls.length,0);
 await handlers['bridge:notification-settings'](event,{includeTitle:false},'/current');
 assert.deepEqual(calls,[{action:'notification-settings',payload:{includeTitle:false}}]);
});

test('desktop ZCode activation is a main-only operation with profile-bound confirmation',async()=>{
 const {scope,handlers,event,calls}=boot(),call=handlers['bridge:desktop-sessions'];
 vm.runInContext("dataDir='/fixture';officialRemote={enrollment:async(payload,activate)=>activate('ticket','Work')};dialog.showMessageBox=async()=>({response:0})",scope);
 const input={action:'accounts',provider:'zcode',operation:'login-desktop',id:'saved'};
 await assert.rejects(call(event,{action:'activate-zcode-desktop',ticket:'forged'},'/fixture'),/未通过/);
 await assert.rejects(call(event,input,'/old'),/目录已变化/);
 assert.equal((await call(event,input,'/fixture')).cancelled,true);
 assert.equal(calls.length,0);
 vm.runInContext("dialog.showMessageBox=async()=>({response:1})",scope);
 await call(event,input,'/fixture');
 assert.deepEqual(JSON.parse(JSON.stringify(calls)),[{action:'desktop-sessions',payload:{action:'activate-zcode-desktop',ticket:'ticket'}}]);
 vm.runInContext("dialog.showMessageBox=async()=>{dataDir='/other';return {response:1}}",scope);
 await assert.rejects(call(event,input,'/fixture'),/配置已变化/);assert.equal(calls.length,1);
});
test('official desktop sign-ins stay on the displayed profile and only open worker-provided DeepSeek pages',async()=>{
 const {scope,handlers,event,links}=boot(),call=handlers['bridge:desktop-sessions'];
 vm.runInContext("dataDir='/fixture'",scope);
 const payload={action:'accounts',operation:'login-open',provider:'deepseek',id:'job'};
 const page='https://platform.deepseek.com/dsh/authorize?id=fixture';
 let url=page;
 scope.worker=async()=>({url});
 await assert.rejects(call(event,payload,'/old'),/目录已变化/);
 await assert.rejects(call(event,{...payload,provider:'claude'},'/fixture'),/未通过/);
 for(url of ['https://evil.invalid/dsh/authorize',page+'#fragment','https://platform.deepseek.com@evil.invalid/dsh/authorize',
   'https://platform.deepseek.com/api/redirect','http://platform.deepseek.com/dsh/authorize']){
   await assert.rejects(call(event,payload,'/fixture'),/未通过/);
 }
 assert.deepEqual(links,[]);
 url=page;
 const result=await call(event,payload,'/fixture');
 assert.deepEqual(links,[page]);assert.equal(JSON.stringify(result),'{"opened":true}');
 scope.worker=async()=>{vm.runInContext("dataDir='/changed'",scope);return {url:page};};
 await assert.rejects(call(event,payload,'/fixture'),/未通过/);
 assert.equal(links.length,1);
});
