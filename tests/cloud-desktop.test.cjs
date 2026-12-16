'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const {validateCloud,withWebAddressQR,advertisedWebOrigin,webOpenAllowed}=require('../desktop/features/connections/cloud.cjs');
const {pairingImage}=require('../desktop/features/connections/qr.cjs');

test('the cloud panel stays off the startup path and uses scoped desktop IPC',()=>{
  const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
  const root=path.resolve(__dirname,'..');
  const scripts=[...fs.readFileSync(path.join(root,'desktop/index.html'),'utf8').matchAll(/<script(?: defer)? src="([^"]+)"><\/script>/g)].map(match=>match[1]);
  assert.ok(!scripts.includes('features/connections/cloud.js'));
  assert.ok(scripts.indexOf('../web/shared/i18n.js')<scripts.indexOf('shell/renderer.js'));
  let api;const calls=[];
  vm.runInNewContext(fs.readFileSync(path.join(root,'desktop/preload.cjs'),'utf8'),{
    process:{platform:'win32'},require:()=>({
      contextBridge:{exposeInMainWorld(name,value){assert.equal(name,'bridgeDesktop');api=value;}},
      ipcRenderer:{invoke(...args){calls.push(args);}},
    }),
  });
  const payload={action:'status'};api.cloud(payload);
  api.cloudStatus('/fixture');
  assert.deepEqual(calls,[['bridge:cloud',payload],['bridge:cloud-status','/fixture']]);
});

test('cloud IPC exposes only explicit scoped operations',()=>{
  assert.deepEqual(validateCloud(),{action:'status'});
  assert.deepEqual(validateCloud({action:'entitlement'}),{action:'entitlement'});
  for(const action of ['pairing','cancel-pairing','candidates','approve','reject','revoke','verification','verify-code'])assert.throws(()=>validateCloud({action}));
  const binding='11111111-1111-4111-8111-111111111111';
  const opening={action:'access',binding_id:binding,allowed:true,expected_revision:0,confirm_pairing:true,replace_binding_id:'22222222-2222-4222-8222-222222222222'};
  assert.deepEqual(validateCloud(opening),opening);
  assert.throws(()=>validateCloud({...opening,safety_code:'invalid'}));
  assert.throws(()=>validateCloud({...opening,replace_binding_id:binding}));
  assert.throws(()=>validateCloud({...opening,confirm_pairing:undefined}));
  for(const action of ['approve','reject','revoke'])assert.throws(()=>validateCloud({action,binding_id:binding}));
  assert.equal(validateCloud({action:'login',origin:'https://relay.example.test',login:'local',password:'test-only'}).origin,'https://relay.example.test');
  for(const value of [{action:'exec'},[],{action:'status',token:'leak'},
    {action:'enabled',enabled:false},{action:'enabled',enabled:true},{action:'enabled',enabled:'true'},{action:'approve',binding_id:'anything'},
    {action:'login',origin:'https://relay.example.test',login:'local',password:'x'.repeat(1025)}])assert.throws(()=>validateCloud(value));
});

test('cloud credential migration accepts only an explicit action without credential selectors',()=>{
  assert.deepEqual(validateCloud({action:'migrate-credentials'}),{action:'migrate-credentials'});
  for(const extra of [{origin:'https://relay.example.test'},{account_id:'anything'},{password:'secret'},{token:'secret'},{path:'/tmp/other-profile'}]){
    assert.throws(()=>validateCloud({action:'migrate-credentials',...extra}));
  }
});

test('cloud origin is not silently normalized before credential selection',()=>{
  for(const origin of ['http://relay.example.test','https://relay.example.test/',
    'https://RELAY.example.test','https://relay.example.test:443','https://relay.example.test:08443',
    'https://user@relay.example.test','https://127.1','https://relay.example.test\n'])assert.throws(()=>validateCloud({action:'capabilities',origin}));
});

test('device discovery is read-only and access switches require an explicit boolean and revision',()=>{
  assert.deepEqual(validateCloud({action:'devices'}),{action:'devices'});
  const value={action:'access',binding_id:'11111111-1111-4111-8111-111111111111',allowed:false,expected_revision:7};
  assert.deepEqual(validateCloud(value),value);
  for(const change of [{allowed:'false'},{allowed:undefined},{expected_revision:-1},{expected_revision:'7'},{expected_revision:Number.MAX_SAFE_INTEGER+1},{expected_revision:undefined},{token:'leak'}]){
    assert.throws(()=>validateCloud({...value,...change}));
  }
});

test('deleting a cloud device requires one binding and its exact account and gateway scope',()=>{
  const value={action:'delete-device',origin:'https://relay.example.test',account_id:'11111111-1111-4111-8111-111111111111',gateway_id:'22222222-2222-4222-8222-222222222222',binding_id:'33333333-3333-4333-8333-333333333333'};
  assert.deepEqual(validateCloud(value),value);
  for(const change of [{origin:value.origin+'/'},{account_id:undefined},{gateway_id:'any'},{binding_id:'../bindings'},{binding_id:[value.binding_id]},{installation_id:value.binding_id},{allowed:false}]){
    assert.throws(()=>validateCloud({...value,...change}));
  }
});

test('local cloud device names require the exact account, gateway and binding and can be cleared',()=>{
  const value={action:'rename-device',origin:'https://relay.example.test',account_id:'11111111-1111-4111-8111-111111111111',gateway_id:'22222222-2222-4222-8222-222222222222',binding_id:'33333333-3333-4333-8333-333333333333',profile_id:'f'.repeat(64),device_alias:'Pixel 10'};
  for(const device_alias of ['','工作手机','iPhone'])assert.deepEqual(validateCloud({...value,device_alias}),{...value,device_alias});
  for(const change of [{gateway_id:undefined},{binding_id:'any'},{profile_id:'a'},{account_id:undefined},{device_alias:undefined},{device_alias:'x'.repeat(81)},{device_alias:'A\nB'},{device_alias:'\u202eName'},{allowed:true}]){
    assert.throws(()=>validateCloud({...value,...change}));
  }
});

test('email codes require an explicit server and email scope and never accept tokens or passwords',()=>{
  const value={action:'signup-verify',origin:'https://relay.example.test',login:'email@example.test',verification_code:'012345'};
  assert.deepEqual(validateCloud(value),value);
  for(const code of ['', '12345', '1234567', '12345a', ' 12345', '\uff11\uff12\uff13\uff14\uff15\uff16'])assert.throws(()=>validateCloud({...value,verification_code:code}));
  for(const change of [{origin:''},{login:''},{token:'old-link-token'},{password:'not-to-send'}])assert.throws(()=>validateCloud({...value,...change}));
  assert.throws(()=>validateCloud({action:'verify',origin:value.origin,login:value.login,token:'old-link-token'}));
  for(const action of ['verification','verify-code'])assert.throws(()=>validateCloud({...value,action}));
});

test('registration sends no password until a scoped email proof is provided',()=>{
  const scope={origin:'https://relay.example.test',login:'signup@example.test'};
  const send={action:'signup-code',...scope};
  const verify={action:'signup-verify',...scope,verification_code:'012345'};
  assert.deepEqual(validateCloud(send),send);
  assert.deepEqual(validateCloud(verify),verify);
  for(const value of [send,verify])assert.throws(()=>validateCloud({...value,password:'must-not-be-sent'}));
  const complete={action:'register',...scope,password:'synthetic-password',registration_token:'t'.repeat(43)};
  assert.deepEqual(validateCloud(complete),complete);
  for(const token of ['', 't'.repeat(42), 't'.repeat(44), 't'.repeat(42)+'!', 't'.repeat(42)+'\n'])assert.throws(()=>validateCloud({...complete,registration_token:token}));
  const {registration_token,...withoutProof}=complete;
  assert.throws(()=>validateCloud(withoutProof));
  assert.throws(()=>validateCloud({...verify,verification_code:'12345a'}));
});

test('official cloud preset is an exact HTTPS origin on the default port',()=>{
  const fs=require('node:fs'),path=require('node:path');
  const source=fs.readFileSync(path.join(__dirname,'../desktop/features/connections/cloud.js'),'utf8');
  const origin=source.match(/const officialOrigin='([^']+)'/)[1];
  assert.equal(origin,'https://bridge.apijr.xyz');
  assert.deepEqual(validateCloud({action:'capabilities',origin}),{action:'capabilities',origin});
  assert.throws(()=>validateCloud({action:'capabilities',origin:'http://bridge.apijr.xyz'}));
});

test('entitlement refresh participates in the application update write guard',()=>{
  const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
  const source=fs.readFileSync(path.join(__dirname,'../desktop/main.cjs'),'utf8');
  const expression=source.slice(source.indexOf('  const passwordAction='),source.indexOf('  if(setupPending&&(passwordAction'))+
    source.match(/const writes=([^\n]+);/)[1];
  for(const action of ['change-password','retry-password-start','auth-settings','startup-settings','notification-settings','notification-watches'])
    assert.equal(vm.runInNewContext(expression,{action}),true,action);
  for(const action of ['entitlement','login','logout','redeem','access','delete-device','web-access','set-enabled'])assert.equal(vm.runInNewContext(expression,{action:'cloud',payload:{action}}),true,action);
  for(const action of ['status','capabilities','sponsorship','devices'])assert.equal(vm.runInNewContext(expression,{action:'cloud',payload:{action}}),false,action);
});

test('multi-account operations accept an exact profile selector without opening arbitrary fields',()=>{
  const profile_id='a'.repeat(64);
  for(const action of ['status','devices','entitlement','logout','migrate-credentials']){
    assert.deepEqual(validateCloud({action,profile_id}),{action,profile_id});
  }
  for(const enabled of [true,false])assert.deepEqual(validateCloud({action:'set-enabled',profile_id,enabled}),{action:'set-enabled',profile_id,enabled});
  for(const change of [{profile_id:''},{profile_id:'../account'},{profile_id:'A'.repeat(64)},{profile_id:undefined},{enabled:'false'},{enabled:undefined},{token:'hidden'}]){
    assert.throws(()=>validateCloud({action:'set-enabled',profile_id,enabled:true,...change}));
  }
  assert.throws(()=>validateCloud({action:'capabilities',origin:'https://relay.example.test',profile_id}));
  assert.throws(()=>validateCloud({action:'login',origin:'https://relay.example.test',login:'user',password:'test-only',profile_id}));
});

test('cloud requests accept only a bounded local directory envelope',()=>{
  const dataDir='/synthetic/gateway',profile_id='a'.repeat(64);
  for(const value of [{action:'status'},{action:'set-enabled',profile_id,enabled:false},
    {action:'login',origin:'https://relay.example.test',login:'local',password:'test-only'}]){
    assert.deepEqual(validateCloud({...value,dataDir}),{...value,dataDir});
  }
  for(const dataDir of ['',null,[],42,'/synthetic/\0gateway','x'.repeat(32769)]){
    assert.throws(()=>validateCloud({action:'status',dataDir}));
  }
});

test('web permission requires the exact account, gateway and explicit versioned boolean',()=>{
  const value={action:'web-access',origin:'https://relay.example.test',account_id:'11111111-1111-4111-8111-111111111111',gateway_id:'22222222-2222-4222-8222-222222222222',allowed:false,expected_revision:1};
  assert.deepEqual(validateCloud(value),value);
  for(const change of [{allowed:'false'},{allowed:undefined},{expected_revision:undefined},{expected_revision:Number.MAX_SAFE_INTEGER},{account_id:'unknown'},{gateway_id:undefined},{origin:value.origin+'/'},{token:'secret'}])assert.throws(()=>validateCloud({...value,...change}));
});

test('opening a cloud webpage requires the advertised origin and current account permission',()=>{
  const request={action:'open-web',origin:'https://relay.example.test',web_origin:'https://web.example.test:9443',
    account_id:'11111111-1111-4111-8111-111111111111',gateway_id:'22222222-2222-4222-8222-222222222222',expected_revision:1};
  const current={...request,configured:true,web_access:{allowed:true,revision:1,error:''}};
  const entry={origin:request.origin,webOrigin:advertisedWebOrigin({web_client:{enabled:true,origin:request.web_origin}})};
  assert.deepEqual(validateCloud(request),request);
  assert.equal(webOpenAllowed(request,current,entry),true);
  for(const web_origin of ['javascript:alert(1)',request.web_origin+'/path',request.web_origin+'?token=test',request.web_origin+':443']){
    assert.throws(()=>validateCloud({...request,web_origin}));
  }
  assert.equal(webOpenAllowed({...request,web_origin:'https://other.example.test'},current,entry),false);
  assert.equal(webOpenAllowed(request,current,undefined),false);
  for(const change of [{configured:false},{origin:'https://other.example.test'},{account_id:'other'},{gateway_id:'other'},
    {web_access:{allowed:false,revision:1}},{web_access:{allowed:true,revision:2}},{web_access:{allowed:true,revision:1,error:'unavailable'}}]){
    assert.equal(webOpenAllowed(request,{...current,...change},entry),false);
  }
});

test('direct pairing still returns a local image, never the one-time secret URL',async()=>{
  const result=await pairingImage({url:'https://direct.example.test/#pair=test-only',expires_at:'2026-10-30T00:05:00Z'});
  assert.match(result.image,/^data:image\/png;base64,/);
  assert.equal(result.url,undefined);
  assert.equal(result.expires_at,'2026-10-30T00:05:00Z');
});

test('web QR encodes only the advertised HTTPS origin and ignores an image from the server',async()=>{
  const origin='https://web.example.test:9443';
  const response={mode:'selfhost',web_client:{enabled:true,origin},web_address_qr_image:'https://unexpected.example.test/image'};
  const result=await withWebAddressQR(response);
  assert.equal(result.web_address_qr_image,(await pairingImage({url:origin})).image);
  assert.equal(result.web_client.origin,origin);
  assert.equal(result.mode,'selfhost');
  for(const entry of [null,{enabled:false,origin},...['http://web.example.test',origin+'/app',origin+'?token=test',origin+'#pair=test','https://user@web.example.test'].map(origin=>({enabled:true,origin}))]){
    assert.equal((await withWebAddressQR({...response,web_client:entry})).web_address_qr_image,'');
  }
});

function cloudIPC(){
  const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
  const source=fs.readFileSync(path.join(__dirname,'../desktop/main.cjs'),'utf8');
  const start=source.indexOf('function register(){'),end=source.indexOf("  ipcMain.handle('bridge:check-update'",start);
  assert.ok(start>=0&&end>start);
  const handlers=new Map(),opened=[],reads=[];
  const context={Map,dataDir:'/synthetic/test-profile',profileRevision:0,authorize(){},appearance(){},validateCloud,webOpenAllowed,advertisedWebOrigin,withWebAddressQR,pairingImage,
    ipcMain:{handle:(name,handler)=>handlers.set(name,handler)},shell:{openExternal:async url=>opened.push(url)},
    worker:async(name,payload)=>{reads.push({name,payload,dataDir:context.dataDir});return {};}};
  vm.runInNewContext(source.slice(start,end)+'}\nregister();',context);
  return {context,opened,reads,cloud:payload=>handlers.get('bridge:cloud')({},payload)};
}

test('desktop cloud IPC retains advertised addresses for concurrent services and rechecks the selected profile',async()=>{
  const {context,opened,reads,cloud}=cloudIPC();
  const a={profile_id:'a'.repeat(64),origin:'https://first.example.test',account_id:'11111111-1111-4111-8111-111111111111',gateway_id:'22222222-2222-4222-8222-222222222222',
    configured:true,enabled:true,web_access:{allowed:true,revision:2,error:''}};
  const b={...a,profile_id:'b'.repeat(64),origin:'https://second.example.test'};
  const profiles=new Map([[a.profile_id,a],[b.profile_id,b]]);
  const addresses=new Map([[a.origin,'https://first-web.example.test'],[b.origin,'https://second-web.example.test']]);
  context.worker=async(name,payload)=>{
    assert.equal(name,'cloud');reads.push(payload);
    if(payload.action==='status')return profiles.get(payload.profile_id);
    return {web_client:{enabled:true,origin:addresses.get(payload.origin)}};
  };
  for(const profile of [a,b])await cloud({action:'capabilities',origin:profile.origin});
  const request=profile=>({action:'open-web',profile_id:profile.profile_id,origin:profile.origin,
    account_id:profile.account_id,gateway_id:profile.gateway_id,web_origin:addresses.get(profile.origin),expected_revision:2});
  for(const profile of [a,b])await cloud(request(profile));
  assert.deepEqual(opened,[addresses.get(a.origin),addresses.get(b.origin)]);
  assert.deepEqual(reads.filter(item=>item.action==='status').map(item=>item.profile_id),[a.profile_id,b.profile_id]);
  a.enabled=false;
  await assert.rejects(cloud(request(a)),/web_address_unavailable/);
  await cloud(request(b));
  context.dataDir='/another/test-profile';
  await assert.rejects(cloud(request(b)),/web_address_unavailable/);
  assert.equal(opened.length,3);
});

test('desktop cloud IPC rejects writes from a displayed directory before calling the new worker',async()=>{
  const {context,reads,cloud}=cloudIPC(),dataDir=context.dataDir;
  const request={action:'set-enabled',profile_id:'a'.repeat(64),enabled:false,dataDir};
  context.dataDir='/synthetic/second-gateway';context.profileRevision++;
  await assert.rejects(cloud(request),/网关资料目录已变化/);
  assert.deepEqual(reads,[]);
  await cloud({...request,dataDir:context.dataDir});
  assert.equal(reads.length,1);assert.equal(reads[0].dataDir,context.dataDir);
  assert.equal(reads[0].payload.profile_id,request.profile_id);
  assert.equal(reads[0].payload.enabled,false);
  assert.equal(Object.hasOwn(reads[0].payload,'dataDir'),false);
  assert.equal(request.dataDir,dataDir);
});

test('desktop cloud IPC rejects a reply from an earlier directory selection even after returning to that path',async()=>{
  for(const action of ['status','capabilities','devices']){
    const {context,cloud}=cloudIPC(),dataDir=context.dataDir;
    let finish;
    context.worker=()=>new Promise(resolve=>finish=resolve);
    const pending=cloud({action,dataDir,...(action==='capabilities'?{origin:'https://relay.example.test'}:{profile_id:'a'.repeat(64)})});
    context.dataDir='/synthetic/second-gateway';context.profileRevision++;
    context.dataDir=dataDir;context.profileRevision++;
    finish({configured:true,devices:[]});
    await assert.rejects(pending,/网关资料目录已变化/);
  }
});

test('a delayed cloud QR cannot publish an address or device result after the gateway selection changes',async()=>{
  for(const action of ['capabilities','devices']){
    const {context,cloud,opened}=cloudIPC(),dataDir=context.dataDir;
    let finish,qrStarted;
    const started=new Promise(resolve=>qrStarted=resolve);
    const delay=()=>{qrStarted();return new Promise(resolve=>finish=resolve);};
    context.withWebAddressQR=delay;context.pairingImage=delay;
    const origin='https://relay.example.test',web_origin='https://web.example.test';
    context.worker=async()=>action==='capabilities'?{web_client:{enabled:true,origin:web_origin}}:
      {devices:[{pairing_code:'bridge-pair:v1:11111111-1111-4111-8111-111111111111:'+'A'.repeat(64)+':'+'a'.repeat(32)}]};
    const pending=cloud({action,dataDir,...(action==='capabilities'?{origin}:{profile_id:'a'.repeat(64)})});
    await started;
    context.profileRevision+=2;
    finish({image:'local-test-image'});
    await assert.rejects(pending,/网关资料目录已变化/);
    if(action==='capabilities'){
      context.worker=async()=>({configured:true,enabled:true,origin,account_id:'11111111-1111-4111-8111-111111111111',
        gateway_id:'22222222-2222-4222-8222-222222222222',web_access:{allowed:true,revision:1,error:''}});
      await assert.rejects(cloud({action:'open-web',dataDir,origin,web_origin,account_id:'11111111-1111-4111-8111-111111111111',
        gateway_id:'22222222-2222-4222-8222-222222222222',expected_revision:1}),/web_address_unavailable/);
      assert.deepEqual(opened,[]);
    }
  }
});

test('opening a cloud address rejects a permission read from an earlier directory selection',async()=>{
  const {context,cloud,opened}=cloudIPC(),dataDir=context.dataDir;
  const origin='https://relay.example.test',web_origin='https://web.example.test';
  const current={configured:true,enabled:true,origin,profile_id:'a'.repeat(64),account_id:'11111111-1111-4111-8111-111111111111',
    gateway_id:'22222222-2222-4222-8222-222222222222',web_access:{allowed:true,revision:1,error:''}};
  context.worker=async()=>({web_client:{enabled:true,origin:web_origin}});
  await cloud({action:'capabilities',origin,dataDir});
  let finish;
  context.worker=()=>new Promise(resolve=>finish=resolve);
  const pending=cloud({action:'open-web',origin,web_origin,dataDir,profile_id:current.profile_id,
    account_id:current.account_id,gateway_id:current.gateway_id,expected_revision:1});
  context.profileRevision+=2;finish(current);
  await assert.rejects(pending,/web_address_unavailable/);
  assert.deepEqual(opened,[]);
});
