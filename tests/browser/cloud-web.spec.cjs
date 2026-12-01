'use strict';
const {test,expect}=require('@playwright/test');

async function login(page){
 await page.goto('/');await expect(page.locator('#login')).toBeVisible();
 await page.locator('#account').fill('web-fixture');await page.locator('#password').fill('test-only-password-123');await page.getByRole('button',{name:'登录',exact:true}).click();
 await expect(page.locator('#gateways a[href]')).toHaveCount(2);
}

test('account Web footer opens management panels and returns to the computer directory',async({page,context,baseURL})=>{
 await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
 const panelErrors=[];page.on('response',response=>{
  const path=new URL(response.url()).pathname;
  if(response.status()>=400&&/\/api\/(?:accounts|cli-access|notifications)(?:\/|$)/.test(path))panelErrors.push([response.status(),path]);
 });
 await login(page);
 await page.locator('#gateways a').first().click();
 await expect(page.locator('#app')).toBeVisible({timeout:40000});
 const footer=page.locator('.client-functions'),home=footer.locator('#computers-button');
 const ids=['accounts-button','pushplus-settings','clients-button','computers-button'];
 const shortcuts=footer.locator(ids.map(id=>'#'+id).join(','));
 for(const native of [false,true]){
  if(native)await page.evaluate(()=>document.documentElement.classList.add('bridge-mobile'));
  await expect(home).toHaveAttribute('href',native?'codexbridge://home':'/');
  expect(await shortcuts.evaluateAll(nodes=>nodes.map(node=>node.id))).toEqual(ids);
  for(const shortcut of await shortcuts.all())await expect(shortcut).toBeVisible();
  expect(await shortcuts.evaluateAll(nodes=>nodes.every(node=>node.scrollWidth<=node.clientWidth))).toBe(true);
  await footer.locator('#accounts-button').click();
  await expect(page.locator('#accounts-dialog .accounts-list')).toContainText('Fixture Codex account');
  await page.locator('[data-close="accounts-dialog"]').click();
  await footer.locator('#pushplus-settings').click();
  await expect(page.locator('#notification-common-save')).toBeEnabled();
  await expect(page.locator('[id^="notification-status-"]')).toHaveText(['未配置','未配置','未配置','未配置']);
  await page.locator('[data-close="notification-channels-dialog"]').click();
 }
 await page.evaluate(()=>document.documentElement.classList.remove('bridge-mobile'));
 await page.locator('#sidebar .list-more').click();
 const settings=page.locator('#appearance-dialog');
 await expect(settings.locator('#appearance-pushplus')).toBeVisible();
 await settings.locator('.settings-action-row button[aria-label="第三方通知"]').click();
 await expect(page.locator('#notification-channels-dialog')).toBeVisible();
 await page.locator('[data-close="notification-channels-dialog"]').click();
 await home.click();
 await expect(page).toHaveURL(baseURL+'/');
 await expect(page.locator('#gateways a[href]')).toHaveCount(2);
 expect(panelErrors).toEqual([]);
});

test('account login, live desktop assets, previews, computer storage and logout',async({page,context,baseURL},testInfo)=>{
 await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
 const errors=[],bad=[];page.on('pageerror',error=>errors.push(error.message));page.on('response',r=>{if(r.status()>=400&&!r.url().endsWith('/favicon.ico'))bad.push([r.status(),r.url()]);});
 const pending=new Set();page.on('request',request=>pending.add(request));for(const event of ['requestfinished','requestfailed'])page.on(event,request=>pending.delete(request));
 await login(page);
 const links=await page.locator('#gateways a').evaluateAll(nodes=>nodes.map(n=>n.getAttribute('href')));
 await page.goto(links[0]);await expect(page.locator('#app')).toBeVisible({timeout:40000});await expect(page.locator('#bootstrap-status')).toBeHidden();
 if(process.env.CMB_CLOUD_WEB_TLS==='1')expect(await page.evaluate(()=>performance.getEntriesByType('navigation')[0].nextHopProtocol)).toBe('h2');
 expect(await page.evaluate(()=>window.BridgeCloudWeb)).toBe(true);
 const scope=await page.evaluate(()=>{localStorage.setItem('fixture-draft','first computer');return {base:BridgeRelayBase,keys:Array.from({length:localStorage.length},(_,i)=>localStorage.key(i))};});
 expect(scope.base+'/').toBe(links[0]);expect(scope.keys).toContain('fixture-draft');
 await page.evaluate(async()=>{await BridgeFeatures.load('chat');await BridgeFeatures.load('math');await BridgeFeatures.load('files');await BridgeFeatures.load('terminal');});
 const diagram=await page.evaluate(async()=>{const rendered=await BridgeMermaidRenderer.render('graph TD; A-->B');return {width:rendered.width,url:rendered.url.slice(0,19)};});
 expect(diagram.width).toBeGreaterThan(0);
 await page.evaluate(()=>{const preview=BridgeHtmlPreview.create({text:'<h1>Cloud preview</h1>'});document.body.append(preview.element);});
 await expect(page.frameLocator('iframe[title="HTML 预览"]').locator('h1')).toHaveText('Cloud preview');
 expect(await page.evaluate(async()=>{const lib=await import(BridgeRelayBase+'/vendor/pdfjs/pdf.min.mjs');return !!lib.getDocument;})).toBe(true);
	 const same=await context.newPage();await same.goto(links[0]);await expect(same.locator('#app')).toBeVisible({timeout:40000});
	 await same.evaluate(()=>{window.fixtureEvents=[];window.addEventListener('storage',event=>fixtureEvents.push(event.key));});
	 await page.evaluate(()=>localStorage.setItem('fixture-sync','same computer'));
	 await expect.poll(()=>same.evaluate(()=>fixtureEvents.includes('fixture-sync'))).toBe(true);
 await page.goto(links[1]);await expect(page.locator('#app')).toBeVisible({timeout:40000});
 expect(await page.evaluate(()=>localStorage.getItem('fixture-draft'))).toBe(null);
 await page.evaluate(()=>localStorage.setItem('fixture-draft','second computer'));
	 await page.evaluate(()=>localStorage.setItem('fixture-cross','different computer'));
 await page.goto(links[0]);await expect(page.locator('#app')).toBeVisible({timeout:40000});
 expect(await page.evaluate(()=>localStorage.getItem('fixture-draft'))).toBe('first computer');
	 await page.evaluate(()=>localStorage.setItem('fixture-barrier','same computer'));
	 await expect.poll(()=>same.evaluate(()=>fixtureEvents.includes('fixture-barrier'))).toBe(true);
	 expect(await same.evaluate(()=>fixtureEvents.includes('fixture-cross'))).toBe(false);await same.close();
 await testInfo.attach('cloud-web',{body:await page.screenshot(),contentType:'image/png'});
 // Revocation cancels reads in flight. Finish the final list refresh before
 // checking the independent successful-logout path under injected latency.
 await expect.poll(()=>pending.size).toBe(0);
 await page.evaluate(async()=>{await api('/api/logout',{});showLogin();});await expect(page).toHaveURL(baseURL+'/');await expect(page.locator('#login')).toBeVisible();
 expect(errors).toEqual([]);expect(bad).toEqual([]);
});
