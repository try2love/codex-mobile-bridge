'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const host=fs.readFileSync(require.resolve('../shared/cloud/src/host.js'),'utf8');
const origin='http://127.0.0.1:41001',grant='a'.repeat(32);
const route='thread%2Fchild~desktop%3Aclaude';

function workbench(fragment){
  const storage=new Map(),requests=[];
  const location=new URL(origin+'/'+fragment);
  class LocalRequest extends Request {
    constructor(input,options){super(typeof input==='string'?new URL(input,origin):input,options);}
  }
  const context={location,URL,Request:LocalRequest,Headers,
    history:{replaceState(_state,_title,url){location.href=new URL(url,origin).href;}},
    sessionStorage:{setItem:(key,value)=>storage.set(key,value),getItem:key=>storage.get(key)??null,removeItem:key=>storage.delete(key)},
    fetch:request=>{requests.push(request);}};
  context.window=context;
  vm.runInNewContext(host,context);
  return {location,storage,requests,fetch:context.fetch};
}

test('a cold cloud entry hands the initial chat to the workbench and only uses the grant in local headers',()=>{
  const page=workbench(`#cmb-cloud=${grant}&chat=${encodeURIComponent(route)}`);
  assert.equal(page.location.href,origin+'/#'+route);
  assert.equal(page.storage.get('cmb-cloud-view'),grant);
  page.fetch('/api/auth');
  page.fetch('https://other.invalid/api/auth');
  assert.equal(page.requests[0].headers.get('X-CMB-Cloud-View'),grant);
  assert.equal(page.requests[1].headers.get('X-CMB-Cloud-View'),null);
  assert.equal(page.requests[0].url,origin+'/api/auth');
});

test('cloud entry accepts the regular home and rejects malformed or non-chat fragments',()=>{
  const home=workbench('#cmb-cloud='+grant);
  assert.equal(home.location.href,origin+'/');
  assert.equal(home.storage.get('cmb-cloud-view'),grant);
  for(const suffix of ['&chat=pair=unsafe','&chat=//other.invalid','&chat='+route+'&chat='+route,'&chat=%E0%A4%A','&chat='+encodeURIComponent('a'.repeat(4609)+'~local')]){
    const page=workbench('#cmb-cloud='+grant+suffix);
    assert.equal(page.location.href,origin+'/');
    assert.equal(page.storage.has('cmb-cloud-view'),false);
  }
  const invalid=workbench('#cmb-cloud=invalid');
  assert.equal(invalid.location.href,origin+'/');
  assert.equal(invalid.storage.has('cmb-cloud-view'),false);
});
