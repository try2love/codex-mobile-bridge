'use strict';
const {test,expect,transferTest}=require('./transfer-gateway.cjs');

test.beforeEach(async({context})=>{
  // Cold/committed-cache byte comparisons disable background warming. The
  // list-prefetch suite separately exercises the ordinary network policy.
  await context.addInitScript(()=>Object.defineProperty(navigator,'connection',{value:{saveData:true},configurable:true}));
});

async function mappedBytes(pages){
  const bytes={};
  for(const mode of ['recent','older','process','body']){
    const responses=pages.filter(page=>page.mode===mode);
    bytes[mode]=await Promise.all(responses.map(async({response})=>(await response.body()).length));
  }
  return bytes;
}

const syncResponse=(page,mode)=>page.waitForResponse(response=>{
  const url=new URL(response.url());
  return url.pathname.endsWith('/sync')&&url.searchParams.get('mode')===mode;
});

function sessionSubscriptions(page){
  const streams=[],polls=[];
  // A replaced document can lose its socket-close event during navigation.
  // Count the current document only; duplicate streams within it still fail.
  page.on('framenavigated',frame=>{if(frame===page.mainFrame())streams.length=0;});
  page.on('websocket',socket=>{
    if(new URL(socket.url()).pathname!=='/api/updates')return;
    const stream={sessions:[],closed:false,received:false};streams.push(stream);
    socket.on('framesent',({payload})=>{
      if(typeof payload==='string'){
        stream.specs=JSON.parse(payload).specs;
        stream.sessions=stream.specs.filter(spec=>spec.kind==='session').map(spec=>spec.id);
      }
    });
    socket.on('framereceived',({payload})=>{
      const frame=JSON.parse(payload);
      if(frame.changed?.some(index=>stream.specs?.[index]?.kind==='session'))stream.received=true;
    });
    socket.on('close',()=>stream.closed=true);
  });
  page.on('request',request=>{if(new URL(request.url()).searchParams.get('mode')==='watch')polls.push(request.url());});
  return {polls,selected:()=>streams.filter(stream=>!stream.closed&&stream.received).flatMap(stream=>stream.sessions)};
}

async function readCommittedSession(page,provider,id,deterministic=false){
  // A saved list can paint before /api/auth has bound the cache owner.
  await page.waitForFunction(()=>!!window.BridgeChatSyncCache?.owner);
  return page.evaluate(async({provider,id,deterministic})=>{
    const cache=BridgeChatSyncCache,scope=cache.scope(provider,'local',id);
    await cache.disk.open();
    const recent=await cache.read(scope,'recent',{}),process=[];
    for(const manifest of await cache.disk.list('page',scope)){
      const [mode,...pairs]=JSON.parse(manifest.key);
      if(mode==='process'){
        const saved=await cache.read(scope,mode,Object.fromEntries(pairs));
        if(!saved){
          const rows=await cache.disk.get(scope,'row',manifest.value.index.map(item=>item.key));
          throw Error('Committed process cache is unavailable: '+JSON.stringify({key:manifest.key,
            permitted:cache.permitted(scope),missing:manifest.value.index.filter((item,i)=>rows[i]?.version!==item.version)}));
        }
        process.push(...saved.rows);
      }
    }
    if(deterministic){
      // Verify real IndexedDB durability first, then isolate byte-reuse checks
      // from OS storage latency using the same production volatile backend.
      const original=cache.disk,db=await original.open();
      if(!db)throw Error('Committed IndexedDB is unavailable');
      const records=await new Promise((resolve,reject)=>{
        const request=db.transaction('records').objectStore('records').getAll();
        request.onsuccess=()=>resolve(request.result);request.onerror=()=>reject(request.error);
      });
      const memory=new original.constructor(null);
      for(const record of records)memory.volatile.set(record.id,record);
      window.transferPersistedDisk=original;cache.disk=memory;
    }
    return {recent:recent?.rows||[],process:[...new Map(process.map(row=>[row.key,row])).values()]};
  },{provider,id,deterministic});
}

test('a slow IndexedDB lookup falls back twice before storage resumes and preserves committed bytes',async({page,context,transfer},info)=>{
  const {origin}=transfer;
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    await page.goto(origin);await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');await page.locator('#login-button').click();
    const entry=page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'});
    await entry.click();await expect(page.locator('#messages')).toContainText('Answer 89');
    const id=await entry.getAttribute('data-id');
    await page.evaluate(async()=>{await Promise.all(BridgeChatSyncCache.pending.values());});
    await page.goto(origin+'/?storage=slow');await expect(entry).toBeVisible();
    const saved=await readCommittedSession(page,'codex',id);
    expect(saved.recent.some(row=>row.text==='Answer 89')).toBe(true);
    const evidence=await page.evaluate(async id=>{
      const cache=BridgeChatSyncCache,scope=cache.scope('codex','local',id),disk=cache.disk;
      const prewarmed=await cache.known(scope,'recent',{}),before=await cache.read(scope,'recent',{});
      let release,released=false;const gate=new Promise(resolve=>{release=()=>{released=true;resolve();};});
      const readRefs=disk.readRefs,methods={},stages=[],requests=[];
      disk.readRefs=async function(...args){await gate;return Reflect.apply(readRefs,this,args);};
      for(const name of ['known','afterProbe','hydrateOnline']){
        methods[name]=cache[name];
        cache[name]=async function(...args){
          const stage={name,complete:false};stages.push(stage);
          const value=await Reflect.apply(methods[name],this,args);stage.complete=true;return value;
        };
      }
      const target={scope,url:sessionUrl(id,'sync','local'),authorized:()=>cache.active(scope),request:async(url,...args)=>{
        const known=new URL(url,location.href).searchParams.getAll('known').length;
        const wire=await api(url,...args);
        requests.push({known,rows:wire.rows.length,released,pendingStages:stages.filter(row=>!row.complete).map(row=>row.name)});
        return wire;
      }};
      try{
        for(let attempt=0;attempt<2;attempt++){
          cache.resident.clear();
          const value=await BridgeChatSync.read(target,'recent',{},'manual',()=>true);
          if(!value.rows.some(row=>row.text==='Answer 89'))throw Error('Authenticated network content was not returned');
        }
      }finally{
        release();disk.readRefs=readRefs;Object.assign(cache,methods);
        await Promise.all(cache.pending.values());
      }
      const after=await cache.read(scope,'recent',{});
      return {prewarmKnown:prewarmed.getAll('known').length,requests,
        committedRowsUnchanged:JSON.stringify(before.rows)===JSON.stringify(after.rows)};
    },id);
    expect(evidence.prewarmKnown).toBeGreaterThan(0);
    expect(evidence.requests).toHaveLength(2);
    for(const request of evidence.requests){
      expect(request.known).toBe(0);expect(request.rows).toBe(21);expect(request.released).toBe(false);
      expect(request.pendingStages.length).toBeGreaterThan(0);expect(request.pendingStages.every(name=>name==='known')).toBe(true);
    }
    expect(evidence.committedRowsUnchanged).toBe(true);
    await info.attach('slow-indexeddb-budget',{contentType:'application/json',body:JSON.stringify(evidence)});
});

test('an Android foreground chat recovers a changed process cursor without reloading the page',async({page,context,transfer})=>{
  const {origin}=transfer;
  const updates=sessionSubscriptions(page);
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    await page.addInitScript(()=>{
      Object.defineProperty(navigator,'userAgent',{value:navigator.userAgent+' BridgeMobile/0.1-Android'});
      window.CodexBridgeNativeOffline={request:async()=>({recordPages:1,foreground:true,allowTransfer:true,clearRevision:0,turns:[]})};
    });
    let processReads=0,recentReads=0;
    await page.route(url=>url.pathname.endsWith('/sync'),async route=>{
      const mode=new URL(route.request().url()).searchParams.get('mode');
      if(mode==='recent')recentReads++;
      if(mode==='process'&&++processReads===1)return route.fulfill({status:409,contentType:'application/json',body:JSON.stringify({error:'过程记录已变化，正在更新',code:'sync_cursor_changed'})});
      return route.continue();
    });
    await page.goto(origin);
    await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');await page.locator('#login-button').click();
    const baseline=recentReads;
    await page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'}).click();
    await expect(page.locator('#messages')).toContainText('Answer 89');
    await page.evaluate(()=>window.recoveryDocumentMarker='same-document');
    const completion=page.locator('#messages').getByRole('button',{name:'已完成',exact:true}).last();
    if(await completion.getAttribute('aria-expanded')!=='true')await completion.click();
    const steps=page.locator('#messages .activity:not(.chat-process-collapsed)'),next=page.locator('#messages').getByRole('button',{name:'加载后续过程',exact:true});
    await expect.poll(async()=>await steps.count()===24||await next.isVisible()).toBe(true);
    if(await steps.count()<24)await next.click();
    await expect(page.locator('#messages .activity:not(.chat-process-collapsed)')).toHaveCount(24);
    await expect(page.locator('#messages').getByRole('button',{name:/读取失败，点击重试|加载后续过程/})).toHaveCount(0);
    expect(recentReads).toBeGreaterThan(baseline+1);expect(processReads).toBeGreaterThan(1);
    expect(await page.evaluate(()=>window.recoveryDocumentMarker)).toBe('same-document');
    // The first session subscription can arrive after process recovery.
    // Include its catch-up read in the baseline for repeated foreground events.
    const selected=await page.evaluate(()=>currentId);
    await expect.poll(updates.selected).toEqual([selected]);
    // Android can publish repeated foreground=true storage/network facts. They
    // must not continually restart recent reads or abort the current watch.
    await page.waitForFunction(()=>!chatTimeline.sync.reading&&!chatTimeline.sync.starting);
    const before=recentReads;
    await page.evaluate(()=>{for(let i=0;i<5;i++)window.dispatchEvent(new CustomEvent('bridge-chat-foreground',{detail:{foreground:true}}));});
    await page.waitForTimeout(600);expect(recentReads).toBe(before);
    expect(updates.selected()).toEqual([selected]);
});

test('process metadata remains visible and native read-only status stays below chat tabs',async({page,context,transfer},info)=>{
  const {origin}=transfer;
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    await page.addInitScript(()=>{
      Object.defineProperty(navigator,'userAgent',{value:navigator.userAgent+' BridgeMobile/0.1-Android'});
      window.CodexBridgeNativeOffline={request:async event=>{
        if(event.type==='list')return {sessions:[{id:JSON.stringify(['codex','local',currentId]),title:'Saved fixture',syncedAt:1700000000000}]};
        if(event.type==='session')return {recordPage:1,id:event.sessionId,rows:[],turns:[],hasMore:false,syncedAt:1700000000000};
        return {recordPages:1,foreground:true,clearRevision:'0',turns:[]};
      }};
    });
    await page.goto(origin);await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');await page.locator('#login-button').click();
    await page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'}).click();await expect(page.locator('#messages')).toContainText('Answer 89');
    await page.evaluate(()=>{
      const rows=[{role:'assistant',phase:'commentary'},{role:'user',interaction:'steer',originalQuestion:false},{role:'reasoning',kind:'reasoning'},{role:'activity',kind:'commandExecution'}];
      const holder=document.createElement('div');holder.id='metadata-fixture';
      for(const [index,row] of rows.entries())holder.append(chatTimeline.renderRow({...row,key:'metadata-'+index,model:'recorded-model',effort:'high',timestamp:1700000000000,text:'Intermediate '+index,turnStatus:'completed'}));
      // The live timeline owns its children and removes synthetic rows on a
      // refresh. Keep this renderer probe beside it until its checks finish.
      document.getElementById('messages').after(holder);
    });
    const fixture=page.locator('#metadata-fixture'),assistant=fixture.locator('.message.assistant');
    await expect(assistant.locator('.who')).toHaveText('CODEX recorded-model high');
    await expect(assistant.locator('.who time')).toHaveCount(0);
    const time=assistant.locator('.message-actions time');await expect(time).toHaveAttribute('datetime',new Date(1700000000000).toISOString());
    await expect(assistant.locator('.message-actions > button')).toHaveText(['复制','引用','朗读']);
    expect(await time.evaluate(node=>node.previousElementSibling?.textContent)).toBe('朗读');
    await expect(fixture.locator('.message.user .who')).toBeHidden();
    for(const activity of await fixture.locator('details.activity').all()){
      await expect(activity.locator('summary')).not.toContainText('recorded-model');await expect(activity.locator('time')).toHaveCount(0);
    }
    await expect(fixture).not.toContainText('未记录');
    await fixture.evaluate(node=>node.remove());
    await page.evaluate(()=>window.dispatchEvent(new Event('offline')));
    const notice=page.locator('#notice');await expect(notice).toContainText('只读');await expect(notice).toHaveClass(/offline-readonly-notice/);
    await expect(page.locator('#composer #notice')).toHaveCount(0);await expect(page.locator('#composer')).toBeVisible();await expect(page.locator('#message')).toHaveCSS('visibility','visible');
    const bounds=await page.evaluate(()=>({tabs:document.getElementById('timeline').closest('.wb-layout').previousElementSibling.getBoundingClientRect().bottom,
      notice:document.getElementById('notice').getBoundingClientRect().toJSON(),timeline:document.getElementById('timeline').getBoundingClientRect().top}));
    expect(bounds.notice.y).toBeGreaterThanOrEqual(bounds.tabs-1);expect(bounds.notice.bottom).toBeLessThanOrEqual(bounds.timeline+1);
    const screenshot=info.outputPath('readonly-banner.png');await page.screenshot({path:screenshot});await info.attach('readonly-banner',{path:screenshot,contentType:'image/png'});
    await notice.getByRole('button',{name:'关闭提示',exact:true}).click();await expect(notice).toBeHidden();
    await page.evaluate(()=>{const text=document.getElementById('notice-text');text.textContent=text.textContent;document.getElementById('notice').hidden=false;});
    await expect(notice).toBeHidden();expect(await page.evaluate(()=>OfflineChatReader.enabled)).toBe(true);
    await page.evaluate(()=>{document.getElementById('notice-text').textContent='连接状态已变化';document.getElementById('notice').hidden=false;});
    await expect(notice).toBeVisible();
});

test('opening a native chat with an earlier cache cleanup loads without returning to latest',async({page,context,transfer},info)=>{
  const {origin}=transfer;
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    await page.goto(origin);
    await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');
    const login=page.waitForResponse(response=>new URL(response.url()).pathname==='/api/login');
    await page.locator('#login-button').click();
    expect((await login).status()).toBe(200);
    const entry=page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'});
    await expect(entry).toBeVisible();
    await page.evaluate(()=>{
      window.nativeCleanupEvents=[];
      window.addEventListener('bridge-cache-cleared',event=>nativeCleanupEvents.push(event.detail));
      window.CodexBridgeNativeOffline={request:async event=>event.type==='state'?{
        allowPrefetch:false,allowTransfer:true,clearRevision:1,
        tombstones:event.sessionId?{[event.sessionId]:['turn-0']}:{},
      }:null};
      // Match the native bridge's completed auth binding before opening a chat.
      BridgeChatSyncCache.nativeState={clearRevision:1};
      BridgeChatSyncCache.nativeReady=Promise.resolve(BridgeChatSyncCache.nativeState);
    });
    await entry.click();
    await expect.poll(()=>page.evaluate(()=>BridgeChatSyncCache.nativeState?.clearRevision)).toBe(1);
    expect(await page.evaluate(()=>nativeCleanupEvents)).toEqual([]);
    await expect(page.locator('#messages')).toContainText('Answer 89');
    await info.attach('native-opening-state',{contentType:'application/json',body:JSON.stringify(await page.evaluate(()=>({
      status:document.getElementById('status').textContent,rows:chatTimeline.rows.size,
      needsRefill:chatTimeline.sync.needsRefill,removedTurns:chatTimeline.sync.initial?.removedTurns,
    })))});
    await expect(page.locator('#messages')).toContainText('Answer 89');
    await expect(page.locator('#status')).toHaveText(/已连接|历史记录/);
    await page.locator('#chat-details-button').click();
    await expect(page.locator('dialog.session-menu')).toBeVisible();
});

const harnessTest=transferTest({provider:'deepseek-control'});
// Each native projection includes the filesystem checks before and after the
// plugin call. A write can also have one older sync already in flight.
const expectHarness=expect.configure({timeout:15000});

async function selectHarness(page,context,transfer){
  const {origin}=transfer;
  await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  const writes=[];
  page.on('request',request=>{
    if(request.method()==='POST'&&request.url().includes('/desktop-sessions/deepseek/')){
      writes.push(new URL(request.url()).pathname.split('/').pop());
    }
  });
  await page.goto(origin);
  await page.locator('#username').fill('fixture');
  await page.locator('#password').fill('session-transfer-test-only');
  await page.locator('#login-button').click();
  await page.waitForFunction(()=>typeof clientNavigation!=='undefined'&&clientNavigation.managementClients().some(row=>row.id==='deepseek'));
  await page.evaluate(()=>clientNavigation.choose('deepseek',{activate:false}));
  await expectHarness(page.locator('.ds-list .sessions .session').filter({hasText:'Transfer HTTP fixture'})).toBeVisible();
  return writes;
}

harnessTest('Harness native creation opens one blank chat without granting control',async({page,context,transfer})=>{
  harnessTest.slow();
  const writes=await selectHarness(page,context,transfer);
  await page.locator('#new-chat').click();
  const picker=page.locator('dialog.project-picker[open]');
  await expectHarness(picker.getByLabel('项目',{exact:true})).toContainText('Fixture workspace');
  await expect(picker.getByRole('button',{name:'选择目录'})).toBeHidden();
  await picker.getByLabel('聊天名称',{exact:true}).fill('New Harness chat');
  await expectHarness(picker.getByLabel('模型',{exact:true})).toHaveValue('deepseek-account/fixture');
  await picker.getByLabel('思考强度',{exact:true}).selectOption('high');
  const response=page.waitForResponse(r=>new URL(r.url()).pathname.endsWith('/deepseek/create'));
  await picker.getByRole('button',{name:'创建并打开'}).click();
  const result=await response;
  expect(result.status(),await result.text()).toBe(200);
  expect((await result.json()).status).toBe('ready');
  await expectHarness(page.locator('.ds-conversation').getByRole('button',{name:'继续会话',exact:true})).toBeVisible();
  expect(writes).toEqual(['create']);
});

async function openHarness(page,context,transfer){
  const writes=await selectHarness(page,context,transfer);
  await page.locator('.ds-list .sessions .session').filter({hasText:'Transfer HTTP fixture'}).click();
  const chat=page.locator('.ds-conversation');
  const action=async(button,operation)=>{
    const response=page.waitForResponse(r=>new URL(r.url()).pathname.endsWith('/deepseek/'+operation));
    await button.click();
    const result=await response;
    expect(result.status(),await result.text()).toBe(200);
  };
  const resume=chat.getByRole('button',{name:'继续会话',exact:true});
  await expectHarness(resume).toBeVisible();
  await expectHarness(chat.locator('.message.assistant').last()).toContainText('Answer 89');
  expect(writes).toEqual([]);
  await action(resume,'resume');
  const composer=chat.locator('.ds-composer');
  await page.waitForFunction(()=>desktopSessions.canMutate()&&desktopSessions.state?.capabilities?.rename===true,null,{timeout:12000});
  await expect(composer.locator('textarea')).toBeEnabled({timeout:12000});
  return {chat,composer,action,writes};
}

harnessTest('Harness fork uses a completed answer and opens the child without a writer',async({page,context,transfer})=>{
  harnessTest.slow();
  const {chat,action,writes}=await openHarness(page,context,transfer);
  const answer=chat.locator('.message.assistant').filter({hasText:'Answer 89'}).last();
  const button=answer.getByRole('button',{name:'从这里分支',exact:true});
  await expectHarness(button).toBeEnabled();
  await action(button,'fork');
  await expectHarness(chat.locator('.ds-title:visible')).toHaveText('Harness branch');
  await expectHarness(chat.getByRole('button',{name:'继续会话',exact:true})).toBeVisible();
  expect(writes).toEqual(['resume','fork']);
});

harnessTest('Harness native control needs explicit Continue and a current turn',async({page,context,transfer})=>{
  // Each native write reads back the verified plugin on the real filesystem.
  harnessTest.slow();
  const {chat,composer,action,writes}=await openHarness(page,context,transfer);
  await chat.locator('.ds-model').click();
  const dialog=page.locator('.ds-model-dialog');
  await dialog.locator('.model-choice').filter({hasText:'Fixture Model'}).click();
  await dialog.locator('.effort-choice').filter({hasText:'高'}).click();
  await action(dialog.getByRole('button',{name:'应用到此聊天'}),'settings');
  await expect(chat.locator('.ds-model-effort')).toContainText('high',{timeout:12000});
  const more=chat.locator('.toolbar-more:visible');
  const prediction=page.locator('.toolbar-menu[open] .toolbar-prediction');
  const input=composer.locator('textarea');
  await input.fill('Keep my draft');
  await more.click();
  await expect(prediction).toHaveCount(0);
  await page.locator('.toolbar-menu[open] button[aria-label="关闭"]').click();
  await input.fill('');
  await more.click();
  await expect(prediction).toContainText('生成输入建议');
  expect(writes).toEqual(['resume','settings']);
  await action(prediction,'prediction');
  await expect(input).toHaveAttribute('placeholder','Check the last change');
  await more.click();
  await expect(prediction).toContainText('采用建议');
  await prediction.click();
  await expect(input).toHaveValue('Check the last change');
  await input.fill('');
  expect(writes).toEqual(['resume','settings','prediction']);
  await composer.locator('.attach-button').click();
  await page.locator('.attachment-menu[open]').getByRole('button',{name:'Skill',exact:true}).click();
  const picker=page.locator('dialog.ds-picker[open]');
  const skill=name=>picker.locator('.skill-option').filter({hasText:name}).locator('input');
  await expect(skill('Fixture plugin')).toBeDisabled({timeout:12000});
  await expect(skill('internal')).toBeDisabled();
  await skill('review').check();
  await picker.locator('.picker-head button').click();
  await expect(composer.locator('.skill-pill')).toContainText('review');
  await composer.locator('.attach-button').click();
  await page.getByRole('button',{name:'引用宿主机文件',exact:true}).click();
  await page.locator('.host-file-picker .wb-file').filter({hasText:'report.md'}).click();
  await expect(composer.getByRole('button',{name:'移除附件 report.md'})).toBeVisible();
  const thumb=page.waitForResponse(r=>r.url().includes('/deepseek/uploads/')&&r.headers()['x-preview-variant']==='thumb');
  const png=Buffer.from(transfer.source.png,'base64');
  await composer.locator('input[type=file]').setInputFiles({name:'picture.png',mimeType:'image/png',buffer:png});
  expect((await thumb).status()).toBe(200);
  await expect(composer.getByRole('button',{name:'图片附件 picture.png'})).toBeVisible();
  await composer.locator('textarea').fill('Fixture Harness follow up');
  const sent=page.waitForRequest(request=>request.url().includes('/deepseek/send'));
  await action(composer.locator('button[type="submit"]'),'send');
  expect((await sent).postDataJSON().plugins).toEqual(['review']);
  const card=chat.locator('.approval').filter({hasText:'fixture-tool'});
  await expect(card).toBeVisible({timeout:12000});
  await action(card.getByRole('button',{name:'拒绝',exact:true}),'respond');
  await expect(card).toHaveCount(0,{timeout:12000});
  const question=chat.locator('.approval').filter({hasText:'Choose color'});
  await question.getByLabel('Choose color').selectOption({label:'Red'});
  await question.locator('fieldset').filter({hasText:'Explain the choice'}).locator('textarea').fill('because');
  await action(question.getByRole('button',{name:'发送',exact:true}),'respond');
  await expect(question).toHaveCount(0,{timeout:12000});
  const stop=chat.getByRole('button',{name:/停止/});
  await action(stop,'stop');
  await expect(stop).toBeHidden({timeout:12000});
  await expect(composer.locator('textarea')).toBeEnabled();
  expect(writes).toEqual(['resume','settings','prediction','uploads','thumb','send','respond','respond','stop']);
});

harnessTest('Harness native control uses the active session for permissions and goals',async({page,context,transfer})=>{
  harnessTest.slow();
  const {chat,composer,action,writes}=await openHarness(page,context,transfer);
  const permissions=chat.locator('.ds-permissions');
  await expectHarness(permissions).toHaveText('工作区内修改');
  await permissions.click();
  await page.locator('dialog .permission-option').filter({hasText:'完全访问'}).click();
  const confirm=page.getByRole('button',{name:'确认启用'});
  await expect(confirm).toBeDisabled();
  expect(writes).toEqual(['resume']);
  await page.locator('dialog[open] input[type=checkbox]').check();
  await action(confirm,'access');
  await expectHarness(permissions).toHaveText('完全访问');
  await expectHarness(permissions).toBeEnabled();
  await permissions.click();
  await action(page.locator('dialog .permission-option').filter({hasText:'工作区内修改'}),'access');
  await expectHarness(permissions).toHaveText('工作区内修改');
  const input=composer.locator('textarea');
  const more=chat.locator('.toolbar-more:visible');
  const sendInMode=async(mode,text)=>{
    await input.fill(text);
    const tool=composer.locator('[data-composer-tool="'+mode+'"]:visible');
    if(await tool.count())await tool.first().click();
    else {
      await more.click();
      await page.locator('.toolbar-menu[open] .toolbar-menu-tool').filter({hasText:mode==='plan'?'计划模式':'目标模式'}).click();
    }
    await expect(chat.locator('.work-mode-select')).toHaveValue(mode);
    await action(composer.locator('button[type="submit"]'),'send');
    await expect(input).toHaveValue('');
  };
  await sendInMode('plan','complete immediately');
  await expectHarness(chat.locator('.message.assistant').last()).toContainText('private reply');
  await sendInMode('goal','Harness objective');
  const goal=chat.locator('.goal-card');
  await expectHarness(goal).toContainText('Harness objective');
  await action(goal.locator('.goal-status.secondary'),'goal');
  await goal.locator('.goal-edit').click();
  await goal.locator('.goal-editor').fill('Revised objective');
  await action(goal.locator('.goal-save'),'goal');
  await expectHarness(goal).toContainText('Revised objective');
  await action(goal.locator('.goal-status.primary'),'goal');
  await expectHarness(goal.locator('.goal-status.secondary')).toBeVisible();
  await action(goal.locator('.goal-cancel'),'goal');
  await expectHarness(goal).toBeHidden();
  expect(writes).toEqual(['resume','access','access','send','send','goal','goal','goal','goal']);
});

harnessTest('Harness native control verifies rename, compact and independent task stops',async({page,context,transfer})=>{
  harnessTest.slow();
  const {chat,composer,action,writes}=await openHarness(page,context,transfer);
  await chat.locator('.ds-title:visible').click();
  const edit=page.getByRole('button',{name:'修改聊天名称',exact:true});
  await expect(edit).toBeVisible();
  await edit.click();
  await page.locator('.sm-form input:visible').fill('Harness 项目');
  await action(page.locator('.sm-form button[type=submit]:visible'),'rename');
  await page.locator('.sm-head button[aria-label="关闭"]:visible').click();
  await expect(chat.locator('.ds-title:visible')).toHaveText('Harness 项目');
  await composer.locator('.context-usage:visible').click();
  const usage=page.getByRole('dialog',{name:'上下文使用量'});
  await expect(usage).toContainText('12.5%');
  await action(usage.getByRole('button',{name:'压缩上下文',exact:true}),'compact');
  await expect(usage).toBeHidden();
  await composer.locator('.context-usage:visible').click();
  await expect(usage.locator('p').filter({hasText:'已用 Token'}).locator('strong')).toHaveText('128');
  await usage.getByRole('button',{name:'关闭',exact:true}).click();
  await page.getByRole('button',{name:'工作区',exact:true}).click();
  await page.locator('dialog[open] [data-workspace-tool="agents"]').click();
  const panel=page.locator('.wb-agents:visible');
  const job=title=>panel.locator('.wb-agent-card').filter({hasText:title});
  await expect(job('Other job')).toHaveCount(0);
  await action(job('Build').getByRole('button',{name:'停止此任务'}),'stop-task');
  await expectHarness(job('Build')).toContainText('已停止');
  await action(job('Review').getByRole('button',{name:'停止此任务'}),'stop-task');
  await expectHarness(job('Review')).toContainText('空闲');
  await expect(job('Index')).toContainText('运行中');
  expect(writes).toEqual(['resume','rename','compact','stop-task','stop-task']);
});

if(['win32','linux'].includes(process.platform)){
  transferTest({provider:'antigravity-control'})('Antigravity native control requires Continue and rechecks approvals and stop',async({page,context,transfer})=>{
    // This flow includes the initial approval, uploads, queue edits and a
    // separate native conversation. Each UI step retains its own assertion.
    test.slow();
    const {origin}=transfer;
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    const writes=[];
    page.on('request',request=>{
      if(request.method()==='POST'&&request.url().includes('/desktop-sessions/antigravity/'))writes.push(new URL(request.url()).pathname.split('/').pop());
    });
    await page.goto(origin);
    await page.locator('#username').fill('fixture');
    await page.locator('#password').fill('session-transfer-test-only');
    await page.locator('#login-button').click();
    await page.waitForFunction(()=>typeof clientNavigation!=='undefined'&&clientNavigation.managementClients().some(row=>row.id==='antigravity'));
    await page.evaluate(()=>clientNavigation.choose('antigravity',{activate:false}));
    await page.locator('#accounts-button').click();
    const panel=page.locator('dialog[open] .provider-account');
    await expect(panel.locator('.accounts-client-card')).toContainText('Fixture Account');
    await expect(panel.getByRole('button',{name:/添加 API|删除|切换到此接入/})).toHaveCount(0);
    await panel.getByRole('button',{name:'查看可用模型'}).click();
    await expect(panel.locator('.accounts-model-row')).toContainText('25%');
    await page.keyboard.press('Escape');
    await page.locator('.ds-list .sessions .session').filter({hasText:'Fixture'}).click();
    const chat=page.locator('.ds-conversation');
    const resume=chat.getByRole('button',{name:'继续会话',exact:true});
    await expect(resume).toBeVisible();
    expect(writes).toEqual([]);
    const action=async(button,operation)=>{
      const response=page.waitForResponse(r=>new URL(r.url()).pathname.endsWith('/antigravity/'+operation));
      await button.click();
      const result=await response;
      expect(result.status(),operation).toBe(200);
    };
    await action(resume,'resume');
    const card=chat.locator('.approval');
    await expect(card).toContainText('fixture-command',{timeout:12000});
    await action(card.getByRole('button',{name:'拒绝',exact:true}),'respond');
    await expect(card).toHaveCount(0,{timeout:12000});
    const stop=chat.getByRole('button',{name:/停止/});
    await action(stop,'stop');
    await expect(stop).toBeHidden({timeout:12000});
    await chat.locator('.ds-model').click();
    const dialog=page.locator('.ds-model-dialog');
    await dialog.locator('.model-choice').filter({hasText:'Fixture Model'}).click();
    await dialog.locator('.effort-choice').filter({hasText:'高'}).click();
    await action(dialog.getByRole('button',{name:'应用到此聊天'}),'settings');
    await expect(chat.locator('.ds-model-effort')).toContainText('high');
    const form=chat.locator('.ds-composer');
    await form.locator('.attach-button').click();
    await page.getByRole('button',{name:'引用宿主机文件',exact:true}).click();
    await page.locator('.host-file-picker .wb-file').filter({hasText:'report.md'}).click();
    await expect(form.getByRole('button',{name:'移除附件 report.md'})).toBeVisible();
    const thumb=page.waitForResponse(r=>r.url().includes('/antigravity/uploads/')&&r.headers()['x-preview-variant']==='thumb');
    const png=Buffer.from(transfer.source.png,'base64');
    await form.locator('input[type=file]').setInputFiles([
      {name:'picture.png',mimeType:'image/png',buffer:png},
      {name:'document.txt',mimeType:'text/plain',buffer:Buffer.from('fixture document')},
    ]);
    expect((await thumb).status()).toBe(200);
    const image=form.getByRole('button',{name:'图片附件 picture.png'});
    await expect(image).toBeVisible();
    await image.click();
    const save=page.getByRole('link',{name:'保存到本地',exact:true});
    await expect(save).toBeVisible();
    const original=await context.request.get(await save.getAttribute('href'));
    expect(original.headers()['x-preview-variant']).toBe('original');
    expect(original.headers()['content-disposition']).toMatch(/^attachment/);
    expect(await original.body()).toEqual(png);
    await page.keyboard.press('Escape');
    await expect(form.getByText(/已上传/)).toHaveCount(2);
    await chat.locator('.ds-composer textarea').fill('Fixture follow up');
    await action(chat.locator('.ds-composer button[type="submit"]'),'send');
    await expect(form.locator('.attachment-remove')).toHaveCount(0);
    await expect(stop).toBeVisible({timeout:12000});
    const permissions=chat.locator('.ds-permissions');
    await expect(permissions).toHaveText('电脑端处理');
    await permissions.click();
    await action(page.locator('dialog .permission-option').filter({hasText:'手机端审批'}),'access');
    await expect(permissions).toHaveText('手机端审批');
    const composer=chat.locator('.ds-composer textarea');
    await composer.fill('/compact');
    await chat.locator('.ds-composer button[type="submit"]').click();
    await expect(composer).toHaveValue('/compact');
    await composer.fill('Waiting for a native hook');
    await action(chat.locator('.ds-composer button[type="submit"]'),'send');
    const manage=chat.getByRole('button',{name:'管理队列',exact:true});
    await expect(manage).toBeVisible({timeout:12000});
    await manage.click();
    const row=page.locator('dialog .message-management-row').filter({hasText:'Waiting for a native hook'});
    await action(row.getByRole('button',{name:'改为插话'}),'queue-action');
    await expect(row.getByRole('button',{name:'改为排队'})).toBeVisible();
    await action(row.getByRole('button',{name:'编辑',exact:true}),'queue-action');
    await expect(composer).toHaveValue('Waiting for a native hook');
    await expect(manage).toBeHidden();
    await composer.fill('/btw Separate question');
    await action(chat.locator('.ds-composer button[type="submit"]'),'create-side-chat');
    await expect(chat).toContainText('Separate question',{timeout:12000});
    await expect(resume).toBeVisible();
    expect(writes).toEqual(['resume','respond','stop','settings','uploads','thumb','uploads','send','access','send','queue-action','queue-action','create-side-chat']);
  });
}

transferTest({review:true})('production HTTP opens saved native file reviews and continues only the selected patch',async({page,context,transfer})=>{
  const {origin}=transfer,reads=[],errors=[];
  await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  page.on('pageerror',error=>errors.push(error.message));
  page.on('request',request=>{
    const url=new URL(request.url());
    if(url.pathname.endsWith('/sync')&&url.searchParams.has('fileIndex'))reads.push(Object.fromEntries(url.searchParams));
  });
  await page.goto(origin);await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');
  const login=page.waitForResponse(response=>new URL(response.url()).pathname==='/api/login');
  await page.locator('#login-button').click();expect((await login).status()).toBe(200);
  const recent=syncResponse(page,'recent');
  await page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'}).click();
  expect((await recent).status()).toBe(200);
  await expect(page.locator('#messages')).toContainText('Review fixture ready');
  await page.locator('.edited-files-label').click();
  const files=page.locator('button.edited-files-path');await expect(files).toHaveCount(3);expect(reads).toHaveLength(0);
  await files.first().click();const cards=page.locator('.chat-diff-file');
  await expect(cards.first()).toContainText('recorded-line-0');
  await expect(cards.first()).not.toContainText('review-tail-verified');
  await cards.first().getByRole('button',{name:'加载后续补丁',exact:true}).click();
  await expect(cards.first()).toContainText('review-tail-verified');
  await cards.nth(1).locator(':scope > summary').click();
  await expect(cards.nth(1).locator('.chat-diff-line.removed')).toContainText('saved deleted content');
  await cards.last().locator(':scope > summary').click();
  await expect(cards.last().locator('.chat-review-state')).toHaveText('此记录未保存补丁');
  expect(reads.map(row=>[row.fileIndex,row.offset])).toEqual([['0','0'],['0','16000'],['1','0'],['2','0']]);
  expect(reads.every(row=>row.key&&row.version&&!row.path)).toBe(true);expect(errors).toEqual([]);
});

for(const name of ['codex','claude','deepseek','zcode','antigravity','legacy-codex','legacy-claude']){
  const legacy=name.startsWith('legacy-'),provider=name.replace(/^legacy-/,'');
  const title=legacy?'normal '+provider+' history opens when the gateway does not advertise sync':
    'production HTTP reuses '+provider+' history from committed IndexedDB records with deterministic cache latency';
  transferTest({provider,legacy})(title,async({page,context,transfer},info)=>{
    // This scenario includes cold native reads as well as cached rendering.
    // Windows path verification can exceed the suite's default total budget;
    // the cache latency and zero-retransmission assertions below stay fixed.
    if(provider==='deepseek'&&process.platform==='win32')info.setTimeout(180000);
    const {origin}=transfer;
      await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
      const pages=[];
      const updates=sessionSubscriptions(page);
      page.on('response',response=>{
        const url=new URL(response.url());
        if(url.pathname.endsWith('/sync'))pages.push({mode:url.searchParams.get('mode'),response});
      });
      await page.goto(origin);
      await page.locator('#username').fill('fixture');
      await page.locator('#password').fill('session-transfer-test-only');
      const login=page.waitForResponse(response=>new URL(response.url()).pathname==='/api/login');
      await page.locator('#login-button').click();
      expect((await login).status()).toBe(200);
      const codex=provider==='codex';
      const listSelector=codex?'#sessions':'.ds-list .sessions';
      const chatSelector=codex?'#messages':'.ds-conversation .ds-messages';
      const entry=page.locator(listSelector+' .session').filter({hasText:'Transfer HTTP fixture'});
      const selectProvider=async()=>{
        if(codex)return;
        await page.waitForFunction(provider=>typeof clientNavigation!=='undefined'&&clientNavigation.managementClients().some(row=>row.id===provider),provider);
        if(!await entry.isVisible())await page.evaluate(provider=>clientNavigation.choose(provider,{activate:false}),provider);
      };
      await selectProvider();
      await expect(entry).toBeVisible();
      if(provider==='deepseek'){
        await page.locator('#accounts-button').click();
        const panel=page.locator('dialog[open] .provider-account');
        await expect(panel.locator('.accounts-client-card')).toContainText('Selected account');
        await expect(panel.getByRole('button',{name:/添加 API|删除|切换到此接入/})).toHaveCount(0);
        await panel.getByRole('button',{name:'查看可用模型'}).click();
        await expect(panel.locator('.accounts-model-row')).toContainText('Fixture Model');
        await page.keyboard.press('Escape');
      }
      const chat=page.locator(chatSelector);
      if(legacy){
        const legacyRoute=response=>new URL(response.url()).pathname.endsWith(codex?'/timeline':'/detail');
        const response=page.waitForResponse(legacyRoute);
        await entry.click();
        expect((await response).status()).toBe(200);
        await expect(chat.locator('.message.assistant').last()).toContainText('Answer 89');
        expect(pages).toHaveLength(0);
        return;
      }
      const loadedSteps=chat.locator('.activity:not(.chat-process-collapsed)');
      const contentTime=()=>page.evaluate(({listSelector,chatSelector})=>{
        const list=document.querySelector(listSelector);
        const messages=document.querySelector(chatSelector);
        let started;
        window.transferContentTime=new Promise(resolve=>{
          list.addEventListener('click',()=>started=performance.now(),{capture:true,once:true});
          const observer=new MutationObserver(()=>{
            if(started!==undefined&&[...messages.querySelectorAll('.message-body')].some(node=>node.textContent==='Answer 89')){
              observer.disconnect();resolve(performance.now()-started);
            }
          });
          observer.observe(messages,{childList:true,subtree:true,characterData:true});
        });
      },{listSelector,chatSelector});
      const payload=async response=>{expect(response.status(),await response.text()).toBe(200);return response.json();};
      async function recent(){
        await contentTime();
        const response=syncResponse(page,'recent');await entry.click();
        // A cold native read can outlast the render assertion's budget.
        // Keep timing from the click, but validate HTTP before checking paint.
        const result=await payload(await response);
        await expect(chat.locator('.message.assistant').last()).toContainText('Answer 89');
        return {page:result,visibleMs:await page.evaluate(()=>window.transferContentTime)};
      }
      async function older(){
        const response=syncResponse(page,'older');await page.locator(codex?'#older':'.ds-history-older').evaluate(button=>button.click());
        const result=await payload(await response);
        await expect(chat.locator('.message.user').first()).toContainText('Question 30');
        return result;
      }
      async function processPages(){
        const completion=chat.getByRole('button',{name:/^已完成(?:，用时 \d+ 秒)?$/}).last();
        if(await completion.getAttribute('aria-expanded')!=='true'){
          const response=syncResponse(page,'process');
          await completion.click();
          await payload(await response);
        }
        const next=chat.getByRole('button',{name:'加载后续过程',exact:true});
        await expect.poll(async()=>await loadedSteps.count()===24||await next.isVisible()).toBe(true);
        if(await loadedSteps.count()<24){
          const response=syncResponse(page,'process');
          await next.click();
          await payload(await response);
        }
        await expect(loadedSteps).toHaveCount(24);
        if(await page.evaluate(codex=>codex?chatTimeline.compact:desktopSessions.compact,codex)){
          const toggle=chat.locator('.chat-process-group:not(.is-prose) .chat-process-group-toggle').last();
          await expect(toggle).toBeVisible();
          if(await toggle.getAttribute('aria-expanded')!=='true')await toggle.click();
          await expect(toggle).toHaveAttribute('aria-expanded','true');
          await toggle.evaluate(node=>Promise.all(node.closest('.chat-process-group').getAnimations({subtree:true}).map(animation=>animation.finished.catch(()=>{}))));
        }
        await expect(chat.getByRole('button',{name:'加载后续过程'})).toHaveCount(0);
        const requests=pages.filter(value=>value.mode==='process');
        expect(requests).toHaveLength(2);
        return Promise.all(requests.map(value=>payload(value.response)));
      }
      async function body(){
        const tool=loadedSteps.last();
        await tool.locator(':scope > summary').click();
        await expect(tool).toHaveAttribute('open','');
        const output=tool.locator('[data-part="output"] .activity-body, [data-part="body"] .activity-body');
        await expect(output).toContainText('Long detail marker');
        await tool.evaluate(node=>Promise.all(node.getAnimations({subtree:true}).map(animation=>animation.finished.catch(()=>{}))));
        await tool.getByRole('button',{name:'继续加载正文'}).click();
        await expect(output).toContainText('SECOND CHUNK');
      }
      async function fileActions(){
        const anchor=chat.locator('.message-body a').filter({hasText:'report.md'});
        await expect(anchor).toBeVisible();
        await anchor.click();
        const dialog=page.locator('dialog[open]');
        await expect(dialog.getByRole('button',{name:'定位并打开所在文件夹',exact:true})).toBeEnabled();
        const preview=page.waitForResponse(response=>new URL(response.url()).pathname.endsWith('/workspace/preview'));
        await dialog.getByRole('button',{name:'预览文件',exact:true}).click();
        expect((await preview).status()).toBe(200);
        await expect(page.getByText('Fixture file preview',{exact:true})).toBeVisible();
        await page.evaluate(codex=>(codex?workbench:desktopSessions.workbench).select('chat'),codex);
        await anchor.click();
        await page.locator('dialog[open]').getByRole('button',{name:'定位并打开所在文件夹',exact:true}).click();
        await expect(page.locator('.wb-locate-highlight').filter({hasText:'report.md'})).toBeVisible();
        await page.evaluate(codex=>(codex?workbench:desktopSessions.workbench).select('chat'),codex);
      }
      async function longBody(){
        const row=chat.locator('.message.assistant').filter({hasText:'Answer 87'});
        await expect(row.locator('.message-body a').filter({hasText:'late.md'})).toBeVisible();
        await expect(row.locator('.detail-more:visible')).toHaveCount(0);
        await expect(row.locator('.message-body > .markdown-body')).toHaveCount(1);
      }
      const cold=await recent();
      expect(cold.page.rows.filter(row=>['user','assistant'].includes(row.role))).toHaveLength(20);
      if(provider==='antigravity'){
        const image=chat.getByRole('img',{name:'fixture.png',exact:true});
        // A fresh page may replace the preview node while the reply expands.
        // Scroll the current node atomically, then check the loaded image.
        await image.evaluate(node=>node.scrollIntoView({block:'center'}));
        await expect(image).toHaveJSProperty('naturalWidth',1);
        await expect(image).toHaveAttribute('src',/\/antigravity\/images\/[0-9a-f]{64}\?sessionId=/);
        await page.getByRole('button',{name:'工作区',exact:true}).click();
        await page.locator('dialog[open] [data-workspace-tool="agents"]').click();
        const panel=page.locator('.wb-agents:visible');
        await panel.getByRole('button',{name:/Review board/}).click();
        await expect(panel.locator('.wb-agent-detail')).toContainText('Verify the project');
        await expect(panel.locator('.wb-agent-detail')).toContainText('Checked the report');
        await panel.getByRole('button',{name:'关闭详情'}).click();
        await panel.getByRole('button',{name:/Review worker/}).click();
        await expect(panel.locator('.wb-agent-detail')).toContainText('Review complete');
        await expect(panel.getByRole('button',{name:'停止此任务'})).toHaveCount(0);
        await panel.getByRole('button',{name:'关闭详情'}).click();
        await page.getByRole('tab',{name:'聊天',exact:true}).click();
      }
      await expect.poll(updates.selected).toEqual([await entry.getAttribute('data-id')]);
      // Let the earlier automatic reply finish before clicking a later link.
      // Its growing height can otherwise move that link between pointer events.
      await longBody();
      await fileActions();
      const coldOlder=await older();
      expect(coldOlder.rows.filter(row=>['user','assistant'].includes(row.role))).toHaveLength(100);
      const coldProcesses=await processPages();
      expect(coldProcesses.map(result=>result.rows.length)).toEqual([20,4]);
      await body();
      await longBody();
      const coldBodies=pages.filter(value=>value.mode==='body');
      // Two tool chunks remain explicit. One automatic window carries both reply blocks.
      expect(coldBodies).toHaveLength(3);
      const windows=coldBodies.filter(({response})=>new URL(response.url()).searchParams.has('blocks'));
      expect(windows).toHaveLength(1);
      const reply=await windows[0].response.json();
      expect(reply.kept).toEqual([6000,0]);
      expect(reply.text).toContain('late.md');
      const requests=coldBodies.map(({response})=>{
        const query=new URL(response.url()).searchParams;
        return JSON.stringify(['key','version','offset'].map(key=>query.get(key)));
      });
      expect(new Set(requests).size).toBe(3);
      const coldBytes=await mappedBytes(pages);
      // Zero retransmission applies to committed records. Rendering is allowed
      // to finish before the independent persistence lane.
      await page.evaluate(async()=>{await Promise.all(BridgeChatSyncCache.pending.values());});
      const cacheEpoch=await page.evaluate(()=>BridgeChatSyncCache.epoch);
      await page.goto(origin+'/?round=warm');
      await selectProvider();
      await expect(entry).toBeVisible();
      const saved=await readCommittedSession(page,provider,await entry.getAttribute('data-id'),true);
      // An ordinary document replacement must not become a network failure
      // that revokes the same authenticated tab's saved-preview permission.
      expect(await page.evaluate(()=>BridgeChatSyncCache.epoch)).toBe(cacheEpoch);
      expect(saved.recent.some(row=>row.text==='Answer 89')).toBe(true);
      expect(saved.process).toHaveLength(24);
      pages.length=0;
      const warm=await recent();
      await expect.poll(updates.selected).toEqual([await entry.getAttribute('data-id')]);
      expect(warm.page.rows).toHaveLength(0);
      for(const [index,effort] of [[87,''],[88,''],[89,' high']]){
        const row=chat.locator('.message.assistant').filter({has:page.locator('.message-body').getByText('Answer '+index,{exact:true})});
        await expect(row.locator('.who')).toHaveText(new RegExp('历史模型 '+index+effort+'$'));
      }
      await fileActions();
      const warmOlder=await older();
      expect(warmOlder.rows).toHaveLength(0);
      const warmProcesses=await processPages();
      expect(warmProcesses.map(result=>result.rows.length)).toEqual([0,0]);
      await body();
      await longBody();
      expect(pages.filter(value=>value.mode==='body')).toHaveLength(0);
      expect(updates.polls).toEqual([]);
      await expect.poll(()=>page.evaluate(codex=>{
        const timeline=codex?chatTimeline:desktopSessions.syncTimeline;
        return !!(timeline?.receivedFreshPage&&timeline.syncEnabled);
      },codex)).toBe(true);
      const warmBytes=await mappedBytes(pages);
      await info.attach('session-transfer-evidence',{contentType:'application/json',body:JSON.stringify({
        provider,coldBytes,warmBytes,coldVisibleMs:cold.visibleMs,warmVisibleMs:warm.visibleMs,
        recent:{cold:cold.page.rows.length,warm:warm.page.rows.length},
        older:{cold:coldOlder.rows.length,warm:warmOlder.rows.length},
        process:{cold:coldProcesses.map(result=>result.rows.length),warm:warmProcesses.map(result=>result.rows.length)},
        bodyRequests:{cold:coldBodies.length,warm:pages.filter(value=>value.mode==='body').length},
      })});
      await page.evaluate(async()=>{
        await Promise.all(BridgeChatSyncCache.pending.values());
        BridgeChatSyncCache.disk=window.transferPersistedDisk;delete window.transferPersistedDisk;
      });
      if(codex){
        await page.evaluate(async()=>{
          const [group]=await BridgeChatSyncCache.inventory();
          await BridgeChatSyncCache.erase(new Set([group.id]),null);
        });
        await expect(chat.locator('.message.assistant')).toHaveCount(0);
        await expect(page.locator('#newer')).toBeVisible();
        await page.locator('#newer').click();
        await expect(chat.locator('.message.assistant').last()).toContainText('Answer 89');
      }
  });
}

test('device usage is requested on open and signed-out users can clear selected local turns',async({page,context,transfer})=>{
  const {origin}=transfer;
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    let summaries=0;page.on('request',request=>{if(new URL(request.url()).pathname==='/api/session-transfers')summaries++;});
    await page.goto(origin);
    await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');
    await page.locator('#login-button').click();
    await page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'}).first().click();
    await expect(page.locator('#messages')).toContainText('Answer 89');
    expect(summaries).toBe(0);
    await page.locator('[data-open-appearance]:visible').first().click();
    await page.locator('#transfer-usage').click();
    await expect(page.locator('#transfer-usage-dialog [data-usage]')).toContainText(/\d[\d,.]* [KMGT]?B/);
    await expect(page.locator('#transfer-usage-dialog th').nth(1)).toHaveText(/累计传输|Transferred/);
    await expect(page.locator('#transfer-usage-dialog')).toContainText(/重复传输会累加|Repeated transfers count/);
    expect(summaries).toBe(1);
    await page.locator('[data-close="transfer-usage-dialog"]').click();
    const logout=page.waitForResponse(response=>new URL(response.url()).pathname==='/api/logout');
    await page.locator('#transfer-logout').click();
    expect((await logout).status()).toBe(200);
    await expect(page.locator('#app')).toBeHidden();await page.locator('#logged-out-cache').click();
    const dialog=page.locator('#transfer-clear-dialog');
    await expect(dialog).toBeVisible();await expect(dialog.locator('[data-confirm]')).toBeDisabled();
    await dialog.locator('input').first().check();
    const all=dialog.getByLabel(/全部日期|All dates/);await expect(all).not.toBeChecked();await all.check();
    await dialog.locator('[data-confirm]').click();
    await expect(dialog.locator('[data-clear]')).toContainText(/全部日期|All dates/);
    await dialog.locator('[data-confirm]').click();
    await expect(dialog).not.toBeVisible();await page.locator('#logged-out-cache').click();
    await expect(dialog.locator('[data-clear]')).toContainText(/暂无|No turns/);
    expect(summaries).toBe(1);
});

transferTest({watch:true})('the foreground session subscribes to external rollout turns without polling other sessions',async({page,context,transfer},info)=>{
  const {origin,source}=transfer;
  const {appendFile}=require('node:fs/promises'),{pathToFileURL}=require('node:url');
  const main='12345678-1234-4234-9234-123456789012',other='22345678-1234-4234-9234-123456789012';
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    const subscriptions=[],polls=[];
    page.on('websocket',socket=>{
      if(new URL(socket.url()).pathname!=='/api/updates')return;
      const stream={socket,sessions:[],closed:false};subscriptions.push(stream);
      socket.on('framesent',({payload})=>{
        if(typeof payload==='string')stream.sessions=JSON.parse(payload).specs.filter(spec=>spec.kind==='session').map(spec=>spec.id);
      });
      socket.on('close',()=>stream.closed=true);
    });
    page.on('request',request=>{const url=new URL(request.url());if(url.searchParams.get('mode')==='watch')polls.push(url.pathname);});
    const selected=()=>subscriptions.filter(stream=>!stream.closed).flatMap(stream=>stream.sessions);
    const listening=id=>expect.poll(selected,{timeout:10000}).toEqual([id]);
    async function append(file,...records){await appendFile(file,records.map(record=>JSON.stringify(record)+'\n').join(''));}
    const event=(type,turn_id)=>({type:'event_msg',payload:{type,turn_id}});
    const message=(role,text)=>({type:'response_item',payload:{type:'message',role,content:[{type:'text',text}]}});
    await page.goto(origin);
    await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');
    await page.locator('#login-button').click();
    const session=id=>page.locator('#sessions .session[data-id="'+id+'"]');
    await session(main).click();await listening(main);
    await expect(page.locator('#messages')).toContainText('Answer 89');
    expect(subscriptions.flatMap(stream=>stream.sessions).every(id=>id===main)).toBe(true);
    const samples=[];
    for(let index=1;index<=3;index++){
      const label='Outside question '+index,asset='outside image '+index,turn='outside-'+index;
      // This write happens in the Node test process, outside the browser or gateway.
      const start=Date.now();
      await append(source.rollout,event('task_started',turn),message('user',label),
        message('assistant','Outside answer '+index+'\n\n!['+asset+']('+pathToFileURL(source.image).href+')'));
      const at=await page.waitForFunction(({label,asset})=>{
        const messages=document.getElementById('messages');
        const image=messages.querySelector('img[alt="'+asset+'"]');
        const question=[...messages.querySelectorAll('.message.user')].find(node=>node.textContent.includes(label));
        const viewport=document.getElementById('timeline').getBoundingClientRect();
        const visible=node=>{
          const rect=node?.getBoundingClientRect();
          return rect?.width&&rect.height&&rect.bottom>viewport.top&&rect.top<viewport.bottom;
        };
        return visible(question)&&visible(image)&&image.naturalWidth&&
          document.getElementById('status').textContent==='运行中'&&Date.now();
      },{label,asset}).then(value=>value.jsonValue());
      samples.push(at-start);
      expect(at-start).toBeLessThan(1800);
      await append(source.rollout,event('task_complete',turn));
      await expect(page.locator('#status')).toHaveText('已连接');
      await listening(main);
    }
    expect(subscriptions.flatMap(stream=>stream.sessions).every(id=>id===main)).toBe(true);
    if(!await session(other).isVisible())await page.locator('#back').click();
    await session(other).click();await listening(other);
    expect(subscriptions.filter(stream=>stream.sessions.includes(main)).every(stream=>stream.closed)).toBe(true);
    await expect(page.locator('#messages')).toContainText('Other session answer');
    await append(source.rollout,event('task_started','unselected'),message('user','Unselected session update'));
    await page.evaluate(()=>{
      window.BridgeChatForeground=false;
      window.dispatchEvent(new CustomEvent('bridge-chat-foreground',{detail:{foreground:false}}));
    });
    await expect.poll(()=>subscriptions.every(stream=>stream.closed)).toBe(true);
    const offset=subscriptions.length;
    await append(source.other,event('task_started','paused'),message('user','Paused other update'));
    await page.waitForTimeout(450);
    expect(subscriptions.slice(offset)).toEqual([]);
    await expect(page.locator('#messages')).not.toContainText('Paused other update');
    await page.evaluate(()=>{
      window.BridgeChatForeground=true;
      window.dispatchEvent(new CustomEvent('bridge-chat-foreground',{detail:{foreground:true}}));
    });
    await expect(page.locator('#messages')).toContainText('Paused other update');
    await expect(page.locator('#messages')).not.toContainText('Unselected session update');
    await listening(other);
    expect(subscriptions.slice(offset).flatMap(stream=>stream.sessions).every(id=>id===other)).toBe(true);
    expect(polls).toEqual([]);

    // Reload during a subscription. Browser navigation closes the old socket,
    // but this is still the same authenticated tab and selected session.
    await append(source.other,event('task_complete','paused'));
    await expect(page.locator('#status')).toHaveText('已连接');
    await listening(other);
    await page.evaluate(async()=>{await BridgeChatSyncCache.pending.get(chatTimeline.syncTarget.scope);});
    const epoch=await page.evaluate(()=>BridgeChatSyncCache.epoch);
    await page.goto(origin+'/?phase=watch-reload');
    await page.waitForFunction(()=>!!window.BridgeChatSyncCache?.owner);
    const saved=await readCommittedSession(page,'codex',other);
    expect(saved.recent.some(row=>row.text==='Other session answer')).toBe(true);
    expect(await page.evaluate(()=>BridgeChatSyncCache.epoch)).toBe(epoch);
    let release;
    const hold=new Promise(resolve=>{release=resolve;});
    const recent=url=>url.pathname.endsWith('/'+other+'/sync')&&url.searchParams.get('mode')==='recent';
    await page.route(recent,async route=>{await hold;await route.continue();});
    try{
      await session(other).click();
      await expect(page.locator('#messages')).toContainText('Other session answer');
      expect(await page.evaluate(()=>chatTimeline.cached)).toBe(true);
      const attachment=await page.evaluate(()=>{
        const row=chatTimeline.renderRow({key:'cached-image',role:'user',text:'',attachments:[
          {type:'localImage',desktopId:'a'.repeat(64),name:'cached.png'}
        ]});
        return {label:row.querySelector('[data-image-preview]')?.textContent,images:row.querySelectorAll('img').length};
      });
      expect(attachment).toEqual({label:'cached.png',images:0});
      release();
      await expect.poll(()=>page.evaluate(()=>chatTimeline?.receivedFreshPage)).toBe(true);
    }finally{
      release();
      await page.unroute(recent);
    }
    await page.evaluate(()=>window.dispatchEvent(new Event('offline')));
    // The cache invalidates offline access and the hot reader starts a separate
    // validation generation before retaining the current screen.
    expect(await page.evaluate(()=>BridgeChatSyncCache.epoch)).toBe(epoch+2);
    expect(await page.evaluate(()=>OfflineChatReader.enabled)).toBe(true);

    await info.attach('external-write-to-readable-ms',{contentType:'application/json',body:JSON.stringify(samples)});
});

transferTest({watch:true})('a reopened running turn reuses 100 committed steps with deterministic cache latency across a larger gap',async({page,context,transfer},info)=>{
  const {origin,source}=transfer;
  const {appendFile}=require('node:fs/promises');
  const payloads=[];
  const step=number=>'Step '+String(number).padStart(3,'0');
  const steps=(first,last)=>Array.from({length:last-first+1},(_,offset)=>step(first+offset));
  const turn='step-transfer';
  const turnStart=Date.now()-3799000,stamp=offset=>new Date(turnStart+offset).toISOString();
  const event=(type,offset,id=turn)=>({type:'event_msg',...(offset===undefined?{}:{timestamp:stamp(offset)}),payload:{type,turn_id:id}});
  const usage=used=>({type:'event_msg',payload:{type:'token_count',info:{last_token_usage:{total_tokens:used},model_context_window:2048}}});
  const message=(role,text,phase,offset)=>({type:'response_item',...(offset===undefined?{}:{timestamp:stamp(offset)}),payload:{type:'message',role,phase,content:[{type:'text',text}]}});

    const append=records=>appendFile(source.rollout,records.map(record=>JSON.stringify(record)+'\n').join(''));
    const appendSteps=(first,last)=>steps(first,last).map(text=>message('assistant',text,'commentary'));
    await append([event('task_started',0),message('user','Read this process'),usage(512),...appendSteps(1,100)]);
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    page.on('response',response=>{
      const url=new URL(response.url());
      if(url.pathname.endsWith('/sync')&&['process','body'].includes(url.searchParams.get('mode'))&&response.ok())
        payloads.push(response.json().then(body=>({mode:url.searchParams.get('mode'),url:url.searchParams,body})));
    });
    await page.goto(origin);
    await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');
    await page.locator('#login-button').click();
    const entry=title=>page.locator('#sessions .session').filter({hasText:title});
    const open=async title=>{
      const button=entry(title);
      if(!await button.isVisible()&&await page.locator('#back').isVisible())await page.locator('#back').click();
      await button.click();
    };
    const messages=page.locator('#messages');
    const contents=messages.locator('.message-body').filter({hasText:/^Step \d{3}$/});
    await open('Transfer HTTP fixture');
    const transferId=await entry('Transfer HTTP fixture').getAttribute('data-id');
    await expect(contents).toHaveText(steps(1,100));
    const contextBadge=page.locator('#composer .context-usage');
    await expect(contextBadge).toHaveAttribute('aria-label',/25%$/);
    await contextBadge.click({timeout:5000});
    const usageDialog=page.getByRole('dialog',{name:'上下文使用量'});
    await expect(usageDialog).toContainText('25.0%');
    await append([usage(768)]);
    await expect(contextBadge).toHaveAttribute('aria-label',/38%$/);
    await expect(usageDialog).toContainText('37.5%');
    await expect(usageDialog).not.toContainText('连接恢复后更新');
    await usageDialog.getByRole('button',{name:'关闭',exact:true}).click();
    await expect(messages.locator('.sync-process')).toHaveCount(0);
    // Read the actual IndexedDB records, not merely the rendered rows.
    const diskCount=await page.evaluate(async()=>{
      const {scope}=chatTimeline.syncTarget,cache=BridgeChatSyncCache;
      if(!await cache.disk.open())return -1;
      await cache.pending.get(scope);
      const key=[...chatTimeline.sync.processes.values()].at(-1).cursor;
      const manifests=(await cache.disk.list('page',scope)).filter(record=>{
        const [mode,...params]=JSON.parse(record.key);
        return mode==='process'&&Object.fromEntries(params).key===key;
      });
      const keys=[...new Set(manifests.flatMap(record=>record.value.index.map(row=>row.key)))];
      const rows=await cache.disk.get(scope,'row',keys);
      return rows.filter(row=>/^Step \d{3}$/.test(row?.text||'')).length;
    });
    expect(diskCount).toBe(100);
    const processKey=await page.evaluate(turn=>[...chatTimeline.sync.processes.values()].find(group=>group.turnId===turn)?.cursor,turn);
    expect(processKey).toBeTruthy();
    await open('Other transfer fixture');await expect(page.locator('#messages')).toContainText('Other session answer');
    let offset=payloads.length;
    await append(appendSteps(101,120));
    await page.goto(origin+'/?process=reopen');
    await page.waitForFunction(()=>!!window.BridgeChatSyncCache?.owner);
    const saved=await readCommittedSession(page,'codex',transferId,true);
    expect(saved.process.filter(row=>/^Step \d{3}$/.test(row.text||''))).toHaveLength(100);
    await open('Transfer HTTP fixture');
    await expect(contents).toHaveText(steps(1,120));
    const reopenedPages=await Promise.all(payloads.slice(offset));
    const onePage=reopenedPages.filter(({url})=>url.get('key')===processKey);
    const bodyText=reopenedPages.flatMap(({mode,body})=>mode==='body'?[body.text]:body.rows.map(row=>row.text));
    expect(bodyText).toEqual(steps(101,120));
    expect(onePage).toHaveLength(1);
    expect(onePage[0].url.has('before')).toBe(false);
    expect(onePage[0].body.unchanged).toHaveLength(100);
    const oldBodyBytes=bodyText.filter(text=>steps(1,100).includes(text)).reduce((bytes,text)=>bytes+Buffer.byteLength(text),0);
    expect(oldBodyBytes).toBe(0);

    await open('Other transfer fixture');await expect(page.locator('#messages')).toContainText('Other session answer');
    offset=payloads.length;
    await append(appendSteps(121,165));
    let releaseRecent;
    const holdRecent=new Promise(resolve=>{releaseRecent=resolve;});
    const recent=url=>url.pathname.endsWith('/'+transferId+'/sync')&&url.searchParams.get('mode')==='recent';
    const delayRecent=async route=>{await holdRecent;await route.continue();};
    await page.route(recent,delayRecent,{times:1});
    try{
      await open('Transfer HTTP fixture');
      await expect(contextBadge).toHaveAttribute('aria-label',/38%$/);
      await expect.poll(()=>page.evaluate(()=>chatTimeline.cached)).toBe(true);
      await contextBadge.click({timeout:5000});
      await expect(usageDialog).toContainText('显示最近一次可用的上下文读数。');
      await expect(usageDialog.getByRole('button',{name:'压缩上下文',exact:true})).toBeHidden();
      await usageDialog.getByRole('button',{name:'关闭',exact:true}).click();
      await page.evaluate(()=>{window.reopeningTimeline=chatTimeline;});
      await page.locator('#back').evaluate(button=>button.click());
      await open('Transfer HTTP fixture');
      expect(await page.evaluate(()=>chatTimeline===window.reopeningTimeline)).toBe(true);
      await expect(contextBadge).toHaveAttribute('aria-label',/38%$/);
      await contextBadge.click({timeout:5000});
      await expect(usageDialog).toContainText('显示最近一次可用的上下文读数。');
      await expect(usageDialog.getByRole('button',{name:'压缩上下文',exact:true})).toBeHidden();
      await usageDialog.getByRole('button',{name:'关闭',exact:true}).click();
    }finally{
      releaseRecent();
    }
    // The automatic window is 20 recent steps and one 80-step page.
    await expect(contents).toHaveText(steps(66,165));
    const earlier=messages.getByRole('button',{name:'加载更早过程',exact:true});
    // Manual reads add 20 steps each and finish a short last page.
    for(const first of [46,26,1]){
      await expect(earlier).toBeVisible();
      await earlier.click();
      await expect(contents).toHaveText(steps(first,165));
    }
    await expect(earlier).toHaveCount(0);
    // Scrolling to the pager can bring the previous long answer into view.
    // Only its own continuation may be fetched separately from the process pages.
    const gapPages=await Promise.all(payloads.slice(offset));
    const continuations=gapPages.filter(({mode})=>mode==='body');
    expect(continuations.length).toBeLessThanOrEqual(1);
    for(const {url,body} of continuations){
      const priorKey=await page.evaluate(()=>chatTimeline.sync.rows.find(row=>row.turnId==='turn-87'&&row.text?.startsWith('Answer 87'))?.key);
      expect(priorKey).toBeTruthy();
      expect(url.get('key')).toBe(priorKey);
      expect(body.key).toBe(priorKey);
      expect(body.text).toContain('[late.md]');
    }
    const acrossGap=gapPages.filter(({mode})=>mode==='process').flatMap(({body})=>body.rows.map(row=>row.text));
    expect([...acrossGap].sort()).toEqual(steps(121,165));

    const anchor=contents.getByText(step(35),{exact:true});
    await page.waitForFunction(()=>!chatTimeline.suppress);
    await anchor.evaluate(node=>{
      const viewport=document.getElementById('timeline');
      viewport.scrollTop+=node.getBoundingClientRect().top-viewport.getBoundingClientRect().top-50;
    });
    await expect.poll(()=>page.evaluate(()=>chatTimeline.following)).toBe(false);
    const y=await anchor.evaluate(node=>node.getBoundingClientRect().top);
    const finalText='Final answer after the process';
    const doneLabel='已完成，用时 1 小时 3 分钟 19 秒';
    await page.evaluate(({finalText})=>{
      const messages=document.getElementById('messages');
      window.firstAnswerFrame=null;
      const observer=new MutationObserver(()=>{
        if(!messages.textContent.includes(finalText))return;
        observer.disconnect();
        requestAnimationFrame(()=>{
          const answer=[...messages.querySelectorAll('.message.assistant')].find(node=>node.textContent.includes(finalText));
          const samples=[...messages.querySelectorAll('.chat-turn-completion')].filter(node=>/^用时 /.test(node.getAttribute('aria-label')||''));
          const control=samples[0],firstGroup=control?.nextElementSibling;
          const firstStep=firstGroup?.querySelector('[data-key^="process-earlier:"]');
          window.firstAnswerFrame={running:control?.__chatTurn?.status==='inProgress',count:samples.length,
            beforeSteps:!!firstGroup?.classList.contains('chat-process-group')&&!!firstStep?.classList.contains('chat-process-page'),
            clickable:!!answer&&!!control&&!control.disabled};
          window.answerDurationControl=control;
        });
      });
      observer.observe(messages,{childList:true,subtree:true,characterData:true});
    },{finalText});
    await append([message('assistant',finalText,'final_answer',3797000)]);
    const final=page.locator('#messages .message-body').getByText(finalText,{exact:true});
    await expect(final).toHaveCount(1);
    await expect.poll(()=>page.evaluate(()=>window.firstAnswerFrame)).toEqual({running:true,count:1,beforeSteps:true,clickable:true});
    const control=page.getByRole('button',{name:/^用时 /});
    await expect(control).toBeEnabled();
    await expect(contents.last()).toBeVisible();
    await expect(page.locator('#status')).toHaveText('运行中');
    // A genuine separate rollout event arrives after at least 1.2 seconds.
    await new Promise(resolve=>setTimeout(resolve,1200));
    const completionReceipt=page.waitForResponse(async response=>{
      const url=new URL(response.url());
      return url.pathname.endsWith('/sync')&&url.searchParams.get('mode')==='recent'&&response.ok()&&
        (await response.json()).turns?.some(row=>row.id===turn&&row.status==='completed');
    });
    await append([event('task_complete',3799000)]);
    const completionWire=await (await completionReceipt).json();
    const answerKey=completionWire.index.find(row=>row.turnId===turn&&row.phase==='final_answer').key;
    expect(completionWire.unchanged).toContain(answerKey);
    expect(completionWire.rows.some(row=>row.key===answerKey)).toBe(false);
    const finished=page.getByRole('button',{name:doneLabel,exact:true});
    await expect(finished).toHaveCount(1);
    expect(await finished.evaluate(node=>node===window.answerDurationControl)).toBe(true);
    await expect(contents).toHaveText(steps(1,165));
    const anchorDeltaPx=Math.abs(await anchor.evaluate(node=>node.getBoundingClientRect().top)-y);
    expect(anchorDeltaPx).toBeLessThan(3);
    const jump=page.getByRole('button',{name:'查看最终答复'});
    await expect(jump).toBeInViewport();
    await jump.click();
    await expect(final).toBeInViewport();
    const wide=info.project.name.endsWith('wide');
    if(wide){
      await expect(finished).toHaveAttribute('aria-expanded','true');
      await expect(contents.first()).toBeVisible();
      await expect(contents.last()).toBeVisible();
      await finished.click();
    }
    await expect(finished).toHaveAttribute('aria-expanded','false');
    await expect(contents.first()).toBeHidden();
    await expect(contents.last()).toBeHidden();
    await expect(contents).toHaveText(steps(1,165));
    // Durability is asynchronous; zero retransmission applies to committed cache.
    await page.evaluate(async()=>{await BridgeChatSyncCache.pending.get(chatTimeline.syncTarget.scope);});
    offset=payloads.length;
    await finished.click();
    await expect(contents).toHaveText(steps(1,165));
    await expect(messages.getByRole('button',{name:'加载后续过程'})).toHaveCount(0);
    const completed=await Promise.all(payloads.slice(offset));
    expect(completed.flatMap(({body})=>body.rows)).toHaveLength(0);

    const follow='follow-current',followSteps=Array.from({length:18},(_,index)=>'Following step '+(index+1));
    const latest=async()=>{
      const backToLatest=page.getByRole('button',{name:'回到最新',exact:true});
      if(await backToLatest.isVisible())await backToLatest.click();
      else await page.locator('#timeline').evaluate(node=>{node.scrollTop=node.scrollHeight;});
      await expect.poll(()=>page.evaluate(()=>chatTimeline.following)).toBe(true);
    };
    await latest();
    await append([event('task_started',3800000,follow),message('user','Follow this process'),
      ...followSteps.slice(0,9).map(text=>message('assistant',text,'commentary')),
      message('user','Supplement without ending the turn'),
      ...followSteps.slice(9).map(text=>message('assistant',text,'commentary'))]);
    const followContents=messages.locator('.message-body').filter({hasText:/^Following step \d+$/});
    await expect(followContents).toHaveText(followSteps);
    await expect(page.getByRole('button',{name:'回到本轮输入'})).toHaveCount(0);
    await append([message('assistant','Final while following','final_answer',3807000)]);
    const followLabel=page.getByRole('button',{name:/^用时 /});
    await expect(followLabel).toBeInViewport();
    await expect(messages.getByText('Final while following',{exact:true})).toBeInViewport();
    const firstAnswerImage=info.outputPath('22bce-first-answer.png');
    await page.screenshot({path:firstAnswerImage});
    await info.attach('22bce-first-answer',{path:firstAnswerImage,contentType:'image/png'});
    await followLabel.click();
    await expect(followContents.first()).toBeInViewport();
    const openedImage=info.outputPath('22bce-open-process.png');
    await page.screenshot({path:openedImage});
    await info.attach('22bce-open-process',{path:openedImage,contentType:'image/png'});
    await latest();
    await append([event('task_complete',3809000,follow)]);
    const followDone=page.getByRole('button',{name:'已完成，用时 9 秒',exact:true});
    await expect(followDone).toBeInViewport();
    await expect(followDone).toHaveAttribute('aria-expanded',String(wide));
    if(wide){await followDone.click();await expect(followContents.first()).toBeHidden();}
    await followDone.click();
    await expect(followContents).toHaveText(followSteps);
    await latest();

    const stopped='interrupted-turn';
    await append([event('task_started',3810000,stopped),message('user','Stop this process'),
      message('assistant','Last interrupted step','commentary')]);
    const lastStep=messages.getByText('Last interrupted step',{exact:true});
    await expect(lastStep).toBeVisible();
    await append([event('turn_aborted',3811000,stopped)]);
    const stopControl=messages.getByRole('button',{name:'已停止',exact:true}).last();
    await expect(stopControl).toHaveAttribute('aria-expanded','true');
    const outcome=messages.locator('.chat-turn-outcome').last();
    await expect(outcome).toHaveText('已停止');
    await expect(outcome).toBeVisible();
    expect(await outcome.evaluate(node=>node.previousElementSibling?.querySelector('.message-body')?.textContent)).toBe('Last interrupted step');
    await expect(lastStep).toBeVisible();
    await stopControl.click();
    await expect(lastStep).toBeHidden();
    // Folding cached steps keeps the interruption status readable.
    await expect(outcome).toBeVisible();
    await expect(outcome).toHaveText('已停止');
    await stopControl.click();
    await expect(lastStep).toBeVisible();
    await expect(outcome).toBeVisible();
    await page.evaluate(async()=>{
      await Promise.all(BridgeChatSyncCache.pending.values());
      BridgeChatSyncCache.disk=window.transferPersistedDisk;delete window.transferPersistedDisk;
    });
    await info.attach('process-reopen-receipts',{contentType:'application/json',body:JSON.stringify({
      cachedSteps:diskCount,adjacentNewBodies:bodyText.length,oldBodyBytes,largeGapNewBodies:acrossGap.length,
      anchorDeltaPx
    })});
});
