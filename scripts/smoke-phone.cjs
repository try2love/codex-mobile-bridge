'use strict';
// Isolated packaged gateways only. Each phone keeps its own key across restarts.
const assert=require('node:assert/strict'),fs=require('node:fs/promises'),path=require('node:path');
const {createHash,generateKeyPairSync,randomBytes,sign,X509Certificate}=require('node:crypto');
const https=require('node:https'),net=require('node:net');
const userAgent='BridgeMobile/0.1-Android';

async function secureRequest(data,url,options={},body){
  const pem=await fs.readFile(path.join(data,'lan-identity.pem'),'utf8');
  const ca=pem.match(/-----BEGIN CERTIFICATE-----[\s\S]+?-----END CERTIFICATE-----/)[0];
  return new Promise((resolve,reject)=>{
    const req=https.request(url,{...options,ca,agent:false,signal:AbortSignal.timeout(10000)},res=>{
      const leaf=res.socket.getPeerCertificate().raw, chunks=[];
      res.on('error',reject);
      res.on('data',chunk=>chunks.push(chunk));
      res.on('end',()=>resolve({leaf,status:res.statusCode,cookie:res.headers['set-cookie']?.[0],text:Buffer.concat(chunks).toString()}));
    });
    req.on('error',reject);req.end(body);
  });
}

function trustTestListener(session,data,entry){
  const url=new URL('/api/auth',entry);
  assert.equal(url.protocol,'https:');
  session.setCertificateVerifyProc(({hostname,certificate},done)=>{
    if(hostname!==url.hostname)return done(-3);
    // Compare against a fresh, CA- and host-verified connection after every restart.
    secureRequest(data,url).then(({leaf})=>new X509Certificate(certificate.data).raw.equals(leaf))
      .then(matches=>done(matches?0:-2),()=>done(-2));
  });
}

async function exchange(data,phone,route,body){
  const url=new URL(route,phone.entry),method=body?'POST':'GET';
  const headers={'User-Agent':userAgent,Origin:url.origin};
  if(body)headers['Content-Type']='application/json';
  if(phone.cookie)headers.Cookie=phone.cookie;
  const payload=body&&JSON.stringify(body);
  if(url.protocol==='http:'){
    const response=await fetch(url,{headers,method,body:payload,redirect:'error',signal:AbortSignal.timeout(10000)});
    assert.equal(response.status,200,'legacy '+route);
    return {value:await response.json(),cookie:response.headers.get('set-cookie')};
  }
  const initial=await secureRequest(data,new URL('/api/auth',url));
  assert.equal(initial.status,200);
  const {instance,clock,version}=JSON.parse(initial.text).deviceProof;
  assert.equal(version,1);
  const nonce=randomBytes(16).toString('base64url');
  const message=['cmb-device-v1',instance,url.origin,method,route,clock,nonce].join('\n');
  const signature=sign('sha256',Buffer.from(message),{key:phone.privateKey,dsaEncoding:'ieee-p1363'});
  headers['X-CMB-Device']=['v1',phone.point,clock,nonce,signature.toString('base64url')].join('.');
  const response=await secureRequest(data,url,{method,headers},payload);
  assert.equal(response.status,200,'verified '+route);
  return {value:JSON.parse(response.text),cookie:response.cookie};
}

async function pairPhone(worker,data,{legacy=false}={}){
  const {urls}=await worker('snapshot');
  const entry=urls.find(value=>{
    const {protocol,hostname}=new URL(value);
    return protocol===(legacy?'http:':'https:')&&net.isIPv4(hostname)&&!hostname.startsWith('127.');
  });
  assert.ok(entry,'isolated LAN entry');
  const grant=await worker('pairing',{action:'create',url:entry});
  assert.equal(new URL(grant.url).origin,new URL(entry).origin);
  const {privateKey,publicKey}=generateKeyPairSync('ec',{namedCurve:'prime256v1'});
  const {x,y}=publicKey.export({format:'jwk'});
  const point=Buffer.concat([Buffer.from([4]),Buffer.from(x,'base64url'),Buffer.from(y,'base64url')]).toString('base64url');
  const phone={entry,privateKey,point};
  const {cookie}=await exchange(data,phone,'/api/pair',{token:new URL(grant.url).hash.slice('#pair='.length)});
  if(!legacy)assert.match(cookie,/; Secure/i);
  phone.cookie=cookie.split(';',1)[0];
  assert.match(phone.cookie,/^codex_mobile_session(?:_[a-f0-9]{24})?=[A-Za-z0-9_-]{32,128}$/);
  phone.cookieName=phone.cookie.split('=')[0];
  phone.key=createHash('sha256').update(phone.cookie.split('=')[1]).digest('hex');
  await verifyPhone(data,phone,{legacy});
  return phone;
}

async function verifyPhone(data,phone,{worker,approve=false,legacy=false}={}){
  const url=new URL(phone.entry);
  url.protocol=legacy?'http:':'https:';
  const current={...phone,entry:url.href};
  let {value:auth}=await exchange(data,current,'/api/auth');
  if(approve){
    assert.equal(auth.authenticated,false);
    assert.match(auth.deviceConfirmation,/^\d{6}$/);
    await worker('devices',{action:'approve-device',id:phone.key,code:auth.deviceConfirmation});
    ({value:auth}=await exchange(data,current,'/api/auth'));
  }
  assert.equal(auth.authenticated,true,'original phone binding remains authenticated');
  assert.equal(auth.trustedDevice,true,'original phone remains trusted');
  assert.equal(auth.cookieName,phone.cookieName,'original cookie namespace');
  const state=JSON.parse(await fs.readFile(path.join(data,'auth-sessions.json'),'utf8'));
  assert.equal(state.cookieName,phone.cookieName,'persisted cookie namespace');
  assert.equal(state.sessions[phone.key]?.trustedDevice,true,'persisted original phone session');
  assert.equal(state.sessions[phone.key]?.expires,0,'original trust does not expire on upgrade');
  if(!legacy)assert.equal(state.sessions[phone.key].deviceKey,phone.point,'same enrolled device');
  return auth;
}
module.exports={pairPhone,verifyPhone,trustTestListener,userAgent};
