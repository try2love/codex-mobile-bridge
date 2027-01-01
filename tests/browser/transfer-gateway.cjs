'use strict';
const {test: base,expect}=require('@playwright/test');
const {spawn}=require('node:child_process');
const {createInterface}=require('node:readline');
const path=require('node:path');

const root=path.resolve(__dirname,'../..');
const ready='CMB_TRANSFER_READY ';

function transferTest({provider='codex',legacy=false,watch=false,images=false,review=false,smallRecentBudget=false,terminalSsh=false}={}){
  return base.extend({
    transfer:[async({page},use)=>{
      const env={...process.env};
      let command,args;
      env.CMB_BROWSER_FIXTURE=provider==='codex'?'transfer':'transfer-'+provider;
      if(watch)env.CMB_BROWSER_FIXTURE='transfer-watch';
      if(images)env.CMB_BROWSER_FIXTURE='transfer-images';
      if(review && provider==='codex')env.CMB_BROWSER_FIXTURE='transfer-review';
      if(review==='edits'||review==='context')env.CMB_TEST_RECORDED_EDITS=review;
      if(smallRecentBudget)env.CMB_TEST_SMALL_RECENT='1';
      command='cargo';
      args=['test','--locked','--quiet','-p','bridge-gateway','--lib','--',
        '--ignored','--exact','api::tests::transfer_browser::serve','--nocapture'];
      if(terminalSsh){
        env.CMB_SSH_TERMINAL_BROWSER='1';
        args[args.indexOf('api::tests::transfer_browser::serve')]='api::tests::remote_terminal::serve';
        if(process.platform==='win32'){
          const source=root.replace(/^([a-z]):/i,(_,drive)=>'/mnt/'+drive.toLowerCase()).replaceAll('\\','/');
          command='wsl.exe';
          args=['-d',env.CMB_TEST_WSL_DISTRIBUTION||'Debian','--','env','CMB_SSH_TERMINAL_BROWSER=1',
            'bash',source+'/scripts/cargo-linux.sh',...args];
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
            if(!line.startsWith(ready))return;
            try{resolve(JSON.parse(line.slice(ready.length)));}
            catch(error){reject(error);}
          });
        });
        expect(fixture.origin).toMatch(/^http:\/\/127\.0\.0\.1:[0-9]+$/);
        if(legacy){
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
        server.stdin.end();
        expect(await exited,errors).toBe(0);
      }
    },{timeout:300000}],
  });
}

module.exports={test:transferTest(),transferTest,expect};
