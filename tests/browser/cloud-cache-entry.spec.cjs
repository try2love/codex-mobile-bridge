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

// WKWebView installs scripts at document end. ArkWeb installs them before the cloud host.
for(const platform of ['iOS','HarmonyOS'])test(platform+' gets a verified snapshot through the prompt bridge before live auth',async({page,context,baseURL})=>{
 await context.route('**/*',r=>new URL(r.request().url()).origin===baseURL?r.continue():r.abort());
 let release;const auth=new Promise(resolve=>release=resolve);
 await page.route('**/api/auth',async route=>{await auth;await route.fulfill({json:{authenticated:true,csrf:'live',sessionSync:owner,enabledClients:['codex']}});});
 const script=readFileSync(path.join(root,'mobile/shared/web/mobile-offline.js'),'utf8').replaceAll('__BRIDGE_CLIPBOARD_TOKEN__','fixture-token');
 const setup=({platform,owner},inject)=>{
  Object.defineProperty(navigator,'userAgent',{value:'BridgeMobile/150-'+platform});
  window.nativeCacheCommands=[];
  window.prompt=(label,payload)=>{
   if(label!=='codexbridge-offline:fixture-token')return null;
   const command=JSON.parse(payload),id=command.requestId;
   nativeCacheCommands.push(command);
   queueMicrotask(()=>{
    const reply=value=>window.CodexBridgeNativeOffline.receive('fixture-token',value);
    if(command.type==='ready')reply({state:{foreground:true,allowPrefetch:false}});
    const preview=command.type==='preview'&&command.action==='list'&&command.snapshotOnly&&
     command.gatewayId===owner.gatewayId&&command.identity===owner.identity;
    reply({id,ok:command.type!=='preview'||preview,value:preview?{sessions:[],composerWritable:false}:{}});
   });
   return 'queued';
  };
  if(platform==='HarmonyOS')inject();
  window.BridgeCloudWorkbench=true;
  const data=new Map([['cloud-list-owner-v1',JSON.stringify({owner,name:'Cache',lang:'zh'})],
   ['codex-list-v1:'+owner.identity+':'+JSON.stringify(['',false,'all','recent']),JSON.stringify({rows:[{id:'cached',host:'local',title:'已缓存的聊天',projectName:'工作项目'}]})]]);
  window.BridgeLocalStateStorage={get length(){return data.size;},key:i=>[...data.keys()][i],getItem:k=>data.get(k)??null,setItem:(k,v)=>data.set(k,v),removeItem:k=>data.delete(k)};
 };
 await context.addInitScript({content:`(${setup})(${JSON.stringify({platform,owner})},()=>{${script}})`});
 try{
  await page.goto('/?case=session-menu',{waitUntil:'domcontentloaded'});
  if(platform==='iOS')await page.evaluate(script);
  await expect(page.locator('#sessions')).toContainText('已缓存的聊天',{timeout:3000});
  expect(await page.evaluate(()=>nativeCacheCommands.map(c=>c.type))).toEqual(['ready','preview']);
  expect(await page.evaluate(()=>[OfflineChatReader.enabled,Boolean(csrf)])).toEqual([true,false]);
  release();
  await expect(page.locator('#sessions')).toContainText('页面交互验证');
  expect(await page.evaluate(()=>[OfflineChatReader.enabled,csrf])).toEqual([false,'live']);
 }finally{release();}
});

for(const local of [true,false])test('inline reply images use the authenticated phone view '+(local?'direct':'relay'),async({page,baseURL})=>{
  // Match the app-owned WebView, which accepts local image object URLs.
  await page.route('**/?case=success',async route=>{
    const response=await route.fetch(),headers=response.headers();
    headers['content-security-policy']=headers['content-security-policy'].replace("img-src 'self' data:","img-src 'self' data: blob:");
    await route.fulfill({response,headers});
  });
  await page.goto('/?case=success');
  await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(()=>BridgeFeatures.load('chat'));
  const grant='8'.repeat(32), prefix=local?'/d/'+grant:'';
  const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a8XcAAAAASUVORK5CYII=','base64');
  const requests=[];
  await page.route('**/api/sessions/11111111-1111-4111-8111-111111111111/files/*',async route=>{
    const req=route.request();
    const verified=req.headers()['x-cmb-cloud-view']===grant;
    requests.push({path:new URL(req.url()).pathname,verified,kind:req.resourceType()});
    return route.fulfill({status:verified?200:403,contentType:'image/png',body:verified?png:Buffer.alloc(0)});
  });
  await page.route('**/__mobile_host.js',route=>route.fulfill({contentType:'text/javascript',body:readFileSync(path.join(root,'mobile/shared/cloud/src/host.js'))}));
  await page.evaluate(({local,grant,prefix})=>{
    history.replaceState(null,'',local?prefix+'/':'/#cmb-cloud='+grant);
  },{local,grant,prefix});
  await page.addScriptTag({url:baseURL+'/__mobile_host.js'});
  await page.evaluate(prefix=>{
    const box=document.createElement('div');
    box.id='reply-image-test';box.style.cssText='position:fixed;inset:0;z-index:20;overflow:auto;background:white';
    document.body.prepend(box);
    const files=['settings','fast'].map((id,index)=>({id:String(index).repeat(64),image:true,reference:'/project/'+id+'.png',name:id+'.png'}));
    renderMarkdown(box,'![设置按钮](/project/settings.png)\n\n![Fast 标识](/project/fast.png)\n\n![外部](https://outside.invalid/a.png)',files,
      file=>prefix+'/api/sessions/11111111-1111-4111-8111-111111111111/files/'+file.id);
    const far=document.createElement('div');
    far.style.marginTop='300vh';far.id='deferred-test';box.append(far);
    renderMarkdown(far,'![稍后](/project/settings.png)',files,
      ()=>prefix+'/api/sessions/11111111-1111-4111-8111-111111111111/files/'+'a'.repeat(64));
  },prefix);
  const images=page.locator('#reply-image-test > .markdown-body img');
  await expect(images).toHaveCount(2);
  await expect.poll(()=>images.evaluateAll(items=>items.map(n=>n.naturalWidth>0)),{timeout:3500}).toEqual([true,true]);
  expect(requests).toHaveLength(2);
  expect(requests.every(r=>r.verified&&r.kind==='fetch')).toBeTruthy();
  expect(await images.first().getAttribute('data-image-preview')).toBe(prefix+'/api/sessions/11111111-1111-4111-8111-111111111111/files/'+'0'.repeat(64));
  await images.first().click();
  await expect.poll(()=>page.locator('#image-preview-dialog img').evaluate(img=>img.naturalWidth)).toBe(1);
  expect(requests).toHaveLength(2);
  await page.keyboard.press('Escape');
  await page.locator('#deferred-test').scrollIntoViewIfNeeded();
  await expect.poll(()=>requests.length).toBe(3);
  await expect(page.locator('#reply-image-test a')).toHaveAttribute('href','https://outside.invalid/a.png');
});
