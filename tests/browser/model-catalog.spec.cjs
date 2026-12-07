'use strict';
const {test,expect}=require('@playwright/test');

test.beforeEach(async({context,request,baseURL})=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  expect(await(await request.get('/__fixture_health')).json()).toEqual({fixture:'cmb-browser-regression'});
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
