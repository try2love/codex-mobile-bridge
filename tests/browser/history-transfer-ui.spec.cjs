'use strict';
const {test, expect} = require('@playwright/test');
const {spawn} = require('node:child_process');
const {createInterface} = require('node:readline');
const path = require('node:path');
const {readFileSync}=require('node:fs');

async function openOfflineActivity(detail){
  await expect(detail).toBeAttached();
  const group=detail.locator('xpath=ancestor::div[contains(concat(" ", normalize-space(@class), " "), " chat-process-group ")][1]');
  if(await group.count()){
    const toggle=group.locator('.chat-process-group-toggle');
    if(await toggle.getAttribute('aria-expanded')!=='true'){
      await expect(toggle).toBeVisible();
      await toggle.click();
    }
    await group.evaluate(node=>Promise.all(node.getAnimations({subtree:true}).map(animation=>animation.finished.catch(()=>{}))));
  }
  await detail.locator(':scope > summary').click();
  await expect(detail).toHaveAttribute('open','');
}

test('phone selection retains choices through a space warning and resumes verified missing content', async ({page, context}, info) => {
  const root = path.resolve(__dirname, '../..');
  const server = spawn('python3', ['-B', 'tests/browser/session-transfer-http-fixture.py', '--provider', 'codex'], {cwd: root});
  let stderr = '';
  server.stderr.on('data', chunk => { stderr += chunk; });
  const lines = createInterface({input: server.stdout});
  let prepared=false,manifestPosts=0;
  try {
    const origin = await new Promise((resolve, reject) => {
      lines.once('line', resolve); server.once('error', reject);
      server.once('exit', code => reject(Error('fixture exited ' + code + ' ' + stderr)));
    });
    await context.addInitScript(() => {
      const state = window.transferFixture = {freeBytes: 1000, calls: [], chunks: ['file:0'], committed: ['text']};
      window.CodexBridgeNativeOffline = {async request(event) {
        state.calls.push(event);
        const network = {foreground: true, allowPrefetch: false, allowTransfer: true, networkAvailable: true,
          freeBytes: state.freeBytes, clearRevision: '0', tombstones: {}, recordBatch:1};
        if (event.type === 'state' || event.type === 'auth' || event.type === 'transferStats') return network;
        if (event.type === 'read') return {turns: []};
        if (event.type === 'transferTaskLoad') return {task: state.task||null};
        if (event.type === 'transferTaskSave') {state.task=structuredClone(event.task);return {saved:true};}
        if (event.type === 'transferCached') return {present: state.committed.includes(event.version)};
        if (event.type === 'transferChunkHas') return {present: state.chunks.includes(event.version + ':' + event.index)};
        if (event.type === 'transferChunkFetch') { state.chunks.push(event.version + ':' + event.index); return {saved: true}; }
        if (event.type.endsWith('Commit')) state.committed.push(event.version);
        return {saved: true};
      }};
    });
    await page.route('**/api/history-transfer/**', async route => {
      const url = new URL(route.request().url());
      if (url.pathname.endsWith('/catalog')) return route.fulfill({json: url.searchParams.has('cursor') ? {sessions: [
        {id:'claude-selected',sessionId:'claude-native',title:'Claude portable history',client:'claude',host:'local'},
      ], unavailable:[{client:'zcode',entry:'zcode'}]} : {sessions: [
        {id: 'selected', sessionId: 'native', title: 'Portable history', client: 'codex', host: 'local'},
      ],nextCursor:'100',sessionCount:2,recordBatch:1}});

      if (route.request().method() === 'POST') {
        manifestPosts++;expect(route.request().postDataJSON().batchRecords).toBe(true);
        return route.fulfill({json:{id:'manifest',capturedAt:100,sessionCount:2}});
      }
      if(!prepared)return route.fulfill({json:{id:'manifest',status:'preparing',sessionCount:2,summary:{processed:1,currentTitle:'Portable history'}}});
      return route.fulfill({json: {id: 'manifest', status: 'ready', capturedAt: 100,
        summary: {sessions: 1, records: 1, attachments: 1, textBytes: 8, attachmentBytes: 900000},
        items: [
          {id: 'text', kind: 'record', version: 'text', bytes: 8, key: 'text', recordVersion: 'original', cacheSessionId: 'native', turnId: 'turn', questionTime: 1, session: {title: 'Portable history'}},
          {id: 'file', kind: 'attachment', version: 'file', bytes: 900000, chunkBytes: 524288, key: 'image', cacheSessionId: 'native', turnId: 'turn', questionTime: 1, session: {title: 'Portable history'}},
        ]}});
    });
    await page.goto(origin);
    await page.locator('#username').fill('fixture'); await page.locator('#password').fill('session-transfer-test-only');
    await page.locator('#login-button').click();
    await expect(page.locator('#app')).toBeVisible();
    await page.locator('#sidebar [data-open-appearance]').click();
    for(const id of ['cli-connections-button','history-transfer-open','transfer-usage','open-message-management']){
      expect(await page.locator('#'+id).evaluate(node=>node.parentElement.classList.contains('settings-action-row'))).toBe(true);
    }
    await page.locator('#history-transfer-open').click();
    const dialog = page.locator('.local-transfer-dialog');
    await expect(dialog.getByText('Portable history', {exact: true})).toBeVisible();
    await dialog.locator('input[type=checkbox]').check();
    await expect(dialog.getByRole('tab',{name:'Claude (1)',exact:true})).toBeVisible();
    await expect(dialog.locator('.local-transfer-count')).toHaveText('已选择 1 个');
    const alignment=await dialog.locator('.local-transfer-choice').evaluate(row=>{
      const input=row.querySelector('input').getBoundingClientRect(),title=row.querySelector('strong').getBoundingClientRect();
      return {inputTop:input.top,titleTop:title.top,titleBottom:title.bottom};
    });
    expect(alignment.inputTop).toBeLessThan(alignment.titleBottom+10);
    await dialog.getByRole('tab',{name:'Claude (1)',exact:true}).click();
    await dialog.locator('input[type=checkbox]').check();
    await expect(dialog.locator('.local-transfer-count')).toHaveText('已选择 2 个');
    await dialog.getByRole('tab',{name:'ZCode (0)',exact:true}).click();
    await expect(dialog.getByRole('status')).toContainText('部分接入读取失败');
    await dialog.getByRole('tab',{name:'Codex (1)',exact:true}).click();
    await expect(dialog.locator('input[type=checkbox]')).toBeChecked();
    await dialog.getByRole('button',{name:'取消本组全选'}).click();
    await expect(dialog.locator('.local-transfer-count')).toHaveText('已选择 1 个');
    await expect(dialog.locator('input[type=checkbox]')).not.toBeChecked();
    await dialog.getByRole('button',{name:'全选当前 Agent'}).click();
    await expect(dialog.locator('.local-transfer-count')).toHaveText('已选择 2 个');
    await expect(dialog.getByRole('button',{name:'最小化'})).toHaveCount(0);
    expect(await dialog.evaluate(d=>d.scrollWidth<=d.clientWidth+1)).toBe(true);
    await page.screenshot({path:info.outputPath('transfer-selection.png')});

    await dialog.getByRole('button', {name: '查看下载量', exact: true}).click();
    const preparing=page.locator('.local-transfer-progress');
    await expect(preparing).toContainText('正在准备会话');
    await dialog.getByRole('button',{name:'最小化',exact:true}).click();
    await expect(page.locator('.local-transfer-dialog')).toHaveCount(0);
    await expect(preparing).toBeVisible();
    expect(await preparing.evaluate(node=>node.classList.contains('download-panel'))).toBe(true);
    await page.screenshot({path:info.outputPath('transfer-preparing.png')});
    const beforeDrag=await preparing.boundingBox();
    const handle=preparing.locator('.download-summary'),handleBox=await handle.boundingBox();
    await page.mouse.move(handleBox.x+30,handleBox.y+15);await page.mouse.down();
    await page.mouse.move(handleBox.x+10,handleBox.y-100,{steps:8});await page.mouse.up();
    const afterDrag=await preparing.boundingBox();expect(afterDrag.y).toBeLessThan(beforeDrag.y-80);
    await expect(preparing.locator('.download-details')).toBeVisible();
    await preparing.getByRole('button',{name:'查看任务',exact:true}).click();
    await expect(page.locator('.local-transfer-dialog')).toContainText('正在准备会话');
    prepared=true;
    const restoredDialog=page.locator('.local-transfer-dialog');
    await expect(restoredDialog.getByText('预计最多下载', {exact: true})).toBeVisible();
    await expect(restoredDialog.getByText('本机可用空间')).toBeVisible();
    await expect(restoredDialog.getByText('当前网络')).toBeVisible();
    await expect(restoredDialog.locator('.local-transfer-sizes dd').first()).toHaveText('2');
    await page.screenshot({path:info.outputPath('transfer-confirm.png')});
    expect(manifestPosts).toBe(1);
    await restoredDialog.getByRole('button',{name:'最小化',exact:true}).click();
    await expect(preparing).toContainText('准备完成，等待开始');
    await preparing.getByRole('button',{name:'查看任务',exact:true}).click();
    await expect(page.locator('.local-transfer-dialog').getByText('空间还差', {exact: false})).toBeVisible();
    await page.locator('.local-transfer-dialog').getByRole('button', {name: '调整选择', exact: true}).click();
    await expect(page.locator('.local-transfer-dialog input[type=checkbox]')).toBeChecked();
    await page.locator('.local-transfer-dialog').getByRole('button', {name: '查看下载量', exact: true}).click();
    await page.locator('.local-transfer-dialog').getByRole('button', {name: '先传一部分', exact: true}).click();
    const panel = page.locator('.local-transfer-progress');
    await expect(panel).toContainText('空间不足，已暂停');
    await expect(panel.locator('.download-summary')).toContainText('58%');
    const fill=await panel.locator('.download-summary').evaluate(node=>({progress:node.style.getPropertyValue('--transfer-progress'),paint:getComputedStyle(node).backgroundImage}));
    expect(parseFloat(fill.progress)).toBeGreaterThan(58);expect(parseFloat(fill.progress)).toBeLessThan(59);
    expect(fill.paint).toContain('linear-gradient');
    await page.screenshot({path:info.outputPath('transfer-partial.png')});
    await page.evaluate(() => { transferFixture.freeBytes = 4e6; });
    await panel.getByRole('button', {name: '继续', exact: true}).click();
    await expect(panel).toContainText('传输完成');
    const downloads = await page.evaluate(() => transferFixture.calls.filter(event => event.type === 'transferChunkFetch'));
    expect(downloads).toHaveLength(1); expect(downloads[0].version).toBe('file');
    expect(downloads[0].offset).toBe(524288); expect(downloads[0].length).toBe(375712);
    await page.screenshot({path: info.outputPath('transfer-completed.png')});
    await panel.getByRole('button',{name:'关闭',exact:true}).click();
    await expect(panel).toBeHidden();
    expect(await page.evaluate(()=>transferFixture.task.dismissed)).toBe(true);
    await page.evaluate(async()=>{
      const owner=BridgeChatSyncCache.owner;
      BridgeChatSyncCache.owner={gatewayId:'a'.repeat(32),identity:'b'.repeat(64)};
      await BridgeHistoryTransfer.connect(async()=>({}));
      BridgeChatSyncCache.owner=owner;
      await BridgeHistoryTransfer.connect(async()=>({}));
    });
    await expect(panel).toBeHidden();

    await page.evaluate(async () => {
      BridgeChatSyncCache.owner = {gatewayId: 'f'.repeat(32), identity: 'e'.repeat(64)};
      await BridgeHistoryTransfer.connect(async () => ({}));
    });
    await expect(panel).toBeHidden();
  } finally { lines.close(); server.kill('SIGTERM'); }
});

test('complete transferred history remains readable offline with every intermediate step',async({page},info)=>{
  await page.goto('/?case=session-menu');
  await page.waitForFunction(()=>document.getElementById('app')?.hidden===false);
  await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(async()=>{
    const archiveId=JSON.stringify(['codex','local','offline-native']),turn='offline-turn';
    const message=(key,role,order,fields={})=>({key,version:key+'-v',role,order,text:key,row:{key,version:key+'-v',role,order,turnId:turn,turnStatus:'completed',turnCompletionKnown:true,turnStartedAt:1700000000000,turnCompletedAt:1700000002000,...fields}});
    const entries=[message('offline-question','user',0,{text:'Read my saved history'}),
      message('offline-process','activity',.5,{kind:'processPage',processCursor:'capture-epoch.offline-process'}),
      {...message('offline-reasoning','reasoning',1,{kind:'reasoning',truncated:true}),bodyParts:{0:{offset:0,text:'Saved reasoning '.repeat(2000)+'Reasoning end sentinel',next:null}}},
      message('offline-commentary','assistant',2,{phase:'commentary',text:'Saved commentary sentinel'}),
      message('offline-choice','user',3,{interaction:'response',text:'Saved choice sentinel'}),
      message('offline-tool','activity',4,{kind:'commandExecution',title:'Saved command',text:'Saved tool output sentinel'}),
      message('offline-final','assistant',5,{forkable:true,text:'Offline final answer sentinel'})];
    for(const entry of entries)entry.text=entry.row.text;
    window.offlineNativeCalls=[];
    OfflineChatReader.enableHot(async(action,fields)=>{
      offlineNativeCalls.push(action);
      if(action==='list')return {sessions:[{id:archiveId,title:'Complete transferred offline chat',syncedAt:1700000002000}]};
      if(action==='session')return {id:archiveId,title:'Complete transferred offline chat',turns:[{id:turn,content:{messages:Object.fromEntries(entries.map(row=>[row.key,row]))}}],before:null,gaps:false};
      throw Error('Unexpected offline action');
    });
    await loadList(true);
  });
  const network=[];
  await page.route('**/api/**',route=>{network.push(new URL(route.request().url()).pathname);return route.abort();});
  await page.locator('#sessions .session').filter({hasText:'Complete transferred offline chat'}).click();
  const messages=page.locator('#messages');
  await expect(messages.getByText('Offline final answer sentinel',{exact:true})).toBeVisible();
  const fold=messages.locator('.chat-turn-completion');
  await expect(fold).toHaveAttribute('aria-expanded',info.project.name.endsWith('-wide')?'true':'false');
  if(await fold.getAttribute('aria-expanded')!=='true')await fold.click();
  await expect(messages.getByText('Saved commentary sentinel',{exact:true})).toBeVisible();
  await expect(messages.getByText('Saved choice sentinel',{exact:true})).toBeVisible();
  const tool=messages.locator('details.activity').filter({hasText:'Saved tool output sentinel'});
  await openOfflineActivity(tool);await expect(tool.locator('.activity-body')).toContainText('Saved tool output sentinel');
  const reasoning=messages.locator('details.activity[data-key="offline-reasoning"]');
  await openOfflineActivity(reasoning);await expect(reasoning.locator('.activity-body')).toContainText('Reasoning end sentinel');
  expect(await messages.getByRole('button',{name:'加载后续过程',exact:true}).count()).toBe(0);
  await page.screenshot({path:info.outputPath('offline-complete-process.png')});
  expect(network).toEqual([]);
});


for(const savedPreview of [false,true,'migrating'])test('versioned Android native port: '+(savedPreview==='migrating'?'legacy conversion becomes readable before connection':savedPreview?'local first screen precedes the network':'hung archive never blocks online content'),async({page,context},info)=>{
 const root=path.resolve(__dirname,'../..'),server=spawn('python3',['-B','tests/browser/session-transfer-http-fixture.py','--provider','codex'],{cwd:root});
 const lines=createInterface({input:server.stdout});
 try{
  const origin=await new Promise((resolve,reject)=>{lines.once('line',resolve);server.once('error',reject);server.once('exit',code=>reject(Error('fixture exited '+code)));});
  const source=readFileSync(path.join(root,'mobile/shared/web/mobile-offline.js'),'utf8');
  await context.addInitScript({content:`
    Object.defineProperty(navigator,'userAgent',{get:()=> 'Mozilla/5.0 BridgeMobile/2.2.2-preview.2026112307-Android BridgeModel/Google%20Pixel%207 BridgeOS/16 BridgeBuild/81'});
    window.nativePrompts=[];window.prompt=(...args)=>{nativePrompts.push(args);return '';};
    window.nativePortCalls=[];
    ${source}
    document.addEventListener('DOMContentLoaded',()=>{
      const channel=new MessageChannel(),state={foreground:true,allowPrefetch:false,allowTransfer:true,networkAvailable:true,clearRevision:'0',freeBytes:1e9,recordPages:1,sessionCatalog:1};
      channel.port1.onmessage=event=>{
        if(event.data==='ready'){channel.port1.postMessage(JSON.stringify({state}));return;}
        const call=JSON.parse(event.data);nativePortCalls.push(call.type);
        if(call.type==='read'&&${!!savedPreview}){
          window.recordReadCount=(window.recordReadCount||0)+1;
          if(${savedPreview==='migrating'}&&recordReadCount===1){channel.port1.postMessage(JSON.stringify({id:call.requestId,ok:true,value:{page:{recordPage:1,id:call.sessionId,rows:[],turns:[],migrating:true}}}));return;}
          const page={recordPage:1,id:call.sessionId,title:'Saved chat',syncedAt:1,rows:[{key:'cached-answer',version:'v',turnId:'cached-turn',role:'assistant',phase:'final_answer',order:0,text:'Native cached first screen'}],turns:[{id:'cached-turn',status:'completed',completionKnown:true,processes:[]}],before:null,hasMore:false};
          channel.port1.postMessage(JSON.stringify({id:call.requestId,ok:true,value:{page}}));return;
        }
        if(call.type==='read'||call.type==='merge')return; // Deliberately hung archive lane.
        const value=['state','auth','transferStats'].includes(call.type)?state:call.type==='read'?{turns:[]}:call.type==='body'?null:call.type==='transferTaskLoad'?{task:null}:{saved:true};
        channel.port1.postMessage(JSON.stringify({id:call.requestId,ok:true,value}));
      };
      window.postMessage('__BRIDGE_CLIPBOARD_TOKEN__',location.origin,[channel.port2]);
    },{once:true});`});
  await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.goto(origin);
  await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');await page.locator('#login-button').click();
  let release;const ready=new Promise(resolve=>{release=resolve;});
  if(savedPreview)await page.route('**/sync?*',async route=>{if(new URL(route.request().url()).searchParams.get('mode')==='recent')await ready;await route.continue();});
  await page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'}).click();
  if(savedPreview){try{await expect(page.locator('#messages').getByText('Native cached first screen',{exact:true})).toBeVisible();}finally{release();}}
  await expect(page.locator('#messages').getByText('Answer 89',{exact:true})).toBeVisible();
  const native=await page.evaluate(()=>({prompts:nativePrompts,calls:nativePortCalls,foreground:BridgeChatForeground}));
  expect(native.prompts).toEqual([]);expect(native.calls).toContain('auth');expect(native.calls).toContain('read');expect(native.foreground).toBe(true);
  await page.waitForFunction(()=>nativePortCalls.includes('catalog')&&nativePortCalls.includes('merge'));
  await page.screenshot({path:info.outputPath('android-versioned-native-chat.png')});
 }finally{lines.close();server.kill('SIGTERM');}
});


for(const listed of [true,false])test('offline history ends locally without offering a network retry '+(listed?'for a listed title':'after a saved page'),async({page})=>{
 await page.goto('/?case=session-menu');await page.waitForFunction(()=>document.getElementById('app')?.hidden===false);
 await page.evaluate(()=>BridgeFeatures.load('chat'));
 await page.evaluate(async listed=>{
  const id=JSON.stringify(['codex','local','partial-chat']);
  window.localReads=0;
  OfflineChatReader.enableHot(async(action,input)=>{
   if(action==='list')return {sessions:[{id,title:'Partial local chat'}]};
   window.localReads++;
   if(input.before)throw Error('Archive page unavailable');
   return {recordPage:1,id,title:'Partial local chat',gaps:true,before:listed?null:'local-cursor',hasMore:!listed,
    turns:[],rows:listed?[]:[{key:'q',role:'user',order:0,version:'v',turnId:'t',text:'Local message sentinel'}]};
  });
  await loadList(true);
 },listed);
 const network=[];await page.route('**/api/**',route=>{network.push(route.request().url());return route.abort();});
 await page.locator('#sessions .session').filter({hasText:'Partial local chat'}).click();
 const older=page.locator('#older');
 if(!listed){
  await expect(page.locator('#messages')).toContainText('Local message sentinel');
  if(await older.isEnabled())await older.click();
 }
 await expect(older).toBeVisible();
 await expect(older).toBeDisabled();
 await expect(older).toHaveText(listed?'此会话尚未保存到本机':'本机仅保存了部分历史记录');
 expect(await page.evaluate(()=>window.localReads)).toBe(listed?1:2);
 expect(network).toEqual([]);
});

test('offline reopening a completed turn reads displaced local steps without a floating live clock',async({page})=>{
 await page.goto('/?case=session-menu');await page.waitForFunction(()=>document.getElementById('app')?.hidden===false);
 await page.evaluate(()=>BridgeFeatures.load('chat'));
 await page.evaluate(async()=>{
  const id=JSON.stringify(['codex','local','old-order']),start=Date.parse('2026-12-14T01:31:00+08:00');
  const row=(key,role,order,text,fields={})=>({key,role,order,text,version:'v',turnId:'t',turnStatus:'completed',
    turnStartedAt:start,turnCompletedAt:start+2578000,turnCompletionKnown:true,...fields});
  const group=(key,order)=>({key,order,version:'v',processCursor:key});
  OfflineChatReader.enableHot(async(action,input)=>{
   if(action==='list')return {sessions:[{id,title:'Offline clock fixture'}]};
   if(input.mode==='process')return {recordPage:1,id,rows:input.key==='process-one'?[]:[
    row('saved-step','assistant',0,'Previously opened process',{phase:'commentary',turnStatus:'inProgress'})],hasMore:false};
   return {recordPage:1,id,rows:[row('q','user',0,'Question',{originalQuestion:true}),row('a','assistant',2,'Saved answer',{phase:'final_answer',timestamp:start+2578000})],
    turns:[{id:'t',status:'inProgress',startedAt:start,processes:[group('process-one',1),group('offline-process:t:a',3)]}]};
  });
  await loadList(true);
 });
 const network=[];await page.route('**/api/**',route=>{network.push(route.request().url());return route.abort();});
 await page.locator('#sessions .session').filter({hasText:'Offline clock fixture'}).click();
 const messages=page.locator('#messages'),label=messages.locator('.chat-turn-completion');
 await expect(label).toHaveText(/已完成，用时\s*42\s*分钟\s*58\s*秒/);
 await expect(messages.locator('.chat-turn-locator')).toHaveCount(0);
 if(await label.getAttribute('aria-expanded')==='false')await label.click();
 const step=messages.getByText('Previously opened process',{exact:true});
 await expect(step).toBeVisible();
 await label.click();await expect(step).toBeHidden();
 await expect(label).toContainText('已完成');
 expect(network).toEqual([]);
});

test('normalized offline pages render process pagination and body pieces without full-turn JSON',async({page},info)=>{
 await page.goto('/?case=session-menu');await page.waitForFunction(()=>document.getElementById('app')?.hidden===false);
 await page.evaluate(()=>BridgeFeatures.load('chat'));
 await page.evaluate(async()=>{
  const archiveId=JSON.stringify(['codex','local','record-native']),turn='record-turn';
  const row=(key,role,order,text,fields={})=>({key,version:'v',role,order,text,turnId:turn,turnStatus:'completed',turnCompletionKnown:true,turnStartedAt:1700000000000,turnCompletedAt:1700000002000,...fields});
  window.recordCalls=[];
  OfflineChatReader.enableHot(async(action,input)=>{
   recordCalls.push({action,...input});
   if(action==='list')return {sessions:[{id:archiveId,title:'Normalized native records'}]};
   if(input.mode==='body')return {key:'thought',version:'v',offset:0,text:'Full local reasoning sentinel',next:null};
   if(input.mode==='process')return {recordPage:1,id:archiveId,rows:input.after?[row('tool','activity',0,'Last process page sentinel',{kind:'commandExecution'})]:[row('thought','reasoning',0,'Preview',{kind:'reasoning',truncated:true})],next:input.after?null:'next-process',hasMore:!input.after};
   return {recordPage:1,id:archiveId,title:'Normalized native records',rows:[row('question','user',0,'Saved question'),row('final','assistant',2,'Message-level final answer',{phase:'final_answer'})],turns:[{id:turn,status:'completed',completionKnown:true,startedAt:1700000000000,completedAt:1700000002000,processes:[{key:'group',version:'v',order:1,processCursor:'group'}]}],before:null,hasMore:false};
  });
  await loadList(true);
 });
 const network=[];await page.route('**/api/**',route=>{network.push(route.request().url());return route.abort();});
 await page.locator('#sessions .session').filter({hasText:'Normalized native records'}).click();
 const messages=page.locator('#messages');await expect(messages.getByText('Message-level final answer',{exact:true})).toBeVisible();
 const wide=info.project.name.endsWith('wide'),completion=messages.locator('.chat-turn-completion');
 await expect(completion).toHaveAttribute('aria-expanded',String(wide));
 if(!wide){
  expect((await page.evaluate(()=>recordCalls)).filter(call=>call.mode==='process')).toHaveLength(0);
  await completion.click();
 }
 const tool=messages.locator('details.activity').filter({hasText:'Last process page sentinel'});
 await openOfflineActivity(tool);
 await expect(tool.locator('.activity-body')).toContainText('Last process page sentinel');
 const reasoning=messages.locator('details.activity[data-key="thought"]');await openOfflineActivity(reasoning);
 await expect(messages.getByText('Full local reasoning sentinel',{exact:true})).toBeVisible();
 expect((await page.evaluate(()=>recordCalls)).filter(call=>call.mode==='process').map(call=>call.after||null)).toEqual([null,'next-process']);
 expect(await messages.getByRole('button',{name:'加载后续过程',exact:true}).count()).toBe(0);
 expect(network).toEqual([]);await page.screenshot({path:info.outputPath('normalized-offline-records.png')});
});

test('uploaded attachment captions follow the resolved body link on initial render and metadata refresh',async({page},info)=>{
 await page.goto('/?case=session-menu');await page.waitForFunction(()=>document.getElementById('app')?.hidden===false);
 await page.evaluate(()=>BridgeFeatures.load('chat'));
 await page.evaluate(()=>{
  const root=document.createElement('div');root.id='attachment-followup-fixture';root.style.cssText='position:fixed;inset:20px;background:var(--bg,#fff);z-index:10000;overflow:auto;padding:20px';document.body.append(root);
  const messages=document.createElement('div'),older=document.createElement('button'),newer=document.createElement('button');root.append(older,messages,newer);
  let timeline;timeline=new ChatTimeline({url:action=>'/fixture/'+action+'?',request:async()=>{throw Error('Unexpected network');},renderMeta(){},status(){},
   elements:{viewport:root,container:messages,older,newer},renderText:(node,text,files)=>renderMarkdown(node,text,files,file=>timeline.fileUrl(file))});
  const row={key:'upload-row',version:'v',role:'user',order:0,text:'Please check [notes.txt](/uploads/notes.txt)',attachments:[{type:'file',name:'notes.txt',path:'/uploads/notes.txt'}]};
  window.attachmentFollowup={timeline,row,file:{id:'notes',name:'notes.txt',reference:'/uploads/notes.txt',references:[],path:'/uploads/notes.txt'}};
  timeline.apply({rows:[row],files:[],before:null,hasMore:false,sequence:1,epoch:'fixture',meta:{requests:[]}},true);
 });
 const root=page.locator('#attachment-followup-fixture');
 await expect(root.locator('a')).toHaveCount(0);await expect(root.locator('.timeline-attachments')).toContainText('notes.txt');
 await page.evaluate(()=>{const f=attachmentFollowup;f.timeline.apply({rows:[f.row],files:[f.file],before:null,hasMore:false,sequence:2,epoch:'fixture',meta:{requests:[]}});});
 await expect(root.getByRole('link',{name:'notes.txt',exact:true})).toHaveCount(1);
 await expect(root.locator('.timeline-attachments')).toHaveCount(0);
 await page.evaluate(()=>{const f=attachmentFollowup;f.timeline.apply({rows:[{...f.row,key:'upload-initial'}],files:[f.file],before:null,hasMore:false,sequence:3,epoch:'fixture',meta:{requests:[]}},true);});
 await expect(root.getByRole('link',{name:'notes.txt',exact:true})).toHaveCount(1);await expect(root.locator('.timeline-attachments')).toHaveCount(0);
 await page.screenshot({path:info.outputPath('uploaded-attachment-single-link.png')});
 await page.evaluate(()=>{attachmentFollowup.timeline.dispose();document.getElementById('attachment-followup-fixture').remove();});
});

for(const blocked of ['read','write'])test('browser shows fresh chat while persistent cache '+blocked+' is stalled',async({page,context})=>{
 const root=path.resolve(__dirname,'../..'),server=spawn('python3',['-B','tests/browser/session-transfer-http-fixture.py','--provider','codex'],{cwd:root});
 const lines=createInterface({input:server.stdout});
 try{
  const origin=await new Promise((resolve,reject)=>{lines.once('line',resolve);server.once('error',reject);server.once('exit',code=>reject(Error('fixture exited '+code)));});
  await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.goto(origin);
  await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');await page.locator('#login-button').click();
  await expect(page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'})).toBeVisible();
  await page.evaluate(blocked=>{
   if(window.CodexBridgeNativeOffline)throw Error('This regression requires a plain browser');
   const disk=window.BridgeChatSyncCache.disk;
   disk[blocked==='read'?'get':'change']=()=>new Promise(()=>{});
  },blocked);
  await page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'}).click();
  await expect(page.locator('#messages').getByText('Answer 89',{exact:true})).toBeVisible();
 }finally{lines.close();server.kill('SIGTERM');}
});
