'use strict';
const { test, expect } = require('@playwright/test');

test('SSH list re-entry joins a disconnected desktop once and keeps the visible conversation', async ({page})=>{
  await page.evaluate(()=>{
    currentId='00000000-0000-4000-a000-000000000282';currentHost='remote-ssh-discovered:fixture';
    clientNavigation.provider='codex';
    state={id:currentId,host:currentHost,connected:false,access:{source:'desktop',canReconnect:true}};
    listRows=[{...state,title:'SSH fixture',projectKey:'fixture',projectName:'Fixture',hostLabel:'SSH'}];
    document.getElementById('list-mode').value='recent';
    document.getElementById('app').classList.remove('chat-open');
    window.__rejoins=[];window.__changes=0;
    api=async(url,body)=>{
      if(!String(url).includes('/reconnect'))throw Error('Unexpected request');
      __rejoins.push({url,body});
      return new Promise(resolve=>{window.__connected=()=>resolve({connected:true});});
    };
    workbench.select=()=>{};
    chatTimeline={abort:new AbortController(),meta:state,active:()=>true,sync:{readChange:()=>__changes++}};
    renderList();
  });
  await page.locator('#sessions .session').filter({hasText:'SSH fixture'}).click();
  await page.evaluate(()=>document.querySelector('#sessions .session').click());
  const calls=await page.evaluate(()=>__rejoins);
  expect(calls).toHaveLength(1);
  expect(calls[0].body).toEqual({activate:true,sshDesktop:true});
  await page.evaluate(()=>__connected());
  await expect.poll(()=>page.evaluate(()=>__changes)).toBe(1);
  await expect(page.locator('#message')).toHaveValue('保留草稿与光标');
  await page.evaluate(async()=>{
    for(const source of ['cli','ide','desktop']){
      state.access={source,canReconnect:true,readOnly:source==='desktop'};
      document.querySelector('#sessions .session').click();
    }
    state.access={source:'desktop',canReconnect:true};
    await openChat(currentId,currentHost);
  });
  expect(await page.evaluate(()=>__rejoins.length)).toBe(1);
});

test('SSH list first open reads history while joining a loaded CLI with the same id',async({page})=>{
  await page.evaluate(async()=>{
    await window.BridgeFeatures?.load('chat');
    clientNavigation.provider='codex';
    const id='00000000-0000-4000-a000-000000000284',host='remote-ssh-discovered:fixture';
    const access={source:'cli',readOnly:true,canReconnect:true,canJoinLoadedCli:true};
    listRows=[{id,host,access,title:'First SSH',hostLabel:'SSH'}];
    window.__rejoins=[];window.__changes=0;window.__history=false;
    window.BridgeChatSync=undefined;
    ChatTimeline=class {
      constructor(options){this.active=options.active;this.abort=new AbortController();this.sync={readChange:()=>__changes++};}
      start(){window.__history=true;return new Promise(()=>{});}
    };
    api=async(url,body)=>{
      if(String(url).includes('/reconnect'))__rejoins.push({url,body});
      return {connected:true};
    };
    document.getElementById('list-mode').value='recent';
    document.getElementById('app').classList.remove('chat-open');
    renderList();
  });
  await page.locator('#sessions .session').filter({hasText:'First SSH'}).click();
  await expect.poll(()=>page.evaluate(()=>__changes),{timeout:3000}).toBe(1);
  expect(await page.evaluate(()=>__history)).toBe(true);
  const calls=await page.evaluate(()=>__rejoins);
  expect(calls).toHaveLength(1);
  expect(calls[0].url).toContain('00000000-0000-4000-a000-000000000284');
  expect(calls[0].url).toContain('remote-ssh-discovered%3Afixture');
  expect(calls[0].body).toEqual({sshLoadedCli:true});
});

test('SSH list re-entry only joins the already loaded CLI and never falls back to activation',async({page})=>{
  await page.evaluate(()=>{
    currentId='00000000-0000-4000-a000-000000000283';currentHost='remote-ssh-discovered:fixture';
    clientNavigation.provider='codex';
    state={id:currentId,host:currentHost,connected:false,access:{source:'cli',readOnly:true,canReconnect:true,canJoinLoadedCli:true}};
    listRows=[{...state,title:'Mixed source SSH',hostLabel:'SSH'}];
    document.getElementById('list-mode').value='recent';
    document.getElementById('app').classList.remove('chat-open');
    window.__rejoins=[];window.__changes=0;
    api=async(url,body)=>{
      if(!String(url).includes('/reconnect'))throw Error('Unexpected request');
      __rejoins.push(body);
      return new Promise(resolve=>{window.__finishJoin=resolve;});
    };
    workbench.select=()=>{};
    chatTimeline={abort:new AbortController(),meta:state,active:()=>true,sync:{readChange:()=>__changes++}};
    renderList();
  });
  await page.locator('#sessions .session').filter({hasText:'Mixed source SSH'}).click();
  await page.evaluate(()=>document.querySelector('#sessions .session').click());
  expect(await page.evaluate(()=>__rejoins)).toEqual([{sshLoadedCli:true}]);
  await expect(page.locator('#reconnect')).toBeVisible();
  await expect(page.locator('#reconnect')).toBeDisabled();
  await page.evaluate(()=>__finishJoin({connected:false}));
  await expect(page.locator('#reconnect')).toBeEnabled();
  await page.evaluate(async()=>{
    await openChat(currentId,currentHost);
    state.access.canJoinLoadedCli=false;
    await openListedChat(state);
  });
  expect(await page.evaluate(()=>[__rejoins.length,__changes])).toEqual([1,0]);
  await expect(page.locator('#message')).toHaveValue('保留草稿与光标');
});

test('SSH list timeout restores manual continuation and a slow refresh cannot hide it',async({page})=>{
  await page.evaluate(()=>{
    currentId='00000000-0000-4000-a000-000000000284';currentHost='remote-ssh-discovered:fixture';
    clientNavigation.provider='codex';
    state={id:currentId,host:currentHost,connected:false,access:{source:'cli',readOnly:true,canReconnect:true,canJoinLoadedCli:true}};
    window.__calls=[];window.__aborted=false;window.__reads=0;
    api=async(url,body,signal)=>{
      if(!String(url).includes('/reconnect'))throw Error('Unexpected request');
      __calls.push(body);
      if(__calls.length>1)return {connected:true};
      return new Promise((resolve,reject)=>signal.addEventListener('abort',()=>{__aborted=true;reject(Error('aborted'));}));
    };
    chatTimeline={abort:new AbortController(),meta:state,active:()=>true,sync:{readChange:()=>{__reads++;return new Promise(()=>{});}}};
    const original=setTimeout;
    window.setTimeout=(fn,ms,...args)=>original(fn,ms>=20000?30:ms,...args);
    void connectOpenedChat(chatTimeline,currentId,currentHost,true);
    window.setTimeout=original;
  });
  const button=page.locator('#reconnect');
  await expect(button).toBeVisible();
  await expect(button).toBeEnabled();
  expect(await page.evaluate(()=>[__calls,__aborted])).toEqual([[{sshLoadedCli:true}],true]);
  await button.click();
  await expect(button).toBeEnabled();
  await page.evaluate(()=>{void connectOpenedChat(chatTimeline,currentId,currentHost,true);});
  await expect(button).toBeEnabled();
  expect(await page.evaluate(()=>[__calls,__reads])).toEqual([[{sshLoadedCli:true},{activate:true},{sshLoadedCli:true}],2]);
});

async function focusWithPrediction(page, status = 'ready', stub = true) {
  await page.evaluate(({status, stub}) => {
    currentId = '00000000-0000-4000-a000-000000000282';
    currentHost = 'local';
    state = {id: currentId, connected: true, status: 'idle', access: {canSend: true},
      requests: [], composerPrediction: {sourceTurnId: 'turn-1', id: 'a'.repeat(24), status}, draftAccountIdentity: 'synthetic'};
    const input = document.getElementById('message');
    input.disabled = false;
    input.value = '';
    attachments.rows = [];
    codexQuotes?.reset();
    window.__predictionCalls = [];
    if (stub) api = async (url, body) => {
      if (url === '/api/suggestion-prompt') {
        window.__promptChecks ??= [];
        window.__promptChecks.push(body);
        return window.__promptResult || {prompt:'Gateway fixture',source:'gateway',revision:'initial'};
      }
      window.__predictionCalls.push({url, body});
      return body?.generate ? {pending: true} : {text: '帮我运行测试'};
    };
    composerToolbar.requestSync();
  }, {status, stub});
  const input = page.locator('#message');
  await input.focus();
  if (status === 'ready') await expect(input).toHaveAttribute('placeholder', '帮我运行测试');
  await expect(input).toHaveValue('');
  return input;
}

for (const manual of [false, true]) {
  test(`${manual ? 'manual' : 'native'} prediction survives reload and Tab only fills the empty draft`, async ({page}) => {
    const open = async () => {
      await page.evaluate(() => { listIdentity = 'viewer'; draftGateway = 'gateway'; });
      return focusWithPrediction(page, manual ? 'available' : 'ready');
    };
    const reload = async () => {
      await page.reload();
      await setupToolbar(page);
      return open();
    };
    const chatCalls = () => page.evaluate(() => __predictionCalls.filter(call => call.url !== '/api/accounts'));
    const before = await open();
    if (manual) {
      await page.evaluate(async () => {
        api = async () => ({text: '帮我运行测试'});
        await composerToolbar.prediction.generate();
      });
      await expect(before).toHaveAttribute('placeholder', '帮我运行测试');
    }
    const input = await reload();
    await expect(input).toHaveAttribute('placeholder', '帮我运行测试');
    expect(await chatCalls()).toEqual([]);
    await input.press('Shift+Tab');
    await expect(input).not.toBeFocused();
    await expect(input).toHaveValue('');
    await input.focus();
    await input.press('Tab');
    await expect(input).toBeFocused();
    await expect(input).toHaveValue('帮我运行测试');
    expect(await chatCalls()).toEqual([]);
    await input.press('Tab');
    await expect(input).not.toBeFocused();
    await input.fill('帮我运行测试，看看结果');
    await input.fill('');
    await expect(input).toHaveAttribute('placeholder', '帮我运行测试');
    expect(await chatCalls()).toEqual([]);
    await input.press('Escape');
    await page.reload();
    await setupToolbar(page);
    await page.evaluate(() => { listIdentity = 'viewer'; draftGateway = 'gateway'; });
    await focusWithPrediction(page, 'available');
    await page.evaluate(() => {
      state.composerPrediction.status = 'ready';
      composerToolbar.prediction.sync();
    });
    expect(await page.evaluate(() => composerToolbar.prediction.scope())).toBeNull();
    await expect(page.locator('#message')).not.toHaveAttribute('placeholder', '帮我运行测试');
    expect(await chatCalls()).toEqual([]);
  });
}

test('manual prediction requires the verified gateway, account, chat, turn and live reference', async ({page}) => {
  await page.evaluate(() => { listIdentity = 'viewer'; draftGateway = 'gateway'; });
  await focusWithPrediction(page, 'available');
  await page.evaluate(async () => {
    api = async () => ({text: '当前会话的建议'});
    await composerToolbar.prediction.generate();
  });
  await page.reload();
  await setupToolbar(page);
  await page.evaluate(() => { listIdentity = 'viewer'; draftGateway = 'other'; });
  const input = await focusWithPrediction(page, 'available');
  const status = await page.evaluate(() => {
    const prediction = composerToolbar.prediction;
    const current = () => { prediction.sync(); return prediction.text; };
    const results = [current()];
    draftGateway = 'gateway';
    state.draftAccountIdentity = 'second';
    results.push(current());
    state.draftAccountIdentity = 'synthetic';
    const id = currentId;
    state.id = currentId = '00000000-0000-4000-a000-000000000283';
    results.push(current());
    state.id = currentId = id;
    state.composerPrediction.sourceTurnId = 'turn-2';
    results.push(current());
    state.composerPrediction.sourceTurnId = 'turn-1';
    state.composerPrediction.id = 'b'.repeat(24);
    results.push(current());
    return results;
  });
  expect(status).toEqual(['', '', '', '', '']);
  await input.press('Tab');
  await expect(input).not.toBeFocused();
  await expect(input).toHaveValue('');
  await page.evaluate(() => {
    state.composerPrediction.id = 'a'.repeat(24);
    composerToolbar.prediction.sync();
  });
  await expect(input).toHaveAttribute('placeholder', '当前会话的建议');
});

test('Shift+Space inserts a literal space when a Codex prediction is visible', async ({ page }) => {
  const input = await focusWithPrediction(page);
  await input.press('Shift+Space');
  await expect(input).toHaveValue(' ');
});

test('Codex prediction accepts a soft keyboard space into the draft without sending', async ({ page }) => {
  const input = await focusWithPrediction(page);
  const accepted = await input.evaluate(el => !el.dispatchEvent(new InputEvent('beforeinput', {
    bubbles: true, cancelable: true, inputType: 'insertText', data: ' ',
  })));
  expect(accepted).toBe(true);
  await expect(input).toHaveValue('帮我运行测试');
  await input.press('Space');
  await expect(input).toHaveValue('帮我运行测试 ');
  const calls = await page.evaluate(() => window.__predictionCalls);
  expect(calls.every(call => call.url.includes('/prediction?'))).toBe(true);
  expect(calls.map(call => call.body)).toEqual([
    {sourceTurnId: 'turn-1', predictionId: 'a'.repeat(24), generate: false}]);
});

async function configurablePrediction(page) {
  await focusWithPrediction(page, 'available');
  await page.evaluate(()=>{
    Object.assign(state,{provider:'openai',model:'thread-model'});
    state.composerPrediction.options=1;
    window.__modelReads=0;
    loadCatalogKind=async()=>{window.__modelReads++;return {models:[
      {id:'thread-model',name:'聊天模型',efforts:['low','high']},
      {id:'other-model',name:'建议模型 B',efforts:['adaptive-v2','max']},
    ]};};
    composerToolbar.requestSync();
  });
}

test('running turns hide suggestions everywhere and keep disabled tool tiles single-line',async({page})=>{
  const input=await focusWithPrediction(page);
  const menu=page.locator('#composer .toolbar-more'),panel=page.locator('.toolbar-menu[open]');
  await menu.click();
  await expect(panel.locator('.toolbar-prediction')).toBeVisible();
  await page.evaluate(()=>{
    state.status='active';
    composerToolbar.workMode.disabled=true;
    composerToolbar.workMode.hidden=false;
    composerToolbar.workMode.title='补充内容沿用当前任务模式';
    composerToolbar.requestSync();
  });
  await expect(input).not.toHaveAttribute('placeholder','帮我运行测试');
  await expect(panel.locator('.toolbar-prediction')).toHaveCount(0);
  await expect(panel.locator('.toolbar-suggestion-settings')).toBeHidden();
  await expect(panel.locator('.toolbar-menu-tool small')).toHaveCount(0);
  for(const name of ['plan','goal']){
    const tile=panel.locator('[data-menu-tool="'+name+'"]');
    await expect(tile).toBeDisabled();
    await expect(tile).toHaveAttribute('aria-description',/./);
    await expect(tile).not.toContainText('补充内容沿用当前任务模式');
  }
  await test.info().attach('running-tools',{contentType:'image/png',body:await panel.screenshot()});
  await page.keyboard.press('Escape');
  await page.evaluate(()=>{
    const layout=structuredClone(composerToolbar.layout);
    layout.more=layout.more.filter(id=>id!=='prediction');layout.bottomRight.push('prediction');
    composerToolbar.preferences.update({layout,display:{...composerToolbar.display,prediction:'icon'}});
  });
  const placed=page.locator('#composer [data-composer-tool="prediction"]');
  await expect(placed).toBeHidden();
  await page.evaluate(()=>{
    state.status='idle';state.requests=[{method:'approval'}];
    composerToolbar.requestSync();
  });
  await expect(placed).toBeHidden();
  await page.evaluate(()=>{
    state.requests=[];state.composerPrediction={id:'b'.repeat(24),sourceTurnId:'turn-2',status:'available'};
    composerToolbar.requestSync();
  });
  await expect(placed).toBeVisible();
  await expect(placed).toHaveAttribute('aria-label','生成输入建议');
  expect(await page.evaluate(()=>__predictionCalls.map(c=>c.body.generate))).toEqual([false]);
});

test('starting a turn invalidates a late manual suggestion without changing the draft',async({page})=>{
  const input=await focusWithPrediction(page,'available',false);
  await page.evaluate(()=>{
    api=async(url,body)=>new Promise(resolve=>{
      __predictionCalls.push(body);
      window.finishPrediction=()=>resolve({text:'上一轮建议'});
    });
    void composerToolbar.prediction.activate();
  });
  await expect.poll(()=>page.evaluate(()=>typeof finishPrediction)).toBe('function');
  await page.evaluate(()=>{
    state.status='active';composerToolbar.requestSync();
    finishPrediction();
  });
  await input.fill('下一条消息');
  await page.evaluate(()=>{state.status='idle';composerToolbar.requestSync();});
  await expect(input).toHaveValue('下一条消息');
  await input.fill('');
  await page.locator('#composer .toolbar-more').click();
  await expect(page.locator('.toolbar-menu[open] .toolbar-prediction')).toHaveText('生成输入建议');
  await expect(input).not.toHaveAttribute('placeholder','上一轮建议');
  expect(await page.evaluate(()=>__predictionCalls.length)).toBe(1);
});

test('native suggestion settings are lazy and only explicit generation sends the verified owner',async({page})=>{
  await configurablePrediction(page);
  const menu=page.locator('#composer .toolbar-more');
  await menu.click();
  await expect(page.locator('.toolbar-menu[open] .toolbar-suggestion-settings')).toContainText('跟随原生配置');
  await test.info().attach('menu-preview',{contentType:'image/png',body:await page.locator('.toolbar-menu[open]').screenshot()});
  await page.locator('.toolbar-menu[open] .toolbar-suggestion-settings').click();
  const settings=page.locator('.suggestion-settings[open]');
  await expect(settings.getByRole('button',{name:'跟随原生配置'})).toHaveAttribute('aria-pressed','true');
  await expect(settings.locator('select').first()).toBeHidden();
  await settings.getByRole('button',{name:'保存'}).click();
  expect(await page.evaluate(()=>[__modelReads,__predictionCalls.length])).toEqual([0,0]);
  await menu.click();await page.locator('.toolbar-menu[open] .toolbar-prediction').click();
  expect(await page.evaluate(()=>__predictionCalls.map(c=>c.body))).toEqual([{
    generate:true,sourceTurnId:'turn-1',predictionId:'a'.repeat(24),options:{mode:'native',account:'synthetic'},
  }]);
});

test('custom suggestion settings follow model capabilities, placement and account boundaries',async({page})=>{
  await configurablePrediction(page);
  const menu=page.locator('#composer .toolbar-more');
  const settings=page.locator('.suggestion-settings[open]');
  const open=async()=>{await menu.click();await page.locator('.toolbar-menu[open] .toolbar-suggestion-settings').click();await expect(settings).toBeVisible();};
  await open();
  await settings.getByRole('button',{name:'自定义'}).click();
  const model=settings.getByLabel('建议模型'),effort=settings.getByLabel('思考强度'),prompt=settings.getByLabel('提示词');
  await effort.selectOption('high');await model.selectOption('other-model');
  await expect(effort).toHaveValue('');await expect(effort.locator('[value="high"]')).toHaveCount(0);
  await effort.selectOption('adaptive-v2');
  await prompt.fill('用最简短的中文建议下一步。\n只写一句。');
  await test.info().attach('custom-suggestion-settings',{contentType:'image/png',body:await settings.screenshot()});
  expect(await settings.evaluate(node=>node.scrollWidth<=node.clientWidth)).toBeTruthy();
  expect(await settings.locator('select:visible, button:visible').evaluateAll(nodes=>nodes.every(n=>n.getBoundingClientRect().height>=44))).toBeTruthy();
  expect((await settings.locator('h2').boundingBox()).height).toBeLessThan(32);
  await settings.getByRole('button',{name:'保存'}).click();
  expect(await page.evaluate(()=>[__modelReads,__predictionCalls.length,state.model,
    JSON.stringify(composerToolbar.preferences.value).includes('最简短')])).toEqual([1,0,'thread-model',false]);
  await page.evaluate(()=>document.documentElement.dataset.theme='dark');
  await open();await expect(prompt).toHaveValue(/最简短/);await expect(effort).toHaveValue('adaptive-v2');
  await test.info().attach('custom-suggestion-dark',{contentType:'image/png',body:await settings.screenshot()});
  await page.evaluate(()=>{state.draftAccountIdentity='switched';composerToolbar.requestSync();});
  await expect(settings).toHaveCount(0);
  await open();await settings.getByRole('button',{name:'自定义'}).click();
  await expect(prompt).toHaveValue('Gateway fixture');await settings.getByRole('button',{name:'取消'}).click();
  await page.evaluate(()=>{
    state.draftAccountIdentity='synthetic';
    const layout=structuredClone(composerToolbar.layout);
    layout.more=layout.more.filter(id=>id!=='prediction');layout.topLeft.unshift('prediction');
    composerToolbar.preferences.update({layout,display:{...composerToolbar.display,prediction:'icon'}});
  });
  const placed=page.locator('#composer .toolbar-top [data-composer-tool="prediction"]');
  await expect(placed).toBeVisible();await expect(placed).toHaveAttribute('aria-label','生成输入建议');
  const draft=page.locator('#message');
  for(const text of [' ', '已有草稿']){
    await draft.fill(text);
    await expect(placed).toBeHidden();
    await page.evaluate(()=>composerToolbar.prediction.activate());
    await expect(draft).toHaveValue(text);
  }
  expect(await page.evaluate(()=>__predictionCalls)).toEqual([]);
  await draft.fill('');
  await draft.dispatchEvent('compositionstart');
  await expect(placed).toBeHidden();
  await draft.dispatchEvent('compositionend');
  await expect(placed).toBeVisible();
  await placed.click();
  expect(await page.evaluate(()=>__predictionCalls.map(c=>c.body.options))).toEqual([{
    mode:'custom',account:'synthetic',model:'other-model',effort:'adaptive-v2',prompt:'用最简短的中文建议下一步。\n只写一句。',
  }]);
  await page.evaluate(()=>{state.composerPrediction.status='ready';composerToolbar.requestSync();});
  await expect(placed).toHaveAttribute('aria-label','采用建议');
  await placed.click();await expect(page.locator('#message')).toHaveValue('帮我运行测试');
  await expect(placed).toBeHidden();
  expect(await page.evaluate(()=>__predictionCalls.map(c=>c.body.generate))).toEqual([true,false]);
  expect(await page.evaluate(()=>__predictionCalls[1].body.options)).toBeUndefined();
});

test('default prompt tracks changes while drafts, custom settings and legacy blanks remain independent',async({page})=>{
  await configurablePrediction(page);
  await page.evaluate(()=>{
    window.__promptResult={source:'codex',revision:'A',prompt:'A default',checkAfter:300,gateway:{prompt:'Old default'}};
  });
  const dialog=page.locator('.suggestion-settings[open]'),prompt=dialog.locator('textarea');
  const click=name=>dialog.getByRole('button',{name,exact:true}).click();
  const open=async()=>{
    await page.locator('#composer .toolbar-more').click();
    await page.locator('.toolbar-menu[open] .toolbar-suggestion-settings').click();
    await click('自定义');
  };
  await open();
  await expect(prompt).toHaveValue('A default');
  await dialog.getByLabel('建议模型').selectOption('other-model');
  await dialog.getByLabel('思考强度').selectOption('adaptive-v2');
  await prompt.fill('my draft');
  await page.evaluate(()=>Object.assign(__promptResult,{revision:'B',prompt:'New default'}));
  await click('检查更新');
  await expect(prompt).toHaveValue('my draft');
  await click('对比');
  await expect(dialog.locator('.suggestion-comparison')).toContainText('New default');
  await click('保留我的');
  await click('保存');
  await open();
  await expect(prompt).toHaveValue('my draft');
  await expect(dialog).not.toContainText('默认提示词有更新');
  await page.evaluate(()=>__promptResult.revision='C');
  await click('检查更新');
  await click('对比');
  await click('采用并跟随更新');
  await expect(prompt).toHaveValue('New default');
  await click('保存');
  const read=()=>page.evaluate(()=>{
    const p=composerToolbar.prediction,scope=p.context(true);
    return [p.options(scope),localStorage.getItem(scope.settingsKey),__predictionCalls.length];
  });
  const [options,saved,calls]=await read();
  expect(options).toEqual({account:'synthetic',mode:'custom',model:'other-model',effort:'adaptive-v2',prompt:'',followPrompt:true});
  expect(saved).not.toContain('New default');
  expect(calls).toBe(0);
  await page.evaluate(()=>{
    localStorage.setItem(composerToolbar.prediction.context(true).settingsKey,
      JSON.stringify({mode:'custom',model:'',effort:'',prompt:''}));
  });
  await open();
  await expect(prompt).toHaveValue('Old default');
  await click('保存');
  expect((await read())[0]).not.toHaveProperty('followPrompt');
});

test('default prompt ignores stale reads and stops refreshing on hide and close',async({page})=>{
  await configurablePrediction(page);
  await page.evaluate(()=>{
    window.__promptChecks=[];
    api=async(url,body,signal)=>{
      if(url!=='/api/suggestion-prompt')throw Error();
      __promptChecks.push([body,signal]);
      if(__promptChecks.length===1)return new Promise(resolve=>window.__resolve=resolve);
      return {source:'codex',revision:'r',prompt:'latest',checkAfter:300,gateway:{prompt:'legacy'}};
    };
  });
  const dialog=page.locator('.suggestion-settings[open]');
  await page.locator('#composer .toolbar-more').click();
  await page.locator('.toolbar-menu[open] .toolbar-suggestion-settings').click();
  await dialog.getByRole('button',{name:'自定义'}).click();
  await dialog.locator('textarea').fill('write before first read');
  await page.evaluate(()=>__resolve({source:'codex',revision:'a',prompt:'late default',checkAfter:300}));
  await expect(dialog.locator('textarea')).toHaveValue('write before first read');
  await dialog.getByRole('button',{name:'恢复默认提示词'}).click();
  const foreground=active=>page.evaluate(value=>{
    window.BridgeChatForeground=value;
    dispatchEvent(new Event('bridge-chat-foreground'));
  },active);
  await foreground(false);
  await foreground(true);
  await expect(dialog.locator('textarea')).toHaveValue('latest');
  await dialog.getByRole('button',{name:'取消'}).click();
  await expect(dialog).toHaveCount(0);
  await foreground(true);
  expect(await page.evaluate(()=>__promptChecks.length)).toBe(2);
});

test('prediction generation requires one explicit action and waits for a live update', async ({page}) => {
  const input = await focusWithPrediction(page, 'available');
  await input.blur();
  await input.focus();
  await page.waitForTimeout(750);
  expect(await page.evaluate(() => __predictionCalls)).toEqual([]);
  const menu = page.locator('#composer .toolbar-more');
  await menu.click();
  const action = page.locator('.toolbar-menu[open] .toolbar-prediction');
  await expect(action).toBeVisible();
  await expect(action).toHaveText('生成输入建议');
  await expect(action.locator('small')).toBeHidden();
  await action.click();
  await page.evaluate(() => {
    state.composerPrediction.status = 'pending';
    composerToolbar.requestSync();
  });
  await page.waitForTimeout(1350);
  expect(await page.evaluate(() => __predictionCalls.map(c => c.body.generate))).toEqual([true]);
  await page.evaluate(() => {
    state.composerPrediction = {sourceTurnId: 'turn-1', id: 'b'.repeat(24), status: 'ready'};
    composerToolbar.requestSync();
  });
  await expect(input).toHaveAttribute('placeholder', '帮我运行测试');
  await input.fill('这是我自己的草稿');
  await input.fill('');
  await input.focus();
  await expect(input).toHaveAttribute('placeholder', '帮我运行测试');
  await menu.click();
  await expect(action).toHaveText('采用建议');
  await action.click();
  await expect(input).toHaveValue('帮我运行测试');
  expect(await page.evaluate(() => __predictionCalls.map(c => c.body.generate))).toEqual([true, false]);
});

test('a pending read is distinct from spending quota and waits for an idle writable session', async ({page}) => {
  const input = await focusWithPrediction(page, 'available');
  expect(await page.evaluate(() => {
    state.composerPrediction.status = 'ready';
    for (const update of [{goal: {status: 'active'}}, {connecting: true}, {status: 'active'},
                          {requests: [{id: 'approval'}]}, {access: {readOnly: true, canSend: false}}]) {
      const original = state;
      state = {...state, ...update};
      const eligible = composerToolbar.prediction.scope();
      state = original;
      if (eligible) return false;
    }
    api = (url, body) => {
      __predictionCalls.push({url, body});
      return new Promise(resolve => { window.__finishSuggestion = resolve; });
    };
    composerToolbar.requestSync();
    return true;
  })).toBe(true);
  await page.locator('#composer .toolbar-more').click();
  const item = page.locator('.toolbar-menu[open] .toolbar-prediction');
  await expect(item).toContainText('正在读取建议');
  await expect(item).toBeDisabled();
  await page.evaluate(() => __finishSuggestion({text: '已有内容'}));
  await expect(item).toContainText('采用建议');
  await item.click();
  await expect(input).toHaveValue('已有内容');
  expect(await page.evaluate(() => __predictionCalls.map(c => c.body.generate))).toEqual([false]);
});

test('a failed suggestion read preserves connectivity and retries only the read on demand', async ({page}) => {
  const input = await focusWithPrediction(page, 'available', false);
  const flags = [];
  await page.route('**/api/sessions/*/prediction**', async route => {
    flags.push(route.request().postDataJSON().generate);
    if (flags.length === 1) return route.abort('timedout');
    return route.fulfill({json: {text: '帮我运行测试'}});
  });
  await page.evaluate(() => {
    window.__unreachable = 0;
    window.BridgeMobileHandoff = {unreachable() { window.__unreachable++; }};
    state.composerPrediction.status = 'ready';
    composerToolbar.requestSync();
  });
  await expect.poll(() => flags.length).toBe(1);
  await input.blur();
  await input.focus();
  await page.locator('#composer .toolbar-more').click();
  const retry = page.locator('.toolbar-menu[open] .toolbar-prediction');
  await expect(retry).toContainText('重新读取建议');
  await retry.click();
  await expect(input).toHaveAttribute('placeholder', '帮我运行测试');
  await expect(input).toHaveValue('');
  expect(flags).toEqual([false, false]);
  expect(await page.evaluate(() => [state.connected, window.__unreachable])).toEqual([true, 0]);
});

test('native background, old adapters and other agents make no prediction requests', async ({page}) => {
  const input = await focusWithPrediction(page, 'available');
  await page.evaluate(() => {
    window.BridgeChatForeground = false;
    window.dispatchEvent(new CustomEvent('bridge-chat-foreground', {detail: {foreground: false}}));
    state.composerPrediction.status = 'ready';
    composerToolbar.requestSync();
  });
  await page.waitForTimeout(100);
  expect(await page.evaluate(() => __predictionCalls)).toEqual([]);
  await page.evaluate(() => {
    window.BridgeChatForeground = true;
    window.dispatchEvent(new CustomEvent('bridge-chat-foreground', {detail: {foreground: true}}));
  });
  await expect(input).toHaveAttribute('placeholder', '帮我运行测试');
  await page.evaluate(() => {
    delete state.composerPrediction;
    state.predictionTurnId = 'old';
    composerToolbar.requestSync();
  });
  await expect(input).not.toHaveAttribute('placeholder', '帮我运行测试');
  await page.locator('#composer .toolbar-more').click();
  await expect(page.locator('.toolbar-menu[open] .toolbar-prediction')).toHaveCount(0);
  expect(await page.evaluate(() => {
    for (const provider of ['claude', 'gemini', 'deepseek', 'antigravity', 'zcode']) {
      clientNavigation.provider = provider;
      state.composerPrediction = {sourceTurnId: 'turn-1', id: 'a'.repeat(24), status: 'ready'};
      composerToolbar.prediction.sync();
      if (composerToolbar.prediction.text) return provider;
    }
    return __predictionCalls.map(c => c.body.generate);
  })).toEqual([false]);
});

test('IME process key followed by a plain space does not accept a prediction', async ({page}) => {
  const input = await focusWithPrediction(page);
  const accepted = await input.evaluate(el => {
    el.dispatchEvent(new KeyboardEvent('keydown', {bubbles:true, key:'Process', code:'Space',
      keyCode:229, isComposing:true}));
    return !el.dispatchEvent(new InputEvent('beforeinput', {
      bubbles:true, cancelable:true, inputType:'insertText', data:' ',
    }));
  });
  expect(accepted).toBe(false);
  await expect(input).toHaveValue('');
});

test('native continuation uses the empty composer without clearing a later draft', async ({ page }) => {
  await page.evaluate(() => {
    currentId='00000000-0000-4000-a000-000000000281';currentHost='local';
    state={id:currentId,connected:true,status:'idle',provider:'fixture',draftAccountIdentity:'synthetic',
      access:{canSend:true},capabilities:{resumeTask:true},resumeTurnId:'interrupted-turn'};
    window.__nativeResumeCalls=[];
    api=async(url,body)=>{
      if(!String(url).includes('/continue-task'))throw Error('Unexpected synthetic continuation request');
      __nativeResumeCalls.push({url,body});
      return new Promise(resolve=>{window.__finishNativeResume=resolve;});
    };
    document.getElementById('message').value='';
    document.getElementById('send').disabled=false;
    document.getElementById('send-mode').disabled=false;
    attachments.rows=[];codexQuotes?.reset();
    composerToolbar.submitControl.sync();
  });
  await expect(page.locator('#send')).toHaveAccessibleName(/继续任务|Resume task/);
  await page.locator('#send').click();
  await expect.poll(()=>page.evaluate(()=>__nativeResumeCalls.length)).toBe(1);
  await page.locator('#message').fill('保留后来输入的草稿');
  await page.evaluate(()=>__finishNativeResume({status:'unknown'}));
  await expect(page.locator('#send-error')).toContainText(/尚未确认|unconfirmed/);
  await expect(page.locator('#message')).toHaveValue('保留后来输入的草稿');
  const call=await page.evaluate(()=>__nativeResumeCalls[0]);
  expect(Object.keys(call.body).sort()).toEqual(['id','turnId']);
  expect(call.body.turnId).toBe('interrupted-turn');
});

test('mark all as read directly on the list clears offline dots and preserves running and next turn badges',async({page})=>{
  await page.evaluate(()=>{
    document.getElementById('app').classList.remove('chat-open');
    clientNavigation.provider='codex';clientNavigation.codexEntry=null;
    clientNavigation.request=async(url,body)=>{
      if(!body)return {streamId:'stream',cursor:15};
      window.__markRead={url,body};
    };
    const running={host:'local',id:'running',status:'active',turnId:'r',turnStatus:'inProgress',connected:true};
    sessionActivity.update([running,{...running,id:'done'},{...running,id:'offline'}]);
    sessionActivity.update([{...running,id:'done',status:'idle',turnStatus:'completed'},{...running,id:'offline',connected:false}]);
    listRows=['running','done','offline'].map(id=>({id,title:id,host:'local'}));
    document.getElementById('list-mode').value='recent';
    renderList();
    window.__markRead=null;
    clientNavigation.acknowledgeList('codex',{notificationRead:{streamId:'stream',cursor:9}});
    clientNavigation.acknowledgeList('codex',{notificationRead:{streamId:'stream',cursor:12}});
  });
  const read=page.locator('.list-heading #mark-all-read');
  await expect(read).toBeVisible({timeout:2000});
  await expect(read).toHaveAccessibleName(/全部已读|Mark all as read/);
  await page.evaluate(()=>{
    document.documentElement.classList.add('bridge-mobile');
    document.getElementById('computer-name').textContent='A long computer name';
  });
  const viewport=page.viewportSize();
  if(viewport.width<500)await page.setViewportSize({...viewport,width:320});
  const bounds=await read.evaluate(button=>{
    const heading=button.closest('.list-heading').getBoundingClientRect();
    const read=button.getBoundingClientRect(),create=document.getElementById('new-chat').getBoundingClientRect();
    return [read.left>=heading.left,read.height>=44,read.right<=create.left,create.right<=heading.right-47];
  });
  expect(bounds).toEqual([true,true,true,true]);
  await page.setViewportSize(viewport);
  await page.evaluate(()=>document.documentElement.classList.remove('bridge-mobile'));
  await expect(page.locator('#sessions .session-indicator.unknown')).toHaveCount(1);
  await read.click();
  await expect(read).toBeHidden();
  await expect(page.locator('#sessions .session-indicator.unknown')).toHaveCount(0);
  await expect(page.locator('#sessions .session-indicator.running')).toHaveCount(1);
  expect(await page.evaluate(()=>[sessionActivity.indicator('local|done'),sessionActivity.indicator('local|running')?.kind,
    window.__markRead?.body])).toEqual([null,'running',{provider:'codex',entry:'codex',through:15,streamId:'stream'}]);
  expect(await page.evaluate(()=>{
    sessionActivity.update([{host:'local',id:'done',status:'idle',turnId:'next',turnStatus:'completed',connected:true}]);
    renderActivity();
    return sessionActivity.indicator('local|done')?.kind;
  })).toBe('completed');
  await expect(read).toBeVisible();
  await page.evaluate(()=>{sessionActivity.read('local|done');renderActivity();});
  await expect(read).toBeHidden();
});

test('mark all as read follows the selected list and ignores live approvals and running tasks',async({page})=>{
  const read=page.locator('#mark-all-read');
  await page.evaluate(()=>{
    document.getElementById('app').classList.remove('chat-open');
    clientNavigation.provider='codex';clientNavigation.codexEntry=null;
    const running={host:'local',id:'only',title:'Only task',status:'active',turnId:'r',turnStatus:'inProgress',connected:true};
    const other={...running,host:'codex:'+'a'.repeat(32)};
    sessionActivity.update([running,other]);
    sessionActivity.update([{...other,connected:false}]);
    document.getElementById('list-mode').value='recent';
    listRows=[running];renderList();
    window.__testOther=other;
  });
  await expect(read).toBeHidden();
  await page.evaluate(()=>{clientNavigation.codexEntry=__testOther.host;listRows=[__testOther];renderList();});
  await expect(read).toBeVisible();
  await page.evaluate(()=>{
    clientNavigation.provider=desktopSessions.provider='claude';
    desktopSessions.rows=[{id:'task',title:'Task',status:'active',requests:[{}]}];
    desktopSessions.updateActivity(desktopSessions.rows);
    desktopSessions.renderList();
  });
  await expect(read).toBeHidden();
  await page.evaluate(()=>{desktopSessions.updateActivity(desktopSessions.rows,false);desktopSessions.renderIndicators();});
  await expect(read).toBeVisible();
  await read.click();
  await expect(read).toBeHidden();
  expect(await page.evaluate(()=>sessionActivity.indicator(__testOther.host+'|only')?.kind)).toBe('unknown');
});

test.beforeEach(async ({ page, context, baseURL }) => {
  await context.route('**/*', (route) =>
    new URL(route.request().url()).origin === baseURL ? route.continue() : route.abort(),
  );
  await page.goto('/?case=success');
  await setupToolbar(page);
});
async function setupToolbar(page) {
  await page.waitForFunction(() => document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(() => {
    document.getElementById('login').hidden = true;
    document.getElementById('app').hidden = false;
    document.getElementById('app').classList.add('chat-open');
    document.getElementById('welcome').hidden = true;
    document.getElementById('chat').hidden = false;
    window.__toolbarTest = {
      main: composerToolbar,
      other: desktopSessions.toolbar,
      model: document.getElementById('model-button'),
      select: document.getElementById('send-mode'),
    };
    const input = document.getElementById('message');
    input.value = '保留草稿与光标';
    input.setSelectionRange(2, 4);
  });
}
async function edit(page, select = true) {
  await page.locator('#composer .toolbar-more').click();
  await page.locator('.toolbar-menu[open] .toolbar-edit-button').click();
  await expect(page.locator('.toolbar-editor')).toBeVisible();
  if (select) await page.locator('.toolbar-editor [data-drag-tool=model]').click();
}
async function drag(page, id, zone, first = false) {
  const source = page.locator('.toolbar-editor[open] [data-drag-tool=' + id + ']'),
    target = page.locator('.toolbar-editor[open] [data-drop-zone=' + zone + ']');
  await source.scrollIntoViewIfNeeded();
  const from = await source.boundingBox();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.waitForTimeout(380);
  const to = await target.boundingBox();
  await page.mouse.move(to.x + (first ? 8 : to.width - 8), to.y + to.height / 2, { steps: 8 });
  await expect(page.locator('.toolbar-drop-marker')).toHaveCount(1);
  await page.mouse.up();
  await expect(target.locator('[data-drag-tool=' + id + ']')).toHaveCount(1);
}
test('layout presets switch rows, synchronize composers and allow further customization', async ({
  page,
}) => {
  await expect(page.locator('dialog.toolbar-menu')).toHaveCount(0);
  const editorCSS = page.waitForResponse((response) =>
    new URL(response.url()).pathname === '/composer-toolbar-editor.css' && response.ok(),
  );
  await page.evaluate(() =>
    __toolbarTest.main.preferences.update({
      followUpMode: 'steer',
      display: { permissions: 'hidden' },
    }),
  );
  await edit(page);
  await editorCSS;
  const editor = page.locator('.toolbar-editor'),
    preset = (id) => editor.locator('[data-composer-preset=' + id + ']');
  for (const id of ['single', 'default']) {
    if (id === 'default') {
      page.once('dialog', (dialog) => dialog.accept());
      await editor.getByRole('button', { name: '双栏默认', exact: true }).click();
    } else {
      page.once('dialog', (dialog) => dialog.accept());
      await preset(id).click();
      await expect(preset(id)).toHaveAttribute('aria-pressed', 'true');
    }
    expect(
      await page.evaluate((id) => {
        const { main, other } = __toolbarTest,
          expected = composerPreset(id);
        return (
          JSON.stringify(main.layout) === JSON.stringify(expected.layout) &&
          JSON.stringify(other.layout) === JSON.stringify(expected.layout) &&
          main.followUpMode === 'steer'
        );
      }, id),
    ).toBe(true);
    await expect(page.locator('#composer .toolbar-top'))[
      id === 'single' ? 'toBeHidden' : 'toBeVisible'
    ]();
    if (id === 'single') {
      expect(
        await editor
          .locator('[data-drop-zone=bottomRight] [data-drag-tool]')
          .evaluateAll((nodes) => nodes.map((node) => node.dataset.dragTool)),
      ).toEqual(['context', 'attachments']);
      await expect(editor.locator('[data-drag-tool=collapse]')).toHaveClass(/toolbar-drag-hidden/);
    }
    await expect(page.locator('#message')).toHaveValue('保留草稿与光标');
  }
  const before = await page.evaluate(() => JSON.stringify(composerToolbar.preferences.value));
  page.once('dialog', (dialog) => {
    expect(dialog.type()).toBe('confirm');
    expect(dialog.message()).toBe('恢复单栏默认布局和显示方式？');
    return dialog.dismiss();
  });
  await preset('single').click();
  expect(await page.evaluate(() => JSON.stringify(composerToolbar.preferences.value))).toBe(before);
  page.once('dialog', (dialog) => dialog.accept());
  await preset('single').click();
  await editor.locator('[data-drag-tool=permissions]').click();
  await editor.locator('[data-display-choice=both]').click();
  await expect(preset('single')).toHaveAttribute('aria-pressed', 'false');
  await page.reload();
  await page.waitForFunction(() => document.getElementById('bootstrap-status')?.hidden);
  expect(
    await page.evaluate(
      () =>
        composerToolbar.layout.topLeft.length === 0 &&
        composerToolbar.display.permissions === 'both' &&
        composerToolbar.followUpMode === 'steer',
    ),
  ).toBe(true);
});

test('independent send mode defaults to More, moves to a toolbar and shares the merged selection', async ({
  page,
}) => {
  await page.evaluate(() => {
    const t = __toolbarTest.main;
    t.controls.sendMode.disabled = false;
    for (const option of t.controls.sendMode.options) option.disabled = false;
    t.submitControl.getState = () => ({ running: true, hasDraft: true });
    t.sync();
  });
  await page.locator('#composer .toolbar-more').click();
  await page.locator('[data-menu-tool=sendMode]').click();
  await expect(page.locator('.toolbar-choice-option:visible')).toHaveText([
    '完成后发送',
    '补充当前任务',
  ]);
  await page.locator('.toolbar-choice-option').filter({ hasText: '补充当前任务' }).click();
  await expect(page.locator('#send')).toContainText('引导');
  await page.locator('#composer .composer-submit-caret').click();
  await page.locator('.composer-submit-menu[open] [data-send-mode=queue]').click();
  expect(await page.evaluate(() => __toolbarTest.select.value)).toBe('queue');
  await page.evaluate(() => {
    const t = __toolbarTest.main,
      layout = structuredClone(t.layout);
    layout.more = layout.more.filter((id) => id !== 'sendMode');
    layout.topLeft.push('sendMode');
    t.preferences.update({ layout });
  });
  await expect(page.locator('#send-mode')).toBeVisible();
  await expect(page.locator('#send-mode')).toHaveValue('queue');
  expect(
    await page
      .locator('#send-mode option')
      .evaluateAll((options) =>
        options.filter((option) => !option.hidden).map((option) => option.value),
      ),
  ).toEqual(['queue', 'steer']);
  await page.evaluate(() => {
    const t = __toolbarTest.main;
    t.submitControl.getState = () => ({ running: false, hasDraft: true });
    t.sync();
  });
  await expect(page.locator('#send')).toHaveText('发送');
  await expect(page.locator('#send')).toHaveAttribute('aria-disabled', 'false');
  await expect(page.locator('#composer .composer-submit-caret')).toBeHidden();
  await page.evaluate(() => {
    const t = __toolbarTest.main;
    t.submitControl.getState = () => ({ running: true, hasDraft: true });
    t.sync();
  });
  await page.locator('#send-mode').selectOption('steer');
  await expect(page.locator('#send')).toHaveText('引导');
  await page.locator('#composer .toolbar-more').click();
  await expect(page.locator('[data-menu-tool=sendMode]')).toHaveCount(0);
  await page.keyboard.press('Escape');
  expect(
    await page.evaluate(() => __toolbarTest.main.controls.sendMode === __toolbarTest.select),
  ).toBe(true);
});

test('mouse drag persists layout while preserving original controls and drafts', async ({
  page,
}) => {
  await edit(page);
  await drag(page, 'model', 'topRight');
  await drag(page, 'model', 'bottomLeft', true);
  expect(
    await page
      .locator('[data-drop-zone=bottomLeft] [data-drag-tool]')
      .evaluateAll((nodes) => nodes.map((n) => n.dataset.dragTool)),
  ).toEqual(['model', 'attachments', 'quota']);
  const preserved = await page.evaluate(() => ({
    sameModel: __toolbarTest.main.controls.model === __toolbarTest.model,
    sameSelect: __toolbarTest.main.controls.sendMode === __toolbarTest.select,
    text: document.getElementById('message').value,
    selection: [
      document.getElementById('message').selectionStart,
      document.getElementById('message').selectionEnd,
    ],
  }));
  expect(preserved).toEqual({
    sameModel: true,
    sameSelect: true,
    text: '保留草稿与光标',
    selection: [2, 4],
  });
  await page.locator('.toolbar-editor-close').click();
  await expect(page.locator('.toolbar-editor')).not.toBeVisible();
  const result = await page.evaluate(() => ({
    layout: __toolbarTest.main.layout,
    other: __toolbarTest.other.layout,
  }));
  expect(result.layout.bottomLeft).toEqual(['model', 'attachments', 'quota']);
  expect(result.other).toEqual(result.layout);
  await page.reload();
  await page.waitForFunction(() => document.getElementById('bootstrap-status')?.hidden);
  expect(await page.evaluate(() => composerToolbar.layout.bottomLeft)).toEqual([
    'model',
    'attachments',
    'quota',
  ]);
});
test('touch distinguishes long press, cancellation and ordinary scrolling', async ({
  page,
  browserName,
}) => {
  test.skip(browserName !== 'chromium', 'Real touch input is dispatched through Chromium CDP.');
  await edit(page);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true });
  const from = await page.locator('[data-drag-tool=skills]').boundingBox();
  const to = await page.locator('[data-drop-zone=bottomRight]').boundingBox();
  await cdp.send('Input.dispatchTouchEvent', {
    type: 'touchStart',
    touchPoints: [{ x: from.x + from.width / 2, y: from.y + from.height / 2 }],
  });
  await page.waitForTimeout(380);
  await cdp.send('Input.dispatchTouchEvent', {
    type: 'touchMove',
    touchPoints: [{ x: to.x + to.width - 8, y: to.y + to.height / 2 }],
  });
  await page.waitForTimeout(50);
  await cdp.send('Input.dispatchTouchEvent', {
    type: 'touchEnd',
    touchPoints: [],
  });
  await expect(page.locator('[data-drop-zone=bottomRight] [data-drag-tool=skills]')).toHaveCount(1);
  const moved = await page.locator('[data-drag-tool=skills]').boundingBox();
  await cdp.send('Input.dispatchTouchEvent', {
    type: 'touchStart',
    touchPoints: [{ x: moved.x + 10, y: moved.y + 10 }],
  });
  await page.waitForTimeout(380);
  await cdp.send('Input.dispatchTouchEvent', {
    type: 'touchCancel',
    touchPoints: [],
  });
  await expect(page.locator('.toolbar-drag-ghost')).toHaveCount(0);
  await expect(page.locator('[data-drop-zone=bottomRight] [data-drag-tool=skills]')).toHaveCount(1);
  await page.locator('.toolbar-editor-close').click();
  await page.setViewportSize({ width: 390, height: 500 });
  await edit(page);
  const before = await page.evaluate(() => JSON.stringify(composerToolbar.layout)),
    r = await page.locator('[data-drag-tool=permissions]').boundingBox();
  await cdp.send('Input.dispatchTouchEvent', {
    type: 'touchStart',
    touchPoints: [{ x: r.x + r.width / 2, y: r.y + r.height / 2 }],
  });
  for (let step = 1; step <= 5; step++)
    await cdp.send('Input.dispatchTouchEvent', {
      type: 'touchMove',
      touchPoints: [{ x: r.x + r.width / 2, y: r.y + r.height / 2 - step * 12 }],
    });
  await cdp.send('Input.dispatchTouchEvent', {
    type: 'touchEnd',
    touchPoints: [],
  });
  await expect
    .poll(() => page.locator('.toolbar-editor').evaluate((dialog) => dialog.scrollTop))
    .toBeGreaterThan(0);
  expect(await page.evaluate(() => JSON.stringify(composerToolbar.layout))).toBe(before);
  await expect(page.locator('.toolbar-drag-ghost')).toHaveCount(0);
  await cdp.detach();
});
test('same-origin windows synchronize settings into an open editor', async ({ page, context }) => {
  await edit(page);
  const other = await context.newPage();
  await other.goto('/?case=success');
  await other.waitForFunction(() => document.getElementById('bootstrap-status')?.hidden);
  await other.evaluate(() => {
    const t = composerToolbar,
      layout = structuredClone(t.layout);
    layout.bottomLeft = layout.bottomLeft.filter((id) => id !== 'model');
    layout.topRight.push('model');
    t.preferences.update({ layout, display: { ...t.display, model: 'both' } });
  });
  await expect(page.locator('[data-drop-zone=topRight] [data-drag-tool=model]')).toHaveCount(1);
  await page.locator('[data-drag-tool=model]').click();
  await page.locator('[data-move-zone=more]').click();
  await expect
    .poll(() => other.evaluate(() => composerToolbar.layout.more.includes('model')))
    .toBe(true);
  await other.close();
});

test('chat follows the latest message when the keyboard or composer resizes the viewport', async ({
  page,
}) => {
  await page.evaluate(async () => {
    await BridgeFeatures.load('chat');
    window.__resizeTimeline = chatTimeline = new ChatTimeline({
      url: (action) => action,
      request: async () => ({}),
      renderMeta: () => {},
      renderText: (node, text) => {
        node.textContent = text;
      },
      status: () => {},
    });
    __resizeTimeline.apply(
      {
        epoch: 'keyboard-resize',
        sequence: 1,
        hasMore: false,
        before: null,
        meta: {},
        rows: Array.from({ length: 30 }, (_, i) => ({
          key: 'keyboard-' + i,
          order: i,
          role: 'assistant',
          text: '消息 ' + i + '：用于验证键盘弹出和收起时的聊天位置。'.repeat(4),
        })),
      },
      true,
    );
  });
  const distanceFromBottom = () =>
    page
      .locator('#timeline')
      .evaluate((node) => node.scrollHeight - node.clientHeight - node.scrollTop);
  await expect.poll(distanceFromBottom).toBeLessThan(2);
  const original = page.viewportSize();
  await page.setViewportSize({
    width: original.width,
    height: original.height - 280,
  });
  await expect.poll(distanceFromBottom).toBeLessThan(2);
  await page.setViewportSize(original);
  await expect.poll(distanceFromBottom).toBeLessThan(2);
  const input = page.locator('#message');
  const initialHeight = await input.evaluate((node) => node.clientHeight);
  await page.evaluate(() => {
    const input = document.getElementById('message');
    input.value = Array(5).fill('多行草稿').join('\n');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await expect.poll(() => input.evaluate((node) => node.clientHeight)).toBeGreaterThan(initialHeight);
  await expect.poll(distanceFromBottom).toBeLessThan(2);
  await page.waitForFunction(() => !__resizeTimeline.suppress);
  await page.locator('#timeline').evaluate((node) => {
    node.scrollTop -= 550;
  });
  await expect.poll(() => page.evaluate(() => __resizeTimeline.following)).toBe(false);
  const anchor = await page.evaluate(() => __resizeTimeline.capture());
  await input.fill('缩回单行');
  await expect.poll(() => input.evaluate((node) => node.clientHeight)).toBe(initialHeight);
  await page.setViewportSize({
    width: original.width,
    height: original.height - 280,
  });
  await expect
    .poll(() =>
      page.evaluate((key) => {
        const timeline = __resizeTimeline;
        return (
          timeline.nodes.get(key).node.getBoundingClientRect().top -
          timeline.viewport.getBoundingClientRect().top
        );
      }, anchor.key),
    )
    .toBeCloseTo(anchor.offset, 0);
  await page.evaluate(() => __resizeTimeline.dispose());
});

test('compact and dark layouts keep the editor and follow-up controls reachable', async ({
  page,
}) => {
  await page.evaluate(() => {
    document.documentElement.dataset.theme = 'dark';
    const t = composerToolbar;
    t.submitControl.getState = () => ({ running: true, hasDraft: true });
    t.submitControl.send.disabled = false;
    t.controls.sendMode.disabled = false;
    for (const option of t.controls.sendMode.options) option.disabled = false;
    t.preferences.update({ followUpMode: 'steer' });
    t.sync();
  });
  for (const [width, height] of [
    [320, 600],
    [844, 390],
  ]) {
    await page.setViewportSize({ width, height });
    await expect(page.locator('#send')).toHaveText('引导');
    await expect(page.locator('#send > svg')).toBeHidden();
    expect(
      await page.locator('#composer').evaluate((node) => node.scrollWidth <= node.clientWidth + 1),
    ).toBe(true);
    const caret = page.locator('#composer .composer-submit-caret');
    await caret.click();
    await page.mouse.move(0, 0);
    await expect(caret).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
    const line = await caret.evaluate((node) => {
      const style = getComputedStyle(node, '::before');
      return { inset: parseFloat(style.top), opacity: parseFloat(style.opacity) };
    });
    expect(line.inset).toBeGreaterThan(0);
    expect(line.opacity).toBeGreaterThan(0);
    expect(line.opacity).toBeLessThanOrEqual(0.25);
    const menu = page.locator('dialog.composer-submit-menu[open]');
    await expect(menu).toBeInViewport();
    // Native Back closes the active HTML dialog, just like the host does.
    await menu.evaluate((dialog) => dialog.close());
    await expect(caret).toHaveAttribute('aria-expanded', 'false');
    await edit(page);
    await expect(page.locator('.toolbar-editor-close')).toBeInViewport();
    await page.locator('.toolbar-editor-close').click();
  }
});

test('eight bottom controls scroll between fixed endpoints in both languages and themes', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 320, height: 760 });
  await page.evaluate(() => {
    const t = composerToolbar;
    t.preferences.update({
      layout: {
        topLeft: [], topRight: [],
        bottomLeft: ['more', 'model', 'skills', 'permissions'],
        bottomRight: ['sendMode', 'context', 'attachments'],
        more: ['collapse', 'plan', 'goal', 'quota'],
      },
      display: Object.fromEntries(['more', 'model', 'skills', 'permissions', 'sendMode', 'context', 'attachments'].map(id => [id, 'both'])),
    });
    for (const id of ['model', 'skills', 'permissions', 'sendMode', 'context', 'attachments']) {
      t.controls[id].hidden = false;
      t.controls[id].disabled = false;
    }
    t.submitControl.getState = () => ({ running: true, hasDraft: true });
    t.submitControl.send.disabled = false;
    for (const option of t.controls.sendMode.options) option.disabled = false;
    t.sync();
  });
  const strip = page.locator('#composer .toolbar-bottom-scroll');
  const pin = page.locator('#composer .toolbar-pin');
  const submit = page.locator('#composer .composer-submit');
  await expect(pin.locator('[data-tool=more]')).toBeVisible();
  for (const language of ['zh', 'en']) for (const theme of ['light', 'dark']) {
    await page.evaluate(({ language, theme }) => {
      BridgeI18n.setLanguage(language);
      document.documentElement.dataset.theme = theme;
      composerToolbar.sync();
      composerToolbar.bottomScroll.scrollLeft = 0;
    }, { language, theme });
    await expect.poll(() => strip.evaluate(n => n.scrollWidth > n.clientWidth)).toBe(true);
    const before = { left: await pin.boundingBox(), right: await submit.boundingBox() };
    await strip.evaluate(n => n.scrollLeft = n.scrollWidth);
    await expect.poll(() => strip.evaluate(n => n.scrollLeft > 0)).toBe(true);
    const after = { left: await pin.boundingBox(), right: await submit.boundingBox() };
    expect(after.left.x).toBeCloseTo(before.left.x, 0);
    expect(after.right.x).toBeCloseTo(before.right.x, 0);
    expect(after.right.x + after.right.width).toBeLessThanOrEqual(320);
    expect(await page.locator('#composer').evaluate(n => n.scrollWidth <= n.clientWidth + 1)).toBe(true);
    await expect(page.locator('#composer [data-tool=attachments]')).toBeInViewport();
    await page.screenshot({ path: testInfo.outputPath(`eight-tools-${language}-${theme}.png`) });
  }
  await page.evaluate(() => {
    composerToolbar.setCollapsed(true);
    composerToolbar.setCollapsed(false);
  });
  expect(await page.locator('#composer .toolbar-bottom-scroll [data-tool]').evaluateAll(nodes => nodes.map(n => n.dataset.tool)))
    .toEqual(['model', 'skills', 'permissions', 'sendMode', 'context', 'attachments']);
});

test('follow-up icon, integrated select and slash placeholder stay synchronized', async ({ page }) => {
  await page.evaluate(() => {
    const t = composerToolbar, layout = structuredClone(t.layout);
    layout.more = layout.more.filter(id => id !== 'sendMode');
    layout.topLeft.push('sendMode');
    t.preferences.update({ layout, display: { sendMode: 'both' }, followUpMode: 'queue' });
    t.controls.sendMode.disabled = false;
    for (const option of t.controls.sendMode.options) option.disabled = false;
    t.submitControl.send.disabled = false;
    t.submitControl.getState = () => ({ running: true, hasDraft: true });
    t.sync();
  });
  const wrapper = page.locator('#composer [data-tool=sendMode]');
  const icon = wrapper.locator('.toolbar-select-icon');
  await expect(icon).toHaveAttribute('data-icon', 'queue');
  await expect(page.locator('#message')).toHaveAttribute('placeholder', '完成后发送 · 输入 / 查看指令');
  const bounds = { outer: await wrapper.boundingBox(), icon: await icon.boundingBox(), select: await page.locator('#send-mode').boundingBox() };
  expect(bounds.icon.x).toBeGreaterThan(bounds.outer.x);
  expect(bounds.icon.x).toBeGreaterThanOrEqual(bounds.select.x);
  await page.locator('#send-mode').selectOption('steer');
  await expect(icon).toHaveAttribute('data-icon', 'steer');
  await expect(page.locator('#message')).toHaveAttribute('placeholder', '继续这条聊天 · 输入 / 查看指令');
  await page.evaluate(() => BridgeI18n.setLanguage('en'));
  await expect(page.locator('#message')).toHaveAttribute('placeholder', 'Continue chat · / commands');
  await page.locator('#send-mode').selectOption('queue');
  await expect(page.locator('#message')).toHaveAttribute('placeholder', 'Send when done · / commands');
  await page.evaluate(() => {
    composerToolbar.submitControl.getState = () => ({ running: false, hasDraft: true });
    composerToolbar.sync();
  });
  await expect(page.locator('#message')).toHaveAttribute('placeholder', 'Continue chat · / commands');
  await expect(page.locator('#message')).toHaveValue('保留草稿与光标');
  await page.locator('#composer .toolbar-more').click();
  await expect(page.locator('#composer .toolbar-more')).toHaveCSS('outline-style', 'none');
  await page.locator('.toolbar-menu[open] .toolbar-edit-button').click();
  const preview = page.locator('.toolbar-editor [data-drag-tool=sendMode] svg');
  await expect(preview).toHaveAttribute('data-icon', 'queue');
  await page.evaluate(() => {
    const t = composerToolbar;
    t.controls.sendMode.disabled = false;
    for (const option of t.controls.sendMode.options) option.disabled = false;
    t.preferences.update({ followUpMode: 'steer' });
    t.sync();
  });
  await expect(preview).toHaveAttribute('data-icon', 'steer');
});

test('bottom right tools stay beside send until actual overflow and return after widening', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.evaluate(() => {
    const t = composerToolbar;
    t.preferences.update({ layout: {
      topLeft: [], topRight: [], bottomLeft: ['more', 'model'], bottomRight: ['sendMode'],
      more: ['skills', 'permissions', 'context', 'collapse', 'attachments', 'plan', 'goal'],
    }, display: { sendMode: 'both' } });
    t.controls.sendMode.disabled = false;
    for (const option of t.controls.sendMode.options) option.disabled = false;
    t.submitControl.getState = () => ({ running: true, hasDraft: true });
    t.submitControl.send.disabled = false;t.sync();
  });
  const strip = page.locator('#composer .toolbar-bottom-scroll');
  const send = page.locator('#composer .composer-submit');
  const mode = page.locator('#composer [data-tool=sendMode]');
  const model = page.locator('#composer [data-tool=model]');
  async function fitted() {
    await expect.poll(() => strip.evaluate(n => n.scrollWidth - n.clientWidth)).toBeLessThanOrEqual(1);
    const [right, submit, left] = await Promise.all([mode.boundingBox(), send.boundingBox(), model.boundingBox()]);
    expect(submit.x - right.x - right.width).toBeLessThanOrEqual(8);
    expect(right.x - left.x - left.width).toBeGreaterThan(50);
    await strip.evaluate(n => n.scrollLeft = 999);
    expect(await strip.evaluate(n => n.scrollLeft)).toBe(0);
  }
  await fitted();
  await page.setViewportSize({ width: 320, height: 760 });
  await expect.poll(() => strip.evaluate(n => n.scrollWidth > n.clientWidth + 1)).toBe(true);
  const pin = await page.locator('#composer .toolbar-pin').boundingBox();
  const submit = await send.boundingBox();
  await strip.evaluate(n => n.scrollLeft = n.scrollWidth);
  expect((await page.locator('#composer .toolbar-pin').boundingBox()).x).toBeCloseTo(pin.x, 0);
  expect((await send.boundingBox()).x).toBeCloseTo(submit.x, 0);
  await page.setViewportSize({ width: 1280, height: 900 });await fitted();
  await page.evaluate(() => {
    const t = composerToolbar, layout = structuredClone(t.layout);
    layout.topLeft = ['more'];layout.bottomLeft = [];layout.more.push('model');
    t.preferences.update({ layout });t.sync();
  });
  await expect(page.locator('#composer .toolbar-pin')).toBeHidden();
  const [rightOnly, submitOnly] = await Promise.all([mode.boundingBox(), send.boundingBox()]);
  expect(submitOnly.x - rightOnly.x - rightOnly.width).toBeLessThanOrEqual(8);
});

test('send mode icon is centered without a focus frame and placeholder fits one line', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 320, height: 760 });
  await page.evaluate(() => {
    const t = composerToolbar;
    t.input.value = '';
    t.preferences.update({ layout: {
      topLeft: [], topRight: [], bottomLeft: ['more', 'model'], bottomRight: ['sendMode'],
      more: ['skills', 'permissions', 'context', 'collapse', 'attachments', 'plan', 'goal'],
    }, display: { sendMode: 'icon' } });
    t.controls.sendMode.disabled = false;for (const option of t.controls.sendMode.options) option.disabled = false;
    t.submitControl.getState = () => ({ running: true, hasDraft: true });t.submitControl.send.disabled = false;t.sync();
  });
  const wrapper = page.locator('#composer [data-tool=sendMode]');
  await page.locator('#send-mode').focus();
  await expect(wrapper).toHaveCSS('outline-style', 'none');
  await expect(wrapper).toHaveCSS('border-top-width', '0px');
  const box = await wrapper.boundingBox(), icon = await wrapper.locator('.toolbar-select-icon').boundingBox();
  expect(box.width).toBe(44);expect(box.height).toBe(44);
  expect(icon.x + icon.width / 2).toBeCloseTo(box.x + box.width / 2, 0);
  expect(icon.y + icon.height / 2).toBeCloseTo(box.y + box.height / 2, 0);
  for (const language of ['zh', 'en']) for (const followUpMode of ['queue', 'steer']) {
    await page.evaluate(({ language, followUpMode }) => {
      BridgeI18n.setLanguage(language);composerToolbar.preferences.update({ followUpMode });composerToolbar.sync();
    }, { language, followUpMode });
    const result = await page.locator('#message').evaluate(n => {
      const style = getComputedStyle(n), placeholder = getComputedStyle(n, '::placeholder'), probe = document.createElement('span');
      // WebKit's Canvas text metrics can differ from its DOM shaping. Measure
      // the rendered placeholder font in the same layout engine as the input.
      probe.textContent = n.placeholder;probe.style.cssText = 'position:fixed;visibility:hidden;white-space:pre';
      probe.style.font = placeholder.font || style.font;
      probe.style.letterSpacing = placeholder.letterSpacing;probe.style.wordSpacing = placeholder.wordSpacing;
      probe.style.whiteSpace = placeholder.whiteSpace;probe.style.textTransform = placeholder.textTransform;probe.style.transform = placeholder.transform;
      document.body.append(probe);const width = probe.getBoundingClientRect().width;probe.remove();
      const ctx = document.createElement('canvas').getContext('2d');ctx.font = placeholder.font || style.font;
      return { text: n.placeholder, width, canvasWidth: ctx.measureText(n.placeholder).width,
        font: placeholder.font, available: n.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) };
    });
    await page.screenshot({ path: testInfo.outputPath('placeholder-' + language + '-' + followUpMode + '.png') });
    expect(result.text).not.toContain('\n');expect(result.text).toContain('/');expect(result.width, JSON.stringify(result)).toBeLessThanOrEqual(result.available);
  }
});


test('send mode draws one arrow for text and both, and none for icon only', async ({ page }) => {
  await page.evaluate(() => {
    const t = composerToolbar;
    t.preferences.update({ layout: {
      topLeft: [], topRight: [], bottomLeft: ['more', 'model'], bottomRight: ['sendMode'],
      more: ['skills', 'permissions', 'context', 'collapse', 'attachments', 'plan', 'goal'],
    } });
    t.controls.sendMode.disabled = false;for (const option of t.controls.sendMode.options) option.disabled = false;
    t.submitControl.getState = () => ({ running: true, hasDraft: true });t.submitControl.send.disabled = false;t.sync();
  });
  for (const theme of ['light', 'dark']) for (const language of ['zh', 'en']) for (const display of ['text', 'both', 'icon']) {
    await page.evaluate(({ theme, language, display }) => {
      document.documentElement.dataset.theme = theme;BridgeI18n.setLanguage(language);
      composerToolbar.preferences.update({ display: { sendMode: display } });composerToolbar.sync();
    }, { theme, language, display });
    const styles = await page.locator('#composer [data-tool=sendMode]').evaluate(n => ({
      background: getComputedStyle(n.querySelector('select')).backgroundImage,
      arrow: getComputedStyle(n, '::after').display,
    }));
    expect(styles.background).toBe('none');
    expect(styles.arrow === 'none').toBe(display === 'icon');
  }
});

test.describe('touch composer controls', () => {
  test.use({ hasTouch: true, isMobile: true });

  for (const nativeHost of [false, true]) {
    test(`touch focus and independent submit targets in ${nativeHost ? 'the mobile host layout' : 'a mobile browser'}`, async ({ page, browserName }) => {
      test.skip(browserName !== 'webkit', 'Exercises the WebKit text-field focus transfer.');
      await page.setViewportSize({ width: 320, height: 680 });
      await page.evaluate((nativeHost) => {
        document.documentElement.classList.toggle('bridge-mobile', nativeHost);
        const toolbar = composerToolbar;
        toolbar.submitControl.getState = () => ({ running: true, hasDraft: true });
        toolbar.submitControl.send.disabled = false;
        toolbar.controls.sendMode.disabled = false;
        for (const option of toolbar.controls.sendMode.options) option.disabled = false;
        toolbar.preferences.update({ followUpMode: 'steer' });
        contextUsageControl.update({ id: 'fixture', connected: true });
        toolbar.sync();
      }, nativeHost);
      const input = page.locator('#message');
      const caret = page.locator('#composer .composer-submit-caret');
      const send = page.locator('#send');
      const menu = page.locator('.composer-submit-menu[open]');
      await input.tap();
      await caret.tap();
      await expect(menu).toBeVisible();
      await expect(caret).toBeFocused();
      await expect(caret).toHaveCSS('outline-style', 'none');
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0);
      await expect(caret).toBeFocused();
      await expect(caret).toHaveCSS('outline-style', 'solid');
      expect(await caret.evaluate(node=>node.matches(':focus-visible'))).toBe(true);
      expect(await caret.evaluate(node=>getComputedStyle(node,'::after').backgroundColor)).not.toMatch(/^(?:transparent|rgba\(0, 0, 0, 0\))$/);
      await page.keyboard.press('Home');
      await expect(menu.locator('[data-send-mode=queue]')).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(input).toHaveValue('保留草稿与光标');

      await input.tap();
      await page.locator('#composer .context-usage').tap();
      const context = page.locator('dialog[open]').filter({ hasText: '上下文使用量' });
      const close = context.getByRole('button', { name: '关闭' });
      await expect(close).toBeFocused();
      await expect(close).toHaveCSS('outline-style', 'none');
      await close.tap();
      await expect(context).toHaveCount(0);

      const assertTarget = async (button) => {
        const bounds = await button.boundingBox();
        const inputBounds = await input.boundingBox();
        expect(bounds.width).toBeGreaterThanOrEqual(44);
        expect(bounds.height).toBeGreaterThanOrEqual(44);
        expect(bounds.y - (inputBounds.y + inputBounds.height)).toBeGreaterThanOrEqual(4);
        expect(await button.evaluate((node) => {
          const bounds = node.getBoundingClientRect();
          return node.contains(document.elementFromPoint(bounds.x + bounds.width / 2, bounds.y + 1));
        })).toBe(true);
      };
      await assertTarget(send);
      await assertTarget(caret);
      await page.evaluate(() => {
        composerToolbar.submitControl.getState = () => ({ running: true, hasDraft: false });
        composerToolbar.submitControl.stop.hidden = false;
        composerToolbar.submitControl.stop.disabled = false;
        composerToolbar.sync();
      });
      await assertTarget(page.locator('#composer .composer-submit-stop'));
      expect(await page.locator('#composer .composer-submit').evaluate((node) => {
        const paint = getComputedStyle(node, '::before');
        return node.offsetHeight - parseFloat(paint.top) - parseFloat(paint.bottom);
      })).toBe(32);
    });
  }
});

test('a retained Codex chat restores the draft editor when reopened from the offline list', async ({ page }) => {
  await page.evaluate(async () => {
    currentId = 'offline-return';
    currentHost = 'local';
    clientNavigation.provider = 'codex';
    chatTimeline = { abort: new AbortController() };
    workbench.select = () => {};
    loadList = async () => {};
    document.getElementById('back').click();
    OfflineChatReader.enableHot(async () => ({ sessions: [] }));
    await openChat(currentId, currentHost);
  });
  await expect(page.locator('#message')).toBeVisible();
  await expect(page.locator('#message')).toBeEditable();
  await expect(page.locator('#message')).toHaveValue('保留草稿与光标');
  await expect(page.locator('#composer')).toHaveAttribute('data-offline-composer', '');
});

test('reconnecting clears only the offline draft read warning', async ({ page }) => {
  const warnings = await page.evaluate(async () => {
    const toolbar = __toolbarTest.main, store = window.BridgeOfflineComposer;
    const route = { provider: 'codex', host: 'local', session: 'draft-recovery' };
    const draft = { read: () => ({ text: toolbar.input.value }) };
    const warning = () => toolbar.status.hidden ? '' : toolbar.status.textContent;
    store.get = async () => { throw Error('archive unavailable'); };
    store.saveDraft = async () => { throw Error('write failed'); };
    const open = () => toolbar.setOfflineRoute(route, true, draft);
    const reconnect = () => toolbar.setOfflineRoute(route, false, draft);
    open();
    await new Promise(resolve => queueMicrotask(resolve));
    const reading = warning();
    reconnect();
    const connected = warning();
    open();
    await new Promise(resolve => queueMicrotask(resolve));
    toolbar.saveOfflineDraft();
    await Promise.resolve();
    reconnect();
    return [reading, connected, warning()];
  });
  expect(warnings).toEqual(['离线草稿暂不可用', '', '离线草稿保存失败']);
  await expect(page.locator('#message')).toHaveValue('保留草稿与光标');
});

for (const provider of ['codex', 'claude']) {
  test(`the ${provider} input survives browser disconnection and keeps draft B apart from outbox A`, async ({ page }) => {
    await page.route('**/api/__offline-probe', route => route.fulfill({ status: 503 }));
    if (provider === 'claude') await page.route('**/api/auth', route => route.fulfill({ status:503, json:{error:'Gateway unreachable'} }));
    await page.evaluate(async (provider) => {
      const route = { provider, host: 'local', session: 'offline-test' };
      delete window.CodexBridgeNativeOffline;
      const auth = { authenticated: true, sessionSync: { version: 1, gatewayId: 'a'.repeat(32), identity: 'b'.repeat(64) } };
      const store = window.BridgeOfflineComposer;
      await BridgeChatSyncCache.bind(auth);
      store.bind(auth, async () => { throw Error('Unexpected delivery while offline'); });
      await store.observe(route, { account: 'fixture-account', canSend: true });
      const enqueue = store.enqueue;
      store.enqueue = async (...args) => {
        const writing = enqueue(...args);
        await new Promise(resolve => { window.__finishOutboxWrite = resolve; });
        return writing;
      };
      let panel;
      if (provider === 'codex') {
        currentId = route.session;
        clientNavigation.provider = 'codex';
        window.__offlineToolbar = composerToolbar;
        attachments.open('local|' + route.session);
        panel = attachments;
        selectedSkills.add('prepared-skill');
      } else {
        await desktopSessions.choose(provider, { previewOnly: true, loadList: false });
        clientNavigation.provider = provider;
        document.getElementById('chat').hidden = true;
        desktopSessions.prepareChat(route.session);
        window.__offlineToolbar = desktopSessions.toolbar;
        panel = desktopSessions.attachments;
        desktopSessions.selectedSkills().set('prepared-skill', { id: 'prepared-skill', name: 'Prepared skill' });
      }
      panel.rows.push({ id: 'uploaded-id', name: 'notes.txt', size: 64, status: 'ready' });
      panel.rows.push({ id: 'project-reference', kind: 'file', name: 'plan.txt', size: 42, status: 'ready',
        reference: { path: 'plan.txt', absolutePath: '/project/plan.txt' } });
      if (provider === 'codex') window.dispatchEvent(new Event('offline'));
      else await api('/api/__offline-probe').catch(() => {});
    }, provider);
    const form = page.locator('form[data-offline-composer]:visible');
    const input = form.locator('textarea');
    await expect(input).toBeEditable();
    await page.evaluate(() => __offlineToolbar.setCollapsed(true));
    await expect(input).toBeHidden();
    await page.evaluate(() => __offlineToolbar.setCollapsed(false));
    await input.fill('消息 A');
    await form.getByRole('button', { name: '存入待发' }).click();
    await expect.poll(() => page.evaluate(() => !!window.__finishOutboxWrite)).toBe(true);
    await input.fill('新草稿 B');
    await page.evaluate(() => __finishOutboxWrite());

    const pending = page.locator('.offline-outbox:visible');
    await expect(pending).toContainText('消息 A');
    await expect(input).toHaveValue('新草稿 B');
    const record = await page.evaluate(provider => BridgeOfflineComposer.get({ provider, host: 'local', session: 'offline-test' }), provider);
    expect(record.outbox[0].body).toMatchObject({
      text: '消息 A', mode: 'send', attachments: ['uploaded-id'],
      references: [{ path: 'plan.txt', absolutePath: '/project/plan.txt' }],
      [provider === 'codex' ? 'skills' : 'plugins']: ['prepared-skill'],
    });
    expect(record.draft).toMatchObject({ text: '新草稿 B', attachmentDrafts: [], skills: [] });
    await pending.getByRole('button', { name: '编辑', exact: true }).click();
    const editor = page.locator('.offline-outbox-editor[open]');
    await editor.locator('textarea').fill('编辑后的消息 A');
    await editor.getByRole('button', { name: '保存', exact: true }).click();
    await expect(pending).toContainText('编辑后的消息 A');
    await page.evaluate(async (provider) => {
      const auth = { authenticated: true, sessionSync: { version: 1, gatewayId: 'a'.repeat(32), identity: 'b'.repeat(64) } };
      let ready = true;
      BridgeOfflineComposer.bind(auth, async (path, body) => {
        if (path === '/api/auth') return auth;
        if (!body) return { deliveryVersion:1, account:'fixture-account', ready, status:'notFound' };
        ready = false;
        throw Object.assign(Error('Skill unavailable'), { code:'offline_delivery_rejected' });
      });
      OfflineChatReader.disableHot();
      await BridgeOfflineComposer.flush();
    }, provider);
    await expect(pending).toContainText('待发消息发送失败');
    await pending.getByRole('button', { name: '编辑', exact: true }).click();
    await editor.locator('textarea').fill('重新编辑的消息 A');
    await editor.getByRole('button', { name: '保存', exact: true }).click();
    await expect(pending).toContainText('重新编辑的消息 A');
    await expect(pending).not.toContainText('待发消息发送失败');
    const corrected = await page.evaluate(provider => BridgeOfflineComposer.get({ provider, host:'local', session:'offline-test' }), provider);
    expect(corrected.outbox[0].id).not.toBe(record.outbox[0].id);
    expect(corrected.draft.text).toBe('新草稿 B');
    await pending.getByRole('button', { name: '撤回', exact: true }).click();
    await expect(pending).toHaveCount(0);
    await expect(input).toHaveValue('新草稿 B');
    await expect(form.locator('[data-composer-tool=permissions]')).toBeDisabled();
  });
}

test('the cold archive restores the original toolbar and its prepared draft from the host', async ({ page }) => {
  await page.addInitScript(() => {
    const archiveId = JSON.stringify(['codex', 'local', 'offline-cold']);
    const title = 'Offline archive composer';
    const rows = new Map([
      ['', { revision: 1, value: { display: { submit: 'icon' }, followUpMode: 'steer', layout: {
        topLeft: ['more'], topRight: ['collapse'], bottomLeft: ['model'], bottomRight: ['context'],
        more: ['skills', 'quota', 'attachments', 'permissions', 'plan', 'goal', 'sendMode'],
      } } }],
      [archiveId, { revision: 1, value: { account: 'fixture-account', gateway: 'fixture-gateway', canSend: true,
        draft: { text: '冷启动草稿', selectionStart: 1, selectionEnd: 3, workMode: 'plan', quotes: [], skills: ['cached-skill'],
          attachmentDrafts: [
            { id: 'cached-upload', name: 'uploaded.txt', size: 42, status: 'ready' },
            { id: 'local-file', name: 'pending.txt', size: 24, status: 'reselect' },
          ],
        }, outbox: [], context: {},
      } }],
    ]);
    window.OfflineChatHost = {
      postMessage(message) {
        const { id, action, sessionId, revision, value } = JSON.parse(message);
        let result;
        if (action === 'list') result = { sessions: [{ id: archiveId, title }], composerWritable: true };
        else if (action === 'session' && sessionId === archiveId) result = { id: archiveId, title, turns: [], before: null };
        else if (action === 'composerRead') result = rows.get(sessionId) || { revision: 0, value: null };
        else if (action === 'composerWrite') {
          result = { revision: revision + 1, value, applied: true };
          rows.set(sessionId, result);
        }
        queueMicrotask(() => window.OfflineChatReader.receive(id, result || { error: 'Unexpected host operation' }));
      },
    };
  });
  await page.route(/\/\?case=session-menu$/, async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, body: (await response.text()).replace('<html ', '<html data-bridge-offline ') });
  });
  await page.goto('/?case=session-menu');
  await page.locator('#sessions .session').filter({ hasText: 'Offline archive composer' }).click();
  const form = page.locator('#composer');
  await expect(form.locator('#message')).toHaveValue('冷启动草稿');
  await expect(form.locator('.attachment-list')).toContainText('uploaded.txt');
  await expect(form.locator('.attachment-list')).toContainText('pending.txt');
  await expect(form.locator('.attachment-list')).toContainText('文件尚未上传，请重新选择后上传。');
  await expect(form.locator('.composer-submit')).toHaveAttribute('data-display', 'icon');
  expect(await page.evaluate(() => workModes.selection)).toBe('plan');
  await form.getByRole('button', { name: '存入待发' }).click();
  await expect(form.locator('#send-error')).toContainText('草稿已保留');
  await expect(form.locator('#message')).toHaveValue('冷启动草稿');
  await expect(page.locator('.offline-outbox:visible')).toHaveCount(0);
});

test('suggestion settings can be opened in the button grid without an active session',async({page})=>{
  await page.evaluate(()=>{
    currentId=null;state=null;
    document.getElementById('app').classList.remove('chat-open');
  });
  await page.locator('[data-open-appearance]:visible').first().click();
  const grid=page.locator('#open-suggestion-settings');
  await expect(grid).toBeVisible();
  expect(await grid.evaluate(node=>node.parentElement===document.getElementById('open-chat-customization').parentElement)).toBe(true);
  await test.info().attach('settings-buttons',{contentType:'image/png',body:await grid.locator('..').screenshot()});
  await grid.click();
  const settings=page.locator('.suggestion-settings[open]');
  await expect(settings).toContainText('此应用的默认设置');
  await settings.getByRole('button',{name:'自定义'}).click();
  await settings.locator('textarea').fill('仅给我下一步');
  await settings.getByRole('button',{name:'保存'}).click();
  await expect(settings).toHaveCount(0);
});

test('an old connector routes suggestions to app management without touching the draft',async({page},info)=>{
  const draft=await focusWithPrediction(page,'available');
  await page.evaluate(()=>{
    state.composerPrediction={status:'update-required'};
    state.messages=[{role:'assistant',text:'saved'}];
    const client={id:'codex',name:'Codex',enabled:true,installed:true,running:true,connected:true,configured:true,
      componentUpdate:{state:'waiting',target:'old',canForce:true,automatic:true}};
    clientNavigation.clients=[client];
    clientNavigation.gatewayRunning=true;
    clientNavigation.request=async(path,body)=>{
      if(path!=='/api/clients')return {};
      if(body)window.__predictionCalls.push(body);
      return {gatewayRunning:true,clients:[client]};
    };
    composerToolbar.requestSync();
  });
  await page.locator('#composer .toolbar-more').click();
  const tool=page.locator('.toolbar-menu[open] .toolbar-prediction');
  await expect(tool).toContainText('接入组件待更新');
  await tool.click();
  const manager=page.locator('.client-manager[open]');
  await expect(manager).toContainText('空闲后自动重启');
  await manager.getByRole('button',{name:'更新接入组件',exact:true}).click();
  const choice=page.locator('.client-disable-dialog[open]');
  await expect(choice.getByRole('button',{name:'取消'})).toBeFocused();
  expect(await choice.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  await info.attach('component-update',{contentType:'image/png',body:await choice.screenshot()});
  await choice.getByRole('button',{name:'强制重启并更新…'}).click();
  await expect(choice).toContainText('运行中的任务和待审批操作');
  await choice.getByRole('button',{name:'取消'}).click();
  await expect(page.locator('.suggestion-settings[open]')).toHaveCount(0);
  await expect(draft).toHaveValue('');
  expect(await page.evaluate(()=>__predictionCalls)).toEqual([]);
});

test('a detached Codex history retains the tool and explains that native samples are unavailable',async({page})=>{
  await focusWithPrediction(page,'available');
  await page.evaluate(()=>{
    delete state.composerPrediction;
    state.connected=false;state.messages=[{role:'assistant',text:'saved'}];composerToolbar.requestSync();
  });
  await page.locator('#composer .toolbar-more').click();
  await page.locator('.toolbar-menu[open] .toolbar-prediction').click();
  await expect(page.locator('.suggestion-settings[open]')).toContainText('当前仅能浏览历史');
  expect(await page.evaluate(()=>__predictionCalls)).toEqual([]);
});

test('a phone route restores only this account and never requests a new sample for settings',async({page})=>{
  await configurablePrediction(page);
  const values=await page.evaluate(async()=>{
    const p=composerToolbar.prediction, profile=p.context(true);
    const calls=[];
    window.BridgeMobileStorage={request:async(op,key,value)=>{
      calls.push([op,key,value]);
      return op==='read'&&key===profile.settingsKey
        ?{version:1,value:JSON.stringify({mode:'custom',prompt:'本机写作偏好',model:'',effort:''})}:null;
    }};
    await p.restore(profile);
    await p.restore(profile);
    const current=p.preferences(profile);
    state.draftAccountIdentity='another';
    const next=p.context(true);
    await p.restore(next);
    return {current,next:p.preferences(next),calls:calls.map(c=>c[0]),generations:__predictionCalls};
  });
  expect(values.current.prompt).toBe('本机写作偏好');
  expect(values.next).toBeNull();
  expect(values.generations).toEqual([]);
  expect(values.calls).toEqual(['read','read','read','read']);
});

test('read preferences recover when the phone establishes the trusted connection late',async({page})=>{
  await configurablePrediction(page);
  await page.evaluate(async()=>{
    const inputs=window.readPrefCalls=[];
    let verified=false;
    window.BridgeMobileStorage={request:async(op,key)=>{
      if(!key.startsWith('bridge-reading:'))return;
      inputs.push(key);
      if(!verified)return;
      return {version:1,value:key.endsWith('automatic')?'on':'1.25'};
    }};
    document.dispatchEvent(new Event('bridge-mobile-storage'));
    await new Promise(r=>setTimeout(r));
    verified=true;
    document.dispatchEvent(new Event('bridge-display-identity'));
  });
  await expect(page.locator('#auto-read-replies')).toBeChecked();
  await page.evaluate(()=>document.dispatchEvent(new Event('bridge-authenticated')));
  expect(await page.evaluate(()=>[readPrefCalls.length,localStorage.getItem('bridge-reading:rate')])).toEqual([4,'1.25']);
});
