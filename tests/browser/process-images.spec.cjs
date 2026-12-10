'use strict';
const {test,expect}=require('@playwright/test');
const {spawn}=require('node:child_process');
const {createInterface}=require('node:readline');
const path=require('node:path');

for(const legacy of [false,true])test(`${legacy?'timeline':'sync'} process detail images obey screenshot settings and survive cached repaint`,async({page,context},info)=>{
  const root=path.resolve(__dirname,'../..');
  const server=spawn(process.platform==='win32'?'python':'python3',['-B','tests/browser/process-images-http-fixture.py',...(legacy?['--legacy']:[])],{cwd:root});
  const lines=createInterface({input:server.stdout});
  try{
    const origin=await new Promise((resolve,reject)=>{lines.once('line',resolve);server.once('error',reject);server.once('exit',code=>reject(Error('Fixture exited '+code)));});
    await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    await page.addInitScript(()=>localStorage.setItem('bridge-appearance',JSON.stringify({showToolImages:false})));
    const imageReads=[],details=[],processDetailKeys=new Set();
    const processDetail=url=>{
      const key=url.searchParams.get('key')||'';
      return (legacy?url.pathname.endsWith('/detail'):url.searchParams.get('mode')==='body')&&
        processDetailKeys.has(legacy?key.slice(key.indexOf('.')+1):key);
    };
    page.on('request',request=>{if(new URL(request.url()).pathname.includes('/desktop-images/'))imageReads.push(request.url());});
    page.on('response',response=>{
      const url=new URL(response.url());
      if(processDetail(url))details.push(response);
    });
    await page.goto(origin);await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');await page.locator('#login-button').click();
    const selected=page.locator('#sessions .session').filter({hasText:'Transfer HTTP fixture'});
    const initialized=legacy?page.waitForResponse(response=>new URL(response.url()).pathname.endsWith('/changes')):null;
    await selected.click();await expect(page.locator('#messages')).toContainText('Answer 89');
    if(initialized){
      // The legacy first watch can replace the seeded saved-history epoch.
      // Begin interaction only after that initial authoritative reset applies.
      const revision=await (await initialized).json();
      await expect.poll(()=>page.evaluate(()=>chatTimeline.sequence)).toBeGreaterThanOrEqual(revision.sequence);
    }
    const uploaded=page.locator('.message.user .timeline-attachments img');
    await expect(uploaded).toHaveCount(1);await expect.poll(()=>uploaded.evaluate(image=>image.complete&&image.naturalWidth>0)).toBe(true);
    const baseline=imageReads.length;
    const completion=page.locator('#messages').getByRole('button',{name:'已完成',exact:true}).last();
    if(await completion.getAttribute('aria-expanded')!=='true')await completion.click();
    const native=page.locator('.timeline-row').filter({has:page.locator('summary').filter({hasText:'图片预览'})});
    const tool=page.locator('.timeline-row').filter({has:page.locator('summary').filter({hasText:'fixture_screenshot'})});
    const nativeKey=await native.getAttribute('data-key');
    for(const row of [native,tool]){
      const key=await row.getAttribute('data-key');
      processDetailKeys.add(await page.evaluate(key=>chatTimeline.sync?chatTimeline.rows.get(key).row.detailCursor:key,key));
    }
    async function openGroups(){
      if(!await page.evaluate(()=>chatTimeline.compact))return;
      const toggle=page.locator('#messages .chat-process-group').filter({has:native}).locator('.chat-process-group-toggle');
      await expect(toggle).toBeVisible();
      if(await toggle.getAttribute('aria-expanded')!=='true')await toggle.click();
    }
    await openGroups();
    let releaseBody,bodyReady,held=false;
    const bodyGate=new Promise(resolve=>releaseBody=resolve),bodyStarted=new Promise(resolve=>bodyReady=resolve);
    await page.route(processDetail,async route=>{
      if(held)return route.continue();
      held=true;
      const response=await route.fetch();bodyReady();await bodyGate;await route.fulfill({response});
    });
    try{
      await native.locator(':scope > summary, :scope > .activity > summary').click();await bodyStarted;
      await completion.click();releaseBody();
      await expect.poll(()=>page.evaluate(key=>chatTimeline.details.has(key),nativeKey)).toBe(true);
      await expect(native).not.toBeVisible();
      await completion.click();await openGroups();
      await tool.locator(':scope > summary, :scope > .activity > summary').click();
    }finally{
      releaseBody();
    }
    await expect.poll(()=>details.length).toBe(2);
    const bodies=await Promise.all(details.map(response=>response.json()));
    expect(bodies.map(body=>body.attachments?.[0]?.type).sort()).toEqual(['localImage','toolImage']);
    for(const body of bodies){
      expect(body.attachments[0].desktopId).toMatch(/^[a-f0-9]{64}$/);
      expect(body.attachments[0]).not.toHaveProperty('data');expect(body.attachments[0]).not.toHaveProperty('path');
      expect(JSON.stringify(body)).not.toContain('iVBORw0KGgo');
      const unrelated=await context.request.get(origin+'/api/sessions/22345678-1234-4234-9234-123456789012/desktop-images/'+body.attachments[0].desktopId+'?host=local');
      expect(unrelated.status()).toBe(404);
    }
    const processImages=page.locator('.timeline-row.activity img,.timeline-row.tool-images img');
    await expect(processImages).toHaveCount(0);expect(imageReads.length).toBe(baseline);
    async function screenshots(enabled){
      await page.evaluate(()=>document.getElementById('appearance-dialog').showModal());
      await page.locator('#appearance-tool-images').setChecked(enabled);
      await page.locator('[data-close="appearance-dialog"]').first().click();
    }
    await screenshots(true);
    for(const row of [native,tool]){
      await expect(row.locator('img')).toHaveCount(1);
      await row.locator('img').evaluate(image=>image.scrollIntoView({block:'nearest'}));
      await expect.poll(()=>row.locator('img').evaluate(image=>image.complete&&image.naturalWidth>0)).toBe(true);
      expect(await row.evaluate(node=>(node.matches('details')?node:node.querySelector('details')).open)).toBe(true);
    }
    expect(details.length).toBe(2);
    await tool.locator('[data-image-preview]').filter({has:page.locator('img')}).click();
    await expect(page.locator('#image-preview-dialog')).toBeVisible();
    await page.evaluate(()=>document.getElementById('image-preview-dialog').close());
    await screenshots(false);await expect(processImages).toHaveCount(0);await expect(uploaded).toHaveCount(1);
    const before=imageReads.length;
    for(const row of [native,tool]){await row.locator(':scope > summary, :scope > .activity > summary').click();await row.locator(':scope > summary, :scope > .activity > summary').click();}
    await expect(processImages).toHaveCount(0);expect(imageReads.length).toBe(before);expect(details.length).toBe(2);
    await screenshots(true);await expect(processImages).toHaveCount(2);
    if(await page.locator('#back').isVisible())await page.locator('#back').click();
    await page.locator('#sessions .session').filter({hasText:'Other transfer fixture'}).click();
    await expect(page.locator('#messages')).toContainText('Other session answer');
    await expect(page.locator('#messages img')).toHaveCount(0);
    if(await page.locator('#back').isVisible())await page.locator('#back').click();
    let releaseRecent;
    const recentGate=new Promise(resolve=>releaseRecent=resolve);
    await page.route(url=>(legacy?url.pathname.endsWith('/timeline'):url.searchParams.get('mode')==='recent')&&url.pathname.includes('/12345678-1234-4234-9234-123456789012/'),async route=>{
      const response=await route.fetch();await recentGate;await route.fulfill({response});
    });
    try{
      await selected.click();await expect(page.locator('#messages')).toContainText('Answer 89');
      expect(await page.evaluate(()=>chatTimeline.cached)).toBe(true);
      const cachedCompletion=page.locator('#messages').getByRole('button',{name:'已完成',exact:true}).last();
      if(await cachedCompletion.getAttribute('aria-expanded')!=='true')await cachedCompletion.click();
    }finally{releaseRecent();}
    await expect.poll(()=>page.evaluate(()=>chatTimeline.cached)).toBe(false);
    await expect(completion).toHaveAttribute('aria-expanded','true');
    await openGroups();
    for(const row of [native,tool]){
      await expect(row).toHaveCount(1);
      if(!await row.evaluate(node=>(node.matches('details')?node:node.querySelector('details')).open))await row.locator(':scope > summary, :scope > .activity > summary').click();
      await expect(row.locator('img')).toHaveCount(1);
      await row.locator('img').evaluate(image=>image.scrollIntoView({block:'nearest'}));
      await expect.poll(()=>row.locator('img').evaluate(image=>image.complete&&image.naturalWidth>0)).toBe(true);
    }
    await screenshots(false);await expect(processImages).toHaveCount(0);await expect(uploaded).toHaveCount(1);
    await screenshots(true);await expect(processImages).toHaveCount(2);
    await info.attach('process-image-contract',{contentType:'application/json',body:JSON.stringify({legacy,detailTypes:bodies.map(body=>body.attachments[0].type),initialImageReads:baseline,detailReads:details.length,imageReads:imageReads.length})});
    await native.evaluate(node=>node.scrollIntoView({block:'start'}));
    await page.screenshot({path:info.outputPath('process-previews.png')});
  }finally{lines.close();server.kill('SIGINT');if(server.exitCode===null&&server.signalCode===null)await new Promise(resolve=>server.once('exit',resolve));}
});
