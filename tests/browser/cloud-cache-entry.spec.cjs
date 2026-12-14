'use strict';
const {test,expect}=require('@playwright/test');
const {readFileSync}=require('node:fs');
const path=require('node:path');
const root=path.resolve(__dirname,'../..');
const mobileScripts=['mobile/shared/web/channel-link.js','mobile/shared/web/mobile-ui.js','mobile/shared/web/mobile-clipboard.js','mobile/shared/web/mobile-system-bars.js','mobile/shared/web/mobile-offline.js','mobile/android/assets/mobile-session.js'].map(file=>readFileSync(path.join(root,file),'utf8')).join('').replaceAll('__BRIDGE_CLIPBOARD_TOKEN__','fixture-token');
const owner={version:1,gatewayId:'b'.repeat(32),identity:'a'.repeat(64)};
test.use({userAgent:'BridgeMobile/0601-Android'});
for(const provider of ['codex','claude'])for(const rejected of [false,true])test(provider+' cloud cached list appears before authentication and '+(rejected?'clears on rejection':'refreshes in place'),async({page,context,baseURL})=>{
 const failures=[];page.on('pageerror',e=>failures.push(e.message));
 await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
 let release;const authReady=new Promise(resolve=>release=resolve);let live=false;
 await page.route('**/api/auth',async route=>{await authReady;await route.fulfill({json:{authenticated:!rejected,authStatus:rejected?'revoked':undefined,csrf:'live',sessionSync:owner,listCacheIdentity:'c'.repeat(64),enabledClients:[provider],computer:{name:'Live computer'}}});});
 await context.addInitScript(({owner,provider})=>{
  window.BridgeCloudWorkbench=true;window.BridgeChatForeground=true;
  const data=new Map([
   ['cloud-list-owner-v1',JSON.stringify({owner,name:'Cached computer',lang:'zh'})],
   [provider==='codex'?'codex-list-v1:'+owner.identity+':'+JSON.stringify(['',false,'all','recent']):'desktop-list-v1:'+owner.identity+':'+owner.gatewayId+':'+provider,JSON.stringify({rows:[{id:'cached',host:'local',title:'本机已有聊天',recency:1,projectKey:'local|unassigned',projectName:'缓存项目'}],sources:['desktop'],hosts:['local']})],
  ]);
  window.BridgeLocalStateStorage={get length(){return data.size;},key:i=>[...data.keys()][i],getItem:k=>data.get(k)??null,setItem:(k,v)=>data.set(k,v),removeItem:k=>data.delete(k)};
  window.CodexBridgeNativeOffline={request:async command=>{
   if(command.type==='preview'&&command.action==='list')return {sessions:[{id:JSON.stringify([provider,'local','cached']),title:'本机已有聊天',syncedAt:1}]};
   if(command.type==='preview'&&command.action==='session')return {id:command.sessionId,turns:[{id:'turn',content:{question:'缓存中的问题',answer:'缓存中的回答'}}],before:null};
   if(command.type==='auth'||command.type==='state')return {foreground:true,allowPrefetch:false,allowTransfer:false,recordPages:1};
   return {};
  }};
 },{owner,provider});
 await page.goto('/?case=session-menu&client='+provider);
 const list=page.locator(provider==='codex'?'#sessions':'.desktop-sessions .sessions');
 try{
  await expect(page.locator('#app')).toBeVisible({timeout:3000});
  await expect(list).toContainText('本机已有聊天');
  await expect(page.locator('#bootstrap-status')).toBeHidden();
  expect(await page.evaluate(()=>BridgeChatSyncCache.owner)).toBeFalsy();
  expect(await page.evaluate(async()=>{try{await api('/api/sessions/cached/send',{text:'blocked'});return false;}catch{return true;}})).toBe(true);
  await page.screenshot({path:test.info().outputPath('cached-list-before-auth.png')});
  await list.locator('.session').first().click();
  await expect.poll(()=>page.evaluate(provider=>provider==='codex'?document.getElementById('messages').textContent:desktopSessions.messageList.textContent,provider)).toContain('缓存中的回答');
  const back=page.locator(provider==='codex'?'#back':'.ds-back');
  if(await back.isVisible())await back.click();
  await expect(list).toBeVisible();
  release();live=true;
  if(rejected){await expect(page.locator('#app')).toBeHidden();expect(await page.evaluate(()=>BridgeLocalStateStorage.getItem('cloud-list-owner-v1'))).toBeNull();}
  else{await expect(list).toContainText('页面交互验证');expect(await page.evaluate(()=>OfflineChatReader.enabled)).toBe(false);expect(await page.evaluate(()=>csrf)).toBe('live');}
  expect(failures).toEqual([]);
 }finally{if(!live)release();}
});

test.describe('iOS cloud connection',()=>{
 test.use({userAgent:'BridgeMobile/2.2.3-iOS BridgeBuild/146'});
 test('failed authentication stays read-only until a manual retry succeeds',async({page,context,baseURL})=>{
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await context.route('**/*',r=>new URL(r.request().url()).origin===baseURL?r.continue():r.abort());
  let requests=0,release;
  const retryReady=new Promise(resolve=>release=resolve);
  await page.route('**/api/auth',async route=>{
   if(++requests===1)return route.fulfill({status:503,json:{error:'unavailable'}});
   await retryReady;
   return route.fulfill({json:{authenticated:true,csrf:'live',sessionSync:owner,listCacheIdentity:'c'.repeat(64),enabledClients:['codex']}});
  });
  await context.addInitScript(owner=>{
   window.BridgeCloudWorkbench=true;window.BridgeChatForeground=true;window.diagnostics=[];
   const data=new Map([['cloud-list-owner-v1',JSON.stringify({owner,name:'Native cache',lang:'zh'})],['codex-list-v1:'+owner.identity+':'+JSON.stringify(['',false,'all','recent']),JSON.stringify({rows:[{id:'cached',host:'local',title:'离线列表',projectKey:'local|unassigned'}],sources:['desktop'],hosts:['local']})]]);
   window.BridgeLocalStateStorage={get length(){return data.size;},key:i=>[...data.keys()][i],getItem:k=>data.get(k)??null,setItem:(k,v)=>data.set(k,v),removeItem:k=>data.delete(k)};
   window.CodexBridgeNativeOffline={request:async command=>{
    if(command.type==='cloudDiagnostic')diagnostics.push(command.state);
    if(command.type==='preview')return {sessions:[{id:JSON.stringify(['codex','local','cached']),title:'离线列表',syncedAt:1}]};
    return {foreground:true,allowPrefetch:false,allowTransfer:false,recordPages:1};
   }};
  },owner);
  await page.goto('/?case=session-menu');
  const status=page.locator('.offline-list-status:visible');
  await expect(status).toContainText('连接失败 · 只读');
  await expect(page.locator('#sessions')).toContainText('离线列表');
  expect(await page.evaluate(async()=>{try{await api('/api/sessions/cached/send',{text:'blocked'});return false;}catch{return true;}})).toBe(true);
  try{
   await status.getByRole('button',{name:'重新连接'}).click();
   await expect(status).toContainText('正在重试连接… · 只读');
   await expect.poll(()=>requests).toBe(2);
   expect(await page.evaluate(()=>OfflineChatReader.enabled)).toBe(true);
  }finally{release();} // Once online, refreshComputer also reads /api/auth.
  await expect(page.locator('#sessions')).toContainText('页面交互验证');
  await expect(status).toHaveCount(0);
  expect(await page.evaluate(()=>diagnostics)).toEqual(['start','http_503','retry','success']);
  expect(errors).toEqual([]);
 });
});

// Exercise the actual injected archive script and transferred main-frame message port.
test('cloud preview waits for the real native bridge handshake without waiting for online auth',async({page,context,baseURL})=>{
 const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await context.route('**/*',r=>new URL(r.request().url()).origin===baseURL?r.continue():r.abort());
 let release;const auth=new Promise(resolve=>release=resolve);
 await page.route('**/api/auth',async route=>{await auth;await route.fulfill({json:{authenticated:true,csrf:'live',sessionSync:owner,listCacheIdentity:'c'.repeat(64),enabledClients:['codex']}});});
 await context.addInitScript(owner=>{
  window.BridgeCloudWorkbench=true;window.prompt=()=>'';
  const data=new Map([['cloud-list-owner-v1',JSON.stringify({owner,name:'Native cache',lang:'zh'})],['codex-list-v1:'+owner.identity+':'+JSON.stringify(['',false,'all','recent']),JSON.stringify({rows:[{id:'cached',host:'local',title:'真实消息通道缓存',projectKey:'local|unassigned'}],sources:['desktop'],hosts:['local']})]]);
  window.BridgeLocalStateStorage={get length(){return data.size;},key:i=>[...data.keys()][i],getItem:k=>data.get(k)??null,setItem:(k,v)=>data.set(k,v),removeItem:k=>data.delete(k)};
 },owner);
 await page.goto('/?case=session-menu');
 try{
  await expect(page.locator('#bootstrap-status')).toBeVisible();
  await page.evaluate(mobileScripts);
  await page.evaluate(()=>{
   const channel=new MessageChannel();window.nativeCacheCommands=[];
   channel.port1.onmessage=event=>{
    if(event.data==='ready'){channel.port1.postMessage(JSON.stringify({state:{foreground:true,allowPrefetch:false,allowTransfer:false,networkAvailable:true}}));return;}
    const command=JSON.parse(event.data);nativeCacheCommands.push(command.type);
    channel.port1.postMessage(JSON.stringify({id:command.requestId,ok:true,value:command.type==='preview'?{sessions:[]}:{foreground:true,recordPages:1}}));
   };
   window.postMessage('fixture-token',location.origin,[channel.port2]);
  });
  await expect(page.locator('#app')).toBeVisible({timeout:3000});
  await expect(page.locator('#sessions')).toContainText('真实消息通道缓存');
  expect(await page.evaluate(()=>nativeCacheCommands)).toEqual(['preview']);
  expect(errors).toEqual([]);
 }finally{release();}
});
