'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),crypto=require('node:crypto');
const {stripTypeScriptTypes}=require('node:module');
const tick=()=>new Promise(setImmediate);
function fixture(saved=new Map()) {
 const requests=[];let cookie='session=fixture',tokenCalls=0,deleteCalls=0,failToken=0,failDelete=false,capability=true,reply={registered:true},waitToken,waitPost;
 const ctx=vm.createContext({setTimeout,clearTimeout,Error,Date,
  util:{generateRandomUUID:()=> '12345678-1234-4234-9234-123456789012',TextEncoder:class{encodeInto(x){return new TextEncoder().encode(x);}},TextDecoder:{create:()=>({decodeToString:x=>new TextDecoder().decode(x)})}},
  Digest:{sha256:async x=>crypto.createHash('sha256').update(x).digest('hex')},
  preferences:{getPreferences:async()=>({getSync:(k,v)=>saved.get(k)??v,putSync:(k,v)=>saved.set(k,v),flush:async()=>{}})},
  DeviceBinding:{cookies:()=>cookie},
  pushService:{getToken:async()=>{tokenCalls++;if(waitToken)await waitToken;if(failToken)throw {code:failToken};return 'fixture-token-1234567890';},deleteToken:async()=>{deleteCalls++;if(failDelete)throw new Error('offline');}},
  GatewayHttp:class{async json(base,path){requests.push({base,path});return {huawei:capability};}async request(base,path,credential,limit,consume,body,headers){requests.push({base,path,credential,body,headers});if(waitPost)await waitPost;return {status:200,data:new TextEncoder().encode(JSON.stringify(reply))};}}
 });
 for(const name of ['PushIdentity','SystemPush','NotificationRoute']){
  const src=fs.readFileSync(`mobile/harmony/entry/src/main/ets/services/${name}.ets`,'utf8').replace(/^import .*;\r?\n/gm,'').replace('export class','class');
  vm.runInContext(stripTypeScriptTypes(src)+`;globalThis.${name}=${name};`,ctx);
 }
 const push=new ctx.SystemPush();
 return {push,saved,requests,ctx,counts:()=>({tokenCalls,deleteCalls}),cookie:x=>cookie=x,tokenError:x=>failToken=x,deleteError:x=>failDelete=x,capability:x=>capability=x,reply:x=>reply=x,waitToken:x=>waitToken=x,waitPost:x=>waitPost=x,
  enroll:(current=()=>true,proof={authenticated:true,csrf:'fixture-csrf'})=>push.enroll('direct:fixture','https://gateway.example',cookie,proof,current)};
}
test('unsigned or unopened apps remain usable without a false registration claim',async()=>{
 for(const [code,label] of [[1000900010,'应用签名尚未配置'],[1000900012,'华为推送尚未开通'],[1000900014,'当前设备不支持'],[1000900008,'推送连接失败，可重试']]) {
  const f=fixture();f.tokenError(code);await f.push.init({});await f.push.setEnabled(true);
  assert.equal(f.push.status,label);assert.equal(f.requests.length,0);
  await f.enroll();await f.enroll();assert.equal(f.counts().tokenCalls,1,'receivers share SDK failure backoff');
  await f.push.retry();assert.equal(f.counts().tokenCalls,2);
 }
});
test('current auth, CSRF, server capability and explicit opt-in are required',async()=>{
 const f=fixture();await f.push.init({});await f.enroll();assert.equal(f.counts().tokenCalls,0);
 await f.push.setEnabled(true);await f.enroll(()=>true,{authenticated:true});assert.equal(f.requests.length,0);
 await f.enroll(()=>false);assert.equal(f.requests.length,0);
 f.capability(false);await f.enroll();assert.equal(f.push.status,'网关未配置推送');assert.equal(f.requests.filter(r=>r.body).length,0);
 f.capability(true);await f.enroll();assert.equal(f.push.status,'已注册系统推送');
 const request=f.requests.find(r=>r.body),body=JSON.parse(request.body);
 assert.equal(request.headers['X-CSRF-Token'],'fixture-csrf');assert.equal(body.route,crypto.createHash('sha256').update('direct:fixture').digest('hex'));
 assert.equal(body.kind,'huawei');assert.equal(body.enabled,true);assert.equal(body.token,'fixture-token-1234567890');
 await f.enroll();assert.equal(f.requests.filter(r=>r.body).length,1);
 assert.equal([...f.saved.values()].some(v=>String(v).includes('session=')||String(v).includes('fixture-token')),false);
});
test('HTTP success without registered=true does not enable the transport',async()=>{
 const f=fixture();await f.push.init({});await f.push.setEnabled(true);f.reply({registered:false});await f.enroll();
 assert.equal(f.push.status,'推送注册失败，可重试');f.reply({registered:true});await f.enroll();assert.equal(f.push.status,'已注册系统推送');
});
test('turning off during getToken revokes the late token before becoming disabled',async()=>{
 const f=fixture();await f.push.init({});let done;f.waitToken(new Promise(r=>done=r));
 const on=f.push.setEnabled(true);await tick();const off=f.push.setEnabled(false);done();await Promise.all([on,off]);
 assert.equal(f.counts().deleteCalls,1);assert.equal(f.push.enabled(),false);assert.equal(f.push.status,'未开启');assert.equal(f.requests.length,0);
});
test('turning off waits for in-flight enrollment then revokes token; failed revoke persists for retry',async()=>{
 const f=fixture();await f.push.init({});await f.push.setEnabled(true);let done;f.waitPost(new Promise(r=>done=r));
 const registering=f.enroll();await tick();f.deleteError(true);const off=f.push.setEnabled(false);done();await Promise.all([registering,off]);
 assert.equal(f.push.status,'关闭待同步，请重试');assert.equal(f.saved.get('revoking'),true);assert.equal(f.counts().deleteCalls,1);
 const restored=fixture(f.saved);await restored.push.init({});await tick();
 assert.equal(restored.counts().deleteCalls,1);assert.equal(restored.push.status,'未开启');assert.equal(restored.saved.get('revoking'),false);assert.equal(restored.counts().tokenCalls,0);
});
test('source removal revokes the shared token before re-enrolling remaining allowed sources',async()=>{
 const f=fixture();await f.push.init({});await f.push.setEnabled(true);await f.enroll();await f.push.reset();
 assert.equal(f.counts().deleteCalls,1);await f.enroll(()=>false);assert.equal(f.counts().tokenCalls,1);
 await f.enroll();assert.equal(f.counts().tokenCalls,2);assert.equal(f.requests.filter(r=>r.body).length,2);
});
test('late registration cannot replace state after credentials or generation changed',async()=>{
 const f=fixture();await f.push.init({});await f.push.setEnabled(true);let done;f.waitPost(new Promise(r=>done=r));
 const work=f.enroll();await tick();f.cookie('session=other');done();await work;
 assert.notEqual(f.push.status,'已注册系统推送');
});
test('vendor and catch-up notification IDs match and Want accepts no address or task authority',async()=>{
 const f=fixture(),key=await f.ctx.PushIdentity.message('a'.repeat(64),'b'.repeat(32),7);
 assert.equal(key,crypto.createHash('sha256').update('a'.repeat(64)+':'+'b'.repeat(32)+':7').digest('hex'));
 const Route=f.ctx.NotificationRoute;
 for(const data of [{bridgePushRoute:'https://evil.example',bridgePushStream:'b'.repeat(32),bridgePushSequence:'7'},{bridgePushRoute:'a'.repeat(64),bridgePushStream:'../bad',bridgePushSequence:'7'},{bridgePushRoute:'a'.repeat(64),bridgePushStream:'b'.repeat(32),bridgePushSequence:'-1'}]) {Route.receive({parameters:data});assert.equal(Route.push,null);}
 Route.receive({parameters:{bridgePushRoute:'a'.repeat(64),bridgePushStream:'b'.repeat(32),bridgePushSequence:'7',url:'https://evil.example',thread:'arbitrary'}});
 assert.equal(Route.push.route,'a'.repeat(64));assert.equal(Route.push.sequence,7);assert.equal(Route.push.url,undefined);assert.equal(Route.push.thread,undefined);
});
