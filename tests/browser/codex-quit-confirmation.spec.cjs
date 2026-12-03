'use strict';
const {test,expect}=require('@playwright/test');
const http=require('node:http');
const fs=require('node:fs');
const path=require('node:path');
const root=path.resolve(__dirname,'../..');
let server,origin,state;
test.beforeAll(async()=>{
 server=http.createServer((request,response)=>{
  if(request.method==='POST'&&request.url==='/api/clients'){
   const chunks=[];request.on('data',chunk=>chunks.push(chunk));request.on('end',()=>{
    const body=JSON.parse(Buffer.concat(chunks));state.requests.push(body);
    response.setHeader('Content-Type','application/json');
    if(!state.capability){response.statusCode=400;response.end(JSON.stringify({error:'Legacy task state unavailable'}));return;}
    if(body.prepareQuitConfirmation===true){state.pending=true;response.end(JSON.stringify({clients:[{...state.client,enabled:true}],quitConfirmation:{token:state.token,reason:'读取 SSH 主机“Fixture SSH”的会话索引超时，请检查该主机的 SSH 连接后重试',expiresAt:Date.now()/1000+300}}));return;}
    if(!state.pending||body.quitConfirmation!==state.token){response.statusCode=400;response.end(JSON.stringify({error:'Invalid fixture confirmation'}));return;}
    state.pending=false;
    if(body.cancelQuitConfirmation===true){response.end(JSON.stringify({clients:[{...state.client,enabled:true}]}));return;}
    if(body.acknowledgeUnavailable!==true){response.statusCode=400;response.end(JSON.stringify({error:'Missing explicit fixture confirmation'}));return;}
    state.dispatches++;response.end(JSON.stringify({clients:[{...state.client,enabled:false}]}));
   });return;
  }
  const assets={'/i18n.js':'web/shared/i18n.js','/lifecycle.js':'web/features/clients/client-lifecycle.js','/navigation.js':'web/features/clients/client-navigation.js','/desktop.js':'desktop/features/clients/desktop-sessions.js'};
  if(assets[request.url]){response.setHeader('Content-Type','text/javascript');response.end(fs.readFileSync(path.join(root,assets[request.url])));return;}
  response.setHeader('Content-Type','text/html');
  response.end('<!doctype html><html><meta charset="utf-8"><title>Codex 正常退出</title><style>body{font:16px system-ui;background:#f5f5f7;color:#202124;padding:24px}button{font:inherit;padding:10px 16px;border:1px solid #aaa;border-radius:8px;background:white;cursor:pointer}dialog{box-sizing:border-box;max-width:min(520px,calc(100vw - 24px));border:1px solid #ccc;border-radius:14px;padding:24px;line-height:1.6}dialog::backdrop{background:#0004}.client-disable-options{display:flex;flex-direction:column;gap:10px}strong,small{display:block}small{font-size:13px;color:#666}h2{font-size:20px;margin-top:0}</style><h1>Codex</h1><p id="state">已启用</p><button id="quit">退出电脑 App</button><script src="/i18n.js"></script><script src="/lifecycle.js"></script><script src="/navigation.js"></script><script src="/desktop.js"></script></html>');
 });
 await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));origin='http://127.0.0.1:'+server.address().port;
});
test.afterAll(async()=>{server.closeAllConnections();await new Promise(resolve=>server.close(resolve));});
for(const surface of ['desktop','web'])test(`${surface} normal quit uses real HTTP and one shared confirmation dialog`,async({page,context},info)=>{
 state={token:'c'.repeat(48),requests:[],dispatches:0,pending:false,capability:true,client:{id:'codex',name:'Codex',enabled:true,running:true,quitConfirmationSupported:true}};
 await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
 await page.goto(origin);
 await page.evaluate(({surface,client})=>{
  const send=async payload=>{const response=await fetch('/api/clients',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload)});const value=await response.json();if(!response.ok)throw Object.assign(Error(value.error),{status:response.status});return value;};
  const controller=Object.create((surface==='desktop'?DesktopConnectionsPanel:ClientNavigation).prototype);
  Object.assign(controller,{clients:[client],clientsRevision:0,statusRevision:0,revision:0,pending:new Set(),provider:'codex',gatewayRunning:true,operationFailures:new Map(),managementClients(){return this.clients;},hasUncertain(){return false;},withClientEnabled(id,enabled){return this.clients.map(row=>row.id===id?{...row,enabled}:row);},paint(){},renderClients(){},renderScan(){},refreshClients:async()=>{},refresh:async()=>{},feedback:message=>window.lastFailure=message,view:{},api:{desktopSessions:send},request:(_,payload)=>send(payload),applyClients(value){if(value.clients)this.clients=value.clients;}});
  window.controller=controller;window.finished=false;
  document.getElementById('quit').onclick=()=>{window.finished=false;window.lastFailure=null;const operation=surface==='desktop'?controller.toggleClient('codex',false):controller.toggle('codex',false);operation.catch(error=>window.lastFailure=error.message).finally(()=>{window.finished=true;document.getElementById('state').textContent=controller.clients[0].enabled?'已启用':'已停用';});};
 },{surface,client:state.client});
 for(const accept of [false,true]){
  await page.getByRole('button',{name:'退出电脑 App',exact:true}).click();
  await page.getByRole('button',{name:/^正常退出电脑 App/}).click();
  const dialog=page.getByRole('dialog');await expect(dialog).toContainText('Fixture SSH');await expect(dialog).toContainText('超时');
  await expect(dialog).toContainText('正常退出可能中断');expect(state.dispatches).toBe(0);
  expect(await page.evaluate(()=>controller.clients[0].enabled)).toBe(true);
  if(!accept&&surface==='web'&&info.project.name==='chromium-narrow')await page.screenshot({path:path.join(root,'.tmp/windows-normal-quit-20261201/confirmation-narrow.png'),fullPage:true});
  await dialog.getByRole('button',{name:accept?'确认退出':'取消',exact:true}).click();
  await expect.poll(()=>page.evaluate(()=>window.finished)).toBe(true);
  expect(await page.evaluate(()=>window.lastFailure)).toBeNull();expect(await page.evaluate(()=>controller.clients[0].enabled)).toBe(!accept);
  expect(state.requests.at(-1).quitConfirmation).toBe(state.token);
  expect(state.requests.at(-1).acknowledgeUnavailable).toBe(accept?true:undefined);
  expect(state.requests.at(-1).cancelQuitConfirmation).toBe(accept?undefined:true);
 }
 expect(state.dispatches).toBe(1);expect(state.requests).toHaveLength(4);
 // A newer bundled Web with an older gateway must send only the old request.
 state.capability=false;state.requests=[];
 await page.evaluate(()=>{controller.clients=[{id:'codex',name:'Codex',enabled:true,running:true}];});
 await page.getByRole('button',{name:'退出电脑 App',exact:true}).click();await page.getByRole('button',{name:/^正常退出电脑 App/}).click();
 await expect.poll(()=>page.evaluate(()=>window.finished)).toBe(true);
 expect(state.requests).toHaveLength(1);expect(state.requests[0]).not.toHaveProperty('prepareQuitConfirmation');expect(state.requests[0]).not.toHaveProperty('quitConfirmation');
 expect(await page.evaluate(()=>controller.clients[0].enabled)).toBe(true);expect(await page.evaluate(()=>window.lastFailure)).toContain('Legacy task state unavailable');expect(state.dispatches).toBe(1);
});
