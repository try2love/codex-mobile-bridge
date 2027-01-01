'use strict';
const {test,expect}=require('@playwright/test');

async function login(page){
 await page.goto('/');await expect(page.locator('#login')).toBeVisible();
 await page.locator('#account').fill('web-fixture');await page.locator('#password').fill('test-only-password-123');await page.getByRole('button',{name:'登录',exact:true}).click();
 await expect(page.locator('#gateways a[href]')).toHaveCount(2);
}

test('authenticated install manifest follows the selected computer and theme',async({page,context,browserName})=>{
 await login(page);
 const links=await page.locator('#gateways a').evaluateAll(nodes=>nodes.map(n=>n.getAttribute('href')));
 const cdp=browserName==='chromium'?await context.newCDPSession(page):null;
 for(const computer of links){
  await page.goto(computer);await expect(page.locator('#app')).toBeVisible({timeout:40000});
  const link=page.locator('link[rel="manifest"]');
  await expect(link).toHaveAttribute('crossorigin','use-credentials');
  for(const theme of ['light','dark']){
   const response=page.waitForResponse(r=>new URL(r.url()).pathname===computer+`manifest${theme==='dark'?'-dark':''}.webmanifest`);
   await link.evaluate((node,theme)=>{node.href=node.getAttribute(`data-icon-${theme}`);},theme);
   if(cdp){
    const result=await cdp.send('Page.getAppManifest');
    expect(result.errors).toEqual([]);
    const manifest=JSON.parse(result.data);
    for(const key of ['id','scope','start_url'])expect(manifest[key]).toBe(computer);
    for(const icon of manifest.icons)expect(icon.src.startsWith(computer)).toBe(true);
   }else{
    // WebKit does not expose the browser installation fetch via CDP. Exercise
    // the same credential mode and scoped manifest resource over HTTP.
    await link.evaluate(async node=>{await fetch(node.href,{credentials:'include'});});
   }
   expect((await response).status()).toBe(200);
  }
 }
 if(cdp)await cdp.detach();
 await context.clearCookies();
 expect((await page.request.get(links[0]+'manifest.webmanifest')).status()).toBe(401);
});

test('account Web footer opens management panels and returns to the computer directory',async({page,context,baseURL})=>{
 await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
 const panelResponses=[];page.on('response',response=>{
  const path=new URL(response.url()).pathname;
  if(/\/api\/(?:accounts|cli-access|notifications)(?:\/|$)/.test(path))panelResponses.push({status:response.status(),url:response.url(),method:response.request().method(),body:response.status()>=400?response.json().catch(error=>({readError:error.message})):Promise.resolve(null)});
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
 await expect(page.locator('#notification-common-save')).toBeEnabled();
 await expect(page.locator('[id^="notification-status-"]')).toHaveText(['未配置','未配置','未配置','未配置']);
 await page.locator('[data-close="notification-channels-dialog"]').click();
 // Keep the document alive until capacity-limited reads have recovered;
 // leaving the computer aborts its pending requests by design.
 await expect.poll(()=>panelResponses.filter((response,index)=>response.status>=400&&
  !panelResponses.slice(index+1).some(next=>next.url===response.url&&next.status===200))
  .map(response=>({status:response.status,url:response.url}))).toEqual([]);
 await Promise.all(panelResponses.map(response=>response.body));
 await home.click();
 await expect(page).toHaveURL(baseURL+'/');
 await expect(page.locator('#gateways a[href]')).toHaveCount(2);
 for(const [index,response] of panelResponses.entries()){
  if(response.status<400)continue;
  expect(response.status).toBe(429);expect(response.method).toBe('GET');
  expect((await response.body).code).toBe('web_capacity');
  expect(panelResponses.slice(index+1).some(next=>next.url===response.url&&next.status===200)).toBe(true);
 }
});

// Both tabs share the account's stream budget. Track each document from before its
// first navigation so that the other tab's startup cannot race a computer switch.
function observeDocument(page){
 const pending=new Set(), eventStreams=new Set(), completedReads=new Set(), requestMeta=new WeakMap();
 let documentGeneration=0,lastReadActivity=0;
 // Aborted requests from a destroyed document may never emit a final event.
 page.on('framenavigated',frame=>{
  if(frame!==page.mainFrame())return;
  documentGeneration++;lastReadActivity=Date.now();pending.clear();eventStreams.clear();completedReads.clear();
 });
 page.on('response',response=>{const meta=requestMeta.get(response.request());if(meta)meta.status=response.status();});
 page.on('request',request=>{
  const path=new URL(request.url()).pathname;
  requestMeta.set(request,{documentGeneration});
  if(/\/api\/(?:updates|(?:cloud\/)?events)$/.test(path))eventStreams.add(request);
  else{pending.add(request);lastReadActivity=Date.now();}
 });
 for(const event of ['requestfinished','requestfailed'])page.on(event,request=>{
  if(pending.delete(request))lastReadActivity=Date.now();
  eventStreams.delete(request);
  const meta=requestMeta.get(request);
  if(event==='requestfinished'&&meta?.documentGeneration===documentGeneration&&meta.status===200&&request.method()==='GET')
   completedReads.add(new URL(request.url()).pathname);
 });
 async function waitForDocument(){
  const root=new URL(page.url()).pathname;
  const required=['sessions','clients','display-preferences'].map(name=>root+'api/'+name);
  await expect.poll(()=>({
   missing:required.filter(path=>!completedReads.has(path)),
   pending:Array.from(pending,request=>({method:request.method(),path:new URL(request.url()).pathname})),
   streaming:eventStreams.size>0,
   settled:Date.now()-lastReadActivity>=400,
  }),{timeout:40000}).toEqual({missing:[],pending:[],streaming:true,settled:true});
 }
 return {pending,waitForDocument};
}

test('account login, live desktop assets, previews, computer storage and logout',async({page,context,baseURL},testInfo)=>{
 await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
 const errors=[],bad=[],revokedReads=new Set();let signingOut=false,departingEvents=[];
 const {pending,waitForDocument}=observeDocument(page);
 async function navigate(url){
  await Promise.all([waitForDocument(),otherTab.waitForDocument()]);
  const previous=new URL(page.url());
  departingEvents=previous.pathname.startsWith('/d/')?['api/cloud/events','api/updates'].map(path=>previous.pathname+path):[];
  try{await page.goto(url);}finally{departingEvents=[];}
 }
 page.on('pageerror',error=>{
  if(signingOut&&/\/api\/(?:cloud\/events|updates)/.test(error.message)&&error.message.includes('access control checks'))return;
  // WebKit reports the old document's aborted fetch as a pageError while a
  // different computer is loading. Restrict this allowance to that exact URL
  // and the navigation window; active-document stream errors remain failures.
  if(departingEvents.some(path=>error.message.endsWith(path+' due to access control checks.')))return;
  errors.push(error.message);
 });
 page.on('response',r=>{
  const path=new URL(r.url()).pathname;
  if(signingOut&&[401,502].includes(r.status())&&/\/api\/(?:cloud\/events|updates)$/.test(path))return;
  if(signingOut&&revokedReads.has(r.request())&&[401,502].includes(r.status())&&/\/api\/(?:auth|display-preferences)$/.test(path))return;
  if(r.status()>=400&&path!='/favicon.ico'){const item={status:r.status(),path,document:new URL(page.url()).pathname,departing:departingEvents.slice(),signingOut};bad.push(item);r.text().then(body=>{item.body=body;},error=>{item.readError=error.message;});}
 });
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
 await waitForDocument();
 const same=await context.newPage();
 const otherTab=observeDocument(same);
 await same.goto(links[0]);await expect(same.locator('#app')).toBeVisible({timeout:40000});
	 await same.evaluate(()=>{window.fixtureEvents=[];window.addEventListener('storage',event=>fixtureEvents.push(event.key));});
	 await page.evaluate(()=>localStorage.setItem('fixture-sync','same computer'));
	 await expect.poll(()=>same.evaluate(()=>fixtureEvents.includes('fixture-sync'))).toBe(true);
 await navigate(links[1]);await expect(page.locator('#app')).toBeVisible({timeout:40000});
 expect(await page.evaluate(()=>localStorage.getItem('fixture-draft'))).toBe(null);
 await page.evaluate(()=>localStorage.setItem('fixture-draft','second computer'));
	 await page.evaluate(()=>localStorage.setItem('fixture-cross','different computer'));
 await navigate(links[0]);await expect(page.locator('#app')).toBeVisible({timeout:40000});
 expect(await page.evaluate(()=>localStorage.getItem('fixture-draft'))).toBe('first computer');
	 await page.evaluate(()=>localStorage.setItem('fixture-barrier','same computer'));
	 await expect.poll(()=>same.evaluate(()=>fixtureEvents.includes('fixture-barrier'))).toBe(true);
	 expect(await same.evaluate(()=>fixtureEvents.includes('fixture-cross'))).toBe(false);
 await waitForDocument();
 await same.close();
 await testInfo.attach('cloud-web',{body:await page.screenshot(),contentType:'image/png'});
 // Closing the other tab can trigger a focus refresh while the update stream
 // reconnects. Check the final document in one sample, including the reads
 // scheduled after subscription changes. Keep every unexpected response fatal.
 await waitForDocument();
 const logout=page.waitForResponse(response=>new URL(response.url()).pathname.endsWith('/api/logout'));
 // A periodic read can begin after the idle check; revocation may reject only
 // those already pending GETs, never a new post-logout request or active error.
 for(const request of pending)if(request.method()==='GET')revokedReads.add(request);
 signingOut=true;
 await page.evaluate(()=>document.getElementById('logout').click());
 expect((await logout).status()).toBe(200);
 await expect(page).toHaveURL(baseURL+'/');await expect(page.locator('#login')).toBeVisible();
 const revoked=await context.request.get(links[0]+'api/clients',{maxRedirects:0});
 expect(revoked.status()).toBe(401);
 expect(errors).toEqual([]);expect(bad).toEqual([]);
});
