'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const host=fs.readFileSync(require.resolve('../shared/cloud/src/host.js'),'utf8');
const origin='http://127.0.0.1:41001',grant='a'.repeat(32);
const deferred=()=>{let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return {promise,resolve,reject};};
const tick=()=>new Promise(resolve=>setImmediate(resolve));
const response=()=>({ok:true,blob:async()=>new Blob(['image'],{type:'image/png'})});
class Image {
  constructor(){this.attrs=new Map();this.isConnected=true;this.errors=0;}
  set src(value){this.attrs.set('src',value);}
  get src(){return this.attrs.get('src')||'';}
  getAttribute(name){return this.attrs.get(name)??null;}
  dispatchEvent(event){if(event.type==='error'){this.errors++;this.onerror?.(event);}return true;}
}
function page(){
  const requests=[],created=[],revoked=[],events={},observers=[];
  class PageURL extends URL {
    static createObjectURL(blob){assert.equal(blob.type,'image/png');const url='blob:'+origin+'/'+created.length;created.push(url);return url;}
    static revokeObjectURL(url){revoked.push(url);}
  }
  class PageRequest extends Request {constructor(input,options){super(typeof input==='string'?new URL(input,origin):input,options);}}
  const context={location:new URL(origin+'/#cmb-cloud='+grant),history:{replaceState(){}},
    sessionStorage:{setItem(){},getItem(){return null;}},document:{},
    MutationObserver:class {constructor(callback){observers.push(callback);}observe(){}},
    addEventListener:(name,callback)=>{events[name]=callback;},URL:PageURL,Request:PageRequest,Headers,AbortController,Event,Blob,
    fetch:request=>{const pending=deferred();requests.push({request,...pending});return pending.promise;}};
  context.window=context;vm.runInNewContext(host,context);
  return {set:context.BridgeCloudImageSource,requests,created,revoked,events,mutate:()=>observers.forEach(callback=>callback())};
}

test('cloud API images use only the current header and release their Blob on page exit',async()=>{
  const p=page(),image=new Image();p.set(image,'/api/sessions/thread/uploads/image/preview');await tick();
  const request=p.requests[0].request;
  assert.equal(request.method,'GET');assert.equal(request.headers.get('X-CMB-Cloud-View'),grant);
  assert.equal(request.redirect,'error');assert.equal(request.credentials,'omit');assert.equal(request.headers.get('Cookie'),null);
  assert.equal(new URL(request.url).search,'');assert.equal(new URL(request.url).hash,'');
  p.requests[0].resolve(response());await tick();assert.equal(image.src,p.created[0]);
  p.events.pagehide();assert.deepEqual(p.revoked,p.created);assert.equal(request.signal.aborted,true);
});

test('a viewer borrows only the mounted image request and releases its own URL',async()=>{
  const p=page(),source=new Image(),viewer=new Image(),changed=new Image();
  p.set(source,'/api/picture');p.set(viewer,'/api/picture',source);
  p.set(changed,'/api/another',source);
  await tick();assert.equal(p.requests.length,2);
  source.isConnected=false;p.mutate();
  assert.equal(p.requests[0].request.signal.aborted,false);
  p.requests[0].resolve(response());await tick();
  assert.equal(source.src,'');assert.equal(viewer.src,p.created[0]);
  p.set.release(viewer);assert.equal(p.requests[0].request.signal.aborted,true);
  assert.deepEqual(p.revoked,p.created);
  p.set.release(changed);assert.equal(p.requests[1].request.signal.aborted,true);
  p.set(viewer,'/api/picture',source);await tick();assert.equal(p.requests.length,3);
  p.events.pagehide();
});

test('two mounted images sharing bytes retain independent object URLs',async()=>{
  const p=page(),source=new Image(),viewer=new Image();
  p.set(source,'/api/picture');await tick();p.requests[0].resolve(response());await tick();
  p.set(viewer,'/api/picture',source);await tick();
  assert.equal(p.requests.length,1);assert.notEqual(viewer.src,source.src);
  p.set.release(viewer);assert.deepEqual(p.revoked,[viewer.src]);
  p.set.release(source);assert.deepEqual(p.revoked,[viewer.src,source.src]);
});

test('one transient gateway failure is retried while permission denial never tries an original',async()=>{
  for(const status of [401,403,503]){
    const p=page(),image=new Image();p.set(image,'/api/image');
    await tick();p.requests[0].resolve({ok:false,status});await tick();
    assert.equal(p.requests.length,status===503?2:1);
    if(status===503){
      p.requests[1].resolve(response());await tick();
      assert.equal(image.src,p.created[0]);assert.equal(image.errors,0);
    }else assert.equal(image.errors,1);
    p.events.pagehide();
  }
});

test('a route handoff retries the image once without retrying a released lease',async()=>{
  const p=page(),image=new Image();p.set(image,'/api/image');await tick();
  const changed=Object.assign(Error('route changed'),{name:'AbortError'});
  p.requests[0].reject(changed);await tick();
  assert.equal(p.requests.length,2);
  p.requests[1].reject(changed);await tick();
  assert.equal(p.requests.length,2);assert.equal(image.errors,1);
  p.set(image,'/api/image');await tick();p.set.release(image);
  p.requests[2].reject(changed);await tick();
  assert.equal(p.requests.length,3);assert.equal(image.errors,1);
});

test('external, data and local Blob images keep their existing source without a cloud request',()=>{
  const p=page(),image=new Image();
  for(const source of ['https://other.invalid/api/image','data:image/png;base64,AAAA','blob:'+origin+'/local']){
    p.set(image,source);assert.equal(image.src,source);
  }
  assert.equal(p.requests.length,0);assert.equal(p.created.length,0);
});

test('redirect, HTTP and Blob failures notify the current image and retain no lease',async()=>{
  for(const failure of ['redirect','denied','body']){
    const p=page(),image=new Image();let called=0;image.onerror=()=>called++;
    p.set(image,'/api/image');await tick();
    if(failure==='redirect')p.requests[0].reject(new TypeError('redirect refused'));
    else p.requests[0].resolve(failure==='denied'?{ok:false}:{ok:true,blob:async()=>{throw new Error('body interrupted');}});
    await tick();assert.equal(called,1);assert.equal(image.errors,1);assert.equal(p.created.length,0);
    assert.equal(p.requests[0].request.signal.aborted,true);
  }
});

test('an older image response cannot replace a later source or create an unused Blob',async()=>{
  const p=page(),image=new Image(),oldBody=deferred();
  p.set(image,'/api/old');await tick();p.requests[0].resolve({ok:true,blob:()=>oldBody.promise});await tick();
  p.set(image,'/api/new');await tick();assert.equal(p.requests[0].request.signal.aborted,true);
  p.requests[1].resolve(response());await tick();const current=image.src;
  oldBody.resolve(new Blob(['old'],{type:'image/png'}));await tick();
  assert.equal(image.src,current);assert.equal(p.created.length,1);assert.equal(image.errors,0);
  p.set(image,'data:image/png;base64,AAAA');assert.deepEqual(p.revoked,p.created);
});

test('removed images and sources changed outside the adapter reject late completion',async()=>{
  const p=page(),removed=new Image();p.set(removed,'/api/removed');await tick();
  removed.isConnected=false;p.mutate();p.requests[0].resolve(response());await tick();
  assert.equal(p.requests[0].request.signal.aborted,true);assert.equal(p.created.length,0);assert.equal(removed.errors,0);
  const changed=new Image();p.set(changed,'/api/original');await tick();changed.src='data:image/png;base64,NEW';
  p.requests[1].resolve(response());await tick();assert.equal(changed.src,'data:image/png;base64,NEW');assert.equal(p.created.length,0);
  const failed=new Image();p.set(failed,'/api/stale-failure');await tick();failed.src='data:image/png;base64,NEW';
  p.requests[2].reject(new Error('old failure'));await tick();assert.equal(failed.errors,0);
  const completed=new Image();p.set(completed,'/api/completed');await tick();p.requests[3].resolve(response());await tick();
  completed.isConnected=false;p.mutate();assert.deepEqual(p.revoked,p.created);
});
