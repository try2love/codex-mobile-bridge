'use strict';
const {test,expect}=require('@playwright/test');
const {spawn}=require('node:child_process');
const fs=require('node:fs'),path=require('node:path');

let fixture,proof;
test.beforeAll(async({},info)=>{
  const receipt=info.outputPath('display-fixture.json');fs.mkdirSync(path.dirname(receipt),{recursive:true});
  fixture=spawn(process.env.CMB_TEST_PYTHON||'python3',['-B',path.join(__dirname,'display-preferences-fixture.py'),'--receipt',receipt]);
  let errors='';fixture.stderr.on('data',data=>errors+=data);
  await expect.poll(()=>{if(fixture.exitCode!==null)throw Error(errors);return fs.existsSync(receipt);}).toBe(true);
  proof=JSON.parse(fs.readFileSync(receipt));
});
test.afterAll(async()=>{
  if(fixture&&fixture.exitCode===null){const exited=new Promise(resolve=>fixture.once('exit',resolve));fixture.kill('SIGTERM');await exited;}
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

test('real authenticated origins share saved UI and toolbar styles while other gateways stay separate',async({page,context},info)=>{
  const errors=[];page.on('pageerror',error=>errors.push(error.message));
  await open(page,proof.direct,{fontSize:19});
  expect((await remote(page)).values.appearance.fontSize).toBe(19);
  await page.evaluate(()=>BridgeChatCustomization.open());
  const editor=page.getByRole('dialog',{name:'自定义界面'});
  await editor.getByRole('button',{name:'窄屏',exact:true}).click();
  const slider=editor.getByRole('slider',{name:'正文字号',exact:true});
  await slider.locator('..').getByRole('checkbox').uncheck();
  await slider.focus();await slider.press('Home');for(let i=0;i<12;i++)await slider.press('ArrowRight');
  await expect(slider).toHaveValue('22');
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
