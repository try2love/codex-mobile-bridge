'use strict';

const {test, expect} = require('@playwright/test');
const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '../..');
const wslId = 'wsl:' + 'b'.repeat(32);
const savedWslId = 'wsl:2d2d77035b0c2ccf0e2bc60f111e0927';
const type = {'.html':'text/html', '.js':'text/javascript', '.css':'text/css', '.svg':'image/svg+xml', '.png':'image/png'};
const row = (page, id) => page.locator('#client-overview [data-client-id="' + id + '"]');
const modal = page => page.locator('dialog.client-add-dialog[open]');

test.skip(({viewport}) => viewport.width < 820, 'Desktop project only; resize its real desktop renderer for breakpoints.');
test.beforeEach(async ({context,baseURL}) => {
  // Keep the renderer fixture isolated even if a real network path appears in a future change.
  await context.route('**/*', route => new URL(route.request().url()).origin === baseURL ? route.continue() : route.abort());
});

async function openClients(page, browserName) {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => {
    if (message.type() === 'error' && !(browserName === 'webkit' && message.text().startsWith('Refused to apply a stylesheet'))) errors.push(message.text());
  });
  await page.emulateMedia({colorScheme:'light', reducedMotion:'reduce'});
  await page.addInitScript(({wslId,savedWslId}) => {
    document.addEventListener('securitypolicyviolation', event => fixture.csp.push(event.sample));
    const baseClient = {installed:true, configured:true, enabled:true, connected:true, running:true};
    const clients = [
      {...baseClient,id:'codex',name:'Codex',cliAvailable:true,canInitializeDesktop:true},
      {...baseClient,id:'deepseek',name:'DeepSeek'},
      {...baseClient,id:'claude',name:'Claude',connected:false,setupStatus:'failed',connectionState:'error',
        reason:'连接回执没有完成，原会话未被修改。请在电脑上检查用户桌面，然后再试。'},
      {...baseClient,id:'zcode',name:'ZCode',enabled:false,connected:false,running:false},
      {...baseClient,id:wslId,name:'Ubuntu Codex',kind:'wsl-cli',icon:'codex',connected:false,distributionRunning:false},
    ];
    const snapshot = {dataDir:'/fixture', runtime:{running:true, instanceId:'fixture', supportsNotifications:true},
      preferences:{port:8787,lan:true,autoStart:false,connections:[]},auth:{mode:'password',username:'fixture'},
      notifications:{enabled:false},notificationStatus:{},origins:[],notificationUrls:[],urls:['http://127.0.0.1:8787/']};
    const account = {id:'official-fixture',kind:'chatgpt',name:'Fixture',details:{usage:{status:'ready',limits:[{id:'codex',name:'Codex',credits:{balance:0},windows:[
      {windowDurationMins:10080,remainingPercent:64},{windowDurationMins:300,remainingPercent:82},
    ]}]}}};
    const capabilities = [
      {family:'codex',kind:'codex-local',supported:true,wslSupported:true},
      {family:'claude',kind:'desktop-profile',supported:true,wslSupported:true},
      {family:'deepseek',kind:'desktop-profile',supported:true},
      {family:'antigravity',kind:'default-application',supported:true},
      {family:'zcode',kind:'default-application',supported:false,reason:'已使用默认接入'},
    ];
    const catalog = () => ({instances:[],capabilities:structuredClone(capabilities)});
    const calls = {inventory:0, profile:[], choose:[], toggle:[], scan:[], accounts:[], cli:[], theme:[], language:[]};
    const wallet = {id:'wallet',kind:'api',name:'Fixture wallet',usage:{balance:{wallets:[{currency:'USD',remaining:'8.25000000'}]}}};
    let publish, theme = 'system';
    const inventory = () => ({clients:structuredClone(clients),gatewayRunning:snapshot.runtime.running,inventoryAvailable:true,
      ...(fixture.windowsSession?{windowsSession:fixture.windowsSession}:{})});
    const deferred = kind => new Promise(resolve => { fixture['release'+kind] = resolve; });
    window.fixture = {snapshot,clients,account,calls,capabilities,csp:[],
      publish: () => publish({snapshot:structuredClone(snapshot)}),
      pushClients: () => publish({clients:true}),
    };
    window.bridgeDesktop = {
      platform:'win32',
      onEvents: callback => { publish = callback; return () => {}; },
      snapshot:async () => structuredClone(snapshot),
      language:async () => 'zh-CN',
      setLanguage:async language => { calls.language.push(language); return language; },
      appearance:async value => { if(value){theme=value;calls.theme.push(value);}return {theme}; },
      accounts:async request => {
        calls.accounts.push(request);
        if(request.action==='quotaContinuation')return {enabled:false,tasks:[]};
        return {activeId:account.id,current:{name:account.name,kind:account.kind,status:'ready'},loginAccount:structuredClone(account),
          accounts:[structuredClone(account)],desktopRuntime:{supported:true,configured:true},canManageDesktop:true,...fixture.accountState};
      },
      account:async () => structuredClone(account.details.usage),
      cliAccess:async request => { calls.cli.push(request); return {accounts:[],capabilities:{}}; },
      choose:async kind => { calls.choose.push(kind); return kind==='file'?'/fixture/Antigravity.app':'C:\\Fixture\\chosen'; },
      devices:async () => ({sessions:[],policy:{}}),
      cloudStatus:async () => ({profiles:[]}),
      readCredentials:async () => ({}),
      transferSettings:async () => ({clickDownloadMiB:60}),
      desktopSessions:async request => {
        if(request.action==='status')return {backends:{}};
        if(request.action==='list'||request.action==='clients'){calls.inventory++;return inventory();}
        if(request.action==='accounts')return request.provider==='deepseek'?{accounts:[wallet],activeIds:[wallet.id],capabilities:{quota:true}}:{accounts:[],activeIds:[],capabilities:{quota:false}};
        if(request.action==='scan'){
          calls.scan.push(request);
          if(fixture.holdInventoryScan)await deferred('InventoryScan');
          if(fixture.inventoryError)throw Error(fixture.inventoryError);
          return {...inventory(),errors:fixture.inventoryIssues||[]};
        }
        if(request.action==='zcode-official-state')return {configured:true,connected:false,link:''};
        if(request.action==='toggle-client'){
          calls.toggle.push(request);
          if(fixture.holdToggle)await deferred('Toggle');
          const client=clients.find(item=>item.id===request.provider);
          if(client)client.enabled=request.enabled;
          if(client&&request.connectionMode)client.connectionMode=request.connectionMode;
          return inventory();
        }
        if(request.action==='client-profiles'){
          calls.profile.push(request);
          if(request.operation==='list'){
            if(fixture.holdList)await deferred('List');
            return catalog();
          }
          if(request.operation==='scan'){
            if(fixture.scanError)throw Error('模拟扫描失败，保留当前草稿。');
            return {...catalog(),candidates:[
              {family:'codex',kind:'codex-local',home:'C:\\Fixture\\candidate',label:'Candidate'},
              {family:'codex',kind:'codex-local',home:'C:\\Fixture\\Tools · Lab',label:'Codex · Tools · Lab'},
            ]};
          }
          if(request.operation==='save'){
            if(fixture.holdSave)await deferred('Save');
            if(fixture.saveError)throw Error('模拟保存失败，保留当前草稿。');
            if(request.family==='codex'&&request.kind==='wsl-cli'){
              // WSL registration returns an entry ID, not an instance. Only the inventory exposes the row.
              const codex=clients.find(client=>client.id==='codex');
              const [existing]=clients.splice(clients.findIndex(client=>client.id===wslId),1);
              codex.entries=[{...codex,id:'desktop',kind:'desktop'},existing,{
                ...baseClient,id:savedWslId,name:'WSL Codex · '+request.label,kind:'wsl-cli',icon:'codex',
                selectable:true,connected:false,running:null,distributionRunning:true,setupStatus:'ready',
              }];
              return {entry:savedWslId,...catalog()};
            }
            const instance = request.kind==='default-application'
              ? {id:request.family,name:'Antigravity',installed:true,configured:true,enabled:false,icon:'antigravity'}
              : {id:request.family+':'+'d'.repeat(32),name:request.label,kind:request.kind,installed:true,configured:true,enabled:false,icon:request.family};
            clients.push(instance);
            return {instance};
          }
        }
        return {};
      },
    };
  }, {wslId,savedWslId});
  await page.route(/\/(?:desktop|web)\//, route => {
    const filename = path.resolve(root, '.' + new URL(route.request().url()).pathname);
    if (!filename.startsWith(root+path.sep) || !fs.existsSync(filename)) return route.abort();
    if (browserName==='webkit' && filename===path.join(root,'desktop','index.html')) {
      const body=fs.readFileSync(filename,'utf8').replace("style-src 'self'","style-src 'self' 'report-sample'");
      return route.fulfill({body,contentType:'text/html'});
    }
    return route.fulfill({path:filename,contentType:type[path.extname(filename)]});
  });
  await page.goto('/desktop/index.html');
  await expect(page.locator('#hero-port-chip')).toContainText('8787');
  await page.locator('[data-tab="accounts"]').click();
  await expect(row(page,'codex')).toBeVisible();
  return async () => {
    expect(errors).toEqual([]);
    expect((await page.evaluate(() => fixture.csp)).filter(sample => browserName !== 'webkit' || !['text-overflow:inherit','body {}'].includes(sample))).toEqual([]);
  };
}

async function bounds(locator) {
  const rect = await locator.boundingBox();
  expect(rect).not.toBeNull();
  return {...rect,right:rect.x+rect.width,bottom:rect.y+rect.height};
}

test('client card keeps identity, quota, actions and controls in distinct and responsive slots', async ({page,browserName}, info) => {
  const done=await openClients(page,browserName), codex=row(page,'codex'), deepseek=row(page,'deepseek'), claude=row(page,'claude'), wsl=row(page,wslId), zcode=row(page,'zcode');
  const status=codex.getByRole('status'), quota=codex.locator('.row-quota-pill'), controls=codex.locator('.client-row-controls');
  await expect(page.locator('#clients-page.ui-scope .ui-small-title')).toHaveText('本机客户端');
  await expect(page.locator('#refresh-clients')).toHaveClass(/\bis-surface\b/);
  await expect(page.locator('#add-client')).toHaveClass(/\bis-soft\b/);
  await expect(page.locator('#client-scan-status')).toHaveText('');
  await expect(page.locator('#client-scan-status')).toBeHidden();
  await expect(page.locator('.module-description')).toBeHidden();
  await expect(page.locator('#client-overview table, #client-overview [role=columnheader]')).toHaveCount(0);
  const routes=codex.locator('.client-row-routes');
  await expect(routes.locator('span')).toHaveText(['Codex App','Codex CLI']);
  await expect(wsl.locator('.client-row-routes')).toHaveText('WSL Codex CLI');
  await expect(deepseek.locator('.client-row-routes')).toHaveText('DeepSeek Harness');
  for(const width of [820,960,1100]){
    await page.setViewportSize({width,height:850});
    const label=await bounds(codex.locator('.client-row-leading')), types=await bounds(routes);
    expect(types.x).toBeGreaterThanOrEqual(label.right);
    expect(types.right).toBeLessThanOrEqual((await bounds(quota)).x);
    expect(Math.abs(types.x-(await bounds(deepseek.locator('.client-row-routes'))).x)).toBeLessThan(2);
    expect(await page.locator('.client-row').evaluateAll(rows=>rows.every(el=>el.scrollWidth<=el.clientWidth+1))).toBe(true);
    if(width===820)await page.screenshot({path:info.outputPath('clients-home-minimum.png')});
  }
  await expect(status).toHaveText('已连接');
  await expect(status).toHaveClass(/\bis-jade\b/);
  await expect(claude.getByRole('status')).toHaveText('连接失败：连接回执没有完成，原会话未被修改。请在电脑上检查用户桌面，然后再试。');
  await expect(claude.getByRole('status')).toHaveClass(/\bis-(?:amber|error)\b/);
  await expect(wsl.locator('.ui-badge.is-iris')).toHaveText('WSL');
  await expect(zcode.getByRole('status')).toHaveText('未启用');
  await expect(codex.getByRole('button',{name:'重新初始化连接',exact:true})).toHaveCount(0);
  await expect(quota.locator('.row-quota-metric')).toHaveText([/5\s*小时.*82%/,/7\s*天.*64%/]);
  const balance=deepseek.locator('.client-row-extra .is-balance');
  await expect(balance).toHaveText('USD 8.25');
  await expect(balance.locator('..')).not.toHaveAttribute('aria-label',/8\.250/);
  await expect(balance).toHaveCSS('font-weight','550');
  await expect(codex).toHaveCSS('min-height','66px');
  const beforeColor=await codex.evaluate(node=>getComputedStyle(node).backgroundColor);
  await codex.getByText('Codex',{exact:true}).hover();
  await expect.poll(()=>codex.evaluate(node=>getComputedStyle(node).backgroundColor)).not.toBe(beforeColor);
  await page.mouse.move(0,0);
  const toggle=controls.locator('.ui-switch');
  const toggleRect=await bounds(toggle);
  expect([toggleRect.width,toggleRect.height]).toEqual([49,28]);
  await page.screenshot({path:info.outputPath('clients-home-wide.png')});

  await page.setViewportSize({width:720,height:900});
  const identity=await bounds(codex.getByText('Codex',{exact:true})), narrowControls=await bounds(controls), narrowQuota=await bounds(quota), rowRect=await bounds(codex);
  expect(narrowQuota.y).toBeGreaterThan(narrowControls.y);
  expect(Math.abs(narrowQuota.x-identity.x)).toBeLessThanOrEqual(2);
  expect(narrowControls.right).toBeLessThanOrEqual(rowRect.right);
  expect(narrowControls.y).toBeLessThanOrEqual(identity.bottom);
  await page.setViewportSize({width:640,height:900});
  await expect(quota).toBeHidden();
  const compact=await bounds(controls);
  expect(compact.right).toBeLessThanOrEqual(640);
  expect(await codex.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  await page.setViewportSize({width:1120,height:900});

  await page.evaluate(() => {
    fixture.account.details.usage.limits[0].windows=fixture.account.details.usage.limits[0].windows.slice(0,1);
  });
  await quota.click();
  await expect(quota.locator('.row-quota-metric')).toHaveText([/7\s*天.*64%/]);
  expect(await page.evaluate(()=>fixture.calls.accounts.filter(request=>request.action==='details'&&request.refresh===true))).toEqual([
    {action:'details',id:'official-fixture',section:'usage',refresh:true},
  ]);
  const centered=await bounds(quota),control=await bounds(controls);
  expect(Math.abs((centered.y+centered.height/2)-(control.y+control.height/2))).toBeLessThanOrEqual(2);

  await page.evaluate(() => {
    const client=fixture.clients.find(client=>client.id==='codex');
    client.installed=false;
    fixture.pushClients();
  });
  await expect(routes.locator('span')).toHaveText(['Codex CLI']);
  await page.evaluate(() => {
    const client=fixture.clients.find(client=>client.id==='codex');
    Object.assign(client,{installed:true,connected:false,setupStatus:'needs-initialization',connectionState:'needs-initialization'});
    fixture.pushClients();
  });
  await expect(codex.locator('.client-inline-actions').getByRole('button',{name:'初始化连接',exact:true})).toBeVisible();
  await expect(quota).toBeHidden();
  await expect(wsl.locator('.client-inline-actions').getByRole('button',{name:'启动并连接 WSL',exact:true})).toBeVisible();
  await expect(claude.locator('.client-inline-actions')).toBeVisible();

  await page.evaluate(() => { fixture.snapshot.runtime.running=false;fixture.publish();fixture.pushClients(); });
  await expect(codex.getByRole('status')).toHaveText('随网关启动');
  await expect(zcode.getByRole('status')).toHaveText('未启用');
  await done();
});

test('ZCode retains both connection methods when capability details arrive after opening',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await row(page,'zcode').locator('[data-manage-client]').click();
  const panel=page.locator('[data-client-config="zcode"]'), local=panel.locator('[data-connection-mode="private-pipe"]'),
    remote=panel.locator('[data-connection-mode="official-remote"]');
  await expect(panel.locator('[data-zcode-official] h3')).toHaveText('官方远控');
  await expect(local).toBeDisabled();
  await expect(remote).toBeDisabled();
  await expect(panel).not.toContainText('实验');
  await page.evaluate(()=>{
    const client=fixture.clients.find(c=>c.id==='zcode');
    Object.assign(client,{connectionMode:'private-pipe',connectionModes:[
      {id:'private-pipe',label:'本机连接',available:true,configured:true,description:'由网关启动 ZCode。'},
      {id:'official-remote',label:'官方远控',available:true,configured:true,description:'使用官方远控。'},
    ]});
    fixture.pushClients();
  });
  await expect(local).toHaveAttribute('aria-pressed','true');
  await expect(remote).toBeEnabled();
  await expect(page.locator('#client-config-header').getByRole('button',{name:'连接方式'})).toBeVisible();
  await page.screenshot({path:info.outputPath('zcode-settings.png')});
  await remote.click();
  const dialog=page.getByRole('dialog');
  await expect(dialog).toContainText('切换为：官方远控');
  await dialog.getByRole('button',{name:'取消'}).click();
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  for(const [button,mode] of [[remote,'official-remote'],[local,'private-pipe']]){
    await button.click();
    await dialog.getByRole('button',{name:'确认切换'}).click();
    await expect(button).toHaveAttribute('aria-pressed','true');
    expect(await page.evaluate(()=>fixture.calls.toggle.at(-1))).toEqual({
      action:'toggle-client',provider:'zcode',enabled:true,connectionMode:mode,
    });
  }
  await done();
});

test('client switches keep the original request and disabled pending states', async ({page,browserName}) => {
  const done=await openClients(page,browserName), zcode=row(page,'zcode'), toggle=zcode.getByRole('switch');
  await expect(toggle).not.toBeChecked();
  await expect(toggle).toBeEnabled();
  await page.evaluate(() => {fixture.holdToggle=true;});
  await toggle.press('Space');
  await expect(toggle).toBeChecked();
  await expect(toggle).toBeDisabled();
  await expect(zcode.getByRole('status')).toContainText(/正在/);
  await expect(row(page,'codex').getByRole('switch')).toBeDisabled();
  await expect.poll(()=>page.evaluate(()=>fixture.calls.toggle.length)).toBe(1);
  await page.evaluate(() => {fixture.holdToggle=false;fixture.releaseToggle();});
  await expect(toggle).toBeEnabled();
  await expect(toggle).toBeChecked();
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([{
    action:'toggle-client',provider:'zcode',enabled:true,
  }]);
  await page.locator('#refresh-clients').click();
  await expect.poll(()=>page.evaluate(()=>fixture.calls.scan)).toEqual([{action:'scan',setup:false,inventoryOnly:false}]);
  await expect(page.locator('#toast-message')).toContainText('扫描完成');
  await expect(page.locator('#client-scan-status')).toBeHidden();
  await page.evaluate(() => {fixture.clients.splice(0);fixture.pushClients();});
  await expect(page.locator('#client-overview')).toContainText('尚未发现客户端');
  await expect(page.locator('#client-overview [data-client-id]')).toHaveCount(0);
  await done();
});

test('idle home stays quiet but scanning, failures and desktop restrictions remain visible', async ({page,browserName}) => {
  const done=await openClients(page,browserName), scan=page.locator('#refresh-clients'), status=page.locator('#client-scan-status');
  await expect(status).toHaveAttribute('role','status');
  await expect(status).toBeHidden();
  await page.evaluate(() => {fixture.holdInventoryScan=true;fixture.inventoryError='扫描失败：无法读取测试目录。';});
  await scan.click();
  await expect(status).toBeVisible();
  await expect(status).toContainText('正在扫描');
  await expect(scan).toBeDisabled();
  await page.evaluate(() => {fixture.holdInventoryScan=false;fixture.releaseInventoryScan();});
  await expect(status).toBeVisible();
  await expect(status).toHaveText('扫描失败：无法读取测试目录。');
  await expect(scan).toBeEnabled();
  await page.evaluate(() => {
    fixture.inventoryError='';
    fixture.inventoryIssues=[{distribution:'Ubuntu · Lab',error:'客户端状态读取超时，请重试。'}];
  });
  await scan.click();
  await expect(status).toHaveText('Ubuntu · Lab：客户端状态读取超时，请重试。');
  await page.locator('[data-set-language="en"]').click();
  await expect(status).toHaveText('Ubuntu · Lab: Client status could not be read in time. Try refreshing again.');
  await page.locator('[data-set-language="zh"]').click();
  await expect(status).toHaveText('Ubuntu · Lab：客户端状态读取超时，请重试。');
  await page.evaluate(() => {fixture.inventoryIssues=[];fixture.windowsSession={state:'locked',interactive:false};});
  await scan.click();
  await expect(page.locator('#toast-message')).toContainText('扫描完成');
  await expect(status).toHaveText(/电脑已锁定.*解锁后重试/);
  await page.evaluate(() => {
    fixture.windowsSession={state:'unlocked',interactive:true};
    fixture.clients.splice(fixture.clients.findIndex(client=>client.id==='claude'),1);
    fixture.pushClients();
  });
  await expect(row(page,'claude')).toHaveCount(0);
  await expect(status).toBeHidden();
  await expect(status).toHaveText('');
  await done();
});

test('disabled clients keep settings and switches without initialization prompts', async ({page,browserName}) => {
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    for(const client of fixture.clients.filter(c=>['codex','claude','deepseek','zcode'].includes(c.id))){
      Object.assign(client,{enabled:false,running:false,connected:false,canInitializeDesktop:true,pipeSupported:true,
        setupStatus:client.id==='deepseek'?'restart-required':'needs-initialization',connectionState:'needs-initialization',reason:'需要初始化连接'});
    }
    fixture.pushClients();
  });
  for(const id of ['codex','claude','deepseek','zcode']){
    const client=row(page,id);
    await expect(client.getByRole('status')).toHaveText('未启用');
    await expect(client.getByRole('switch')).toBeEnabled();
    await expect(client.locator('.client-inline-actions')).toHaveCount(0);
  }
  await row(page,'codex').locator('[data-manage-client]').click();
  await expect(page.locator('#accounts-content .accounts-native-runtime')).toBeVisible();
  await expect(page.locator('#accounts-content .accounts-runtime-setup:visible')).toHaveCount(0);
  await expect(page.locator('#client-config-header')).not.toContainText('需要初始化连接');
  await page.locator('.client-config-back').click();
  await row(page,'claude').locator('[data-manage-client]').click();
  await expect(page.locator('[data-desktop-action="setup-claude"]')).toBeHidden();
  await expect(page.locator('[data-desktop-status="claude"]')).toHaveText('未启用');
  await page.locator('.client-config-back').click();
  await page.evaluate(()=>{
    fixture.clients.find(client=>client.id==='claude').enabled=true;
    fixture.pushClients();
  });
  await expect(row(page,'claude').getByRole('status')).toHaveText('尚未连接');
  await expect(row(page,'claude').getByRole('button',{name:'初始化连接',exact:true})).toBeVisible();
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  await done();
});

test('account setup, sign-in, recovery and update actions stay separated when wrapping',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    fixture.accountState={
      enrollment:{phase:'waiting',authUrl:'https://example.invalid/'},
      desktopUpdate:{state:'available',canRequest:true,currentBuild:1},
      desktopRuntime:{supported:true,configured:true,releaseSupported:true,preparation:{state:'waiting',taskStateUnavailable:true}},
    };
  });
  for(const id of ['codex','deepseek','claude']){
    await row(page,id).locator('[data-manage-client]').click();
    const root=page.locator(id==='codex'?'#accounts-content':'[data-client-config="'+id+'"]');
    await expect(root.locator('.accounts-management').first()).toBeVisible();
    await root.locator('details').evaluateAll(nodes=>nodes.forEach(node=>{node.open=true;}));
    const pages=id==='codex'?['.accounts-native-runtime','.accounts-management']:['.accounts-management'];
    for(const [width,language] of [[1100,'zh'],[820,'en']]){
      await page.setViewportSize({width,height:920});
      await page.locator('[data-set-language="'+language+'"]').click();
      const distances=await root.locator(pages.map(scope=>scope+' button:visible').join(',')).evaluateAll(nodes=>{
        const gaps=[];
        for(const button of nodes){
          const next=nodes.find(node=>node!==button&&node.parentElement===button.parentElement&&
            (button.compareDocumentPosition(node)&Node.DOCUMENT_POSITION_FOLLOWING));
          if(!next||button.closest('form,.accounts-card-footer'))continue;
          const a=button.getBoundingClientRect(),b=next.getBoundingClientRect();
          gaps.push({first:button.innerText,second:next.innerText,gap:Math.max(b.left-a.right,b.top-a.bottom)});
        }
        return gaps;
      });
      if(id==='claude'){
        const title=await bounds(root.locator('details.account-compact > summary').first());
        const refresh=await bounds(root.locator('.cli-access-panel > button').first());
        expect(refresh.y-title.bottom).toBeGreaterThanOrEqual(8);
      }else{
        expect(distances.length).toBeGreaterThanOrEqual(id==='codex'?7:1);
        for(const pair of distances)expect(pair.gap,pair.first+' / '+pair.second).toBeGreaterThanOrEqual(8);
      }
      if(id==='codex'&&language==='zh')await root.locator('.accounts-management').screenshot({path:info.outputPath('access-actions.png')});
    }
    await page.locator('.client-config-back').click();
    await page.locator('[data-set-language="zh"]').click();
  }
  await done();
});

test('gear and identity retain the local access header and the shared account controls', async ({page,browserName}) => {
  const done=await openClients(page,browserName), codex=row(page,'codex');
  const gear=codex.locator('[data-manage-client="codex"][data-manage-kind="settings"]');
  await expect(gear).toHaveClass(/\bghost-icon-btn\b/);
  await expect(gear).toHaveAccessibleName(/Codex/);
  await expect(gear).toHaveAttribute('title',/Codex/);
  const detail=page.locator('#accounts-content');
  await gear.press('Enter');
  await expect(page.locator('#clients-page')).toBeHidden();
  await expect(page.locator('#client-config-header h2')).toHaveText('Codex');
  await expect(page.locator('#client-config-header')).toContainText('手机接入');
  await expect(detail).toBeVisible();
  const heading=detail.locator('.accounts-name-heading').first();
  await expect(heading.locator('.accounts-credit')).toHaveText('Codex · Credits: 0');
  await expect(detail.locator('.accounts-usage')).not.toContainText('Credits:');
  expect(Math.abs((await bounds(heading.locator('.accounts-credit'))).y-(await bounds(heading.locator('h3'))).y)).toBeLessThan(10);
  await expect(detail.locator('.accounts-native-runtime').getByRole('button',{name:'重新准备连接',exact:true})).toBeVisible();
  await expect(page.locator('.client-config-back')).toBeVisible();
  expect(await detail.evaluate(node=>Boolean(node.closest('.ui-scope, .client-add-dialog')))).toBe(false);
  const styleCheck=await detail.evaluate(node=>{
    const input=node.querySelector('button,input,select'),sheet=[...document.styleSheets].find(sheet=>sheet.href?.endsWith('/features/clients/clients.css'));
    if(!sheet||!input)throw Error('Missing clients stylesheet or a legacy detail control');
    const css=()=>['color','backgroundColor','borderRadius','padding','fontSize','display'].map(key=>getComputedStyle(input)[key]);
    const before=css();sheet.disabled=true;const without=css();sheet.disabled=false;
    return {before,without};
  });
  expect(styleCheck.before).toEqual(styleCheck.without);
  await page.locator('.client-config-back').click();
  await expect(page.locator('#clients-page')).toBeVisible();
  await expect(page.locator('#client-config-header')).toBeHidden();
  await codex.getByText('Codex',{exact:true}).click();
  await expect(detail).toBeVisible();
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  await done();
});

test('Add Client is a two-step modal with draft-safe WSL and local config operations', async ({page,browserName}, info) => {
  const done=await openClients(page,browserName), open=page.locator('#add-client'), dialog=modal(page);
  await page.evaluate(() => {fixture.holdList=true;});
  await open.evaluate(button=>{button.click();button.click();button.click();});
  await expect.poll(()=>page.evaluate(()=>fixture.calls.profile.length)).toBe(1);
  await page.evaluate(() => {fixture.holdList=false;fixture.releaseList();});
  await expect(dialog).toHaveCount(1);
  await expect(dialog).toHaveClass(/\bui-dialog\b/);
  await expect(dialog).toHaveClass(/\bsquircle\b/);
  await expect(dialog.getByRole('heading')).toHaveText('添加客户端');
  await expect(dialog.getByRole('button',{name:/ZCode/})).toBeDisabled();
  await expect(dialog.getByRole('button',{name:/ZCode/})).toContainText(/默认接入|已添加/);
  await expect(dialog.getByRole('button',{name:/ZCode/})).toHaveAccessibleDescription(/默认接入/);
  await page.screenshot({path:info.outputPath('clients-add-pick.png')});
  await dialog.getByRole('button',{name:/Codex/}).click();
  await expect(dialog.locator('form')).toBeVisible();
  const local=dialog.locator('.ui-segment').getByRole('button',{name:'此电脑',exact:true});
  const wsl=dialog.locator('.ui-segment').getByRole('button',{name:'WSL',exact:true});
  const name=dialog.getByRole('textbox',{name:'客户端名称'});
  const localPath=dialog.getByRole('textbox',{name:'Codex 配置目录'});
  const linuxPath=dialog.getByRole('textbox',{name:'Linux 配置目录'});
  const distro=dialog.getByRole('textbox',{name:'WSL 发行版'}), user=dialog.getByRole('textbox',{name:'Linux 用户'});
  const scan=dialog.getByRole('button',{name:'扫描配置'});
  await expect(local).toHaveAttribute('aria-pressed','true');
  await expect(distro).toBeHidden();
  await name.fill('Local label');
  await dialog.getByRole('button',{name:'选择文件夹'}).click();
  await expect(localPath).toHaveValue('C:\\Fixture\\chosen');
  await localPath.fill('C:\\Fixture\\manual');
  await wsl.click();
  await expect(wsl).toHaveAttribute('aria-pressed','true');
  await expect(scan).toBeHidden();
  await distro.fill('Ubuntu-24.04');await user.fill('fixture-user');await linuxPath.fill('/home/fixture-user/.codex');
  await name.fill('WSL label');
  await local.click();
  await expect(localPath).toHaveValue('C:\\Fixture\\manual');
  await page.evaluate(() => {fixture.scanError=true;});
  await scan.click();
  await expect(dialog.getByRole('alert')).toContainText('模拟扫描失败');
  await expect(localPath).toHaveValue('C:\\Fixture\\manual');
  await page.evaluate(() => {fixture.scanError=false;});
  await scan.click();
  await dialog.locator('.client-config-candidates').getByRole('button',{name:'C:\\Fixture\\Tools · Lab',exact:true}).click();
  await expect(localPath).toHaveValue('C:\\Fixture\\Tools · Lab');
  await expect(name).toHaveValue('Codex Tools · Lab');
  await dialog.locator('.client-config-candidates').getByRole('button',{name:/candidate/i}).click();
  await expect(localPath).toHaveValue('C:\\Fixture\\candidate');
  await expect(name).toHaveValue('Candidate');
  await wsl.click();
  await expect(linuxPath).toHaveValue('/home/fixture-user/.codex');
  await expect(distro).toHaveValue('Ubuntu-24.04');
  await expect(user).toHaveValue('fixture-user');
  await expect(name).toHaveValue('WSL label');
  await page.screenshot({path:info.outputPath('clients-add-wsl.png')});

  const save=dialog.getByRole('button',{name:'保存配置'});
  await page.evaluate(() => {fixture.holdSave=true;fixture.saveError=true;});
  await save.click();
  await expect(save).toBeDisabled();
  await dialog.locator('form').evaluate(form=>form.dispatchEvent(new Event('submit',{bubbles:true,cancelable:true})));
  await expect.poll(()=>page.evaluate(()=>fixture.calls.profile.filter(request=>request.operation==='save').length)).toBe(1);
  await page.evaluate(() => {fixture.releaseSave();});
  await expect(dialog.getByRole('alert')).toContainText('模拟保存失败');
  await expect(linuxPath).toHaveValue('/home/fixture-user/.codex');
  await expect(save).toBeEnabled();
  await page.evaluate(() => {fixture.holdSave=false;fixture.saveError=false;});
  await save.click();
  await expect(dialog).toHaveCount(0);
  const saved=row(page,savedWslId), detail=page.locator('[data-client-config="'+savedWslId+'"]');
  await expect(saved.locator('strong')).toHaveText('Codex：WSL label');
  await expect(saved.locator('.ui-badge')).toHaveText('WSL');
  await expect(saved.getByRole('switch')).toBeChecked();
  await expect(saved.getByRole('status')).toContainText('WSL 已启动，待连接');
  await expect(detail).toBeHidden();
  expect(await page.evaluate(id=>fixture.calls.cli.filter(call=>call.entry===id),savedWslId)).toEqual([]);
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  await saved.locator('[data-manage-kind="settings"]').click();
  await expect(detail).toBeVisible();
  const profile=await page.evaluate(()=>fixture.calls.profile);
  const payload={action:'client-profiles',operation:'save',family:'codex',kind:'wsl-cli',distribution:'Ubuntu-24.04',user:'fixture-user',home:'/home/fixture-user/.codex',label:'WSL label'};
  expect(profile.filter(request=>request.operation==='save')).toEqual([payload,payload]);
  expect(profile.filter(request=>request.operation==='scan')).toEqual([
    {action:'client-profiles',operation:'scan',family:'codex',kind:'codex-local'},
    {action:'client-profiles',operation:'scan',family:'codex',kind:'codex-local'},
  ]);
  expect(await page.evaluate(()=>fixture.calls.choose)).toEqual(['folder']);
  await done();
});

test('Add Client application path, translated controls and light/dark themes use the real shell', async ({page,browserName}, info) => {
  const done=await openClients(page,browserName), open=page.locator('#add-client'), dialog=modal(page);
  await page.evaluate(() => {
    fixture.clients.find(client=>client.id==='claude').reason='客户端状态读取超时，请重试。';
    fixture.capabilities.find(type=>type.family==='zcode').reason='请先停用 ZCode 手机接入，再重新选择客户端应用';
    // A middle dot in an actual profile name is user data, not an interface separator.
    fixture.clients.find(client=>client.kind==='wsl-cli').name='Lab · Ubuntu';
    fixture.pushClients();
  });
  await page.locator('[data-set-language="en"]').click();
  await expect(page.locator('#clients-page .ui-small-title')).toHaveText(/Local clients/i);
  await expect(row(page,'claude').getByRole('status')).toHaveText('Connection failed: Client status could not be read in time. Try refreshing again.');
  await expect(row(page,wslId).locator('strong')).toHaveText('Lab · Ubuntu');
  const quota=row(page,'codex').locator('.row-quota-pill');
  await expect(quota).toHaveAccessibleName(/^View remaining quota.*82%.*64%$/);
  await expect(quota).not.toHaveAccessibleName(/·/);
  const wallet=row(page,'deepseek').locator('.client-balance');
  await expect(wallet).toHaveAccessibleName(/Account balance.*USD 8\.25.*View remaining quota/);
  await expect(wallet).not.toHaveAccessibleName(/·/);
  await expect(open).toContainText(/Add client/i);
  await page.locator('[data-set-theme="system"]').click();
  await expect(page.locator('[data-set-theme="system"]')).toHaveAttribute('aria-pressed','true');
  await page.emulateMedia({colorScheme:'dark'});
  await page.locator('[data-set-theme="dark"]').click();
  await expect(page.locator('[data-set-theme="dark"]')).toHaveAttribute('aria-pressed','true');
  await open.click();
  const zcodeOption=dialog.getByRole('button',{name:'ZCode',exact:true});
  await expect(zcodeOption).toBeDisabled();
  await expect(zcodeOption).toHaveAccessibleDescription(/disable ZCode.*access/i);
  await expect(zcodeOption).not.toContainText(/already added/i);
  await dialog.getByRole('button',{name:/Antigravity/}).click();
  await expect(dialog.locator('input')).toHaveCount(1);
  await expect(dialog.locator('.ui-segment')).toHaveCount(0);
  await expect(dialog.getByRole('textbox',{name:/application path/i})).toBeVisible();
  await expect(dialog.getByRole('button',{name:/scan configuration/i})).toBeHidden();
  await dialog.getByRole('button',{name:/choose application/i}).click();
  await expect(dialog.getByRole('textbox')).toHaveValue('/fixture/Antigravity.app');
  const dark=await dialog.evaluate(el=>getComputedStyle(el).backgroundColor);
  await page.screenshot({path:info.outputPath('clients-add-en-dark.png')});
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>fixture.calls.profile.filter(request=>request.operation==='save'))).toEqual([]);
  await page.locator('[data-set-theme="light"]').click();
  await expect(page.locator('[data-set-theme="light"]')).toHaveAttribute('aria-pressed','true');
  await page.emulateMedia({colorScheme:'light'});
  await open.click();
  expect(await dialog.evaluate(el=>getComputedStyle(el).backgroundColor)).not.toBe(dark);
  await dialog.getByRole('button',{name:'Codex',exact:true}).click();
  await expect(dialog.getByRole('button',{name:'Choose folder',exact:true})).toBeVisible();
  await dialog.getByRole('button',{name:'Back',exact:true}).click();
  await expect(dialog.getByRole('button',{name:'Codex',exact:true})).toBeFocused();
  await expect(dialog.getByRole('button',{name:/cancel/i})).toBeVisible();
  await dialog.getByRole('button',{name:/cancel/i}).click();
  await expect(dialog).toHaveCount(0);
  await done();
});

test('inventory refresh updates only changed rows without losing focus', async ({page,browserName})=>{
  const done=await openClients(page,browserName),codex=row(page,'codex'),gear=codex.locator('[data-manage-kind="settings"]');
  const wallet=row(page,'deepseek').locator('[data-client-account] button');
  await expect(wallet).toHaveText('USD 8.25');
  await expect(codex.locator('.row-quota-pill')).toContainText('64%');
  await page.evaluate(()=>{
    const root=document.getElementById('clients-page'),changed=new Set();
    new MutationObserver(records=>{
      for(const record of records)changed.add(record.target.closest?.('[data-client-id]')?.dataset.clientId||'page');
    }).observe(root,{subtree:true,childList:true,attributes:true,characterData:true});
    fixture.inventoryChanges=()=>[...changed];
  });
  await wallet.focus();
  // An unchanged list has no DOM signal. Await the same read used by client events.
  expect(await page.evaluate(async()=>{
    const previous=fixture.calls.inventory;
    await desktopConnections.readVisibleClients(true);
    return fixture.calls.inventory-previous;
  })).toBe(1);
  await expect(wallet).toBeFocused();
  expect(await page.evaluate(()=>fixture.inventoryChanges())).toEqual([]);
  await gear.focus();
  await page.evaluate(()=>{
    Object.assign(fixture.clients.find(row=>row.id==='claude'),{connected:true,setupStatus:'ready',connectionState:'connected',reason:''});
    fixture.pushClients();
  });
  await expect(row(page,'claude').getByRole('status')).toHaveText('已连接');
  expect(await page.evaluate(()=>fixture.inventoryChanges())).toEqual(['claude']);
  await expect(gear).toBeFocused();

  await page.evaluate(()=>{
    const moved=fixture.clients.shift();
    fixture.clients.splice(1,1,{id:'antigravity',name:'Antigravity',installed:true,enabled:false});
    fixture.clients.push(moved);
    fixture.pushClients();
  });
  await expect(row(page,'claude')).toHaveCount(0);await expect(row(page,'antigravity')).toBeVisible();
  await expect(gear).toBeFocused();
  expect(await page.locator('#client-overview li').last().getAttribute('data-client-id')).toBe('codex');
  await done();
});
