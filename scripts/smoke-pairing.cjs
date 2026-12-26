// End-to-end QR rendering + phone browser login using synthetic, isolated data.
'use strict';
const {app,BrowserWindow}=require('electron');
const fs=require('node:fs'),path=require('node:path'),net=require('node:net'),assert=require('node:assert/strict');
const {runWorker,workerFor}=require('../desktop/shared/controller.cjs');
const {trustTestListener}=require('./smoke-phone.cjs');
const {PNG}=require('pngjs'),decode=require('jsqr');
const root=path.resolve(__dirname,'..');
fs.mkdirSync(path.join(root,'.tmp'),{recursive:true});
const data=fs.mkdtempSync(path.join(root,'.tmp','pairing-browser-'));
process.env.CMB_DATA_DIR=data;
app.setPath('userData',path.join(data,'browser'));
const workerConfig=process.env.CMB_TEST_RUNTIME?{executable:process.env.CMB_TEST_RUNTIME,dataDir:data}:workerFor({root,dataDir:data,packaged:false});
const worker=(action,payload)=>runWorker(workerConfig,action,payload);
async function freePort(){const server=net.createServer();await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));const port=server.address().port;await new Promise(resolve=>server.close(resolve));return port;}
async function until(fn,label){for(let i=0;i<60;i++){if(await fn())return;await new Promise(resolve=>setTimeout(resolve,200));}throw Error('Timed out: '+label);}
function decodeImage(dataUrl){const image=PNG.sync.read(Buffer.from(dataUrl.split(',')[1],'base64'));return decode(new Uint8ClampedArray(image.data),image.width,image.height).data;}
function report(error){console.error(String(error.stack||error).replace(/#pair=[A-Za-z0-9_-]+/g,'#pair=[redacted]'));}
app.on('window-all-closed',()=>{}); // Wait for gateway cleanup and the explicit test exit code.
app.whenReady().then(async()=>{
  let desktop,phone,nativePhone,started=false,exitCode=0;
  try{
    const value=await worker('snapshot');
    value.preferences={...value.preferences,port:await freePort(),lan:true,tunnel:false,connections:[],autoStart:false,codexHome:data,ipcPath:path.join(data,'unavailable.sock')};
    value.auth.password='isolated-qr-test-password';await worker('save',value);
    await worker('start');started=true;await until(async()=>(await worker('snapshot')).runtime.running,'gateway');
    desktop=new BrowserWindow({show:false,width:900,height:1000,webPreferences:{preload:path.join(__dirname,'smoke-pairing-preload.cjs'),contextIsolation:true,nodeIntegration:false,sandbox:false}});
    const evaluate=code=>desktop.webContents.executeJavaScript(code);
    await desktop.loadFile(path.join(root,'desktop/index.html'));
    await until(()=>evaluate('Boolean(snapshot?.runtime.running&&document.querySelector("[data-panel=overview] .qr-pill-btn:not(:disabled)"))'),'overview address entries');
    assert.equal(await evaluate('document.getElementById("network-pairing").open'),false);
    const startupError=await evaluate('document.querySelector("#toast.is-error:not([hidden]) #toast-message")?.textContent ?? null');
    assert.equal(startupError,null,'No startup error');
    const activeGrant=()=>evaluate('networkPairing?.grant ? {image:networkPairing.image.src,id:networkPairing.grant.id} : null');
    await evaluate('document.querySelector("[data-panel=overview] .qr-pill-btn:not(:disabled)").click()');
    await until(activeGrant,'overview QR image');
    const grant=await activeGrant(),url=decodeImage(grant.image);
    assert.ok(url.includes('/#pair='));assert.ok(!url.includes('password'));
    // Snapshot polling and language changes preserve the open dialog and its grant.
    await evaluate('refresh()');
    assert.equal(await evaluate('document.getElementById("network-pairing").open'),true);
    assert.equal((await activeGrant()).id,grant.id);
    await evaluate('applyLanguage("en")');
    assert.equal(await evaluate('document.getElementById("network-pairing-title").textContent'),'Scan to connect');
    assert.equal((await activeGrant()).id,grant.id);
    assert.equal(await evaluate('document.documentElement.scrollWidth>innerWidth'),false);
    await evaluate('document.querySelector("#network-pairing [data-network-close]").click()');
    await until(async()=>(await worker('pairing',{action:'status',id:grant.id})).state==='expired','overview close revocation');
    await evaluate('tab("network"); document.querySelector("#lan-address [aria-controls=network-pairing]").click()');
    await until(activeGrant,'network QR image');
    const beforeRefresh=await activeGrant();
    await evaluate('networkPairing.refresh.click()');
    await until(async()=>{const value=await activeGrant();return value&&value.id!==beforeRefresh.id;},'QR refresh');
    assert.equal((await worker('pairing',{action:'status',id:beforeRefresh.id})).state,'expired');
    const current=await activeGrant();
    const currentUrl=decodeImage(current.image);
    const expandedImage=(await desktop.capturePage()).toPNG();
    phone=new BrowserWindow({show:false,width:390,height:844,webPreferences:{partition:'pairing-'+Date.now(),contextIsolation:true,nodeIntegration:false,sandbox:true}});
    trustTestListener(phone.webContents.session,data,currentUrl);
    let leaked=false;
    phone.webContents.session.webRequest.onBeforeRequest((details,callback)=>{if(new URL(details.url).search.includes('pair='))leaked=true;callback({});});
    await phone.loadURL(currentUrl);
    const mobile=code=>phone.webContents.executeJavaScript(code);
    await until(()=>mobile('document.getElementById("login").hidden&&!document.getElementById("app").hidden&&Boolean(csrf)'),'automatic phone login');
    assert.equal(await mobile('location.hash'),'');
    assert.equal(await mobile('fetch("/api/auth").then(r=>r.json()).then(v=>v.authenticated)'),true);
    assert.equal(await mobile('document.documentElement.scrollWidth>innerWidth'),false);
    assert.equal(leaked,false,'Bearer token must not appear in URL query parameters');
    assert.equal((await worker('pairing',{action:'status',id:current.id})).state,'used');
    await mobile('document.getElementById("logout").click()');
    await until(()=>mobile('!document.getElementById("login").hidden'),'logout');
    await phone.loadURL(currentUrl);
    await until(()=>mobile('Boolean(document.getElementById("login-error").textContent)'),'replay rejected');
    assert.equal(await mobile('document.getElementById("login").hidden&&!document.getElementById("app").hidden&&Boolean(csrf)'),false);
    await mobile('document.getElementById("username").value="admin";document.getElementById("password").value="isolated-qr-test-password";document.getElementById("login-form").requestSubmit()');
    await until(()=>mobile('document.getElementById("login").hidden&&!document.getElementById("app").hidden&&Boolean(csrf)'),'password login fallback');
    // Dismissing cancels a fresh, unused code and removes the image.
    await evaluate('networkPairing.refresh.click()');
    await until(async()=>{const value=await activeGrant();return value&&value.id!==current.id;},'fresh code');
    const dismissedId=(await activeGrant()).id;
    await evaluate('document.querySelector("#network-pairing [data-network-close]").click()');
    await until(async()=>(await worker('pairing',{action:'status',id:dismissedId})).state==='expired','dialog revocation');
    assert.equal(await evaluate('document.querySelector("#network-pairing img[src]")'),null);
    // The native shells use a persistent WebView store and this UA suffix.
    // Exercise their gateway contract without a real phone or account.
    for(const platform of ['Android','iOS']){
      const partition='persist:pairing-native-'+platform;
      const openNative=()=>{
        const view=new BrowserWindow({show:false,width:390,height:844,webPreferences:{partition,contextIsolation:true,nodeIntegration:false,sandbox:true}});
        trustTestListener(view.webContents.session,data,currentUrl);
        view.webContents.setUserAgent('Mozilla/5.0 BridgeMobile/0.1-'+platform);return view;
      };
      const entry=(await worker('snapshot')).urls.find(url=>new URL(url).hostname===new URL(currentUrl).hostname);
      const fresh=await worker('pairing',{action:'create',url:entry});
      nativePhone=openNative();await nativePhone.loadURL(fresh.url);
      const native=code=>nativePhone.webContents.executeJavaScript(code);
      await until(()=>native('document.getElementById("login").hidden&&!document.getElementById("app").hidden&&Boolean(csrf)'),platform+' QR sign-in');
      const auth=await native('fetch("/api/auth").then(r=>r.json())');
      assert.equal(auth.trustedDevice,true);
      const store=nativePhone.webContents.session.cookies;
      const cookie=(await store.get({url:entry,name:auth.cookieName}))[0];
      assert.ok(cookie.httpOnly&&!cookie.session&&cookie.expirationDate>Date.now()/1000+399*86400);
      await store.flushStore();nativePhone.destroy();nativePhone=null;
      await worker('stop');await worker('start');await until(async()=>(await worker('snapshot')).runtime.running,'restarted gateway');
      nativePhone=openNative();await nativePhone.loadURL(entry);
      await until(()=>native('document.getElementById("login").hidden&&!document.getElementById("app").hidden&&Boolean(csrf)'),platform+' retained binding');
      // An old/used QR cannot log an already bound device out.
      await nativePhone.loadURL(fresh.url);
      await until(()=>native('document.getElementById("login").hidden&&!document.getElementById("app").hidden&&Boolean(csrf)'),platform+' expired QR retains binding');
      const device=(await worker('devices',{action:'list'})).sessions.find(row=>row.userAgent.endsWith('-'+platform));
      assert.ok(device.trustedDevice&&device.expires===0);
      await worker('devices',{action:'revoke',id:device.id});
      await nativePhone.loadURL(entry);
      await until(()=>native('!document.getElementById("login").hidden'),platform+' revoked binding');
      nativePhone.destroy();nativePhone=null;
    }
    // Save screenshots only after the depicted synthetic grant was consumed/revoked.
    fs.writeFileSync(path.join(data,'desktop-expanded.png'),expandedImage);
    fs.writeFileSync(path.join(data,'desktop-collapsed.png'),(await desktop.capturePage()).toPNG());
    fs.writeFileSync(path.join(data,'phone-signed-in.png'),(await phone.capturePage()).toPNG());
    console.log(JSON.stringify({ok:true,data,checks:['QR PNG decode','Overview opens the shared dialog','polling and locale preserve open grant','refresh revokes previous QR','automatic phone login','fragment removed; no token in query parameters','one-time replay rejected','password fallback','dialog dismissal revokes its grant','Android+iOS native UA select durable binding','persistent cookie and gateway restart retain binding','used QR retains existing binding','desktop revocation enforced','no overflow at 390px']}));
  }catch(error){report(error);exitCode=1;}
  finally{desktop?.destroy();phone?.destroy();nativePhone?.destroy();if(started)try{await worker('stop');}catch(error){report(error);exitCode=1;}process.exitCode=exitCode;app.exit(exitCode);}
});
