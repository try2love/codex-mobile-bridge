'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const root=path.resolve(__dirname,'..');
const copy=value=>JSON.parse(JSON.stringify(value));
const grant={required:true,active:true,expires_at:'2030-06-01T00:00:00Z',server_time:'2030-05-01T00:00:00Z'};
const account={configured:true,enabled:true,origin:'https://relay.example.test',account_id:'account-original',gateway_id:'gateway-original',login:'original-user',entitlement:grant,entitlement_error:'',runtime:{state:'connected'},bindings:[],web_access:{allowed:false,revision:0,error:''}};

function fixture(){
  const events=new Map(),timers=[],calls=[],responses={};
  let document,now=Date.parse('2030-05-01T00:00:00Z'),status={configured:false,enabled:false,entitlement:null,runtime:{state:'stopped'},bindings:[]};
  // Parse just the production panel's markup; no browser, Electron or live IPC runs.
  class Node{
    constructor(tag){this.tagName=tag.toUpperCase();this.nodeType=tag==='#text'?3:1;this.childNodes=[];this.attributes={};this.dataset={};this.style={};this.value='';this.type='';this._text='';this.hidden=false;this.disabled=false;this.required=false;this.open=false;this.listeners=new Map();this.classList={toggle(){}};}
    get children(){return this.childNodes.filter(node=>node.nodeType===1);}
    get textContent(){return this._text+this.childNodes.map(node=>node.textContent).join('');}
    set textContent(value){this._text=String(value);this.childNodes=[];}
    set innerHTML(html){
      this.childNodes=[];const stack=[this];
      for(const token of html.matchAll(/<\/?[a-z][^>]*>|[^<]+/gi)){
        const value=token[0];
        if(value.startsWith('</')){stack.pop();continue;}
        if(!value.startsWith('<')){const node=new Node('#text');node.textContent=value;stack.at(-1).append(node);continue;}
        const tag=value.match(/^<([a-z][a-z0-9-]*)/i)[1],node=new Node(tag);
        for(const attr of value.slice(tag.length+1,-1).matchAll(/([^\s=]+)(?:="([^"]*)")?/g))node.setAttribute(attr[1],attr[2]??'');
        stack.at(-1).append(node);
        if(!['input','img','br','hr','meta','link'].includes(tag))stack.push(node);
      }
    }
    append(...nodes){for(const node of nodes){node.parentElement=this;this.childNodes.push(node);if(this.tagName==='SELECT'&&node.tagName==='OPTION'&&this.children.length===1)this.value=node.value;}}
    prepend(node){node.parentElement=this;this.childNodes.unshift(node);}
    replaceChildren(...nodes){this._text='';this.childNodes=[];this.append(...nodes);}
    setAttribute(name,value){this.attributes[name]=String(value);if(name.startsWith('data-'))this.dataset[name.slice(5).replace(/-([a-z])/g,(_,letter)=>letter.toUpperCase())]=String(value);if(['type','value','id'].includes(name))this[name]=String(value);if(['required','hidden','disabled'].includes(name))this[name]=true;}
    getAttribute(name){return this.attributes[name]??null;}
    removeAttribute(name){delete this.attributes[name];}
    hasAttribute(name){return Object.hasOwn(this.attributes,name);}
    matches(selector){const attr=selector.match(/^\[([^=\]]+)(?:="([^"]*)")?\]$/);return attr?this.hasAttribute(attr[1])&&(attr[2]===undefined||this.getAttribute(attr[1])===attr[2]):selector.startsWith('#')?this.id===selector.slice(1):this.tagName===selector.toUpperCase();}
    querySelectorAll(selector){return this.children.flatMap(node=>[...(node.matches(selector)?[node]:[]),...node.querySelectorAll(selector)]);}
    querySelector(selector){return this.querySelectorAll(selector)[0]||null;}
    addEventListener(name,fn){this.listeners.set(name,fn);}
    setCustomValidity(message){this.validationMessage=message;}
    checkValidity(){if(this.disabled)return true;if(this.tagName==='FORM')return this.querySelectorAll('input').every(node=>node.checkValidity());return !this.validationMessage&&(!this.required||!!this.value)&&(this.type!=='email'||/^[^@]+@[^@]+\.[^@]+$/.test(this.value));}
    reportValidity(){return this.checkValidity();}
    focus(){document.activeElement=this;}
    showModal(){this.open=true;}
    close(){this.open=false;this.listeners.get('close')?.();}
  }
  document={body:new Node('body'),documentElement:{},hidden:false,createElement:tag=>new Node(tag),querySelector:selector=>document.body.querySelector(selector),querySelectorAll:selector=>document.body.querySelectorAll(selector),addEventListener:(name,fn)=>events.set(name,fn),dispatchEvent:event=>events.get(event.type)?.(event)};
  const panel=new Node('section');panel.setAttribute('data-panel','network');document.body.append(panel);
  function respond(payload){
    if(payload.action==='status')return copy(status);
    if(payload.action==='web-access'){status.web_access={allowed:payload.allowed,revision:payload.expected_revision+1,error:''};return copy(status);}
    if(payload.action==='login'){status=copy(responses.login||account);return copy(status);}
    if(payload.action==='logout'){status={configured:false,enabled:false,entitlement:null,runtime:{state:'stopped'},bindings:[]};return {...copy(status),logged_out:true,remote_logout_confirmed:true,logout_error:'',credential_clear_error:'',...copy(responses.logout||{})};}
    if(payload.action==='redeem'){
      const result=responses.redeem||{redeemed:true,entitlement:copy(grant),refresh_error:'',cloud:{...status,enabled:true,entitlement:copy(grant)}};
      if(result.cloud)status=copy(result.cloud);
      return copy(result);
    }
    if(payload.action==='access'){
      const item=responses.devices?.devices?.find(item=>item.binding_id===payload.binding_id)||status.bindings.find(item=>item.binding_id===payload.binding_id);
      const result=responses.access||{allowed:payload.allowed,remote_access_confirmed:true,access_error:''};
      if(item){
        item.allowed=payload.allowed&&result.remote_access_confirmed===true;
        item.trusted=true;item.generation=(item.generation||0)+1;
        item.remote_revision=(item.remote_revision||0)+1;
        item.remote_status=payload.allowed?'active':'disabled';item.sync_state=result.remote_access_confirmed?'confirmed':'unconfirmed';
        status.bindings=status.bindings.filter(pin=>pin.binding_id!==item.binding_id);status.bindings.push(copy(item));
      }
      if(result.remote_access_confirmed&&payload.replace_binding_id){
        const old=responses.devices?.devices?.find(entry=>entry.binding_id===payload.replace_binding_id);
        if(old)old.remote_status='revoked';
      }
      return copy(result);
    }
    return copy(responses[payload.action]||{});
  }
  let request=respond;
  class Clock extends Date{static now(){return now;}}
  const context=vm.createContext({document,Date:Clock,URL,TextEncoder,CustomEvent:class{constructor(type){this.type=type;}},localStorage:{getItem(){return null;},setItem(){}},setInterval:fn=>{timers.push(fn);return timers.length;},window:{confirm:()=>false,bridgeDesktop:{cloud:async payload=>{calls.push(copy(payload));return request(payload);}}}});
  for(const file of ['web/shared/i18n.js','desktop/features/connections/cloud.js'])vm.runInContext(fs.readFileSync(path.join(root,file),'utf8'),context,{filename:file});
  const node=key=>document.querySelector('[data-cloud-'+key+']');
  const flush=()=>new Promise(resolve=>setImmediate(resolve));
  return {calls,responses,respond,node,context,flush,setRequest:fn=>request=fn,setStatus:value=>status=copy(value),update(value){status=copy(value);context.window.CloudPanel.update(copy(value));},language:value=>vm.runInContext('BridgeI18n.setLanguage('+JSON.stringify(value)+')',context),async action(name){await document.querySelector('[data-cloud-action="'+name+'"]').onclick();await flush();},async tick(ms){now+=ms;for(const timer of timers)await timer();await flush();},root:()=>document.querySelector('#cloud-account'),dialog:()=>document.querySelector('#cloud-login-dialog'),renewal:()=>document.querySelector('#cloud-renewal'),device:()=>document.querySelector('#cloud-device-settings'),openDevice(binding){document.querySelector('[data-cloud-device-settings="'+binding+'"]').onclick();},async login(){node('open-login').onclick();node('server').value='custom';node('origin').value=account.origin;node('login').value=account.login;node('password').value='synthetic-password';node('login-form').onsubmit({preventDefault(){},stopPropagation(){}});await flush();}};
}

async function signedIn(ui,value=account){ui.update(value);await ui.flush();ui.calls.length=0;}

test('legacy cloud sign-in stays configured and migration only runs after its button is pressed',async()=>{
  const ui=fixture();ui.language('en');
  const legacy={...account,credentials_migration_required:true};
  await signedIn(ui,legacy);
  await ui.tick(6000);
  assert.deepEqual(ui.calls,[]);
  assert.equal(ui.root().hidden,false);
  assert.equal(ui.node('open-login').hidden,true);
  assert.equal(ui.node('credential-migration').hidden,false);
  assert.equal(ui.node('state').textContent,'Cloud sign-in migration needed');
  assert.equal(ui.node('state').hidden,false);
  assert.equal(ui.renewal().querySelector('[data-cloud-action="redeem"]').disabled,true);
  ui.setRequest(payload=>{
    if(payload.action==='migrate-credentials'){
      const restored={...account,credentials_migration_required:false};
      ui.setStatus(restored);return restored;
    }
    return ui.respond(payload);
  });
  await ui.action('migrate-credentials');
  assert.deepEqual(ui.calls.filter(call=>call.action==='migrate-credentials'),[{action:'migrate-credentials'}]);
  assert.equal(ui.node('credential-migration').hidden,true);
  assert.equal(ui.node('result').textContent,'Cloud sign-in migrated. Paired phones are unchanged.');
  assert.equal(ui.node('open-login').hidden,true);
  assert.equal(ui.renewal().querySelector('[data-cloud-action="redeem"]').disabled,false);
  assert.ok(ui.calls.some(call=>call.action==='devices'));
});

test('a cancelled credential migration retains the saved account and does not retry on a timer',async()=>{
  const ui=fixture();ui.language('en');
  await signedIn(ui,{...account,credentials_migration_required:true});
  ui.setRequest(payload=>{if(payload.action==='migrate-credentials')throw Error('Cloud service: native_vault_unavailable');return ui.respond(payload);});
  await ui.action('migrate-credentials');
  await ui.tick(6000);
  assert.deepEqual(ui.calls,[{action:'migrate-credentials'}]);
  assert.equal(ui.node('credential-migration').hidden,false);
  assert.equal(ui.node('open-login').hidden,true);
  assert.match(ui.node('result').textContent,/native_vault_unavailable/);
  assert.equal(ui.root().querySelector('[data-cloud-action="migrate-credentials"]').disabled,false);
});

const retiredAccount={...account,origin:'https://bridge.waken.cloudns.be:8787'};
const officialAccount={...account,origin:'https://bridge.apijr.xyz',gateway_id:'gateway-official'};

function submitLogin(ui){
  ui.node('login').value=officialAccount.login;
  ui.node('password').value='synthetic-password';
  ui.node('login-form').onsubmit({preventDefault(){},stopPropagation(){}});
  return ui.flush();
}

test('a retired account uses the standard logout and sign-in controls even when remote logout is unconfirmed',async()=>{
  const ui=fixture();ui.language('en');
  await signedIn(ui,retiredAccount);
  assert.equal(ui.node('open-renewal').hidden,false);
  assert.equal(ui.node('open-login').hidden,true);
  assert.equal(ui.node('retired-logout'),null);
  ui.node('open-login').onclick();
  assert.equal(ui.dialog().open,false);
  assert.deepEqual(ui.calls,[]);
  assert.equal(ui.respond({action:'status'}).origin,retiredAccount.origin);

  ui.responses.logout={remote_logout_confirmed:false,logout_error:'network_or_certificate_error'};
  await ui.action('logout');
  assert.deepEqual(ui.calls,[{action:'logout'}]);
  assert.equal(ui.node('open-login').hidden,false);
  assert.match(ui.node('result').textContent,/Signed out locally/);
  ui.responses.login=officialAccount;
  ui.node('open-login').onclick();
  assert.equal(ui.node('server').value,'official');
  assert.equal(ui.node('server').disabled,false);
  assert.equal(ui.node('password').value,'');
  await submitLogin(ui);
  const login={action:'login',origin:officialAccount.origin,login:retiredAccount.login,password:'synthetic-password'};
  assert.deepEqual(ui.calls,[{action:'logout'},login,{action:'status'}]);
  assert.equal(ui.dialog().open,false);
  assert.equal(ui.node('open-login').hidden,true);
  assert.equal(ui.node('web-allow').checked,false);
  assert.equal(ui.respond({action:'status'}).origin,officialAccount.origin);
});

test('late login receipts and status reads cannot repaint a different selected account',async()=>{
  for(const action of ['login','status']){
    const ui=fixture();
    let complete;
    ui.setRequest(request=>request.action===action?new Promise(resolve=>complete=resolve):officialAccount);
    ui.node('open-login').onclick();await submitLogin(ui);
    assert.equal(typeof complete,'function');
    ui.update({...account,login:'different-user'});
    complete(officialAccount);await ui.flush();
    assert.equal(ui.node('open-login').hidden,true);
    assert.equal(ui.respond({action:'status'}).login,'different-user');
    assert.equal(ui.node('result').textContent,'');
    assert.deepEqual(ui.calls.map(call=>call.action),action==='login'?['login']:['login','status']);
  }
});

test('a sign-in receipt that disagrees with the current gateway is not accepted',async()=>{
  const ui=fixture();ui.language('en');
  ui.setRequest(request=>request.action==='login'?officialAccount:{...officialAccount,gateway_id:'different-gateway'});
  ui.node('open-login').onclick();await submitLogin(ui);
  assert.equal(ui.dialog().open,true);
  assert.equal(ui.node('open-login').hidden,false);
  assert.equal(ui.node('password').value,'');
  assert.match(ui.node('login-result').textContent,/could not be confirmed/);
  assert.deepEqual(ui.calls.map(call=>call.action),['login','status']);
});

test('cloud device presence uses the selected language for both states',async()=>{
  const ui=fixture();await signedIn(ui);
  ui.responses.devices={devices:[true,false].map(online=>({
    binding_id:online?'online-id':'offline-id',device_name:'iPhone',trusted:true,allowed:true,
    remote_status:'active',online,
  }))};
  await ui.tick(2000);
  ui.language('zh');
  assert.match(ui.node('devices').textContent,/在线/);
  assert.match(ui.node('devices').textContent,/离线/);
  assert.doesNotMatch(ui.node('devices').textContent,/Online|Offline/);
  ui.language('en');
  assert.match(ui.node('devices').textContent,/Online/);
  assert.match(ui.node('devices').textContent,/Offline/);
});

test('web access starts off and writes only explicit account-scoped permission',async()=>{
  const ui=fixture();await signedIn(ui);ui.language('en');
  const input=ui.node('web-allow');assert.equal(input.checked,false);assert.equal(input.disabled,false);
  input.checked=true;await input.onchange();
  assert.deepEqual(ui.calls,[{action:'web-access',origin:account.origin,account_id:account.account_id,gateway_id:account.gateway_id,allowed:true,expected_revision:0},{action:'capabilities',origin:account.origin}]);
  assert.equal(input.checked,true);assert.match(ui.node('result').textContent,/allowed/);
  input.checked=false;await input.onchange();
  assert.equal(input.checked,false);assert.equal(ui.calls[2].expected_revision,1);assert.match(ui.node('result').textContent,/disconnected/);
  ui.language('zh');assert.match(ui.node('result').textContent,/[\u4e00-\u9fff]/);
});

test('web permission failures refresh without replay and stale account completions are ignored',async()=>{
  const ui=fixture();await signedIn(ui);ui.language('en');
  ui.setRequest(payload=>{if(payload.action==='web-access')throw Error('request timed out');return ui.respond(payload);});
  ui.node('web-allow').checked=true;await ui.node('web-allow').onchange();
  assert.equal(ui.node('web-allow').checked,false);
  assert.deepEqual(ui.calls.map(c=>c.action),['web-access','status']);
  let complete;ui.setRequest(payload=>payload.action==='web-access'?new Promise(resolve=>complete=resolve):ui.respond(payload));
  ui.node('web-allow').checked=true;const pending=ui.node('web-allow').onchange();
  ui.update({...account,account_id:'other-account'});
  complete({...account,web_access:{allowed:true,revision:1,error:''}});await pending;
  assert.equal(ui.node('web-allow').checked,false);
  assert.doesNotMatch(ui.node('result').textContent,/Web access allowed/);
});

test('a failed persisted disable has an explicit recovery without granting access',async()=>{
  const ui=fixture();await signedIn(ui,{...account,web_access:{allowed:false,revision:3,error:'web_access_storage_error'}});
  assert.equal(ui.node('web-allow').disabled,true);assert.equal(ui.node('web-disable').hidden,false);
  await ui.node('web-disable').onclick();
  assert.equal(ui.calls[0].action,'web-access');assert.equal(ui.calls[0].allowed,false);
  assert.equal(ui.calls[0].expected_revision,3);assert.equal(ui.node('web-disable').hidden,true);
});

test('web address uses the selected server capability once per enabled account and repaint preserves it',async()=>{
  const ui=fixture();ui.responses.capabilities={web_client:{enabled:true,origin:'https://web.example.test:9443'}};
  const enabled={...account,web_access:{allowed:true,revision:1,error:''}};
  ui.update(enabled);await ui.flush();
  assert.deepEqual(ui.calls,[{action:'capabilities',origin:account.origin}]);
  assert.equal(ui.node('web-address').textContent,'https://web.example.test:9443');assert.equal(ui.node('web-address-panel').hidden,false);
  ui.node('code').value='KEEP-THIS-CODE';ui.language('en');ui.language('zh');ui.update(enabled);await ui.flush();
  assert.equal(ui.calls.length,1);assert.equal(ui.node('code').value,'KEEP-THIS-CODE');
  ui.update(account);assert.equal(ui.node('web-address-panel').hidden,true);assert.equal(ui.node('web-address').textContent,'');
});

test('web address rejects invalid server origins and only retries after an explicit refresh',async()=>{
  for(const origin of ['http://web.example.test','javascript:alert(1)','https://user:pass@web.example.test','https://web.example.test/path','https://web.example.test?token=secret','https://web.example.test/#fragment','https://WEB.example.test','https://web.example.test\n']){
    const ui=fixture();ui.responses.capabilities={web_client:{enabled:true,origin}};
    const enabled={...account,web_access:{allowed:true,revision:1,error:''}};
    ui.update(enabled);await ui.flush();
    assert.equal(ui.node('web-address').textContent,'',origin);assert.equal(ui.node('web-address-field').hidden,true);
    assert.equal(ui.node('web-address-refresh').hidden,false);
    ui.language('en');ui.update(enabled);await ui.flush();assert.equal(ui.calls.length,1);
    ui.responses.capabilities={web_client:{enabled:true,origin:'https://bridge.apijr.xyz'}};
    await ui.node('web-address-refresh').onclick();assert.equal(ui.node('web-address').textContent,'https://bridge.apijr.xyz');
  }
});

test('late web address reads cannot cross accounts or restore a disabled entry',async()=>{
  const ui=fixture(),pending=[];
  ui.setRequest(payload=>payload.action==='capabilities'?new Promise(resolve=>pending.push(resolve)):ui.respond(payload));
  const enabled={...account,web_access:{allowed:true,revision:1,error:''}};
  ui.update(enabled);
  ui.update({...enabled,origin:'https://other.example.test',account_id:'other-account'});
  pending[1]({web_client:{enabled:true,origin:'https://other-web.example.test'}});await ui.flush();
  pending[0]({web_client:{enabled:true,origin:'https://old-web.example.test'}});await ui.flush();
  assert.equal(ui.node('web-address').textContent,'https://other-web.example.test');
  ui.update(enabled);ui.update(account);
  pending[2]({web_client:{enabled:true,origin:'https://late-web.example.test'}});await ui.flush();
  assert.equal(ui.node('web-address').textContent,'');assert.equal(ui.node('web-address-panel').hidden,true);
});

test('unavailable or failed web capability leaves an explicit retry without affecting permission',async()=>{
  for(const fails of [false,true]){
    const ui=fixture();ui.language('en');ui.setRequest(payload=>{if(fails&&payload.action==='capabilities')throw Error('offline');return ui.respond(payload);});
    ui.update({...account,web_access:{allowed:true,revision:1,error:''}});await ui.flush();
    assert.equal(ui.node('web-allow').checked,true);assert.equal(ui.node('web-address').textContent,'');assert.equal(ui.node('web-address-refresh').hidden,false);
    assert.match(ui.node('web-address-status').textContent,fails?/Could not load/:/has not provided/);
  }
});

test('logged-in cloud accounts hide the sign-in entry and have no manual relay switch',async()=>{
  const ui=fixture();assert.equal(ui.node('open-login').hidden,false);
  ui.update({...account,enabled:false});await ui.flush();
  assert.equal(ui.node('open-login').hidden,true);assert.equal(ui.node('open-renewal').hidden,false);
  assert.equal(ui.renewal().open,false);
  assert.equal(ui.root().querySelector('[data-cloud-action="enabled"]'),null);
  assert.equal(ui.root().querySelector('[data-cloud-action="pairing"]'),null);
  ui.node('open-login').onclick();assert.equal(ui.dialog().open,false);
  assert.deepEqual(ui.calls,[]);
});

test('successful login closes the modal and describes automatic relay eligibility',async()=>{
  const ui=fixture();await ui.login();
  assert.equal(ui.dialog().open,false);assert.equal(ui.node('open-login').hidden,true);
  assert.match(ui.node('result').textContent,/[\u4e00-\u9fff]/);
  ui.language('en');assert.equal(ui.node('result').textContent,'Cloud sign-in completed. Phones on this account appear automatically; allow connections on this desktop.');
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['login','status']);
  assert.equal(ui.node('password').value,'');
});

test('the recovery button is outside labels and the password label explicitly targets its input',()=>{
  const ui=fixture(),button=ui.node('forgot-link'),label=ui.node('password-label'),input=ui.node('password');
  for(let node=button.parentElement;node;node=node.parentElement)assert.notEqual(node.tagName,'LABEL');
  assert.equal(label.tagName,'LABEL');assert.ok(input.id);assert.equal(label.getAttribute('for'),input.id);
});

test('eligible service with a stopped gateway has translated automatic-enable guidance',async()=>{
  const ui=fixture();await signedIn(ui,{...account,runtime:{state:'stopped'}});ui.language('en');
  assert.equal(ui.node('state').textContent,'Cloud service enabled automatically. Start the gateway to connect.');
  ui.language('zh');assert.equal(ui.node('state').textContent,'云服务已自动启用，启动网关后即可连接。');
  assert.equal(ui.root().querySelector('[data-cloud-action="pairing"]'),null);
  assert.deepEqual(ui.calls,[]);
});

test('service mode, expiry dates and pairing readiness come from the current server state',async()=>{
  const ui=fixture();await signedIn(ui,{...account,enabled:false,entitlement:{...grant,active:false}});
  assert.equal(ui.node('redeem').hidden,false);assert.equal(ui.root().querySelector('[data-cloud-action="pairing"]'),null);
  assert.equal(ui.root().querySelector('[data-cloud-action="entitlement"]'),null);
  ui.update({...account,entitlement:{...grant,required:false,expires_at:null}});ui.language('en');
  assert.equal(ui.node('entitlement').textContent,'Active (selfhost)');assert.equal(ui.node('redeem').hidden,true);
  ui.update(account);
  assert.equal(ui.node('entitlement').textContent,'Active until '+new Date(grant.expires_at).toLocaleString('en-US'));
  const count=ui.calls.length;ui.language('zh');
  assert.equal(ui.node('entitlement').textContent,'\u670d\u52a1\u6709\u6548\u671f\u81f3 '+new Date(grant.expires_at).toLocaleString('zh-CN'));assert.equal(ui.calls.length,count);
});

test('confirmed redemption immediately displays refreshed expiry without another redemption',async()=>{
  const ui=fixture();await signedIn(ui);const renewed={...grant,expires_at:'2030-07-01T00:00:00Z'};
  ui.responses.redeem={redeemed:true,entitlement:renewed,refresh_error:'',cloud:{...account,entitlement:renewed}};
  ui.node('code').value='TEST-ONLY-CODE';await ui.action('redeem');ui.language('en');
  assert.equal(ui.node('code').value,'');assert.equal(ui.node('result').textContent,'Service days redeemed. Service status refreshed.');
  assert.equal(ui.node('entitlement').textContent,'Active until '+new Date(renewed.expires_at).toLocaleString('en-US'));
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['redeem','status']);
});

test('a confirmed redemption with status failure warns against submitting again',async()=>{
  const ui=fixture();await signedIn(ui);
  ui.responses.redeem={redeemed:true,entitlement:null,refresh_error:'network_or_certificate_error',cloud:{...account,enabled:false,entitlement:null,entitlement_error:'network_or_certificate_error'}};
  ui.node('code').value='TEST-ONLY-CODE';await ui.action('redeem');ui.language('en');
  assert.equal(ui.node('result').textContent,'Service days redeemed, but service status could not be verified. Do not redeem again.');
  ui.language('zh');assert.match(ui.node('result').textContent,/请勿再次兑换/);
  await ui.tick(5000);
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['redeem','status']);
});

test('a failed local status read after confirmed redemption does not misreport the redeemed write',async()=>{
  const ui=fixture();await signedIn(ui);ui.setRequest(payload=>{if(payload.action==='status')throw Error('synthetic status failure');return ui.respond(payload);});
  await ui.action('redeem');ui.language('en');
  assert.equal(ui.node('result').textContent,'Service days redeemed, but service status could not be verified. Do not redeem again.');
  assert.equal(ui.calls.filter(call=>call.action==='redeem').length,1);
});

test('unknown redemption outcomes never replay on language changes or automatic refresh',async()=>{
  const ui=fixture();await signedIn(ui);ui.setRequest(payload=>{if(payload.action==='redeem')throw Error('Cloud service: network_or_certificate_error');return ui.respond(payload);});
  ui.node('code').value='TEST-ONLY-CODE';await ui.action('redeem');
  ui.language('en');ui.language('zh');await ui.tick(60000);
  assert.equal(ui.calls.filter(call=>call.action==='redeem').length,1);assert.equal(ui.node('code').value,'');
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['redeem']);
});

test('background timers never query qualification before or after redemption',async()=>{
  const ui=fixture();await signedIn(ui);
  await ui.tick(60000);const renewed={...grant,expires_at:'2030-08-01T00:00:00Z'};
  ui.responses.redeem={redeemed:true,entitlement:renewed,refresh_error:'',cloud:{...account,entitlement:renewed}};
  await ui.action('redeem');await ui.tick(3600000);ui.language('en');
  assert.equal(ui.node('entitlement').textContent,'Active until '+new Date(renewed.expires_at).toLocaleString('en-US'));
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['redeem','status']);
});

test('late redemption receipts cannot cross server, account or gateway identity',async()=>{
  for(const change of [{origin:'https://other.example.test'},{account_id:'other-account'},{gateway_id:'other-gateway'}]){
    const ui=fixture();await signedIn(ui);let finish;
    ui.setRequest(payload=>payload.action==='redeem'?new Promise(resolve=>finish=resolve):ui.respond(payload));
    const pending=ui.action('redeem');
    const selfhost={...grant,required:false,expires_at:null};ui.update({...account,...change,entitlement:selfhost});
    finish({redeemed:true,entitlement:grant,cloud:account});await pending;ui.language('en');
    assert.equal(ui.node('entitlement').textContent,'Active (selfhost)');assert.equal(ui.node('redeem').hidden,true);
    assert.equal(ui.node('result').textContent,'');
    assert.deepEqual(ui.calls.map(call=>call.action),['redeem']);
  }
});

test('logout restores the sign-in button without starting a login or relay operation',async()=>{
  const ui=fixture();await signedIn(ui);ui.node('open-renewal').onclick();await ui.action('logout');
  assert.equal(ui.node('open-login').hidden,false);assert.equal(ui.node('open-renewal').hidden,true);assert.equal(ui.renewal().open,false);
  assert.equal(ui.node('entitlement').textContent,'');
  ui.language('en');assert.equal(ui.node('result').textContent,'Signed out of the cloud account.');
  ui.language('zh');assert.equal(ui.node('result').textContent,'\u5df2\u9000\u51fa\u4e91\u8d26\u53f7\u3002');
  await ui.tick(60000);assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout']);
});

test('logout with expired credentials or a failed remote request displays local completion',async()=>{
  for(const code of ['login_required','authentication_required','network_or_certificate_error']){
    const ui=fixture();await signedIn(ui);ui.responses.logout={remote_logout_confirmed:false,logout_error:code};
    await ui.action('logout');ui.language('en');
    assert.equal(ui.node('open-renewal').hidden,true);assert.equal(ui.node('open-login').hidden,false);
    assert.equal(ui.node('result').textContent,'Signed out locally. Cloud session revocation could not be confirmed; direct connections are unchanged.');
    ui.language('zh');assert.match(ui.node('result').textContent,/\u5df2\u5728\u672c\u673a\u9000\u51fa/);
    await ui.tick(60000);assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout']);
  }
});

test('logout clearly distinguishes an uncleared credential vault from remote revocation',async()=>{
  const ui=fixture();await signedIn(ui);ui.responses.logout={credential_clear_error:'native_vault_unavailable'};
  await ui.action('logout');ui.language('en');
  assert.equal(ui.node('open-renewal').hidden,true);
  assert.equal(ui.node('result').textContent,'Signed out locally, but saved cloud credentials could not be cleared. Check the system credential vault.');
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout']);
});

test('a legacy logout error is reconciled as local completion only after status confirms it',async()=>{
  const ui=fixture();await signedIn(ui);
  ui.setRequest(payload=>{if(payload.action==='logout'){ui.respond(payload);throw Error('Cloud service: login_required');}return ui.respond(payload);});
  await ui.action('logout');ui.language('en');
  assert.equal(ui.node('open-renewal').hidden,true);assert.equal(ui.node('open-login').hidden,false);
  assert.equal(ui.node('result').textContent,'Signed out locally. Cloud session revocation could not be confirmed; direct connections are unchanged.');
  await ui.tick(60000);assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout','status']);
});

test('an unconfirmed logout keeps the account visible and never replays the write',async()=>{
  const ui=fixture();await signedIn(ui);
  ui.setRequest(payload=>{if(payload.action==='logout')throw Error('Cloud service: login_required');return ui.respond(payload);});
  await ui.action('logout');ui.language('en');
  assert.equal(ui.node('open-renewal').hidden,false);assert.equal(ui.node('open-login').hidden,true);
  assert.match(ui.node('result').textContent,/login_required/);
  ui.language('zh');await ui.tick(60000);
  assert.equal(ui.calls.filter(call=>call.action==='logout').length,1);
});

test('confirmed logout does not depend on another fallible status request',async()=>{
  const ui=fixture();await signedIn(ui);
  ui.setRequest(payload=>{if(payload.action==='status')throw Error('synthetic status failure');return ui.respond(payload);});
  await ui.action('logout');ui.language('en');
  assert.equal(ui.node('open-renewal').hidden,true);assert.equal(ui.node('result').textContent,'Signed out of the cloud account.');
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout']);
});

test('a configured logout response is not accepted as local completion',async()=>{
  const ui=fixture();await signedIn(ui);
  ui.setRequest(payload=>payload.action==='logout'?copy(account):ui.respond(payload));
  await ui.action('logout');ui.language('en');
  assert.equal(ui.node('open-renewal').hidden,false);assert.equal(ui.node('open-login').hidden,true);
  assert.equal(ui.node('result').textContent,'The cloud sign-out result could not be confirmed. Refresh status before trying again.');
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout','status']);
});

test('a logout response after a local signed-out snapshot still renders completion',async()=>{
  const ui=fixture();await signedIn(ui);let finish;
  ui.setRequest(payload=>payload.action==='logout'?new Promise(resolve=>finish=resolve):ui.respond(payload));
  const pending=ui.action('logout');const result=ui.respond({action:'logout'});ui.update(result);
  finish(result);await pending;ui.language('en');
  assert.equal(ui.node('open-login').hidden,false);assert.equal(ui.node('result').textContent,'Signed out of the cloud account.');
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout']);
});

test('a late logout response cannot clear a different configured account',async()=>{
  const ui=fixture();await signedIn(ui);let finish;
  ui.setRequest(payload=>payload.action==='logout'?new Promise(resolve=>finish=resolve):ui.respond(payload));
  const pending=ui.action('logout');ui.update({...account,account_id:'new-account',login:'new-user'});
  finish({configured:false,enabled:false,logged_out:true,bindings:[]});await pending;
  assert.equal(ui.renewal().open,false);assert.equal(ui.node('open-login').hidden,true);
  assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout']);
});

test('timers after logout cannot restore entitlement or retry cloud work',async()=>{
  const ui=fixture();await signedIn(ui);
  await ui.tick(60000);await ui.action('logout');await ui.flush();ui.language('en');
  assert.equal(ui.node('open-login').hidden,false);assert.equal(ui.node('entitlement').textContent,'');
  assert.equal(ui.node('result').textContent,'Signed out of the cloud account.');
  await ui.tick(60000);assert.deepEqual(ui.calls.filter(call=>!['devices'].includes(call.action)).map(call=>call.action),['logout']);
});

test('pairing explains scan consent and shows gateway progress without another approval button',async()=>{
  const ui=fixture();await signedIn(ui);ui.language('en');
  const candidate={binding_id:'request-one',device_name:'Test phone',proof_verified:true,allowed:false,remote_status:'pending',remote_revision:0,generation:0,pairing_image:'data:image/png;base64,AAAA'};
  const old={binding_id:'old-phone',device_name:'Old phone',trusted:true,allowed:true,remote_status:'active',remote_revision:1};
  const other={...old,binding_id:'other-phone',device_name:'Other phone'};
  ui.responses.devices={devices:[candidate,old,other]};
  await ui.tick(2000);
  const row=()=>ui.node('devices').querySelector('[data-cloud-device="request-one"]');
  assert.equal(ui.device().open,false);
  assert.match(row().textContent,/Phone pairing pending/);
  assert.equal(row().querySelector('img'),null);
  ui.openDevice('request-one');
  assert.equal(ui.node('pairing-image').hidden,false);
  assert.match(ui.node('device-state').textContent,/Scan to allow this phone to connect/);
  assert.equal(ui.node('device-controls').hidden,true);
  assert.equal(ui.calls.some(call=>call.action==='access'),false);
  candidate.scan_verified=true;candidate.pairing_in_progress=true;
  await ui.tick(2000);
  assert.equal(ui.node('pairing-image').hidden,true);
  assert.equal(ui.node('copy-pairing').hidden,true);
  assert.match(row().textContent,/Phone verified\. Connecting/);
  ui.language('zh');assert.match(row().textContent,/手机已验证，正在连接/);
  Object.assign(candidate,{trusted:true,allowed:true,remote_status:'active',remote_revision:1,pairing_in_progress:false});
  await ui.tick(2000);
  assert.deepEqual(ui.calls.filter(call=>call.action==='access'),[]);
  assert.equal(ui.node('device-controls').hidden,false);
  assert.equal(row().querySelector('[data-cloud-allow]').checked,true);
  assert.ok(ui.node('devices').querySelector('[data-cloud-device="old-phone"]'));
  assert.ok(ui.node('devices').querySelector('[data-cloud-device="other-phone"]'));
});

test('pairing shows the required replacement before scan and never retries an uncertain grant',async()=>{
  const ui=fixture();await signedIn(ui);ui.language('en');
  const candidate={binding_id:'request-one',device_name:'Phone',proof_verified:true,remote_status:'pending',
    pairing_image:'data:image/png;base64,AAAA',replaces_binding_id:'old-phone'};
  ui.responses.devices={devices:[candidate,{binding_id:'old-phone',device_name:'Old phone',trusted:true,remote_status:'disabled'}]};
  await ui.tick(2000);
  ui.openDevice('request-one');
  assert.match(ui.node('device-replaces').textContent,/Replaces Old phone/);
  candidate.scan_verified=true;
  await ui.tick(2000);
  assert.match(ui.node('device-state').textContent,/Connection could not be confirmed/);
  assert.equal(ui.node('copy-pairing').hidden,true);
  await ui.tick(60000);ui.language('zh');
  assert.match(ui.node('device-state').textContent,/无法确认连接结果/);
  assert.equal(ui.calls.some(call=>call.action==='access'),false);
});

test('deleting a paired phone confirms its identity and never removes another row or accepts a late directory',async()=>{
  const ui=fixture();await signedIn(ui);
  const target={binding_id:'target-phone',device_name:'iPhone',trusted:true,allowed:false,online:false,remote_status:'disabled',safety_code:'12345678 9ABCDEF0'};
  const other={...target,binding_id:'other-phone',allowed:true,online:true,remote_status:'active',safety_code:'12345678 ABCDEF90'};
  ui.responses.devices={devices:[copy(target),other]};await ui.tick(2000);ui.calls.length=0;
  ui.openDevice(target.binding_id);
  const button=()=>ui.node('delete');
  let prompt;
  ui.language('zh');assert.equal(button().textContent,'删除');
  ui.context.window.confirm=message=>{prompt=message;return false;};
  await button().onclick();
  assert.match(prompt,/从本电脑删除 iPhone · 9ABCDEF0.*重新配对/);
  assert.deepEqual(ui.calls,[]);

  let read,complete;
  ui.setRequest(payload=>{
    if(payload.action==='devices')return new Promise(resolve=>read=resolve);
    if(payload.action==='delete-device')return new Promise(resolve=>complete=resolve);
    return ui.respond(payload);
  });
  const polling=ui.tick(2000);
  ui.context.window.confirm=()=>true;
  const deleting=button().onclick();
  ui.language('en');assert.equal(button().textContent,'Delete');assert.equal(button().disabled,true);
  assert.deepEqual(ui.calls,[{action:'devices'},{action:'delete-device',origin:account.origin,account_id:account.account_id,gateway_id:account.gateway_id,binding_id:target.binding_id}]);
  complete({deleted_binding_id:target.binding_id});await deleting;
  read({devices:[target,other]});await polling;
  assert.equal(ui.device().open,false);
  assert.equal(ui.node('devices').querySelector('[data-cloud-device="target-phone"]'),null);
  assert.ok(ui.root().querySelector('[data-cloud-allow="other-phone"]').checked);
  assert.equal(ui.node('result').textContent,'Cloud device deleted.');
});

test('an unconfirmed deletion keeps the row and does not retry on refresh or language change',async()=>{
  const ui=fixture();await signedIn(ui);ui.language('en');
  const phone={binding_id:'target-phone',device_name:'iPhone',trusted:true,allowed:true,remote_status:'active'};
  ui.responses.devices={devices:[phone]};await ui.tick(2000);
  ui.openDevice(phone.binding_id);
  ui.context.window.confirm=()=>true;
  ui.responses['delete-device']={deleted_binding_id:'someone-else'};
  await ui.node('delete').onclick();
  assert.equal(ui.node('result').textContent,'Could not confirm device deletion. Check the device list before trying again.');
  ui.language('zh');await ui.tick(2000);
  assert.match(ui.node('result').textContent,/无法确认设备是否已删除/);
  assert.equal(ui.device().open,true);
  assert.equal(ui.calls.filter(call=>call.action==='delete-device').length,1);
});

test('a late deletion result cannot change a different account directory',async()=>{
  const ui=fixture();await signedIn(ui);ui.language('en');
  const phone={binding_id:'target-phone',device_name:'First phone',trusted:true,allowed:true,remote_status:'active'};
  ui.responses.devices={devices:[phone]};await ui.tick(2000);
  ui.openDevice(phone.binding_id);
  let complete;
  ui.context.window.confirm=()=>true;
  ui.setRequest(payload=>payload.action==='delete-device'?new Promise(resolve=>complete=resolve):ui.respond(payload));
  const deleting=ui.node('delete').onclick();
  ui.update({...account,account_id:'other-account'});
  complete({deleted_binding_id:phone.binding_id});await deleting;
  assert.equal(ui.node('result').textContent,'');
  assert.equal(ui.device().open,false);
  assert.equal(ui.node('devices').querySelector('[data-cloud-device]'),null);
});

test('a discovered phone without encrypted proof cannot be enabled or deleted',async()=>{
  const ui=fixture();await signedIn(ui);
  ui.responses.devices={devices:[{binding_id:'unverified',device_name:'Unknown phone',proof_verified:false,mobile_public_key:'unknown',allowed:false,remote_status:'pending'}]};
  await ui.tick(2000);
  assert.equal(ui.node('devices').querySelector('[data-cloud-device]'),null);
  assert.equal(ui.context.document.querySelector('#cloud-pairing-dialog'),null);
  assert.equal(ui.node('devices').querySelector('button'),null);
  assert.equal(ui.calls.some(call=>['approve','reject','access','delete-device'].includes(call.action)),false);
});

test('a late directory response cannot undo a confirmed permission change',async()=>{
  const ui=fixture();await signedIn(ui);
  const candidate={binding_id:'late-request',device_name:'Test phone',trusted:true,allowed:false,remote_status:'disabled',remote_revision:0,generation:0};
  ui.responses.devices={devices:[copy(candidate)]};await ui.tick(2000);let finish,first=true;
  ui.setRequest(payload=>payload.action==='devices'&&first?(first=false,new Promise(resolve=>finish=resolve)):ui.respond(payload));
  const pending=ui.tick(2000);
  const toggle=ui.node('allow');toggle.checked=true;await toggle.onchange();await ui.flush();
  finish({devices:[candidate]});await pending;
  assert.equal(toggle.checked,true);
});

test('a trusted phone can be disabled while offline and remote uncertainty stays explicit',async()=>{
  const ui=fixture();
  ui.responses.devices={devices:[{binding_id:'offline-phone',device_name:'Offline phone',trusted:true,allowed:true,remote_status:'active',remote_revision:7,generation:1,safety_code:'verified'}]};
  await signedIn(ui,{...account,runtime:{state:'unavailable'}});await ui.tick(2000);
  const toggle=ui.node('allow');assert.equal(toggle.disabled,false);assert.equal(toggle.checked,true);
  ui.responses.access={allowed:false,remote_access_confirmed:false,access_error:'network_or_certificate_error'};
  toggle.checked=false;await toggle.onchange();await ui.flush();ui.language('en');
  assert.equal(toggle.checked,false);
  assert.match(ui.node('devices').textContent,/Offline phone/);
  assert.equal(ui.node('result').textContent,'Connection is blocked locally. The cloud permission change could not be confirmed; refresh before trying again.');
  assert.equal(ui.calls.filter(call=>call.action==='access').length,1);
});

test('a replaced device row cannot change permission after switching cloud accounts',async()=>{
  const ui=fixture();await signedIn(ui);
  const phone={binding_id:'same-id',device_name:'Phone',trusted:true,allowed:false,remote_status:'disabled',remote_revision:3};
  ui.responses.devices={devices:[phone]};await ui.tick(2000);
  const old=ui.node('allow');
  ui.update({...account,account_id:'new-account'});
  ui.responses.devices={devices:[{...phone,remote_revision:4}]};await ui.tick(2000);
  assert.notEqual(ui.node('allow'),old);ui.calls.length=0;
  old.checked=true;await old.onchange();
  assert.deepEqual(ui.calls,[]);
});
