'use strict';
const {test,expect}=require('@playwright/test');
const {readFileSync}=require('node:fs');
const path=require('node:path');
const root=path.resolve(__dirname,'../..');
const chinese=/[\u4e00-\u9fff]/;
const now=Date.parse('2030-05-01T00:00:00Z');
const {pairingImage}=require('../../desktop/features/connections/qr.cjs');
const {withWebAddressQR}=require('../../desktop/features/connections/cloud.cjs');
const sponsorImage=()=>pairingImage({url:'https://fixture.example.test/purchase'});
const addressRow=readFileSync(path.join(root,'desktop/index.html'),'utf8')
  .match(/<template id="overview-address-row">[\s\S]+?<\/template>/)[0];

test.beforeEach(async({page,context,baseURL,request})=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  expect(await (await request.get('/__fixture_health')).json()).toEqual({fixture:'cmb-browser-regression'});
  await page.goto('/__fixture_health');
  await page.setContent('<!doctype html><html><head></head><body><form id="desktop-settings"><section data-panel="overview" hidden><div id="cloud-addresses" hidden></div><div id="addresses">Direct address fixture</div></section><section class="network-page" data-panel="network"></section></form>'+addressRow+'</body></html>');
  await page.evaluate(now=>{
    window.cloudNow=now;Date.now=()=>window.cloudNow;
    const timers=new Map();let serial=0;
    window.setTimeout=(fn,delay)=>{const id=++serial;timers.set(id,{fn,due:window.cloudNow+delay});return id;};
    window.clearTimeout=id=>timers.delete(id);
    window.cloudTick=async()=>{for(const [id,timer] of timers)if(timer.due<=window.cloudNow){timers.delete(id);await timer.fn();}};
    window.cloudCalls=[];window.cloudAllCalls=[];window.openedTargets=[];window.recordDirectoryCalls=false;window.cloudErrors={};window.cloudPendingAction='';
    window.cloudStatus={configured:true,enabled:true,origin:'https://relay.example.test',account_id:'account-original',login:'original-user',gateway_id:'gateway-original',entitlement:{required:true,active:true,expires_at:'2030-05-02T03:04:05Z',server_time:new Date(now).toISOString()},entitlement_error:'',runtime:{state:'connected'},bindings:[{binding_id:'pinned-original',mobile_public_key:'control-original',preview_public_key:'preview-original',device_name:'Verified phone',trusted:true,allowed:true,remote_status:'active',remote_revision:1,generation:0,safety_code:'12345678 ABCDEF90 12345678 ABCDEF90 12345678 ABCDEF90 12345678 ABCDEF90'}]};
    window.cloudStatus.web_access={allowed:false,revision:0,error:''};
    window.cloudOriginalAccount=JSON.parse(JSON.stringify(window.cloudStatus));
    window.cloudResponses={
      capabilities:{mode:'hosted',email_verification_methods:['code'],registration_flow:'email_code_password'},
      'signup-code':{accepted:true,verification_method:'code',expires_in:600,retry_after:60},forgot:{accepted:true},
      'signup-verify':{verified:true,registration_token:'t'.repeat(43),expires_in:600},register:{registered:true},
      devices:{devices:window.cloudStatus.bindings.map(item=>({...item}))}
    };
    window.bridgeDesktop={open:async target=>{window.openedTargets.push(target);},cloud:async payload=>{
      window.cloudAllCalls.push({...payload});if(!['devices'].includes(payload.action)||window.recordDirectoryCalls)window.cloudCalls.push({...payload});
      if(window.cloudPendingAction===payload.action)await new Promise(resolve=>window.finishCloud=resolve);
      if(window.cloudErrors[payload.action])throw Error(window.cloudErrors[payload.action]);
      if(payload.action==='open-web'){window.openedTargets.push(payload.web_origin);return;}
      if(payload.action==='web-access'){
        window.cloudStatus.web_access={allowed:payload.allowed,revision:payload.expected_revision+1,error:''};
        return JSON.parse(JSON.stringify(window.cloudStatus));
      }
      if(payload.action==='logout'){
        window.cloudStatus={configured:false,enabled:false,entitlement:null,runtime:{state:'stopped'},bindings:[]};
        return {...window.cloudStatus,logged_out:true,remote_logout_confirmed:true,logout_error:'',credential_clear_error:'',...window.cloudResponses.logout};
      }
      if(payload.action==='delete-device'){
        window.cloudResponses.devices.devices=window.cloudResponses.devices.devices.filter(item=>item.binding_id!==payload.binding_id);
        return {deleted_binding_id:payload.binding_id};
      }
      if(payload.action==='rename-device'){
        const phone=window.cloudResponses.devices.devices.find(device=>device.binding_id===payload.binding_id);
        phone.device_alias=payload.device_alias;
        return {binding_id:phone.binding_id,device_alias:phone.device_alias};
      }
      if(payload.action==='access'){
        const item=window.cloudResponses.devices.devices.find(item=>item.binding_id===payload.binding_id)||window.cloudStatus.bindings.find(item=>item.binding_id===payload.binding_id);
        const result=window.cloudResponses.access||{remote_access_confirmed:true,access_error:'',allowed:payload.allowed};
        if(item){
          item.allowed=payload.allowed&&result.remote_access_confirmed===true;item.trusted=true;
          item.generation=(item.generation||0)+1;item.remote_revision=(item.remote_revision||0)+1;
          item.remote_status=payload.allowed?'active':'disabled';item.sync_state=result.remote_access_confirmed?'confirmed':'unconfirmed';
          window.cloudStatus.bindings=window.cloudStatus.bindings.filter(pin=>pin.binding_id!==item.binding_id);
          window.cloudStatus.bindings.push({...item});
        }
        return result;
      }
      const result=payload.action==='devices'?{origin:window.cloudStatus.origin,account_id:window.cloudStatus.account_id,gateway_id:window.cloudStatus.gateway_id,...window.cloudResponses.devices}:payload.action==='status'?window.cloudStatus:(window.cloudResponses[payload.action]||{});
      if(['login','migrate-credentials'].includes(payload.action)&&result.configured)window.cloudStatus=result;
      if(payload.action==='entitlement')window.cloudStatus={...window.cloudStatus,enabled:result.active,entitlement:result,entitlement_error:''};
      if(payload.action==='redeem'&&result.redeemed&&result.cloud)window.cloudStatus=result.cloud;
      return result;
    }};
    window.confirm=message=>{window.cloudConfirmation=message;return false;};
    window.settingsSubmissions=0;document.getElementById('desktop-settings').addEventListener('submit',event=>{event.preventDefault();window.settingsSubmissions++;});
  },now);
  for(const [name,file]of [['style.css','desktop/shell/style.css'],['layout.css','desktop/shell/layout.css'],['controls.css','desktop/shared/controls.css'],['network.css','desktop/features/connections/network.css']]){
    const url=baseURL+'/__cloud-i18n/'+name;
    await page.route(url,route=>route.fulfill({contentType:'text/css',body:readFileSync(path.join(root,file),'utf8')+'\n#desktop-settings{width:100%;min-width:0;padding:20px}'}));
    await page.evaluate(url=>{const link=document.createElement('link');link.rel='stylesheet';link.href=url;document.head.append(link);},url);
  }
  for(const [name,file]of [['i18n.js','web/shared/i18n.js'],['dialog-dismiss.js','web/shared/dialog-dismiss.js'],['overview.js','desktop/features/overview/overview.js'],['cloud.js','desktop/features/connections/cloud.js']]){
    const url=baseURL+'/__cloud-i18n/'+name;
    await page.route(url,route=>route.fulfill({contentType:'application/javascript',body:readFileSync(path.join(root,file),'utf8')}));
    await page.addScriptTag({url});
  }
  await page.evaluate(()=>{window.cloudInitialServer=document.querySelector('[data-cloud-server]').value;BridgeI18n.setLanguage('zh');window.CloudPanel.update(window.cloudStatus);return window.cloudTick();});
  await expect(page.locator('[data-cloud-device="pinned-original"]')).toBeVisible();
  expect(await page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual([]);
  expect(await page.evaluate(()=>window.cloudAllCalls)).toEqual([{action:'devices'}]);
  await page.evaluate(()=>{window.cloudCalls=[];window.cloudAllCalls=[];window.cloudGroupsInitiallyClosed=[...document.querySelectorAll('[data-cloud-group]')].every(group=>!group.open);document.querySelectorAll('[data-cloud-group]').forEach(group=>group.open=true);});
});

test('directory stays idle and merges hidden and in-flight events',async({page})=>{
  await page.evaluate(async()=>{window.cloudNow+=60000;await window.cloudTick();});
  expect(await page.evaluate(()=>window.cloudAllCalls)).toEqual([]);
  await page.evaluate(async()=>{
    const panel=document.querySelector('[data-panel="network"]');panel.hidden=true;
    for(let i=0;i<10;i++)await CloudPanel.directoryChanged();
  });
  expect(await page.evaluate(()=>window.cloudAllCalls)).toEqual([]);
  await page.evaluate(()=>{
    window.cloudPendingAction='devices';document.querySelector('[data-panel="network"]').hidden=false;
    void CloudPanel.refreshDirectory();
  });
  await page.evaluate(async()=>{for(let i=0;i<10;i++)await CloudPanel.directoryChanged();});
  expect(await page.evaluate(()=>window.cloudAllCalls)).toEqual([{action:'devices'}]);
  await page.evaluate(()=>{window.cloudPendingAction='';window.finishCloud();});
  await expect.poll(()=>page.evaluate(()=>window.cloudAllCalls)).toEqual([{action:'devices'},{action:'devices'}]);
});

test('an old account directory arriving after a profile change cannot paint',async({page})=>{
  await page.evaluate(()=>{
    const invoke=bridgeDesktop.cloud;
    let first=true;
    bridgeDesktop.cloud=async value=>{
      if(value.action!=='devices'||!first)return invoke(value);
      first=false;const result=await invoke(value);
      await new Promise(resolve=>window.finishOldDirectory=resolve);
      return result;
    };
    void CloudPanel.directoryChanged();
  });
  await page.evaluate(()=>{
    window.cloudStatus={...window.cloudStatus,account_id:'other',gateway_id:'other-gateway'};
    window.cloudResponses.devices.devices=[];
    CloudPanel.update(window.cloudStatus,'/other-profile');
    window.finishOldDirectory();
  });
  await expect.poll(()=>page.evaluate(()=>window.cloudAllCalls.length)).toBe(2);
  await expect(page.locator('[data-cloud-allow="pinned-original"]')).toHaveCount(0);
});

async function language(page,value){await page.evaluate(value=>BridgeI18n.setLanguage(value),value);}

test('web permission switch keeps its thumb inside the track in both states',async({page},testInfo)=>{
  const toggle=page.locator('[data-cloud-web-allow]');
  for(const allowed of [false,true]){
    await page.evaluate(allowed=>{
      window.cloudStatus.web_access.allowed=allowed;
      window.cloudStatus.web_access.revision++;
      window.CloudPanel.update(window.cloudStatus);
    },allowed);
    const metrics=await toggle.evaluate(node=>{
      const track=getComputedStyle(node),thumb=getComputedStyle(node,'::before');
      const offset=thumb.position==='absolute'?parseFloat(thumb.left):parseFloat(track.paddingLeft);
      const translate=thumb.transform==='none'?0:new DOMMatrix(thumb.transform).m41;
      return {left:offset+translate,right:offset+translate+parseFloat(thumb.width),width:node.getBoundingClientRect().width};
    });
    await page.locator('.cloud-overview').screenshot({path:testInfo.outputPath('web-permission-'+allowed+'.png')});
    expect(metrics.left).toBeGreaterThanOrEqual(0);
    expect(metrics.right).toBeLessThanOrEqual(metrics.width);
  }
});

test('redemption action stays at the right of the input in both languages',async({page},testInfo)=>{
  await openRenewal(page);
  for(const locale of ['zh','en']){
    await language(page,locale);
    const input=await page.locator('[data-cloud-code]').boundingBox();
    const button=await page.locator('[data-cloud-action="redeem"]').boundingBox();
    await page.locator('[data-cloud-redeem]').screenshot({path:testInfo.outputPath('redeem-'+locale+'.png')});
    expect(Math.abs(input.y+input.height/2-button.y-button.height/2)).toBeLessThanOrEqual(1);
    expect(button.x).toBeGreaterThan(input.x+input.width);
    expect(button.x+button.width).toBeLessThanOrEqual(page.viewportSize().width);
  }
});

test('saved cloud sign-in exposes an explicit migration with one request and no login reset',async({page},testInfo)=>{
  await page.evaluate(()=>{
    window.cloudStatus={...window.cloudStatus,credentials_migration_required:true};
    window.cloudResponses['migrate-credentials']={...window.cloudStatus,credentials_migration_required:false};
    window.cloudPendingAction='migrate-credentials';
    window.CloudPanel.update(window.cloudStatus);
    return window.cloudTick();
  });
  await expect(page.locator('[data-cloud-open-login]')).toBeHidden();
  await expect(page.locator('[data-cloud-credential-migration]')).toBeVisible();
  await expect(page.locator('[data-cloud-action="redeem"]')).toBeDisabled();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await page.locator('[data-cloud-credential-migration]').screenshot({path:testInfo.outputPath('cloud-sign-in-migration.png')});
  await page.locator('[data-cloud-action="migrate-credentials"]').click();
  await expect(page.locator('[data-cloud-action="migrate-credentials"]')).toBeDisabled();
  await page.evaluate(()=>window.finishCloud());
  await expect(page.locator('[data-cloud-credential-migration]')).toBeHidden();
  await expect(page.locator('#cloud-account')).toBeVisible();
  await expect(page.locator('[data-cloud-open-login]')).toBeHidden();
  await expect(page.locator('[data-cloud-action="redeem"]')).toBeEnabled();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'migrate-credentials'}]);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

async function openRenewal(page){
  const settings=page.locator('#cloud-renewal');
  if(await settings.isHidden())await page.locator('[data-cloud-open-renewal]').click();
  await expect(settings).toBeVisible();
}
async function closeRenewal(page){
  const settings=page.locator('#cloud-renewal');
  if(await settings.isVisible())await settings.locator('[data-cloud-close-renewal]').click();
  await expect(settings).toBeHidden();
}
async function openDevice(page,binding){
  await page.locator('[data-cloud-device-settings="'+binding+'"]').click();
  const modal=page.locator('#cloud-device-settings');await expect(modal).toBeVisible();return modal;
}
async function openLogin(page){
  if(!await page.locator('#cloud-login-dialog').isVisible()){
    await closeRenewal(page);
    const signedIn=await page.locator('[data-cloud-open-login]').isHidden();
    const previousOrigin=signedIn?await page.evaluate(()=>window.cloudStatus.origin):'';
    if(signedIn){
      // Auth fixtures explicitly log out; signed-in production UI has no login entry.
      await page.locator('[data-cloud-action="logout"]').click();
      await expect(page.locator('[data-cloud-open-login]')).toBeVisible();
      await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
      await page.evaluate(()=>window.cloudCalls=[]);
    }
    await page.locator('[data-cloud-open-login]').click();
    if(previousOrigin&&previousOrigin!=='https://bridge.apijr.xyz'){
      await page.locator('[data-cloud-server]').selectOption('custom');
      await page.locator('[data-cloud-origin]').fill(previousOrigin);
    }
  }
  await expect(page.locator('#cloud-login-dialog')).toBeVisible();
}
async function closeLogin(page){
  if(await page.locator('#cloud-login-dialog').isVisible())await page.locator('[data-cloud-close-login]').click();
  await expect(page.locator('#cloud-login-dialog')).toBeHidden();
}
async function authView(page,view){
  await openLogin(page);
  const current=await page.locator('#cloud-login-dialog').getAttribute('data-view');
  if(current===view)return;
  if(current!=='login')await page.locator('[data-cloud-view="login"]').click();
  if(view!=='login')await page.locator('[data-cloud-view="'+view+'"]').click();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view',view);
}
async function action(page,name){
  if(['signup-code','signup-verify'].includes(name))await authView(page,'register');
  else if(['login','forgot'].includes(name))await authView(page,name);
  else{
    await closeLogin(page);
    if(name==='redeem')await openRenewal(page);
    else await closeRenewal(page);
  }
  await page.locator('[data-cloud-action="'+name+'"]').click();
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
}
async function mockSignIn(page,mode){
  await page.evaluate(mode=>{
    const entitlement=mode==='selfhost'?{required:false,active:true,expires_at:null,server_time:new Date(window.cloudNow).toISOString()}:{...window.cloudOriginalAccount.entitlement};
    window.cloudResponses.login={...window.cloudOriginalAccount,entitlement};
  },mode);
  await authView(page,'login');
  await page.locator('[data-cloud-login]').fill('original-user');
  await page.locator('[data-cloud-password]').fill('synthetic-test-password');
  await action(page,'login');
  await expect(page.locator('#cloud-login-dialog')).toBeHidden();
}
async function verifySignup(page,login='signup@example.test'){
  await authView(page,'register');
  await page.locator('[data-cloud-login]').fill(login);
  await page.locator('[data-cloud-email-code]').fill('012345');
  await page.locator('[data-cloud-email-code]').press('Enter');
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','password');
}

test('signed-in accounts hide login and relay switches while language changes stay read-only',async({page})=>{
  expect(await page.evaluate(()=>window.cloudInitialServer)).toBe('official');
  await expect(page.locator('#cloud-login-dialog')).toBeHidden();
  await expect(page.locator('#cloud-account input[data-cloud-login]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-open-login]')).toHaveText(chinese);
  await expect(page.locator('[data-cloud-open-login]')).toBeHidden();
  await expect(page.locator('[data-cloud-action="enabled"]')).toHaveCount(0);
  await language(page,'en');
  await expect(page.locator('[data-cloud-device="pinned-original"] [data-cloud-allow]')).toBeChecked();
  await expect(page.locator('#cloud-device-settings')).toBeHidden();
  await language(page,'zh');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await openLogin(page);
  await expect(page.locator('[data-cloud-server] option').first()).toHaveAttribute('value','official');
  await expect(page.locator('[data-cloud-server] option').first()).toHaveText(chinese);
  await expect(page.locator('[data-cloud-server]')).toHaveValue('custom');
  await expect(page.locator('[data-cloud-origin]')).toHaveValue('https://relay.example.test');
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await language(page,'en');
  await expect(page.locator('[data-cloud-open-login]')).toHaveText('Sign In to Cloud');
  await expect(page.locator('[data-cloud-server] option').first()).toHaveText('Official Cloud');
  await expect(page.locator('[data-cloud-origin]')).toHaveValue('https://relay.example.test');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
});

test('the cloud card shows expiry, web switch and a one-click renewal dialog',async({page})=>{
  const panel=page.locator('#cloud-account'),settings=page.locator('#cloud-renewal');
  const trigger=panel.getByRole('button',{name:'充值',exact:true});
  const height=()=>panel.evaluate(node=>node.getBoundingClientRect().height);
  await expect(settings).toBeHidden();
  await expect(trigger).toHaveAttribute('aria-haspopup','dialog');
  await expect(panel.locator('[data-cloud-entitlement]')).toContainText('服务有效期至');
  await expect(panel.getByRole('switch',{name:'允许网页访问本电脑'})).not.toBeChecked();
  await expect(settings.getByRole('switch',{includeHidden:true})).toHaveCount(0);
  await expect(panel).not.toContainText('original-user');
  await expect(page.locator('[data-cloud-action="entitlement"]')).toHaveCount(0);
  const compact=await height();
  expect(compact).toBeLessThan(210);
  await trigger.focus();await trigger.press('Enter');
  await expect(settings).toHaveAccessibleName('云服务充值');
  expect(await settings.evaluate(node=>node.matches(':modal')&&!node.closest('form'))).toBe(true);
  expect(await height()).toBe(compact);
  await expect(settings).not.toContainText('服务有效期至');
  await page.locator('[data-cloud-code]').fill('UNSENT-TEST-CODE');
  await page.keyboard.press('Escape');
  await expect(settings).toBeHidden();
  await expect(trigger).toBeFocused();
  expect(await height()).toBe(compact);
  await openRenewal(page);
  await expect(page.locator('[data-cloud-code]')).toHaveValue('UNSENT-TEST-CODE');
  await language(page,'en');
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await expect(settings).toBeVisible();
  await expect(settings).toHaveAccessibleName('Renew cloud service');
  await page.evaluate(()=>window.CloudPanel.update({...window.cloudStatus,account_id:'another-account',login:'different-user'}));
  await expect(settings).toBeHidden();
  await expect(panel.locator('[data-cloud-device]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-code]')).toHaveValue('');
  expect(await page.evaluate(()=>window.cloudAllCalls)).toEqual([{action:'devices'}]);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

test('logout restores sign-in and clears account details without another request or settings submission',async({page})=>{
  const header=page.locator('#cloud-account > .section-head');
  const logout=header.getByRole('button',{name:'退出云账号'});
  await expect(page.locator('#cloud-renewal')).toBeHidden();
  await expect(logout).toBeVisible();
  const title=await header.getByRole('heading').boundingBox(),button=await logout.boundingBox();
  expect(button.x).toBeGreaterThan(title.x+title.width);
  await logout.click();
  const login=header.getByRole('button',{name:'登录云服务'});
  await expect(login).toBeVisible();await expect(login).toBeFocused();
  await expect(header.locator('[data-cloud-action="logout"]')).toBeHidden();
  await expect(page.locator('#cloud-renewal')).toBeHidden();
  await expect(page.locator('[data-cloud-entitlement]')).toHaveText('');
  await language(page,'en');
  await expect(page.locator('[data-cloud-result]')).toHaveText('Signed out of the cloud account.');
  await language(page,'zh');
  await expect(page.locator('[data-cloud-result]')).toHaveText('\u5df2\u9000\u51fa\u4e91\u8d26\u53f7\u3002');
  await page.evaluate(async()=>{window.cloudNow+=60000;await window.cloudTick();});
  expect(await page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual(['logout']);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

for(const code of ['login_required','authentication_required','network_or_certificate_error']){
  test('local logout remains successful when remote revocation reports '+code,async({page})=>{
    await page.evaluate(code=>window.cloudResponses.logout={remote_logout_confirmed:false,logout_error:code},code);
    await language(page,'en');
    await page.locator('[data-cloud-action="logout"]').click();
    await expect(page.locator('[data-cloud-open-login]')).toBeVisible();
    await expect(page.locator('#cloud-renewal')).toBeHidden();
    await expect(page.locator('[data-cloud-result]')).toHaveText('Signed out locally. Cloud session revocation could not be confirmed; direct connections are unchanged.');
    await language(page,'zh');
    await expect(page.locator('[data-cloud-result]')).toContainText('\u5df2\u5728\u672c\u673a\u9000\u51fa');
    await page.evaluate(async()=>{window.cloudNow+=60000;await window.cloudTick();});
    expect(await page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual(['logout']);
  });
}

test('legacy logout errors are reconciled only after a signed-out status is confirmed',async({page})=>{
  await page.evaluate(()=>{
    const invoke=window.bridgeDesktop.cloud;
    window.bridgeDesktop.cloud=async payload=>{
      const result=await invoke(payload);
      if(payload.action==='logout')throw Error('Cloud service: login_required');
      return result;
    };
  });
  await language(page,'en');
  await page.locator('[data-cloud-action="logout"]').click();
  await expect(page.locator('[data-cloud-open-login]')).toBeVisible();
  await expect(page.locator('[data-cloud-result]')).toHaveText('Signed out locally. Cloud session revocation could not be confirmed; direct connections are unchanged.');
  expect(await page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual(['logout','status']);
});

test('a signed-out snapshot arriving before the logout response does not hide completion feedback',async({page})=>{
  await page.evaluate(()=>window.cloudPendingAction='logout');
  await language(page,'en');
  await page.locator('[data-cloud-action="logout"]').click();
  await expect.poll(()=>page.evaluate(()=>typeof window.finishCloud)).toBe('function');
  await page.evaluate(()=>{
    window.cloudStatus={configured:false,enabled:false,entitlement:null,runtime:{state:'stopped'},bindings:[]};
    window.CloudPanel.update(window.cloudStatus);window.finishCloud();
  });
  await expect(page.locator('[data-cloud-open-login]')).toBeVisible();
  await expect(page.locator('[data-cloud-result]')).toHaveText('Signed out of the cloud account.');
  expect(await page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual(['logout']);
});

test('a delayed redemption response after logout cannot restore service dates or start more cloud work',async({page})=>{
  await openRenewal(page);
  await page.evaluate(()=>{window.cloudPendingAction='redeem';window.cloudResponses.redeem={redeemed:true,cloud:window.cloudStatus};document.querySelector('[data-cloud-action="redeem"]').click();});
  await expect.poll(()=>page.evaluate(()=>typeof window.finishCloud)).toBe('function');
  await language(page,'en');
  await page.evaluate(()=>{window.cloudStatus={configured:false,enabled:false};window.CloudPanel.update(window.cloudStatus);});
  await expect(page.locator('[data-cloud-open-login]')).toBeVisible();
  await page.evaluate(()=>window.finishCloud());
  await expect(page.locator('[data-cloud-entitlement]')).toHaveText('');
  await expect(page.locator('[data-cloud-result]')).toHaveText('');
  await page.evaluate(async()=>{window.cloudNow+=60000;await window.cloudTick();});
  expect(await page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual(['redeem']);
});

test('official cloud selection changes only the draft and clears a different server password',async({page})=>{
  await openLogin(page);
  await page.locator('[data-cloud-password]').fill('private-custom-server-only');
  await page.locator('[data-cloud-server]').selectOption('official');
  await expect(page.locator('[data-cloud-official-address]')).toHaveCount(0);
  await expect(page.locator('#cloud-login-dialog')).not.toContainText('bridge.apijr.xyz');
  await expect(page.locator('[data-cloud-custom-origin]')).toBeHidden();
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('#cloud-renewal')).toBeHidden();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await language(page,'en');
  await expect(page.locator('[data-cloud-server]')).toHaveValue('official');
  await page.evaluate(()=>window.cloudErrors.login='Cloud service: invalid_credentials');
  await page.locator('[data-cloud-password]').fill('synthetic-test-password');
  await action(page,'login');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'login',origin:'https://bridge.apijr.xyz',login:'original-user',password:'synthetic-test-password'}]);
  expect(await page.evaluate(()=>window.cloudStatus.configured)).toBe(false);
});

test('manually edited or cleared cloud addresses survive status refresh and language changes',async({page})=>{
  await openLogin(page);
  await page.locator('[data-cloud-origin]').fill('https://selfhost.example.test:9443');
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await language(page,'en');
  await expect(page.locator('[data-cloud-origin]')).toHaveValue('https://selfhost.example.test:9443');
  await page.locator('[data-cloud-origin]').fill('');
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await language(page,'zh');
  await expect(page.locator('[data-cloud-origin]')).toHaveValue('');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
});

test('cloud login drafts switch languages without losing inputs or making requests',async({page})=>{
  await openLogin(page);
  await expect(page.locator('#cloud-account h2')).toHaveText('\u4e91\u670d\u52a1');
  await expect(page.locator('[data-cloud-action="login"]')).toHaveText(chinese);
  await expect(page.locator('[data-cloud-qr]')).toHaveCount(0);
  const drafts={origin:'https://other.example.test',login:'draft-user',password:'private-test-only',code:'test-code'};
  for(const [name,value]of Object.entries(drafts)){
    const input=page.locator('[data-cloud-'+name+']');
    if(name==='code')await input.evaluate((node,value)=>node.value=value,value);
    else await input.fill(value);
  }
  await language(page,'en');
  await expect(page.locator('#cloud-account h2')).toHaveText('Cloud Relay');
  await expect(page.locator('[data-cloud-action="enabled"]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-state]')).toHaveText('Cloud service stopped');
  await expect(page.locator('[data-cloud-qr]')).toHaveCount(0);
  await expect(page.locator('#cloud-renewal')).toBeHidden();
  await language(page,'zh');
  await expect(page.locator('#cloud-account h2')).toHaveText('\u4e91\u670d\u52a1');
  await expect(page.locator('[data-cloud-state]')).toHaveText('云服务已停止');
  for(const [name,value]of Object.entries(drafts))await expect(page.locator('[data-cloud-'+name+']')).toHaveValue(value);
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await closeLogin(page);
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
});

test('sign-in uses backend service mode and cached entitlements use the selected date locale',async({page})=>{
  await openRenewal(page);
  await expect(page.locator('[data-cloud-redeem]')).toBeVisible();
  await mockSignIn(page,'hosted');
  expect(await page.evaluate(()=>window.cloudCalls.filter(call=>call.action==='capabilities'))).toEqual([]);
  await language(page,'en');
  await openRenewal(page);
  await expect(page.locator('[data-cloud-redeem]')).toBeVisible();
  expect(await page.locator('[data-cloud-redeem]').evaluate(node=>{
    const input=node.querySelector('[data-cloud-code]').getBoundingClientRect();
    const button=node.querySelector('[data-cloud-action="redeem"]').getBoundingClientRect();
    return button.left>=input.right+7||button.top>=input.bottom+7;
  })).toBe(true);
  const englishDate=await page.evaluate(()=>new Date(window.cloudStatus.entitlement.expires_at).toLocaleString('en-US'));
  await expect(page.locator('[data-cloud-entitlement]')).toHaveText('Active until '+englishDate);
  const calls=await page.evaluate(()=>window.cloudCalls.length);
  await language(page,'zh');
  const chineseDate=await page.evaluate(()=>new Date(window.cloudStatus.entitlement.expires_at).toLocaleString('zh-CN'));
  await expect(page.locator('[data-cloud-entitlement]')).toHaveText('\u670d\u52a1\u6709\u6548\u671f\u81f3 '+chineseDate);
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(calls);
  await mockSignIn(page,'selfhost');
  await language(page,'en');
  await expect(page.locator('[data-cloud-entitlement]')).toHaveText('Active (selfhost)');
  await expect(page.locator('[data-cloud-open-renewal]')).toBeHidden();
  await expect(page.locator('[data-cloud-redeem]')).toBeHidden();
  await page.evaluate(()=>{window.cloudStatus.entitlement.active=false;window.CloudPanel.update(window.cloudStatus);});
  await language(page,'zh');
  await expect(page.locator('[data-cloud-entitlement]')).toContainText(chinese);
});

test('cloud errors translate while preserving diagnostic codes and unknown server values',async({page})=>{
  await page.evaluate(()=>{window.cloudStatus.runtime={state:'unavailable',code:'entitlement_required'};window.CloudPanel.update(window.cloudStatus);});
  await expect(page.locator('[data-cloud-state]')).toContainText(chinese);
  await expect(page.locator('[data-cloud-state]')).toContainText('(entitlement_required)');
  await openLogin(page);await page.locator('[data-cloud-login]').fill('recovery@example.test');
  await page.evaluate(()=>window.cloudErrors.forgot="Error invoking remote method 'bridge:cloud': Error: Cloud service: login_required");
  await action(page,'forgot');
  await expect(page.locator('[data-cloud-result]')).toContainText(chinese);
  await expect(page.locator('[data-cloud-result]')).toContainText('(login_required)');
  await language(page,'en');
  await expect(page.locator('[data-cloud-result]')).toHaveText('Cloud service: Sign in to the cloud account first. (login_required)');
  await page.evaluate(()=>window.cloudErrors.forgot='An exact HTTPS origin is required');
  await action(page,'forgot');
  await language(page,'zh');
  await expect(page.locator('[data-cloud-result]')).toContainText(chinese);
  await page.evaluate(()=>window.cloudErrors.forgot='Invalid cloud field: origin');
  await action(page,'forgot');
  await expect(page.locator('[data-cloud-result]')).toContainText(chinese);
  await expect(page.locator('[data-cloud-result]')).toContainText('(origin)');
  await page.evaluate(()=>{window.cloudErrors.forgot='Cloud service: future_error';window.cloudStatus.runtime={state:'future-state',code:'future-code'};window.CloudPanel.update(window.cloudStatus);});
  await action(page,'forgot');
  await expect(page.locator('[data-cloud-state]')).toHaveText('future-state / future-code');
  await expect(page.locator('[data-cloud-result]')).toHaveText('\u4e91\u670d\u52a1\uff1afuture_error');
});

test('trusted account phones have an independent switch on each row',async({page},testInfo)=>{
  await page.evaluate(()=>{window.recordDirectoryCalls=true;window.cloudStatus.bindings=[];window.CloudPanel.update(window.cloudStatus);window.cloudResponses.devices={devices:[{binding_id:'request-original',device_name:'Test phone',mobile_public_key:'candidate-control',preview_public_key:'candidate-preview',safety_code:'12345678 ABCDEF90 12345678 ABCDEF90 12345678 ABCDEF90 12345678 ABCDEF90',trusted:true,proof_verified:true,allowed:false,remote_status:'disabled',remote_revision:0,generation:0,online:true}]};return window.CloudPanel.directoryChanged();});
  const devices=page.locator('[data-cloud-devices]');
  await expect(devices).toContainText('Test phone');
  await expect(page.locator('#cloud-device-settings')).toBeHidden();
  const toggle=devices.locator('[data-cloud-allow="request-original"]');
  await expect(toggle).toBeVisible();await expect(toggle).not.toBeChecked();await expect(toggle).toBeEnabled();
  const webSwitch=page.locator('[data-cloud-web-allow]');
  expect((await webSwitch.boundingBox()).x).toBeCloseTo((await toggle.boundingBox()).x,0);
  await expect(page.locator('[data-cloud-qr]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-action="pairing"]')).toHaveCount(0);
  await language(page,'en');await expect(devices).toContainText('Test phone · ABCDEF90');await expect(devices).toContainText('Connection disabled · Online');
  await expect(devices).not.toContainText('12345678 ABCDEF90 12345678 ABCDEF90');
  const screenshot=testInfo.outputPath('desktop-account-devices.png');await page.locator('#cloud-account').screenshot({path:screenshot});await testInfo.attach('desktop-account-devices',{path:screenshot,contentType:'image/png'});
  await toggle.focus();
  await page.evaluate(()=>{window.cloudNow+=365*24*60*60*1000;return window.CloudPanel.directoryChanged();});
  await expect(page.locator('[data-cloud-devices]')).toContainText('Test phone');
  await expect(toggle).not.toBeChecked();await expect(toggle).toBeFocused();
  expect(await page.evaluate(()=>window.cloudCalls.some(call=>['approve','reject','access'].includes(call.action)))).toBe(false);
  await toggle.click();await expect(toggle).toBeChecked();
  expect(await page.evaluate(()=>window.cloudCalls.filter(call=>call.action==='access'))).toEqual([{action:'access',binding_id:'request-original',allowed:true,expected_revision:0}]);
  await toggle.click();await expect(toggle).not.toBeChecked();
  await expect(devices).toContainText('Test phone');
  await toggle.click();await expect(toggle).toBeChecked();
  expect(await page.evaluate(()=>window.cloudCalls.filter(call=>call.action==='access').slice(1))).toEqual([
    {action:'access',binding_id:'request-original',allowed:false,expected_revision:1},
    {action:'access',binding_id:'request-original',allowed:true,expected_revision:2}
  ]);
  await expect(webSwitch).not.toBeChecked();
  await expect(page.locator('#cloud-device-settings')).toBeHidden();
  const before=await page.evaluate(()=>window.cloudAllCalls.length);
  const modal=await openDevice(page,'request-original');
  await expect(modal.getByRole('switch',{includeHidden:true})).toHaveCount(0);
  expect(await page.evaluate(()=>window.cloudAllCalls.length)).toBe(before);
  await page.keyboard.press('Escape');
  await expect(modal).toBeHidden();
  await expect(devices.locator('[data-cloud-device-settings="request-original"]')).toBeFocused();
  await openDevice(page,'request-original');await language(page,'zh');
  await expect(modal.locator('[data-cloud-device-result]')).toBeEmpty();
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

test('unverified requests stay hidden and scanned phones need no extra approval button',async({page},testInfo)=>{
  await page.evaluate(()=>{window.cloudStatus.bindings=[];window.CloudPanel.update(window.cloudStatus);window.cloudResponses.devices={devices:[{binding_id:'unverified',device_name:'Unverified phone',mobile_public_key:'unverified-control',preview_public_key:'unverified-preview',safety_code:'12345678 ABCDEF90 12345678 ABCDEF90 12345678 ABCDEF90 12345678 ABCDEF90',proof_verified:false,scan_verified:false,allowed:false,remote_status:'pending',remote_revision:0,generation:0}]};return window.CloudPanel.directoryChanged();});
  await expect(page.locator('[data-cloud-device="unverified"]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-devices] button')).toHaveCount(0);
  await language(page,'en');
  const image=(await pairingImage({url:'https://fixture.example.test/synthetic-pairing'})).image;
  await page.evaluate(image=>{Object.assign(window.cloudResponses.devices.devices[0],{proof_verified:true,device_name:'iPhone 16 Pro',pairing_image:image,pairing_code:'synthetic-pairing'});return window.CloudPanel.directoryChanged();},image);
  const row=page.locator('[data-cloud-device="unverified"]');
  await expect(row).toContainText('Phone pairing pending');
  const modal=await openDevice(page,'unverified');
  await expect(modal).toContainText('Scan to allow this phone to connect.');
  await expect(modal.locator('[data-cloud-pairing-image]')).toHaveAttribute('src',image);
  await expect(row.locator('[data-cloud-allow]')).toBeHidden();
  expect(await page.evaluate(()=>window.cloudCalls.filter(call=>['approve','reject','access','delete-device'].includes(call.action)))).toEqual([]);
  await page.evaluate(()=>{Object.assign(window.cloudResponses.devices.devices[0],{scan_verified:true,pairing_in_progress:true});return window.CloudPanel.directoryChanged();});
  await expect(row).toContainText('Phone verified. Connecting…');
  await expect(modal.locator('[data-cloud-pairing-image]')).not.toHaveAttribute('src',/.+/);
  await language(page,'zh');await expect(row).toContainText('手机已验证，正在连接…');
  await page.evaluate(()=>{Object.assign(window.cloudResponses.devices.devices[0],{trusted:true,allowed:true,remote_status:'active',remote_revision:1,pairing_in_progress:false});return window.CloudPanel.directoryChanged();});
  await expect(row.locator('[data-cloud-allow]')).toBeVisible();
  await expect(row.locator('[data-cloud-allow]')).toBeChecked();
  await expect(modal.locator('[data-cloud-device-title]')).toHaveText('配对成功');
  await expect(modal.locator('[data-cloud-device-model]')).toHaveText('iPhone 16 Pro');
  await expect(modal.locator('[data-cloud-device-suffix]')).toHaveText('设备标识 ABCDEF90');
  await expect(modal.getByRole('button')).toHaveCount(1);
  await expect(modal.getByRole('button',{name:'完成'})).toBeVisible();
  await modal.screenshot({path:testInfo.outputPath('cloud-device-complete.png')});
  expect(await page.evaluate(()=>window.cloudCalls.filter(call=>call.action==='access'))).toEqual([]);
  await page.evaluate(()=>{Object.assign(window.cloudResponses.devices.devices[0],{trusted:false,allowed:false,remote_status:'pending'});return window.CloudPanel.directoryChanged();});
  await expect(modal).toContainText('无法确认连接结果，请刷新状态或重新配对。');
  await expect(row.locator('[data-cloud-allow]')).toBeHidden();
  await language(page,'en');await expect(modal).toContainText('Connection could not be confirmed. Refresh the status or pair again.');
  await page.evaluate(()=>{window.cloudResponses.devices.devices[0].device_revoked=true;return window.CloudPanel.directoryChanged();});
  await expect(modal).toBeHidden();await expect(row).toHaveCount(0);
  await expect(page.locator('[data-cloud-open-renewal]')).toBeFocused();
  expect(await page.evaluate(()=>window.cloudCalls.filter(call=>call.action==='access'))).toEqual([]);
});

test('cloud device local name retains the model and resets without changing access',async({page},testInfo)=>{
  await page.evaluate(()=>{
    Object.assign(window.cloudResponses.devices.devices[0],{device_name:'HUAWEI Mate 80 Pro',trusted:true,allowed:true,remote_status:'active'});
    return window.CloudPanel.directoryChanged();
  });
  const panel=page.locator('[data-cloud-devices]'),modal=await openDevice(page,'pinned-original');
  const name=modal.getByRole('textbox',{name:'设备备注（仅本机）'});
  await name.fill('备用手机');await page.evaluate(()=>window.CloudPanel.directoryChanged());
  await expect(name).toHaveValue('备用手机');
  await modal.screenshot({path:testInfo.outputPath('cloud-device-alias.png')});
  await name.press('Enter');await expect(modal).toBeHidden();
  await expect(panel).toContainText('备用手机');await expect(panel).toContainText('HUAWEI Mate 80 Pro');
  await openDevice(page,'pinned-original');await modal.getByRole('button',{name:'恢复原名'}).click();
  await expect(name).toHaveValue('');
  await modal.getByRole('button',{name:'完成'}).click();await expect(modal).toBeHidden();
  await expect(panel).not.toContainText('备用手机');await expect(panel).toContainText('HUAWEI Mate 80 Pro');
  expect(await page.evaluate(()=>window.cloudAllCalls.filter(call=>['access','delete-device'].includes(call.action)))).toEqual([]);
});

test('cloud device deletion confirms the selected offline phone and preserves the online phone',async({page},testInfo)=>{
  await page.evaluate(()=>{
    const phone={binding_id:'offline-phone',device_name:'iPhone',trusted:true,allowed:true,online:false,remote_status:'active',safety_code:'12345678 9ABCDEF0'};
    window.cloudResponses.devices={devices:[phone,{...phone,binding_id:'online-phone',online:true,safety_code:'12345678 ABCDEF90'}]};
    return window.CloudPanel.directoryChanged();
  });
  const panel=page.locator('[data-cloud-devices]'),modal=await openDevice(page,'offline-phone');
  const button=modal.getByRole('button',{name:'解除与 iPhone · 9ABCDEF0 的配对'});
  await expect(button).toBeVisible();await expect(button).toHaveText('解除配对…');
  expect(await panel.evaluate(node=>node.scrollWidth<=node.clientWidth)).toBe(true);
  await modal.screenshot({path:testInfo.outputPath('cloud-device-delete.png')});
  await button.click();
  expect(await page.evaluate(()=>window.cloudConfirmation)).toMatch(/解除与 iPhone · 9ABCDEF0 的配对.*重新配对/);
  expect(await page.evaluate(()=>window.cloudAllCalls.filter(call=>call.action==='delete-device'))).toEqual([]);

  await language(page,'en');
  await page.evaluate(()=>window.confirm=()=>true);
  await modal.getByRole('button',{name:'Unpair iPhone · 9ABCDEF0'}).click();
  await expect(panel.locator('[data-cloud-device="offline-phone"]')).toHaveCount(0);
  await expect(modal).toBeHidden();await expect(panel.locator('[data-cloud-device="online-phone"]')).toContainText('Online');
  await expect(page.locator('[data-cloud-result]')).toHaveText('Device unpaired.');
  expect(await page.evaluate(()=>window.cloudAllCalls.filter(call=>call.action==='delete-device'))).toEqual([
    {action:'delete-device',origin:'https://relay.example.test',account_id:'account-original',gateway_id:'gateway-original',binding_id:'offline-phone'}
  ]);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

test('switching language keeps pending operations disabled and never retries failed writes',async({page})=>{
  await openRenewal(page);
  await page.evaluate(()=>window.cloudPendingAction='redeem');
  await page.locator('[data-cloud-code]').fill('TESTONLY234567AB');
  await page.locator('[data-cloud-action="redeem"]').click();
  await expect(page.locator('[data-cloud-action="login"]')).toBeDisabled();
  await language(page,'en');
  await expect(page.locator('[data-cloud-result]')).toHaveText('Working...');
  await expect(page.locator('[data-cloud-action="redeem"]')).toBeDisabled();
  await expect(page.locator('[data-cloud-server]')).toBeDisabled();
  await expect(page.locator('[data-cloud-open-login]')).toBeDisabled();
  await expect(page.locator('[data-cloud-device-settings="pinned-original"]')).toBeDisabled();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'redeem',code:'TESTONLY234567AB'}]);
  await page.evaluate(()=>{window.cloudErrors.redeem='Cloud service: network_or_certificate_error';window.finishCloud();});
  await expect(page.locator('[data-cloud-action="redeem"]')).toBeEnabled();
  await expect(page.locator('[data-cloud-result]')).toContainText('(network_or_certificate_error)');
  await language(page,'zh');
  await expect(page.locator('[data-cloud-result]')).toContainText(chinese);
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'redeem',code:'TESTONLY234567AB'}]);
});

test('confirmed redemption updates service dates and translates feedback without repeating the code',async({page})=>{
  await openRenewal(page);
  await page.evaluate(()=>{
    const entitlement={...window.cloudStatus.entitlement,expires_at:'2030-06-01T00:00:00Z'};
    window.cloudResponses.redeem={redeemed:true,entitlement,refresh_error:'',cloud:{...window.cloudStatus,entitlement}};
  });
  await page.locator('[data-cloud-code]').fill('TESTONLY234567AB');await action(page,'redeem');
  await expect(page.locator('[data-cloud-result]')).toContainText(chinese);
  await expect(page.locator('[data-cloud-code]')).toHaveValue('');
  const calls=await page.evaluate(()=>window.cloudCalls);
  await language(page,'en');
  await expect(page.locator('[data-cloud-result]')).toHaveText('Service days redeemed. Service status refreshed.');
  const date=await page.evaluate(()=>new Date('2030-06-01T00:00:00Z').toLocaleString('en-US'));
  await expect(page.locator('[data-cloud-entitlement]')).toHaveText('Active until '+date);
  await language(page,'zh');expect(await page.evaluate(()=>window.cloudCalls)).toEqual(calls);
  expect(calls.map(call=>call.action)).toEqual(['redeem','status']);
});

test('confirmed redemption with a status refresh failure warns against redeeming again in either language',async({page})=>{
  await openRenewal(page);
  await page.evaluate(()=>window.cloudResponses.redeem={redeemed:true,entitlement:null,refresh_error:'network_or_certificate_error',cloud:{...window.cloudStatus,enabled:false,entitlement:null,entitlement_error:'network_or_certificate_error'}});
  await page.locator('[data-cloud-code]').fill('TESTONLY234567AB');await action(page,'redeem');
  await expect(page.locator('[data-cloud-result]')).toContainText(chinese);
  await language(page,'en');
  await expect(page.locator('[data-cloud-result]')).toHaveText('Service days redeemed, but service status could not be verified. Do not redeem again.');
  await page.evaluate(()=>{window.cloudNow+=5000;return window.cloudTick();});
  expect(await page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual(['redeem','status']);
  expect(await page.evaluate(()=>window.cloudCalls.filter(call=>call.action==='redeem').length)).toBe(1);
});

test('sponsorship appears only for a signed-in official cloud account',async({page},testInfo)=>{
  const sponsor=page.locator('[data-cloud-sponsor]');
  await openRenewal(page);
  await expect(sponsor).toBeHidden();
  await page.evaluate(()=>{window.cloudStatus={configured:false,enabled:false};window.CloudPanel.update(window.cloudStatus);});
  await expect(sponsor).toBeHidden();
  await page.screenshot({path:testInfo.outputPath('cloud-sponsor-signed-out.png')});
  await openLogin(page);
  await page.locator('[data-cloud-server]').selectOption('custom');
  await expect(sponsor).toBeHidden();
  await page.locator('[data-cloud-origin]').fill('https://bridge.apijr.xyz');
  await expect(sponsor).toBeHidden();
  await language(page,'en');
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await expect(sponsor).toBeHidden();
  await page.locator('[data-cloud-server]').selectOption('official');
  await expect(sponsor).toBeHidden();
  await page.locator('[data-cloud-server]').selectOption('custom');
  await closeLogin(page);
  for(const entitlement of [null,{required:true,active:false,expires_at:null},{required:true,active:true,expires_at:'2031-01-01T00:00:00Z'},{required:true,active:false,expires_at:'2029-01-01T00:00:00Z'}]){
    await page.evaluate(entitlement=>{
      window.cloudStatus={...window.cloudOriginalAccount,origin:'https://bridge.apijr.xyz',entitlement};
      window.CloudPanel.update(window.cloudStatus);
    },entitlement);
    await openRenewal(page);
    await expect(sponsor).toBeVisible();
  }
  await page.evaluate(()=>window.CloudPanel.update(window.cloudOriginalAccount));
  await openRenewal(page);
  await expect(sponsor).toBeHidden();
  expect(await page.evaluate(()=>window.cloudAllCalls)).toEqual([{action:'devices'},{action:'devices'}]);
  await page.evaluate(()=>{
    window.cloudStatus={...window.cloudOriginalAccount,origin:'https://bridge.apijr.xyz'};
    window.CloudPanel.update(window.cloudStatus);
  });
  await openRenewal(page);
  await expect(sponsor).toBeVisible();
  await language(page,'zh');
  await page.screenshot({path:testInfo.outputPath('cloud-sponsor-signed-in.png')});
  await action(page,'logout');
  await expect(sponsor).toBeHidden();
  await language(page,'en');
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await expect(sponsor).toBeHidden();
  expect(await page.evaluate(()=>window.cloudAllCalls)).toEqual([{action:'devices'},{action:'devices'},{action:'devices'},{action:'logout'}]);
});

test('sponsor purchase opens a QR dialog, preserves drafts and fits both UI languages',async({page},testInfo)=>{
  const qr=await sponsorImage();
  await page.evaluate(qr=>{
    window.cloudOpened=[];
    window.bridgeDesktop.open=async target=>window.cloudOpened.push(target);
    window.cloudResponses.sponsorship=qr;
    window.cloudStatus={...window.cloudOriginalAccount,origin:'https://bridge.apijr.xyz'};
    window.CloudPanel.update(window.cloudStatus);
  },qr);
  await openRenewal(page);
  const sponsor=page.locator('[data-cloud-sponsor]'),button=page.locator('[data-cloud-open-sponsor]');
  const modal=page.locator('#cloud-sponsor-dialog'),image=page.locator('[data-cloud-sponsor-qr-image]');
  await page.locator('[data-cloud-code]').fill('UNSENT-TEST-CODE');
  await expect(button).toHaveText('购买官方云服务 30 天激活码（闲鱼）');
  await button.click();
  await expect(modal).toBeVisible();await expect(image).toBeVisible();await expect(image).toHaveAttribute('src',qr.image);
  await expect(page.locator('[data-cloud-show-sponsor-qr]')).toHaveCount(0);
  expect(await modal.evaluate(node=>node.closest('form'))).toBeNull();
  for(const locale of ['zh','en']){
    await language(page,locale);
    const box=await modal.boundingBox(),viewport=page.viewportSize();
    expect(box.x).toBeGreaterThanOrEqual(0);expect(box.x+box.width).toBeLessThanOrEqual(viewport.width);
    expect(box.y).toBeGreaterThanOrEqual(0);expect(box.y+box.height).toBeLessThanOrEqual(viewport.height);
    expect(await modal.evaluate(node=>node.scrollWidth<=node.clientWidth)).toBe(true);
    const screenshot=testInfo.outputPath('cloud-sponsor-'+locale+'.png');
    await page.screenshot({path:screenshot});
    await testInfo.attach('cloud-sponsor-'+locale,{path:screenshot,contentType:'image/png'});
  }
  await expect(button).toHaveText('Buy a 30-day Official Cloud activation code (Xianyu)');
  await page.keyboard.press('Escape');await expect(modal).toBeHidden();await expect(button).toBeFocused();
  await button.click();await expect(modal).toBeVisible();await page.mouse.click(4,4);await expect(modal).toBeHidden();
  await button.click();await page.locator('[data-cloud-close-sponsor]').click();await expect(modal).toBeHidden();
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await expect(page.locator('[data-cloud-code]')).toHaveValue('UNSENT-TEST-CODE');
  expect(await page.evaluate(()=>({opened:window.cloudOpened,cloud:window.cloudCalls,submissions:window.settingsSubmissions}))).toEqual({opened:[],cloud:Array.from({length:3},()=>({action:'sponsorship',origin:'https://bridge.apijr.xyz'})),submissions:0});
});

test('sponsor QR retries on reopening and closes on a custom account or logout',async({page})=>{
  const qr=await sponsorImage();
  await page.evaluate(qr=>{
    window.cloudErrors.sponsorship='synthetic QR failure';window.cloudResponses.sponsorship=qr;
    window.cloudStatus={...window.cloudOriginalAccount,origin:'https://bridge.apijr.xyz'};window.CloudPanel.update(window.cloudStatus);
  },qr);
  await openRenewal(page);
  const button=page.locator('[data-cloud-open-sponsor]'),image=page.locator('[data-cloud-sponsor-qr-image]'),modal=page.locator('#cloud-sponsor-dialog');
  await button.click();await expect(modal).toBeVisible();await expect(image).toBeHidden();
  await expect(page.locator('[data-cloud-sponsor-qr-status]')).toHaveText('无法加载二维码，请关闭后重试。');
  await language(page,'en');await expect(page.locator('[data-cloud-sponsor-qr-status]')).toHaveText('Could not load the QR code. Close it and try again.');
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
  await page.evaluate(()=>delete window.cloudErrors.sponsorship);
  await page.locator('[data-cloud-close-sponsor]').click();await button.click();await expect(image).toBeVisible();
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(2);
  await page.evaluate(()=>window.CloudPanel.update(window.cloudOriginalAccount));await expect(modal).toBeHidden();
  expect(await page.evaluate(()=>({cloud:window.cloudCalls,settings:window.settingsSubmissions}))).toEqual({cloud:Array.from({length:2},()=>({action:'sponsorship',origin:'https://bridge.apijr.xyz'})),settings:0});
  await page.evaluate(()=>{
    window.CloudPanel.update(window.cloudStatus);
    window.cloudPendingAction='sponsorship';
  });
  await openRenewal(page);
  await button.click();await expect(modal).toBeVisible();
  await expect(page.locator('[data-cloud-sponsor-qr-status]')).toHaveText('Loading QR code...');
  await page.evaluate(()=>{
    window.cloudStatus={configured:false,enabled:false};
    window.CloudPanel.update(window.cloudStatus);
  });
  await expect(modal).toBeHidden();await expect(page.locator('[data-cloud-sponsor]')).toBeHidden();
  await page.evaluate(()=>window.finishCloud());
  await expect(page.locator('[data-cloud-sponsor-qr-status]')).toHaveText('');
  await expect(modal).toBeHidden();await expect(page.locator('[data-cloud-sponsor]')).toBeHidden();
});

test('enabled web cloud access provides Open, Copy and Scan in network access',async({page},testInfo)=>{
  const origin='https://web.example.test:18787';
  const capability=await withWebAddressQR({web_client:{enabled:true,origin}});
  await page.evaluate(capability=>Object.assign(window.cloudResponses.capabilities,capability),capability);
  const qr=page.locator('[data-cloud-open-web-qr]'),dialog=page.locator('#cloud-web-qr-dialog');
  await expect(qr).toBeHidden();
  await page.locator('[data-cloud-web-allow]').check();
  const address=page.locator('#cloud-account [data-cloud-web-address]');
  await expect(address).toBeVisible();await expect(address).toHaveText(origin);
  await expect(qr).toHaveAccessibleName('网页访问二维码');
  await qr.click();
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveAccessibleDescription(origin);
  await expect(dialog.locator('img')).toHaveAttribute('src',capability.web_address_qr_image);
  await dialog.locator('img').evaluate(image=>image.decode());
  await page.emulateMedia({colorScheme:'dark'});
  await language(page,'en');await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  await expect(dialog).toHaveAccessibleName('Web cloud QR code');
  await page.keyboard.press('Escape');await expect(dialog).toBeHidden();await expect(qr).toBeFocused();
  expect(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth)).toBe(false);
  await page.screenshot({path:testInfo.outputPath('web-cloud-address.png')});
  await page.evaluate(()=>{
    Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async value=>{window.cloudCopied=value;}}});
    window.feedback=()=>{};
  });
  await page.locator('#cloud-account [data-cloud-copy-web]').click();
  expect(await page.evaluate(()=>window.cloudCopied)).toBe(origin);
  await address.click();
  expect(await page.evaluate(()=>window.openedTargets)).toEqual([origin]);
  await qr.click();
  await expect(dialog.locator('img')).toBeVisible();
  await page.evaluate(()=>{window.cloudStatus.web_access={allowed:false,revision:2,error:''};window.CloudPanel.update(window.cloudStatus);});
  await expect(dialog).toBeHidden();
  await expect(page.locator('[data-panel="overview"]')).not.toContainText(origin);
  await expect(qr).toBeHidden();await expect(address).toHaveText('');
  await expect(dialog.locator('img')).not.toHaveAttribute('src',/.+/);
  expect(await page.evaluate(()=>window.cloudAllCalls.slice(2))).toEqual([
    {action:'open-web',origin:'https://relay.example.test',account_id:'account-original',gateway_id:'gateway-original',expected_revision:1,web_origin:origin}
  ]);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

test('the legacy overview hides invalid addresses and shows a translated QR error when an image is unavailable',async({page})=>{
  await page.evaluate(()=>{
    document.querySelector('[data-panel="network"]').hidden=true;
    document.querySelector('[data-panel="overview"]').hidden=false;
    window.cloudStatus.web_access={allowed:true,revision:1,error:''};
    window.cloudResponses.capabilities.web_client={enabled:true,origin:'https://web.example.test/path'};
    window.CloudPanel.update(window.cloudStatus);
  });
  const list=page.locator('#cloud-addresses');
  await expect(list).toBeHidden();
  await expect.poll(()=>page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual(['capabilities']);
  await page.evaluate(()=>{
    window.cloudStatus.web_access={allowed:false,revision:2,error:''};
    window.CloudPanel.update(window.cloudStatus);
    window.cloudResponses.capabilities.web_client.origin='https://web.example.test';
    window.cloudStatus.web_access={allowed:true,revision:3,error:''};
    window.CloudPanel.update(window.cloudStatus);
  });
  const row=list.locator('.entity-row');
  await expect(row.locator('.row-title')).toHaveText('网页云接入');
  await row.getByRole('button',{name:'扫码',exact:true}).click();
  const dialog=page.locator('#cloud-web-qr-dialog');
  await expect(dialog.locator('[data-cloud-web-qr-error]')).toHaveText('无法生成二维码。');
  await expect(dialog.locator('img')).toBeHidden();
  await language(page,'en');
  await expect(dialog.locator('[data-cloud-web-qr-error]')).toHaveText('Could not generate the QR code.');
  await expect(row.locator('.row-title')).toHaveText('Web cloud address');
  await page.evaluate(()=>{
    window.cloudStatus.enabled=false;
    window.CloudPanel.update(window.cloudStatus);
  });
  await expect(dialog).toBeHidden();
  await expect(list).toBeHidden();
  await expect(list).toBeEmpty();
});

test('new accounts use the official server and the login dialog fits wide and narrow screens',async({page},testInfo)=>{
  await page.evaluate(()=>{window.cloudStatus={configured:false,enabled:false};window.CloudPanel.update(window.cloudStatus);});
  await expect(page.locator('#cloud-renewal')).toBeHidden();
  await openLogin(page);
  await expect(page.locator('[data-cloud-server]')).toHaveValue('official');
  await expect(page.locator('[data-cloud-origin]')).toBeHidden();
  await expect(page.locator('[data-cloud-origin]')).toBeDisabled();
  await expect(page.locator('[data-cloud-official-address]')).toHaveCount(0);
  await expect(page.locator('#cloud-login-dialog')).not.toContainText('bridge.apijr.xyz');
  await expect(page.locator('[data-cloud-server]')).toBeFocused();
  await language(page,'en');
  await expect(page.getByRole('dialog')).toHaveAccessibleName('Sign In to Cloud');
  const box=await page.locator('#cloud-login-dialog').boundingBox(),viewport=page.viewportSize();
  expect(box.x).toBeGreaterThanOrEqual(0);expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.width).toBeLessThanOrEqual(viewport.width);expect(box.height).toBeLessThanOrEqual(viewport.height);
  expect(await page.locator('#cloud-login-dialog').evaluate(node=>node.scrollWidth<=node.clientWidth)).toBe(true);
  expect(await page.evaluate(()=>document.querySelector('#cloud-login-dialog').closest('form'))).toBeNull();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  const screenshot=testInfo.outputPath('cloud-login-dialog.png');
  await page.screenshot({path:screenshot});
  await testInfo.attach('cloud-login-dialog',{path:screenshot,contentType:'image/png'});
});

test('the custom server form keeps a readable GitHub link and its login draft across themes',async({page},testInfo)=>{
  await page.evaluate(()=>{window.cloudStatus={configured:false,enabled:false};window.CloudPanel.update(window.cloudStatus);});
  await openLogin(page);
  const server=page.locator('[data-cloud-server]'),source=page.locator('[data-cloud-server-source]');
  const origin=page.locator('[data-cloud-origin]'),login=page.locator('[data-cloud-login]');
  const modal=page.locator('#cloud-login-dialog');
  await expect(source).toBeHidden();await server.selectOption('custom');
  await expect(source).toHaveText('服务端源码（GitHub）↗');
  await origin.fill('https://relay.example.test:9443');await login.fill('example@example.test');
  for(const [theme,surface] of [['light','rgb(255, 255, 255)'],['dark','rgb(34, 39, 49)']]){
    await page.emulateMedia({colorScheme:theme});
    await page.evaluate(value=>document.documentElement.dataset.theme=value,theme);
    await expect(modal).toHaveCSS('background-color',surface);
    expect((await server.boundingBox()).height).toBeGreaterThanOrEqual(40);
    const ratios=await modal.evaluate(node=>{
      const luminance=color=>color.match(/\d+/g).slice(0,3).map(Number).map(n=>n/255)
        .reduce((sum,n,index)=>sum+(.04045>=n?n/12.92:((n+.055)/1.055)**2.4)*[.2126,.7152,.0722][index],0);
      const surface=luminance(getComputedStyle(node).backgroundColor);
      return [...node.querySelectorAll('h2,#cloud-login-help,[data-cloud-server-source]')].map(item=>{
        const ink=luminance(getComputedStyle(item).color);
        return (Math.max(ink,surface)+.05)/(Math.min(ink,surface)+.05);
      });
    });
    expect(Math.min(...ratios)).toBeGreaterThanOrEqual(4.5);
    await modal.screenshot({path:testInfo.outputPath('self-host-'+theme+'.png')});
  }
  await source.click();
  await expect(origin).toHaveValue('https://relay.example.test:9443');await expect(login).toHaveValue('example@example.test');
  await language(page,'en');await expect(source).toHaveText('Server source on GitHub ↗');
  await server.selectOption('official');await expect(source).toBeHidden();
  expect(await page.evaluate(()=>({targets:window.openedTargets,calls:window.cloudAllCalls,submissions:window.settingsSubmissions})))
    .toEqual({targets:['cloud-server-source'],calls:[],submissions:0});
});

test('closing or dismissing login clears only the password and never submits settings',async({page})=>{
  await openLogin(page);
  await page.locator('[data-cloud-password]').fill('test-password-to-clear');
  await page.locator('[data-cloud-login]').fill('draft-user-to-keep');
  await page.keyboard.press('Escape');
  await expect(page.locator('#cloud-login-dialog')).toBeHidden();
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('[data-cloud-open-login]')).toBeFocused();
  await openLogin(page);
  await expect(page.locator('[data-cloud-login]')).toHaveValue('draft-user-to-keep');
  await expect(page.locator('[data-cloud-origin]')).toHaveValue('https://relay.example.test');
  await page.locator('[data-cloud-password]').fill('another-test-password');
  await page.mouse.click(4,4);
  await expect(page.locator('#cloud-login-dialog')).toBeHidden();
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

test('login submits once to the selected server and closes only after the account is confirmed',async({page})=>{
  await page.evaluate(()=>{
    window.cloudStatus={configured:false,enabled:false};window.CloudPanel.update(window.cloudStatus);
    window.cloudResponses.login={configured:true,enabled:false,origin:'https://bridge.apijr.xyz',account_id:'new-account',login:'new-user',gateway_id:'new-gateway',entitlement:{required:true,active:false,expires_at:null,server_time:new Date(window.cloudNow).toISOString()},runtime:{state:'disabled'},bindings:[]};
  });
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('new-user');
  await page.locator('[data-cloud-password]').fill('synthetic-test-password');
  await page.locator('[data-cloud-password]').press('Enter');
  await expect(page.locator('#cloud-login-dialog')).toBeHidden();
  await expect(page.locator('[data-cloud-open-renewal]')).toBeFocused();
  await expect(page.locator('#cloud-renewal')).toBeHidden();
  await expect(page.locator('[data-cloud-entitlement]')).toHaveText('云服务未激活或已到期');
  await expect(page.locator('#cloud-account')).not.toContainText('bridge.apijr.xyz');
  await language(page,'en');
  await expect(page.locator('[data-cloud-entitlement]')).toHaveText('Cloud service inactive');
  await language(page,'zh');
  await expect(page.locator('[data-cloud-result]')).toContainText(chinese);
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('[data-cloud-action="pairing"]')).toHaveCount(0);
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([
    {action:'login',origin:'https://bridge.apijr.xyz',login:'new-user',password:'synthetic-test-password'},
    {action:'status'}
  ]);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
  expect(await page.evaluate(()=>window.cloudStatus.enabled)).toBe(false);
});

test('a retired official account uses the standard logout and sign-in controls',async({page})=>{
  await page.evaluate(()=>{
    window.cloudStatus={...window.cloudOriginalAccount,origin:'https://bridge.waken.cloudns.be:8787'};
    window.cloudResponses.login={...window.cloudOriginalAccount,origin:'https://bridge.apijr.xyz',gateway_id:'new-gateway',bindings:[]};
    window.cloudResponses.logout={remote_logout_confirmed:false,logout_error:'network_or_certificate_error'};
    window.CloudPanel.update(window.cloudStatus);
  });
  const entry=page.locator('[data-cloud-open-login]'),modal=page.locator('#cloud-login-dialog');
  await expect(entry).toBeHidden();
  await expect(page.getByRole('button',{name:'重新登录',exact:true})).toHaveCount(0);
  await expect(page.locator('#cloud-renewal')).toBeHidden();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await language(page,'en');
  await page.locator('[data-cloud-action="logout"]').click();
  await expect(page.locator('[data-cloud-result]')).toContainText('Signed out locally.');
  await expect(entry).toHaveText('Sign In to Cloud');
  await entry.click();
  await expect(page.locator('[data-cloud-server]')).toHaveValue('official');
  await expect(page.locator('[data-cloud-server]')).toBeEnabled();
  await expect(page.locator('[data-cloud-login]')).toHaveValue('original-user');
  await page.locator('[data-cloud-password]').fill('synthetic-test-password');
  await page.locator('[data-cloud-password]').press('Enter');
  await expect(modal).toBeHidden();
  await expect(page.locator('[data-cloud-entitlement]')).toContainText('Active until');
  await expect(page.locator('[data-cloud-web-allow]')).not.toBeChecked();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([
    {action:'logout'},
    {action:'login',origin:'https://bridge.apijr.xyz',login:'original-user',password:'synthetic-test-password'},
    {action:'status'}
  ]);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

test('pending login blocks dismissal and server changes without replaying an unknown write',async({page})=>{
  await page.evaluate(()=>window.cloudPendingAction='login');
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('test-user');
  await page.locator('[data-cloud-password]').fill('synthetic-test-password');
  await page.locator('[data-cloud-action="login"]').click();
  await expect(page.locator('[data-cloud-server]')).toBeDisabled();
  await expect(page.locator('[data-cloud-origin]')).toBeDisabled();
  await expect(page.locator('[data-cloud-close-login]')).toBeDisabled();
  for(const view of ['forgot','register'])await expect(page.locator('[data-cloud-view="'+view+'"]')).toBeDisabled();
  await page.keyboard.press('Escape');
  await page.mouse.click(4,4);
  await expect(page.locator('#cloud-login-dialog')).toBeVisible();
  await language(page,'en');
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('Working...');
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
  await page.evaluate(()=>{window.cloudErrors.login='Cloud service: network_or_certificate_error';window.finishCloud();});
  await expect(page.locator('[data-cloud-action="login"]')).toBeEnabled();
  await expect(page.locator('#cloud-login-dialog')).toBeVisible();
  await expect(page.locator('[data-cloud-login-result]')).toContainText('(network_or_certificate_error)');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await language(page,'zh');
  await expect(page.locator('[data-cloud-login-result]')).toContainText(chinese);
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

test('an incomplete login receipt cannot close the dialog or claim success from an existing account',async({page})=>{
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('test-user');
  await page.locator('[data-cloud-password]').fill('synthetic-test-password');
  await action(page,'login');
  await expect(page.locator('#cloud-login-dialog')).toBeVisible();
  await language(page,'en');
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('The cloud sign-in result could not be confirmed. Refresh status before trying again.');
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
  expect(await page.evaluate(()=>window.cloudStatus.configured)).toBe(false);
});

test('registration and recovery links are visible with conventional login hierarchy',async({page},testInfo)=>{
  await page.evaluate(()=>{window.cloudStatus={configured:false,enabled:false};window.CloudPanel.update(window.cloudStatus);});
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('');
  await expect(page.locator('#cloud-login-dialog details')).toHaveCount(0);
  await expect(page.locator('[data-cloud-forgot-link]')).toBeVisible();
  await expect(page.locator('[data-cloud-signup-link] button')).toBeVisible();
  await expect(page.locator('[data-cloud-verification-link]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-email-code-field]')).toBeHidden();
  await expect(page.locator('[data-cloud-action="capabilities"]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-capabilities]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-password-confirm]')).toBeHidden();
  await expect(page.locator('[data-cloud-password-confirm]')).toBeDisabled();
  const submit=await page.locator('[data-cloud-auth-submit]').boundingBox(),signup=await page.locator('[data-cloud-signup-link]').boundingBox();
  expect(signup.y).toBeGreaterThanOrEqual(submit.y+submit.height);
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  const screenshot=testInfo.outputPath('cloud-login-visible-links.png');
  await page.screenshot({path:screenshot});
  await testInfo.attach('cloud-login-visible-links',{path:screenshot,contentType:'image/png'});
  await language(page,'en');
  await expect(page.locator('[data-cloud-forgot-link]')).toHaveText('Forgot password?');
  await expect(page.locator('[data-cloud-signup-link]')).toHaveText("Don't have an account? Create an account");
  await expect(page.locator('[data-cloud-verification-link]')).toHaveCount(0);
});

test('forgot password activates only from its button, not the password row whitespace or label',async({page})=>{
  await openLogin(page);
  await page.locator('[data-cloud-password]').fill('unsent-password-draft');
  for(const locale of ['zh','en']){
    await language(page,locale);
    const link=await page.locator('[data-cloud-forgot-link]').boundingBox();
    const input=await page.locator('[data-cloud-password]').boundingBox();
    const heading=await page.locator('.cloud-field-heading').boundingBox();
    for(const point of [
      {x:link.x-6,y:link.y+link.height/2},
      {x:heading.x+heading.width/2,y:heading.y+heading.height/2},
      {x:input.x+input.width/2,y:input.y-4},
    ]){
      await page.mouse.click(point.x,point.y);
      await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','login');
      await expect(page.locator('[data-cloud-password]')).toHaveValue('unsent-password-draft');
    }
    await page.locator('[data-cloud-password-label]').click();
    await expect(page.locator('[data-cloud-password]')).toBeFocused();
    await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','login');
    await page.locator('[data-cloud-password]').click();
    await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','login');
    expect(await page.locator('[data-cloud-password]').evaluate(node=>node.labels.length===1&&node.labels[0].control===node)).toBe(true);
    expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
    await page.locator('[data-cloud-forgot-link]').click();
    await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','forgot');
    expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
    await page.locator('[data-cloud-view="login"]').click();
    await page.locator('[data-cloud-password]').fill('unsent-password-draft');
  }
  await page.locator('[data-cloud-forgot-link]').focus();
  await page.locator('[data-cloud-forgot-link]').press('Enter');
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','forgot');
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
});

test('registration verifies the email before displaying passwords or creating an account',async({page},testInfo)=>{
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('signup@example.test');
  await page.locator('[data-cloud-password]').fill('login-password-to-clear');
  await authView(page,'register');
  await page.locator('[data-cloud-server]').selectOption('official');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('[data-cloud-login]')).toHaveValue('signup@example.test');
  await expect(page.locator('[data-cloud-login]')).toHaveAttribute('type','email');
  await expect(page.locator('[data-cloud-password]')).toBeHidden();
  await expect(page.locator('[data-cloud-password]')).toBeDisabled();
  await expect(page.locator('[data-cloud-password-confirm]')).toBeHidden();
  await expect(page.locator('[data-cloud-email-code-field]')).toBeVisible();
  await expect(page.locator('[data-cloud-forgot-link]')).toBeHidden();
  await expect(page.locator('[data-cloud-back-link]')).toBeVisible();
  await expect(page.locator('[data-cloud-verification-link]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-action="capabilities"]')).toHaveCount(0);
  await expect(page.locator('[data-cloud-auth-submit]')).toBeDisabled();
  await page.locator('[data-cloud-email-code]').fill('12345');
  await expect(page.locator('[data-cloud-auth-submit]')).toBeDisabled();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await language(page,'en');
  await expect(page.getByRole('dialog')).toHaveAccessibleName('Create a cloud account');
  await expect(page.locator('[data-cloud-resend-code]')).toHaveText('Get code');
  await language(page,'zh');
  await page.locator('[data-cloud-email-code]').fill('');
  const registrationScreenshot=testInfo.outputPath('cloud-registration-view.png');
  await page.locator('#cloud-login-dialog').screenshot({path:registrationScreenshot});
  await testInfo.attach('cloud-registration-view',{path:registrationScreenshot,contentType:'image/png'});
  await page.locator('[data-cloud-resend-code]').click();
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await expect(page.locator('[data-cloud-login-result]')).toContainText(chinese);
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  await expect(page.locator('[data-cloud-email-code]')).toBeFocused();
  await expect(page.locator('[data-cloud-login]')).toHaveJSProperty('readOnly',false);
  await expect(page.locator('[data-cloud-resend-code]')).toBeDisabled();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'signup-code',origin:'https://bridge.apijr.xyz',login:'signup@example.test'}]);
  await page.locator('[data-cloud-email-code]').fill('012345');
  await page.locator('[data-cloud-email-code]').press('Enter');
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','password');
  await expect(page.locator('[data-cloud-password]')).toBeFocused();
  await expect(page.locator('[data-cloud-password]')).toHaveAttribute('autocomplete','new-password');
  await expect(page.locator('[data-cloud-password-confirm]')).toBeVisible();
  await expect(page.locator('[data-cloud-email-code-field]')).toBeHidden();
  await expect(page.locator('[data-cloud-login]')).toHaveJSProperty('readOnly',true);
  await expect(page.locator('[data-cloud-email-back]')).toBeVisible();
  await page.locator('[data-cloud-password]').fill('synthetic-password');
  await page.locator('[data-cloud-password-confirm]').fill('mismatched-password');
  await page.locator('[data-cloud-auth-submit]').click();
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(2);
  expect(await page.locator('[data-cloud-password-confirm]').evaluate(node=>node.validity.customError)).toBe(true);
  await language(page,'en');
  await expect(page.getByRole('dialog')).toHaveAccessibleName('Set your password');
  expect(await page.locator('[data-cloud-password-confirm]').evaluate(node=>node.validationMessage)).toBe('Passwords do not match.');
  await page.locator('[data-cloud-password-confirm]').fill('synthetic-password');
  await language(page,'zh');
  const passwordScreenshot=testInfo.outputPath('cloud-registration-password-view.png');
  await page.locator('#cloud-login-dialog').screenshot({path:passwordScreenshot});
  await testInfo.attach('cloud-registration-password-view',{path:passwordScreenshot,contentType:'image/png'});
  await page.locator('[data-cloud-auth-submit]').click();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','login');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('[data-cloud-password-confirm]')).toHaveValue('');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([
    {action:'signup-code',origin:'https://bridge.apijr.xyz',login:'signup@example.test'},
    {action:'signup-verify',origin:'https://bridge.apijr.xyz',login:'signup@example.test',verification_code:'012345'},
    {action:'register',origin:'https://bridge.apijr.xyz',login:'signup@example.test',registration_token:'t'.repeat(43),password:'synthetic-password'}
  ]);
  expect(await page.evaluate(()=>window.cloudStatus.configured)).toBe(false);
  expect(await page.evaluate(()=>window.settingsSubmissions)).toBe(0);
});

test('forgot password submits only the email and presents privacy-preserving feedback',async({page},testInfo)=>{
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('reset@example.test');
  await page.locator('[data-cloud-password]').fill('password-not-to-send');
  await authView(page,'forgot');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('[data-cloud-password]')).toBeDisabled();
  await expect(page.locator('[data-cloud-password]')).toBeHidden();
  await expect(page.locator('[data-cloud-password-confirm]')).toBeHidden();
  await expect(page.locator('[data-cloud-email-code-field]')).toBeHidden();
  await expect(page.locator('[data-cloud-login]')).toBeFocused();
  await language(page,'en');
  await expect(page.getByRole('dialog')).toHaveAccessibleName('Reset your password');
  await expect(page.locator('[data-cloud-auth-submit]')).toHaveText('Send reset link');
  await page.locator('[data-cloud-login]').press('Enter');
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('If this account exists, a password reset link will be sent to its verified email address.');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'forgot',origin:'https://relay.example.test',login:'reset@example.test'},{action:'status'}]);
  await language(page,'zh');
  await expect(page.locator('[data-cloud-login-result]')).toContainText(chinese);
  await testInfo.attach('cloud-password-reset-view',{body:await page.screenshot(),contentType:'image/png'});
  await authView(page,'login');
  await expect(page.locator('[data-cloud-login]')).toHaveValue('reset@example.test');
  await expect(page.locator('[data-cloud-server]')).toHaveValue('custom');
  await expect(page.locator('[data-cloud-login-result]')).toBeEmpty();
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(2);
});

test('a received code can be entered directly in registration without a separate verification link',async({page})=>{
  await openLogin(page);
  await expect(page.locator('[data-cloud-verification-link]')).toHaveCount(0);
  await page.locator('[data-cloud-login]').fill('verify@example.test');
  await authView(page,'register');
  await expect(page.locator('[data-cloud-verification-link]')).toHaveCount(0);
  await language(page,'en');
  await expect(page.locator('[data-cloud-resend-code]')).toHaveText('Get code');
  await language(page,'zh');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await expect(page.locator('[data-cloud-password-field]')).toBeHidden();
  await expect(page.locator('[data-cloud-back-link]')).toBeVisible();
  await expect(page.locator('[data-cloud-email-code]')).toBeVisible();
  await page.locator('[data-cloud-email-code]').fill('12345');
  await expect(page.locator('[data-cloud-auth-submit]')).toBeDisabled();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await page.locator('[data-cloud-email-code]').fill('12345a');
  await expect(page.locator('[data-cloud-auth-submit]')).toBeDisabled();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await page.locator('[data-cloud-email-code]').fill('012345');
  await language(page,'en');
  await expect(page.getByRole('dialog')).toHaveAccessibleName('Create a cloud account');
  await expect(page.locator('[data-cloud-auth-submit]')).toHaveText('Verify your email');
  await expect(page.locator('#cloud-login-help')).toHaveText('Enter your email address, get a code, then verify it before setting a password.');
  await page.locator('[data-cloud-email-code]').press('Enter');
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','password');
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  await expect(page.locator('[data-cloud-email-code-field]')).toBeHidden();
  await expect(page.locator('#cloud-login-help')).toHaveText('Email verified. Set a password to finish creating your account.');
  await expect(page.locator('[data-cloud-login-result]')).toBeEmpty();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'signup-verify',origin:'https://relay.example.test',login:'verify@example.test',verification_code:'012345'}]);
  expect(await page.evaluate(()=>window.cloudStatus.configured)).toBe(false);
  await authView(page,'login');
  await expect(page.locator('[data-cloud-verification-link]')).toHaveCount(0);
  await authView(page,'forgot');
  await expect(page.locator('[data-cloud-verification-link]')).toHaveCount(0);
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
});

test('resending codes is confined to registration, enforces the cooldown and survives language repaint',async({page})=>{
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('resend@example.test');
  await authView(page,'register');
  await language(page,'en');
  await page.locator('[data-cloud-email-code]').fill('123456');
  await page.locator('[data-cloud-resend-code]').click();
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  await expect(page.locator('[data-cloud-resend-code]')).toBeDisabled();
  await expect(page.locator('[data-cloud-resend-code]')).toHaveText('Get another code in 60s');
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('If this email can be registered, a six-digit code will be sent. It expires after 10 minutes.');
  await page.locator('[data-cloud-email-code]').fill('654321');
  await language(page,'zh');
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('654321');
  await expect(page.locator('[data-cloud-resend-code]')).toHaveText(chinese);
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'signup-code',origin:'https://relay.example.test',login:'resend@example.test'}]);
  await page.evaluate(()=>{window.cloudNow+=60000;return window.cloudTick();});
  await expect(page.locator('[data-cloud-resend-code]')).toBeEnabled();
  await page.locator('[data-cloud-resend-code]').click();
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(2);
  await authView(page,'login');
  await expect(page.locator('[data-cloud-email-code-field]')).toBeHidden();
  await authView(page,'forgot');
  await expect(page.locator('[data-cloud-email-code-field]')).toBeHidden();
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(2);
});

test('changing the server or closing registration discards the email code without submitting it',async({page})=>{
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('scoped@example.test');
  await authView(page,'register');
  await page.locator('[data-cloud-email-code]').fill('012345');
  await page.locator('[data-cloud-server]').selectOption('official');
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  await expect(page.locator('#cloud-login-dialog')).not.toContainText('bridge.apijr.xyz');
  await authView(page,'register');
  await page.locator('[data-cloud-email-code]').fill('654321');
  await closeLogin(page);
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  expect(await page.evaluate(()=>window.cloudStatus.configured)).toBe(false);
});

test('an unconfirmed code result stays in registration and never grants login or retries',async({page})=>{
  await openLogin(page);
  await page.locator('[data-cloud-login]').fill('unknown@example.test');
  await authView(page,'register');
  await page.evaluate(()=>{window.cloudResponses['signup-verify']={};window.cloudPendingAction='signup-verify';});
  await page.locator('[data-cloud-email-code]').fill('012345');
  await page.locator('[data-cloud-auth-submit]').click();
  await expect(page.locator('[data-cloud-close-login]')).toBeDisabled();
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  await language(page,'en');
  await page.evaluate(()=>window.finishCloud());
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('The email verification result could not be confirmed. Request a new code before trying again.');
  await language(page,'zh');
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'signup-verify',origin:'https://relay.example.test',login:'unknown@example.test',verification_code:'012345'}]);
  expect(await page.evaluate(()=>window.cloudStatus.configured)).toBe(false);
});

test('a legacy link receipt cannot be presented as a verification code being sent',async({page})=>{
  await authView(page,'register');
  await page.evaluate(()=>window.cloudResponses['signup-code']={accepted:true,verification_method:'link'});
  await page.locator('[data-cloud-login]').fill('legacy@example.test');
  await page.locator('[data-cloud-resend-code]').click();
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await language(page,'en');
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('The account request could not be confirmed. Check your email and status before trying again.');
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
});

test('server-specific registration rejection stays visible and is not retried by navigation',async({page})=>{
  await page.evaluate(()=>window.cloudErrors['signup-code']='Cloud service: registration_disabled');
  await authView(page,'register');
  await page.locator('[data-cloud-login]').fill('signup@example.test');
  await page.locator('[data-cloud-resend-code]').click();
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await expect(page.locator('[data-cloud-login-result]')).toContainText('(registration_disabled)');
  await expect(page.locator('[data-cloud-login-result]')).toContainText(chinese);
  await language(page,'en');
  await expect(page.locator('[data-cloud-login-result]')).toContainText('Ask the server administrator');
  await authView(page,'login');
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
});

test('an unknown email request outcome is never presented as sent or automatically replayed',async({page})=>{
  await page.evaluate(()=>{window.cloudPendingAction='forgot';window.cloudResponses.forgot={};});
  await authView(page,'forgot');
  await page.locator('[data-cloud-login]').fill('reset@example.test');
  await page.locator('[data-cloud-auth-submit]').click();
  await expect(page.locator('[data-cloud-back-link] button')).toBeDisabled();
  await expect(page.locator('[data-cloud-close-login]')).toBeDisabled();
  await page.evaluate(()=>window.finishCloud());
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await language(page,'en');
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('The account request could not be confirmed. Check your email and status before trying again.');
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
  await language(page,'zh');
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
});

test('email changes clear the code and preserve each email cooldown without sending a password',async({page})=>{
  await authView(page,'register');
  await page.locator('[data-cloud-login]').fill('first@example.test');
  await page.locator('[data-cloud-resend-code]').click();
  await expect(page.locator('[data-cloud-resend-code]')).toBeDisabled();
  await page.locator('[data-cloud-email-code]').fill('012345');
  await page.locator('[data-cloud-login]').fill('second@example.test');
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  await expect(page.locator('[data-cloud-resend-code]')).toBeEnabled();
  await page.locator('[data-cloud-login]').fill('first@example.test');
  await expect(page.locator('[data-cloud-resend-code]')).toBeDisabled();
  await page.locator('[data-cloud-login]').fill('not-an-email');
  await expect(page.locator('[data-cloud-resend-code]')).toBeDisabled();
  await expect(page.locator('[data-cloud-auth-submit]')).toBeDisabled();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([{action:'signup-code',origin:'https://relay.example.test',login:'first@example.test'}]);
});

test('password drafts and email proof survive language changes but not a server change',async({page})=>{
  await verifySignup(page);
  await page.locator('[data-cloud-password]').fill('synthetic-password');
  await page.locator('[data-cloud-password-confirm]').fill('synthetic-password');
  await language(page,'en');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('synthetic-password');
  await expect(page.locator('[data-cloud-auth-submit]')).toHaveText('Complete registration');
  await language(page,'zh');
  await expect(page.locator('[data-cloud-password-confirm]')).toHaveValue('synthetic-password');
  await page.locator('[data-cloud-server]').selectOption('official');
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('[data-cloud-password-confirm]')).toHaveValue('');
  await expect(page.locator('[data-cloud-password]')).toBeHidden();
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
});

test('expired or dismissed email proof cannot be reused to set a password',async({page})=>{
  await verifySignup(page);
  await page.locator('[data-cloud-password]').fill('synthetic-password');
  await page.evaluate(()=>{window.cloudNow+=600001;return window.cloudTick();});
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  await expect(page.locator('[data-cloud-auth-submit]')).toBeDisabled();
  await language(page,'en');
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('Email verification has expired or already been used. Verify your email again.');
  await verifySignup(page);
  await page.locator('[data-cloud-password]').fill('another-synthetic-password');
  await closeLogin(page);
  await authView(page,'register');
  await expect(page.locator('[data-cloud-password]')).toBeHidden();
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(2);
  const storage=await page.evaluate(()=>JSON.stringify({local:{...localStorage},session:{...sessionStorage}}));
  expect(storage).not.toContain('t'.repeat(43));
});

test('changing the verified email requires a new proof and never sends a stale password',async({page})=>{
  await verifySignup(page);
  await page.locator('[data-cloud-password]').fill('synthetic-password');
  await page.locator('[data-cloud-restart-registration]').click();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await expect(page.locator('[data-cloud-login]')).toHaveJSProperty('readOnly',false);
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await page.locator('[data-cloud-login]').fill('different@example.test');
  await expect(page.locator('[data-cloud-auth-submit]')).toBeDisabled();
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
});

test('unknown registration results discard the one-time proof and require checking login first',async({page})=>{
  await verifySignup(page);
  await page.evaluate(()=>{window.cloudResponses.register={};window.cloudPendingAction='register';});
  await page.locator('[data-cloud-password]').fill('synthetic-password');
  await page.locator('[data-cloud-password-confirm]').fill('synthetic-password');
  await page.locator('[data-cloud-auth-submit]').click();
  await expect(page.locator('[data-cloud-close-login]')).toBeDisabled();
  await expect(page.locator('[data-cloud-password]')).toHaveValue('');
  await expect(page.locator('[data-cloud-password-confirm]')).toHaveValue('');
  await page.evaluate(()=>window.finishCloud());
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','login');
  await language(page,'en');
  await expect(page.locator('[data-cloud-login-result]')).toHaveText('The registration result could not be confirmed. Try signing in or resetting your password before registering again.');
  await language(page,'zh');
  await authView(page,'register');
  await expect(page.locator('[data-cloud-password-field]')).toBeHidden();
  await expect(page.locator('[data-cloud-email-code]')).toHaveValue('');
  expect(await page.evaluate(()=>window.cloudCalls.map(call=>call.action))).toEqual(['signup-verify','register']);
  expect(await page.evaluate(()=>window.cloudStatus.configured)).toBe(false);
});

test('web access switches from the card independently and has translated feedback',async({page},testInfo)=>{
  await page.evaluate(()=>window.CloudPanel.update(window.cloudStatus));
  const control=page.locator('#cloud-account').getByRole('switch',{name:'允许网页访问本电脑'});
  const device=page.locator('[data-cloud-allow="pinned-original"]');
  await expect(control).not.toBeChecked();
  await control.check();
  await expect(control).toBeChecked();
  await expect(page.locator('[data-cloud-result]')).toHaveText('已允许当前云账号通过网页访问。');
  await expect(device).toBeChecked();
  await control.uncheck();
  await expect(page.locator('[data-cloud-result]')).toHaveText('网页访问已关闭，已打开的网页会话已断开。');
  expect(await page.evaluate(()=>window.cloudAllCalls.filter(c=>c.action==='web-access'))).toEqual([
    {action:'web-access',origin:'https://relay.example.test',account_id:'account-original',gateway_id:'gateway-original',allowed:true,expected_revision:0},
    {action:'web-access',origin:'https://relay.example.test',account_id:'account-original',gateway_id:'gateway-original',allowed:false,expected_revision:1}
  ]);
  expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);
  await page.screenshot({path:path.join(root,'.tmp/web-access-20261108',testInfo.project.name+'.png'),fullPage:true});
  await language(page,'en');
  await expect(page.getByRole('switch',{name:'Allow web access to this computer'})).not.toBeChecked();
  await expect(page.locator('[data-cloud-web-state]')).toHaveText('Web access off');
  await expect(device).toBeChecked();
});

test('a boolean verification receipt without a registration proof cannot unlock password entry',async({page})=>{
  await page.evaluate(()=>window.cloudResponses['signup-verify']={verified:true});
  await authView(page,'register');
  await page.locator('[data-cloud-login]').fill('signup@example.test');
  await page.locator('[data-cloud-email-code]').fill('012345');
  await page.locator('[data-cloud-auth-submit]').click();
  await expect(page.locator('[data-cloud-open-login]')).toBeEnabled();
  await expect(page.locator('#cloud-login-dialog')).toHaveAttribute('data-view','register');
  await expect(page.locator('[data-cloud-password-field]')).toBeHidden();
  expect(await page.evaluate(()=>window.cloudCalls.length)).toBe(1);
});


test('cloud overview preserves its title and renewal draft without hiding pending pairing status',async({page},testInfo)=>{
  await expect(page.locator('#cloud-connections-title')).toHaveText('云服务');
  await expect(page.locator('.cloud-region-note')).toHaveText('国内直连最佳');
  await expect(page.locator('[data-cloud-action="logout"]')).toBeVisible();
  await expect(page.locator('[data-cloud-web-allow]')).toBeVisible();
  await openRenewal(page);
  await page.locator('[data-cloud-code]').fill('unsent-code');
  await closeRenewal(page);
  await language(page,'en');
  await expect(page.locator('[data-cloud-code]')).toBeHidden();
  expect(await page.evaluate(()=>window.cloudCalls)).toEqual([]);
  await openRenewal(page);
  await expect(page.locator('[data-cloud-code]')).toHaveValue('unsent-code');
  await closeRenewal(page);
  await page.evaluate(async()=>{window.cloudResponses.devices.devices.push({binding_id:'pending-summary',device_name:'Pairing phone',remote_status:'pending',proof_verified:true});await window.CloudPanel.directoryChanged();});
  await expect(page.locator('[data-cloud-device="pending-summary"]')).toBeVisible();
  await expect(page.locator('[data-cloud-device="pending-summary"] [data-cloud-allow]')).toBeHidden();
  expect(await page.locator('#cloud-account').evaluate(node=>node.scrollWidth<=node.clientWidth)).toBe(true);
  if(page.viewportSize().width>520)expect(await page.locator('[data-cloud-state]').evaluate(node=>node.getBoundingClientRect().height<=parseFloat(getComputedStyle(node).lineHeight)*2)).toBe(true);
  const screenshot=testInfo.outputPath('cloud-overview.png');
  await page.locator('#cloud-account').screenshot({path:screenshot});
  await testInfo.attach('cloud-overview',{path:screenshot,contentType:'image/png'});
});

test('cloud device settings align with local and remote connection controls',async({page,baseURL},testInfo)=>{
  const networkMarkup=readFileSync(path.join(root,'desktop/index.html'),'utf8');
  await page.evaluate(markup=>{
    const parsed=new DOMParser().parseFromString(markup,'text/html');
    const panel=document.querySelector('[data-panel="network"]');
    panel.classList.remove('network-page');
    const network=parsed.querySelector('[data-panel="network"] .network-page').cloneNode(true);
    panel.append(network);
    window.snapshot={urls:[],preferences:{connections:[{id:'fixture-remote',name:'Remote fixture',enabled:false,accessMode:'external',publicUrl:''}]},runtime:{running:false}};
    window.busyActions=new Set();window.connectionSecretDraft=new Map();window.t=source=>source;
    window.$=id=>document.getElementById(id);
    window.openConnectionEditor=()=>{};
  },networkMarkup);
  const connectionsUrl=baseURL+'/__cloud-i18n/connections.js';
  await page.route(connectionsUrl,route=>route.fulfill({contentType:'application/javascript',body:readFileSync(path.join(root,'desktop/features/connections/connections.js'),'utf8')}));
  await page.addScriptTag({url:connectionsUrl});
  await page.evaluate(()=>renderConnections());
  for(const locale of ['zh','en']){
    await language(page,locale);
    const controls=await page.evaluate(()=>[
      document.querySelector('[data-cloud-device-settings="pinned-original"]'),
      document.querySelector('[data-network-open="lan-dialog"]'),
      document.querySelector('[data-connection-id="fixture-remote"] > .network-gear'),
    ].map(gear=>{
      const box=gear.getBoundingClientRect(),row=gear.parentElement,toggle=row.querySelector('.gateway-switch');
      const toggleBox=toggle.getBoundingClientRect(),style=getComputedStyle(gear);
      return {x:box.x,width:box.width,height:box.height,padding:style.padding,display:style.display,
        centerY:box.y+box.height/2,toggleCenterY:toggleBox.y+toggleBox.height/2,toggleX:toggleBox.x};
    }));
    await testInfo.attach('settings-control-metrics-'+locale,{body:JSON.stringify(controls,null,2),contentType:'application/json'});
    await page.locator('[data-panel="network"]').screenshot({path:testInfo.outputPath('settings-alignment-'+locale+'.png')});
    for(const control of controls){
      expect(control.width).toBe(32);expect(control.height).toBe(32);expect(control.padding).toBe('0px');
      expect(Math.abs(control.centerY-control.toggleCenterY)).toBeLessThanOrEqual(1);
      expect(control.x).toBeCloseTo(controls[0].x,0);expect(control.toggleX).toBeCloseTo(controls[0].toggleX,0);
    }
    expect(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth)).toBe(true);
  }
  await page.locator('[data-cloud-device-settings="pinned-original"]').click();
  await expect(page.locator('#cloud-device-settings')).toBeVisible();
});
