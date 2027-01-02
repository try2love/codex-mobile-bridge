'use strict';
const {test, expect} = require('@playwright/test');
const path = require('node:path');
const storeSource = path.resolve(__dirname, '../../web/features/chat/offline-reader/composer-store.js');
const route = {provider:'codex', host:'local', session:'019fe103-126e-763d-8234-789136720eae'};
const owner = {authenticated:true, sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)}, draftIdentity:'fixture-gateway'};
const account = 'c'.repeat(64);
const archiveId = JSON.stringify([route.provider,route.host,route.session]);

function backend(context) {
  const posted = [], receipts = new Set();
  return context.route('**/delivery?**', async request => {
    const url = new URL(request.request().url()), id = url.searchParams.get('id');
    if (request.request().method() === 'GET') return request.fulfill({json:{deliveryVersion:1,account,ready:true,status:receipts.has(id)?'accepted':'notFound'}});
    const message = request.request().postDataJSON();
    expect(message.id).toBe(id); expect(message.sessionId).toBe(route.session);
    expect(url.searchParams.get('account')).toBe(account);
    expect(url.searchParams.get('gatewayId')).toBe(owner.sessionSync.gatewayId);
    posted.push(message); receipts.add(id);
    return request.fulfill({json:{id,status:'accepted'}});
  }).then(() => posted);
}
async function bindPage(page) {
  await page.evaluate(owner => {
    BridgeOfflineComposer.bind(owner,async (path,body) => {
      const response = await fetch(path,body === undefined ? {} : {method:'POST',body:JSON.stringify(body)});
      return response.json();
    });
  },owner);
}
test('浏览器重开后同一 IndexedDB 草稿保留，两页同时恢复只投递 A 一次',async ({context,page}) => {
  await context.route('**/__fixture_health', r=>r.fulfill({contentType:'text/html',body:'<html></html>'}));
  await context.route('**/api/auth',r=>r.fulfill({json:owner}));
  const posted = await backend(context);
  async function openStore(tab,offline) {
    await tab.goto('/__fixture_health');
    await tab.evaluate(offline => { window.OfflineChatReader = {cold:false,enabled:offline}; },offline);
    await tab.addScriptTag({path:storeSource}); await bindPage(tab);
  }
  await openStore(page,true);
  await page.evaluate(async ({route,account,owner}) => {
    await BridgeOfflineComposer.observe(route,{account,gateway:owner.draftIdentity,canSend:true});
    await BridgeOfflineComposer.saveDraft(route,{text:'A'});
    await Promise.all([BridgeOfflineComposer.enqueue(route,{text:'A',mode:'send'}),BridgeOfflineComposer.saveDraft(route,{text:'B'})]);
  },{route,account,owner});
  expect(posted).toHaveLength(0);
  const other = await context.newPage(); await openStore(other,true); await openStore(page,true);
  const before = await other.evaluate(route=>BridgeOfflineComposer.get(route),route);
  expect(before.draft.text).toBe('B'); expect(before.outbox[0].body.text).toBe('A');
  await Promise.all([page,other].map(tab=>tab.evaluate(async () => {OfflineChatReader.enabled=false; await BridgeOfflineComposer.flush();})));
  expect(posted.map(req=>req.text)).toEqual(['A']);
  const after = await page.evaluate(route=>BridgeOfflineComposer.get(route),route);
  expect(after.draft.text).toBe('B'); expect(after.outbox).toHaveLength(0);
});

test('冷启动离线会话不提前合成历史，点播时只预热本机音色',async({page,context})=>{
  const commands=[],network=[],voice='pack:user:'+'a'.repeat(32);
  await context.route('**/api/**',r=>{network.push(r.request().url());return r.abort();});
  await context.route(url=>url.searchParams.has('offline-voice'),async route=>{
    const response=await route.fetch();
    await route.fulfill({response,body:(await response.text()).replace('<html ','<html data-bridge-offline ')});
  });
  await context.exposeFunction('readLocalHistory',event=>{
    if(event.action==='list')return {lang:'zh',reading:{choices:{[archiveId]:voice}},
      sessions:[{id:archiveId,title:'本机朗读',syncedAt:1795200000000}]};
    if(event.action==='session')return {id:archiveId,before:null,turns:[{id:'turn',content:{messages:{
      answer:{key:'answer',role:'assistant',order:1,text:'这是第一句。接下来还有第二句。',row:{turnStatus:'completed'}}
    }}}]};
    if(event.action==='reading'){
      commands.push([event.sessionId,event.command]);
      if(event.command.op==='library')return {users:[{id:voice.split(':')[2],base:'zipvoice'}],
        bases:[{id:'zipvoice',ready:true}],speakers:[]};
    }
    return {status:'queued'};
  });
  await page.addInitScript(()=>{
    localStorage.setItem('bridge-reading:automatic','on');
    window.OfflineChatHost={postMessage(raw){
      const msg=JSON.parse(raw);
      void window.readLocalHistory(msg).then(r=>OfflineChatReader.receive(msg.id,r));
    }};
  });
  await page.goto('/?case=session-menu&offline-voice=1');
  await page.locator('#sessions .session').filter({hasText:'本机朗读'}).click();
  await expect(page.locator('.message.assistant')).toContainText('接下来还有第二句');
  expect(commands).toEqual([]);
  if(await page.locator('#back').isVisible())await page.locator('#back').click();
  await page.locator('#sessions .session').filter({hasText:'本机朗读'}).click();
  await page.locator('.message.assistant .message-speak').click();
  await expect.poll(()=>commands.find(([,c])=>c.op==='prime')).toEqual(
    [archiveId,{op:'prime',id:expect.any(String),voice,text:''}]);
  await expect.poll(()=>commands.find(([,c])=>c.op==='play')).toEqual(
    [archiveId,expect.objectContaining({voice,text:'这是第一句。'})]);
  expect(network).toEqual([]);
});

test('手机离线页面输入 A 并待发、B 留作草稿，冷重开与重连均保留 B',async ({page,context}) => {
  const table = new Map(), posted = await backend(context), closedWith = [];
  let resumeDraft, holdDraft = false;
  await context.route('**/api/activity',r=>r.fulfill({status:503,json:{error:'Activity temporarily unavailable'}}));
  await context.exposeFunction('composerArchive', async event => {
    const {sessionId} = event, action = event.type || event.action;
    if (action === 'close') closedWith.push(table.get(archiveId)?.value.draft?.text);
    if (holdDraft && action === 'composerWrite' && event.value?.draft?.text === '未发送草稿 B') {
      holdDraft = false;
      await new Promise(resolve => { resumeDraft = resolve; });
    }
    const old = table.get(sessionId) || {revision:0,value:null};
    if (action === 'composerRead') return old;
    if (action === 'composerWrite') {
      if (old.revision !== event.revision) return {...old,applied:false};
      const row = {revision:old.revision+1,value:event.value}; table.set(sessionId,row); return {...row,applied:true};
    }
    if (action === 'composerPending') return {sessions:[...table].filter(([,row])=>row.value.outbox?.length).map(([id])=>id)};
    if (action === 'list') return {sessions:[{id:archiveId,title:'离线投递测试',syncedAt:1795200000000}],lang:'zh',composerWritable:true};
    if (action === 'session') return {id:archiveId,title:'离线投递测试',turns:[],before:null,gaps:false};
    return {};
  });
  await context.addInitScript(()=>{
    window.OfflineChatHost={postMessage(raw){const event=JSON.parse(raw);void window.composerArchive(event).then(row=>OfflineChatReader.receive(event.id,row));}};
  });
  await page.goto('/?case=session-menu');
  await expect(page.locator('#app')).toBeVisible();
  async function nativeOnline() {
    await page.evaluate(owner => {
      window.CodexBridgeNativeOffline={request:window.composerArchive};
      window.BridgeChatSyncCache.owner = owner.sessionSync;
    },owner);
    await bindPage(page);
  }
  await nativeOnline();
  await page.evaluate(({route,account,owner})=>BridgeOfflineComposer.observe(route,{account,gateway:owner.draftIdentity,title:'离线投递测试',canSend:true}),{route,account,owner});
  await context.route(url=>url.searchParams.get('offline-composer-shell')==='1',async r=>{
    const reply=await r.fetch(); return r.fulfill({response:reply,body:(await reply.text()).replace('<html ','<html data-bridge-offline ')});
  });
  // Finish the online document's subscription before measuring a cold page.
  await page.close(); page = await context.newPage();
  let cold = true; const unexpected = [];
  await context.route('**/api/**',r=>{
    if (cold) { unexpected.push(r.request().url());return r.abort(); }
    if (new URL(r.request().url()).pathname === '/api/auth') return r.fulfill({json:owner});
    return r.fallback();
  });
  const openCold = async () => {
    await page.goto('/?case=session-menu&offline-composer-shell=1');
    await page.locator('#sessions .session').filter({hasText:'离线投递测试'}).click();
    await expect(page.locator('#composer textarea')).toBeEditable();
    await expect(page.locator('#notice')).toContainText('可编辑草稿');
  };
  await openCold();
  const input=page.locator('#composer textarea');
  await input.fill('离线消息 A');
  await page.getByRole('button',{name:'存入待发'}).click();
  await expect(page.locator('.offline-outbox:visible')).toContainText('离线消息 A');
  holdDraft = true;
  await input.fill('未发送草稿 B');
  await expect.poll(()=>typeof resumeDraft).toBe('function');
  if (page.viewportSize().width<=1100) await page.evaluate(()=>OfflineChatReader.back());
  const home=page.locator('#computers-button');
  await expect(home).toBeVisible();
  await home.evaluate(button=>{button.click();button.click();});
  expect(closedWith).toEqual([]);
  resumeDraft();
  await expect.poll(()=>closedWith).toEqual(['未发送草稿 B']);
  await openCold();
  await expect(input).toHaveValue('未发送草稿 B');
  await expect(page.locator('.offline-outbox:visible')).toContainText('离线消息 A');
  expect(unexpected).toEqual([]); expect(posted).toHaveLength(0);
  cold=false;
  await page.goto('/?case=session-menu'); await expect(page.locator('#app')).toBeVisible();
  await nativeOnline();
  const stillConnected = await page.evaluate(async () => {
    let status;
    try { await api('/api/activity',{hosts:['local']}); } catch (error) { status=error.status; }
    return {status,offline:OfflineChatReader.enabled};
  });
  expect(stillConnected).toEqual({status:503,offline:false});
  await page.evaluate(()=>BridgeOfflineComposer.flush());
  await expect.poll(()=>posted.map(item=>item.text)).toEqual(['离线消息 A']);
  await expect.poll(()=>table.get(archiveId).value.outbox.length).toBe(0);
  expect(table.get(archiveId).value.draft.text).toBe('未发送草稿 B');
});

for(const [mode,title] of [
  ['history','保留记录只读、无网络且能退出，多 Agent'],
  ['failure','保留记录只读、无网络且能退出，本机读取失败'],
  ['saved','冷启动离线电脑可从多 Agent 列表直接返回电脑列表'],
])test(title,async({page,context})=>{
  const failure=mode==='failure',saved=mode==='saved';
  const network=[],actions=[];
  await context.route('**/api/**',r=>{network.push(r.request().url());return r.abort();});
  await context.route(url=>url.searchParams.has('archive-test'),async route=>{
    const response=await route.fetch();
    await route.fulfill({response,body:(await response.text()).replace('<html ','<html data-bridge-offline ')});
  });
  await context.exposeFunction('readLocalHistory',event=>{
    actions.push(event.action);
    if(event.action==='list')return failure?{error:'unavailable'}:{historyOnly:!saved,composerWritable:true,name:'留存电脑',lang:'zh',sessions:[
      {id:archiveId,title:'保留记录会话',syncedAt:1795200000000},
      {id:JSON.stringify(['claude','local','second']),title:'另一条会话',syncedAt:1795200000000}]};
    if(saved&&event.action==='composerRead')return {revision:0,value:null};
    if(saved&&event.action==='composerWrite')return {error:'unavailable'};
    if(event.action==='session')return {id:event.sessionId,title:'保留记录会话',turns:[],before:null,gaps:false};
    return {};
  });
  await context.addInitScript(webkit=>{
    const postMessage=message=>window.readLocalHistory(message).then(r=>window.OfflineChatReader.receive(message.id,r));
    if(webkit)window.webkit={messageHandlers:{offlineChat:{postMessage}}};
    else window.OfflineChatHost={postMessage:raw=>postMessage(JSON.parse(raw))};
  },saved);
  await page.goto('/?case=session-menu&archive-test=1');
  if(failure){
    await expect(page.locator('#bootstrap-status')).toContainText(/Cannot read offline history|无法读取本机离线记录/);
    await page.locator('#bootstrap-status button').filter({hasText:/Exit offline history|退出离线记录浏览/}).click();
  }else if(saved){
    await expect(page.locator('#sessions .session').filter({hasText:'保留记录会话'})).toBeVisible();
    const home=page.locator('.sidebar-foot').getByRole('button',{name:'返回电脑列表'});
    await expect(home).toBeVisible();
    await expect(page.locator('#exit-offline-records')).toHaveCount(0);
    await page.evaluate(()=>{
      document.documentElement.classList.add('bridge-mobile');
      return clientNavigation.choose('claude');
    });
    await expect.poll(()=>page.evaluate(()=>desktopSessions.rowsRoot.textContent)).toContain('另一条会话');
    const current=page.url();
    await page.evaluate(route=>{
      void BridgeOfflineComposer.saveDraft(route,{text:'未保存'}).catch(()=>{});
      document.getElementById('computers-button').click();
    },route);
    await expect(page.locator('#toast')).toContainText('离线草稿保存失败');
    expect(actions).not.toContain('close');
    await home.click();
    await expect.poll(()=>actions.filter(a=>a==='close')).toHaveLength(1);
    expect(page.url()).toBe(current);
  }else{
    const item=page.locator('#sessions .session').filter({hasText:'保留记录会话'});
    await expect(item).toBeVisible();
    await expect(page.locator('.sidebar-foot button:visible')).toHaveCount(1);
    await item.click();
    await expect(page.locator('#notice')).toContainText('只读');
    await expect(page.locator('#composer')).not.toBeVisible();
    await page.evaluate(()=>{OfflineChatReader.reconnect();OfflineChatReader.back();});
    await page.evaluate(()=>clientNavigation.choose('claude'));
    await expect.poll(()=>page.evaluate(()=>desktopSessions.rowsRoot.textContent)).toContain('另一条会话');
    await expect(page.locator('.sidebar-foot button:visible')).toHaveCount(1);
    await page.locator('#exit-offline-records').click();
  }
  await expect.poll(()=>actions.at(-1)).toBe('close');
  const allowed=['list','session','close'];
  if(saved)allowed.push('composerRead','composerWrite');
  expect(actions.filter(a=>!allowed.includes(a))).toEqual([]);
  expect(network).toEqual([]);
});
