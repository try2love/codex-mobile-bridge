'use strict';
// Saving a browser sign-in does not change either the desktop or the relay.
// Only the main process can redeem the saved sign-in for a desktop switch.
const {randomBytes,randomUUID}=require('node:crypto');
const {setTimeout:delay}=require('node:timers/promises');
const fs=require('node:fs'),path=require('node:path');
const {ORIGIN}=require('./link.cjs');
const {serveLocal}=require('../../shared/local-service.cjs');
const pending=state=>['starting','waiting','checking'].includes(state?.phase);
const validText=(s,n)=>typeof s==='string'&&s.trim()&&s.length<=n&&!/[\x00-\x1f\x7f]/.test(s);
const validToken=s=>validText(s,16384)&&!/\s/.test(s);
const providers=['zai','bigmodel'];
const signInFailed='登录未完成，请重新添加';
const expired='登录已过期，请重新登录';
const changed='官方远控配置已变化，请刷新后重试';
const invalid='登录方式未通过验证';
const unavailable='请重新授权此账号以用于桌面端';
const unknown='未能核验桌面登录，请在 ZCode 中检查当前账号';

function validDesktop(row){
  const session=row.desktop;
  return !!session&&validToken(session.access)&&(!session.refresh||validToken(session.refresh))&&
    (!session.linked||row.provider==='zai'&&validToken(session.linked.accessToken)&&validText(session.linked.customerId,320));
}

function expiredJwt(value){
  try{
    const payload=JSON.parse(Buffer.from(value.split('.')[1],'base64url').toString('utf8'));
    return Number.isFinite(payload.exp)&&payload.exp<=Date.now()/1000+30;
  }catch{return false;}
}

class RelayAccounts{
  constructor(service,{fetcher=globalThis.fetch,wait=delay}={}){
    this.service=service;
    this.fetcher=fetcher;this.wait=wait;
    this.file=path.join(service.localStorage?.directory||service.profile,'zcode-official-accounts.enc');
    this.task=null;this.saving=false;this.closed=false;
  }
  ensure(task){
    if(this.closed||this.service.disposed||task&&(task!==this.task||task.abort.signal.aborted||performance.now()>=task.deadline))
      throw Error(expired);
  }
  dispose(){
    this.closed=true;
    this.task?.abort.abort();
    this.applyAbort?.abort();
  }
  async call(endpoint,token,signal,body){
    const exchange=endpoint==='/api/auth/z/login';
    const response=await this.fetcher((exchange?'https://api.z.ai':ORIGIN)+endpoint,{
      method:body?'POST':'GET',redirect:'error',cache:'no-store',credentials:'omit',
      headers:{...(!exchange?{Authorization:'Bearer '+token}:{}),...(body?{'Content-Type':'application/json'}:{})},
      ...(body?{body:JSON.stringify(body)}:{}),signal:AbortSignal.any([signal,AbortSignal.timeout(15000)])
    });
    if(!response.ok)throw Error(signInFailed);
    const parts=[];let size=0;
    const reader=response.body.getReader();
    try{
      for(;;){
        const {done,value}=await reader.read();if(done)break;
        size+=value.byteLength;
        if(size>512*1024)throw Error(signInFailed);
        parts.push(Buffer.from(value));
      }
    }finally{await reader.cancel().catch(()=>{});}
    const envelope=JSON.parse(Buffer.concat(parts).toString('utf8'));
    if(!envelope?.data||(exchange?envelope.success===false||![undefined,null,0,200,'0','200'].includes(envelope.code):envelope.code!==0))
      throw Error(signInFailed);
    return envelope.data;
  }
  async desktopLogin(task,result){
    const zai=task.provider==='zai',source=zai?result.zai:result.bigmodel;
    let access=source?.access_token||(!zai&&source?.accessToken);
    if(!validToken(access))throw Error(signInFailed);
    const desktop={};
    if(zai){
      // Desktop expects a business token, never the OAuth grant returned by polling.
      const value=await this.call('/api/auth/z/login',null,task.abort.signal,{token:access});
      this.ensure(task);
      access=value.access_token||value.accessToken;
      if(result.bigmodel!=null)desktop.linked={customerId:result.bigmodel.customer_id,accessToken:result.bigmodel.access_token};
    }else if(source.refresh_token||source.refreshToken)desktop.refresh=source.refresh_token||source.refreshToken;
    desktop.access=access;
    if(!validDesktop({desktop,provider:task.provider})||expiredJwt(access)||expiredJwt(result.token))throw Error(signInFailed);
    for(const key of ['name','email'])if(validText(result.user[key],320))desktop[key]=result.user[key];
    return desktop;
  }
  async read(){
    const s=this.service,image=s.fileIdentity(this.file);
    if(image===null)return {image,rows:[]};
    const info=fs.lstatSync(this.file);
    if(!info.isFile()||info.size>2*1024*1024||!await s.secure())throw Error(changed);
    const data=s.encrypted(fs.readFileSync(this.file));
    const value=await s.waitStorage(s.credentialStorage().decryptStringAsync(data));
    s.localStorage?.assertCurrent(value);
    const rows=JSON.parse(value.result);
    if(!Array.isArray(rows)||rows.some(r=>!providers.includes(r?.provider)||!validText(r.id,64)||
       !validText(r.user,320)||!validText(r.name,100)||!validToken(r.jwt)))throw Error(changed);
    if(s.fileIdentity(this.file)!==image)throw Error(changed);
    return {rows,image,proof:value};
  }
  async write({image,proof,rows},task){
    const s=this.service;
    if(!await s.secure())throw Error(changed);
    this.ensure(task);
    const data=s.encrypted(await s.waitStorage(s.credentialStorage().encryptStringAsync(JSON.stringify(rows))));
    if(data.length>2*1024*1024)throw Error(changed);
    s.writePrivate(this.file,data,()=>{
      this.ensure(task);
      if(s.fileIdentity(this.file)!==image)throw Error(changed);
      if(proof)s.localStorage?.assertCurrent(proof);
      s.localStorage?.assertCurrent(data);
    });
  }
  async save(task,result){
    const user=result.user?.user_id,provider=task.provider;
    if(!validText(user,320)||!validToken(result.token)||result.provider&&result.provider!==provider)throw Error(signInFailed);
    const desktop=await this.desktopLogin(task,result);
    this.ensure(task);
    const saved=await this.read();
    const existing=saved.rows.find(row=>row.provider===provider&&row.user===user);
    const name=[task.name,existing?.name,result.user.name,result.user.email,user].find(v=>validText(v,100))||
      (provider==='zai'?'Z.AI':'BigModel');
    const row={id:existing?.id||randomUUID(),provider,user,name,jwt:result.token,desktop};
    saved.rows=saved.rows.filter(i=>i.id!==row.id).concat(row);
    await this.write(saved,task);
    return row.id;
  }
  async enroll(task){
    try{
      if(!await this.service.secure())throw Error(changed);
      this.ensure(task);
      const token=randomBytes(32).toString('hex'),signal=task.abort.signal;
      const started=performance.now();
      const init=await this.call('/api/v1/oauth/cli/init',token,signal,{provider:task.provider});
      this.ensure(task);
      const interval=init.poll_interval_sec*1000;
      const remaining=init.expires_at*1000-(Number.isFinite(init.server_time)?init.server_time*1000:Date.now());
      if(!Number.isFinite(init.expires_at)||!Number.isFinite(init.poll_interval_sec)||!Number.isFinite(remaining)||
         interval<1000||interval>=Math.min(remaining,300000)||!validText(init.flow_id,512)||
         !validText(init.authorize_url,16384)||['.','..'].includes(init.flow_id))throw Error(invalid);
      task.deadline=Math.min(task.deadline,started+remaining);
      this.ensure(task);
      task.url=this.service.loginPage(init.authorize_url,task.provider);
      task.phase='waiting';
      const endpoint='/api/v1/oauth/cli/poll/'+encodeURIComponent(init.flow_id);
      for(;;){
        await this.wait(Math.min(interval,Math.max(0,task.deadline-performance.now())),undefined,{signal});
        this.ensure(task);
        const result=await this.call(endpoint,token,signal);
        this.ensure(task);
        if(result.status==='pending')continue;
        if(result.status!=='ready')throw Error(signInFailed);
        task.url='';task.phase='checking';
        task.savedId=await this.save(task,result);
        task.phase='complete';
        return;
      }
    }catch{
      task.phase=task.abort.signal.aborted?'cancelled':'failed';
      if(task.phase==='failed')task.error=performance.now()>=task.deadline?expired:signInFailed;
    }finally{task.url='';}
  }
  async applyDesktop(id,activate){
    if(typeof activate!=='function')throw Error(invalid);
    const service=this.service,{rows,image}=await this.read();
    const row=rows.find(item=>item.id===id);
    if(!row||!validDesktop(row)||expiredJwt(row.jwt)||expiredJwt(row.desktop.access))throw Error(unavailable);
    const check=()=>{
      this.ensure();
      if(service.fileIdentity(this.file)!==image)throw Error(changed);
      if(service.runtime||service.connecting||service.restorePending||service.loginWindow)
        throw Error('请先断开官方远控并关闭登录窗口');
    };
    check();
    // The management mailbox persists requests on disk. Deliver the grant only
    // once over the private local channel, never in a mailbox or renderer reply.
    const ticket=randomBytes(32).toString('hex'),deadline=performance.now()+90000;
    let used=false;
    const stop=await serveLocal(service.profile,'zcode-desktop',request=>{
      check();
      if(used||performance.now()>=deadline||request?.ticket!==ticket||Object.keys(request).length!==1)throw Error(expired);
      used=true;
      return {provider:row.provider,user:row.user,jwt:row.jwt,desktop:row.desktop};
    },{worker:service.localServiceWorker});
    try{
      check();
      const reply=await activate(ticket,row.name);
      if(reply?.cancelled&&!used)return false;
      if(!used||reply?.verified!==true)throw Error(unknown);
      return true;
    }finally{used=true;stop();}
  }
  async apply(id){
    const s=this.service,target=s.targetLink();
    if(!target)throw Error('请先在连接设置中保存本机官方远控链接');
    const {sid,mid,url}=s.localLink(target);
    const generation=s.authGeneration,identity=s.fileIdentity(s.authFile),settings=s.fileIdentity(s.settingsFile);
    const check=()=>{
      this.ensure();
      if(s.runtime||s.connecting||s.restorePending||s.loginWindow)throw Error('请先断开官方远控并关闭登录窗口');
      if(!s.authCurrent(generation,identity,settings)||s.targetLink()!==target||s.localLink(target).url!==url)throw Error(changed);
    };
    check();
    const saved=await this.read(),row=saved.rows.find(item=>item.id===id);
    check();
    if(!row)throw Error(changed);
    this.applyAbort=new AbortController();
    const devices=await this.call('/api/v1/remote/device',row.jwt,this.applyAbort.signal);
    if(!Array.isArray(devices)||devices.filter(d=>d?.device_sid===sid&&d.device_mid===mid).length!==1)
      throw Error('此账号下未找到链接对应的本机设备');
    check();
    const auth={jwt:row.jwt,provider:row.provider,name:row.name,link:url,savedId:row.id};
    const encrypted=s.encrypted(await s.waitStorage(s.credentialStorage().encryptStringAsync(JSON.stringify(auth))));
    check();
    if(s.fileIdentity(this.file)!==saved.image)throw Error(changed);
    s.localStorage?.assertCurrent(saved.proof);
    s.writeAuth(encrypted,identity===null?null:fs.readFileSync(s.authFile),identity,settings);
    s.authGeneration++;s.auth=auth;s.reason='官方登录已保存，可连接官方远控。';
  }
  async status(id){
    const {rows}=await this.read();
    this.ensure();
    const t=this.task;
    if(id!==undefined&&id!==t?.id)throw Error(expired);
    const active=this.service.auth;
    const accounts=rows.map(row=>{
      const {id,name,provider,jwt}=row;
      const inUse=active?.savedId===id;
      return {id,name,provider,inUse,canRefresh:inUse&&active.jwt!==jwt,
        canUseDesktop:validDesktop(row)&&!expiredJwt(jwt)&&!expiredJwt(row.desktop.access)};
    });
    return {accounts,...(t?{id:t.id,phase:t.phase,name:t.name,loginMethod:t.provider,
      savedId:t.savedId||'',canOpen:!!t.url&&!t.abort.signal.aborted&&performance.now()<t.deadline,error:t.error||''}:{})};
  }
  async request(input,activate){
    const {operation,id,name='',loginMethod}=input;
    this.ensure();
    const start=operation==='login-start';
    const fields=start?['name','language','loginMethod']:['id'];
    if(Object.keys(input).some(key=>!['provider','action','operation',...fields].includes(key))||
       input.provider!=='zcode'||input.action!=='accounts'||(!start&&!(operation==='login-status'&&id===undefined)&&!validText(id,64)))
      throw Error(invalid);
    if(operation==='login-status')return this.status(id);
    if(start){
      if(!providers.includes(loginMethod)||typeof name!=='string'||name&& !validText(name,100))throw Error(invalid);
      if(this.saving||pending(this.task))throw Error('请先完成或取消正在进行的登录');
      this.task={id:randomUUID(),phase:'starting',provider:loginMethod,name:name.trim(),
        abort:new AbortController(),deadline:performance.now()+300000};
      this.task.done=this.enroll(this.task);
      return this.status(this.task.id);
    }
    if(['login-apply','login-desktop','login-remove'].includes(operation)){
      if(this.saving||pending(this.task))throw Error('请先完成或取消正在进行的登录');
      this.saving=true;
      try{
        if(operation==='login-desktop'){
          const desktopApplied=await this.applyDesktop(id,activate);
          return {...await this.status(),desktopApplied};
        }else if(operation==='login-apply')await this.apply(id);
        else{
          const saved=await this.read();
          if(!saved.rows.some(item=>item.id===id)||this.service.auth?.savedId===id)throw Error(changed);
          saved.rows=saved.rows.filter(item=>item.id!==id);
          await this.write(saved);
          if(this.task?.savedId===id)this.task=null;
        }
        return await this.status();
      }finally{this.saving=false;this.applyAbort=null;}
    }
    const task=this.task;
    if(id!==task?.id||!pending(task))throw Error(expired);
    if(operation==='login-cancel'){
      task.abort.abort();task.url='';task.phase='cancelled';
      return this.status(id);
    }
    if(operation==='login-open'&&task.url){
      this.ensure(task);
      await this.service.electron.shell.openExternal(this.service.loginPage(task.url,task.provider));
      return {opened:true};
    }
    throw Error(invalid);
  }
}
module.exports={RelayAccounts};
