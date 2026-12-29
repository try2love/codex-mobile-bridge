'use strict';
const {test: base,expect}=require('@playwright/test');
const {spawn}=require('node:child_process');
const {createInterface}=require('node:readline');
const path=require('node:path');

const root=path.resolve(__dirname,'../..');
const ready='CMB_TRANSFER_READY ';

// An explicit historical checkout still exercises that exact gateway.
// A Rust startup error must always fail the test.
function transferTest({provider='codex',legacy=false,watch=false,images=false,smallRecentBudget=false}={}){
  const rust=images||!(legacy&&process.env.CMB_LEGACY_GATEWAY_SOURCE);
  return base.extend({
    transfer:[async({page},use)=>{
      const env={...process.env};
      let command,args;
      if(rust){
        env.CMB_BROWSER_FIXTURE=provider==='codex'?'transfer':'transfer-'+provider;
        if(watch)env.CMB_BROWSER_FIXTURE='transfer-watch';
        if(images)env.CMB_BROWSER_FIXTURE='transfer-images';
        if(smallRecentBudget)env.CMB_TEST_SMALL_RECENT='1';
        command='cargo';
        args=['test','--locked','--quiet','-p','bridge-gateway','--lib','--',
          '--ignored','--exact','api::tests::transfer_browser::serve','--nocapture'];
      }else{
        command=process.platform==='win32'?'python':'python3';
        args=['-B','tests/browser/session-transfer-http-fixture.py','--provider',provider];
        if(legacy){
          args.push('--legacy');
          if(env.CMB_LEGACY_GATEWAY_SOURCE)env.CMB_FIXTURE_GATEWAY_SOURCE=env.CMB_LEGACY_GATEWAY_SOURCE;
        }
      }
      const server=spawn(command,args,{cwd:root,env,windowsHide:true});
      const lines=createInterface({input:server.stdout});
      let errors='';
      server.stderr.on('data',chunk=>{errors=(errors+chunk).slice(-4096);});
      server.stdin.on('error',()=>{});
      const exited=new Promise(resolve=>server.once('close',resolve));
      try{
        const fixture=await new Promise((resolve,reject)=>{
          server.once('error',reject);
          exited.then(code=>reject(Error('Transfer gateway exited before readiness ('+code+'). '+errors)));
          lines.on('line',line=>{
            if(rust&&!line.startsWith(ready))return;
            try{resolve(rust?JSON.parse(line.slice(ready.length)):{origin:line});}
            catch(error){reject(error);}
          });
        });
        expect(fixture.origin).toMatch(/^http:\/\/127\.0\.0\.1:[0-9]+$/);
        if(rust&&legacy){
          // Negotiate the original timeline while keeping the production
          // authentication, detail and image routes on the same gateway.
          await page.route(fixture.origin+'/api/auth',async route=>{
            const response=await route.fetch({maxRedirects:0});
            const auth=await response.json();
            delete auth.sessionSync;
            await route.fulfill({response,json:auth});
          });
        }
        await use(fixture);
      }finally{
        lines.close();
        if(rust){
          server.stdin.end();
          expect(await exited,errors).toBe(0);
        }else{
          server.kill('SIGINT');
          await exited;
        }
      }
    },{timeout:300000}],
  });
}

module.exports={test:transferTest(),transferTest,expect};
