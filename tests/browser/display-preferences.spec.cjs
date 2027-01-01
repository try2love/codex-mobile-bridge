'use strict';
const {test,expect}=require('@playwright/test');
const {spawn}=require('node:child_process');
const {createInterface}=require('node:readline');
const path=require('node:path');

let fixture,proof;
test.beforeAll(async()=>{
  test.setTimeout(300000);
  fixture=spawn('cargo',['test','--locked','--quiet','-p','bridge-gateway','--lib','--',
    '--ignored','--exact','api::tests::display_browser::serve','--nocapture'],{
    cwd:path.resolve(__dirname,'../..'),windowsHide:true,
    env:{...process.env,CMB_BROWSER_FIXTURE:'display-preferences'},
  });
  fixture.stdin.on('error',()=>{});
  let errors='';
  fixture.stderr.on('data',data=>errors+=data);
  proof=await new Promise((resolve,reject)=>{
    const lines=createInterface({input:fixture.stdout});
    fixture.once('error',reject);
    fixture.once('exit',code=>reject(Error('Display fixture exited before readiness ('+code+'). '+errors)));
    lines.on('line',line=>{
      if(!line.startsWith('CMB_DISPLAY_READY '))return;
      try{resolve(JSON.parse(line.slice('CMB_DISPLAY_READY '.length)));}catch(error){reject(error);}
    });
  });
});
test.afterAll(async()=>{
  if(!fixture?.pid)return;
  const exited=fixture.exitCode===null&&fixture.signalCode===null
    ?new Promise(resolve=>fixture.once('exit',resolve)):fixture.exitCode;
  fixture.stdin.end();
  expect(await exited).toBe(0);
});

test('display preferences share a display identity while isolating login and CSRF',async({request})=>{
  const {direct,cloud,other}=proof;
  expect(cloud.gatewayId).toBe(direct.gatewayId);
  expect(other.gatewayId).not.toBe(direct.gatewayId);
  const url=cloud.origin+'/api/display-preferences';
  const cookie=entry=>entry.cookie.name+'='+entry.cookie.value;
  expect((await request.get(url,{headers:{cookie:cookie(direct)}})).status()).toBe(401);
  const headers={cookie:cookie(cloud),origin:cloud.origin,'X-CSRF-Token':direct.csrf};
  const data={key:'appearance',value:{fontSize:18}};
  expect((await request.post(url,{headers,data})).status()).toBe(403);
  expect((await request.post(url,{headers:{...headers,origin:direct.origin,'X-CSRF-Token':cloud.csrf},data})).status()).toBe(403);
});

async function open(page,connection,legacy){
  await page.context().addCookies([{...connection.cookie,url:connection.origin}]);
  const loggedOut=route=>route.fulfill({json:{authenticated:false,passwordless:false}});
  await page.route('**/api/auth',loggedOut);
  await page.goto(connection.origin);await page.waitForFunction(()=>window.BridgeAppearance&&window.BridgeDisplayPreferences&&document.getElementById('bootstrap-status')?.hidden);
  await page.unroute('**/api/auth',loggedOut);
  if(legacy)await page.evaluate(value=>BridgeAppearance.commit(value),legacy);
  await page.evaluate(async()=>{
    const auth=await (await fetch('/api/auth')).json();
    const request=async(path,body)=>{
      const response=await fetch(path,body===undefined?{}:{method:'POST',headers:{'Content-Type':'application/json','X-CSRF-Token':auth.csrf},body:JSON.stringify(body)});
      if(!response.ok)throw Object.assign(Error('Preference API '+response.status),{status:response.status});return response.json();
    };
    await BridgeDisplayPreferences.bind(auth,request);
    BridgeUpdates.bind(auth.csrf,()=>{},auth.updateTopics);
    await BridgeFeatures.load('chat');
  });
}
const remote=page=>page.evaluate(async()=> (await fetch('/api/display-preferences')).json());
const font=(page,layout='narrow')=>page.evaluate(layout=>BridgeAppearance.get().chatLayouts[layout].fontSize,layout);

test('session filters follow the gateway and entry without needing a list snapshot',async({page,context})=>{
  const errors=[],profile='codex:'+'a'.repeat(32);
  const prepare=async(view,target)=>{
    view.on('pageerror',error=>errors.push(error.message));
    await open(view,target);
    await view.evaluate(()=>{
      // Only the preference store uses the real listeners. Do not load any native clients.
      loadList=async()=>{};
      window.chooseList=async provider=>{
        await clientNavigation.choose(provider,{loadList:false});
        if(clientNavigation.provider==='codex')return;
        const kinds=provider==='antigravity'?['app','ide']:['code','cowork'];
        desktopSessions.rows=kinds.map(backend=>({backend,id:backend,title:backend,cwd:'/fixture'}));
        desktopSessions.renderList();
      };
    });
  };
  const choose=(view,id)=>view.evaluate(id=>window.chooseList(id),id);
  const select=(view,selector,value)=>view.locator(selector).selectOption(value,{force:true});
  await prepare(page,proof.direct);
  await select(page,'#source-filter','desktop');
  await select(page,'#list-mode','project');
  await choose(page,profile);
  await expect(page.locator('#source-filter')).toHaveValue('all');
  await select(page,'#source-filter','ide');
  await choose(page,'claude');
  await select(page,'.ds-surface','code');
  await select(page,'.ds-list .list-mode select','project');
  await choose(page,'antigravity');
  await select(page,'.ds-surface','app');
  await expect.poll(async()=> (await remote(page)).values['list-source:antigravity']?.value).toBe('app');
  const cloud=await context.newPage();await prepare(cloud,proof.cloud);
  for(const view of [cloud,page]){
    await choose(view,'codex');
    await expect(view.locator('#source-filter')).toHaveValue('desktop');
    await expect(view.locator('#list-mode')).toHaveValue('project');
    await choose(view,profile);
    await expect(view.locator('#source-filter')).toHaveValue('ide');
    await expect(view.locator('#list-mode')).toHaveValue('recent');
    await choose(view,'claude');
    await expect(view.locator('.ds-surface')).toHaveValue('code');
    await expect(view.locator('.ds-list .list-mode select')).toHaveValue('project');
    await expect(view.locator('.ds-list .session')).toHaveCount(1);
    await choose(view,'antigravity');
    await expect(view.locator('.ds-surface')).toHaveValue('app');
    await expect(view.locator('.ds-list .list-mode select')).toHaveValue('recent');
  }
  await select(cloud,'.ds-surface','all');
  await expect(page.locator('.ds-surface')).toHaveValue('all');
  await expect(page.locator('.ds-list .session')).toHaveCount(2);
  const other=await context.newPage();await prepare(other,proof.other);
  await expect(other.locator('#source-filter')).toHaveValue('all');
  await choose(other,'claude');await expect(other.locator('.ds-surface')).toHaveValue('all');
  expect(errors).toEqual([]);
});

test('real authenticated origins share saved UI and toolbar styles while other gateways stay separate',async({page,context},info)=>{
  const errors=[];page.on('pageerror',error=>errors.push(error.message));
  await open(page,proof.direct,{fontSize:19});
  expect((await remote(page)).values.appearance.fontSize).toBe(19);
  await page.evaluate(()=>BridgeChatCustomization.open());
  const editor=page.getByRole('dialog',{name:'自定义界面'});
  await editor.getByRole('button',{name:'窄屏',exact:true}).click();
  const size=editor.getByRole('spinbutton',{name:'正文字号',exact:true});
  await editor.locator('[data-setting=fontSize]').getByRole('checkbox').uncheck();
  await size.focus();await size.press('Home');for(let i=0;i<12;i++)await size.press('ArrowRight');
  await expect(size).toHaveAttribute('aria-valuenow','22');
  await editor.getByRole('button',{name:'上移 终端',exact:true}).click();
  await editor.getByLabel('完成后展开思考与执行',{exact:true}).check();
  await editor.getByLabel('运行中展开执行详情',{exact:true}).selectOption('active');
  await editor.getByLabel('运行中展开思考与执行',{exact:true}).uncheck();
  expect((await remote(page)).values.appearance.chatLayouts.narrow.fontSize).toBeNull();
  expect((await remote(page)).values.appearance.chatLayouts.narrow.expandProcessGroups).toBe(false);
  await editor.getByRole('button',{name:'保存',exact:true}).click();
  await expect.poll(async()=> (await remote(page)).values.appearance.chatLayouts.narrow.fontSize).toBe(22);
  await page.evaluate(()=>composerToolbar.preferences.update({followUpMode:'steer',display:{model:'both'}}));
  await expect.poll(async()=> (await remote(page)).values['composer-preferences']?.followUpMode).toBe('steer');

  const cloud=await context.newPage();cloud.on('pageerror',error=>errors.push(error.message));
  await open(cloud,proof.cloud,{fontSize:12});
  expect(new URL(cloud.url()).origin).not.toBe(new URL(page.url()).origin);
  expect(await font(cloud)).toBe(22);
  expect(await cloud.evaluate(()=>BridgeAppearance.get().chatLayouts.narrow.toolOrder[0])).toBe('terminal');
  expect(await cloud.evaluate(()=>BridgeAppearance.get().chatLayouts.narrow.expandProcessGroups)).toBe(true);
  expect(await cloud.evaluate(()=>BridgeAppearance.get().chatLayouts.narrow)).toMatchObject({runningDetails:'active',runningGroupsOpen:false});
  expect(await cloud.evaluate(()=>composerToolbar.preferences.value.followUpMode)).toBe('steer');
  await cloud.evaluate(()=>{const value=BridgeAppearance.get();value.chatLayouts.narrow.fontSize=24;value.chatLayouts.narrow.expandProcessGroups=false;BridgeAppearance.commit(value);});
  await expect.poll(()=>font(page)).toBe(24);
  await expect.poll(()=>font(cloud)).toBe(24);
  await expect.poll(()=>page.evaluate(()=>BridgeAppearance.get().chatLayouts.narrow.expandProcessGroups)).toBe(false);
  await cloud.evaluate(()=>BridgeChatCustomization.open());
  await cloud.getByRole('dialog',{name:'自定义界面'}).getByRole('button',{name:'窄屏',exact:true}).click();
  await cloud.screenshot({path:info.outputPath('cloud-shared-customization.png')});
  await cloud.getByRole('dialog',{name:'自定义界面'}).getByRole('button',{name:'取消',exact:true}).click();

  const other=await context.newPage();await open(other,proof.other,{fontSize:14});
  expect((await remote(other)).gatewayId).not.toBe((await remote(page)).gatewayId);
  expect(await font(other)).toBeNull();
  expect(await other.evaluate(()=>BridgeAppearance.get().fontSize)).toBe(14);
  expect(await font(page)).toBe(24);
  await open(page,proof.direct);expect(await font(page)).toBe(24);
  expect(errors).toEqual([]);
});
