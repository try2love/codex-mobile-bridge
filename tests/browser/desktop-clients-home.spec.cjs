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

async function openClients(page, browserName, cliOnly=false) {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => {
    if (message.type() === 'error' && !(browserName === 'webkit' && message.text().startsWith('Refused to apply a stylesheet'))) errors.push(message.text());
  });
  await page.emulateMedia({colorScheme:'light', reducedMotion:'reduce'});
  await page.addInitScript(({wslId,savedWslId,cliOnly}) => {
    document.addEventListener('securitypolicyviolation', event => fixture.csp.push(event.sample));
    const baseClient = {installed:true, configured:true, enabled:true, connected:true, running:true};
    const clients = [
      {...baseClient,id:'codex',name:'Codex',cliAvailable:true,canInitializeDesktop:true},
      {...baseClient,id:'deepseek',name:'DeepSeek'},
      {...baseClient,id:'claude',name:'Claude',connected:false,setupStatus:'failed',connectionState:'error',
        reason:'连接回执没有完成，原会话未被修改。请在电脑上检查用户桌面，然后再试。'},
      {...baseClient,id:'zcode',name:'ZCode',enabled:false,connected:false,running:false,capabilities:{accounts:true}},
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
    const calls = {providers:[],inventory:0, profile:[], choose:[], toggle:[], scan:[], accounts:[], cli:[], theme:[], language:[]};
    const wallet = {id:'wallet',kind:'api',name:'Fixture wallet',usage:{balance:{wallets:[{currency:'USD',remaining:'8.25000000'}]}}};
    let publish, theme = 'system';
    const inventory = () => ({clients:structuredClone(clients),applicationPathsSupported:!!fixture.applications,gatewayRunning:snapshot.runtime.running,inventoryAvailable:true,
      ...(fixture.windowsSession?{windowsSession:fixture.windowsSession}:{})});
    const deferred = kind => new Promise(resolve => { fixture['release'+kind] = resolve; });
    window.fixture = {snapshot,clients,account,calls,capabilities,csp:[],opened:[],
      publish: () => publish({snapshot:structuredClone(snapshot)}),
      pushClients: () => publish({clients:true}),
    };
    window.bridgeDesktop = {
      desktopServiceMode:cliOnly?'cli-only':undefined,
      platform:'win32',
      open:async url=>fixture.opened.push(url),
      onEvents: callback => { publish = callback; return () => {}; },
      snapshot:async () => structuredClone(snapshot),
      language:async () => 'zh-CN',
      setLanguage:async language => { calls.language.push(language); return language; },
      appearance:async value => { if(value){theme=value;calls.theme.push(value);}return {theme}; },
      accounts:async request => {
        calls.accounts.push(request);
        if(request.action==='quotaContinuation')return {enabled:false,tasks:[]};
        if(request.action==='geminiReset')return fixture.resetAnnouncement||{enabled:false};
        return {activeId:account.id,current:{name:account.name,kind:account.kind,status:'ready'},loginAccount:structuredClone(account),
          accounts:[structuredClone(account)],desktopRuntime:{supported:true,configured:true},canManageDesktop:true,...fixture.accountState};
      },
      account:async () => structuredClone(account.details.usage),
      cliAccess:async request => {
        calls.cli.push(request);
        if(request.operation==='environments')return {environments:fixture.environments||[]};
        if(request.operation==='list')return {entry:request.entry,provider:request.provider,available:true,
          identity:'fixture',target:{distribution:'Ubuntu',user:'fixture',configDir:'/home/fixture/.codex'},
          accounts:[],capabilities:{save:true},...fixture.wslState};
        return {claude:{accounts:[]}};
      },
      choose:async kind => { calls.choose.push(kind); return kind==='file'?'/fixture/Antigravity.app':'C:\\Fixture\\chosen'; },
      devices:async () => ({sessions:[],policy:{}}),
      harness:async () => ({state:'stopped',config:{home:'',executable:'',workspace:''},logs:[]}),
      cloudStatus:async () => ({profiles:[]}),
      readCredentials:async () => ({}),
      transferSettings:async () => ({clickDownloadMiB:60}),
      desktopSessions:async request => {
        if(request.action==='status')return {backends:{}};
        if(request.action==='list'||request.action==='clients'){calls.inventory++;return inventory();}
        if(request.action==='accounts')calls.providers.push(structuredClone(request));
        if(request.action==='accounts'&&request.operation?.startsWith('login-')){
          const {provider,operation,id,name}=request;
          const logins=fixture.logins??={};
          if(operation==='login-start')return logins[provider]={phase:'waiting',id:provider+'-1',name,
            loginMethod:request.loginMethod||provider,canOpen:provider==='deepseek'||provider==='zcode'};
          if(operation==='login-open')return {opened:true};
          if(operation==='login-cancel')return logins[provider]={phase:'cancelled',id};
          if(operation==='login-desktop')return {...logins[provider],desktopApplied:true};
          if(operation==='login-apply')Object.assign(logins[provider].accounts.find(a=>a.id===id),{inUse:true,canRefresh:false});
          if(operation==='login-remove')logins[provider].accounts=logins[provider].accounts.filter(a=>a.id!==id);
          return logins[provider]||{};
        }
        if(request.action==='accounts'&&fixture.providerState?.[request.provider])return fixture.providerState[request.provider];
        if(request.action==='accounts')return request.provider==='deepseek'?{accounts:[wallet],activeIds:[wallet.id],capabilities:{quota:true}}:{accounts:[],activeIds:[],capabilities:{quota:false}};
        if(request.action==='scan'){
          calls.scan.push(request);
          if(fixture.holdInventoryScan)await deferred('InventoryScan');
          if(fixture.inventoryError)throw Error(fixture.inventoryError);
          return {...inventory(),errors:fixture.inventoryIssues||[]};
        }
        if(request.action==='zcode-official-state')return {configured:true,connected:false,link:''};
        if(request.action==='update-client-component'){
          calls.update=structuredClone(request);
          clients[0].componentUpdate.automatic=request.automatic;
          return inventory();
        }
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
          if(request.operation==='applications')return {applications:structuredClone(fixture.applications)};
          if(request.operation==='set-application'){
            if(fixture.running)throw Error('原程序仍在运行，请在正常退出后再更换程序路径');
            if(cliOnly)fixture.applications[0].application=request.application;
            return {saved:true};
          }
          if(request.operation==='scan-codex'){
            fixture.applications[0].application='';
            return {saved:true};
          }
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
    if(cliOnly){
      snapshot.runtime.running=false;
      for(const client of clients.slice(0,4))Object.assign(client,{kind:'desktop',enabled:false,connected:false,running:false});
      fixture.accountState={readOnlySnapshot:true,canManageDesktop:false};
      fixture.applications=[{family:'codex',surface:'',application:'',detected:'C:/Auto/Codex.exe'}];
    }
  }, {wslId,savedWslId,cliOnly});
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

test('application paths stay local, respect previous versions and retain the draft after a conflict',async({page,browserName},info)=>{
  const done=await openClients(page,browserName),open=page.locator('#client-applications'),dialog=modal(page);
  await expect(open).toBeHidden();
  await page.evaluate(()=>{
    fixture.applications=[
      {family:'codex',surface:'',name:'Codex',application:'',detected:'C:\\Programs\\Codex\\ChatGPT.exe'},
      {family:'claude',surface:'',name:'Claude Desktop',application:'F:\\Old\\Claude.exe',detected:'',missing:true},
      {family:'antigravity',surface:'ide',name:'Antigravity IDE',application:'',detected:''},
    ];
    fixture.pushClients();
  });
  await expect(open).toBeVisible();
  expect(await open.evaluate(async button=>{
    let changes=0;
    const observer=new MutationObserver(records=>{changes+=records.length;});
    observer.observe(button,{attributes:true});
    await desktopConnections.readVisibleClients(true);
    observer.disconnect();
    return changes;
  })).toBe(0);
  await info.attach('application-toolbar',{contentType:'image/png',body:await page.locator('#clients-page .ui-small-title-row').first().screenshot()});
  await open.click();
  const client=dialog.getByRole('combobox'),field=dialog.getByLabel('应用程序路径'),save=dialog.getByRole('button',{name:'保存'});
  await expect(field).toHaveValue('C:\\Programs\\Codex\\ChatGPT.exe');
  await expect(save).toBeDisabled();
  await dialog.getByRole('button',{name:'手动指定'}).click();
  await dialog.getByRole('button',{name:'选择应用程序'}).click();
  await expect(field).toHaveValue('/fixture/Antigravity.app');
  await expect.poll(()=>page.evaluate(()=>fixture.calls.choose)).toEqual(['file']);
  await client.selectOption({label:'Claude Desktop'});
  await expect(dialog.getByRole('alert')).toContainText('原路径已不可用');
  await field.fill('F:\\客户端\\Claude\\Claude.exe');
  await info.attach('application-dialog',{contentType:'image/png',body:await dialog.screenshot()});
  await page.evaluate(()=>fixture.running=true);
  await save.click();await expect(dialog.getByRole('alert')).toContainText('原程序仍在运行');
  await expect(field).toHaveValue('F:\\客户端\\Claude\\Claude.exe');
  await page.evaluate(()=>fixture.running=false);
  await save.click();await expect(dialog).toHaveCount(0);
  const message={action:'client-profiles',operation:'set-application',family:'claude',surface:'',
    application:'F:\\客户端\\Claude\\Claude.exe',previous:'F:\\Old\\Claude.exe'};
  expect(await page.evaluate(()=>fixture.calls.profile.at(-1))).toEqual(message);
  await open.click();await client.selectOption({label:'Claude Desktop'});
  await dialog.getByRole('button',{name:'自动识别'}).click();await save.click();
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>fixture.calls.profile.at(-1))).toEqual({...message,application:null});
  await page.setViewportSize({width:390,height:844});
  await open.click();await client.selectOption({label:'Antigravity IDE'});
  await dialog.getByRole('button',{name:'手动指定'}).click();
  await field.fill('D:\\Antigravity\\Antigravity IDE.exe');
  expect(await dialog.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  await info.attach('application-compact',{contentType:'image/png',body:await page.screenshot()});
  await save.click();await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>fixture.calls.profile.at(-1))).toEqual({...message,family:'antigravity',
    surface:'ide',application:'D:\\Antigravity\\Antigravity IDE.exe',previous:''});
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  await done();
});

test('Windows local Codex program pane checks the displayed pin without issuing an account write',async({page,browserName})=>{
  const done=await openClients(page,browserName,true);
  await row(page,'codex').locator('[data-manage-client]').click();
  const tab=key=>page.locator('[data-client-tab="'+key+'"]').click();
  expect(await page.evaluate(()=>fixture.calls.profile)).toEqual([]);
  await tab('program');
  const input=page.getByLabel('桌面程序路径',{exact:true});
  const save=page.getByRole('button',{name:'保存程序路径',exact:true});
  await expect(input).toHaveValue('C:/Auto/Codex.exe');
  await input.fill('D:/Manual/Codex.exe');
  await tab('quota');await tab('program');
  await expect(input).toHaveValue('D:/Manual/Codex.exe');
  await page.evaluate(()=>fixture.running=true);
  await save.click();await expect(save).toBeEnabled();
  await expect(input).toHaveValue('D:/Manual/Codex.exe');
  await page.evaluate(()=>fixture.running=false);
  await save.click();await expect(input).toBeEnabled();await expect(save).toBeDisabled();
  await page.getByRole('button',{name:'扫描桌面程序',exact:true}).click();
  await expect(input).toHaveValue('C:/Auto/Codex.exe');
  const calls=await page.evaluate(()=>fixture.calls);
  const write={action:'client-profiles',operation:'set-application',family:'codex',surface:'',previous:'',application:'D:/Manual/Codex.exe'};
  expect(calls.profile.filter(row=>row.operation!=='applications')).toEqual([write,write,
    {action:'client-profiles',operation:'scan-codex',previous:write.application}]);
  expect(calls.accounts.some(row=>['scanDesktop','configure'].includes(row.action))).toBe(false);
  expect(calls.toggle).toEqual([]);
  await page.locator('.client-config-back').click();
  await row(page,'deepseek').locator('[data-manage-client]').click();
  await expect(page.locator('[data-client-tab="manual"]')).toBeVisible();
  await done();
});

test('a pending connector offers an idle policy independently of the desktop switch',async({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    fixture.clients[0].componentUpdate={state:'waiting',automatic:true,target:'old',canForce:true};
    fixture.pushClients();
  });
  const client=row(page,'codex');
  await expect(client).toContainText('空闲后自动重启');
  expect(await client.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  await info.attach('pending-connector',{contentType:'image/png',body:await client.screenshot()});
  await client.getByRole('button',{name:'更新接入组件',exact:true}).click();
  await page.getByRole('button',{name:'改为下次启动时更新'}).click();
  await expect(client).toContainText('下次启动时生效');
  expect(await page.evaluate(()=>fixture.calls.update)).toEqual(
    {action:'update-client-component',provider:'codex',target:'old',automatic:false});
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  await done();
});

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

for(const width of [1280,760])test('Tauri local Codex initializes with the original confirmation while Gateway stays stopped at '+width,async({page,browserName})=>{
  await page.setViewportSize({width,height:900});
  const done=await openClients(page,browserName,true);
  await page.evaluate(()=>{
    fixture.snapshot.runtime.running=false;
    Object.assign(fixture.clients.find(client=>client.id==='codex'),{
      localDesktop:true,enabled:false,configured:false,selectable:true,connected:false,running:false,
      canQuitDesktop:false,canInitializeDesktop:true,setupStatus:'needs-initialization',connectionState:'needs-initialization',
    });
    fixture.pushClients();
  });
  const codex=row(page,'codex');
  await expect(codex.getByRole('switch')).toBeEnabled();
  await codex.getByRole('switch').click();
  const confirmation=page.locator('dialog.client-disable-dialog[open]');
  await expect(confirmation).toContainText('初始化连接');
  await confirmation.getByRole('button',{name:'取消',exact:true}).click();
  expect(await page.evaluate(()=>fixture.calls.accounts.filter(request=>request.action==='initializeDesktopRuntime'))).toEqual([]);
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  await codex.getByRole('button',{name:'初始化连接',exact:true}).click();
  await confirmation.getByRole('button',{name:'开始初始化',exact:true}).click();
  await expect.poll(()=>page.evaluate(()=>fixture.calls.accounts.filter(request=>request.action==='initializeDesktopRuntime').length)).toBe(1);
  const [request]=await page.evaluate(()=>fixture.calls.accounts.filter(request=>request.action==='initializeDesktopRuntime'));
  expect(request).toMatchObject({action:'initializeDesktopRuntime',confirmed:true,tasksConfirmed:true});
  expect(request.requestId).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  expect(Object.keys(request).sort()).toEqual(['action','confirmed','requestId','tasksConfirmed']);
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  expect(await page.evaluate(()=>fixture.snapshot.runtime.running)).toBe(false);
  await done();
});

for(const width of [1280,760])test('Tauri running Codex initialization preserves its bound quit confirmation at '+width,async({page,browserName})=>{
  await page.setViewportSize({width,height:900});
  const done=await openClients(page,browserName,true);
  await page.evaluate(()=>{
    Object.assign(fixture.clients.find(client=>client.id==='codex'),{localDesktop:true,enabled:false,configured:false,selectable:true,connected:false,running:null,canQuitDesktop:false,canInitializeDesktop:true,setupStatus:'needs-initialization',connectionState:'needs-initialization'});
    const accounts=window.bridgeDesktop.accounts;
    window.bridgeDesktop.accounts=async request=>{
      const result=await accounts(request);
      if(request.action==='initializeDesktopRuntime'&&!request.quitConfirmation){
        result.desktopRuntime={supported:true,localDesktop:true,canManage:true,initializationSupported:true,initializationConfirmation:{token:'22222222-2222-4222-8222-222222222222',requestId:request.requestId,reason:'当前 App 全部任务无法核验，请检查并保存工作，再确认正常退出。'}};
      }
      return result;
    };
    fixture.pushClients();
  });
  const codex=row(page,'codex');
  const start=async()=>{
    await codex.getByRole('button',{name:'初始化连接',exact:true}).click();
    await page.locator('dialog.client-disable-dialog[open]').getByRole('button',{name:'开始初始化',exact:true}).click();
  };
  page.once('dialog',async dialog=>{expect(dialog.message()).toContain('全部任务无法核验');await dialog.dismiss();});
  await start();
  await expect.poll(()=>page.evaluate(()=>fixture.calls.accounts.filter(r=>r.action==='initializeDesktopRuntime').length)).toBe(1);
  await expect(codex.getByRole('button',{name:'初始化连接',exact:true})).toBeEnabled();
  expect(await page.evaluate(()=>fixture.calls.accounts.filter(r=>r.action==='cancelDesktopRuntimeInitialization').length)).toBe(1);
  page.once('dialog',async dialog=>{expect(dialog.message()).toContain('全部任务无法核验');await dialog.accept();});
  await start();
  await expect.poll(()=>page.evaluate(()=>fixture.calls.accounts.filter(r=>r.action==='initializeDesktopRuntime').length)).toBe(3);
  const requests=await page.evaluate(()=>fixture.calls.accounts.filter(r=>r.action==='initializeDesktopRuntime'));
  expect(requests[2]).toEqual({...requests[1],acknowledgeUnavailable:true,quitConfirmation:'22222222-2222-4222-8222-222222222222'});
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  expect(await page.evaluate(()=>fixture.snapshot.runtime.running)).toBe(false);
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
  await page.locator('[data-client-tab="connection"]').click();
  await expect(page.locator('#accounts-content .accounts-native-runtime')).toBeVisible();
  await expect(page.locator('#accounts-content .accounts-runtime-setup:visible')).toHaveCount(0);
  await expect(page.locator('#client-config-header')).not.toContainText('需要初始化连接');
  await page.locator('.client-config-back').click();
  await row(page,'claude').locator('[data-manage-client]').click();
  await page.locator('[data-client-tab="connection"]').click();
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


test('desktop Codex file import shows a scoped preview and requires explicit confirmation',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    const original=window.bridgeDesktop.accounts;
    window.bridgeDesktop.accounts=async request=>{
      if(request.action==='chooseAuthFile')fixture.accountState={discovery:{source:'auth.json',loginFile:true,candidates:[
        {id:'candidate',kind:'chatgpt',name:'Review login',email:'demo@example.com',canImport:true}
      ]}};
      return original(request);
    };
  });
  await row(page,'codex').locator('[data-manage-client]').click();
  await page.locator('[data-client-add]').click();
  const box=page.locator('#accounts-content .enroll-panel');
  await box.locator('[data-enroll=native]').click();
  const choose=box.getByRole('button',{name:'选择 auth.json'});
  await choose.click();
  await expect(box.getByRole('heading',{name:'Review login'})).toBeVisible();
  await expect(box.getByRole('button',{name:'保存配置'})).toBeHidden();
  const requests=()=>page.evaluate(()=>fixture.calls.accounts.filter(r=>!['list','details','quotaContinuation'].includes(r.action)));
  expect(await requests()).toEqual([{entry:'desktop',action:'chooseAuthFile'}]);
  await box.locator('.enroll-path input').fill('/fixture/other');
  await expect(box.getByRole('heading',{name:'Review login'})).toBeHidden();
  await choose.click();
  await page.screenshot({path:info.outputPath('official-import.png')});
  await box.getByRole('button',{name:'导入账号'}).click();
  expect((await requests()).at(-1)).toEqual({entry:'desktop',action:'import',candidateId:'candidate'});
  await expect(box).toBeHidden();
  await done();
});

test('desktop Claude CLI browser sign-in can be cancelled and saves a separate inactive profile',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    const original=window.bridgeDesktop.cliAccess;
    let login={},attempt=0;
    window.bridgeDesktop.cliAccess=async request=>{
      const result=await original(structuredClone(request));
      if(request.action==='login')return login={name:request.name,id:'login-'+(++attempt),phase:'starting'};
      if(request.action==='cancelLogin')return login={...login,phase:'cancelled'};
      if(request.action==='loginStatus')return login={...login,phase:attempt===1?'waiting':'complete'};
      if(request.action==='list')return {...result,claudeLogin:login,claude:{accounts:login.phase==='complete'?
        [{kind:'native',name:login.name,id:login.id,active:false}]:[]}};
      return result;
    };
  });
  await row(page,'claude').locator('[data-manage-client]').click();
  await page.locator('[data-client-tab=cli]').click();
  const root=page.locator('#cli-access-claude-content'),box=root.locator('.enroll-panel');
  await page.locator('[data-client-add]').click();
  await expect(box.locator('[data-enroll]')).toHaveText(['官方账号','API 配置','从本机导入','导入配置']);
  const launch=box.getByRole('button',{name:'登录新账号'});
  const name=box.locator('.enroll-claude-login input');
  await name.fill('Work 1');
  await launch.click();
  await expect(name).toBeDisabled();
  await box.locator('summary').click();
  await page.locator('[data-client-add]').click();
  await expect(launch).toBeHidden();
  await box.getByRole('button',{name:'取消登录'}).click();
  await expect(box.getByText('登录已取消')).toBeVisible();
  await box.locator('[data-method=console]').click();
  await expect(box.getByText(/API 用量计费/)).toBeVisible();
  await box.locator('[data-method=sso]').click();
  await name.fill('Work 2');
  await launch.click();
  await page.screenshot({path:info.outputPath('claude-browser.png')});
  await expect(box.getByText('账号已保存，可在列表中切换。')).toBeVisible({timeout:7000});
  await expect(root.getByText('Work 2',{exact:true})).toBeVisible();
  const calls=await page.evaluate(()=>fixture.calls.cli.filter(r=>r.provider==='claude'&&!['loginStatus','wslAccounts'].includes(r.action)));
  expect(calls).toEqual([{provider:'claude',action:'login',name:'Work 1',loginMethod:'browser'},{provider:'claude',action:'cancelLogin',id:'login-1'},
    {provider:'claude',action:'login',name:'Work 2',loginMethod:'sso'}]);
  await done();
});

test('desktop enrollment discards a previous profile draft and ignores late selection results',async ({page,browserName})=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    const original=window.bridgeDesktop.accounts;
    window.bridgeDesktop.accounts=async request=>{
      if(request.action==='chooseAuthFile'){
        await new Promise(resolve=>{fixture.resolveChoice=resolve;});
        return {...await original(request),discovery:{loginFile:true,source:'auth.json',candidates:[
          {id:'old',kind:'chatgpt',name:'Previous login',canImport:true}]}};
      }
      return original(request);
    };
  });
  const open=async()=>{
    await row(page,'codex').locator('[data-manage-client]').click();
    await page.locator('[data-client-add]').click();
  };
  await open();
  const box=page.locator('#accounts-content .enroll-panel');
  await box.locator('[data-enroll=api]').click();
  await box.locator('[data-preset=openai]').click();
  await box.locator('input[type=password]').fill('fixture-secret');
  await box.locator('[data-enroll=native]').click();
  await box.getByRole('button',{name:'选择 auth.json'}).click();
  await page.waitForFunction(()=>!!fixture.resolveChoice);
  await page.evaluate(()=>{fixture.snapshot.dataDir='/fixture-new';fixture.publish();});
  await expect(box).toBeHidden();
  await page.evaluate(()=>fixture.resolveChoice());
  await open();
  await box.locator('[data-enroll=native]').click();
  await expect(box).not.toContainText('Previous login');
  await box.locator('[data-enroll=api]').click();
  await expect(box.locator('input[type=password]')).toHaveValue('');
  await expect(box.locator('form input').nth(1)).toHaveValue('');
  expect(await page.evaluate(()=>fixture.calls.accounts.filter(v=>['switch','login','import','addApi'].includes(v.action)))).toEqual([]);
  await done();
});

for(const kind of ['api','chatgpt'])test('desktop saves the unsaved Codex '+kind+' from its current row',async ({page,browserName})=>{
  const done=await openClients(page,browserName);
  await page.evaluate(kind=>{
    const original=window.bridgeDesktop.accounts;
    const current={name:'Unsaved',status:'ready',kind,id:null};
    const state=fixture.accountState={current,managementRevision:'shown',externalChange:false,activeId:null,loginAccount:null};
    window.bridgeDesktop.accounts=async request=>{
      if(request.action==='scanCurrent')state.discovery={candidates:[
        {kind,name:'Unsaved',id:'candidate',canImport:true,baseUrl:'https://example.invalid/v1',model:'m'}]};
      if(request.action==='import'){
        state.current={...current,id:'saved'};state.activeId='saved';state.accounts=[state.current];
      }
      return original(request);
    };
  },kind);
  await row(page,'codex').locator('[data-manage-client]').click();
  const current=page.locator('#accounts-content .accounts-current');
  const button=current.getByRole('button',{name:'保存当前接入'});
  await expect(current).toContainText('未保存到列表');
  const actions=()=>page.evaluate(()=>fixture.calls.accounts.filter(r=>!['list','details','quotaContinuation'].includes(r.action)));
  expect(await actions()).toEqual([]);
  await button.click();
  if(kind==='api'){
    const form=page.locator('#accounts-content .enroll-panel form:visible');
    await expect(form.locator('input[type=password]')).toHaveValue('');
    await expect(form.locator('input[type=password]')).toBeDisabled();
    await form.getByRole('button',{name:'保存配置'}).click();
  }
  await expect(button).toBeHidden();
  await expect(current).not.toContainText('未保存到列表');
  const calls=await actions();
  expect(calls.map(r=>r.action)).toEqual(['scanCurrent','import']);
  expect(calls[0]).toMatchObject({kind,revision:'shown',entry:'desktop'});
  expect(calls[1].candidateId).toBe('candidate');
  await done();
});

test('desktop saves a separate official login without switching the active Codex API',async ({page,browserName})=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    const original=window.bridgeDesktop.accounts;
    const api={name:'My API',status:'ready',kind:'api',id:'api',baseUrl:'https://example.invalid',model:'m'};
    const login={name:'Personal',kind:'chatgpt',id:'current-login',transient:true,accountKey:'login'};
    const state=fixture.accountState={current:api,activeId:api.id,accounts:[api],loginAccount:login,managementRevision:'shown'};
    window.bridgeDesktop.accounts=async request=>{
      if(request.action==='scanCurrent')state.discovery={candidates:[{...login,id:'candidate',canImport:true}]};
      if(request.action==='import')state.loginAccount={...login,id:'official',transient:false};
      return original(request);
    };
  });
  await row(page,'codex').locator('[data-manage-client]').click();
  const panel=page.locator('#accounts-content');
  const button=panel.getByRole('button',{name:'保存当前账号',exact:true});
  await expect(panel.getByRole('button',{name:'保存当前接入'})).toBeHidden();
  await button.click();
  await expect(button).toBeHidden();
  await expect(panel.locator('.accounts-current')).toContainText('My API');
  const calls=await page.evaluate(()=>fixture.calls.accounts.filter(r=>['switch','scanCurrent','import'].includes(r.action)));
  expect(calls.map(r=>r.action)).toEqual(['scanCurrent','import']);
  expect(calls[0]).toMatchObject({kind:'chatgpt',accountKey:'login'});
  await done();
});

test('desktop Codex enrollment keeps device codes private and sends no implicit model or login requests',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    const original=window.bridgeDesktop.accounts;
    window.bridgeDesktop.accounts=async request=>{
      if(request.action==='login')fixture.accountState={enrollment:{phase:'waiting',id:'fixture',loginMethod:request.loginMethod,
        userCode:'DEMO-1234',authUrl:'https://auth.openai.com/codex/device'}};
      if(request.action==='cancelLogin')fixture.accountState={enrollment:{phase:'failed',cancelled:true}};
      return original(request);
    };
  });
  await row(page,'codex').locator('[data-manage-client]').click();
  await page.locator('[data-client-add]').click();
  const box=page.locator('#accounts-content .enroll-panel');
  await expect(box.locator('[data-enroll]')).toHaveText(['官方账号','API 配置','本机配置','导入配置']);
  await box.getByRole('button',{name:'设备码登录'}).click();
  await expect(box.locator('button[type=submit]:visible')).toHaveText('获取设备码',{timeout:900});
  await box.getByRole('button',{name:'浏览器登录'}).click();
  await expect(box.locator('button[type=submit]:visible')).toHaveText('开始登录',{timeout:900});
  await box.getByRole('button',{name:'设备码登录'}).click();
  await box.locator('form input:visible').fill('Work');
  expect(await page.evaluate(()=>fixture.calls.accounts.some(r=>r.action==='login'))).toBe(false);
  await box.getByRole('button',{name:'获取设备码'}).click();
  await expect(box.locator('code')).toHaveText('DEMO-1234');
  await expect(box.locator('code')).toBeVisible();
  await expect(box.locator('form')).toBeHidden();
  await expect(box.locator('[data-enroll=api]')).toBeHidden();
  await box.getByRole('button',{name:'复制设备码'}).click();
  await expect(box.getByText('设备码已复制')).toBeVisible();
  await page.screenshot({path:info.outputPath('device-code.png')});
  await box.getByRole('button',{name:'取消登录'}).click();
  await expect(box.locator('code')).toBeEmpty();
  await expect(box.getByText('登录已取消')).toBeVisible();
  await box.getByRole('button',{name:'浏览器登录'}).click();
  await expect(box.getByText('登录已取消')).toHaveCount(0);
  await expect(box.getByText('在这台电脑的浏览器中完成 ChatGPT 授权。')).toBeVisible();
  await box.getByRole('button',{name:'本机配置'}).click();
  await box.getByRole('button',{name:'选择文件夹'}).click();
  await expect(box.locator('.enroll-path input')).toHaveValue('C:\\Fixture\\chosen');
  const calls=await page.evaluate(()=>fixture.calls.accounts.filter(v=>!['list','details','quotaContinuation'].includes(v.action)));
  expect(calls.map(r=>r.action)).toEqual(['login','copyLoginCode','cancelLogin']);
  expect(calls[0]).toMatchObject({loginMethod:'chatgptDeviceCode',name:'Work',entry:'desktop'});
  expect(calls[1].loginId).toBe('fixture');
  expect(calls[2].loginId).toBe('fixture');
  expect(JSON.stringify(calls)).not.toContain('DEMO-1234');
  await done();
});

async function previewBatch(box,entries){
  await box.locator('[data-enroll=json]').click();
  await box.locator('.enroll-import textarea').fill(JSON.stringify(entries));
  await box.getByRole('button',{name:'预览配置'}).click();
  await box.getByRole('button',{name:'批量添加'}).click();
  return box.locator('.enroll-batch');
}

test('desktop enrollment batch confirms each saved ID, stops on errors and never retries uncertain entries',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    const original=window.bridgeDesktop.accounts;
    window.bridgeDesktop.accounts=async request=>{
      const result=await original(structuredClone(request));
      if(request.action==='addApi'){
        if(request.name==='Second')throw Error(request.apiKey);
        result.accounts.push({name:request.name,id:'fixture-'+request.name,kind:'api',model:request.model,baseUrl:request.baseUrl});
        fixture.accountState=result;
      }
      return result;
    };
  });
  await row(page,'codex').locator('[data-manage-client]').click();
  await page.locator('[data-client-add]').click();
  const box=page.locator('#accounts-content .enroll-panel');
  const batch=await previewBatch(box,['First','Second','Third','No model'].map((name,i)=>({
    name,baseUrl:'https://example.invalid/v1',apiKey:'fixture-secret-'+i,models:i===3?[]:['primary','alt']
  })));
  const inputs=batch.getByRole('checkbox'),confirm=batch.getByRole('button',{name:'保存所选'});
  const saved=()=>page.evaluate(()=>fixture.calls.accounts.filter(r=>['switch','addApi','models','login'].includes(r.action)).map(r=>r.name));
  await expect(inputs).toHaveCount(4);
  await expect(confirm).toBeDisabled();
  await expect(inputs.last()).toBeDisabled();
  for(const i of [0,1,2])await inputs.nth(i).check();
  await expect(batch).toContainText('primary');
  await expect(batch).not.toContainText('alt');
  expect(await saved()).toEqual([]);
  await page.screenshot({path:info.outputPath('batch-review.png')});
  await confirm.click();
  await expect(batch).toContainText('请先刷新账号列表核对');
  await expect(inputs.first()).toBeDisabled();
  await expect(inputs.nth(1)).toBeDisabled();
  await expect(inputs.nth(2)).toBeChecked();
  await expect(box).not.toContainText('fixture-secret');
  expect(await saved()).toEqual(['First','Second']);
  await confirm.click();
  await expect(batch.getByText('接入已保存')).toHaveCount(2);
  expect(await saved()).toEqual(['First','Second','Third']);
  await box.getByRole('button',{name:'单条预览'}).click();
  await expect(box.locator('.enroll-preview dd').first()).toHaveText('No model');
  await expect(box.locator('.enroll-preview select').first().locator('option:disabled')).toHaveCount(3);
  await done();
});

test('desktop enrollment allows missing default models to be completed in an exported Codex account',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    const original=window.bridgeDesktop.accounts;
    window.bridgeDesktop.accounts=async request=>{
      const result=await original(structuredClone(request));
      if(request.action==='addApi')result.accounts.push({name:request.name,id:request.name,kind:'api'});
      return result;
    };
  });
  await row(page,'codex').locator('[data-manage-client]').click();
  await page.locator('[data-client-add]').click();
  const box=page.locator('#accounts-content .enroll-panel');
  const batch=await previewBatch(box,['One','Two','Three'].map(name=>({
    auth_mode:'apikey',api_provider_name:name,openai_api_key:'test-key-'+name,tokens:{access_token:'',id_token:''}
  })));
  const fields=batch.getByRole('textbox'),all=batch.getByRole('button',{name:'全选可添加项'});
  await expect(all).toBeDisabled();
  await fields.nth(0).fill('in valid');
  await expect(batch.getByRole('checkbox').first()).toBeDisabled();
  await fields.nth(0).fill('first');
  await fields.nth(1).fill('second');
  await all.click();
  await expect(batch.getByRole('checkbox').last()).not.toBeChecked();
  await page.screenshot({path:info.outputPath('batch-codex.png')});
  await batch.getByRole('button',{name:'保存所选'}).click();
  await expect(batch.getByText('接入已保存')).toHaveCount(2);
  expect(await page.evaluate(()=>fixture.calls.accounts.filter(r=>r.action==='addApi').map(r=>[r.name,r.model]))).toEqual([['One','first'],['Two','second']]);
  await done();
});

test('desktop enrollment batch respects Claude Code receipts and abandons remaining rows when the editor closes',async ({page,browserName})=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    const original=window.bridgeDesktop.cliAccess;
    window.bridgeDesktop.cliAccess=async request=>{
      if(request.action!=='saveApi')return original(request);
      await original(structuredClone(request));
      const id='test-'+request.name;
      if(request.name==='B')await new Promise(resolve=>fixture.releaseSave=resolve);
      return {claude:{accounts:[{name:request.name,id,kind:'api'}]},savedId:id};
    };
  });
  await row(page,'claude').locator('[data-manage-client]').click();
  await page.locator('[data-client-tab=cli]').click();
  await page.locator('[data-client-add]').click();
  const box=page.locator('#cli-access-claude-content .enroll-panel');
  const batch=await previewBatch(box,['A','B','C'].map(name=>({name,env:{ANTHROPIC_AUTH_TOKEN:'test-key-'+name}})));
  for(const input of await batch.getByRole('checkbox').all())await input.check();
  await batch.getByRole('button',{name:'保存所选'}).click();
  await expect(batch).toContainText('接入已保存');
  await page.waitForFunction(()=>!!fixture.releaseSave);
  await box.locator('summary').click();
  await expect(box).toBeHidden();
  await page.evaluate(()=>fixture.releaseSave());
  await page.locator('[data-client-add]').click();
  await box.locator('[data-enroll=json]').click();
  await expect(box.locator('.enroll-preview')).toBeHidden();
  const calls=await page.evaluate(()=>fixture.calls.cli.filter(r=>r.action==='saveApi'));
  expect(calls.map(r=>r.name)).toEqual(['A','B']);
  expect(calls[0]).toMatchObject({authScheme:'bearer',provider:'claude',model:'',apiKey:'test-key-A'});
  await done();
});

test('desktop Codex API previews a batch without disclosing keys, then fills one draft before an explicit save',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await row(page,'codex').locator('[data-manage-client]').click();
  await page.locator('[data-client-add]').click();
  const box=page.locator('#accounts-content .enroll-panel');
  await box.locator('[data-enroll=json]').click();
  const area=box.locator('.enroll-import textarea');
  await area.fill('{"refresh_token":"fixture-secret"}');
  await box.getByRole('button',{name:'预览配置'}).click();
  await expect(area).toHaveValue('');
  await expect(box.locator('.enroll-import [role=alert]')).toContainText('官方账号');
  await box.locator('input[type=file]').setInputFiles({name:'fixture.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify([
    {auth_mode:'apikey',api_provider_name:'One',openai_api_key:'fixture-only',tokens:{id_token:'',access_token:''}},
    {auth_mode:'oauth',tokens:{id_token:'private-account'}},
    {name:'Work',baseUrl:'https://example.invalid/v1',apiKey:'fixture-secret',models:['one','two']}
  ]))});
  await expect(box.locator('.enroll-preview')).toBeVisible();
  await expect(box.locator('.enroll-preview')).toContainText('跳过的配置 · 1');
  await expect(box).not.toContainText('private-account');
  await box.locator('.enroll-preview select').first().selectOption({index:1});
  await expect(box.locator('.enroll-preview')).toContainText('https://example.invalid/v1');
  await expect(box).not.toContainText('fixture-secret');
  await box.locator('.enroll-preview select').last().selectOption('two');
  await page.screenshot({path:info.outputPath('config-preview.png')});
  await box.getByRole('button',{name:'填入 API 配置'}).click();
  await expect(box.locator('input[type=password]')).toHaveValue('fixture-secret');
  await expect(box.locator('form input').last()).toHaveValue('two');
  expect(await page.evaluate(()=>fixture.calls.accounts.filter(r=>['addApi','switch','models','login'].includes(r.action)))).toEqual([]);
  await box.getByRole('button',{name:'保存 API 接入'}).click();
  await expect(box).toBeHidden();
  expect(await page.evaluate(()=>fixture.calls.accounts.find(r=>r.action==='addApi'))).toMatchObject({
    entry:'desktop',name:'Work',apiKey:'fixture-secret',baseUrl:'https://example.invalid/v1',model:'two'});
  await page.locator('[data-client-add]').click();
  await box.locator('[data-enroll=api]').click();
  await expect(box.locator('input[type=password]')).toHaveValue('');
  await box.locator('[data-preset=openai]').click();
  await expect(box.locator('form input').nth(1)).toHaveValue('https://api.openai.com/v1');
  await box.locator('input[type=password]').fill('other-provider-key');
  await box.locator('[data-preset=router]').click();
  await expect(box.locator('input[type=password]')).toHaveValue('');
  await expect(box.locator('form input').first()).toHaveValue('OpenRouter');
  await box.locator('[data-preset=ollama]').click();
  await expect(box.locator('input[type=password]')).toHaveValue('ollama');
  await expect(box.locator('form input').nth(1)).toHaveValue('http://localhost:11434/v1');
  await box.locator('form input').nth(1).fill('https://example.invalid/v1');
  await expect(box.locator('input[type=password]')).toHaveValue('');
  await box.locator('input[type=password]').fill('draft-key');
  await box.locator('form input').nth(1).fill('https://different.invalid/v1');
  await expect(box.locator('input[type=password]')).toHaveValue('');
  await expect(box.getByText(/服务地址或认证方式已更改/)).toBeVisible();
  await box.locator('input[type=password]').fill('local-text');
  await box.locator('.secret-eye').click();
  await box.locator('summary').click();
  await expect(box.locator('input[type=password]')).toHaveValue('');
  await done();
});

test('desktop Claude CLI supports native path, verified desktop import and draft model selection without changing desktop',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    fixture.providerState={claude:{accounts:[{id:'saved',kind:'api',saved:true,name:'Work gateway'}],activeId:'saved',current:{kind:'api'}}};
    const original=window.bridgeDesktop.cliAccess;
    window.bridgeDesktop.cliAccess=async request=>{
      const result=await original(structuredClone(request));
      return request.action==='modelsDraft'?{models:['first','second']}:result;
    };
  });
  await row(page,'claude').locator('[data-manage-client]').click();
  await page.locator('[data-client-tab=cli]').click();
  const add=page.locator('[data-client-add]'),box=page.locator('#cli-access-claude-content .enroll-panel');
  await add.click();
  await box.locator('[data-enroll=native]').click();
  await box.getByRole('button',{name:'选择文件夹'}).click();
  await box.getByRole('button',{name:'保存当前原生接入'}).click();
  await expect(box).toBeHidden();
  await add.click();
  await box.locator('[data-enroll=native]').click();
  await box.getByRole('button',{name:'读取桌面配置'}).click();
  await expect(box.getByText('Work gateway',{exact:true})).toBeVisible();
  await box.getByRole('button',{name:'导入桌面 API'}).click();
  await expect(box).toBeHidden();
  await add.click();
  await box.locator('[data-enroll=json]').click();
  await box.locator('.enroll-import textarea').fill(JSON.stringify({env:{ANTHROPIC_BASE_URL:'https://claude.invalid',ANTHROPIC_AUTH_TOKEN:'fixture-token'}}));
  await box.getByRole('button',{name:'预览配置'}).click();
  await box.getByRole('button',{name:'填入 API 配置'}).click();
  await expect(box.locator('.api-access-connection select')).toHaveValue('bearer');
  await box.getByRole('button',{name:'获取上游模型'}).click();
  await box.locator('.api-access-models select').selectOption('second');
  await page.screenshot({path:info.outputPath('claude-models.png')});
  await box.getByRole('button',{name:'保存 API 接入'}).click();
  const calls=await page.evaluate(()=>fixture.calls.cli.filter(r=>r.provider==='claude'&&r.action!=='wslAccounts'));
  expect(calls.map(r=>r.action)).toEqual(['importCurrent','importDesktop','modelsDraft','saveApi']);
  expect(calls[0].directory).toBe('C:\\Fixture\\chosen');
  expect(calls[1].desktopId).toBe('saved');
  expect(calls[2]).toMatchObject({authScheme:'bearer',apiKey:'fixture-token',baseUrl:'https://claude.invalid'});
  expect(calls[3]).toMatchObject({model:'second',authScheme:'bearer',apiKey:'fixture-token'});
  expect(await page.evaluate(()=>fixture.calls.providers.some(v=>v.operation==='switch'))).toBe(false);
  await done();
});

test('desktop enrollment respects each client protocol, native sign-in and read-only capability',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    fixture.clients.push({id:'antigravity',icon:'antigravity',name:'Antigravity',installed:true,configured:true,capabilities:{accounts:true,management:true}});
    fixture.providerState={
      antigravity:{accounts:[],activeIds:[],canImport:true,capabilities:{addApi:false}},
      zcode:{accounts:[],activeIds:[],canImport:true,capabilities:{addApi:true,apiFormats:[
        {value:'anthropic-messages',label:'Anthropic Messages'},{value:'openai-responses',label:'OpenAI Responses'},
        {value:'openai-chat-completions',label:'OpenAI Chat Completions'}]}},
    };
    fixture.pushClients();
  });
  const manage=async id=>{
    await row(page,id).locator('[data-manage-client]').click();
    if(id==='zcode')await page.locator('[data-client-tab=accounts]').click();
    await page.locator('[data-client-add]').click();
    return page.locator('[data-client-config="'+id+'"] .accounts-management .enroll-panel');
  };
  const back=()=>page.locator('.client-config-back').click();
  const ds=await manage('deepseek');
  await expect(ds.locator('[data-enroll=official]')).toHaveAttribute('aria-pressed','true');
  await ds.locator('[data-enroll=native]').click();
  await ds.getByRole('button',{name:'打开客户端'}).click();
  await expect(ds.getByText('客户端已在运行，请在原客户端登录。')).toBeVisible();
  await ds.getByRole('button',{name:'已登录，刷新'}).click();
  await ds.getByRole('button',{name:'保存当前账号'}).click();
  await expect(ds).toBeHidden();
  await page.locator('[data-client-add]').click();
  await ds.locator('[data-enroll=api]').click();
  await expect(ds.locator('input[type=url]')).toBeHidden();
  await expect(ds.locator('.enroll-import')).toBeHidden();
  await back();
  const z=await manage('zcode');
  await z.locator('[data-enroll=api]').click();
  await z.locator('[data-preset=openai]').click();
  await z.locator('input[type=password]').fill('fixture-one');
  await z.locator('[data-preset=deepseek]').click();
  await expect(z.locator('input[type=password]')).toHaveValue('');
  await z.locator('input[type=password]').fill('fixture-one');
  await z.locator('form select:visible').first().selectOption('anthropic-messages');
  await expect(z.locator('input[type=password]')).toHaveValue('');
  await z.locator('[data-enroll=json]').click();
  await z.locator('.enroll-import textarea').fill(JSON.stringify({name:'Work',apiKey:'fixture-two',apiFormat:'openai-responses',baseUrl:'https://zcode.invalid/v1',models:['m1','m2']}));
  await z.getByRole('button',{name:'预览配置'}).click();
  await z.getByRole('button',{name:'填入 API 配置'}).click();
  await expect(z.locator('.api-access-models textarea')).toHaveValue('m1\nm2');
  await page.setViewportSize({width:820,height:860});
  await page.locator('[data-set-theme=dark]').click();
  await page.locator('[data-set-language=en]').click();
  await expect(z.locator('[data-enroll=api]')).toHaveText('API setup');
  await expect(z.locator('[data-enroll=json]')).toHaveText('Import JSON');
  await expect(z.locator('.secret-eye')).toHaveAccessibleName('Show credential');
  expect(await z.evaluate(n=>n.scrollWidth-n.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('zcode-api.png')});
  await page.locator('[data-set-language=zh]').click();
  await expect(z.locator('.secret-eye')).toHaveAccessibleName('显示凭据');
  await z.getByRole('button',{name:'保存 API 接入'}).click();
  await expect(z).toBeHidden();
  await back();
  const ag=await manage('antigravity');
  await expect(ag.locator('[data-enroll=api]')).toBeHidden();
  await expect(ag.locator('[data-enroll=json]')).toBeHidden();
  await expect(ag.locator('[data-enroll=official]')).toBeHidden();
  await expect(ag.getByText(/Google/)).toBeVisible();
  await ag.getByRole('button',{name:'保存当前账号'}).click();
  const changes=await page.evaluate(()=>fixture.calls.providers.filter(v=>!['details','list','login-status'].includes(v.operation)));
  expect(changes).toMatchObject([
    {action:'accounts',provider:'deepseek',operation:'open-client'},
    {provider:'deepseek',operation:'import-current',kind:'official'},
    {provider:'zcode',operation:'save-api',models:['m1','m2'],apiFormat:'openai-responses',baseUrl:'https://zcode.invalid/v1',apiKey:'fixture-two'},
    {provider:'antigravity',operation:'import-current'}
  ]);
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
    if(id!=='codex')await page.locator('[data-client-add]').click();
    await expect(root.locator('.accounts-management').first()).toBeVisible();
    await root.locator('details').evaluateAll(nodes=>nodes.forEach(node=>{node.open=true;}));
    const panes=id==='codex'?['accounts','connection','program']:['accounts'];
    for(const [width,language] of [[1100,'zh'],[820,'en']]){
      await page.setViewportSize({width,height:920});
      await page.locator('[data-set-language="'+language+'"]').click();
      const distances=[];
      for(const key of panes){
        await page.locator('[data-client-tab="'+key+'"]').click();
        if(key==='connection'){
          await expect(root.locator('[data-client-pane=connection] > button:visible')).toHaveCount(0);
          await expect(root.locator('.accounts-native-runtime')).toBeVisible();
        }
        distances.push(...await root.locator('.accounts-native-runtime button:visible, .accounts-management button:visible, .account-actions button:visible').evaluateAll(nodes=>{
          const gaps=[];
          for(const button of nodes){
            const next=nodes.find(node=>node!==button&&node.parentElement===button.parentElement&&
              (button.compareDocumentPosition(node)&Node.DOCUMENT_POSITION_FOLLOWING));
            if(!next||button.closest('form,.accounts-card-footer'))continue;
            const a=button.getBoundingClientRect(),b=next.getBoundingClientRect();
            gaps.push({first:button.innerText,second:next.innerText,gap:Math.max(b.left-a.right,b.top-a.bottom)});
          }
          return gaps;
        }));
      }
      if(id==='claude'){
        await page.locator('[data-client-tab="cli"]').click();
        const title=await bounds(root.locator('.cli-access-panel h2'));
        const refresh=await bounds(page.locator('[data-client-refresh]'));
        expect(title.y-refresh.bottom).toBeGreaterThanOrEqual(8);
      }else{
        expect(distances.length).toBeGreaterThanOrEqual(id==='codex'?6:1);
        for(const pair of distances)expect(pair.gap,pair.first+' / '+pair.second).toBeGreaterThanOrEqual(8);
      }
      await page.locator('[data-client-tab="accounts"]').click();
      if(id==='codex'&&language==='zh')await root.locator('.accounts-management').screenshot({path:info.outputPath('access-actions.png')});
    }
    await page.locator('.client-config-back').click();
    await page.locator('[data-set-language="zh"]').click();
  }
  await done();
});

test('interrupted account recovery is next to its status on every pane and never reruns healthy setup',async ({page,browserName})=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{fixture.accountState={switch:{phase:'interrupted'},
    desktopRuntime:{supported:true,configured:true,releaseSupported:true,preparation:{state:'ready'},launchRegistration:{state:'ready'}}};});
  await row(page,'codex').locator('[data-manage-client]').click();
  const root=page.locator('#accounts-content'),restore=root.getByRole('button',{name:'恢复原接入',exact:true});
  await expect(restore).toBeEnabled();
  await expect(root.locator('p[role=status] + button').filter({hasText:'恢复原接入'})).toBeVisible();
  await page.locator('[data-client-tab=connection]').click();
  await expect(restore).toBeEnabled();
  await expect(root.getByRole('button',{name:'重新准备连接'})).toHaveCount(0);
  page.once('dialog',dialog=>dialog.dismiss());await restore.click();
  expect(await page.evaluate(()=>fixture.calls.accounts.some(v=>v.action==='recover'))).toBe(false);
  await done();
});
test('client settings switch panes without rebuilding editors, changing modes or losing keyboard focus',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  const header=page.locator('#client-config-header'),tabs=header.locator('[data-client-tab]');
  const select=key=>header.locator('[data-client-tab="'+key+'"]').click();
  const manage=id=>row(page,id).locator('[data-manage-client]').click();
  const back=()=>page.locator('.client-config-back').click();
  await page.evaluate(()=>{
    fixture.accountState={
      desktopRuntime:{supported:true,currentLaunch:{state:'loaded'},launchRegistration:{state:'failed',error:'fixture error'}},
      sshHosts:[{host:'fixture',label:'Fixture SSH',state:'offline',enabled:true,identity:'stable'}],
    };
  });
  await manage('codex');
  await expect(tabs).toHaveText(['账号与 API','连接','额度与提醒','程序与路径']);
  await expect(tabs.first()).toHaveAttribute('aria-pressed','true');
  await expect(page.locator('#codex-home')).toBeHidden();
  await expect(page.locator('#quota-continue-setting')).toBeHidden();
  const editor=page.locator('#accounts-content .accounts-management form input').first();
  await expect(editor).toBeHidden();
  await header.getByRole('button',{name:'添加接入'}).click();
  await editor.fill('draft');
  await page.locator('[data-client-alert]').click();
  await expect(page.getByText('Fixture SSH',{exact:true})).toBeVisible();
  await expect(page.getByRole('switch',{name:'Fixture SSH'})).toBeChecked();
  await expect(page.locator('#accounts-content .accounts-list')).toBeHidden();
  await expect(page.locator('#accounts-content .accounts-native-runtime')).toContainText('fixture error');
  await expect(page.locator('#accounts-content').getByRole('button',{name:'恢复原接入'})).toHaveCount(0);
  await tabs.nth(1).focus();
  await page.evaluate(()=>{fixture.pushClients();});
  await expect(tabs.nth(1)).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await expect(tabs.nth(2)).toBeFocused();
  await expect(page.locator('#quota-continue-setting')).toBeVisible();
  const reminders=page.locator('#accounts-content .account-reminder:visible');
  await expect(reminders).toHaveCount(6);
  await expect(reminders.getByRole('checkbox')).toHaveCount(6);
  await expect(page.getByText('Fixture SSH',{exact:true})).toBeHidden();
  await page.screenshot({path:info.outputPath('codex-quota.png')});
  await select('program');
  await expect(page.locator('#accounts-content .account-reminder:visible')).toHaveText('Codex Desktop 新版本提醒');
  await expect(page.locator('#codex-home')).toBeVisible();
  await expect(page.locator('#quota-continue-setting')).toBeHidden();
  await expect(page.getByRole('button',{name:'扫描桌面程序'})).toBeVisible();
  await page.screenshot({path:info.outputPath('codex-paths.png')});
  await select('accounts');
  await page.locator('[data-set-language="en"]').click();
  await expect(editor).toHaveValue('draft');
  await expect(tabs).toHaveText(['Accounts & API','Connection','Quota & alerts','App & paths']);
  await page.setViewportSize({width:820,height:790});
  await page.locator('[data-set-theme="dark"]').click();
  await expect(header.getByRole('button',{name:'Add access'})).toBeHidden();
  await page.locator('#accounts-content [data-client-editor] summary').click();
  await expect(header.getByRole('button',{name:'Add access'})).toBeVisible();
  await header.getByRole('button',{name:'Add access'}).click();
  await expect(editor).toHaveValue('draft');
  await expect(page.locator('#accounts-content [data-client-editor] form input:visible')).toHaveCount(1);
  expect(await header.evaluate(n=>n.scrollWidth-n.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({path:info.outputPath('codex-en.png')});
  await back();
  await page.locator('[data-set-language="zh"]').click();
  await manage('zcode');
  await expect(tabs).toHaveText(['连接方式','账号与 API']);
  const link=page.locator('[data-zcode-official] input').first();
  await link.fill('https://example.invalid/draft');
  await select('accounts');
  await expect(page.locator('[data-client-connection-modes]')).toBeHidden();
  await expect(page.locator('[data-client-config=zcode] [data-client-accounts]')).toBeVisible();
  await select('connection');
  await expect(link).toHaveValue('https://example.invalid/draft');
  await page.locator('[data-set-language="en"]').click();
  await expect(page.locator('[data-official-action="login"]')).toHaveText('Sign in to official account');
  await expect(link).toHaveAttribute('placeholder',"Paste this computer's Web Remote Control link");
  await expect(link).toHaveValue('https://example.invalid/draft');
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  await done();
});

test('WSL entry and runtime picker keep their own environment and never target a local profile',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  const select=key=>page.locator('[data-client-tab="'+key+'"]').click();
  const header=page.locator('#client-config-header');
  const profile='codex:'+'c'.repeat(32);
  await page.evaluate(({wslId,profile})=>{
    const codex=fixture.clients.find(row=>row.id==='codex');
    codex.entries=[{...codex,id:'desktop',kind:'desktop'},{...codex,id:profile,kind:'codex-local',name:'Work',icon:'codex'}];
    fixture.environments=[{id:wslId,distribution:'Ubuntu',user:'fixture'}];
    fixture.wslState={accounts:[{id:'native',kind:'native',active:true,name:'原生登录'}],verification:{status:'ok'}};
    fixture.pushClients();
  },{wslId,profile});
  const target=page.locator('.wsl-accounts-panel:visible');
  await row(page,'codex').locator('[data-manage-client]').click();
  const picker=page.locator('.client-runtime select').first();
  await picker.selectOption(wslId);
  await expect(header.locator('h2')).toHaveText('Ubuntu Codex');
  await expect(header.locator('.client-identity p')).toContainText('WSL Codex CLI');
  await expect(header.locator('[data-client-tab]')).toHaveText(['账号与 API','运行环境']);
  await expect(page.locator('#accounts-content')).toBeHidden();
  await expect(page.locator('#codex-home')).toBeHidden();
  await expect(target.locator('.wsl-account-row')).toBeVisible();
  await expect(target.locator('.wsl-account-target')).toBeHidden();
  await header.locator('[data-client-add]').click();
  const name=target.locator('form input').first();
  await expect(target.locator('[data-preset=ollama]')).toHaveCount(0);
  await target.locator('[data-enroll=json]').click();
  await target.locator('.enroll-import textarea').fill(JSON.stringify({name:'Ubuntu test',baseUrl:'https://example.invalid/v1',model:'remote'}));
  await target.getByRole('button',{name:'预览配置'}).click();
  await target.getByRole('button',{name:'填入 API 配置'}).click();
  await expect(name).toHaveValue('Ubuntu test');
  await select('environment');
  await expect(target.locator('.wsl-account-target')).toHaveText('Ubuntu · fixture · /home/fixture/.codex');
  await expect(target.locator('form')).toBeHidden();
  await expect(target.locator('.wsl-account-row')).toBeHidden();
  await expect(header.locator('[data-client-add]')).toBeHidden();
  await page.screenshot({path:info.outputPath('wsl-environment.png')});
  await page.evaluate(()=>fixture.pushClients());
  await select('accounts');
  await expect(name).toHaveValue('Ubuntu test');
  const secret=target.locator('input[type=password]');
  await secret.fill('fixture-only');
  await header.locator('[data-client-refresh]').click();
  await expect(name).toBeVisible();
  await expect(name).toHaveValue('Ubuntu test');
  await page.locator('[data-set-language="en"]').click();
  await expect(secret).toHaveValue('fixture-only');
  await page.locator('[data-set-language="zh"]').click();
  await page.evaluate(()=>{fixture.wslState.identity='other-fixture';});
  await header.locator('[data-client-refresh]').click();
  await expect(secret).toHaveValue('');
  await expect(name).toHaveValue('');
  await page.locator('.client-config-back').click();
  await row(page,profile).locator('[data-manage-client]').click();
  await expect(picker).toBeHidden();
  await expect(target).toHaveCount(0);
  await expect(page.locator('#accounts-content')).toBeVisible();
  await expect(header.locator('[data-client-tab]')).toHaveText(['账号与 API','额度与提醒']);
  await expect(header).not.toContainText('Ubuntu');
  await select('quota');
  await expect(page.locator('#quota-continue-setting')).toBeHidden();
  await expect(page.locator('[data-remove-client]:visible')).toHaveCount(1);
  await page.locator('.client-config-back').click();
  await page.evaluate(()=>{
    fixture.wslState={available:false,capabilities:{connect:true}};
  });
  await row(page,wslId).locator('[data-manage-client]').click();
  await expect(header.locator('[data-client-tab]')).toHaveText(['账号与 API','运行环境']);
  await header.locator('[data-client-alert]').click();
  await expect(target.getByRole('button',{name:'启动并连接 WSL'})).toBeVisible();
  await expect(page.locator('#codex-home')).toBeHidden();
  expect(await page.evaluate(()=>fixture.calls.cli.filter(r=>r.operation&&!['list','environments'].includes(r.operation)))).toEqual([]);
  await done();
});

test('Codex CLI settings keep SSH controls without offering desktop initialization',async ({page,browserName})=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    fixture.clients.find(c=>c.id==='codex').installed=false;
    fixture.accountState={sshHosts:[{host:'fixture',label:'Fixture SSH',state:'offline'}]};
    fixture.pushClients();
  });
  await expect(row(page,'codex').locator('.client-row-routes span')).toHaveText('Codex CLI');
  await row(page,'codex').locator('[data-manage-client]').click();
  await page.locator('[data-client-tab=connection]').click();
  await expect(page.getByText('Fixture SSH',{exact:true})).toBeVisible();
  await expect(page.locator('#accounts-content .accounts-native-runtime')).toBeHidden();
  await expect(page.locator('#accounts-content [data-client-initialize]')).toBeHidden();
  await page.evaluate(()=>{fixture.accountState.sshHosts=[];});
  await page.locator('#client-config-header [data-client-refresh]').click();
  await expect(page.locator('[data-client-tab=connection]')).toHaveCount(0);
  await expect(page.locator('[data-client-tab=accounts]')).toHaveAttribute('aria-pressed','true');
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
  await done();
});

test('desktop Gemini announcement uses one gateway request on the Antigravity accounts tab',async({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    fixture.clients.push({id:'antigravity',icon:'antigravity',name:'Antigravity',installed:true,configured:true,capabilities:{accounts:true,management:true}});
    fixture.providerState={antigravity:{accounts:[],activeIds:[],capabilities:{addApi:false}}};
    fixture.resetAnnouncement={enabled:true,reminder:false,state:'ready',
      updatedAt:Date.now()/1000,announcement:{at:Date.now()/1000,scope:'all',text:'Gemini quota is resetting.',
        translation:{locale:'zh',text:'Gemini 额度正在重置。'},url:'https://x.com/example/status/12345'}};
    fixture.pushClients();
  });
  await row(page,'antigravity').locator('[data-manage-client]').click();
  const card=page.locator('[data-client-config=antigravity] .accounts-global-reset');
  await expect(card).toBeVisible();
  await expect(card).toContainText('所有方案');
  await expect(card).not.toContainText('待人工复核');
  const post=card.locator('.accounts-global-announcement');
  await expect(post).toContainText('Gemini 额度正在重置。');
  await post.getByRole('button',{name:'查看原文'}).click();
  await expect(post).toContainText('Gemini quota is resetting.');
  await post.getByRole('button',{name:'查看译文'}).click();
  await expect(post).toContainText('Gemini 额度正在重置。');
  await expect(post.locator('.accounts-global-expand')).toBeHidden();
  await post.locator('a').click();
  await card.locator('.accounts-global-source a').click();
  expect(await page.evaluate(()=>fixture.opened)).toEqual(['https://x.com/example/status/12345','https://gemini-resets.com/zh-CN?ref=gh-codex-mobile-bridge']);
  expect(await page.evaluate(()=>fixture.calls.accounts.filter(request=>request.action==='geminiReset'))).toEqual([{action:'geminiReset',check:'open'}]);
  await page.screenshot({path:info.outputPath('desktop-gemini-reset.png')});
  await done();
});

test('client panes reflect installed surfaces and read-only account permissions',async ({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  const header=page.locator('#client-config-header'),tabs=header.locator('[data-client-tab]');
  const manage=id=>row(page,id).locator('[data-manage-client]').click();
  const back=()=>page.locator('.client-config-back').click();
  await page.evaluate(()=>{
    const claude=fixture.clients.find(c=>c.id==='claude');
    Object.assign(claude,{installed:false,localCliAvailable:true,cliAvailable:true});
    Object.assign(fixture.clients.find(c=>c.id==='deepseek'),{bindingMode:'manual'});
    fixture.providerState={deepseek:{accounts:[],activeIds:[],readOnly:true},antigravity:{accounts:[],activeIds:[],capabilities:{addApi:false}}};
    fixture.clients.push({id:'antigravity',icon:'antigravity',name:'Antigravity',installed:true,configured:true,capabilities:{accounts:true,management:true}});
    fixture.pushClients();
  });
  await expect(row(page,'antigravity')).toBeVisible();
  await manage('claude');
  await expect(header.locator('.ui-segment')).toBeHidden();
  const cli=page.locator('#cli-access-claude-content');
  await expect(cli).toBeVisible();
  await expect(page.locator('[data-desktop-action="setup-claude"]')).toBeHidden();
  await expect(page.locator('[data-client-config=claude] [data-client-accounts]')).toBeHidden();
  await expect(cli.locator('form')).toBeHidden();
  await header.locator('[data-client-add]').click();
  await cli.locator('[data-enroll=api]').click();
  await expect(cli.locator('form')).toBeVisible();
  await cli.locator('[data-preset=deepseekClaude]').click();
  await expect(cli.locator('.api-access-connection select')).toHaveValue('bearer');
  await expect(cli.locator('.api-access-connection input').nth(1)).toHaveValue('https://api.deepseek.com/anthropic');
  await back();
  await manage('deepseek');
  await expect(tabs).toHaveText(['账号与 API','连接与插件','手动绑定','官方 Web']);
  await expect(header.locator('[data-client-add]')).toBeHidden();
  await expect(page.locator('[data-client-config=deepseek] .accounts-management:visible')).toHaveCount(0);
  await expect(page.locator('[data-deepseek-manual]')).toBeHidden();
  await tabs.last().click();
  await expect(page.locator('#harness-panel')).toBeVisible();
  await expect(page.locator('[data-client-config=deepseek] .accounts-panel')).toBeHidden();
  await expect(header.locator('[data-client-refresh]')).toBeVisible();
  await back();
  await manage('antigravity');
  await expect(tabs).toHaveText(['账号与额度','会话设置']);
  await expect(header.locator('[data-client-add]')).toBeHidden();
  await tabs.last().click();
  await expect(page.locator('[data-antigravity-management]')).toBeVisible();
  await expect(page.locator('[data-client-config=antigravity] [data-client-accounts]')).toBeHidden();
  await page.screenshot({path:info.outputPath('antigravity-session.png')});
  await back();
  await page.evaluate(()=>{
    Object.assign(fixture.clients.find(c=>c.id==='claude'),{installed:true,enabled:true,setupStatus:'needs-initialization',connectionState:'needs-initialization'});
    fixture.pushClients();
  });
  await expect(row(page,'claude').getByRole('button',{name:'初始化连接'})).toBeVisible();
  await manage('claude');
  await expect(tabs).toHaveText(['桌面账号','CLI 账号','桌面连接']);
  await expect(cli).toBeHidden();
  await tabs.last().click();
  await expect(page.locator('[data-claude-workspace]')).toBeAttached();
  await expect(page.locator('[data-client-config=claude]').getByRole('button',{name:'初始化连接'})).toBeVisible();
  await page.screenshot({path:info.outputPath('claude-connection.png')});
  expect(await page.evaluate(()=>fixture.calls.toggle)).toEqual([]);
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
  await page.locator('[data-client-tab="connection"]').click();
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

test('official desktop sign-in keeps existing accounts and activates remote access only on request',async({page,browserName},info)=>{
  const done=await openClients(page,browserName);
  await page.evaluate(()=>{
    fixture.clients.push({id:'antigravity',icon:'antigravity',name:'Antigravity',installed:true,configured:true,capabilities:{accounts:true,management:true}});
    window.bridgeDesktop.platform='darwin';
    fixture.providerState={};
    for(const id of ['deepseek','claude','zcode','antigravity']){
      fixture.providerState[id]={accounts:[{id:'first',kind:'official',name:'Current',saved:true,canReadQuota:false}],
        activeIds:['first'],canImport:true,capabilities:{addApi:id!=='antigravity',quota:false}};
    }
    fixture.pushClients();
  });
  for(const id of ['deepseek','claude','antigravity','zcode']){
    await row(page,id).locator('[data-manage-client]').click();
    if(id==='zcode')await page.locator('[data-client-tab=accounts]').click();
    const context=page.locator('[data-client-config="'+id+'"]'),add=page.locator('[data-client-add]');
    await add.click();
    const box=context.locator('.accounts-management .enroll-official');
    await expect(box).toBeVisible();
    if(id==='zcode')await box.locator('[data-method=bigmodel]').click();
    await box.locator('input').fill('Secondary');
    await box.getByRole('button',{name:'登录新账号'}).click();
    await expect(box.getByRole('button',{name:'取消登录'})).toBeEnabled();
    if(id==='deepseek'||id==='zcode'){
      await expect.poll(()=>page.evaluate(id=>fixture.calls.providers.filter(v=>v.provider===id&&v.operation==='login-open').length,id)).toBe(1);
      await expect(box.getByRole('button',{name:'重新打开登录页'})).toBeEnabled();
    }else await expect(box.getByRole('button',{name:'重新打开登录页'})).toBeHidden();
    if(id==='claude'){
      await expect(box.getByRole('status')).toContainText('只退出新开的 Claude');
      await box.getByRole('button',{name:'取消登录'}).click();
      await expect(box.getByRole('button',{name:'登录新账号'})).toBeEnabled();
    }else{
      if(id==='deepseek'){
        await context.locator('.accounts-management .enroll-panel > summary').click();
        await add.click();
        await expect(box.getByRole('button',{name:'取消登录'})).toBeEnabled();
        await expect(box.locator('input')).toHaveValue('Secondary');
      }
      await page.evaluate(id=>{
        const state=fixture.logins[id];
        Object.assign(state,{phase:'complete',savedId:'added',canOpen:false});
        if(id==='zcode')state.accounts=[{id:'added',provider:'bigmodel',name:'Work',canUseDesktop:true},
          {id:'legacy',provider:'zai',name:'Legacy',inUse:true,canUseDesktop:false}];
        else fixture.providerState[id].accounts.push({id:'added',kind:'official',name:'Secondary',saved:true,canReadQuota:false});
      },id);
      if(id==='zcode'){
        const saved=context.locator('.enroll-remotes');
        await expect(saved.getByText('Work · BigModel')).toBeVisible();
        await expect(saved.getByText('重新授权后可用于桌面端')).toBeVisible();
        await expect(saved.getByRole('button',{name:'切换到桌面端'})).toHaveCount(1);
        expect(await page.evaluate(()=>fixture.calls.providers.some(v=>v.operation==='login-desktop'))).toBe(false);
        await context.locator('.accounts-management .enroll-panel > summary').click();
        await saved.getByRole('button',{name:'切换到桌面端'}).click();
        await expect(saved.getByRole('status')).toContainText('桌面端已切换');
        expect(await page.evaluate(()=>fixture.calls.providers.some(v=>v.operation==='login-apply'))).toBe(false);
        await expect(saved.getByRole('button',{name:'用于官方远控'})).toBeEnabled();
        page.once('dialog',dialog=>dialog.accept());
        await saved.getByRole('button',{name:'用于官方远控'}).click();
        await expect(saved.getByText('官方远控已选用',{exact:true})).toHaveCount(2);
        await page.evaluate(()=>{fixture.logins.zcode.accounts[0].canRefresh=true;});
        await add.click();
        const renew=saved.getByRole('button',{name:'更新授权'});
        await expect(renew).toBeEnabled();
        await expect(saved.getByRole('button',{name:'移除账号'})).toHaveCount(0);
        page.once('dialog',dialog=>dialog.dismiss());
        await renew.click();
        await expect(renew).toBeEnabled();
        page.once('dialog',dialog=>dialog.accept());
        await renew.click();
        await expect(renew).toHaveCount(0);
      }else{
        await expect(box.getByRole('status')).toContainText('已保存');
        await expect(context.locator('.accounts-client-card.is-current').getByText('Current',{exact:true})).toBeVisible();
        await expect(context.locator('.accounts-client-card').getByText('Secondary',{exact:true})).toBeVisible();
      }
    }
    await page.setViewportSize({width:820,height:850});
    await page.locator('[data-set-language=en]').click();
    await expect(box.getByRole('button',{name:'Sign in to a new account'})).toBeVisible();
    expect(await box.evaluate(n=>n.scrollWidth-n.clientWidth)).toBeLessThanOrEqual(1);
    await page.screenshot({path:info.outputPath(id+'-official.png')});
    await page.locator('[data-set-language=zh]').click();
    await page.locator('.client-config-back').click();
  }
  const calls=await page.evaluate(()=>fixture.calls.providers);
  expect(calls.filter(c=>c.operation==='login-start').map(c=>c.provider)).toEqual(['deepseek','claude','antigravity','zcode']);
  expect(calls.filter(c=>c.operation==='login-open').map(c=>c.provider)).toEqual(['deepseek','zcode']);
  expect(calls.find(c=>c.operation==='login-start'&&c.provider==='zcode').loginMethod).toEqual('bigmodel');
  expect(calls.filter(c=>c.operation==='login-desktop').map(c=>c.id)).toEqual(['added']);
  expect(calls.filter(c=>c.operation==='login-apply')).toHaveLength(2);
  expect(calls.some(c=>['switch','import-current','save-api'].includes(c.operation))).toBe(false);
  await done();
});
