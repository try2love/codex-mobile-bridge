'use strict';
const {test, expect} = require('@playwright/test');
const {readFileSync,writeFileSync} = require('node:fs');
const path = require('node:path');

test.beforeEach(async ({context, request, baseURL}) => {
  // Even a test failure must never fall through to a real client or upstream API.
  await context.route('**/*', route => new URL(route.request().url()).origin === baseURL
    ? route.continue() : route.abort());
  expect(await (await request.get('/__fixture_health')).json()).toEqual({fixture: 'cmb-browser-regression'});
});

async function ready(page, scenario = 'success') {
  await page.goto('/?case=' + scenario);
  await page.waitForFunction(() => {
    const status = document.getElementById('bootstrap-status');
    return status && (status.hidden || status.dataset.state === 'failed');
  });
}

test('chat file icons respect resolved files and keep download and image actions',async({page},info)=>{
  await ready(page);
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    const host=document.createElement('section');host.className='chat';host.id='file-links';document.body.replaceChildren(host);
    const root=document.createElement('div');host.append(root);
    const files=['test.APK','details.png','report.md'].map((name,index)=>({id:String(index+1).repeat(64),name,reference:'/fixture/'+name,image:index===1}));
    window.fileLookups=[];
    BridgeFileActions.register(host,Object.assign(Object.create(Workbench.prototype),{current:{},size:String,request:async url=>{
      fileLookups.push(url);
      return {kind:'file',name:files[0].name,path:files[0].reference,size:42,clickDownloadMiB:10};
    }}));
    renderMarkdown(root,'[下载安卓 Test](/fixture/test.APK)\n\n[查看新版设备详情](/fixture/details.png)\n\n[报告](/fixture/report.md)\n\n[网站](https://example.com/test.apk) [其他](/unknown/test.png)',files,file=>'/api/sessions/11111111-1111-4111-8111-111111111111/files/'+file.id);
  });
  const links=page.locator('#file-links a');
  await expect(links).toHaveCount(4);
  expect(await links.evaluateAll(nodes=>nodes.map(node=>node.firstElementChild?.dataset.icon||''))).toEqual(['download','image','document','']);
  const icon=links.first().locator('svg');
  await expect(icon).toHaveAttribute('aria-hidden','true');
  await expect(icon).toHaveCSS('pointer-events','none');
  await expect(links.first()).toHaveAccessibleName('下载安卓 Test');
  await expect(links.nth(1)).toHaveAttribute('data-image-preview',await links.nth(1).getAttribute('href'));
  expect(await page.evaluate(()=>fileLookups)).toEqual([]);
  await page.locator('#file-links .markdown-body').screenshot({path:info.outputPath('chat-links.png')});
  const box=await icon.boundingBox();
  await page.mouse.click(box.x+box.width/2,box.y+box.height/2);
  await expect(page.locator('dialog[open] a[download]')).toHaveAttribute('download','test.APK');
  expect(await page.evaluate(()=>fileLookups.length)).toBe(1);
});

test('session filters survive a cold list without gateway sync across browser and mobile shells',async({browser,baseURL})=>{
  for(const host of ['browser','iOS','Android','HarmonyOS']){
    const context=await browser.newContext({viewport:{width:390,height:844},hasTouch:true,
      ...(host==='browser'?{}:{userAgent:'BridgeMobile/1.0-'+host})});
    try{
      await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
      const page=await context.newPage(),errors=[];
      page.on('pageerror',error=>errors.push(error.message));
      const lists=[];
      page.on('request',request=>{
        const url=new URL(request.url());
        if(url.pathname==='/api/sessions')lists.push([url.searchParams.get('source'),url.searchParams.get('order')]);
      });
      await ready(page,'session-menu');
      await expect(page.locator('#sessions .session').first()).toBeVisible();
      expect(await page.evaluate(()=>BridgeHost.kind())).toBe(host==='HarmonyOS'?'harmony':host.toLowerCase());
      await page.locator('#source-filter').selectOption('desktop');
      await page.locator('#list-mode').selectOption('project');
      await expect.poll(()=>lists.at(-1)).toEqual(['desktop','project']);
      await page.evaluate(()=>clearListSnapshot());
      lists.length=0;await page.reload();
      await expect(page.locator('#source-filter')).toHaveValue('desktop');
      await expect(page.locator('#list-mode')).toHaveValue('project');
      await expect.poll(()=>lists[0]).toEqual(['desktop','project']);
      expect(errors).toEqual([]);
    }finally{await context.close();}
  }
});

test('dismissed navigation recovers reads without pageshow or a document replacement',async({page})=>{
  await ready(page,'session-menu');
  await page.evaluate(()=>{
    window.navigationEvidence={beforeunload:0,pagehide:0,pageshow:0};
    for(const name of Object.keys(navigationEvidence))addEventListener(name,()=>navigationEvidence[name]++);
    addEventListener('beforeunload',event=>{event.preventDefault();event.returnValue='';});
    const link=document.createElement('a');link.id='test-leave';link.href='/?case=success';link.textContent='Navigate';
    link.style.cssText='position:fixed;top:8px;right:8px;z-index:99999';document.body.append(link);
    document.getElementById('message').value='Keep this unsent draft';
  });
  let dialogs=0;
  page.on('dialog',async dialog=>{expect(dialog.type()).toBe('beforeunload');dialogs++;await dialog.dismiss();});
  await page.locator('#test-leave').click();
  await expect.poll(()=>page.evaluate(()=>window.BridgePageLifecycle.canRead())).toBe(true);
  expect(dialogs).toBe(1);expect(await page.evaluate(()=>navigationEvidence)).toEqual({beforeunload:1,pagehide:0,pageshow:0});
  expect(await page.locator('#message').inputValue()).toBe('Keep this unsent draft');
  expect(await page.evaluate(async()=>!!(await api('/api/auth')).authenticated)).toBe(true);
});

test('approval language switch preserves answers and drafts without requests',async({page})=>{
  await ready(page);
  await page.evaluate(()=>BridgeUpdates.suspend());
  await page.evaluate(readFileSync(path.join(__dirname,'i18n.browser.js'),'utf8'));
  const result=await page.evaluate(()=>runI18nTests());
  expect(result.passed).toBe(11);
});

test('appearance steppers ignore vertical swipes and file limits save on one line',async({page,browserName},info)=>{
  await ready(page,'session-menu');
  await page.evaluate(()=>document.getElementById('appearance-dialog').showModal());
  const size=page.locator('#appearance-font'),more=size.locator('button').last(),value=size.getByRole('spinbutton');
  await size.evaluate(node=>node.scrollIntoView({block:'center'}));
  const initial=await value.getAttribute('aria-valuenow');
  if(browserName==='chromium'){
    const cdp=await page.context().newCDPSession(page);
    const b=await more.boundingBox(),x=b.x+b.width/2,y=b.y+b.height/2;
    await cdp.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{x,y}]});
    await cdp.send('Input.dispatchTouchEvent',{type:'touchMove',touchPoints:[{x,y:y-108}]});
    await cdp.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});
    await cdp.detach();
  }
  await expect(value).toHaveAttribute('aria-valuenow',initial);
  await more.click();
  await expect(page.locator('html')).toHaveCSS('--message-size',Number(initial)+1+'px');
  await expect(page.locator('#appearance-dialog .type-sample, #mobile-binding-status')).toHaveCount(0);
  const row=page.locator('.transfer-limit');
  await expect(row).toBeVisible();
  expect(await row.evaluate(node=>{
    const [input,save]=Array.from(node.children,n=>n.getBoundingClientRect());
    return input.right<save.left&&Math.abs(input.top-save.top)<1&&node.scrollWidth<=node.clientWidth;
  })).toBe(true);
  await value.press('Home');
  await expect(size.locator('button').first()).toBeDisabled();
  await value.press('End');
  await expect(more).toBeDisabled();
  await expect(size.getByRole('spinbutton')).toHaveAttribute('aria-valuenow',await size.getAttribute('data-max'));
  await value.press('ArrowLeft');
  await expect(more).toBeEnabled();
  expect(await page.locator('#appearance-dialog').evaluate(node=>node.scrollWidth<=node.clientWidth)).toBe(true);
  await page.screenshot({path:info.outputPath('stepper.png')});
});

test('select choices retain keyboard focus without a residual touch fill in every host',async({browser,baseURL})=>{
  const results=[];
  for(const [host,userAgent] of [['browser',undefined],['ios','BridgeMobile/1.0-iOS'],['android','BridgeMobile/1.0-Android'],['harmony','BridgeMobile/1.0-HarmonyOS']]){
    const context=await browser.newContext({viewport:{width:390,height:844},hasTouch:true,...(userAgent?{userAgent}:{})});
    await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
    const page=await context.newPage();
    try{
      await ready(page,'session-menu');await page.waitForFunction(()=>document.querySelectorAll('#sessions .session').length>0);
      await page.evaluate(native=>document.documentElement.classList.toggle('bridge-mobile',native),host!=='browser');
      expect(await page.evaluate(()=>BridgeHost.kind())).toBe(host);
      const select=page.locator('#list-mode');
      const background=node=>getComputedStyle(node).backgroundColor;
      const resting=await select.evaluate(background);
      await select.focus();await page.keyboard.press('ArrowDown');
      await select.selectOption('project');await expect(select).toBeFocused();
      const keyboard=await select.evaluate(node=>({outline:getComputedStyle(node).outlineStyle,shadow:getComputedStyle(node).boxShadow,value:node.value}));
      expect(keyboard.outline,host+' keyboard outline').toBe('solid');expect(keyboard.shadow).toBe('none');
      expect(await select.evaluate(background)).toBe(resting);
      const refocus=async node=>{node.blur();await new Promise(resolve=>setTimeout(resolve,40));node.focus();};
      await select.tap();await select.selectOption('recent');await expect(select).toBeFocused();
      await select.evaluate(refocus);
      expect(await select.evaluate(background),host+' filter after touch').toBe(resting);
      const touch=await select.evaluate(node=>({outline:getComputedStyle(node).outlineStyle,shadow:getComputedStyle(node).boxShadow,value:node.value}));
      expect(touch.outline,host+' touch outline').toBe('none');expect(touch.shadow).toBe('none');
      await page.keyboard.press('Tab');expect(await select.evaluate(node=>document.activeElement===node)).toBe(false);
      await page.evaluate(()=>{
        const sort=document.createElement('select');sort.className='wb-file-sort';sort.id='touch-sort';
        sort.append(new Option('Name','name'),new Option('Size','size'));
        sort.style.cssText='position:fixed;top:20px;left:10px;z-index:10000';document.body.append(sort);
      });
      const sort=page.locator('#touch-sort'),idle=await sort.evaluate(background);
      await sort.tap();await sort.selectOption('size');
      await sort.evaluate(refocus);
      expect(await sort.evaluate(background),host+' sort after touch').toBe(idle);
      await sort.evaluate(node=>node.remove());
      await page.evaluate(()=>document.getElementById('appearance-dialog').showModal());
      for(const id of ['appearance-theme','appearance-density','appearance-list-density']){
        const control=page.locator('#'+id);await control.focus();await page.keyboard.press('ArrowDown');
        expect(await control.evaluate(node=>getComputedStyle(node).outlineStyle),host+' '+id).toBe('solid');await expect(control).toBeFocused();
        const idle=await control.evaluate(background);await control.tap();await control.evaluate(refocus);
        expect(await control.evaluate(background)).toBe(idle);
        expect(await control.evaluate(node=>getComputedStyle(node).outlineStyle)).toBe('none');
      }
      await page.keyboard.press('Escape');
      const picker=page.locator('.client-picker');await picker.focus();await page.keyboard.press('Enter');
      await expect(page.locator('.client-picker-dialog')).toBeVisible();await page.locator('.client-picker-options [data-client-id="codex"]').press('Enter');
      await expect(picker).toBeFocused();expect(await picker.evaluate(node=>getComputedStyle(node).outlineStyle),host+' custom client picker').toBe('solid');
      await page.keyboard.press('Enter');await page.keyboard.press('Escape');await expect(picker).toBeFocused();
      await page.evaluate(()=>{
        document.getElementById('chat').hidden=false;document.getElementById('welcome').hidden=true;document.getElementById('app').classList.add('chat-open');
        state={status:'active',connected:true};document.getElementById('message').value='Synthetic unsent draft';composerToolbar.setCollapsed(false);
        const submit=composerToolbar.submitControl;submit.send.disabled=false;submit.stop.hidden=false;submit.mode.disabled=false;
        for(const option of submit.mode.options)option.disabled=false;submit.sync();
      });
      const caret=page.locator('#chat .composer-submit-caret');await expect(caret).toBeVisible();await caret.focus();await page.keyboard.press('Enter');
      await expect(page.locator('.composer-submit-menu[open]')).toBeVisible();await page.keyboard.press('Escape');await expect(caret).toBeFocused();
      await page.keyboard.press('ArrowDown');await page.keyboard.press('Enter');await expect(caret).toBeFocused();
      const custom=await caret.evaluate(node=>({outline:getComputedStyle(node).outlineStyle,shadow:getComputedStyle(node).boxShadow}));
      expect(custom.outline,host+' custom follow-up picker').toBe('solid');expect(custom.shadow).toBe('none');
      expect(await page.locator('#message').inputValue()).toBe('Synthetic unsent draft');
      results.push({host,keyboard,touch,custom});
    }finally{await context.close();}
  }
  await test.info().attach('select-focus',{body:JSON.stringify(results,null,2),contentType:'application/json'});
});

test('reading density controls both chat-list modes and preserves their visible conversation',async({page})=>{
  await ready(page,'session-menu');
  await page.waitForFunction(()=>document.querySelectorAll('#sessions .session').length>0);
  await page.evaluate(()=>BridgeUpdates.suspend()); // Keep synthetic rows stable during layout measurements.
  await page.evaluate(readFileSync(path.join(__dirname,'chat-list-density.browser.js'),'utf8'));
  const measurements=[];
  for(const width of [390,844,1440]){
    await page.setViewportSize({width,height:844});
    const result=await page.evaluate(()=>runChatListDensityChecks());
    expect(result.passed).toBeGreaterThan(150);measurements.push(...result.measurements);
    if(width===390||width===1440)for(const density of width===390?['standard','compact']:['standard']){
      await page.evaluate(async density=>{
        showProjectListPreview();
        const select=document.getElementById('appearance-list-density');select.value=density;select.onchange();
        await new Promise(requestAnimationFrame);document.getElementById('sessions').scrollTop=0;await new Promise(requestAnimationFrame);
      },density);
      await page.screenshot({path:test.info().outputPath('density-'+width+'-'+density+'.png')});
      if(width===390&&density==='compact'){
        const appearance=await page.evaluate(()=>JSON.parse(localStorage.getItem('bridge-appearance')));
        await page.evaluate(async()=>{document.querySelector('#appearance-list-font output').dispatchEvent(new KeyboardEvent('keydown',{key:'End',bubbles:true}));await new Promise(requestAnimationFrame);await new Promise(requestAnimationFrame);});
        await page.screenshot({path:test.info().outputPath('list-font-28-390.png')});
        await page.evaluate(async appearance=>{localStorage.setItem('bridge-appearance',JSON.stringify(appearance));document.dispatchEvent(new CustomEvent('bridge-appearance-restored',{detail:appearance}));await new Promise(requestAnimationFrame);},appearance);
      }
      if(width===390&&density==='standard'){await page.evaluate(()=>{document.getElementById('appearance-dialog').showModal();document.getElementById('appearance-list-font').scrollIntoView({block:'center'});});await page.screenshot({path:test.info().outputPath('reading-settings-390.png')});await page.evaluate(()=>document.getElementById('appearance-dialog').close());}
    }
  }
  const geometry=test.info().outputPath('chat-list-density-geometry.json');writeFileSync(geometry,JSON.stringify(measurements,null,2));
  await test.info().attach('chat-list-density-geometry',{path:geometry,contentType:'application/json'});
});

test('native connection shows persistent registration failures and next-launch readiness',async({page})=>{
  await ready(page);
  await page.evaluate(()=>BridgeFeatures.load('accounts'));
  const result=await page.evaluate(()=>{
    const checks=[];
    for(const desktop of [false,true]){
      const root=document.createElement('div');root.style.cssText='position:fixed;inset:0;background:white;overflow:auto;z-index:999999';document.body.append(root);
      let writes=0;const panel=new AccountsPanel({root,desktop,read:async()=>({}),request:async()=>{writes++;return {};}});
      const value={accounts:[],canManageDesktop:true,switch:{operation:'desktopRuntime',phase:'complete'},desktopRuntime:{supported:true,configured:true,preparation:{state:'ready'},launchRegistration:{state:'failed',error:'fixture conflict'}}};
      panel.accept(value);
      checks.push(!panel.runtimeRegistration.hidden&&panel.runtimeRegistration.textContent.includes('fixture conflict')&&panel.runtimeRegistration.textContent.includes('当前连接可用'));
      panel.accept({...value,desktopRuntime:{...value.desktopRuntime,preparation:{state:'waiting',taskStateUnavailable:true},launchRegistration:{state:'ready'},currentLaunch:{state:'not-loaded'}}});
      checks.push(panel.runtimeRegistration.textContent.includes('组件尚未加载')&&!panel.forceInitializeRuntime.hidden);
      panel.accept({...value,desktopRuntime:{...value.desktopRuntime,preparation:{state:'waiting',taskStateUnavailable:true},launchRegistration:{state:'ready'},currentLaunch:{state:'loaded'}}});
      checks.push(panel.runtimeRegistration.textContent.includes('本次 Codex 已加载'));
      panel.accept({...value,desktopRuntime:{...value.desktopRuntime,disabled:true,preparation:{state:'disabled'},launchRegistration:{state:'ready'}}});
      checks.push(panel.runtimeRegistration.hidden&&panel.runtimeRegistration.textContent===''&&panel.initializeRuntime.textContent==='重新启用原生连接');
      checks.push(writes===0);panel.clear();root.remove();
    }
    return checks;
  });
  expect(result).toEqual([true,true,true,true,true,true,true,true,true,true]);
});

test('Rust local runtime release stays separate from readonly accounts in the original panel',async({page})=>{
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('accounts'));
  const initial=await page.evaluate(async()=>{
    const root=document.createElement('div');root.id='rust-runtime-fixture';root.style.cssText='position:fixed;inset:0;background:white;overflow:auto;z-index:999999';document.body.append(root);
    const value={accounts:[],readOnlySnapshot:true,canManageDesktop:false,current:{status:'unknown'},
      desktopRuntime:{supported:true,configured:true,localDesktop:true,canManage:true,releaseSupported:true,initializationSupported:false,
        statusText:'本次 Codex 已加载原生连接组件。',preparation:{state:'ready'}}};
    window.__runtimeRequests=[];window.__runtimePanel=new AccountsPanel({root,desktop:true,read:async()=>value,request:async request=>{
      window.__runtimeRequests.push(request);return {...value,desktopRuntime:{...value.desktopRuntime,disabled:true,preparation:{state:'disabled'}}};
    }});
    const panel=window.__runtimePanel;panel.accept(value);
    await panel.perform({action:'management',mode:'external'});
    await panel.perform({action:'initializeDesktopRuntime',confirmed:true,tasksConfirmed:true,requestId:'11111111-1111-4111-8111-111111111111'});
    await panel.perform({action:'releaseDesktopRuntime',confirmed:true,home:'C:/foreign'});
    return {writes:window.__runtimeRequests.length,initializeHidden:panel.initializeRuntime.hidden,forceHidden:panel.forceInitializeRuntime.hidden};
  });
  expect(initial).toEqual({writes:0,initializeHidden:true,forceHidden:true});
  const panel=page.locator('#rust-runtime-fixture');
  await expect(panel.getByText('本次 Codex 已加载原生连接组件。',{exact:true})).toBeVisible();
  page.once('dialog',dialog=>dialog.dismiss());
  await panel.getByRole('button',{name:'解除桌面 App 接管',exact:true}).click();
  expect(await page.evaluate(()=>window.__runtimeRequests)).toEqual([]);
  page.once('dialog',dialog=>dialog.accept());
  await panel.getByRole('button',{name:'解除桌面 App 接管',exact:true}).click();
  await expect.poll(()=>page.evaluate(()=>window.__runtimeRequests)).toEqual([{action:'releaseDesktopRuntime',confirmed:true}]);
  await expect(panel.getByRole('button',{name:'解除桌面 App 接管',exact:true})).toBeHidden();
  expect(await page.evaluate(()=>window.__runtimePanel.value.readOnlySnapshot)).toBe(true);
  await page.evaluate(()=>{window.__runtimePanel.clear();document.getElementById('rust-runtime-fixture').remove();});
});

test('Git diff reading controls change rendered text and persist in historical diffs',async({page})=>{
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(()=>{
    const node=(tag,cls='',text)=>{const element=document.createElement(tag);element.className=cls;if(text!==undefined)element.textContent=text;return element;};
    const body=node('div');body.id='diff-reading-fixture';body.style.cssText='position:fixed;inset:0;background:white;z-index:99999;overflow:auto';document.body.append(body);
    const workbench={node,button(text,action,label){const element=node('button','',text);element.onclick=action;if(label)element.setAttribute('aria-label',label);return element;},
      url:()=>'/fixture?diff=1',request:async()=>window.__readingDiff};
    window.__readingDiff={kind:'text',text:'@@ -1,40 +1,40 @@\n'+Array.from({length:40},(_,i)=>'+'+'changed '+i+' '+('long_content_'.repeat(50))).join('\n')};
    window.__readingPanel=new GitPanel(workbench,{}, {body});
    const header=node('div','wb-git-diff-head'),content=node('div','wb-git-diff');content.style.height='240px';content.style.flex='none';body.append(header,content);
    window.__readingPanel.renderDiff(window.__readingDiff,content,header);
  });
  const fixture=page.locator('#diff-reading-fixture'),diff=fixture.locator('.wb-git-diff'),code=diff.locator('code').nth(1);
  const original=await diff.textContent();
  expect(await diff.evaluate(el=>el.scrollWidth>el.clientWidth)).toBe(true);
  await fixture.locator('summary').click();
  const before=await code.evaluate(el=>parseFloat(getComputedStyle(el).fontSize));
  await fixture.getByRole('button',{name:'增大所有文件字号',exact:true}).click();
  expect(await code.evaluate(el=>parseFloat(getComputedStyle(el).fontSize))).toBe(before+1);
  await diff.evaluate(el=>el.scrollTop=90);
  await fixture.getByRole('button',{name:'自动换行',exact:true}).click();
  expect(await diff.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  expect(await diff.evaluate(el=>el.scrollTop)).toBe(90);
  expect(await diff.textContent()).toBe(original);
  await expect(diff.locator('.added .wb-diff-number').nth(1)).toHaveText('1');
  await page.evaluate(async()=>{const area=document.createElement('div');document.getElementById('diff-reading-fixture').replaceChildren(area);await window.__readingPanel.showHistoricalDiff('fixture','file.txt',area);});
  await expect(diff).toHaveAttribute('data-wrap','true');
  expect(await code.evaluate(el=>parseFloat(getComputedStyle(el).fontSize))).toBe(before+1);
  expect(await diff.textContent()).toBe(original);
  await page.evaluate(()=>{window.__readingPanel.dispose();document.getElementById('diff-reading-fixture').remove();});
});

test('Codex initialization is available remotely and shares one confirmed native transaction',async({page})=>{
  await ready(page,'session-menu');
  await page.waitForFunction(()=>typeof clientNavigation!=='undefined'&&clientNavigation.clients.length>0);
  await page.evaluate(readFileSync(path.join(__dirname,'codex-initialization.browser.js'),'utf8'));
  const result=await page.evaluate(()=>runCodexInitializationChecks());
  expect(result.passed).toBe(8);
  const panelScripts=['shared/controls.js','features/clients/desktop-sessions.js']
    .map(file=>readFileSync(path.join(__dirname,'../../desktop',file),'utf8')).join('\n');
  await page.evaluate(panelScripts+'\nwindow.DesktopConnectionsPanel=DesktopConnectionsPanel;void 0;');
  const desktop=await page.evaluate(()=>runCodexGatewayInitializationChecks());
  expect(desktop.passed).toBe(4);
});

test('Git history remains available after an oversized changes list and loads older commits by page', async ({page}) => {
  await ready(page);
  await page.evaluate(readFileSync(path.join(__dirname,'../../web/features/workspace/git-panel.js'),'utf8'));
  const result = await page.evaluate(async () => {
    const body = document.createElement('div'); document.body.append(body);
    let statusRequests = 0; const historyRequests = [];
    const workbench = {
      node(tag, cls = '', text) {
        const node = document.createElement(tag); node.className = cls;
        if (text !== undefined) node.textContent = BridgeI18n.t(text);
        return node;
      },
      button(text, action) { const node = this.node('button', '', text); node.onclick = action; return node; },
      raw(node) { return node; },
      url: (_session, operation) => '/fixture/' + operation + '?',
      async request(url) {
        if (url.includes('git-status')) { statusRequests++; throw Error('Git 变更列表过大或不可读取'); }
        historyRequests.push(url);
        return {commits:[{id:'a'.repeat(40),parents:[],author:'Fixture',date:'2026-11-20T00:00:00Z',subject:'Latest commit',refs:'HEAD -> main'}],hasMore:true};
      }
    };
    const panel = new GitPanel(workbench, {host:'remote:fixture'}, {body});
    const wait = async predicate => { for (let i = 0; i < 100; i++) { if (predicate()) return; await new Promise(resolve => setTimeout(resolve, 5)); } throw Error('Git history fixture did not settle'); };
    await panel.load();
    await wait(() => !!body.querySelector('.wb-history-row'));
    const latestVisibleByDefault = body.querySelector('.wb-history-row')?.textContent.includes('Latest commit') || false;
    const firstLimit = new URL(historyRequests[0], location.href).searchParams.get('limit');
    body.querySelector('.wb-history-list button:last-child').click(); await wait(() => historyRequests.length === 2);
    await wait(() => body.querySelector('.wb-history-list')?.textContent.includes('加载更早的提交'));
    const nextLimit = new URL(historyRequests[1], location.href).searchParams.get('limit');
    body.querySelector('.wb-git-modes button:first-child').click();
    await wait(() => statusRequests === 1 && !!body.querySelector('.wb-status.error'));
    const navigationVisible = !!body.querySelector('.wb-git-modes') && body.querySelectorAll('.wb-git-modes button').length === 3;
    const changeErrorVisible = !!body.querySelector('.wb-status.error');
    body.querySelector('.wb-git-modes button:nth-child(2)').click(); await wait(() => historyRequests.length === 3);
    panel.dispose(); body.remove();
    return {statusRequests, historyRequests:historyRequests.length, navigationVisible, changeErrorVisible, latestVisibleByDefault, firstLimit, nextLimit};
  });
  expect(result).toEqual({statusRequests:1,historyRequests:3,navigationVisible:true,changeErrorVisible:true,latestVisibleByDefault:true,firstLimit:'40',nextLimit:'80'});
});

async function historyCacheFixture(browser,viewport){
  const context=await browser.newContext({viewport});
  await context.route('**/*',route=>new URL(route.request().url()).origin==='https://history-cache.fixture.invalid'
    ?route.fulfill({contentType:'text/html',body:'<!doctype html><title>Synthetic history cache</title><body></body>'}):route.abort());
  const page=async()=>{const result=await context.newPage();await result.goto('https://history-cache.fixture.invalid/');
    await result.addScriptTag({content:readFileSync(path.join(__dirname,'../../web/features/chat/history-cache.js'),'utf8')});return result;};
  return {context,page};
}

test('persistent history cache isolates scopes retains valid pages and survives unavailable IndexedDB',async({browser},info)=>{
  const fixture=await historyCacheFixture(browser,info.project.use.viewport);
  try{
    const page=await fixture.page();await page.addScriptTag({content:readFileSync(path.join(__dirname,'history-cache.browser.js'),'utf8')});
    const result=await page.evaluate(()=>runHistoryCacheBrowserChecks());
    expect(result.failures).toEqual([]);expect(result.passed).toBe(13);
  }finally{await fixture.context.close();}
});

test('history cache logout session and namespace forget defeat stale writes from another real page',async({browser},info)=>{
  const fixture=await historyCacheFixture(browser,info.project.use.viewport);
  try{
    const writer=await fixture.page(),cleaner=await fixture.page();
    for(const page of [writer,cleaner])await page.evaluate(()=>{window.__historyClock=1000000;window.__historyCache=new ChatHistoryCache(indexedDB,()=>window.__historyClock);});
    for(const mode of ['session','namespace','logout']){
      const scope=JSON.stringify(['auth-a','host-a','claude',mode+'-race']),namespace=JSON.stringify(['auth-a','host-a','claude']),other=JSON.stringify(['auth-a','host-a','codex','keep']);
      await cleaner.evaluate(async other=>{await __historyCache.forget();window.__historyClock+=10;await __historyCache.write(other,'recent',{text:'keep'});},other);
      const now=await cleaner.evaluate(()=>window.__historyClock);
      await writer.evaluate(async({scope,now})=>{
        window.__historyClock=now;const db=await __historyCache.open();let release;const gate=new Promise(resolve=>release=resolve);
        window.__restoreOpen=__historyCache.open.bind(__historyCache);__historyCache.open=async()=>{await gate;return db;};window.__releaseWrite=release;
        window.__staleWrite=__historyCache.write(scope,'recent',{text:'old cached history'});
      },{scope,now});
      await cleaner.evaluate(async({scope,mode,namespace})=>{window.__historyClock++;if(mode==='namespace')await __historyCache.forgetNamespace(namespace);else await __historyCache.forget(mode==='logout'?undefined:scope);},{scope,mode,namespace});
      expect(await writer.evaluate(async now=>{window.__historyClock=now;window.__releaseWrite();const written=await window.__staleWrite;__historyCache.open=window.__restoreOpen;return written;},now+1)).toBe(false);
      expect(await cleaner.evaluate(scope=>__historyCache.read(scope),scope)).toBeNull();
      expect(await cleaner.evaluate(other=>__historyCache.read(other),other)).toEqual(mode==='logout'?null:{text:'keep'});
      expect(await writer.evaluate(async({scope,now})=>{window.__historyClock=now+2;return __historyCache.write(scope,'recent',{text:'new history'});},{scope,now})).toBe(true);
      expect(await cleaner.evaluate(async({scope,now})=>{window.__historyClock=now+2;return __historyCache.read(scope);},{scope,now})).toEqual({text:'new history'});
    }
  }finally{await fixture.context.close();}
});

test('quota account switch stays below native connection and syncs across gateway pages', async ({page, context}, info) => {
  let enabled=false;
  const streams=new Map();
  const publish=()=>{for(const [socket,specs] of streams){const index=specs.findIndex(spec=>spec.kind==='quota-continuation');if(index>=0)socket.send(JSON.stringify({changed:[index],unavailable:[]}));}};
  const subscribers=()=>[...streams.values()].filter(specs=>specs.some(spec=>spec.kind==='quota-continuation')).length;
  await context.routeWebSocket('**/api/updates',socket=>{
    socket.onMessage(data=>{streams.set(socket,JSON.parse(data).specs);publish();});
    socket.onClose(()=>streams.delete(socket));
  });
  await context.route('**/api/accounts',route=>route.fulfill({json:{accounts:[],current:{kind:'signedOut',status:'ready'},switch:{phase:'complete'},desktopRuntime:{supported:true,configured:true},canManageDesktop:true}}));
  await context.route('**/api/quota-continuation',async route=>{
    if(route.request().method()==='POST')enabled=route.request().postDataJSON().enabled;
    await route.fulfill({contentType:'application/json',body:JSON.stringify({enabled,error:''})});
    if(route.request().method()==='POST')publish();
  });
  await ready(page,'session-menu');
  await expect(page.locator('#sidebar #quota-continue-enabled')).toHaveCount(0);
  await expect(page.locator('#quota-continue-enabled')).toBeHidden();
  await page.locator('#accounts-button').click();
  expect(await page.locator('#quota-continue-setting').evaluate(node=>node.previousElementSibling.classList.contains('accounts-native-runtime'))).toBe(true);
  const toggle=page.locator('#quota-continue-enabled');
  await expect(toggle).toBeVisible();await expect(toggle).toBeEnabled();
  await expect.poll(subscribers).toBe(1);
  await expect(toggle).not.toBeChecked();await toggle.check();
  await expect(toggle).toBeChecked();
  const other=await context.newPage();
  await ready(other,'session-menu');
  await other.locator('#accounts-button').click();
  await expect(other.locator('#quota-continue-enabled')).toBeChecked();
  await expect.poll(subscribers).toBe(2);
  await other.locator('#quota-continue-enabled').uncheck();
  await page.bringToFront();
  await expect(toggle).not.toBeChecked({timeout:15000});
  await expect(page.locator('#quota-continue-error')).toBeEmpty();
  await page.evaluate(()=>document.getElementById('accounts-dialog').close());
  await expect.poll(subscribers).toBe(1);
  await other.locator('#quota-continue-enabled').check();
  await page.locator('#accounts-button').click();
  await expect(toggle).toBeChecked();
  await expect.poll(subscribers).toBe(2);
  await info.attach('quota-account-switch',{body:await page.screenshot({path:path.resolve(__dirname,'../../.tmp/quota-account-'+info.project.name+'.png')}),contentType:'image/png'});
  await other.close();
});

test('remembered login describes the configured idle window and handles older gateways', async ({page}) => {
  let rememberHours;
  await page.route('**/api/auth', route => route.fulfill({json: {authenticated: false, passwordless: false, rememberHours}}));
  for (const [hours, text] of [[undefined, '7 天'], [1, '1 小时'], [0, '不自动过期'], [48, '2 天']]) {
    rememberHours = hours;
    await ready(page);
    await expect(page.locator('.remember-login')).toContainText(text);
    await expect(page.locator('#remember-login')).toBeChecked();
  }
});

test('login status follows language changes without resetting attempts or credentials', async ({page}) => {
  await page.route('**/api/auth', route => route.fulfill({json: {
    authenticated: false, passwordless: false, rememberHours: 36,
    loginStatus: {attemptsRemaining: 3, attemptLimit: 5, blocked: false},
  }}));
  await ready(page);
  await page.locator('#password').fill('synthetic-unsent-password');
  await page.locator('#phone-language').selectOption('en');
  await expect(page.locator('.remember-login')).toContainText('36 hours');
  await expect(page.locator('#login-attempts')).toHaveText('Attempts remaining: 3/5; 5 consecutive failures will block this IP.');
  await page.locator('#phone-language').selectOption('zh');
  await expect(page.locator('#login-attempts')).toHaveText('剩余尝试次数：3/5；连续输错 5 次将封禁此 IP。');
  // Native/shared language changes also use the public language event.
  await page.evaluate(() => BridgeI18n.setLanguage('en'));
  await expect(page.locator('#login-attempts')).toHaveText('Attempts remaining: 3/5; 5 consecutive failures will block this IP.');
  await expect(page.locator('#password')).toHaveValue('synthetic-unsent-password');
  await expect(page.locator('#login-button')).toBeEnabled();
  await page.evaluate(() => renderLoginStatus({attemptsRemaining: 0, attemptLimit: 5, blocked: true}));
  await expect(page.locator('.remember-login')).toContainText('36 hours');
  await expect(page.locator('#login-attempts')).toHaveText( 'This IP is blocked. Unblock it under Login devices in the desktop gateway app.');
  await page.locator('#phone-language').selectOption('zh');
  await expect(page.locator('#login-attempts')).toHaveText('此 IP 已被封禁，请在电脑网关 App 的“登录设备”中解除。');
  await expect(page.locator('#login-button')).toBeDisabled();
});

test('shared composer preserves complete loading and unsupported slots', async ({page}, testInfo) => {
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(readFileSync(path.join(__dirname,'shared-composer-loading.browser.js'),'utf8'));
  for(const width of [320,350,390,1280]){
    await page.setViewportSize({width,height:844});
    for(const language of ['zh','en']){
      await page.evaluate(language=>BridgeI18n.setLanguage(language),language);
      const result=await page.evaluate(()=>runSharedComposerLoadingChecks());
      expect(result.requests).toBe(0);expect(result.checks).toBeGreaterThan(80);
      await testInfo.attach(`composer-${width}-${language}`,{body:JSON.stringify(result),contentType:'application/json'});
    }
  }
});

test('Codex main composer columns and mixed capability states remain distinct', async ({page}, testInfo) => {
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(readFileSync(path.join(__dirname,'shared-composer-loading.browser.js'),'utf8'));
  for(const width of [320,390]){
    await page.setViewportSize({width,height:844});
    for(const language of ['zh','en']){
      await page.evaluate(language=>BridgeI18n.setLanguage(language),language);
      const result=await page.evaluate(()=>runComposerReviewRegressionChecks());
      expect(result.requests).toBe(0);expect(result.checks).toBe(18);
      await testInfo.attach(`composer-review-${width}-${language}`,{body:JSON.stringify(result),contentType:'application/json'});
    }
  }
});

test('Rust CLI joins questions explicitly and releases only the selected connection',async({page})=>{
  await ready(page);
  const joined=await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    BridgeI18n.setLanguage('zh');
    listIdentity='fixture';currentId=crypto.randomUUID();currentHost='local';
    const access={gateway:'rust',source:'cli',canReconnect:true,questionJoinRequired:true};
    state={id:currentId,host:currentHost,title:'Fixture CLI',connected:true,access};
    const requests=[];
    api=async(url,body)=>{requests.push({url,body});return {status:'connected'};};
    chatTimeline={refreshMeta:async()=>{
      state.access={...access,questionJoinRequired:false};
      renderConnectionNotice(state,sessionAccess(state.access));
    }};
    renderConnectionNotice(state,sessionAccess(access));
    const prompt=!$('notice').hidden&&!$('reconnect').hidden&&$('reconnect').textContent==='继续会话';
    const passive=requests.length;
    await $('reconnect').onclick();
    const connection={key:crypto.randomUUID(),sessionId:currentId,host:currentHost,provider:'codex'};
    const other={...connection,sessionId:crypto.randomUUID(),key:crypto.randomUUID()};
    const snapshot={connections:[other,connection],operations:[]};
    cliConnectionsPanel.request=async(url,body)=>{
      if(url!=='/api/cli-connections')throw Error('Unexpected CLI route');
      if(!body)return snapshot;
      window.releaseRequests.push(body);
      const receipt={id:body.id,mode:body.mode,results:[{...connection,status:'released'}]};
      snapshot.connections=[other];snapshot.operations.push(receipt);
      return receipt;
    };
    window.releaseRequests=[];
    getSessionMenu().show(sessionMenuContext(state),{element:$('reconnect'),x:20,y:20});
    return {prompt,passive,requests,hidden:$('notice').hidden,connection};
  });
  expect(joined.prompt).toBe(true);
  expect(joined.passive).toBe(0);
  expect(joined.requests).toEqual([{url:'/api/sessions/'+joined.connection.sessionId+'/reconnect?host=local',body:{activate:true}}]);
  expect(joined.hidden).toBe(true);
  const menu=page.locator('dialog.session-menu');
  await expect(menu.getByText('检查 CLI 网络',{exact:true})).toHaveCount(0);
  await menu.getByRole('button',{name:'释放 CLI 连接',exact:true}).click();
  const panel=page.locator('dialog.cli-connections-panel');
  await expect(panel.locator('.cli-release-row')).toHaveCount(1);
  await panel.getByRole('button',{name:'释放连接…',exact:true}).click();
  await expect(panel.getByText(joined.connection.sessionId,{exact:true})).toBeVisible();
  expect(await page.evaluate(()=>window.releaseRequests)).toEqual([]);
  await panel.getByRole('button',{name:'确认释放',exact:true}).click();
  await expect(panel.locator('.cli-release-history')).toBeVisible();
  expect(await page.evaluate(()=>window.releaseRequests)).toEqual([
    {id:expect.any(String),mode:'wait',connections:[joined.connection.key]}
  ]);
});

test('CLI release panel separates Agent host and home while retaining operation history', async ({page}, testInfo) => {
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(readFileSync(path.join(__dirname,'cli-release.browser.js'),'utf8'));
  for(const width of [320,390,1280]){
    await page.setViewportSize({width,height:844});
    for(const language of ['zh','en']){
      await page.evaluate(language=>BridgeI18n.setLanguage(language),language);
      const result=await page.evaluate(()=>runCliReleaseChecks());
      expect(result.modelRequests).toBe(0);expect(result.passed).toBeGreaterThan(35);
      await testInfo.attach(`cli-release-${width}-${language}`,{body:JSON.stringify(result),contentType:'application/json'});
    }
  }
});

test('image preview has one header row and a bottom save icon', async ({page}, testInfo) => {
  for (const width of [320,390,844,1280]) {
    await page.setViewportSize({width,height:844});
    await ready(page);
    await page.evaluate(()=>BridgeFeatures.load('chat'));
    await page.evaluate(readFileSync(path.join(__dirname,'image-save.browser.js'),'utf8'));
    for (const language of ['zh','en']) {
      await page.evaluate(language=>BridgeI18n.setLanguage(language),language);
      expect((await page.evaluate(()=>runImageSaveChecks())).passed).toBe(47);
    }
  }
  await page.setViewportSize({width:390,height:844});
  await page.evaluate(()=>{
    BridgeI18n.setLanguage('zh');
    BridgeImageViewer.configureComposer({scope:()=> 'fixture',canReuse:()=>true,add:()=>true});
    const button=document.createElement('button');document.body.append(button);
    button.dataset.imagePreview='/api/sessions/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/uploads/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/preview';
    button.dataset.imageName='Screenshot_2026-11-01_很长的原始图片文件名.png';button.click();
  });
  await testInfo.attach('image-toolbar',{body:await page.screenshot(),contentType:'image/png'});
});

test('shared chat media preserves file actions and waits for playback', async ({page}, testInfo) => {
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(readFileSync(path.join(__dirname,'chat-media.browser.js'),'utf8'));
  const result=await page.evaluate(()=>runChatMediaChecks());
  expect(result.passed).toBe(12);
  await testInfo.attach('chat-media',{body:JSON.stringify(result),contentType:'application/json'});
});

test('Markdown, literal code and math rendering', async ({page}, testInfo) => {
  await ready(page);
  await expect(page.locator('#bootstrap-status')).toBeHidden();
  await page.evaluate(async () => {
    await BridgeFeatures.load('chat');
    await BridgeFeatures.load('math');
    await document.fonts.ready;
  });
  for (const [file, count] of [['markdown', 15], ['math', 13]]) {
    const result = await page.evaluate(readFileSync(path.join(__dirname, file + '.browser.js'), 'utf8'));
    expect(result.passed).toBe(count);
    await testInfo.attach(file + '-checks', {body: JSON.stringify(result), contentType: 'application/json'});
  }
});

test('code syntax labels, safe highlighting, exact copy and shared lazy loading', async ({page}, testInfo) => {
  await ready(page);
  const requests=[];page.on('request',request=>{if(request.url().includes('/vendor/prism/'))requests.push(request.url());});
  const before=await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    const host=document.createElement('div');host.id='syntax-test';host.style.width='300px';document.body.append(host);
    const plain=document.createElement('div');host.append(plain);renderMarkdown(plain,'```\nabc\n```\n\n```unknown\n<script>literal</script>\n```');
    return [...plain.querySelectorAll('.code-language')].map(node=>node.textContent);
  });
  expect(before).toEqual(['纯文本','纯文本']);expect(requests).toHaveLength(0);
  const result=await page.evaluate(async()=>{
    const host=document.getElementById('syntax-test'),node=document.createElement('div');host.append(node);
    const source='from copy import deepcopy\na = "abc"\nprint(deepcopy(a))\n';
    const start=performance.now();renderMarkdown(node,'```py title=test.py\n'+source+'```\n\n```html\n<img src=x onerror=alert(1)>\n```');
    await BridgeFeatures.load('syntax');await Promise.resolve();
    const firstMs=performance.now()-start,code=node.querySelector('pre code'),header=node.querySelector('.code-header');
    const clipboard=window.BridgeClipboard,copied=[];
    try {window.BridgeClipboard={copy:getSource=>copied.push(getSource())};node.querySelector('.code-copy').click();}
    finally {window.BridgeClipboard=clipboard;}
    const light=getComputedStyle(code.querySelector('.token.keyword')).color;
    document.documentElement.dataset.theme='dark';
    const dark=getComputedStyle(code.querySelector('.token.keyword')).color;
    document.documentElement.dataset.theme='light';
    await BridgeFeatures.load('files');
    const preview=BridgeSourceView.create({name:'same.py',text:source});host.append(preview);
    return {firstMs,source,text:code.textContent,copied,labels:[...node.querySelectorAll('.code-language')].map(n=>n.textContent),
      tokens:code.querySelectorAll('.token').length,hostileElements:node.querySelectorAll('img,script').length,
      ordered:header.firstElementChild.className==='code-language' && header.lastElementChild.classList.contains('code-copy'),
      fits:host.scrollWidth<=301,light,dark,previewText:preview.querySelector('code').textContent,previewTokens:preview.querySelectorAll('.token').length};
  });
  expect(result.labels).toEqual(['Python','HTML']);expect(result.tokens).toBeGreaterThan(0);
  expect(result.text).toBe(result.source);expect(result.copied).toEqual([result.source]);expect(result.hostileElements).toBe(0);
  expect(result.ordered).toBe(true);expect(result.fits).toBe(true);expect(result.light).not.toBe(result.dark);
  expect(result.previewText).toBe(result.source);expect(result.previewTokens).toBeGreaterThan(0);expect(requests).toHaveLength(1);
  await testInfo.attach('syntax-result',{body:JSON.stringify(result),contentType:'application/json'});
  await testInfo.attach('syntax-preview',{body:await page.locator('#syntax-test').screenshot(),contentType:'image/png'});
});

test('code syntax leaves large, incomplete and unavailable code readable without replaying loads',async({page})=>{
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  const requests=[];page.on('request',request=>{if(request.url().includes('/vendor/prism/'))requests.push(request.url());});
  const large=await page.evaluate(()=>{
    const node=document.createElement('div');document.body.append(node);
    const text='print("x")\n'.repeat(6500);renderMarkdown(node,'```python\n'+text+'```');
    return {same:node.querySelector('code').textContent===text,tokens:node.querySelectorAll('.token').length,label:node.querySelector('.code-language').textContent};
  });
  expect(large).toEqual({same:true,tokens:0,label:'Python'});expect(requests).toHaveLength(0);
  await page.route('**/vendor/prism/**',route=>route.abort());
  const failed=await page.evaluate(async()=>{
    const node=document.createElement('div');document.body.append(node);
    renderMarkdown(node,'```js\nconst first = 1;');
    node.replaceChildren();
    renderMarkdown(node,'```js\nconst current = 2;');
    try {await BridgeFeatures.load('syntax');}catch(_){}
    return {text:node.querySelector('code').textContent,label:node.querySelector('.code-language').textContent};
  });
  expect(failed).toEqual({text:'const current = 2;',label:'JavaScript'});expect(requests).toHaveLength(1);
});

test('answering one pending card leaves the other independently answerable', async ({page}) => {
  await ready(page);
  const result = await page.evaluate(async () => {
    await BridgeFeatures.load('chat');
    const originalApi = api, originalId = currentId, originalHost = currentHost;
    const sent = [], cards = ['first', 'second'].map(id => ({id: 'async:questions:' + id,
      method: 'bridge/requestUserInputAsync', supported: true,
      params: {questions: [{id, question: id, options: []}]}}));
    try {
      currentId = 'synthetic-cards';currentHost = 'local';
      api = async (url, body) => {sent.push(body);return {status: 'accepted'};};
      renderApprovals(cards);
      const answer = async (card, value) => {
        card.querySelector('textarea').value = value;
        card.querySelector('form').dispatchEvent(new Event('submit', {cancelable: true}));
        await Promise.resolve();
      };
      await answer($('approvals').children[0], 'Yes');
      const beforeSnapshot = {count: $('approvals').children.length,
        secondEnabled: !$('approvals').children[1].querySelector('button').disabled};
      // The normalized live snapshot retains only the unanswered request.
      renderApprovals([cards[1]]);
      const remaining = $('approvals').firstElementChild;
      const afterSnapshot = {count: $('approvals').children.length,
        id: remaining.dataset.request, enabled: !remaining.querySelector('button').disabled};
      await answer(remaining, 'No');
      return {beforeSnapshot, afterSnapshot, sent};
    } finally {
      api = originalApi;currentId = originalId;currentHost = originalHost;
      renderApprovals([]);
    }
  });
  expect(result.beforeSnapshot).toEqual({count: 2, secondEnabled: true});
  expect(result.afterSnapshot).toEqual({count: 1, id: 'async:questions:second', enabled: true});
  expect(result.sent).toEqual([
    {requestId: 'async:questions:first', response: {answers: {first: ['Yes']}}},
    {requestId: 'async:questions:second', response: {answers: {second: ['No']}}},
  ]);
});

test('skipping one async question preserves other drafts and never submits them', async ({page}) => {
  await ready(page);
  const result = await page.evaluate(async () => {
    await BridgeFeatures.load('chat');
    const originalApi=api,originalId=currentId,originalHost=currentHost,sent=[];
    const cards=['first','other'].map(id=>({id:'async:skip:'+id,method:'bridge/requestUserInputAsync',supported:true,
      params:{questions:(id==='first'?['one','two']:['three']).map(id=>({id,question:id,options:[]}))}}));
    try{
      currentId='synthetic-skip';currentHost='local';renderApprovals(cards);
      const before=[...$('approvals').querySelectorAll('textarea')];
      ['discard','retain same card','retain other card'].forEach((value,index)=>before[index].value=value);
      api=async(url,body)=>{
        sent.push(body);
        if(body.response.action==='skip')return {status:'skipped',requests:[
          {...cards[0],params:{questions:[cards[0].params.questions[1]]}},cards[1]]};
        return {status:'accepted'};
      };
      $('approvals').querySelector('[data-action="skip-question"]').click();
      await Promise.resolve();await Promise.resolve();
      const remaining=[...$('approvals').querySelectorAll('textarea')];
      const afterSkip={drafts:remaining.map(node=>node.value),sameNodes:remaining[0]===before[1]&&remaining[1]===before[2],count:sent.length};
      $('approvals').firstElementChild.querySelector('form').dispatchEvent(new Event('submit',{cancelable:true}));
      await Promise.resolve();await Promise.resolve();
      return {afterSkip,sent};
    }finally{
      api=originalApi;currentId=originalId;currentHost=originalHost;
      renderApprovals([]);
    }
  });
  expect(result.afterSkip).toEqual({drafts:['retain same card','retain other card'],sameNodes:true,count:1});
  expect(result.sent).toEqual([
    {requestId:'async:skip:first',response:{action:'skip',questionId:'one'}},
    {requestId:'async:skip:first',response:{answers:{two:['retain same card']}}},
  ]);
});

test('late skip receipts cannot restore cards removed by newer snapshots', async ({page}) => {
  await ready(page);
  const result = await page.evaluate(async () => {
    await BridgeFeatures.load('chat');
    const originalApi=api,originalId=currentId,originalHost=currentHost,resolve=[];
    const cards=['one','two'].map(id=>({id:'async:race:'+id,method:'bridge/requestUserInputAsync',supported:true,
      params:{questions:[{id,question:id,options:[]}]}}));
    try{
      currentId='synthetic-race';currentHost='local';api=()=>new Promise(done=>resolve.push(done));
      renderApprovals(cards);
      for(const button of $('approvals').querySelectorAll('[data-action="skip-question"]'))button.click();
      // Newer live state has already removed both questions.
      renderApprovals([]);
      resolve[1]({status:'skipped',questionId:'two',requests:[]});
      await Promise.resolve();await Promise.resolve();
      resolve[0]({status:'skipped',questionId:'one',requests:[cards[1]]});
      await Promise.resolve();await Promise.resolve();
      return {count:$('approvals').children.length,calls:resolve.length};
    }finally{api=originalApi;currentId=originalId;currentHost=originalHost;renderApprovals([]);}
  });
  expect(result).toEqual({count:0,calls:2});
});

for (const scenario of ['success', 'css-once', 'js-twice', 'js-fatal', 'runtime',
  'opaque-error', 'external-runtime', 'external-rejection', 'app-cached-failure']) {
  test('startup and login: ' + scenario, async ({page}, testInfo) => {
    await ready(page, scenario);
    const evidence = await page.evaluate(async () => ({
      state: await (await fetch('/__state')).json(), probe: window.__startupTest,
      status: document.getElementById('bootstrap-status').dataset.state,
      diagnostic: document.getElementById('bootstrap-details').textContent,
    }));
    await testInfo.attach('startup-evidence', {body: JSON.stringify(evidence), contentType: 'application/json'});
    expect(evidence.state.writes).toEqual([]);
    await page.addScriptTag({url: '/__checks.js'});
    const result = await page.evaluate(() => runBootstrapBrowserChecks());
    expect(result.passed).toBe(true);
    expect(result.writes).toEqual([]);
    if (scenario === 'success') await expect(page.locator('#login')).toBeVisible();
  });
}

for(const [name,file,invoke] of [
  ['Codex continuous live display stays bounded without losing history', 'timeline', 'runTimelineSlidingWindowChecks'],
  ['shared desktop continuous live display stays bounded without losing history', 'desktop-history', 'runDesktopSlidingWindowChecks'],
]){
  test(name,async({page},testInfo)=>{
    await ready(page);await page.addScriptTag({url:'/timeline.js'});
    await page.route('**/__sliding-checks.js',route=>route.fulfill({contentType:'text/javascript',body:readFileSync(path.join(__dirname,file+'.browser.js'),'utf8')}));
    await page.addScriptTag({url:'/__sliding-checks.js'});
    const result=await page.evaluate(name=>globalThis[name](),invoke);
    expect(result.passed).toBeGreaterThan(0);
    await testInfo.attach('sliding-window-checks',{body:JSON.stringify(result),contentType:'application/json'});
  });
}

for (const [name, file, invoke] of [
  ['shared native rows remain chronological without task groups', 'activity-groups', 'runActivityGroupBrowserChecks'],
  ['shared history batches preserve reading and native row order', 'history-batches', 'runHistoryBatchBrowserChecks'],
  ['paperclip host reference and native attachment actions', 'host-file-reference', 'runHostFileReferenceChecks'],
  ['agent manual model and reasoning settings', 'agent-model-settings', 'runAgentModelSettingsChecks'],
  ['chat history, list entry and scroll position', 'desktop-history', 'runDesktopHistoryBrowserChecks'],
  ['shared chat reading state across refreshes', 'chat-reading-state', 'runChatReadingStateChecks'],
  ['native turn process folding experiment', 'turn-fold', 'runTurnFoldBrowserChecks'],
  ['account-scoped drafts and late send acknowledgement', 'persistent-drafts', 'runPersistentDraftTests'],
  ['page read recovery preserves accepted sends and drafts', 'page-read-recovery', 'runPageReadRecoveryChecks'],
  ['API form labels, layout and upstream model selection', 'api-form', 'runApiFormBrowserChecks'],
  ['shared session menu on desktop and mobile', 'session-menu', 'runSessionMenuBrowserChecks'],
  ['composer quotes retain draft and layout', 'composer-quotes', 'runComposerQuoteLayoutChecks'],
]) {
  test(name, async ({page}, testInfo) => {
    await ready(page, file==='agent-model-settings'?'session-menu':'success');
    await expect(page.locator('#bootstrap-status')).toBeHidden();
    if(file==='history-batches')await page.route('**/__browser/history-batches.browser.js',route=>route.fulfill({contentType:'text/javascript',body:readFileSync(path.join(__dirname,'history-batches.browser.js'),'utf8')}));
    if(file==='activity-groups'){
      await page.route('**/__browser/activity-groups.browser.js',route=>route.fulfill({contentType:'text/javascript',body:readFileSync(path.join(__dirname,'activity-groups.browser.js'),'utf8')}));
      await page.exposeBinding('__captureActivityGroup',async(source,value)=>{
        const screenshot=await source.page.screenshot({path:testInfo.outputPath('activity-groups-'+value.width+'-'+value.theme+'-'+value.size+'.png')});
        await testInfo.attach('activity-group-rendering',{body:screenshot,contentType:'image/png'});
      });
    }
    await page.addScriptTag({url: `/__browser/${file}.browser.js`});
    const result = await page.evaluate(name => globalThis[name](), invoke);
    expect(Array.isArray(result) ? result.length : result.passed).toBeGreaterThan(0);
    await testInfo.attach('checks', {body: JSON.stringify(result), contentType: 'application/json'});
  });
}

for (const provider of ['claude', 'deepseek']) {
  test(provider + ' project dialog and directory isolation', async ({page}) => {
    await ready(page);
    await page.addScriptTag({url: '/__browser/project-creation.browser.js'});
    const result = await page.evaluate(provider => runProjectCreationBrowserChecks({provider, language: 'zh'}), provider);
    expect(result.passed).toBeGreaterThan(0);
  });
}

test('Android app theme synchronizes list and chat without replacing drafts or other appearance settings',async({page})=>{
 await ready(page);
 const result=await page.evaluate(()=>{
  const input=document.getElementById('message'),root=document.documentElement,theme=document.getElementById('appearance-theme');
  input.value='keep this draft';const original=input,changes=[];
  document.addEventListener('bridge-theme-change',event=>changes.push(event.detail.theme));
  const accent=document.getElementById('appearance-accent');accent.value='#6655cc';accent.oninput();
  const native=(choice,dark)=>{window.BridgeNativeTheme={theme:choice,dark};document.dispatchEvent(new Event('bridge-native-theme'));return root.dataset.theme;};
  const states=[native('system',true),native('system',false),native('dark',false),native('light',true)];
  theme.value='dark';theme.onchange();states.push(root.dataset.theme);
  const saved=JSON.parse(localStorage.getItem('bridge-appearance'));
  return {states,changes,draft:input.value,sameInput:original===document.getElementById('message'),accent:saved.accent,choice:saved.theme};
 });
 expect(result).toEqual({states:['dark','light','dark','light','dark'],changes:['dark'],draft:'keep this draft',sameInput:true,accent:'#6655cc',choice:'dark'});
});

for(const provider of ['Codex','Claude','DSH']){
 test(provider+' list menu entry, themes and equal archive confirmation',async({page},testInfo)=>{
  await ready(page,'session-menu');
  await expect(page.locator('#login')).toBeHidden();
  await page.locator('#client-switch').getByRole('button',{name:provider,exact:true}).click();
  const row=page.locator('.session:visible').filter({hasText:provider+' · 页面交互验证'}).first();
  await expect(row).toBeVisible();
  const listIdentity=await row.getAttribute('data-id');
  const openMenu=async()=>{
   if(page.viewportSize().width<=640){
    await row.dispatchEvent('pointerdown',{pointerType:'touch',button:0,clientX:80,clientY:150});
    await expect(page.locator('dialog.session-menu')).toBeVisible();
    await row.dispatchEvent('pointerup',{pointerType:'touch',button:0});
    await row.dispatchEvent('click');
   }else await row.click({button:'right'});
  };
  for(const theme of ['light','dark']){
   await page.evaluate(theme=>{document.documentElement.dataset.theme=theme;},theme);
   await openMenu();
   const box=page.locator('dialog.session-menu');
   await expect(box).toBeVisible();
   await expect(page.locator('#app')).not.toHaveClass(/chat-open/);
   await expect(row).toHaveAttribute('data-id',listIdentity);
   await expect(box.locator('.sm-name strong')).toHaveText(provider+' · 页面交互验证');
   await expect(box.getByRole('button',{name:'聊天通知设置',exact:true})).toBeVisible();
   await expect(box.getByRole('button',{name:'项目',exact:true})).toHaveCount(1);
   await expect(box.getByRole('button',{name:'分区',exact:true})).toHaveCount(1);
   await box.evaluate(node=>Promise.all(node.getAnimations().map(a=>a.finished)));
   await page.screenshot({path:testInfo.outputPath(provider+'-'+theme+'-list.png')});
   await box.getByRole('button',{name:'会话详情',exact:true}).click();
   await page.keyboard.press('Escape');
   await expect(box.locator('.sm-name strong')).toHaveText(provider+' · 页面交互验证');
   await expect(page.locator('#app')).not.toHaveClass(/chat-open/);
   await page.keyboard.press('Escape');await expect(box).toHaveCount(0);
   await openMenu();
   await box.getByRole('button',{name:'修改聊天名称',exact:true}).click();
   await expect(box.getByRole('textbox',{name:'聊天名称',exact:true})).toHaveValue(provider+' · 页面交互验证');
   await box.getByRole('textbox',{name:'聊天名称',exact:true}).fill('返回不保存这个名称');
   await box.dispatchEvent('cancel',{cancelable:true});
   await expect(box.locator('.sm-name strong')).toHaveText(provider+' · 页面交互验证');
   for(const label of ['项目','分区']){
    await box.getByRole('button',{name:label,exact:true}).click();
    await expect(box.getByRole('button',{name:'示例'+label,exact:true})).toBeVisible();
    const local=provider==='Claude'||provider==='DSH'&&label==='分区';
    await expect(box.getByText('仅在 Bridge 中生效',{exact:true})).toHaveCount(local?1:0);
    await expect(box.getByRole('textbox',{name:label==='项目'?'新项目名称':'新分区名称',exact:true})).toHaveCount(local?1:0);
    await box.getByRole('button',{name:'返回会话菜单',exact:true}).click();
    await expect(box.locator('.sm-name strong')).toHaveText(provider+' · 页面交互验证');
   }
   await box.getByRole('button',{name:'停止任务并归档…',exact:true}).click();
   const confirm=box.getByRole('button',{name:'确认归档',exact:true}),cancel=box.getByRole('button',{name:'取消',exact:true});
   await expect(cancel).toBeFocused();
   const left=await confirm.boundingBox(),right=await cancel.boundingBox();
   expect(left.x).toBeLessThan(right.x);expect(Math.abs(left.width-right.width)).toBeLessThan(1);expect(left.height).toBe(right.height);
   const styles=await box.locator('.sm-confirm-actions button').evaluateAll(buttons=>buttons.map(b=>{const s=getComputedStyle(b);return [s.backgroundColor,s.color,s.borderRadius,s.fontSize];}));
   expect(styles[0]).toEqual(styles[1]);
   await page.screenshot({path:testInfo.outputPath(provider+'-'+theme+'-list-confirm.png')});
   await cancel.click();
   await expect(box.locator('.sm-name strong')).toHaveText(provider+' · 页面交互验证');
   await box.getByRole('button',{name:'停止任务并归档…',exact:true}).click();
   await box.dispatchEvent('cancel',{cancelable:true});
   await expect(box.locator('.sm-name strong')).toHaveText(provider+' · 页面交互验证');
   if(page.viewportSize().width<=640){
    const handle=box.locator('.sm-handle');
    await handle.dispatchEvent('pointerdown',{pointerType:'touch',pointerId:8,button:0,clientX:100,clientY:100});
    await handle.dispatchEvent('pointermove',{pointerType:'touch',pointerId:8,clientX:100,clientY:125});
    await handle.dispatchEvent('pointerup',{pointerType:'touch',pointerId:8,clientX:100,clientY:125});
    await expect(box).not.toHaveClass(/sm-returning/);
    await expect(box).toBeVisible();
    await handle.dispatchEvent('pointerdown',{pointerType:'touch',pointerId:8,button:0,clientX:100,clientY:100});
    await handle.dispatchEvent('pointermove',{pointerType:'touch',pointerId:8,clientX:100,clientY:260});
    await handle.dispatchEvent('pointerup',{pointerType:'touch',pointerId:8,clientX:100,clientY:260});
   }else await page.keyboard.press('Escape');
   await expect(box).toHaveCount(0);
  }
  const evidence=await page.evaluate(async()=>await(await fetch('/__state')).json());
  expect(evidence.writes.filter(path=>!path.endsWith('/activity'))).toEqual([]);
  expect(Object.keys(evidence.requests).filter(path=>/\/(detail|activate|resume)$/.test(path))).toEqual([]);
  expect(await page.evaluate(()=>window.__startupTest.errors)).toEqual([]);
 });
}

test('SSH report prioritizes failures and exposes only verified counts',async({page},info)=>{
  await ready(page);await page.setViewportSize({width:320,height:650});
  const local={host:'local',phase:'discovery',status:'ok',counts:{visible:32,cli:12,desktop:20,archived:4,ide:0,other:0},privatePath:'/secret'};
  let hosts=[local,{host:'remote-1',status:'unavailable',phase:'store',reason:'store_read_failed',alias:'secret'}];
  await page.route('**/api/sessions/diagnostics',route=>route.fulfill({json:{hosts}}));
  await page.evaluate(()=>{BridgeI18n.setLanguage('zh');document.querySelector('#open-session-diagnostics').click();});
  const dialog=page.locator('#session-diagnostics-dialog'),rows=dialog.locator('.diagnostic-host');
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText('历史读取失败');
  await expect(rows.first()).toHaveAttribute('open','');
  await expect(dialog).not.toContainText('secret');
  await rows.last().locator('summary').click();
  await expect(rows.last().locator('dd').first()).toHaveText('32');
  expect(await dialog.evaluate(d=>d.scrollWidth<=d.clientWidth+1)).toBe(true);
  await page.screenshot({path:info.outputPath('ssh.png')});
  hosts=[local];
  await dialog.locator('#session-diagnostics-refresh').click();
  await expect(rows).toHaveCount(1);
  await expect(dialog.locator('[role=status]')).toHaveText('可用电脑 1 台');
});

test('SSH retry lives in accounts and preserves other controls',async({page},testInfo)=>{
  await ready(page);
  await page.evaluate(()=>{
    const value={accounts:[],reminders:{},current:{status:'ready',name:'Local account'},switch:{phase:'idle'},
      sshHosts:[{host:'remote:fixture',label:'Offline SSH',state:'offline',enabled:true,identity:'stable',nextRetryAt:Date.now()/1000+60}]};
    window.__sshRetryCalls=[];
    accountsPanel.read=async()=>value;
    accountsPanel.request=async request=>{
      window.__sshRetryCalls.push(request);
      if(request.action==='setSshEnabled'){
        Object.assign(value.sshHosts[0],{enabled:request.enabled,state:request.enabled?'unknown':'disabled'});return value;
      }
      value.sshHosts[0].state='checking';return value;
    };
    accountsPanel.accept(value);document.getElementById('accounts-dialog').showModal();
  });
  const dialog=page.locator('#accounts-dialog');
  const retry=dialog.getByRole('button',{name:'重试 SSH 连接',exact:true});
  await expect(retry).toBeEnabled();
  await expect(dialog.getByText('Offline SSH',{exact:true})).toBeVisible();
  await expect(dialog.getByText(/下次自动重试/)).toBeVisible();
  await retry.scrollIntoViewIfNeeded();
  await page.screenshot({path:testInfo.outputPath('ssh-accounts-retry.png')});
  await retry.click();await expect(retry).toBeDisabled();
  expect(await page.evaluate(()=>window.__sshRetryCalls)).toEqual([{action:'retrySsh',host:'remote:fixture'}]);
  const toggle=dialog.getByRole('switch',{name:'Offline SSH'});
  await expect(toggle).toBeChecked();
  await toggle.click();await expect(toggle).not.toBeChecked();await expect(retry).toHaveCount(0);
  await toggle.click();await expect(toggle).toBeChecked();await expect(retry).toBeEnabled();
  expect(await page.evaluate(()=>window.__sshRetryCalls.slice(1))).toEqual([false,true].map(enabled=>({action:'setSshEnabled',host:'remote:fixture',identity:'stable',enabled})));
  await expect(dialog.getByRole('button',{name:'刷新',exact:true})).toBeEnabled();
});

test('Gemini announcements stay separate from personal usage and Codex settings',async({page},testInfo)=>{
  let enabled=false,reminder=false,checks=0,polls=0,checking=false,stale=false;
  const writes=[],now=Date.now()/1000;
  const posted=await page.evaluate(()=>{const date=new Date();date.setDate(date.getDate()-1);return date.setHours(6,51,0,0)/1000;});
  const text='Gemini quota on Antigravity is resetting.\n\nYour weekly refresh time is unchanged.\n\n<img src="test"> '+'x'.repeat(160);
  await page.route('**/api/accounts',route=>route.fulfill({json:{accounts:[],resetDynamicEnabled:true,geminiResetEnabled:enabled}}));
  await page.route('**/api/desktop-sessions/antigravity/accounts*',route=>route.fulfill({json:{
    accounts:[{id:'one',name:'Account A'},{id:'two',name:'Account B'}],capabilities:{quota:false},activeId:'one'
  }}));
  await page.route('**/api/accounts/gemini-reset*',route=>{
    const req=route.request(),body=req.postDataJSON(),check=new URL(req.url()).searchParams.get('check');
    if(body){writes.push(body);if('enabled'in body)enabled=body.enabled;if('reminder'in body)reminder=body.reminder;}
    if(enabled&&check){checks++;checking=check==='refresh';}
    else if(enabled&&!body&&!check){polls++;checking=false;}
    return route.fulfill({json:enabled?{enabled,reminder,state:stale?'error':'ready',stale,updatedAt:now,
      announcement:{at:posted,scope:'paid',provisional:true,text,url:stale?'javascript:bad':'https://x.com/example/status/12345'},
      refresh:{id:checks,checking,changed:false,instanceId:'gateway'}}:{enabled}});
  });
  await ready(page);
  const open=()=>page.evaluate(()=>{clientNavigation.provider='antigravity';openCurrentAccounts();});
  const dialog=page.locator('dialog[open]').filter({has:page.locator('.provider-account')});
  const card=dialog.locator('.accounts-global-reset');
  await open();await expect(dialog).toContainText('Account A');await expect(card).toBeHidden();
  expect(checks).toBe(0);
  await page.evaluate(async()=>{
    document.querySelector('dialog[open] .provider-account').closest('dialog').close();
    await loadResetDynamicSetting();
    document.querySelector('#appearance-gemini-reset').click();
  });
  await expect(page.locator('#appearance-gemini-reset')).toBeEnabled();
  await expect(page.locator('#appearance-reset-dynamic')).toBeChecked();
  await open();await expect(dialog).toContainText('Account B');
  await expect(card).toHaveCount(1);await expect(card).toContainText('待人工复核');
  await expect(card).toContainText('付费方案');await expect(card).not.toContainText('概率');
  const post=card.locator('.accounts-global-announcement'),footer=card.locator('.accounts-global-source');
  await expect(post).toContainText('公告原文');
  await expect(post).toContainText('发布于 昨天 06:51');
  await expect(post.locator('.accounts-global-announcement-text')).toHaveText(text);
  await expect(post.locator('img,.accounts-global-language')).toHaveCount(0);
  await expect(post.locator('a')).toHaveAttribute('href','https://x.com/example/status/12345');
  await expect(footer.locator('a')).toHaveAttribute('href','https://gemini-resets.com/zh-CN?ref=gh-codex-mobile-bridge');
  await expect(footer).toContainText('来源 Gemini Resets');
  await expect(footer).toContainText('更新于');
  await post.getByRole('button',{name:'展开全文'}).click();
  await expect(post.locator('.accounts-global-expand')).toHaveAttribute('aria-expanded','true');
  await expect(post.locator('.accounts-global-announcement-text')).toHaveCSS('white-space','pre-wrap');
  expect(await card.evaluate(el=>el.scrollWidth<=el.clientWidth)).toBe(true);
  expect(checks).toBe(1);expect(polls).toBe(0);
  await card.getByRole('button',{name:'开启重置动态提醒'}).click();
  await expect(card.getByRole('button',{name:'关闭重置动态提醒'})).toHaveAttribute('aria-pressed','true');
  await post.getByRole('button',{name:'收起全文'}).click();
  await expect(post.locator('.accounts-global-announcement-text')).toHaveCSS('white-space','normal');
  expect(writes).toEqual([{enabled:true},{reminder:true}]);
  await card.getByRole('button',{name:'刷新重置动态'}).click();
  await expect(card).toContainText('已检查，暂无新动态');
  expect(polls).toBe(1);expect(checks).toBe(2);
  expect(await card.evaluate(el=>el.scrollWidth<=el.clientWidth)).toBe(true);
  await page.screenshot({path:testInfo.outputPath('gemini-reset.png')});
  stale=true;
  await card.getByRole('button',{name:'刷新重置动态'}).click();
  await expect(card).toContainText('数据延迟');
  await expect(card.locator('a')).toHaveCount(1);
  await dialog.evaluate(el=>el.close());
  await page.waitForTimeout(1400);expect(polls).toBe(1);
});

test('Gemini announcements prefer the interface language and switch locally',async({page})=>{
  await ready(page);
  let reads=0;
  const text='Weekly refresh times are unchanged.',translated='每周的刷新时间保持不变。\n\n<img src="example"> '+'说明。'.repeat(45);
  await page.route('**/api/desktop-sessions/antigravity/accounts*',route=>route.fulfill({json:{
    accounts:[{id:'one',name:'Account A'}],capabilities:{quota:false},activeId:'one'
  }}));
  await page.route('**/api/accounts/gemini-reset*',route=>{
    reads++;
    return route.fulfill({json:{enabled:true,state:'ready',announcement:{at:Date.now()/1000,scope:'all',
      text,translation:{locale:'zh',text:translated},url:'https://x.com/demo/status/12345'}}});
  });
  await page.evaluate(()=>{clientNavigation.provider='antigravity';openCurrentAccounts();});
  const post=page.locator('dialog[open] .accounts-global-announcement'),body=post.locator('.accounts-global-announcement-text');
  await expect(post).toContainText('机器翻译');
  await expect(body).toHaveText(translated);
  await expect(post.locator('img')).toHaveCount(0);
  await post.getByRole('button',{name:'展开全文'}).click();
  await post.getByRole('button',{name:'查看原文'}).click();
  await expect(body).toHaveText(text);
  await expect(post.locator('.accounts-global-expand')).toBeHidden();
  await post.getByRole('button',{name:'查看译文'}).click();
  await expect(body).toHaveText(translated);
  await expect(body).toHaveAttribute('data-expanded','false');
  await page.evaluate(()=>BridgeI18n.setLanguage('en'));
  await expect(body).toHaveText(text);
  await post.getByRole('button',{name:'View translation'}).click();
  await expect(body).toHaveText(translated);
  expect(await post.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  expect(reads).toBe(1);
});

test('Gemini announcements restore paragraphs after widening without resize errors',async({page})=>{
  const errors=[];
  page.on('pageerror',error=>errors.push(error.message));
  await page.setViewportSize({width:320,height:844});
  await ready(page);
  await page.evaluate(()=>{
    const root=document.createElement('div');root.id='test-reset';document.body.prepend(root);
    const panel=new DesktopClientAccountsPanel({root,provider:'antigravity',resetUpdates:async()=>({enabled:true,state:'ready',
      announcement:{at:Date.now()/1000,scope:'all',text:'First sentence here.\n\nSecond sentence here.'}})});
    return panel.resetCard.load();
  });
  const body=page.locator('#test-reset .accounts-global-announcement-text');
  await body.evaluate(el=>{el.style.width='125px';});
  await expect(body).toHaveCSS('white-space','normal');
  await body.evaluate(el=>{el.style.width='240px';});
  await expect(body).toHaveCSS('white-space','pre-wrap');
  await expect(page.locator('#test-reset .accounts-global-expand')).toBeHidden();
  expect(errors).toEqual([]);
});

test('Gemini announcements fit narrow cards without text or a translation',async({page})=>{
  await page.setViewportSize({width:320,height:844});
  await ready(page);
  const card=page.locator('#test-reset .accounts-global-reset');
  await page.evaluate(()=>{
    const root=document.createElement('div');root.id='test-reset';root.style.width='240px';document.body.prepend(root);
    const panel=new DesktopClientAccountsPanel({root,provider:'antigravity',resetUpdates:async()=>({enabled:true,state:'ready',
      updatedAt:Date.now()/1000,announcement:{at:Date.now()/1000,scope:'other',url:'https://x.com/demo/status/123'}})});
    return panel.resetCard.load();
  });
  await expect(card).toContainText('范围见原帖');
  await expect(card).toContainText('发布于 今天');
  await expect(card.locator('.accounts-global-announcement a')).toHaveText('查看原帖 ↗');
  await expect(card.locator('.accounts-global-announcement-text,.accounts-global-expand,.accounts-global-language')).toHaveCount(0);
  await page.evaluate(()=>BridgeI18n.setLanguage('en'));
  await expect(card).toContainText('See original post for scope');
  const source=card.locator('.accounts-global-source a');
  await expect(source).toContainText('Gemini Resets');
  expect(await source.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  expect(await card.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
});

test('reset outlook is opt-in and fits both themes',async({page},testInfo)=>{
  await ready(page);
  await page.evaluate(()=>{
    const now=Date.now()/1000;
    const value={accounts:[],resetDynamicEnabled:true,reminders:{},globalReset:{state:'ready',updatedAt:now,checkedAt:now,lastResetAt:now-172800,probabilities:{h24:24,h48:48},confidence:'low'}};
    accountsPanel.read=async()=>value;
    accountsPanel.request=async request=>{if(request.action==='reminders')value.reminders={...value.reminders,...request.preferences};return value;};
    accountsPanel.accept(value);
    document.getElementById('accounts-dialog').showModal();
  });
  await expect(page.locator('label:has(#appearance-reset-dynamic)')).toHaveText('Codex官方重置动态');
  const card=page.locator('.accounts-global-reset');
  for(const theme of ['light','dark']){
    await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);
    await expect(card).toBeVisible();
    await expect(card).toContainText('第三方统计与预测');
    await expect(card).toContainText('24%');
    await expect(card).toContainText('48%');
    await expect(card.getByRole('button',{name:'开启重置动态提醒'})).toHaveAttribute('aria-pressed','false');
    await expect(card.locator('.accounts-global-reminder')).toHaveText('提醒已关闭');
    await card.getByRole('button',{name:'开启重置动态提醒'}).click();
    await expect(card.locator('.accounts-global-reminder')).toHaveText('提醒已开启');
    await expect(card.getByRole('button',{name:'关闭重置动态提醒'})).toHaveAttribute('aria-pressed','true');
    await card.getByRole('button',{name:'关闭重置动态提醒'}).click();
    await expect(card.locator('.accounts-global-reminder')).toHaveText('提醒已关闭');
    const bounds=await card.boundingBox();
    expect(bounds.x).toBeGreaterThanOrEqual(0);
    expect(bounds.x+bounds.width).toBeLessThanOrEqual(page.viewportSize().width);
    await page.screenshot({path:testInfo.outputPath('reset-outlook-'+theme+'.png')});
  }
  const alignment=await page.evaluate(()=>{
    accountsPanel.tools.open=true;
    return [...accountsPanel.reminders.querySelectorAll('.account-reminder')].map(row=>{
      const measure=()=>{const a=row.querySelector('input').getBoundingClientRect(),b=row.querySelector('span').getBoundingClientRect();return Math.abs(a.y+a.height/2-b.y-b.height/2);};
      const normal=measure();row.style.width='160px';const wrapped=measure();row.style.width='';return {normal,wrapped};
    });
  });
  expect(alignment.length).toBeGreaterThan(0);
  for(const row of alignment){expect(row.normal).toBeLessThanOrEqual(1);expect(row.wrapped).toBeLessThanOrEqual(1);}
  await page.evaluate(()=>accountsPanel.accept({...accountsPanel.value,globalReset:{...accountsPanel.value.globalReset,
    officialSignal:{at:Date.now()/1000,text:'Original announcement',translation:{locale:'zh',text:'预告译文'},url:'https://x.com/thsottiaux/status/123'}}}));
  const post=card.locator('.accounts-global-announcement');
  await expect(post).toContainText('机器翻译');await expect(post).toContainText('预告译文');
  await post.getByRole('button',{name:'查看原文'}).click();
  await expect(post).toContainText('Original announcement');
  await post.getByRole('button',{name:'查看译文'}).click();
  await expect(post).toContainText('预告译文');
  await page.evaluate(()=>accountsPanel.accept({...accountsPanel.value,globalReset:{...accountsPanel.value.globalReset,state:'error',stale:true}}));
  await expect(card).toContainText('数据延迟');
  await expect(post).toHaveCount(0);
  await expect(card.locator('.accounts-global-odds')).toHaveCount(0);
  await page.evaluate(()=>accountsPanel.accept({...accountsPanel.value,resetDynamicEnabled:false,globalReset:null}));
  await expect(card).toBeHidden();
});

for(const surface of ['code','cowork','deepseek']){
 test(surface+' model settings on actual chat surface',async({page},testInfo)=>{
  await ready(page,'session-menu');await expect(page.locator('#login')).toBeHidden();
  await page.addScriptTag({url:'/__browser/agent-model-settings.browser.js'});
  await page.evaluate(surface=>runAgentModelSettingsChecks({provider:surface==='deepseek'?'deepseek':'claude',surface,leaveOpen:true}),surface);
  await page.waitForFunction(()=>!clientNavigation.loading&&!clientNavigation.pending.size&&!clientNavigation.choosing&&!document.hidden);
  const refreshed=page.waitForResponse(response=>new URL(response.url()).pathname==='/api/clients'&&response.request().method()==='GET');
  await page.evaluate(()=>clientNavigation.refresh({silent:true}));await refreshed;
  await page.waitForFunction(()=>!clientNavigation.loading);
  await expect(page.locator('.ds-model-dialog[open]')).toBeVisible();await expect(page.locator('#app')).toHaveClass(/chat-open/);
  for(const theme of ['light','dark']){await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);await page.screenshot({path:testInfo.outputPath(surface+'-'+theme+'-model-settings.png')});}
 });
}

test('Codex project trust cancellation prevents creation and confirmation stays scoped',async({page})=>{
 await ready(page);
 const result=await page.evaluate(async()=>{
  const oldApi=api,calls=[],dialog=$('new-chat-dialog'),form=$('new-chat-form');
  let confirmed=false;
  api=async(url,body)=>{calls.push({url,body});if(url==='/api/projects/trust'){
   if(body.confirmed){confirmed=true;return {trusted:true};}
   return {required:true,path:'/synthetic/project',environment:'SSH fixture · Codex App',confirmation:'bound-to-selection'};
  }if(url.startsWith('/api/sessions'))throw Error('synthetic creation boundary');throw Error('unexpected request '+url);};
  try{
   $('new-chat-type').replaceChildren(new Option('Codex App','desktop'));$('new-chat-project').replaceChildren(new Option('Project','synthetic-key'));$('new-chat-title').value='Synthetic';dialog.showModal();
   const tick=()=>new Promise(r=>setTimeout(r,0));
   let pending=form.onsubmit({preventDefault(){}});await tick();
   let trust=[...document.querySelectorAll('dialog[open]')].find(d=>d!==dialog);
   if(!trust?.textContent.includes('/synthetic/project')||!trust.textContent.includes('SSH fixture'))throw Error('Missing exact consent target');
   [...trust.querySelectorAll('button')].find(b=>b.textContent==='取消').click();await pending;
   const cancelled=calls.length===1&&!confirmed&&$('new-chat-title').value==='Synthetic';
   calls.length=0;pending=form.onsubmit({preventDefault(){}});await tick();trust=[...document.querySelectorAll('dialog[open]')].find(d=>d!==dialog);
   [...trust.querySelectorAll('button')].find(b=>b.textContent==='确认信任').click();await pending;
   return {cancelled,calls,confirmed};
  }finally{api=oldApi;dialog.close();sessionStorage.removeItem('new-chat-attempt');}
 });
 expect(result.cancelled).toBe(true);expect(result.confirmed).toBe(true);
 expect(result.calls.map(c=>c.url)).toEqual(['/api/projects/trust','/api/projects/trust','/api/sessions']);
 expect(result.calls[1].body).toEqual({key:'synthetic-key',confirmed:true,confirmation:'bound-to-selection'});
});

test('message management keeps native Codex items visible and read only as the queue changes', async ({page}) => {
  let sendChange,activeSocket;
  await page.routeWebSocket(/\/api\/updates$/, socket=>{
    socket.onMessage(raw=>{
      const specs=JSON.parse(String(raw)).specs;
      const index=specs.findIndex(spec=>spec.kind==='queue');
      socket.send(JSON.stringify({changed:specs.map((_,i)=>i),unavailable:[]}));
      if(index>=0){activeSocket=socket;sendChange=()=>socket.send(JSON.stringify({changed:[index],unavailable:[]}));}
    });
    socket.onClose(()=>{if(activeSocket===socket){activeSocket=null;sendChange=null;}});
  });
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(async()=>{
    BridgeI18n.setLanguage('en');
    draftGateway='native-queue-fixture';currentId=crypto.randomUUID();currentHost='local';codexDraftScope=null;
    bindCodexDraft({draftAccountIdentity:'fixture-account'});
    window.__nativeQueueFixture={rows:[],writes:0,reads:0};
    const old=api;
    api=async (url,body,...rest)=>{
      if(!String(url).includes('/message-management'))return old(url,body,...rest);
      const fixture=window.__nativeQueueFixture;
      if(body){fixture.writes++;throw Error('Unexpected native write');}
      fixture.reads++;
      return {draftAccountIdentity:'fixture-account',version:'gateway-version',receipts:[],unknown:[],
        queue:[{id:'gateway-item',text:'Bridge draft',status:'queued'}],nativeQueue:fixture.rows};
    };
    messageManagement.request=(...args)=>api(...args);
    BridgeUpdates.bind('fixture',()=>{});
    await openMessageManagement();
  });
  const dialog=page.locator('dialog.message-management[open]');
  await expect(dialog.getByText('Bridge draft')).toBeVisible();
  await expect.poll(()=>typeof sendChange).toBe('function');
  await page.evaluate(()=>{__nativeQueueFixture.rows=[{id:'desktop-item',text:'Queued on my computer',attachments:['report.png']}];});
  sendChange();
  const native=dialog.locator('section').filter({has:page.getByRole('heading',{name:'Queued in Codex'})});
  await expect(native.getByText('Queued on my computer')).toBeVisible({timeout:7000});
  await expect(native.getByText('report.png')).toBeVisible();
  await expect(native.getByRole('button')).toHaveCount(0);
  await expect(dialog.getByRole('button',{name:'Edit',exact:true})).toHaveCount(1);
  await page.evaluate(()=>{__nativeQueueFixture.rows=[];});
  sendChange();
  await expect(native).toHaveCount(0,{timeout:7000});
  await dialog.getByRole('button',{name:/^(Close|关闭)$/}).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(()=>page.evaluate(()=>messageManagement.panel.unlisten)).toBe(null);
  expect(await page.evaluate(()=>__nativeQueueFixture.writes)).toBe(0);
});

test('Codex chat header uses the same host title when history is still unnamed', async ({page}) => {
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  const titles=await page.evaluate(async()=>{
    const old=api,id=crypto.randomUUID(),opening=[];
    let persisted='自动生成的标题';
    const detail=title=>({id,title,host:'local',requests:[],submissions:[],connected:false,
      loadingHistory:false,historyComplete:true,status:'idle'});
    api=async (url,body,signal)=>{
      const path=new URL(url,location.origin);
      if(path.pathname==='/api/sessions')return {sessions:[{id,title:persisted,host:'local',cwd:'/fixture',recency:1,projectKey:'local|unassigned',projectName:'其他'}],remoteHosts:[],availableSources:['desktop']};
      if(path.pathname.endsWith('/timeline'))return new Promise(resolve=>opening.push(()=>resolve({epoch:id,sequence:1,rows:[],meta:detail('未命名聊天'),files:[]})));
      if(path.pathname.endsWith('/changes'))return new Promise((resolve,reject)=>signal.addEventListener('abort',()=>reject(new DOMException('aborted','AbortError')),{once:true}));
      if(path.pathname.endsWith('/notifications'))return {available:false};
      return {};
    };
    try{
      $('login').hidden=true;$('app').hidden=false;
      await loadList(true);
      listRows.unshift({...listRows[0],host:'remote:other',title:'错误主机上的同 ID'});
      const open=openChat(id,'local');
      for(let i=0;!opening.length&&i<100;i++)await new Promise(resolve=>setTimeout(resolve,10));
      const initial=$('chat-title').textContent;
      opening[0]();await open;
      const afterHistory=$('chat-title').textContent;
      persisted='列表收到更新后的名称';await loadList(true);
      const afterList=$('chat-title').textContent;
      renderState(detail('未命名聊天'));
      const afterStale=$('chat-title').textContent;
      renderState(detail('比列表更新的原生名称'));
      const afterNative=$('chat-title').textContent;
      return {initial,afterHistory,afterList,afterStale,afterNative};
    }finally{chatTimeline?.dispose();chatTimeline=null;api=old;}
  });
  expect(titles).toEqual({initial:'自动生成的标题',afterHistory:'自动生成的标题',
    afterList:'列表收到更新后的名称',afterStale:'列表收到更新后的名称',afterNative:'比列表更新的原生名称'});
});

test('lost send response reconciles once and preserves newer composer edits', async ({page}) => {
  await ready(page);
  const results = await page.evaluate(async () => {
    await BridgeFeatures.load('chat');
    const originalFetch = window.fetch, results = [];
    try {
      draftGateway = 'receipt-fixture-' + crypto.randomUUID();currentHost = 'local';
      for (const edit of [false, true]) {
        currentId = crypto.randomUUID();codexDraftScope = null;codexDraftTouched = false;$('message').value = '';
        bindCodexDraft({draftAccountIdentity:'receipt-account'});
        state = {status:'idle',access:{source:'desktop',canSend:true}};
        let writes = 0, reads = 0, submitted;
        window.fetch = async (url, options) => {
          if (String(url).includes('/api/sessions/' + currentId + '/send?')) {
            writes++;submitted = JSON.parse(options.body);
            if (edit) {$('message').value = 'newer draft';$('message').dispatchEvent(new Event('input',{bubbles:true}));}
            throw new TypeError('Failed to fetch');
          }
          if (String(url).includes('/api/sessions/' + currentId + '/message-management?')) {
            reads++;return {ok:true,status:200,json:async()=>({draftAccountIdentity:'receipt-account',receipts:[{id:submitted.id,status:'accepted'}],queue:[],unknown:[]})};
          }
          return originalFetch.call(window,url,options);
        };
        $('message').value = 'submitted once';$('message').dispatchEvent(new Event('input',{bubbles:true}));
        await $('composer').onsubmit({preventDefault(){}});
        results.push({edit,writes,reads,text:$('message').value,draft:composerDrafts.load(codexDraftScope)?.text||'',pending:composerDrafts.pendingSend(codexDraftScope),error:$('send-error').textContent});
      }
      return results;
    } finally {window.fetch = originalFetch;}
  });
  for (const row of results) {
    expect(row.writes).toBe(1);expect(row.reads).toBe(1);expect(row.pending).toBeNull();
    expect(row.text).toBe(row.edit?'newer draft':'');expect(row.draft).toBe(row.edit?'newer draft':'');
    expect(row.error).toBe('');
  }
});

test('independent Codex list and project picker stay in the selected configuration',async({page})=>{
 await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
 const result=await page.evaluate(async()=>{
  const originalApi=api,entry='codex:'+'a'.repeat(32),calls=[];
  try{
   api=async url=>{calls.push(url);if(url.startsWith('/api/projects'))return {projects:[{key:'cli|'+entry+'|fixture',name:'IDE project',cwd:'/fixture/project',host:entry,type:'cli'}],environments:[{key:'cli|'+entry,type:'cli',host:entry,name:'IDE fixture'}]};return {sessions:[],availableSources:['ide'],remoteHosts:['default-must-not-be-read'],complete:true};};
   currentHost=entry;selectedCodexEntry=entry;listRows=[];listHostIds=[];listFilterKey='';listSource='all';
   await loadList(true);const reads=[...calls];calls.length=0;
   await $('new-chat').onclick();
   return {reads,projects:[...calls],entry:newChatEntry,mode:$('new-chat-type').value,locked:$('new-chat-type').disabled,project:$('new-chat-project').value,host:newChatEnvironment().host};
  }finally{$('new-chat-dialog').close();api=originalApi;selectedCodexEntry=null;currentHost='local';}
 });
 expect(result.reads).toHaveLength(1);expect(new URL(result.reads[0],'http://fixture').searchParams.get('host')).toBe('codex:'+'a'.repeat(32));
 expect(result.projects).toEqual(['/api/projects?entry='+encodeURIComponent(result.entry)]);
 expect(result.mode).toBe('cli');expect(result.locked).toBe(true);expect(result.host).toBe(result.entry);expect(result.project).toContain(result.entry);
});

test('restored independent Codex selection creates in its own configuration',async({page})=>{
 const entry='codex:'+'a'.repeat(32),reads=[];
 await page.addInitScript(value=>localStorage.setItem('bridge-client',value),entry);
 await page.route('**/api/clients',route=>route.fulfill({json:{clients:[{id:'codex',name:'Codex',enabled:true},{id:entry,name:'工作 Codex',kind:'codex-local',enabled:true,capabilities:{create:true,accounts:true}}]}}));
 await page.route('**/api/projects*',route=>{reads.push(new URL(route.request().url()).searchParams.get('entry'));return route.fulfill({json:{projects:[{key:'cli|'+entry+'|fixture',name:'独立项目',cwd:'/fixture',host:entry,type:'cli'}],environments:[{key:'cli|'+entry,type:'cli',host:entry,name:'工作 Codex'}]}});});
 await ready(page,'session-menu');await expect(page.locator('.client-picker')).toContainText('工作 Codex');
 await page.locator('#new-chat').click();await expect(page.locator('#new-chat-submit')).toBeEnabled();
 expect(reads).toEqual([entry]);await expect(page.locator('#new-chat-type')).toHaveValue('cli');await expect(page.locator('#new-chat-type')).toBeDisabled();
 expect(await page.evaluate(()=>newChatEnvironment().host)).toBe(entry);
});

test('independent Codex clients have separate navigation and account scopes',async({page},info)=>{
 await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
 const result=await page.evaluate(async()=>{
  const entry='codex:'+'a'.repeat(32),original=api,calls=[];
  try{
   api=async(url,body)=>{calls.push({url,write:!!body});if(url.startsWith('/api/accounts'))return {scope:'profile',scopeLabel:'工作 Codex',current:{kind:'api',name:'独立 API'},accounts:[],switch:{phase:'idle'},management:{external:false},reminders:{},canSwitch:true,canManageDesktop:false};return {sessions:[],complete:true};};
   clientNavigation.applyClients({clients:[{id:'codex',name:'Codex',enabled:true,entries:[{id:'desktop',name:'Codex',enabled:true}]},{id:entry,name:'工作 Codex',kind:'codex-local',enabled:true,capabilities:{create:true,accounts:true}}]});
   await clientNavigation.choose(entry);await openCurrentAccounts();await accountsPanel.refresh();
   return {selected:clientNavigation.activeClient(),buttons:[...document.querySelectorAll('.client-switch button')].map(b=>({text:b.textContent,selected:b.classList.contains('selected')})),entry:codexAccountEntry,selectorHidden:!accountEntryControls||accountEntryControls.hidden,calls,refreshHidden:accountsPanel.refreshButton.hidden,updateHidden:accountsPanel.updates.hidden};
  }finally{api=original;}
 });
 expect(result.buttons).toEqual([{text:'Codex',selected:false},{text:'工作 Codex',selected:true}]);
 expect(result.selected).toBe(result.entry);expect(result.selectorHidden).toBe(true);expect(result.refreshHidden).toBe(false);expect(result.updateHidden).toBe(true);
 expect(result.calls.filter(x=>x.url.startsWith('/api/accounts')).every(x=>x.url.includes(encodeURIComponent(result.entry)))).toBe(true);
 await info.attach('independent-codex-accounts',{body:await page.screenshot(),contentType:'image/png'});
});

test('shared client shell preserves navigation scroll and switches exact instances from its heading',async({page},info)=>{
 const entry='codex:'+'a'.repeat(32),other='codex:'+'b'.repeat(32),reads=[];
 const clients=[{id:'codex',name:'Codex'}, {id:'claude',name:'Claude'}, {id:'deepseek',name:'DSH'}, {id:'zcode',name:'ZCode'}, {id:entry,name:'工作 Codex'}, {id:other,name:'个人 Codex'}].map(row=>({...row,enabled:true,configured:true,connected:true,capabilities:{accounts:true,create:true}}));
 await page.route('**/api/clients',route=>route.fulfill({json:{clients}}));
 await page.route('**/api/sessions?*',route=>{reads.push(new URL(route.request().url()).searchParams.get('host'));return route.fulfill({json:{sessions:[],remoteHosts:[],availableSources:[],complete:true}});});
 await ready(page,'session-menu');
 await expect(page.locator('.client-switch button')).toHaveCount(6);
 await expect(page.locator('.client-picker')).not.toContainText('聊天');
 const aligned=await page.locator('.client-picker').evaluate(node=>{const icon=node.querySelector('.client-icon').getBoundingClientRect(),name=node.querySelector('.client-badge-name').getBoundingClientRect();return Math.abs(icon.top+icon.height/2-name.top-name.height/2)<1;});expect(aligned).toBe(true);
 await info.attach('client-header',{body:await page.locator('.list-heading').screenshot(),contentType:'image/png'});
 await page.locator('.client-switch').hover();await page.mouse.wheel(140,0);
 await page.evaluate(()=>{window.__firstSwitch=document.querySelector('.client-switch button');});
 await expect.poll(()=>page.locator('.client-switch').evaluate(node=>Math.round(node.scrollLeft))).toBe(140);
 await page.locator('.client-picker').click();await expect(page.locator('.client-picker-options button')).toHaveCount(6);
 await page.locator('.client-picker-options [data-client-id="'+entry+'"]').click();
 await expect.poll(()=>page.evaluate(()=>clientNavigation.activeClient())).toBe(entry);
 await expect.poll(()=>page.evaluate(()=>selectedCodexEntry)).toBe(entry);
 await expect.poll(()=>reads.at(-1)).toBe(entry);
 await page.evaluate(()=>clientNavigation.applyClients({clients:clientNavigation.clients.map(row=>({...row}))}));
 await expect.poll(()=>page.locator('.client-switch').evaluate(node=>Math.round(node.scrollLeft))).toBe(140);
 expect(await page.evaluate(()=>window.__firstSwitch===document.querySelector('.client-switch button'))).toBe(true);
 await expect(page.locator('.client-switch-arrow.previous')).toBeVisible();
 const moreToRight=await page.locator('.client-switch').evaluate(node=>node.scrollLeft+node.clientWidth<node.scrollWidth-1);
 await expect(page.locator('.client-switch-arrow.next')).toBeVisible({visible:moreToRight});
 // Moving the same shell between provider lists must retain the user's position.
 await page.locator('.client-picker').click();await page.locator('.client-picker-options [data-client-id="claude"]').click();
 await expect.poll(()=>page.evaluate(()=>clientNavigation.activeClient())).toBe('claude');
 await expect.poll(()=>page.locator('.client-switch').evaluate(node=>Math.round(node.scrollLeft))).toBe(140);
 await page.locator('.client-picker').click();await page.locator('.client-picker-options [data-client-id="'+other+'"]').click();
 await expect.poll(()=>page.evaluate(()=>selectedCodexEntry)).toBe(other);
 await expect.poll(()=>page.locator('.client-switch').evaluate(node=>Math.round(node.scrollLeft))).toBe(140);
 await page.evaluate(()=>{clientNavigation.preference('switch:zcode',false);clientNavigation.paint();});
 await page.locator('.client-picker').click();await expect(page.locator('.client-picker-options [data-client-id="zcode"]')).toBeVisible();
 expect(await page.locator('.client-picker-options button').evaluateAll(nodes=>nodes.map(n=>n.dataset.clientId))).toEqual(clients.map(row=>row.id));
 await info.attach('client-picker',{body:await page.screenshot(),contentType:'image/png'});
 await page.locator('.client-picker-options [data-client-id="codex"]').click();await expect.poll(()=>page.evaluate(()=>selectedCodexEntry)).toBeNull();
 // A hidden chat/list transition should not overwrite the cached position with zero.
 const saved=await page.locator('.client-switch').evaluate(node=>node.scrollLeft);
 await page.evaluate(()=>{document.getElementById('sidebar').style.display='none';clientNavigation.paint();});
 await page.evaluate(()=>new Promise(requestAnimationFrame));
 await page.evaluate(()=>{document.getElementById('sidebar').style.display='';clientNavigation.paint();});
 await expect.poll(()=>page.locator('.client-switch').evaluate(node=>node.scrollLeft)).toBe(saved);
 expect(await page.evaluate(()=>__startupTest.errors)).toEqual([]);
});

test('every desktop client uses the shared next-level management shell',async({page},info)=>{
 const root=path.resolve(__dirname,'../..');
 const clients=[{id:'codex',name:'Codex'},{id:'claude',name:'Claude'},{id:'deepseek',name:'DSH'},{id:'zcode',name:'ZCode',configurationNotice:'原 App 账号',capabilities:{accounts:true}}, {id:'codex:'+'a'.repeat(32),name:'工作 Codex',kind:'codex-local'}, {id:'wsl:'+'b'.repeat(32),name:'Ubuntu Codex',kind:'wsl-cli'}].map(c=>({...c,enabled:true,configured:true,installed:true,connected:true}));
 const bootstrap=`window.testCalls=[];window.bridgeDesktop={};
 window.loadWslAccounts=()=>new Promise((resolve,reject)=>{
   const script=document.createElement('script');
   script.src='../web/features/accounts/wsl-accounts.js';
   script.onload=resolve;script.onerror=reject;document.head.append(script);
 });
 window.testPanel=new DesktopConnectionsPanel({root:document.getElementById('desktop-connections'),feedback:message=>{throw Error(message)},api:{desktopSessions:async body=>{testCalls.push(body);return {accounts:[],activeIds:[],capabilities:{quota:false}}},cliAccess:async body=>{testCalls.push(body);return {provider:body.provider,entry:body.entry,available:true,accounts:[],capabilities:{}}}}});
 testPanel.clients=${JSON.stringify(clients)};testPanel.renderClients();document.querySelectorAll('[data-panel]').forEach(node=>node.hidden=!['accounts','account','desktop-sessions','harness'].includes(node.dataset.panel));GatewayLayout.tab('accounts');`;
 await page.route('**/desktop/**',async route=>{const filename=new URL(route.request().url()).pathname;
  if(filename==='/desktop/shell/renderer.js')return route.fulfill({contentType:'text/javascript',body:bootstrap});
  const file=path.resolve(root,'.'+filename);if(!file.startsWith(root+path.sep))return route.abort();
  try{return route.fulfill({body:readFileSync(file),contentType:filename.endsWith('.html')?'text/html':filename.endsWith('.js')?'text/javascript':filename.endsWith('.css')?'text/css':'image/png'});}catch{return route.abort();}});
 await page.route('**/web/**',route=>{const filename=new URL(route.request().url()).pathname;try{return route.fulfill({body:readFileSync(path.resolve(root,'.'+filename)),contentType:filename.endsWith('.js')?'text/javascript':filename.endsWith('.css')?'text/css':'image/png'});}catch{return route.abort();}});
 const errors=[];page.on('pageerror',error=>errors.push(error.message));
 await page.setViewportSize({width:1200,height:950});await page.goto('/desktop/index.html');
 for(const client of clients){
  await page.locator('#client-overview [data-manage-client="'+client.id+'"][data-manage-kind="settings"]').click();
  await expect(page.locator('#clients-page')).toBeHidden();await expect(page.locator('.client-config-back')).toBeInViewport();
  const section=client.kind==='codex-local'?'codex':client.id;
  await expect(page.locator('[data-client-config="'+section+'"]:visible').first()).toBeVisible();
  expect((await page.locator('.client-config-back').boundingBox()).y).toBeLessThan((await page.locator('[data-client-config="'+section+'"]:visible').first().boundingBox()).y);await expect(page.locator('dialog[open]')).toHaveCount(0);
  if(client.id==='zcode')await info.attach('zcode-management-page',{body:await page.screenshot(),contentType:'image/png'});
  await page.locator('.client-config-back').click();await expect(page.locator('#clients-page')).toBeVisible();
 }
 expect(await page.evaluate(()=>testCalls.some(call=>call.provider==='zcode'&&call.action==='accounts'))).toBe(true);
 expect(await page.evaluate(()=>testCalls.some(call=>call.entry==='wsl:'+'b'.repeat(32)&&call.action==='wslAccounts'))).toBe(true);
 expect(errors).toEqual([]);
});

test('shared native API editors keep production form layout and synthetic model discovery',async({page},testInfo)=>{
  await ready(page);
  for(const provider of ['codex','claude','deepseek','zcode']){
    const result=await page.evaluate(async provider=>{
      const node=(tag,text)=>{const n=document.createElement(tag);if(text)n.textContent=text;return n;};
      const dialog=node('dialog');dialog.className='picker';dialog.id='native-api-layout';
      const heading=node('div');heading.className='picker-head';const title=node('h2',provider+' API');title.className='dialog-content-start';title.tabIndex=-1;heading.append(title);
      const root=node('div');dialog.append(heading,root);document.body.append(dialog);dialog.showModal();title.focus();
      const state=provider==='codex'?{codex:{accounts:[]}}:{accounts:[],activeIds:[],canSwitch:true,capabilities:{quota:false,addApi:true,...provider==='zcode'?{apiFormats:[{value:'openai-responses',label:'OpenAI Responses'}]}:{}}};
      const calls=[];const request=async value=>{calls.push({...value,apiKey:'[synthetic]'});return ['modelsDraft','models-draft'].includes(value.action)?{models:['fixture-model','fixture-alternate']}:state;};
      const panel=provider==='codex'?new CliAccessPanel({root,provider,formOnly:true,read:async()=>state,request}):new DesktopClientAccountsPanel({root,provider,desktop:true,read:async()=>state,request,visible:()=>false});
      if(provider==='codex')await panel.refresh();else{panel.accept(state);panel.addApiButton.click();}
      const editor=provider==='codex'?panel:panel.apiEditor;
      editor.name.input.value='独立测试 API';editor.baseUrl.input.value='https://synthetic.invalid/v1';editor.key.input.value='synthetic-key';
      editor.fetchModels.click();const end=performance.now()+1500;while(editor.draftLoading){if(performance.now()>end)throw Error('Synthetic discovery timed out');await new Promise(resolve=>setTimeout(resolve,10));}
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      const controls=[...editor.form.querySelectorAll('input,select,textarea,button')].filter(n=>n.getClientRects().length),box=dialog.getBoundingClientRect();
      const result={provider,models:[...editor.modelSelect.options].map(n=>n.value).filter(Boolean),modelValue:editor.model.input.value,selectorVisible:!editor.modelSelect.hidden,
        labels:controls.filter(n=>['INPUT','TEXTAREA','SELECT'].includes(n.tagName)).every(n=>n.labels?.length||n.getAttribute('aria-label')),
        noOverflow:dialog.scrollWidth<=dialog.clientWidth+1&&controls.every(n=>{const r=n.getBoundingClientRect();return r.width>20&&r.left>=box.left-1&&r.right<=box.right+1;}),
        urlVisible:editor.baseUrl.input.getClientRects().length>0,protocolVisible:!!panel.editApiFormat?.getClientRects().length,
        actions:calls.map(x=>x.action),font:getComputedStyle(editor.name.input).fontSize};
      globalThis.__nativeApiLayout={dialog,panel};return result;
    },provider);
    expect(result.selectorVisible).toBe(true);expect(result.models).toEqual(['fixture-model','fixture-alternate']);expect(result.labels).toBe(true);expect(result.noOverflow).toBe(true);
    expect(result.urlVisible).toBe(provider!=='deepseek');expect(result.protocolVisible).toBe(provider==='zcode');expect(result.actions).toEqual([provider==='codex'?'modelsDraft':'models-draft']);
    if(provider!=='deepseek')expect(result.modelValue).toBe('fixture-model');
    await testInfo.attach(provider+'-api-layout',{body:await page.locator('#native-api-layout').screenshot(),contentType:'image/png'});
    await testInfo.attach(provider+'-api-checks',{body:JSON.stringify(result),contentType:'application/json'});
    await page.evaluate(()=>{__nativeApiLayout.panel.dispose();__nativeApiLayout.dialog.remove();delete globalThis.__nativeApiLayout;});
  }
});

test('native saved and connected composer keeps production control geometry and drafts',async({page},testInfo)=>{
  await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
  const before=await page.evaluate(async()=>{
    document.getElementById('login').hidden=true;
    const root=document.createElement('div');root.className='app';root.id='composer-layout-test';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:10';document.body.append(root);
    const select=document.createElement('select');for(const id of ['codex','zcode'])select.add(new Option(id,id));
    const session={id:'sess_fixture',title:'ZCode 连接状态布局验收',cwd:'/fixture',model:'account:zai-start-plan/GLM-5.3-Flash$low',modelDisplayName:'GLM-5.3-Flash',effort:'low',composerCapabilities:{models:true,skills:true,permissions:true,attachments:true,plan:true,goal:true}};
    const history={session:{...session,status:'unknown',readOnly:true,connectionState:'detached'},readOnly:true,capabilities:{send:false,resume:true,plan:false,goal:false},messages:Array.from({length:20},(_,i)=>({id:'reply-'+i,role:'assistant',text:'仅供布局验证的历史消息 '+i+'。保留阅读位置与上传附件。'}))};
    const live={session:{...session,status:'idle',runtimeKnown:true,connectionState:'ready',permissionMode:'build',permissionLabel:'变更前确认'},capabilities:{send:true,models:true,skills:true,permissions:true,attachments:true,uploadFiles:true,plan:true,goal:true},messages:history.messages};
    const view=new DesktopSessionsView({root,select,notify(){},onSelect(){},csrf:()=>'',onUnauthorized(){},request:async(url,body)=>{if(body)throw Error('Unexpected write');return url.includes('/detail')?history:url.includes('/workspace')?{entries:[],project:'/fixture'}:{sessions:[session]};}});
    view.setClientStates([{id:'zcode',enabled:true,connected:true,historyAvailable:true}]);await view.choose('zcode');await view.open(session.id);clearTimeout(view.timer);
    view.input.value='保留这份尚未发送的草稿';view.attachments.rows.push({id:'fixture-upload',name:'notes.txt',size:20,status:'ready'});view.attachments.render();view.messages.scrollTop=120;view.rememberReading();
    await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    const items=[view.modelButton,view.skillsButton,view.permissionsButton,view.contextButton,view.toolbar.moreButton,view.attachButton,view.send];
    const measure=()=>items.map(node=>{const b=node.getBoundingClientRect();return {left:b.left,top:b.top,width:b.width,height:b.height,hidden:node.hidden,stored:node===view.skillsButton&&view.toolbar.layout.more.includes('skills')&&view.toolbar.sources.contains(node)};});
    globalThis.__composerLayout={root,view,live,measure,first:view.messageList.firstElementChild,scroll:view.messages.scrollTop};
    return {rects:measure(),disabled:[view.modelButton,view.skillsButton,view.permissionsButton,view.workMode,view.send].every(n=>n.disabled),text:view.modelName.textContent,modelLabelWidth:view.modelName.clientWidth,scroll:view.messages.scrollTop};
  });
  expect(before.disabled).toBe(true);expect(before.text).toBe('GLM-5.3-Flash');expect(before.modelLabelWidth).toBeGreaterThanOrEqual(50);expect(before.rects.every(r=>!r.hidden&&(r.stored||r.width>10))).toBe(true);
  await testInfo.attach('composer-before',{body:await page.locator('#composer-layout-test .ds-composer').screenshot(),contentType:'image/png'});
  const after=await page.evaluate(async()=>{const f=__composerLayout;f.view.applyDetail(f.live);await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));return {rects:f.measure(),draft:f.view.input.value,attachments:f.view.attachments.rows.map(row=>row.id),sameMessage:f.view.messageList.firstElementChild===f.first,scroll:f.view.messages.scrollTop,canSend:!f.view.send.disabled,formFits:f.view.form.scrollWidth<=f.view.form.clientWidth+1};});
  expect(after.canSend).toBe(true);expect(after.draft).toBe('保留这份尚未发送的草稿');expect(after.attachments).toEqual(['fixture-upload']);expect(after.sameMessage).toBe(true);expect(Math.abs(after.scroll-before.scroll)).toBeLessThanOrEqual(1);
  for(let i=0;i<after.rects.length;i++)for(const key of ['left','top','width','height'])expect(Math.abs(after.rects[i][key]-before.rects[i][key]),'control '+i+' '+key).toBeLessThanOrEqual(1);
  const width=testInfo.project.use.viewport.width;expect(after.formFits).toBe(true);expect(after.rects.slice(6).every(r=>r.left>=0&&r.left+r.width<=width+1)).toBe(true);
  await testInfo.attach('composer-after',{body:await page.locator('#composer-layout-test .ds-composer').screenshot(),contentType:'image/png'});
  await testInfo.attach('composer-geometry',{body:JSON.stringify({before,after}),contentType:'application/json'});
  await page.evaluate(()=>{__composerLayout.view.clear();__composerLayout.root.remove();delete globalThis.__composerLayout;});
});

test('shared native API save actions match Codex and remain reachable by dialog scrolling',async({page},testInfo)=>{
  await ready(page);
  for(const provider of ['claude','deepseek','zcode']){
    const result=await page.evaluate(async provider=>{
      const dialog=document.createElement('dialog');dialog.className='picker';dialog.id='native-api-footer';const root=document.createElement('div');dialog.append(root);document.body.append(dialog);dialog.showModal();
      const value={accounts:[],activeIds:[],canSwitch:true,capabilities:{quota:false,addApi:true,...provider==='zcode'?{apiFormats:[{value:'openai-responses',label:'OpenAI Responses'}]}:{}}};
      const panel=new DesktopClientAccountsPanel({root,provider,desktop:true,visible:()=>false,read:async()=>value,request:async()=>{throw Error('No API request expected');}});
      panel.accept(value);panel.addApiButton.click();panel.editName.input.value='独立测试 API';panel.editUrl.input.value='https://synthetic.invalid/v1';panel.editKey.input.value='synthetic-key';panel.editModels.input.value='fixture-model';
      panel.editSubmit.scrollIntoView({block:'end'});await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      const box=dialog.getBoundingClientRect(),save=panel.editSubmit.getBoundingClientRect(),cancel=panel.editCancel.getBoundingClientRect();
      const style=getComputedStyle(panel.editSubmit),baseline=getComputedStyle(codexCliAccessPanel.save);globalThis.__nativeApiFooter={dialog,panel};return {primaryMatches:['backgroundColor','borderTopColor','color','fontWeight'].every(key=>style[key]===baseline[key]),scrollable:dialog.scrollHeight>dialog.clientHeight,visible:save.width>30&&save.top>=box.top&&save.bottom<=box.bottom+1&&save.left>=box.left&&save.right<=box.right,oneRow:Math.abs(save.top-cancel.top)<1};
    },provider);
    expect(result.visible).toBe(true);expect(result.oneRow).toBe(true);expect(result.primaryMatches).toBe(true);
    await testInfo.attach(provider+'-api-footer',{body:await page.locator('#native-api-footer').screenshot(),contentType:'image/png'});
    await page.evaluate(()=>{__nativeApiFooter.panel.dispose();__nativeApiFooter.dialog.remove();delete globalThis.__nativeApiFooter;});
  }
});

test('inline account connection methods confirm switches and keep normal lists quiet',async({page},testInfo)=>{
 const modes=[{id:'private-pipe',label:'本机连接',description:'从网关启动 ZCode，沿用原 App 的账号和项目。',configured:true,available:true},{id:'official-remote',label:'官方远控',description:'使用原 App 的同一官方账号；会话经过官方中继。',configured:true,available:true}];
 let client={id:'zcode',name:'ZCode',enabled:true,configured:true,installed:true,connected:true,running:true,historyAvailable:true,connectionMode:'private-pipe',connectionModes:modes,capabilities:{accounts:true,create:true}},writes=[];
 const clients=()=>[{id:'codex',name:'Codex',enabled:true,configured:true,connected:true},client];
 await page.route('**/api/clients',route=>{if(route.request().method()==='POST'){const body=route.request().postDataJSON();writes.push(body);client={...client,connectionMode:body.connectionMode};}return route.fulfill({json:{clients:clients(),gatewayRunning:true}});});
 await page.route('**/api/desktop-sessions/zcode/list',route=>route.fulfill({json:{sessions:[{id:'sess_fixture',title:'独立布局验收聊天',cwd:'/fixture',backend:'desktop'}],connected:false,readOnly:true,sessionAccess:true}}));
 await page.route('**/api/desktop-sessions/zcode/accounts',route=>route.fulfill({json:{accounts:[],activeIds:[],current:{name:'官方账号'},capabilities:{quota:false,addApi:false}}}));
 await ready(page,'session-menu');
 // A status refresh can land between pointerdown and pointerup. WebKit
 // cancels the click if its original text node has been replaced.
 const clickDuringRefresh=async button=>{
   await button.evaluate(node=>{
     window.__stableAction=false;
     node.addEventListener('pointerdown',()=>{
       const child=node.lastChild;
       clientNavigation.paint();
       window.__stableAction=node.isConnected&&node.lastChild===child;
     },{once:true});
   });
   await button.click();
   expect(await page.evaluate(()=>window.__stableAction)).toBe(true);
 };
 await page.locator('.client-picker').click();
 await clickDuringRefresh(page.locator('.client-picker-options [data-client-id="zcode"]'));
 await expect(page.locator('.ds-list-status')).toHaveText('');await expect(page.locator('.ds-list-status')).toBeHidden();
 await clickDuringRefresh(page.locator('#accounts-button'));
 const options=page.locator('.accounts-management-action .client-connection-options'),local=options.locator('[data-connection-mode="private-pipe"]'),official=options.locator('[data-connection-mode="official-remote"]');
 await expect(local).toBeVisible();await expect(official).toBeVisible();await expect(official).toBeEnabled();
 const layout=await options.evaluate(node=>{const box=node.getBoundingClientRect(),buttons=[...node.children].map(button=>button.getBoundingClientRect());return {sameRow:Math.abs(buttons[0].top-buttons[1].top)<1,fits:buttons.every(b=>b.left>=box.left&&b.right<=box.right+1),labels:[...node.children].map(b=>b.textContent)};});
 expect(layout.sameRow).toBe(true);expect(layout.fits).toBe(true);expect(layout.labels).toEqual(['本机连接','官方远控']);
 await testInfo.attach('inline-account-methods',{body:await page.locator('dialog[open]').screenshot(),contentType:'image/png'});
 await clickDuringRefresh(official);const confirm=page.locator('.client-disable-dialog');await expect(confirm).toBeVisible();await expect(confirm).toContainText('切换应用接入方式');await expect(confirm).toContainText('不会退出或重启电脑 App');expect(writes).toHaveLength(0);
 await confirm.getByRole('button',{name:'取消',exact:true}).click();expect(writes).toHaveLength(0);await expect(local).toHaveAttribute('aria-pressed','true');
 await official.click();await expect(confirm).toBeVisible();await testInfo.attach('mode-switch-confirmation',{body:await confirm.screenshot(),contentType:'image/png'});
 await confirm.getByRole('button',{name:'确认切换',exact:true}).click();await expect(official).toHaveAttribute('aria-pressed','true');expect(writes).toEqual([{provider:'zcode',enabled:true,connectionMode:'official-remote'}]);await expect(page.locator('dialog[open]')).toHaveCount(1);
 await page.evaluate(()=>document.querySelector('dialog[open]').close());
 await page.evaluate(()=>clientNavigation.applyClients({clients:clientNavigation.clients.map(row=>row.id==='zcode'?{...row,connected:false,retryable:true,setupStatus:'needs-retry',reason:'测试断线提示'}:row)}));
 await expect(page.locator('.ds-list-status')).toContainText('测试断线提示');await expect(page.locator('.ds-list-status')).toBeVisible();
});

test('new-chat models use shared choices before the first input', async ({page}, testInfo) => {
  test.setTimeout(30000);page.setDefaultTimeout(7000);
  const codexRequests=[];
  const catalog={models:[{id:'expensive-first',efforts:['high']},{id:'preferred',efforts:['low','high'],defaultEffort:'low'},{id:'alternate',efforts:['low','high'],defaultEffort:'low'}],currentModel:'preferred',currentEffort:'low',cache:{identity:'fixture-account'},capabilities:{models:true,effort:true}};
  await page.route('**/api/projects**',async route=>{
    const url=new URL(route.request().url());
    const value=url.pathname.endsWith('/models')?catalog:url.pathname.endsWith('/trust')?{required:false}:{createModels:true,projects:[{key:'local|fixture',host:'local',cwd:'/fixture/project',name:'Project',type:'desktop'}],environments:[{key:'desktop|local',type:'desktop',surface:'desktop',host:'local',name:'Local'}]};
    if(url.pathname.endsWith('/models'))codexRequests.push(url.search);
    await route.fulfill({status:200,contentType:'application/json',body:JSON.stringify(value)});
  });
  await page.route('**/api/sessions',async route=>{
    if(route.request().method()!=='POST')return route.continue();
    codexRequests.push(route.request().postDataJSON());
    await route.fulfill({status:400,contentType:'application/json',body:JSON.stringify({error:'Fixture intentionally stops before creating a thread'})});
  });
  await ready(page,'session-menu');await page.evaluate(async()=>{await BridgeFeatures.load('chat');BridgeI18n.setLanguage('zh');await document.fonts.ready;});
  await page.locator('#new-chat').click();
  const dialog=page.locator('#new-chat-dialog');
  await expect(dialog.locator('[aria-label="模型"]')).toHaveValue('preferred');
  await expect(dialog.locator('[aria-label="思考强度"]')).toHaveValue('low');
  await dialog.getByRole('button',{name:'刷新模型',exact:true}).click();
  await expect(dialog.getByRole('button',{name:'刷新模型',exact:true})).toBeEnabled();
  expect(codexRequests.some(value=>typeof value==='string'&&value.includes('refresh=true'))).toBe(true);
  await dialog.locator('[aria-label="模型"]').selectOption('alternate');await dialog.locator('[aria-label="思考强度"]').selectOption('high');
  expect(await dialog.evaluate(node=>node.scrollWidth<=node.clientWidth+1)).toBe(true);
  await testInfo.attach('creation-models-codex',{body:await page.screenshot(),contentType:'image/png'});
  await dialog.locator('#new-chat-submit').click();await expect.poll(()=>codexRequests.some(value=>value?.model==='alternate')).toBe(true);
  const submitted=codexRequests.find(value=>value?.model==='alternate');expect(submitted.effort).toBe('high');expect(submitted.modelCatalogIdentity).toBe('fixture-account');
  await dialog.getByRole('button',{name:'关闭新建聊天',exact:true}).click();
  await page.evaluate(readFileSync(path.join(__dirname,'creation-models.browser.js'),'utf8'));
  for(const provider of ['claude','deepseek','zcode']){
    expect((await page.evaluate(provider=>runCreationModelsBrowserChecks(provider),provider)).passed).toBeGreaterThan(8);
    await testInfo.attach('creation-models-'+provider,{body:await page.screenshot(),contentType:'image/png'});
    expect((await page.evaluate(()=>window.__creationModelsPreview.submit())).passed).toBeGreaterThan(10);
  }
});

test('cached new-chat choices survive catalog verification', async ({page}) => {
  await ready(page,'session-menu');await page.evaluate(async()=>{await BridgeFeatures.load('chat');BridgeI18n.setLanguage('zh');});
  await page.evaluate(()=>{
    const catalog={models:[{id:'native-default',efforts:['high']},{id:'chosen',efforts:['low','high'],defaultEffort:'high'}],currentModel:'native-default',currentEffort:'high',cache:{identity:'account-a'},capabilities:{models:true,effort:true}};
    const cache=new Map(),root=document.createElement('section');root.id='creation-cache-race';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:30';document.body.append(root);
    BridgeModelCatalogCache.bind(cache,'scope',[],catalog);
    const picker=new BridgeCreationModelPicker({root,cache});
    window.__creationCacheRace={picker,catalog,root};
    window.__creationCacheRace.pending=picker.load('scope',()=>new Promise(resolve=>window.__creationCacheRace.finish=resolve));
  });
  const root=page.locator('#creation-cache-race'),model=root.locator('[aria-label="模型"]'),effort=root.locator('[aria-label="思考强度"]');
  await model.selectOption('chosen');await effort.selectOption('low');
  await page.evaluate(async()=>{const value=window.__creationCacheRace;value.finish(value.catalog);await value.pending;});
  await expect(model).toHaveValue('chosen');await expect(effort).toHaveValue('low');
  expect(await page.evaluate(()=>window.__creationCacheRace.picker.selection())).toEqual({model:'chosen',effort:'low',modelCatalogIdentity:'account-a'});
  await page.evaluate(()=>{const value=window.__creationCacheRace;value.picker.clear();value.pending=value.picker.load('scope',()=>new Promise(resolve=>value.finish=resolve));});
  await model.selectOption('chosen');await effort.selectOption('low');
  await page.evaluate(async()=>{const value=window.__creationCacheRace;value.finish({...value.catalog,cache:{identity:'account-b'}});await value.pending;});
  await expect(model).toHaveValue('');expect(await page.evaluate(()=>window.__creationCacheRace.picker.valid())).toBe(false);
  await page.evaluate(()=>{window.__creationCacheRace.picker.dispose();window.__creationCacheRace.root.remove();delete window.__creationCacheRace;});
});

test('native interaction clocks and notification entry fit all chat surfaces', async ({page}, testInfo) => {
  await ready(page);
  await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(readFileSync(path.join(__dirname,'chat-time.browser.js'),'utf8'));
  expect(await page.evaluate(()=>runChatTimeChecks())).toEqual({providers:4});
  await testInfo.attach('chat-time-checks',{body:JSON.stringify({providers:4}),contentType:'application/json'});
});

test('Antigravity shared chat preserves source identity and composer geometry while offline',async({page},info)=>{
 await ready(page);await page.evaluate(()=>BridgeFeatures.load('chat'));
 const result=await page.evaluate(async()=>{
  document.getElementById('login').hidden=true;const root=document.createElement('div');root.id='agy-chat';root.className='app';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:10';document.body.append(root);
  const select=document.createElement('select');for(const id of ['codex','antigravity'])select.add(new Option(id,id));
  const presentation={models:true,skills:true,permissions:true,attachments:true,plan:true,goal:true};
  const sessions=['app','cli','ide'].map((backend,index)=>({id:backend+'-session',title:['项目进度整理','测试失败排查','接口文档更新'][index],cwd:'/workspace/project',backend,model:'Gemini Pro',permissionMode:'desktop',permissionLabel:'电脑端处理',composerCapabilities:presentation,updatedAt:1794200000-index*60}));
  const messages=[{id:'user',role:'user',text:'请检查当前项目的测试结果。',timestamp:1794200000000},{id:'reply',role:'assistant',text:'已整理测试结果，接下来检查失败的用例。',timestamp:1794200060000}];
  const caps={send:true,models:true,effort:false,skills:false,permissions:true,attachments:true,plan:false,goal:false,queue:false,steer:false};
  const client={id:'antigravity',name:'Antigravity',enabled:true,connected:true,historyAvailable:true};let catalogCase='normal';
  const view=new DesktopSessionsView({root,select,notify(){},onSelect(){},csrf:()=>'',onUnauthorized(){},request:async(url,body)=>{
   if(body)throw Error('Unexpected write');if(url.includes('/catalog')){if(catalogCase==='error')throw Error('模型目录暂不可用');return {models:catalogCase==='empty'?[]:[{id:'Gemini Pro',name:'Gemini Pro'}],capabilities:{models:true,effort:false,manualModels:false},cache:{identity:'synthetic-source'}};}
   if(url.includes('/detail'))return {session:{...sessions.find(row=>url.includes(row.id))||sessions[0],status:'idle',connectionState:'ready'},capabilities:caps,messages};
   return url.includes('/workspace')?{entries:[],project:'/workspace/project'}:{connected:true,sessions};
  }});view.setClientStates([client]);await view.choose('antigravity');clearTimeout(view.timer);
  globalThis.__agyChat={root,view,sessions,messages,caps,client,setCatalog:value=>catalogCase=value};
  return {labels:[...root.querySelectorAll('.ds-session-type')].map(node=>node.textContent),options:[...view.surface.options].map(option=>option.value)};
 });
 expect(result.labels).toEqual(['APP','CLI','IDE']);expect(result.options).toEqual(['all','app','cli','ide']);
 await page.screenshot({path:path.join(__dirname,'../../.tmp/feedback-20261110/agy-'+info.project.name+'-list.png')});
 await page.locator('#agy-chat .ds-surface').selectOption('cli');await expect(page.locator('#agy-chat .ds-session-row')).toHaveCount(1);await page.locator('#agy-chat .ds-session-row').click();
 await expect(page.locator('#agy-chat .ds-title')).toHaveText('测试失败排查');
 const before=await page.evaluate(()=>{const v=__agyChat.view;clearTimeout(v.timer);v.input.value='请继续检查';v.input.oninput();const controls=[v.modelButton,v.skillsButton,v.permissionsButton,v.contextButton,v.toolbar.moreButton,v.attachButton,v.toolbar.submitControl.root,v.send];__agyChat.controls=controls;return controls.map(n=>{const b=n.getBoundingClientRect();return {left:b.left,top:b.top,width:b.width,height:b.height,hidden:n.hidden,disabled:n.disabled,stored:n===v.skillsButton&&v.toolbar.layout.more.includes('skills')&&v.toolbar.sources.contains(n)};});});
 expect(before.every(row=>!row.hidden&&(row.stored||row.width>10))).toBe(true);expect(before[1].disabled).toBe(true);expect(before[7].disabled).toBe(false);
 await page.screenshot({path:path.join(__dirname,'../../.tmp/feedback-20261110/agy-'+info.project.name+'-connected.png')});
 const after=await page.evaluate(()=>{const f=__agyChat,v=f.view;v.clientStates=[{...f.client,connected:false}];v.applyDetail({session:{...f.sessions[1],readOnly:true,status:'idle',connectionState:'detached'},capabilities:{...f.caps,send:false,models:false,permissions:false,attachments:false},messages:f.messages});return {controls:f.controls.map(n=>{const b=n.getBoundingClientRect();return {left:b.left,top:b.top,width:b.width,height:b.height,hidden:n.hidden,disabled:n.disabled,stored:n===v.skillsButton&&v.toolbar.layout.more.includes('skills')&&v.toolbar.sources.contains(n)};}),draft:v.input.value,overflow:v.form.scrollWidth>v.form.clientWidth+1};});
 expect(after.draft).toBe('请继续检查');expect(after.overflow).toBe(false);expect(after.controls.every(row=>!row.hidden)).toBe(true);expect(after.controls[7].disabled).toBe(true);
 for(let i=0;i<before.length;i++)for(const key of ['left','top','width','height'])expect(Math.abs(before[i][key]-after.controls[i][key]),i+' '+key).toBeLessThanOrEqual(1);
 await page.screenshot({path:path.join(__dirname,'../../.tmp/feedback-20261110/agy-'+info.project.name+'-offline.png')});
 await page.evaluate(async()=>{const f=__agyChat;f.view.clientStates=[f.client];f.view.applyDetail({session:{...f.sessions[1],status:'idle',connectionState:'ready'},capabilities:f.caps,messages:f.messages});f.setCatalog('empty');await f.view.models();});
 await expect(page.locator('.ds-model-dialog[open]')).toContainText('暂未提供可用模型');await expect(page.locator('.ds-model-dialog[open] .primary')).toBeDisabled();await page.evaluate(()=>__agyChat.view.modelDialog.close());
 await page.evaluate(async()=>{__agyChat.setCatalog('error');await __agyChat.view.models();});await expect(page.locator('.ds-model-dialog[open]')).toContainText('模型目录暂不可用');await expect(page.locator('.ds-model-dialog[open] .primary')).toBeDisabled();
 await page.evaluate(()=>{__agyChat.view.clear();__agyChat.root.remove();delete globalThis.__agyChat;});
});

test('Antigravity shared installation form loads saved inventory and registers App IDE or CLI paths',async({page},info)=>{
 await page.setViewportSize({width:Math.max(820,page.viewportSize().width),height:900});
 const root=path.resolve(__dirname,'../..');
 const bootstrap=`window.testCalls=[];window.bridgeDesktop={};
 const client={id:'antigravity',name:'Antigravity',enabled:false,configured:true,installed:true,connected:false,capabilities:{management:true}};
 window.testPanel=new DesktopConnectionsPanel({root:document.getElementById('desktop-connections'),feedback(){},api:{desktopSessions:async body=>{testCalls.push(body);if(body.action==='client-profiles')return body.operation==='save'?{entry:'antigravity',instance:client}:{capabilities:[{family:'antigravity',kind:'default-application',supported:true}]};if(body.action==='antigravity-management')return {surfaces:[],plugin:{active:false},permissionOptions:[]};if(body.action==='status')return {backends:{}};return {clients:[client],inventoryAvailable:true};}}});
 document.querySelectorAll('[data-panel]').forEach(node=>node.hidden=!['accounts','account','desktop-sessions','harness'].includes(node.dataset.panel));GatewayLayout.tab('accounts');testPanel.loadClients().then(()=>window.inventoryReady=true);`;
 await page.route('**/desktop/**',async route=>{const filename=new URL(route.request().url()).pathname;if(filename==='/desktop/shell/renderer.js')return route.fulfill({contentType:'text/javascript',body:bootstrap});const file=path.resolve(root,'.'+filename);if(!file.startsWith(root+path.sep))return route.abort();try{return route.fulfill({body:readFileSync(file),contentType:filename.endsWith('.html')?'text/html':filename.endsWith('.js')?'text/javascript':filename.endsWith('.css')?'text/css':'image/png'});}catch{return route.abort();}});
 await page.route('**/web/**',route=>{const filename=new URL(route.request().url()).pathname;try{return route.fulfill({body:readFileSync(path.resolve(root,'.'+filename)),contentType:filename.endsWith('.js')?'text/javascript':filename.endsWith('.css')?'text/css':'image/png'});}catch{return route.abort();}});
 await page.goto('/desktop/index.html');await page.waitForFunction(()=>window.inventoryReady);
 expect(await page.evaluate(()=>testCalls.filter(body=>body.action==='scan').length)).toBe(0);
 for(const [language,application] of [['zh','/Applications/Antigravity.app'],['en','/user/.gemini/bin/agy']]){
  await page.evaluate(language=>{GatewayLayout.selectClient(null);BridgeI18n.setLanguage(language);},language);
  await page.locator('#add-client').click();await page.locator('dialog[open]').getByRole('button',{name:'Antigravity',exact:true}).click();
  const dialog=page.locator('dialog[open]');await expect(dialog.locator('input')).toHaveCount(1);
  await expect(dialog.locator('.hint')).toContainText('agy');
  await dialog.locator('input').fill(application);await page.screenshot({path:path.join(root,'.tmp/agy-add-'+info.project.name+'-'+language+'.png')});await dialog.getByRole('button',{name:language==='en'?'Save settings':'保存配置',exact:true}).click();
  await expect(dialog).toHaveCount(0);await expect(page.locator('[data-antigravity-management]')).toBeVisible();
  const saved=await page.evaluate(()=>testCalls.filter(body=>body.operation==='save').at(-1));
  expect(saved).toEqual({action:'client-profiles',operation:'save',family:'antigravity',kind:'default-application',application});
 }
 expect(await page.evaluate(()=>testCalls.some(body=>body.action==='scan'||['send','start','toggle-client'].includes(body.action)))).toBe(false);
});

test('Antigravity desktop management configures existing models and approvals per source',async({page},info)=>{
 await page.setViewportSize({width:Math.max(820,page.viewportSize().width),height:900});
 const root=path.resolve(__dirname,'../..');
 const bootstrap=`window.testCalls=[];window.bridgeDesktop={};window.__agyFail=false;window.__agyModelsFail=false;
 const client={id:'antigravity',name:'Antigravity',enabled:true,configured:true,installed:true,connected:true,accountNotice:'账号与登录由原客户端管理',capabilities:{accounts:false,management:true}};
 const sources=['app','cli','ide'].map((id,index)=>({id,name:['Antigravity App','Antigravity CLI','Antigravity IDE'][index],historyAvailable:id!=='ide',connected:id==='cli',sessions:id==='ide'?[]:[{id:id+'-session',title:id==='cli'?'测试失败排查':'项目进度整理',model:'',permissionMode:'desktop'}]}));
 const state=()=>({enabled:true,surfaces:sources,plugin:{active:true},permissionOptions:[{value:'desktop',label:'电脑端处理'},{value:'mobile-ask',label:'手机端审批'},{value:'auto-allow',label:'自动允许'}]});
 window.testPanel=new DesktopConnectionsPanel({root:document.getElementById('desktop-connections'),feedback(){},api:{desktopSessions:async body=>{testCalls.push(body);if(window.__agyFail)throw Error('配置读取失败');if(body.operation==='catalog'&&window.__agyModelsFail)throw Error('模型目录暂不可用');if(body.operation==='catalog')return {models:[{id:'cli-model',name:'Gemini Pro'}],cache:{identity:'cli-account'},capabilities:{models:true,manualModels:true,manualEffort:false,effort:false}};if(['settings','access'].includes(body.operation)){if(body.surface!=='cli'||body.sessionId!=='cli-session')throw Error('Wrong source');const row=sources[1].sessions[0];if(body.operation==='settings')row.model=body.model;else row.permissionMode=body.mode;return {status:'accepted'};}return state();}}});testPanel.clients=[client];testPanel.renderClients();document.querySelectorAll('[data-panel]').forEach(node=>node.hidden=!['accounts','account','desktop-sessions','harness'].includes(node.dataset.panel));GatewayLayout.tab('accounts');`;
 await page.route('**/desktop/**',async route=>{const filename=new URL(route.request().url()).pathname;if(filename==='/desktop/shell/renderer.js')return route.fulfill({contentType:'text/javascript',body:bootstrap});const file=path.resolve(root,'.'+filename);if(!file.startsWith(root+path.sep))return route.abort();try{return route.fulfill({body:readFileSync(file),contentType:filename.endsWith('.html')?'text/html':filename.endsWith('.js')?'text/javascript':filename.endsWith('.css')?'text/css':'image/png'});}catch{return route.abort();}});
 await page.route('**/web/**',route=>{const filename=new URL(route.request().url()).pathname;try{return route.fulfill({body:readFileSync(path.resolve(root,'.'+filename)),contentType:filename.endsWith('.js')?'text/javascript':filename.endsWith('.css')?'text/css':'image/png'});}catch{return route.abort();}});
 await page.goto('/desktop/index.html');await page.locator('#client-overview [data-manage-client="antigravity"][data-manage-kind="settings"]').click();
 const panel=page.locator('[data-antigravity-management]');await expect(panel.locator(':scope > [role=status]')).toContainText('本机历史可用 · 原生服务未连接');
 await expect(panel.getByRole('button',{name:'应用模型',exact:true})).toBeDisabled();await panel.getByLabel('会话来源',{exact:true}).selectOption('cli');await expect(panel.getByLabel('聊天',{exact:true})).toHaveValue('cli-session');
 await panel.getByLabel('模型',{exact:true}).selectOption('cli-model');await panel.getByRole('button',{name:'应用模型',exact:true}).click();
 await page.evaluate(()=>window.__agyModelsFail=true);await panel.getByRole('button',{name:'刷新模型',exact:true}).click();await expect(panel.locator('.project-picker-models [role=status]')).toContainText('可手动填写模型');await panel.getByLabel('模型',{exact:true}).selectOption('__manual__');await panel.getByLabel('手动输入模型',{exact:true}).fill('MODEL_PLACEHOLDER_M525');await expect(panel.getByRole('button',{name:'应用模型',exact:true})).toBeEnabled();await panel.getByRole('button',{name:'应用模型',exact:true}).click();await expect(panel.getByLabel('手动输入模型',{exact:true})).toHaveValue('MODEL_PLACEHOLDER_M525');
 await panel.getByLabel('审批方式',{exact:true}).selectOption('mobile-ask');await panel.getByRole('button',{name:'应用审批方式',exact:true}).click();await expect(panel.getByLabel('审批方式',{exact:true})).toHaveValue('mobile-ask');
 await page.screenshot({path:path.join(root,'.tmp/feedback-20261110/agy-'+info.project.name+'-management-'+page.viewportSize().width+'.png'),fullPage:true});
 const writes=await page.evaluate(()=>testCalls.filter(row=>['settings','access'].includes(row.operation)));expect(writes.map(row=>row.surface)).toEqual(['cli','cli','cli']);expect(writes.map(row=>row.sessionId)).toEqual(['cli-session','cli-session','cli-session']);expect(writes[0].modelCatalogIdentity).toBe('cli-account');expect(writes[1]).toMatchObject({model:'MODEL_PLACEHOLDER_M525',manualModel:true,modelCatalogIdentity:'cli-account'});expect(await page.evaluate(()=>testCalls.some(row=>row.action==='accounts'))).toBe(false);
 await panel.getByLabel('会话来源',{exact:true}).selectOption('ide');await expect(panel.locator(':scope > [role=status]')).toContainText('未发现本机历史');await expect(panel.getByRole('button',{name:'应用审批方式',exact:true})).toBeDisabled();
 await page.evaluate(()=>window.__agyFail=true);await page.locator('#client-config-header [data-client-refresh]').click();await expect(panel.locator(':scope > [role=alert]')).toContainText('配置读取失败');await expect(panel.getByRole('button',{name:'应用模型',exact:true})).toBeDisabled();
});

test('shared session menu retains working chat notification settings without a composer reminder',async({page})=>{
 let writes=[];await page.route('**/api/desktop-sessions/claude/detail?*',route=>route.fulfill({json:{session:{id:'claude-synthetic-0',title:'Claude · 页面交互验证',cwd:'/synthetic/project',status:'idle'},capabilities:{send:true},messages:[]}}));
 await page.route('**/api/desktop-sessions/claude/notifications?*',route=>{const body=route.request().postDataJSON();if(body)writes.push(body);return route.fulfill({json:{available:true,requests:body?.requests||'inherit',completion:body?.completion||'off'}});});
 await ready(page,'session-menu');await page.locator('#client-switch').getByRole('button',{name:'Claude',exact:true}).click();const row=page.locator('.ds-session-row:visible').filter({hasText:'Claude · 页面交互验证'}).first();await expect(row).toBeVisible();
 if(page.viewportSize().width<=640){await row.dispatchEvent('pointerdown',{pointerType:'touch',button:0,clientX:80,clientY:150});await expect(page.locator('dialog.session-menu')).toBeVisible();await row.dispatchEvent('pointerup',{pointerType:'touch',button:0});}else await row.click({button:'right'});
 await page.locator('dialog.session-menu').getByRole('button',{name:'聊天通知设置',exact:true}).click();const dialog=page.locator('dialog.picker[open]').filter({hasText:'聊天通知设置'});await expect(dialog).toBeVisible();await dialog.getByLabel('请求处理通知',{exact:true}).selectOption('on');await dialog.getByLabel('运行完毕通知',{exact:true}).selectOption('inherit');await dialog.getByRole('button',{name:'保存配置',exact:true}).click();await expect(dialog).toHaveCount(0);expect(writes).toEqual([{requests:'on',completion:'inherit'}]);expect(await page.locator('.ds-composer .composer-tools').getByRole('button',{name:/提醒/}).count()).toBe(0);
});


test('wide chat list collapse preserves conversation and drafts across clients and widths',async({page},info)=>{
 await page.setViewportSize({width:1440,height:900});await ready(page,'session-menu');await page.evaluate(()=>BridgeFeatures.load('chat'));
 const toggle=page.locator('.chat-list-toggle');await expect(toggle).toBeVisible();await expect(page.locator('#sidebar')).toBeVisible();
 await page.evaluate(()=>{window.collapseDraft={chat:currentId,host:currentHost,workbench:workbench.current};document.getElementById('message').value='unsent wide draft';});
 await toggle.click();await expect(page.locator('#sidebar')).toBeHidden();await expect(toggle).toHaveAttribute('aria-expanded','false');
 expect(await page.evaluate(()=>document.getElementById('message').value)).toBe('unsent wide draft');
 expect(await page.evaluate(()=>currentId===collapseDraft.chat&&currentHost===collapseDraft.host&&workbench.current===collapseDraft.workbench)).toBe(true);
 await page.setViewportSize({width:844,height:900});await expect(toggle).toBeHidden();await expect(page.locator('#sidebar')).toBeVisible();
 await page.setViewportSize({width:1440,height:900});await expect(page.locator('#sidebar')).toBeHidden();await toggle.click();await expect(page.locator('#sidebar')).toBeVisible();
 for(const provider of ['claude','deepseek']){
  await page.evaluate(async provider=>{await clientNavigation.choose(provider);desktopSessions.input.value='preserved '+provider;window.collapseSession=desktopSessions.sid;window.collapseState=desktopSessions.state;},provider);
  await expect(page.locator('.ds-list')).toBeVisible();await toggle.click();await expect(page.locator('.ds-list')).toBeHidden();
  expect(await page.evaluate(()=>desktopSessions.sid===collapseSession&&desktopSessions.state===collapseState)).toBe(true);expect(await page.evaluate(()=>desktopSessions.input.value)).toBe('preserved '+provider);
  await toggle.click();await expect(page.locator('.ds-list')).toBeVisible();
 }
 await page.evaluate(()=>BridgeI18n.setLanguage('en'));await expect(toggle).toHaveAttribute('aria-label','Collapse chat list');await toggle.click();await info.attach('collapsed-wide',{body:await page.screenshot(),contentType:'image/png'});
 await page.setViewportSize({width:390,height:844});await expect(toggle).toBeHidden();
});


test.describe('workbench split',()=>{

test.beforeEach(async({page})=>{
 await page.goto('/?case=success');
 await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
 await page.evaluate(async()=>{
  await BridgeFeatures.load('chat');
  for(const id of ['app','chat'])document.getElementById(id).hidden=false;
  for(const id of ['login','sessions','welcome'])document.getElementById(id).hidden=true;
  document.getElementById('app').classList.add('chat-open');BridgeI18n.setLanguage('zh');
  const wb=window.BridgeWorkbench;
  window.__workspaceReads=[];
  wb.request=async url=>{
   window.__workspaceReads.push(url);
   if(new URL(url,location.origin).pathname.endsWith('/preview'))return {kind:'image',mime:'image/png',data:window.__thumbnailData};
   return {project:'/project',path:'/project',parentPath:'/',projectPath:'',entries:[{kind:'file',name:'photo.png',path:'/project/photo.png',size:100}],total:1,nextOffset:null};
  };
  const canvas=document.createElement('canvas');canvas.width=400;canvas.height=200;
  canvas.getContext('2d').fillRect(0,0,400,200);window.__thumbnailData=canvas.toDataURL('image/png').split(',')[1];
  wb.openChat=(id,host)=>wb.open(id,host,{rootId:'parent',title:'侧边聊天'});
  wb.open('parent','local');
  document.getElementById('message').value='Unsent parent draft';
 });
});

test('shared divider supports mouse and keyboard without changing the chat draft',async({page})=>{
 test.skip(!await page.evaluate(()=>BridgeWorkbench.canSplit()),'Requires two wide panes');
 await page.locator('#chat .wb-split-button').click();await expect(page.locator('#chat')).toHaveClass(/wb-split/);
 const divider=page.locator('#chat .wb-divider'),left=page.locator('#chat .wb-main-pane');
 const initial=(await left.boundingBox()).width,box=await divider.boundingBox();
 await page.mouse.move(box.x+box.width/2,box.y+box.height/2);await page.mouse.down();await page.mouse.move(box.x+box.width/2+40,box.y+box.height/2,{steps:6});await page.mouse.up();
 expect((await left.boundingBox()).width).toBeGreaterThan(initial+30);await expect(divider).toBeFocused();
 await divider.press('Home');expect((await left.boundingBox()).width).toBeCloseTo(initial,0);
 await divider.press('ArrowLeft');expect((await left.boundingBox()).width).toBeLessThan(initial);
 await expect(page.locator('#message')).toHaveValue('Unsent parent draft');await expect(page.locator('#chat .wb-layout')).not.toHaveClass(/wb-resizing/);
});

test('split opens files directly from main and child chats and restores the last tool',async({page},testInfo)=>{
 const wide=await page.evaluate(()=>BridgeWorkbench.canSplit());
 const button=page.locator('#chat .wb-split-button');
 if(!wide){
  await expect(button).toBeHidden();await expect(button).toBeDisabled();
  expect(await page.evaluate(()=>{BridgeWorkbench.toggleSplit();return BridgeWorkbench.current.files.length;})).toBe(0);
  return;
 }
 await button.click();
 await expect(page.locator('#chat')).toHaveClass(/wb-split/);
 await expect(page.locator('#chat .wb-file-name')).toHaveText('photo.png');
 await expect(page.locator('#message')).toBeVisible();
 await button.click();
 await page.evaluate(()=>{
  const wb=BridgeWorkbench,tab={id:'file:/project/readme.txt',name:'readme.txt',body:wb.node('pre','','Saved tool content')};
  wb.current.files.push(tab);wb.select(tab.id);wb.select('chat');
 });
 await button.click();
 await expect(page.locator('#chat .workbench-panel')).toHaveText('Saved tool content');
 expect(await page.evaluate(()=>BridgeWorkbench.current.splitTab)).toBe('file:/project/readme.txt');
 await button.click();
 await page.evaluate(()=>{BridgeWorkbench.open('child','local',{rootId:'parent',title:'侧边聊天'});});
 await button.click();
 expect(await page.evaluate(()=>({chat:BridgeWorkbench.current.chatId,tool:BridgeWorkbench.current.splitTab}))).toEqual({chat:'child',tool:'file:/project/readme.txt'});
 await expect(page.locator('#chat .wb-tab[data-tab="child:child"] [role="tab"]')).toHaveAttribute('aria-selected','true');
 await expect(page.locator('#chat .wb-tab[data-tab="child:child"]')).toHaveAttribute('draggable','false');
 await expect(page.locator('#message')).toHaveValue('Unsent parent draft');
 await testInfo.attach('chat-and-tool-split',{body:await page.screenshot(),contentType:'image/png'});
});

test('fresh child chat opens files in the right pane without treating the child as a tool',async({page})=>{
 await page.evaluate(()=>BridgeWorkbench.open('child','local',{rootId:'parent',title:'侧边聊天'}));
 if(!await page.evaluate(()=>BridgeWorkbench.canSplit())){
  await expect(page.locator('#chat .wb-split-button')).toBeHidden();
  expect(await page.evaluate(()=>{BridgeWorkbench.split('child:child');BridgeWorkbench.toggleSplit();return BridgeWorkbench.splitMode;})).toBe(false);return;
 }
 await page.locator('#chat .wb-split-button').click();
 await expect(page.locator('#chat .wb-file-name')).toHaveText('photo.png');
 expect(await page.evaluate(()=>BridgeWorkbench.current.splitTab)).toBe('files');
 await page.evaluate(()=>BridgeWorkbench.split('child:child'));
 expect(await page.evaluate(()=>BridgeWorkbench.current.splitTab)).toBe('files');
 await expect(page.locator('#message')).toBeVisible();
});

for(const order of [['files','child:child','file:notes'],['file:notes','child:child','files']]){
 test('closing the split tool skips neighboring child tabs: '+order.join(', '),async({page})=>{
  test.skip(!await page.evaluate(()=>BridgeWorkbench.canSplit()),'Requires a wide split pane');
  await page.evaluate(order=>{
   const wb=BridgeWorkbench,s=wb.current;
   s.files=order.map(id=>({id,name:id,body:wb.node('div','','Tool '+id),...(id.startsWith('child:')?{chatId:'child'}:{})}));
   wb.split('files');
  },order);
  await page.locator('#chat .wb-tab[data-tab="files"] button[aria-label="关闭"]').click();
  expect(await page.evaluate(()=>({split:BridgeWorkbench.current.splitTab,chat:BridgeWorkbench.current.chatId}))).toEqual({split:'file:notes',chat:'parent'});
  await expect(page.locator('#chat .workbench-panel')).toHaveText('Tool file:notes');
  await page.locator('#chat .wb-tab[data-tab="file:notes"] button[aria-label="关闭"]').click();
  expect(await page.evaluate(()=>BridgeWorkbench.current.splitTab)).toBeNull();
  await expect(page.locator('#message')).toBeVisible();
  await expect(page.locator('#chat .workbench-panel')).toBeHidden();
 });
}

test('visible files render decoded thumbnails in the right split pane and narrow layout',async({page},testInfo)=>{
 await page.evaluate(()=>{const wb=BridgeWorkbench;wb.setThumbnails(true);if(wb.canSplit())wb.toggleSplit();else wb.files();});
 const image=page.locator('#chat .wb-file-icon .wb-thumbnail');
 await expect(image).toBeVisible();
 expect(await image.evaluate(node=>({width:node.naturalWidth,height:node.naturalHeight}))).toEqual({width:96,height:48});
 expect(await page.evaluate(()=>window.__workspaceReads.filter(url=>new URL(url,location.origin).pathname.endsWith('/preview')).length)).toBe(1);
 expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1)).toBe(true);
 await testInfo.attach('files-thumbnail',{body:await page.screenshot(),contentType:'image/png'});
});
});

test('desktop update cache and official version controls keep download and install separate in both languages',async({page},testInfo)=>{
 const root=path.resolve(__dirname,'../..'),errors=[];page.on('pageerror',error=>errors.push(error.message));
 await page.addInitScript(()=>{
  window.fixtureCacheCalls=[];window.fixtureVersionCalls=[];window.fixtureCancelDelete=true;window.fixtureInstalls=[];window.fixtureDownloads=[];
  window.fixtureEntries=[{id:'stable.zip',version:'2.2.2',platform:'darwin',arch:'arm64',format:'zip',size:1024,inUse:false},{id:'preview.zip',version:'2.2.2-preview.3',platform:'darwin',arch:'arm64',format:'zip',size:2048,inUse:true}];
  window.fixtureSnapshot={runtime:{running:false,portOccupied:false,supportsNotifications:true},preferences:{port:8787,lan:false,autoStart:false,connections:[]},auth:{mode:'password',username:'fixture'},notifications:{enabled:false,server:'https://ntfy.sh',topic:''},notificationStatus:{},watches:[],origins:[],urls:[],dataDir:'/fixture',credentialsAvailable:false,update:{state:'idle',current:'2.2.2',channel:'stable'}};
  const release=()=>({current:'2.2.2',platform:'darwin',arch:'arm64',releases:[{version:'2.2.2',channel:'stable',assets:[{id:'stable-zip',name:'Codex-Mobile-Bridge-2.2.2-arm64.zip',format:'zip',size:1024}]},{version:'2.2.2-preview.3',channel:'preview',assets:[{id:'preview-zip',name:'Codex-Mobile-Bridge-2.2.2-preview.3-arm64.zip',format:'zip',size:2048},{id:'preview-dmg',name:'Codex-Mobile-Bridge-2.2.2-preview.3-arm64.dmg',format:'dmg',size:3072}]}]});
  window.bridgeDesktop={platform:'darwin',language:async()=>'zh-CN',setLanguage:async value=>value,snapshot:async()=>structuredClone(fixtureSnapshot),logs:async()=>({text:''}),account:async()=>({visible:false}),transferSettings:async()=>({clickDownloadMiB:60}),
   updateCache:async body=>{fixtureCacheCalls.push(body);if(body.action==='delete'&&!fixtureCancelDelete)fixtureEntries=fixtureEntries.filter(entry=>!body.ids.includes(entry.id));return {entries:fixtureEntries,totalBytes:fixtureEntries.reduce((sum,entry)=>sum+entry.size,0),...(body.action==='delete'?fixtureCancelDelete?{cancelled:true}:{deleted:body.ids}:{})};},
   updateVersions:async body=>{fixtureVersionCalls.push(body);if(body.action==='list')return release();const item=release().releases.find(item=>item.assets.some(asset=>asset.id===body.id)),asset=item.assets.find(asset=>asset.id===body.id);fixtureSnapshot.update={state:'available',current:'2.2.2',selected:true,intent:'switch-version',version:item.version,candidateId:asset.id,format:asset.format,assetName:asset.name,manualInstall:asset.format==='dmg'};return fixtureSnapshot.update;},
   downloadUpdate:async body=>{fixtureDownloads.push(body);fixtureSnapshot.update={...fixtureSnapshot.update,state:'downloaded',path:'/fixture/cache/package.zip'};},installUpdate:async body=>{fixtureInstalls.push(body);},open:async()=>{throw Error('Unexpected external open');}};
 });
 // Retain production HTML, layout, translation and renderer; unrelated client panels
 // stay absent and every host call is served by the isolated bridge stub above.
 const omitted=new Set(['/desktop/features/clients/desktop-sessions.js','/desktop/features/clients/harness.js','/web/features/accounts/accounts.js','/web/features/accounts/client-accounts.js','/web/features/accounts/cli-access.js']);
 await page.route('**/*',async route=>{
  const filename=new URL(route.request().url()).pathname;
  if(filename==='/desktop/index.html')return route.fulfill({contentType:'text/html',body:readFileSync(path.join(root,'desktop/index.html'))});
  if(omitted.has(filename))return route.fulfill({contentType:'text/javascript',body:''});
  if(!filename.startsWith('/desktop/')&&!filename.startsWith('/web/'))return route.continue();
  const file=path.resolve(root,'.'+filename);if(!file.startsWith(root+path.sep))return route.abort();
  try{return route.fulfill({body:readFileSync(file),contentType:filename.endsWith('.js')?'text/javascript':filename.endsWith('.css')?'text/css':'image/png'});}catch{return route.abort();}
 });
 await page.setViewportSize({width:1200,height:950});await page.goto('/desktop/index.html');
 await expect(page.locator('#hero-title')).toHaveText('网关已停止');
 expect(await page.evaluate(()=>fixtureCacheCalls.length+fixtureVersionCalls.length)).toBe(0);
 await page.locator('[data-tab=advanced]').click();await page.locator('.maintenance [data-jump=updates]').click();
 await expect(page.locator('#update-versions-platform')).toHaveText('macOS arm64');
 await expect(page.locator('#cache-summary')).toHaveText('3 KiB');
 await expect(page.locator('.update-cache-entry')).toHaveCount(2);
 await expect(page.locator('#update-cache-summary')).toHaveText('2 个更新包，3 KiB');
 await expect(page.locator('[data-update-cache-id="preview.zip"]')).toBeDisabled();
 await expect(page.locator('.update-cache-in-use')).toHaveText('使用中');
 await page.locator('#update-cache-all').check();await expect(page.locator('#update-cache-delete')).toBeEnabled();
 await page.locator('#update-cache-delete').click();await expect(page.locator('#update-cache-state')).toHaveText('已取消删除，缓存已保留。');
 await expect(page.locator('[data-update-cache-id="stable.zip"]')).toBeChecked();
 await page.locator('[data-set-language=en]').click();
 await expect(page.locator('#update-cache')).toBeVisible();await expect(page.locator('#update-cache h2')).toHaveText('Download cache');
 await expect(page.locator('#update-versions .update-version-fields label > span')).toHaveText(['Release channel','Version','Package format']);
 await expect(page.locator('.update-cache-in-use')).toHaveText('In use');
 await expect(page.locator('#update-cache-state')).toHaveText('Deletion cancelled. Downloaded packages were kept.');
 await page.locator('#update-versions-version').selectOption('2.2.2-preview.3');await expect(page.locator('#update-versions-download')).toBeEnabled();
 expect(await page.evaluate(()=>fixtureDownloads.length+fixtureInstalls.length)).toBe(0);
 await page.setViewportSize({width:390,height:844});
 await page.emulateMedia({colorScheme:'dark'});
 await expect(page.locator('#update-versions')).toBeVisible();
 expect(await page.locator('#update-versions').evaluate(node=>node.scrollWidth<=node.clientWidth+1)).toBe(true);
 await expect(page.locator('#update-versions-version')).toHaveCSS('height','48px');
 await testInfo.attach('versions-dark',{body:await page.screenshot({animations:'disabled'}),contentType:'image/png'});
 await page.locator('#update-versions-download').click();
 await expect(page.locator('#update-versions')).toBeVisible();
 await expect(page.locator('#update-state')).toContainText('current version is still running');
 expect(await page.evaluate(()=>fixtureDownloads.length)).toBe(1);expect(await page.evaluate(()=>fixtureInstalls.length)).toBe(0);
 await page.locator('#install-update').click();expect(await page.evaluate(()=>fixtureInstalls.map(call=>call.candidateId))).toEqual(['preview-zip']);
 await page.locator('#update-versions-asset').selectOption('preview-dmg');await expect(page.locator('#update-versions-install')).toHaveText('Download and open installer');
 await page.locator('#update-versions-version').selectOption('2.2.2');await expect(page.locator('#update-versions-install')).toHaveText('Switch version and restart');
 await page.locator('#update-versions-install').click();expect(await page.evaluate(()=>fixtureInstalls.map(call=>call.candidateId))).toEqual(['preview-zip','stable-zip']);
 await page.emulateMedia({colorScheme:'light'});
 await page.evaluate(()=>{fixtureSnapshot.update.state='downloading';render(fixtureSnapshot);});
 await expect(page.locator('#update-cache-delete')).toBeDisabled();await expect(page.locator('[data-update-cache-id="stable.zip"]')).toBeDisabled();
 await page.evaluate(()=>{fixtureSnapshot.update.state='error';render(fixtureSnapshot);fixtureCancelDelete=false;});
 await expect(page.locator('#update-cache-delete')).toBeEnabled();await page.locator('#update-cache-delete').click();await expect(page.locator('.update-cache-entry')).toHaveCount(1);
 await expect(page.locator('#update-cache-state')).toHaveText('Selected downloaded packages were deleted.');
 for(const width of [1200,820,700]){
  await page.setViewportSize({width,height:950});
  const geometry=await page.locator('#update-cache').evaluate(node=>{const article=node.getBoundingClientRect(),toolbar=node.querySelector('.update-cache-toolbar').getBoundingClientRect(),check=node.querySelector('.update-cache-toolbar label').getBoundingClientRect(),actions=node.querySelector('#update-cache-refresh').getBoundingClientRect();return {fits:node.scrollWidth<=node.clientWidth+1&&toolbar.right<=article.right,overflow:document.documentElement.scrollWidth>innerWidth+1,sameRow:Math.abs(check.y+check.height/2-actions.y-actions.height/2)<2};});
  expect(geometry).toEqual({fits:true,overflow:false,sameRow:true});
  await testInfo.attach('desktop-updates-'+width,{body:await page.screenshot({fullPage:true}),contentType:'image/png'});
 }
 await page.evaluate(()=>{fixtureEntries=[];});await page.locator('#update-cache-refresh').click();await expect(page.locator('#update-cache-state')).toHaveText('No downloaded packages.');
 await expect(page.locator('#update-cache-all')).toBeDisabled();await expect(page.locator('#update-cache-delete')).toBeDisabled();
 await page.keyboard.press('Escape');
 await expect(page.getByRole('group',{name:'Appearance'})).toBeVisible();
 await expect(page.locator('[data-set-theme]')).toHaveText(['Auto','Light','Dark']);
 await page.evaluate(()=>{fixtureSnapshot.update.canInstall=false;render(fixtureSnapshot);});
 await expect(page.locator('#update-versions-install')).toBeHidden();await expect(page.locator('#install-update')).toBeHidden();
 await expect(page.locator('#update-versions-download')).toBeEnabled();
 await expect(page.locator('#update-state')).toContainText('Test app supports downloads');
 expect(errors).toEqual([]);
});

test('native connection section remains visible outside reminders on desktop and remote accounts',async({page})=>{
 await ready(page,'session-menu');await page.evaluate(()=>BridgeFeatures.load('accounts'));
 for(const desktop of [true,false]){
  await page.evaluate(desktop=>{
   const root=document.createElement('div');root.id='standalone-native-fixture';root.style.cssText='position:fixed;inset:10px;overflow:auto;background:white;z-index:9999';document.body.append(root);
   const value={accounts:[],current:{status:'ready',kind:'signedOut'},switch:{phase:'complete'},desktopRuntime:{supported:true,configured:true},canManageDesktop:true};
   const panel=new AccountsPanel({root,desktop,read:async()=>value,request:async()=>{throw Error('Unexpected write');}});panel.accept(value);panel.tools.open=false;
   window.standaloneNativePanel=panel;
  },desktop);
  await expect(page.locator('#standalone-native-fixture .accounts-native-runtime')).toBeVisible();
  expect(await page.locator('#standalone-native-fixture .accounts-native-runtime').evaluate(node=>node.parentElement.firstElementChild===node&&!node.closest('details'))).toBe(true);
  await expect(page.locator('#standalone-native-fixture .accounts-native-runtime button').first()).toBeVisible();
  await page.evaluate(()=>{standaloneNativePanel.clear();document.getElementById('standalone-native-fixture').remove();});
 }
});


test('official account subscription and quota pools keep compact spacing on web and desktop',async({page,baseURL})=>{
 await ready(page,'session-menu');await page.evaluate(()=>BridgeFeatures.load('accounts'));
 for(const desktop of [false,true]){
  if(desktop){const url=baseURL+'/__fixture_account_desktop.css';await page.route(url,route=>route.fulfill({path:path.resolve(__dirname,'../../desktop/shell/style.css'),contentType:'text/css'}));await page.addStyleTag({url});}
  await page.evaluate(desktop=>{
   const root=document.createElement('div');root.id='account-spacing-regression';root.style.cssText='position:fixed;inset:8px;overflow:auto;background:var(--page);padding:12px;z-index:99999';document.body.append(root);
   const now=Date.now()/1000,usage={status:'ready',updatedAt:now,subscription:{periodEndsAt:now+86400,source:'online'},limits:[{id:'codex',name:'Codex',windows:[{windowDurationMins:300,remainingPercent:75,resetsAt:now+3600}]}],resetCredits:{availableCount:0}};
   const value={activeId:'official',accounts:[{id:'official',kind:'chatgpt',name:'Official',email:'account@example.invalid',details:{usage}}],current:{kind:'chatgpt',id:'official',status:'ready'},switch:{phase:'complete'}};window.spacingRegression=new AccountsPanel({root,desktop,read:async()=>value,request:async()=>value});spacingRegression.accept(value);
  },desktop);
  const root=page.locator('#account-spacing-regression');
  const gap=()=>root.evaluate(node=>node.querySelector('.quota-pool').getBoundingClientRect().top-node.querySelector('.account-subscription-info').getBoundingClientRect().bottom);
  expect(await gap()).toBeGreaterThanOrEqual(4);expect(await gap()).toBeLessThanOrEqual(12);
  await root.locator('.account-subscription-info').click();await expect(root.locator('.account-subscription-note')).toBeVisible();
  await root.locator('.account-subscription-info').click();await expect(root.locator('.account-subscription-note')).toBeHidden();expect(await gap()).toBeLessThanOrEqual(12);
  expect(await root.evaluate(node=>node.scrollWidth<=node.clientWidth)).toBe(true);
  await page.evaluate(()=>{spacingRegression.clear();document.getElementById('account-spacing-regression').remove();});
 }
});

test('按项目调整位置只改变当前身份和当前 Agent 的项目顺序',async({page})=>{
  await ready(page,'session-menu');
  await page.waitForFunction(()=>document.querySelectorAll('#sessions .session').length>0);
  await page.evaluate(()=>{
    BridgeUpdates.suspend();
    listIdentity='a'.repeat(64);
    listRows=['Alpha','Beta','Gamma'].map((title,i)=>({...listRows[0],id:'test-'+i,title,projectKey:title,projectName:title,recency:10-i}));
    listHasMore=false;currentId=null;$('list-mode').value='project';listRenderStamp='';renderList();
  });
  const names=page.locator('#sessions .project-group-name');
  await expect(names).toHaveText(['Alpha','Beta','Gamma']);
  const first=page.locator('#sessions details').first();
  await first.locator('[data-direction="down"]').click();
  await expect(names).toHaveText(['Beta','Alpha','Gamma']);
  await page.evaluate(()=>{listRenderStamp='';renderList();});
  await expect(names).toHaveText(['Beta','Alpha','Gamma']);
  await page.evaluate(()=>{listIdentity='b'.repeat(64);renderList();});
  await expect(names).toHaveText(['Alpha','Beta','Gamma']);
  await page.evaluate(()=>{listIdentity='a'.repeat(64);clientNavigation.provider='codex:'+'1'.repeat(32);renderList();});
  await expect(names).toHaveText(['Alpha','Beta','Gamma']);
  await page.evaluate(()=>{$('list-mode').value='recent';renderList();});
  await expect(page.locator('#sessions .project-move')).toHaveCount(0);
});

test('旧版云页面使用原生项目排序，重新渲染后不重复添加按钮',async({page})=>{
  await ready(page,'session-menu');
  await page.waitForFunction(()=>document.querySelectorAll('#sessions .session').length>0);
  await page.evaluate(()=>{
    BridgeUpdates.suspend();
    const data=new Map();
    window.BridgeCloudWorkbench=true;
    window.BridgeLocalStateStorage={getItem:key=>data.get(key)??null,setItem:(key,value)=>data.set(key,value)};
    listIdentity='c'.repeat(64);
    listRows=['Alpha','Beta'].map((title,i)=>({...listRows[0],id:'legacy-'+i,title,projectKey:title,projectName:title,recency:5-i}));
    listHasMore=false;currentId=null;$('list-mode').value='project';
    // Older pages supplied groups and session IDs, but no order function or group keys.
    window.paintLegacy=()=>{
      window.arrangeChatProjects=()=>{};
      listRenderStamp='';renderList();
      for(const group of $('sessions').querySelectorAll('.project-group'))delete group.dataset.project;
      window.arrangeChatProjects=undefined;
    };
    window.paintLegacy();
  });
  const read=name=>readFileSync(path.resolve(__dirname,'../..',name),'utf8');
  await page.evaluate('(()=>{'+read('web/features/clients/project-order.js')+
    '\nwindow.BridgeListControls={arrangeChatProjects,desktopProjectKey,rules:'+
    JSON.stringify(read('web/features/clients/project-order.css').trim().split(/\r?\n/))+'};})();\n'+
    read('mobile/shared/web/mobile-ui.js').replaceAll('__BRIDGE_CLIPBOARD_TOKEN__','fixture'));
  const buttons=page.locator('#sessions .project-move'),names=page.locator('#sessions .project-group-name');
  await expect(buttons).toHaveCount(4);
  await buttons.nth(1).click();
  await expect(names).toHaveText(['Beta','Alpha']);
  await page.evaluate(()=>{window.paintLegacy();document.dispatchEvent(new Event('bridge-authenticated'));});
  await expect(names).toHaveText(['Beta','Alpha']);
  await expect(buttons).toHaveCount(4);
  expect(await page.evaluate(()=>Object.keys(localStorage).some(key=>key.startsWith('project-order-v1:')))).toBe(false);
});

test('light session lists match the conversation and app management keeps controls in bounds',async({page},info)=>{
  await page.route('**/api/network-adaptation',route=>route.fulfill({json:{enabled:true,canEdit:true}}));
  await ready(page,'session-menu');
  await page.evaluate(()=>{document.documentElement.dataset.theme='light';clientNavigation.openManager();});
  const manager=page.locator('dialog.client-manager');
  const rows=manager.locator('.client-management-row');
  await expect(rows.first()).toBeVisible();
  await expect(manager.getByRole('button',{name:'查看聊天'})).toHaveCount(0);
  await expect(manager.locator('.gateway-network-settings input')).toBeChecked();
  await expect(page.locator('aside').first()).toHaveCSS('background-color','rgb(255, 255, 255)');
  for(const theme of ['light','dark']){
    await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);
    await expect.poll(()=>rows.evaluateAll(items=>items.every(row=>{
      const box=row.getBoundingClientRect(),toggle=row.querySelector('[role=switch]').getBoundingClientRect();
      return row.scrollWidth<=row.clientWidth+1&&toggle.right<=box.right&&toggle.left>=box.left&&toggle.width>=40;
    }))).toBe(true);
    await page.screenshot({path:info.outputPath('apps-'+theme+'.png')});
  }
  const clients=await page.evaluate(()=>{
    document.documentElement.dataset.theme='light';
    return clientNavigation.clients.map(client=>{
      if(client.id==='codex')return {...client,canInitializeDesktop:true,installed:true,connected:false,pipeReady:false,setupState:'needs-initialization'};
      if(client.id==='claude')return {...client,connected:false,canReconnect:true,reconnectSupported:true,setupState:'needs-retry'};
      return client;
    });
  });
  // The manager refreshes on open. Serve the recovery state for every subsequent refresh.
  await page.route('**/api/clients',route=>route.fulfill({json:{clients}}));
  await page.waitForFunction(()=>!clientNavigation.loading);
  await page.evaluate(()=>clientNavigation.refresh());
  await expect(manager.getByRole('button',{name:/初始化连接/}).first()).toBeVisible();
  await expect(manager.getByRole('button',{name:'重新连接',exact:true})).toBeVisible();
  await page.screenshot({path:info.outputPath('apps-recovery.png')});
  await manager.locator('summary').first().click();
  await expect(manager.locator('.client-management-help p')).toBeVisible();
});
