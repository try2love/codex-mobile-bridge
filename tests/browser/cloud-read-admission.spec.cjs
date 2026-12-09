'use strict';
const {test,expect}=require('@playwright/test');
const http=require('node:http'),fs=require('node:fs'),path=require('node:path');
const base='/d/11111111-1111-4111-8111-111111111111';
const root=path.join(__dirname,'../..');
const app=fs.readFileSync(path.join(root,'web/shell/app.js'),'utf8');
const api=app.slice(app.indexOf('async function api('),app.indexOf('const workbench='));

test('cloud JSON bodies stay bounded while real HTTP sends and cancellation remain available',async({page})=>{
  const calls=[],bodies=[],sockets=new Set(),errors=[];let writes=0;
  page.on('pageerror',error=>errors.push(error.message));
  const server=http.createServer((req,res)=>{
    if(req.url==='/cloud-web.js'){res.setHeader('Content-Type','text/javascript');res.end(fs.readFileSync(path.join(root,'web/hosts/cloud-web.js')));return;}
    if(req.url.startsWith(base+'/api/')){
      calls.push(req.url);res.setHeader('Content-Type','application/json');
      if(req.method==='POST'){writes++;req.resume();res.end('{"sent":true}');return;}
      res.flushHeaders();bodies.push(res);return;
    }
    res.setHeader('Content-Type','text/html');res.end(`<script src="/cloud-web.js" data-base="${base}" data-account="22222222-2222-4222-8222-222222222222"></script><script>const csrf='fixture',hostUrl=BridgeRelayURL,t=v=>v,authLost=()=>{throw Error('unexpected auth loss')};${api};window.fixtureApi=api;</script>`);
  });
  server.on('connection',socket=>{sockets.add(socket);socket.on('close',()=>sockets.delete(socket));});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  try{
    await page.goto('http://127.0.0.1:'+server.address().port+'/');
    await page.evaluate(()=>{
      window.probe={activeAbort:new AbortController(),queuedAbort:new AbortController()};const p=probe;
      p.reads=Array.from({length:4},(_,i)=>fixtureApi('/api/read/'+i,undefined,i===0?p.activeAbort.signal:undefined).catch(e=>({error:e.name})));
      p.skipped=fixtureApi('/api/never',undefined,p.queuedAbort.signal).catch(e=>({error:e.name}));
      p.next=fixtureApi('/api/next');
    });
    await expect.poll(()=>calls.length).toBe(4);
    expect(await page.evaluate(()=>fixtureApi('/api/send',{text:'fixture'}))).toEqual({sent:true});
    expect(writes).toBe(1);
    await page.evaluate(()=>{probe.queuedAbort.abort();probe.activeAbort.abort();});
    await expect.poll(()=>calls.length).toBe(6);
    expect(await page.evaluate(()=>probe.skipped)).toEqual({error:'AbortError'});
    expect(await page.evaluate(()=>probe.reads[0])).toEqual({error:'AbortError'});
    expect(calls.some(p=>p.endsWith('/never'))).toBe(false);
    for(const body of bodies.slice(1))body.end('{"ok":true}');
    expect(await page.evaluate(()=>Promise.all([...probe.reads.slice(1),probe.next]))).toEqual(Array(4).fill({ok:true}));
    expect(writes).toBe(1);expect(errors).toEqual([]);
  }finally{for(const socket of sockets)socket.destroy();await new Promise(resolve=>server.close(resolve));}
});
