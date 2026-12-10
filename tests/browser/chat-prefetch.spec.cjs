'use strict';
const {test,expect}=require('@playwright/test');
const {spawn}=require('node:child_process'),{createInterface}=require('node:readline'),path=require('node:path');

for(const provider of ['codex','claude','deepseek','zcode','antigravity'])test(provider+' prefetches two turns through production HTTP and shows them before a delayed manual read',async({page,context})=>{
  const server=spawn('python3',['-B','tests/browser/session-transfer-http-fixture.py','--provider',provider],{cwd:path.resolve(__dirname,'../..')});
  const lines=createInterface({input:server.stdout});let release;
  try{
    const origin=await new Promise((resolve,reject)=>{lines.once('line',resolve);server.once('error',reject);});
    const gate=new Promise(resolve=>{release=resolve;});let hold=false,held=0;
    const pages=[];
    await context.route('**/*',async route=>{
      const url=new URL(route.request().url());
      if(url.origin!==origin)return route.abort();
      if(hold&&url.pathname.endsWith('/sync')&&url.searchParams.get('mode')==='recent'&&!url.searchParams.has('turnLimit')){held++;await gate;}
      return route.continue();
    });
    page.on('response',response=>{
      const url=new URL(response.url());
      if(url.pathname.endsWith('/sync')&&url.searchParams.get('turnLimit')==='2'&&
        (provider==='codex'?!url.pathname.includes('/desktop-sessions/'):url.pathname.includes('/'+provider+'/')))pages.push(response);
    });
    await page.goto(origin);await page.locator('#username').fill('fixture');await page.locator('#password').fill('session-transfer-test-only');await page.locator('#login-button').click();
    if(provider!=='codex'){
      await page.waitForFunction(provider=>typeof clientNavigation!=='undefined'&&clientNavigation.managementClients().some(row=>row.id===provider),provider);
      await page.evaluate(provider=>clientNavigation.choose(provider,{activate:false}),provider);
    }
    const codex=provider==='codex',entry=page.locator((codex?'#sessions':'.ds-list .sessions')+' .session').filter({hasText:'Transfer HTTP fixture'});
    await expect(entry).toBeVisible();await expect.poll(()=>pages.length).toBeGreaterThan(0);
    const wire=await pages[0].json();expect(pages[0].status()).toBe(200);
    expect(new Set(wire.rows.map(row=>row.turnId)).size).toBe(2);
    expect(wire.rows.filter(row=>row.role==='user').map(row=>row.text)).toEqual(['Question 88','Question 89']);
    expect(wire.rows.some(row=>(row.text||'').includes('Long detail marker'))).toBe(false);
    const id=await entry.getAttribute('data-id');
    await expect.poll(()=>page.evaluate(async({provider,id})=>{
      const cache=BridgeChatSyncCache,scope=cache.scope(provider,'local',id);await Promise.all(cache.pending.values());
      return (await cache.localPreview(scope))?.rows.some(row=>row.text==='Answer 89')||false;
    },{provider,id})).toBe(true);
    hold=true;await entry.click();
    const chat=page.locator(codex?'#messages':'.ds-conversation .ds-messages');
    await expect(chat).toContainText('Answer 89');
    // The cached preview can paint before Playwright observes the manual read.
    // Keep its response blocked until both independent events have occurred.
    await expect.poll(()=>held).toBeGreaterThan(0);
    await expect(chat).not.toContainText('Question 80');
    hold=false;release();await expect(chat).toContainText('Question 80');
    await expect(chat).toContainText('Answer 89');
  }finally{release?.();lines.close();server.kill();await new Promise(resolve=>{server.once('exit',resolve);if(server.exitCode!==null)resolve();});}
});
