'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const {validateCloud,withWebAddressQR,advertisedWebOrigin,webOpenAllowed}=require('../desktop/features/connections/cloud.cjs');
const {pairingImage}=require('../desktop/features/connections/qr.cjs');

test('desktop entry loads the cloud panel before rendering and exposes scoped cloud IPC',()=>{
  const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
  const root=path.resolve(__dirname,'..');
  const scripts=[...fs.readFileSync(path.join(root,'desktop/index.html'),'utf8').matchAll(/<script src="([^"]+)"><\/script>/g)].map(match=>match[1]);
  const panel=scripts.indexOf('features/connections/cloud.js');
  assert.ok(panel>scripts.indexOf('../web/shared/i18n.js'));
  assert.ok(panel<scripts.indexOf('shell/renderer.js'));
  let api;const calls=[];
  vm.runInNewContext(fs.readFileSync(path.join(root,'desktop/preload.cjs'),'utf8'),{
    process:{platform:'win32'},require:()=>({
      contextBridge:{exposeInMainWorld(name,value){assert.equal(name,'bridgeDesktop');api=value;}},
      ipcRenderer:{invoke(...args){calls.push(args);}},
    }),
  });
  const payload={action:'status'};api.cloud(payload);
  assert.deepEqual(calls,[['bridge:cloud',payload]]);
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
  const expression=source.match(/const writes=([^\n]+);/)[1];
  for(const action of ['entitlement','login','logout','redeem','access','delete-device','web-access'])assert.equal(vm.runInNewContext(expression,{action:'cloud',payload:{action}}),true,action);
  for(const action of ['status','capabilities','sponsorship','devices'])assert.equal(vm.runInNewContext(expression,{action:'cloud',payload:{action}}),false,action);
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
