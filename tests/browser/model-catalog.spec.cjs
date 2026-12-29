'use strict';
const {test,expect}=require('@playwright/test');

test.beforeEach(async({context,request,baseURL})=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  expect(await(await request.get('/__fixture_health')).json()).toEqual({fixture:'cmb-browser-regression'});
});

test('Codex keeps the exact native effort when toggling Fast and when the catalog refreshes',async({page})=>{
  const model='gpt-6.3-astra',efforts=['low','medium','high','xhigh','max','ultra','persistent','future-level-7'];
  const writes=[],catalog={modelSource:'codex',fastMode:{allowed:true,provider:'openai'},
    models:[{id:model,name:'GPT-6.3-Astra',efforts,defaultEffort:'medium',fastTier:'fast'},{id:'manual',name:'Unknown levels'}]};
  let reads=0;
  await page.route('**/api/sessions/effort-fixture/catalog?**',route=>{reads++;return route.fulfill({json:catalog});});
  await page.route('**/api/sessions/effort-fixture/settings?**',route=>{
    writes.push(route.request().postDataJSON());return route.fulfill({json:{confirmed:true}});
  });
  await page.goto('/?case=session-menu');
  await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden&&window.BridgeWorkbench);
  await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(()=>{
    BridgeI18n.setLanguage('zh');
    currentId='effort-fixture';currentHost='local';window.BridgeWorkbench.open(currentId,currentHost);
    catalogStarted=true;
    state={id:currentId,host:currentHost,requests:[],submissions:[],status:'idle',historyComplete:true,
      model:'manual',connected:false,provider:'openai',effort:'high',serviceTier:'default'};
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;
    document.getElementById('app').classList.add('chat-open');document.getElementById('model-button').disabled=false;
  });
  const dialog=page.locator('#model-dialog'),fast=dialog.locator('#fast-mode-enabled'),save=dialog.locator('#model-save');
  await page.locator('#model-button').click();
  await expect(dialog.locator('#custom-effort')).toHaveValue('high');await expect(save).toBeDisabled();
  await page.evaluate(model=>renderState({...state,model,effort:'persistent',connected:true}),model);
  await expect(save).toBeEnabled();expect(reads).toBe(1);
  await expect(dialog.locator('#effort-options input:checked')).toHaveValue('persistent');
  expect(await dialog.locator('#effort-options input').evaluateAll(nodes=>nodes.map(node=>node.value))).toEqual(efforts);
  expect(await dialog.locator('.effort-choice').evaluateAll(nodes=>nodes.every(node=>node.scrollWidth<=node.clientWidth+1))).toBe(true);
  await fast.check();await dialog.locator('#model-refresh').click();await expect(dialog.locator('#model-refresh')).toBeEnabled();
  await expect(fast).toBeChecked();await expect(dialog.locator('#effort-options input:checked')).toHaveValue('persistent');
  await save.click();await expect(dialog).toBeHidden();expect(writes).toEqual([{model,effort:'persistent',fastMode:true}]);
  const label=page.locator('#model-button');
  await expect(label).not.toHaveAttribute('data-fast','');
  await page.evaluate(()=>renderState({...state,serviceTier:'fast'}));
  await expect(label).toHaveAttribute('data-fast','');
  await expect(label).toHaveAccessibleName(/Fast/);
  await expect(page.locator('#toast')).toBeHidden();
  await test.info().attach('fast-mode',{contentType:'image/png',body:await page.locator('#composer').screenshot()});
  await expect(label).toHaveCSS('display','flex');
  expect(await label.evaluate(n=>getComputedStyle(n,'::before').backgroundColor)).not.toBe('rgba(0, 0, 0, 0)');
  await page.locator('#model-button').click();await expect(fast).toBeChecked();
  await dialog.locator('#effort-options').getByText('future-level-7',{exact:true}).click();await fast.uncheck();
  await page.evaluate(()=>renderState({...state,connected:false}));await expect(save).toBeDisabled();
  await page.evaluate(()=>renderState({...state,connected:true}));await expect(save).toBeEnabled();
  await expect(fast).not.toBeChecked();await expect(dialog.locator('#effort-options input:checked')).toHaveValue('future-level-7');
  await save.click();await expect(dialog).toBeHidden();expect(writes[1]).toEqual({model,effort:'future-level-7',fastMode:false});
  await page.locator('#model-button').click();await dialog.locator('#model-options').getByText('Unknown levels',{exact:true}).click();
  await expect(dialog.locator('#effort-options')).toBeHidden();await expect(fast).toBeHidden();
  await expect(dialog.getByRole('textbox',{name:'手动输入思考强度'})).toHaveValue('');
  await save.click();await expect(dialog).toBeHidden();expect(writes[2]).toEqual({model:'manual'});
});

test('grouped catalogs preserve cached choices, keyboard focus and refresh boundaries',async({page},info)=>{
  await page.goto('/?case=session-menu');
  await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    const root=document.createElement('div');root.className='app';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:20';document.body.append(root);
    const fixture=window.catalogFixture={calls:[]},select=document.createElement('select');
    const models=[{id:'regular',name:'Standard model',efforts:['low','high'],defaultEffort:'low'},
      {id:'legacy',name:'Legacy model',orchestrator:'true'},
      {id:'planner-a',name:'Orchestrator A',plannerName:'Planner with a deliberately long descriptive name that must fit the available width',orchestrator:true,efforts:['low','high'],defaultEffort:'high'},
      {id:'planner-b',name:'Orchestrator B',plannerName:'Second planner',orchestrator:true}];
    fixture.catalog={models,cache:{identity:'fixture-account',updatedAt:1},capabilities:{models:true,effort:true,manualModels:true}};
    const view=fixture.view=new DesktopSessionsView({root,select,notify(){},onSelect(){},csrf:()=>'',onUnauthorized(){},request:async(url,body)=>{
      fixture.calls.push({url,body});
      if(body)return {status:'accepted'};
      if(url.includes('/catalog'))return new Promise((resolve,reject)=>{fixture.resolve=resolve;fixture.reject=reject;});
      if(url.includes('/detail'))return {session:{id:'fixture-chat',title:'Model selection',status:'idle',model:'regular',effort:'low'},modelCatalogIdentity:'fixture-account',capabilities:{send:true,models:true,effort:true,manualModels:true},messages:[]};
      return {connected:true,sessions:[{id:'fixture-chat',title:'Model selection'}]};
    }});
    view.listCacheIdentity='fixture-gateway';view.listCacheHost='local';
    view.setClientStates([{id:'antigravity',enabled:true,connected:true,historyAvailable:true}]);
    await view.choose('antigravity');await view.open('fixture-chat');clearTimeout(view.timer);
    BridgeModelCatalogCache.write(view.modelCatalogs,['fixture-gateway','local','antigravity'],fixture.catalog);
    fixture.opening=view.models();
  });
  const dialog=page.locator('.ds-model-dialog[open]'),options=dialog.locator('.model-options');
  await expect(dialog).toBeVisible();await expect(options.locator('input')).toHaveCount(5);
  await expect(dialog.locator('.ds-model-group')).toHaveCount(1);
  expect(await page.evaluate(()=>catalogFixture.calls.filter(row=>row.url.includes('/catalog')).at(-1).url)).toContain('refresh=true');
  for(const theme of ['light','dark']){
    await page.evaluate(value=>document.documentElement.dataset.theme=value,theme);
    const textColor=await page.evaluate(()=>getComputedStyle(document.documentElement).color);
    await expect(options.locator('.model-choice').filter({hasText:'Legacy model'})).toHaveCSS('color',textColor);
    const boxes=await options.locator('.model-choice').evaluateAll(nodes=>nodes.map(node=>{
      const r=node.getBoundingClientRect();return {top:r.top,bottom:r.bottom,width:r.width,height:r.height};
    }));
    for(let i=0;i<boxes.length;i++){
      expect(boxes[i].height).toBeGreaterThanOrEqual(28);
      expect(boxes[i].width).toBeLessThanOrEqual(page.viewportSize().width);
      if(i)expect(boxes[i].top).toBeGreaterThanOrEqual(boxes[i-1].bottom-1);
    }
    expect(await dialog.evaluate(node=>node.scrollWidth<=node.clientWidth)).toBe(true);
    await page.screenshot({path:info.outputPath('catalog-'+theme+'.png')});
  }
  const regular=options.locator('input[value="regular"]');await regular.focus();await regular.press('ArrowDown');
  await expect(options.locator('input[value="legacy"]')).toBeChecked();
  await expect(options.locator('input[value="legacy"]')).toBeFocused();
  await options.getByText('Second planner',{exact:true}).click();
  await expect(options.locator('input[value="planner-b"]')).toBeChecked();
  await page.evaluate(async()=>{catalogFixture.resolve({...catalogFixture.catalog,models:catalogFixture.catalog.models.filter(row=>row.id!=='planner-b'),cache:{identity:'fixture-account',updatedAt:Date.now()/1000}});await catalogFixture.opening;});
  await expect(options.locator('input:checked')).toHaveCount(0);await expect(dialog.getByRole('button',{name:'应用到此聊天',exact:true})).toBeDisabled();
  await expect(dialog).toContainText('所选模型已不在目录中');
  await options.getByText('Standard model',{exact:true}).click();await expect(dialog.getByRole('button',{name:'应用到此聊天',exact:true})).toBeEnabled();
  await page.evaluate(()=>catalogFixture.view.modelDialog.close());
  await page.evaluate(()=>{catalogFixture.opening=catalogFixture.view.models();});
  await page.evaluate(async()=>{catalogFixture.reject(Error('synthetic offline'));await catalogFixture.opening;});
  await expect(page.locator('.ds-model-dialog[open] .model-options input[value="regular"]')).toBeChecked();
  await page.evaluate(()=>{catalogFixture.view.modelDialog.close();catalogFixture.opening=catalogFixture.view.models();});
  await page.evaluate(async()=>{catalogFixture.view.contextAccount='different-account';catalogFixture.resolve(catalogFixture.catalog);await catalogFixture.opening;});
  await expect(page.locator('.ds-model-dialog[open]')).toHaveCount(0);
  expect(await page.evaluate(()=>catalogFixture.calls.filter(row=>row.body).length)).toBe(0);
});

test('a native context alias preserves the effort across catalog refresh and apply',async({page})=>{
  await page.goto('/?case=session-menu');
  await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    const root=document.createElement('div');root.className='app';document.body.append(root);
    const fixture=window.claudeSelection={writes:[]};
    const catalog={models:[{id:'code/base',name:'Base',efforts:['low','high'],defaultEffort:'low'}],
      cache:{identity:'account',updatedAt:1},capabilities:{models:true,effort:true,manualModels:true}};
    const session={id:'fixture',status:'idle',title:'Selection',backend:'code',model:'code/base[1m]',effort:'high',
      modelCatalogAlias:{source:'code/base[1m]',id:'code/base'}};
    const view=new DesktopSessionsView({root,select:document.createElement('select'),notify(){},onSelect(){},csrf:()=>'',onUnauthorized(){},request:async(url,body)=>{
      if(body){fixture.writes.push(body);return {status:'accepted'};}
      if(url.includes('/catalog'))return new Promise(resolve=>fixture.refresh=()=>resolve(catalog));
      if(url.includes('/detail'))return {session,modelCatalogIdentity:'account',capabilities:{send:true,...catalog.capabilities},messages:[]};
      return {connected:true,sessions:[session]};
    }});
    view.listCacheIdentity='gateway';view.listCacheHost='local';
    view.setClientStates([{id:'claude',enabled:true,connected:true,historyAvailable:true}]);
    await view.choose('claude');await view.open('fixture');clearTimeout(view.timer);
    BridgeModelCatalogCache.write(view.modelCatalogs,['gateway','local','claude'],catalog);
    fixture.opening=view.models();
  });
  const dialog=page.locator('.ds-model-dialog[open]');
  await expect(dialog.locator('.model-options input[value="code/base"]')).toBeChecked();
  await expect(dialog.locator('.effort-options input[value="high"]')).toBeChecked();
  await page.evaluate(async()=>{claudeSelection.refresh();await claudeSelection.opening;});
  await expect(dialog.locator('.ds-manual-model')).toBeHidden();
  await expect(dialog.locator('.effort-options input[value="high"]')).toBeChecked();
  await dialog.locator('.ds-model-actions .primary').click();
  await expect(dialog).toBeHidden();
  expect(await page.evaluate(()=>claudeSelection.writes)).toEqual([{
    sessionId:'fixture',id:expect.stringMatching(/^[a-f0-9-]{36}$/),model:'code/base',modelCatalogIdentity:'account',effort:'high'
  }]);
});
