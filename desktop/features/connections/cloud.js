'use strict';

(() => {
  const officialOrigin='https://bridge.apijr.xyz';
  const readOnlyProfiles=window.bridgeDesktop.cloudProfilesReadOnly===true;
  let loginProfile=null;
  const api=window.bridgeDesktop,t=BridgeI18n.t,root=document.createElement('section'),dialog=document.createElement('dialog'),sponsorDialog=document.createElement('dialog');
  const renewalDialog=document.createElement('dialog'),deviceDialog=document.createElement('dialog'),webQRDialog=document.createElement('dialog'),accountDialog=document.createElement('dialog');
  root.id='cloud-account';root.className='network-section';root.setAttribute('aria-labelledby','cloud-connections-title');
  root.innerHTML=`<div class="section-head"><div class="cloud-heading"><svg class="network-heading-art" aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6.5 19h11a4.5 4.5 0 0 0 .9-8.9A6 6 0 0 0 6.8 8.3 4 4 0 0 0 6.5 19Z"/></svg><div class="cloud-heading-copy"><h2 id="cloud-connections-title"><span data-i18n="Cloud Relay">Cloud Relay</span></h2><span class="cloud-region-note" data-i18n="Best for direct access in China">Best for direct access in China</span></div></div>
    <button type="button" class="gateway-button compact primary" data-cloud-open-login data-i18n="Sign In to Cloud">Sign In to Cloud</button><button type="button" class="gateway-button compact" data-cloud-logout data-cloud-action="logout" data-i18n="Log Out" hidden>Log Out</button></div>
    <div class="network-group" data-cloud-profiles hidden></div>
    <div class="network-group" data-cloud-account-details>
    <div class="gateway-setting-row network-row cloud-overview"><div class="connection-title">
    <h3 data-cloud-entitlement role="status" hidden></h3><p class="connection-summary" data-cloud-state role="status"></p>
    <div data-cloud-web-address-panel hidden><div class="network-address-line" data-cloud-web-address-field hidden>
    <button type="button" class="connection-address cloud-address-link" data-cloud-web-address></button><span class="network-address-actions">
    <button type="button" class="network-address-action" data-cloud-copy-web aria-label="Copy address" data-i18n-title="Copy address" data-i18n-aria-label="Copy address"><span class="network-icon network-copy-icon" aria-hidden="true"></span></button>
    <button type="button" class="network-address-action" data-cloud-open-web-qr aria-haspopup="dialog" aria-controls="cloud-web-qr-dialog" data-i18n-title="Web cloud QR code" data-i18n-aria-label="Web cloud QR code"><span class="network-icon network-qr-icon" aria-hidden="true"></span></button></span></div>
    <p class="connection-summary" data-cloud-web-address-status role="status" hidden></p><button type="button" class="network-status-action" data-cloud-web-address-refresh hidden data-i18n="Refresh address">Refresh address</button></div>
    <p class="connection-summary" id="cloud-web-state" data-cloud-web-state role="status" hidden></p>
    <button type="button" class="network-status-action" data-cloud-web-disable hidden data-i18n="Retry saving web access as disabled">Retry saving web access as disabled</button></div>
    <button type="button" class="gateway-button compact" data-cloud-open-renewal aria-controls="cloud-renewal" aria-haspopup="dialog" data-i18n="Renew" hidden>Renew</button>
    <input class="gateway-switch network-toggle" type="checkbox" role="switch" data-cloud-web-allow aria-describedby="cloud-web-state" data-i18n-title="Allow web access to this computer" data-i18n-aria-label="Allow web access to this computer" hidden></div>
    <div class="cloud-credential-migration" data-cloud-credential-migration hidden><p class="hint" data-i18n="Keep your cloud account and paired phones. macOS may ask for Keychain access once during migration; later app updates will use the saved login without asking again.">Keep your cloud account and paired phones. macOS may ask for Keychain access once during migration; later app updates will use the saved login without asking again.</p><button type="button" class="gateway-button" data-cloud-action="migrate-credentials" data-i18n="Migrate cloud sign-in">Migrate cloud sign-in</button></div>
    <div data-cloud-devices></div><p data-cloud-directory-error class="hint cloud-result" role="status"></p></div>
    <p class="hint cloud-result" data-cloud-result role="status"></p>`;
  renewalDialog.id='cloud-renewal';renewalDialog.className='network-dialog cloud-settings-dialog';
  renewalDialog.setAttribute('aria-labelledby','cloud-renewal-title');
  renewalDialog.innerHTML=`<div class="section-head"><h2 id="cloud-renewal-title" data-i18n="Renew cloud service">Renew cloud service</h2><button type="button" data-cloud-close-renewal data-close="cloud-renewal" data-i18n="Close">Close</button></div>
    <div data-cloud-redeem hidden><label><span data-i18n="Service-days redemption code">Service-days redemption code</span><input data-cloud-code autocomplete="off" maxlength="128"></label><button type="button" data-cloud-action="redeem" data-i18n="Redeem">Redeem</button></div>
    <div data-cloud-sponsor hidden><button type="button" class="gateway-button compact" data-cloud-open-sponsor aria-haspopup="dialog" aria-controls="cloud-sponsor-dialog" data-i18n="Buy a 30-day Official Cloud activation code (Xianyu)">Buy a 30-day Official Cloud activation code (Xianyu)</button></div>
    <p class="hint cloud-result" data-cloud-renewal-result role="status"></p>`;
  deviceDialog.id='cloud-device-settings';deviceDialog.className='network-dialog cloud-settings-dialog';
  deviceDialog.setAttribute('aria-labelledby','cloud-device-title');
  deviceDialog.innerHTML=`<div class="section-head"><h2 id="cloud-device-title" data-cloud-device-title></h2><button type="button" data-cloud-close-device data-close="cloud-device-settings" data-i18n="Close">Close</button></div>
    <p class="hint" data-cloud-device-account hidden></p>
    <div class="cloud-device-identity">
      <div data-cloud-device-info hidden><strong data-cloud-device-model></strong><span class="hint" data-cloud-device-suffix></span></div>
      <span class="hint" data-cloud-device-state role="status"></span>
    </div>
    <div class="cloud-device-pairing" data-cloud-device-pairing hidden><p class="hint" data-cloud-device-replaces hidden></p><div class="qr-body"><img data-cloud-pairing-image width="176" height="176" hidden></div>
    <button type="button" data-cloud-copy-pairing data-i18n="Copy pairing code" hidden>Copy pairing code</button></div>
    <div data-cloud-device-editor hidden>
      <label for="cloud-device-alias" data-i18n="Local device name">Local device name</label>
      <div class="cloud-device-name"><input id="cloud-device-alias" type="text" data-cloud-device-alias autocomplete="off" maxlength="80">
        <button type="button" data-cloud-device-reset data-i18n="Restore name">Restore name</button></div>
    </div>
    <div class="actions" data-cloud-device-controls hidden>
      <button type="button" data-cloud-delete data-i18n="Unpair…">Unpair…</button>
      <button type="button" class="primary" data-cloud-device-done data-i18n="Done">Done</button>
    </div>
    <p class="hint cloud-result" data-cloud-device-result role="status"></p>`;
  dialog.id='cloud-login-dialog';dialog.className='cloud-login-dialog';
  dialog.setAttribute('aria-labelledby','cloud-login-title');dialog.setAttribute('aria-describedby','cloud-login-help');
  dialog.innerHTML=`<div class="cloud-login-head"><h2 id="cloud-login-title">Sign In to Cloud</h2><button type="button" data-cloud-close-login data-close="cloud-login-dialog" data-i18n="Close">Close</button></div>
    <p id="cloud-login-help" class="hint"></p>
    <form data-cloud-login-form>
      <label><span data-i18n="Cloud server">Cloud server</span><select data-cloud-server><option value="official" data-i18n="Official Cloud">Official Cloud</option><option value="custom" data-i18n="Custom Server">Custom Server</option></select></label>
      <div data-cloud-custom-origin hidden><label><span data-i18n="Exact HTTPS server origin">Exact HTTPS server origin</span><input data-cloud-origin type="url" placeholder="https://relay.example.com:8443" autocomplete="off" maxlength="2048" required></label>
      <button type="button" class="cloud-auth-link cloud-server-source" data-cloud-server-source data-i18n="Server source on GitHub ↗">Server source on GitHub ↗</button></div>
      <label><span data-cloud-login-label></span><input data-cloud-login autocomplete="username" maxlength="320" required></label>
      <label data-cloud-email-code-field hidden><span data-i18n="Email verification code">Email verification code</span><div class="cloud-email-code-row"><input data-cloud-email-code type="text" inputmode="numeric" autocomplete="one-time-code" pattern="[0-9]{6}" minlength="6" maxlength="6" required><button type="button" data-cloud-resend-code data-cloud-action="signup-code">Get code</button></div></label>
      <div data-cloud-password-field class="cloud-password-field"><div class="cloud-field-heading"><label for="cloud-login-password" data-cloud-password-label></label><button type="button" class="cloud-auth-link" data-cloud-view="forgot" data-cloud-forgot-link data-i18n="Forgot password?">Forgot password?</button></div><input id="cloud-login-password" data-cloud-password type="password" autocomplete="current-password" maxlength="1024" required></div>
      <p data-cloud-password-help class="hint cloud-password-help" data-i18n="Use at least 12 characters for your new password." hidden>Use at least 12 characters for your new password.</p>
      <label data-cloud-confirm-field hidden><span data-i18n="Confirm password">Confirm password</span><input data-cloud-password-confirm type="password" autocomplete="new-password" maxlength="1024" required></label>
      <p data-cloud-login-result class="cloud-login-result" role="status" aria-live="polite"></p>
      <button type="submit" data-cloud-action="login" data-cloud-auth-submit class="primary cloud-login-submit">Log In</button>
      <p class="cloud-auth-switch" data-cloud-signup-link><span data-i18n="Don't have an account?">Don't have an account?</span> <button type="button" class="cloud-auth-link" data-cloud-view="register" data-i18n="Create an account">Create an account</button></p>
      <p class="cloud-auth-switch" data-cloud-back-link hidden><span data-i18n="Already have an account?">Already have an account?</span> <button type="button" class="cloud-auth-link" data-cloud-view="login" data-i18n="Back to sign in">Back to sign in</button></p>
      <p class="cloud-auth-switch" data-cloud-email-back hidden><button type="button" class="cloud-auth-link" data-cloud-restart-registration data-i18n="Use a different email">Use a different email</button></p>
    </form>
    <p class="cloud-auth-security hint" data-i18n="Signing in does not authorize a phone. Pairing still requires approval on this desktop.">Signing in does not authorize a phone. Pairing still requires approval on this desktop.</p>`;
  document.querySelector('[data-panel="network"]').prepend(root);
  // Keep the login form outside the desktop settings form.
  document.body.append(dialog);
  document.body.append(renewalDialog,deviceDialog);
  accountDialog.id='cloud-profile-settings';accountDialog.className='network-dialog cloud-settings-dialog';
  accountDialog.setAttribute('aria-labelledby','cloud-profile-title');
  accountDialog.innerHTML=`<div class="section-head"><h2 id="cloud-profile-title" data-cloud-profile-title></h2><button type="button" data-cloud-close-profile data-close="cloud-profile-settings" data-i18n="Close">Close</button></div>
    <p class="hint" data-cloud-profile-origin></p><div data-cloud-profile-content></div>
    <p class="hint cloud-result" data-cloud-profile-result role="status"></p><div class="actions" data-cloud-profile-actions>
    <button type="button" data-cloud-profile-reauth data-i18n="Sign in again" hidden>Sign in again</button>
    <button type="button" data-cloud-refresh-entitlement data-i18n="Refresh expiry" hidden>Refresh expiry</button></div>`;
  document.body.append(accountDialog);
  sponsorDialog.id='cloud-sponsor-dialog';sponsorDialog.className='cloud-login-dialog cloud-sponsor-dialog';
  sponsorDialog.setAttribute('aria-labelledby','cloud-sponsor-dialog-title');sponsorDialog.setAttribute('aria-describedby','cloud-sponsor-dialog-help');
  sponsorDialog.innerHTML=`<div class="cloud-login-head"><h2 id="cloud-sponsor-dialog-title" data-i18n="Scan with phone">Scan with phone</h2><button type="button" data-cloud-close-sponsor data-close="cloud-sponsor-dialog" data-i18n="Close">Close</button></div>
    <p class="hint" id="cloud-sponsor-dialog-help" data-i18n="Scan with your phone to open the Xianyu purchase page.">Scan with your phone to open the Xianyu purchase page.</p>
    <p data-cloud-sponsor-qr-status role="status" aria-live="polite"></p><img data-cloud-sponsor-qr-image width="320" height="320" alt="Xianyu purchase QR code" hidden>`;
  document.body.append(sponsorDialog);
  webQRDialog.id='cloud-web-qr-dialog';webQRDialog.className='network-dialog cloud-web-qr-dialog';
  webQRDialog.setAttribute('aria-labelledby','cloud-web-qr-title');webQRDialog.setAttribute('aria-describedby','cloud-web-qr-address');
  webQRDialog.innerHTML=`<div class="section-head"><h2 id="cloud-web-qr-title" data-i18n="Web cloud QR code">Web cloud QR code</h2><button type="button" data-cloud-close-web-qr data-close="cloud-web-qr-dialog" data-i18n="Close">Close</button></div>
    <p id="cloud-web-qr-address" class="connection-summary" data-cloud-web-qr-address></p>
    <div class="qr-body"><img data-cloud-web-qr-image width="320" height="320" alt="" hidden></div>
    <p class="hint" data-cloud-web-qr-error role="status" data-i18n="Could not generate the QR code." hidden>Could not generate the QR code.</p>`;
  document.body.append(webQRDialog);
  const surfaces=[root,dialog,renewalDialog,deviceDialog,sponsorDialog,webQRDialog,accountDialog];
  const overviewAddresses=document.querySelector('#cloud-addresses');
  const overviewPanel=overviewAddresses?.closest('[data-panel]');
  const all=selector=>surfaces.flatMap(node=>Array.from(node.querySelectorAll(selector)));
  const $=key=>{
    const selector='[data-cloud-'+key+']';
    for(const surface of surfaces){const node=surface.querySelector(selector);if(node)return node;}
  };
  const runtimeMessages={stopped:'Cloud service stopped',disabled:'Cloud connection off on this computer',connecting:'Cloud service connecting',connected:'Cloud service connected',unavailable:'Cloud service unavailable',automatic:'Cloud service enabled automatically. Start the gateway to connect.'};
  const errors={
    invalid_local_configuration:'Local cloud configuration is invalid.',
    profile_required:'Choose a cloud account first.',
    profile_not_found:'This cloud account is no longer available. Refresh the list.',
    connection_disabled:'Cloud connection off on this computer',
    login_required:'Sign in to the cloud account first.',
    native_vault_unavailable:'The system credential vault is unavailable. Check desktop access permissions.',
    local_vault_unavailable:'Saved cloud credentials are unavailable. Check this gateway profile and its file permissions.',
    credential_migration_required:'Migrate the saved cloud sign-in to continue.',
    credential_scope_mismatch:'Stored credentials belong to a different server or account. Sign in again.',
    response_too_large:'The cloud response exceeds the size limit.',
    redirect_forbidden:'The cloud server redirected the request. Use its exact HTTPS origin.',
    network_or_certificate_error:'Cannot connect to the cloud server. Check the network and HTTPS certificate.',
    device_identity_mismatch:'The registered gateway identity does not match this desktop.',
    invalid_device_alias:'Enter a device name with up to 80 printable characters.',
    device_alias_unavailable:'Could not save the local device name.',
    gateway_not_connected:'The cloud gateway is not connected. Keep the gateway running and wait for automatic connection.',
    device_proof_unavailable:'The encrypted device proof is unavailable or its identity changed. Refresh the device list and verify the safety code.',
    device_proof_capacity_reached:'The local device verification limit has been reached. This device cannot be added.',
    automatic_discovery_unsupported:'Update the server, desktop and phone together to use automatic device discovery.',
    invalid_device_directory:'The cloud device directory could not be verified.',
    device_access_unavailable:'This device is permanently revoked or unavailable. Its identity is not restored automatically.',
    device_delete_unconfirmed:'Could not confirm device deletion. Check the device list before trying again.',
    device_access_unconfirmed:'Connection is blocked locally. The cloud permission change could not be confirmed; refresh before trying again.',
    device_access_superseded:'This permission change was superseded. Connection remains blocked locally.',
    device_access_storage_error:'Connection is blocked for this gateway run, but its disabled state could not be saved. Fix storage permissions before restarting.',
    web_access_storage_error:'Web access is blocked for this gateway run, but its permission could not be saved. Fix storage permissions before restarting.',
    web_access_conflict:'Web access changed. Refresh its status before trying again.',
    web_access_unavailable:'Web access status is unavailable. Restart the updated gateway and refresh.',
    connection_failed:'Cloud connection failed. Check the server and network.',
    protocol_upgrade_required:'Update the server, desktop and phone together to use automatic device discovery.',
    capacity:'Too many attempts. Wait before trying again.',
    gateway_already_connected:'The cloud gateway is not connected. Keep the gateway running and wait for automatic connection.',
    cloud_dependencies_missing:'Cloud service dependencies are missing. Complete the gateway runtime setup.',
    invalid_credentials:'Incorrect credentials or account unavailable. Hosted accounts must verify their email first.',
    authentication_required:'Your cloud session has expired. Sign in again.',
    entitlement_required:'Cloud service is inactive or expired. Redeem service days; direct connections are unchanged.',
    rate_limited:'Too many attempts. Wait before trying again.',
    registration_disabled:'Public registration is disabled. Ask the server administrator to create an account.',
    redemption_disabled:'Service-day redemption is not available in self-host mode.',
    invalid_redemption:'The redemption code is invalid or no longer available.',
    redemption_batch_already_used:'This account has already redeemed a code from this batch. Use a different batch.',
    invalid_password:'Use a password containing 12 to 256 bytes.',
    invalid_email:'Enter a valid email address.',
    invalid_email_token:'This password reset link is invalid, expired or already used. Request a new link.',
    access_denied:'Access to the cloud service is denied.',
    https_required:'This cloud server accepts HTTPS connections only.',
    state_conflict:'The cloud record has changed or the username is in use. Refresh the status.',
    not_found:'The cloud record was not found.',
    unavailable:'The cloud service is temporarily unavailable.',
    server_error:'The cloud server returned an error. Check the server logs.',
    email_code_unsupported:'This server does not support email verification codes yet. Update the server before registering.',
    invalid_verification_code:'The verification code is incorrect, expired or exhausted. Request a new code.',
    email_first_registration_unsupported:'This server does not support email-first registration yet. Update the server before registering.',
    invalid_registration_token:'Email verification has expired or already been used. Verify your email again.',
    invalid_entitlement_response:'Cloud service status could not be verified.',
    service_status_unavailable:'Cloud service status could not be verified.',
    redemption_result_unconfirmed:'The redemption result could not be confirmed. Check your service expiry before submitting again.',
    web_address_unavailable:'The web cloud address is no longer available.'
  };
  const validationMessages={
    'An exact HTTPS origin is required':'Enter the exact HTTPS server origin without a path, query or fragment.',
    'an exact HTTPS origin is required':'Enter the exact HTTPS server origin without a path, query or fragment.',
    'an exact HTTPS origin without a path is required':'Enter the exact HTTPS server origin without a path, query or fragment.',
    'non-canonical server host':'Use the canonical server origin; do not add a trailing slash or default HTTPS port.',
    'non-canonical server origin':'Use the canonical server origin; do not add a trailing slash or default HTTPS port.',
    'Invalid cloud operation':'Invalid cloud operation.',
    'Invalid cloud profile':'Choose a cloud account first.',
    'invalid cloud profile':'Choose a cloud account first.',
    'invalid cloud operation':'Invalid cloud operation.',
    'unsupported cloud operation':'Invalid cloud operation.',
    'Invalid cloud switch':'Invalid cloud switch.',
    'invalid cloud switch':'Invalid cloud switch.',
    'Invalid cloud access revision':'Invalid cloud access revision',
    'invalid cloud access revision':'Invalid cloud access revision',
    'Invalid cloud binding':'Invalid cloud phone binding.',
    'invalid cloud login':'Enter a valid cloud account login.',
    'Enter the six-digit email verification code.':'Enter the six-digit email verification code.',
    'invalid redemption code':'Enter a valid service-days redemption code.',
    'local desktop approval required':'Approve the phone locally on the desktop first.',
    'unapproved mobile identity':'This phone identity is not approved locally.',
    'preview key replacement requires re-pairing':'The phone keys changed. Pair and approve the identity again.'
  };
  const fieldLabels={origin:'Exact HTTPS server origin',login:'Email / selfhost username',password:'Password',name:'Gateway name',code:'Service-days redemption code',binding_id:'Phone binding ID',verification_code:'Email verification code',registration_token:'Email verification',safety_code:'Pairing safety code'};
  const authTitles={login:'Sign In to Cloud',register:'Create a cloud account',forgot:'Reset your password',password:'Set your password'};
  const authHelp={login:'Sign in with your account to continue using cloud services.',register:'Enter your email address, get a code, then verify it before setting a password.',forgot:'Enter your email address to request a password reset link.',password:'Email verified. Set a password to finish creating your account.'};
  const authSubmits={login:'Log In',register:'Verify your email',forgot:'Send reset link',password:'Complete registration'};
  const completionMessages={'signup-code':'If this email can be registered, a six-digit code will be sent. It expires after 10 minutes.',forgot:'If this account exists, a password reset link will be sent to its verified email address.'};
  const serviceMessages={
    login:'Cloud sign-in completed. Phones on this account appear automatically; allow connections on this desktop.',
    loginRefreshFailed:'Cloud sign-in completed, but service status could not be verified.',
    loginUnconfirmed:'The cloud sign-in result could not be confirmed. Refresh status before trying again.',
    logout:'Signed out of the cloud account.',
    logoutRemoteUnconfirmed:'Signed out locally. Cloud session revocation could not be confirmed; direct connections are unchanged.',
    logoutCredentialsUncleared:'Signed out locally, but saved cloud credentials could not be cleared. Check the system credential vault.',
    'migrate-credentials':'Cloud sign-in migrated. Paired phones are unchanged.',
    redeem:'Service days redeemed. Service status refreshed.',
    redeemRefreshFailed:'Service days redeemed, but service status could not be verified. Do not redeem again.',
    sponsorQrFailed:'Could not load the QR code. Close it and try again.',
    sponsorQrLoading:'Loading QR code...'
  };
  const webAddressMessages={loading:'Loading web cloud address...',unavailable:'This server has not provided a web cloud address.',failed:'Could not load the web cloud address.'};
  const codeRetries=new Map(),deviceRows=new Map();
  let state={},busy=false,authView='login',registrationProof=null,originEdited=false,draftOrigin=officialOrigin,devices=[],directoryDirty=true,directoryReading=false,authTimer,entitlement=null,resultMessage='',resultIsError=false,directoryError='';
  let directoryRevision=0,directoryOrder=[],selectedDevice=null,resultTarget='';
  let sponsorQrBusy=false,sponsorQrImage='',sponsorQrError=false;
  let webAddress={scope:'',origin:'',status:'loading'},webAddressRequest=0,openingWeb=false,webQRSelection;
  let profiles=null,selectedProfile='',profileDirectory='',profilesGeneration=-1;
  let entitlementRead=null,entitlementFailed=false;
  let statusScope,statusPanel,statusRead,statusError='';
  async function refreshStatus(gateway,pairing=false){
    const {dataDir,runtime}=gateway;
    const scope=JSON.stringify([dataDir,runtime.running,runtime.instanceId]);
    if(scope!==statusScope){
      statusScope=scope;
      statusPanel=null;
      statusRead=null;
      if(statusError&&resultIsError&&resultMessage===statusError)setResult('');
      statusError='';
      update(profiles===null?{configured:false}:{profiles:[]},dataDir);
      root.inert=true;
    }
    const visible=document.hidden?null:!root.closest('[hidden]')?root:overviewPanel?.hidden===false?overviewPanel:null;
    if(visible===statusPanel&&!pairing)return;
    statusPanel=visible;
    if(!visible&&!pairing)return;
    if(statusRead){statusRead.again=true;statusRead.pairing||=pairing;return;}
    const read=statusRead={again:false,refreshed:new Set()};
    try{
      const value=await api.cloudStatus(dataDir);
      if(statusRead===read){
        if(statusError&&resultIsError&&resultMessage===statusError)setResult('');
        statusError='';
        update(value,dataDir,{aggregate:true,refreshed:read.refreshed});
      }
    }catch(error){
      if(statusRead===read){
        statusError=error.message;
        setResult(statusError,true);
        renderOverviewAddresses([]);
      }
    }finally{
      if(statusRead===read){
        statusRead=null;
        root.inert=false;
        if(read.again&&(statusPanel||read.pairing)){
          statusPanel=null;
          void refreshStatus(gateway,read.pairing);
        }
      }
    }
  }
  const profileRows=new Map(),profilePending=new Set(),profileErrors=new Map(),profileWebEntries=new Map(),overviewAddressRows=new Map();
  const pairingSince=window.performance?.timeOrigin||Date.now(),shownPairings=new Map();
  let pairingRead=false,pairingAgain=false,pairingExpiry;
  function cloudRequest(payload){
    if(api.cloudGenerationBound===true&&payload.profile_id&&payload.connection_generation===undefined){
      const profile=profiles?.find(item=>item.profile_id===payload.profile_id)||(state.profile_id===payload.profile_id?state:null);
      if(profile)payload={...payload,connection_generation:profile.connection_generation};
    }
    return api.cloud({...payload,...(profileDirectory?{dataDir:profileDirectory}:{})});
  }
  function accountScope(value=state){return value.configured?[profileDirectory,value.origin,value.account_id,value.gateway_id,value.connection_generation||0].join('\0'):'';}
  function scopedPayload(action,extra={},value=state){return {action,...(value.profile_id?{profile_id:value.profile_id,
    ...(api.cloudGenerationBound===true?{connection_generation:value.connection_generation}:{})}:{}),...extra};}
  function selectedOrigin(){return $('server').value==='official'?officialOrigin:$('origin').value.trim();}
  function authAction(){return authView==='register'?'signup-verify':authView==='password'?'register':authView;}
  function emailCodeScope(){return selectedOrigin()+'\0'+$('login').value.trim().toLowerCase();}
  function canRegister(){return registrationProof&&registrationProof.scope===emailCodeScope()&&registrationProof.deadline>Date.now();}
  function clearRegistration(){registrationProof=null;$('password').value='';$('password-confirm').value='';$('email-code').value='';}
  function format(source,values){return t(source).replace(/\{(\w+)\}/g,(match,key)=>Object.hasOwn(values,key)?String(values[key]):match);}
  function codeText(code){return Object.hasOwn(errors,code)?t(errors[code])+' ('+code+')':code;}
  function errorText(value){
    const source=String(value||'').replace(/^Error invoking remote method '[^']+': (?:Error: )?/,'');
    const cloud=/^Cloud service: (.+)$/.exec(source),field=/^Invalid cloud field: (\w+)$/.exec(source);
    if(cloud)return format('Cloud service: {message}',{message:codeText(cloud[1])});
    if(field)return format('Invalid cloud field: {field}',{field:t(Object.hasOwn(fieldLabels,field[1])?fieldLabels[field[1]]:field[1])})+' ('+field[1]+')';
    return t(Object.hasOwn(validationMessages,source)?validationMessages[source]:source);
  }
  function renderResult(){
    const text=resultIsError?errorText(resultMessage):t(resultMessage);
    for(const key of ['result','profile-result','login-result','renewal-result','device-result']){
      const node=$(key),message=key==='result'||key===resultTarget||key==='profile-result'&&accountDialog.open?text:'';
      if(node.textContent!==message)node.textContent=message;
      node.classList.toggle('is-error',resultIsError);
    }
  }
  function setResult(message,error=false){
    resultMessage=message;resultIsError=error;
    resultTarget=renewalDialog.open?'renewal-result':deviceDialog.open?'device-result':'login-result';
    renderResult();
  }
  function resetDirectory(){directoryDirty=true;directoryRevision++;devices=[];directoryError='';deviceRows.clear();}
  function focusAvailable(node){if(node&&!node.hidden&&!node.disabled)node.focus();}
  function focusCloudAction(){
    if(profiles&&!accountDialog.open){focusAvailable(profileRows.get(selectedProfile)?.gear||$('open-login'));return;}
    focusAvailable([$('open-renewal'),$('web-allow'),$('open-login'),$('logout')].find(node=>!node.hidden&&!node.disabled));
  }
  function closeCloudSettings(){
    if(sponsorDialog.open)sponsorDialog.close();
    if(renewalDialog.open)renewalDialog.close();
    if(deviceDialog.open)deviceDialog.close();
    if(webQRDialog.open)webQRDialog.close();
    selectedDevice=null;
    clearDeviceDetails();
  }
  function completeLogout(value){
    let next=value;
    if(profiles){
      const profile=value.profile_id||selectedProfile;
      profiles=profiles.filter(item=>item.profile_id!==profile);selectedProfile='';
      closeCloudSettings();accountDialog.close();
      next={configured:false,enabled:false,runtime:{state:'stopped'},profiles_generation:value.profiles_generation};
    }
    resetDirectory();clearRegistration();authView='login';$('code').value='';update(next);
    const uncleared=!!value.credential_clear_error,unconfirmed=value.remote_logout_confirmed!==true;
    setResult(uncleared?serviceMessages.logoutCredentialsUncleared:unconfirmed?serviceMessages.logoutRemoteUnconfirmed:serviceMessages.logout,uncleared||unconfirmed);
  }
  function update(value,directory=profileDirectory,{aggregate=false,refreshed}={}){
    if(!value)return;
    const profileDirectoryChanged=directory!==profileDirectory;
    if(profileDirectoryChanged){
      profileDirectory=directory;profilesGeneration=-1;selectedProfile='';
      profileErrors.clear();profileWebEntries.clear();
      resetDirectory();closeCloudSettings();accountDialog.close();
    }
    if(aggregate&&!Array.isArray(value.profiles)&&profiles!==null){
      profiles=null;profilesGeneration=-1;selectedProfile='';
      profileRows.clear();profileErrors.clear();profileWebEntries.clear();
      closeCloudSettings();accountDialog.close();
      root.querySelector('.section-head').append($('logout'));
      $('result').before($('account-details'));
    }
    const generation=value.profiles_generation;
    if(Number.isSafeInteger(generation)&&generation>=0){
      if(Array.isArray(value.profiles)&&generation<profilesGeneration)return;
      profilesGeneration=Math.max(profilesGeneration,generation);
    }
    const previous=profileDirectoryChanged?[]:profiles||[state];
    const mergeProfileState=profile=>{
      const prior=previous.find(item=>profile.configured&&item.profile_id===profile.profile_id&&accountScope(item)===accountScope(profile));
      // Registry generations do not change when an administrator adds or revokes service days.
      const priorTime=Date.parse(prior?.entitlement?.server_time),incomingTime=Date.parse(profile.entitlement?.server_time);
      const olderRead=refreshed?.has(profile.profile_id);
      if(Number.isFinite(priorTime)&&(priorTime>incomingTime||
          !Number.isFinite(incomingTime)&&(olderRead||!profile.entitlement_error&&profile.profile_id))){
        profile={...profile,entitlement:prior.entitlement,entitlement_error:prior.entitlement_error};
      }
      const saved=prior?.web_access,incoming=profile.web_access;
      if(saved&&!saved.error&&incoming&&!incoming.error&&Number.isSafeInteger(saved.revision)
        &&Number.isSafeInteger(incoming.revision)&&saved.revision>incoming.revision)return {...profile,web_access:saved};
      return profile;
    };
    if(Array.isArray(value.profiles)){
      if(profiles===null){
        $('profile-content').append($('account-details'));
        $('profile-actions').append($('logout'));
      }
      profiles=value.profiles.map(mergeProfileState);
      value=profiles.find(item=>item.profile_id===selectedProfile)||{configured:false,runtime:{state:'stopped'}};
      if(selectedProfile&&!value.configured){selectedProfile='';closeCloudSettings();accountDialog.close();}
    }else if(profiles&&value.profile_id){
      value=mergeProfileState(value);
      const index=profiles.findIndex(item=>item.profile_id===value.profile_id);
      if(value.configured){
        if(index<0)profiles.push(value);else profiles[index]=value;
      }else if(index>=0)profiles.splice(index,1);
      if(value.profile_id!==selectedProfile){renderProfiles();refreshProfileAddresses();return;}
    }else value=mergeProfileState(value);
    const connected=value.runtime?.state==='connected'&&state.runtime?.state!=='connected';
    if(accountScope()!==accountScope(value)){
      entitlementRead=null;entitlementFailed=false;entitlement=null;
      $('code').value='';setResult('');resetDirectory();closeCloudSettings();
    }
    if(Object.hasOwn(value,'entitlement'))entitlement=value.entitlement;
    state=value;
    // A saved custom origin takes precedence until the user edits the address.
    if(!originEdited){const custom=value.origin&&value.origin!==officialOrigin;$('server').value=custom?'custom':'official';$('origin').value=custom?value.origin:'';draftOrigin=selectedOrigin();}
    if(!dialog.open){
      if(!$('login').value)$('login').value=value.login||'';
    }
    render();
    refreshWebAddress();
    refreshProfileAddresses();
    if(directoryDirty||connected)void directoryChanged();
    void presentPairing();
  }
  function profileRuntime(value){
    if(value.credentials_migration_required)return t('Cloud sign-in migration needed');
    if(!value.enabled)return t(runtimeMessages.disabled);
    if(readOnlyProfiles)return t('Cloud connection managed by the gateway');
    const runtime=value.runtime||{};
    return t(runtimeMessages[runtime.state]||runtimeMessages.stopped)+(runtime.code?' · '+codeText(runtime.code):'');
  }
  const needsLogin=profile=>profile.login_required===true||profile.enabled&&['login_required','authentication_required','access_denied'].includes(profile.runtime?.code);
  function createProfileRow(profile){
    const id=profile.profile_id,row=document.createElement('div');
    row.className='gateway-setting-row network-row cloud-profile-row';row.setAttribute('data-cloud-profile',id);
    const title=document.createElement('div'),heading=document.createElement('h3'),origin=document.createElement('p'),status=document.createElement('p');
    title.className='connection-title';origin.className=status.className='connection-summary';
    status.setAttribute('role','status');title.append(heading,origin,status);
    const reauth=document.createElement('button');
    reauth.type='button';reauth.className='network-status-action';reauth.dataset.cloudReauth=id;
    reauth.onclick=()=>openLogin(profiles?.find(item=>item.profile_id===id));
    title.append(reauth);
    const gear=document.createElement('button');gear.type='button';gear.className='network-gear';
    gear.setAttribute('data-cloud-profile-settings',id);gear.setAttribute('aria-haspopup','dialog');gear.setAttribute('aria-controls',accountDialog.id);
    gear.innerHTML='<span class="network-icon network-settings-icon" aria-hidden="true"></span>';
    const toggle=document.createElement('input');toggle.type='checkbox';toggle.className='gateway-switch network-toggle';
    toggle.setAttribute('role','switch');toggle.setAttribute('data-cloud-profile-enabled',id);
    gear.onclick=()=>{
      const current=profiles?.find(item=>item.profile_id===id);
      if(!current||busy||profilePending.has(id))return;
      selectedProfile=id;update(current);accountDialog.showModal();$('close-profile').focus();
      void refreshEntitlement();
      return directoryChanged();
    };
    toggle.onchange=()=>setProfileEnabled(id,toggle.checked);
    row.append(title,gear,toggle);return {row,heading,origin,status,reauth,gear,toggle};
  }
  function renderProfiles(){
    $('profiles').hidden=profiles===null;
    if(profiles===null)return;
    const ids=new Set(profiles.map(item=>item.profile_id));
    for(const id of profileRows.keys())if(!ids.has(id)){profileRows.delete(id);profileErrors.delete(id);}
    const rows=profiles.map(profile=>{
      const id=profile.profile_id,entry=profileRows.get(id)||createProfileRow(profile);
      profileRows.set(id,entry);
      entry.heading.textContent=profile.login||profile.account_id;entry.origin.textContent=profile.origin;
      entry.status.textContent=profileErrors.get(id)||profileRuntime(profile);
      entry.status.classList.toggle('is-error',profileErrors.has(id));
      entry.reauth.hidden=!needsLogin(profile);
      entry.reauth.disabled=busy||profilePending.has(id);entry.reauth.textContent=t('Sign in again');
      entry.gear.disabled=busy||profilePending.has(id);
      entry.gear.title=t('Settings');entry.gear.setAttribute('aria-label',(profile.login||profile.origin)+' · '+t('Settings'));
      entry.toggle.checked=profile.enabled===true;entry.toggle.disabled=readOnlyProfiles||busy||profilePending.has(id);
      entry.toggle.setAttribute('aria-label',format('Enable cloud connection for {name}',{name:profile.login||profile.origin}));
      return entry.row;
    });
    const container=$('profiles');
    if(!rows.length){
      if(!container.querySelector('[data-cloud-empty]')){
        const empty=document.createElement('p');empty.className='hint cloud-empty';empty.setAttribute('data-cloud-empty','');
        container.replaceChildren(empty);
      }
      container.querySelector('[data-cloud-empty]').textContent=t(readOnlyProfiles?'No saved cloud accounts':'Add an account to connect through a cloud service.');
    }else if(rows.length!==container.children.length||rows.some((row,index)=>row!==container.children[index]))container.replaceChildren(...rows);
    $('profile-title').textContent=state.login||state.account_id||t('Cloud Relay');
    $('profile-origin').textContent=state.origin||'';
  }
  async function setProfileEnabled(id,enabled){
    const current=profiles?.find(item=>item.profile_id===id);
    if(!current||busy||profilePending.has(id)||current.enabled===enabled){renderProfiles();return;}
    const expected=accountScope(current);
    profilePending.add(id);profileErrors.delete(id);renderProfiles();
    try{
      const result=await cloudRequest({action:'set-enabled',profile_id:id,enabled});
      const observed=profiles?.find(item=>item.profile_id===id);
      if(!observed||accountScope(observed)!==expected)return;
      if(result?.profile_id!==id||!result.configured||result.enabled!==enabled||
        ['origin','account_id','gateway_id'].some(key=>result[key]!==current[key]))throw Error('Cloud connection status could not be confirmed. Refresh the status.');
      update(result);
    }catch(error){
      if(profiles?.some(item=>item.profile_id===id&&accountScope(item)===expected))profileErrors.set(id,errorText(error.message));
    }finally{profilePending.delete(id);renderProfiles();void presentPairing();}
  }
  function canRefreshEntitlement(){
    return state.configured&&state.profile_id&&!needsLogin(state)&&!state.credentials_migration_required&&entitlement?.required!==false;
  }
  async function refreshEntitlement(manual=false){
    if(busy||entitlementRead||!accountDialog.open||!canRefreshEntitlement())return;
    const profile=state,scope=accountScope();
    const read=entitlementRead={};
    const current=()=>entitlementRead===read&&accountDialog.open&&scope===accountScope()&&profile.profile_id===selectedProfile;
    entitlementFailed=false;
    render();
    try{
      const scopeFields=readOnlyProfiles||api.cloudGenerationBound===true?{connection_generation:profile.connection_generation,manual}:{};
      const result=await cloudRequest(scopedPayload('entitlement',scopeFields,profile));
      if(!current())return;
      if(result?.profile_id!==profile.profile_id||result.connection_generation!==profile.connection_generation||
        typeof result.required!=='boolean'||typeof result.active!=='boolean'||!Number.isFinite(Date.parse(result.server_time))||
        (result.active&&result.required&&!Number.isFinite(Date.parse(result.expires_at))))throw Error('invalid_entitlement_response');
      const {required,active,expires_at,server_time}=result;
      statusRead?.refreshed.add(profile.profile_id);
      update({...state,entitlement:{required,active,expires_at,server_time},entitlement_error:''});
    }catch{
      if(current())entitlementFailed=true;
    }finally{
      if(entitlementRead===read){entitlementRead=null;render();}
    }
  }
  // Language changes only repaint cached state; they never replay cloud operations.
  function render(){
    surfaces.forEach(node=>BridgeI18n.apply(node));
    const value=state;
    const runtimeState=state.runtime?.state||'stopped';
    const runtimeText=state.enabled&&runtimeState==='stopped'?runtimeMessages.automatic:state.enabled&&runtimeState==='disabled'?runtimeMessages.connecting:Object.hasOwn(runtimeMessages,runtimeState)?runtimeMessages[runtimeState]:runtimeState;
    const disabled=value.configured&&value.enabled===false&&!!value.profile_id;
    $('state').textContent=readOnlyProfiles?profileRuntime(value):value.credentials_migration_required?t('Cloud sign-in migration needed'):
      disabled?t('Cloud connection off on this computer. Turn it on in the account list.'):t(runtimeText)+(state.runtime?.code?' / '+codeText(state.runtime.code):'');
    const date=entitlement?.expires_at;
    const expiry=!value.configured?'':needsLogin(value)?t(errors.service_status_unavailable):entitlementRead?t('Checking service expiry…'):entitlementFailed?t(errors.service_status_unavailable):
      !entitlement?(value.entitlement_error?t(errors.service_status_unavailable):''):
      !entitlement.active?t('Cloud service inactive'):date?format('Active until {date}',{date:new Date(date).toLocaleString(BridgeI18n.locale())}):t('Active (selfhost)');
    $('entitlement').textContent=expiry;$('entitlement').hidden=!expiry;
    $('state').hidden=!disabled&&!value.credentials_migration_required&&!!expiry&&runtimeState==='connected'&&!state.runtime?.code;
    all('button').forEach(button=>button.disabled=busy);
    $('profile-reauth').hidden=!needsLogin(value);
    $('refresh-entitlement').hidden=!canRefreshEntitlement();
    $('refresh-entitlement').disabled=busy||!!entitlementRead;
    $('credential-migration').hidden=readOnlyProfiles||!value.configured||!value.credentials_migration_required;
    all('[data-cloud-action="redeem"]').forEach(button=>button.disabled=busy||!!value.credentials_migration_required);
    $('server').disabled=busy;$('login').disabled=busy;
    const custom=$('server').value==='custom';
    $('custom-origin').hidden=!custom;$('origin').disabled=busy||!custom;
    $('sponsor').hidden=!value.configured||value.origin!==officialOrigin;
    if($('sponsor').hidden&&sponsorDialog.open)sponsorDialog.close();
    renderSponsorQR();
    $('open-login').hidden=readOnlyProfiles||profiles===null&&!!value.configured;
    $('open-login').textContent=t(profiles===null?'Sign In to Cloud':'Add cloud service');
    $('open-login').setAttribute('data-i18n',profiles===null?'Sign In to Cloud':'Add cloud service');
    $('logout').hidden=readOnlyProfiles||!value.configured;
    $('redeem').hidden=!(value.configured&&entitlement?.required===true);
    $('open-renewal').hidden=readOnlyProfiles||$('sponsor').hidden&&$('redeem').hidden;
    if($('open-renewal').hidden&&renewalDialog.open)renewalDialog.close();
    $('code').disabled=busy;
    const web=value.web_access;
    $('web-allow').hidden=!value.configured;
    $('web-allow').checked=web?.allowed===true&&!web.error;
    $('web-allow').disabled=readOnlyProfiles||busy||!value.configured||value.enabled===false||!web||!!web.error;
    $('web-disable').hidden=!value.configured||web?.error!=='web_access_storage_error';
    const webStatus=!value.configured||(readOnlyProfiles||disabled)&&web?.error!=='web_access_storage_error'?'':!web?t('Restart the updated gateway to manage web access.'):
      web.error?codeText(web.error):web.allowed?'':t('Web access off');
    $('web-state').textContent=webStatus;$('web-state').hidden=!webStatus;
    renderWebAddress();
    renderResult();
    renderAuth();
    renderDirectory();
    renderProfiles();
    renderProfileAddresses();
  }
  function renderAuth(){
    const login=authView==='login',register=authView==='register',password=authView==='password',needsPassword=login||password;
    dialog.dataset.view=authView;
    dialog.querySelector('#cloud-login-title').textContent=t(authTitles[authView]);
    dialog.querySelector('#cloud-login-help').textContent=t(authHelp[authView]);
    $('login-label').textContent=t(login?'Email / selfhost username':'Email address');
    $('login').type=login?'text':'email';$('login').autocomplete=login?'username':'email';
    $('login').readOnly=password;
    $('email-code-field').hidden=!register;$('email-code').disabled=busy||!register;$('email-code').required=register;
    $('password-label').textContent=t(password?'Create a password':'Password');
    $('password-field').hidden=!needsPassword;$('password').required=needsPassword;$('password').disabled=busy||!needsPassword;
    $('password').minLength=password?12:0;$('password').autocomplete=password?'new-password':'current-password';
    $('password').setCustomValidity(password&&new TextEncoder().encode($('password').value).length>256?t(errors.invalid_password):'');
    $('password-help').hidden=!password;
    $('confirm-field').hidden=!password;$('password-confirm').required=password;$('password-confirm').disabled=busy||!password;
    $('password-confirm').setCustomValidity(password&&$('password-confirm').value&&$('password-confirm').value!==$('password').value?t('Passwords do not match.'): '');
    $('forgot-link').hidden=!login;$('signup-link').hidden=!login;$('back-link').hidden=login;$('email-back').hidden=!password;
    $('auth-submit').dataset.cloudAction=authAction();$('auth-submit').textContent=t(authSubmits[authView]);
    $('auth-submit').disabled=busy||(register&&(!$('login').checkValidity()||!$('email-code').checkValidity()))||(password&&!canRegister());
    renderCodeRetry();
  }
  function renderCodeRetry(){
    clearTimeout(authTimer);
    const remaining=Math.max(0,Math.ceil(((codeRetries.get(emailCodeScope())||0)-Date.now())/1000));
    $('resend-code').disabled=busy||authView!=='register'||remaining>0||!$('login').checkValidity();
    $('resend-code').textContent=remaining?format('Get another code in {seconds}s',{seconds:remaining}):t('Get code');
    if(dialog.open&&((authView==='register'&&remaining>0)||(!busy&&registrationProof)))authTimer=setTimeout(authTick,1000);
  }
  function showView(view){
    if(busy||!Object.hasOwn(authTitles,view)||view==='password')return;
    if(authView!==view){clearRegistration();setResult('');}
    authView=view;render();$('login').focus();
  }
  function visibleDevices(){
    return devices.filter(item=>item.remote_status!=='revoked'&&!item.device_revoked&&
      (item.remote_status!=='pending'||item.proof_verified));
  }
  function renderDirectory(){
    $('directory-error').textContent=directoryError?errorText(directoryError):'';
    const visible=visibleDevices().sort((first,second)=>Number(second.remote_status==='pending')-Number(first.remote_status==='pending'));
    renderDevices(visible);
    if(deviceDialog.open)renderDeviceDetails(currentDevice(visible));
  }
  function deviceSuffix(item){return item.safety_code?.split(' ').at(-1)||item.binding_id.slice(-8);}
  function deviceLabel(item){
    const name=item.device_alias||item.device_name||t('Phone'), suffix=deviceSuffix(item);
    return `${name} · ${suffix}`;
  }
  function connectionAllowed(item){return item.allowed===true&&item.remote_status==='active'&&item.trusted&&!item.device_revoked;}
  function pairingStatus(item){
    return !item.scan_verified?t('Scan to allow this phone to connect.'):item.pairing_in_progress?t('Phone verified. Connecting…'):t('Connection could not be confirmed. Refresh the status or pair again.');
  }
  function deviceRequestKey(profile,request){
    return [accountScope(profile),profile.profile_id,request.binding_id,request.requested_at_ms].join('\0');
  }
  function canPresentPairing(){
    return !document.hidden&&!busy&&!profilePending.size&&!Array.from(document.querySelectorAll('dialog')).some(node=>node.open);
  }
  function pendingPairings(){
    const now=Date.now(),pending=[];
    for(const [key,until] of shownPairings)if(until<=now)shownPairings.delete(key);
    for(const profile of profiles||[]){
      if(!profile.configured||!profile.enabled||profile.credentials_migration_required||profile.runtime?.state!=='connected')continue;
      for(const request of profile.pairing_requests||[]){
        const key=deviceRequestKey(profile,request);
        if(request.requested_at_ms>=pairingSince&&request.expires_at_ms>now&&!shownPairings.has(key))pending.push({profile,request,key});
      }
    }
    return pending.sort((a,b)=>a.request.requested_at_ms-b.request.requested_at_ms);
  }
  async function presentPairing(){
    if(!profiles||!canPresentPairing())return;
    if(pairingRead){pairingAgain=true;return;}
    pairingRead=true;
    try{
      const directories=new Map();
      for(const {profile,request,key} of pendingPairings()){
        if(!canPresentPairing())return;
        // A local event is only a hint. Recheck the exact live directory and
        // proof before exposing the code, including after another dialog closes.
        if(!directories.has(profile)){
          const result=await cloudRequest(scopedPayload('devices',{},profile)).catch(()=>null);
          directories.set(profile,result);
        }
        const result=directories.get(profile);
        if(!result||result.profile_id&&result.profile_id!==profile.profile_id)continue;
        if(!canPresentPairing())return;
        const current=pendingPairings().find(row=>row.key===key)?.profile;
        if(!current||accountScope(current)!==accountScope({...result,configured:true}))continue;
        const item=result.devices?.find(row=>row.binding_id===request.binding_id);
        if(item?.remote_status!=='pending'||item.proof_verified!==true||item.device_revoked||item.scan_verified||!item.pairing_image||!item.pairing_code)continue;
        selectedProfile=current.profile_id;
        update(current);
        devices=result.devices;directoryDirty=false;directoryError='';
        renderDirectory();openDevice(item,request);
        return;
      }
    }finally{
      pairingRead=false;
      if(pairingAgain){pairingAgain=false;void presentPairing();}
    }
  }
  function openDevice(item,request){
    const binding=item.binding_id,pairing=item.remote_status==='pending';
    const arrival=request||state.pairing_requests?.find(row=>row.binding_id===binding);
    if(arrival)shownPairings.set(deviceRequestKey(state,arrival),arrival.expires_at_ms);
    selectedDevice={scope:accountScope(),binding,pairing,incoming:!!request,trigger:document.activeElement};
    $('device-result').textContent='';$('device-alias').value=item.device_alias||'';
    renderDeviceDetails(item);deviceDialog.showModal();$('close-device').focus();
    if(arrival)pairingExpiry=setTimeout(()=>{
      if(currentDevice()?.remote_status==='pending')deviceDialog.close();
    },Math.max(0,arrival.expires_at_ms-Date.now()));
  }
  function deviceSummary(item){
    if(item.remote_status==='pending')return !item.scan_verified?t('Phone pairing pending'):pairingStatus(item);
    const presence=item.online?t('Online'):t('Offline');
    return connectionAllowed(item)?presence:t(item.trusted?'Connection disabled':'Waiting for desktop permission')+' · '+presence;
  }
  function createDeviceRow(binding,scope){
    const row=document.createElement('div');row.className='gateway-setting-row network-row cloud-app-row';row.setAttribute('data-cloud-device',binding);
    const title=document.createElement('div'),heading=document.createElement('h3'),summary=document.createElement('p');
    title.className='connection-title';summary.className='connection-summary';title.append(heading,summary);
    const gear=document.createElement('button');gear.type='button';gear.className='network-gear';
    gear.setAttribute('data-cloud-device-settings',binding);gear.setAttribute('aria-haspopup','dialog');gear.setAttribute('aria-controls',deviceDialog.id);
    gear.innerHTML='<span class="network-icon network-settings-icon" aria-hidden="true"></span>';
    const toggle=document.createElement('input');toggle.type='checkbox';toggle.className='gateway-switch network-toggle';
    toggle.setAttribute('role','switch');toggle.setAttribute('data-cloud-allow',binding);
    const entry={row,heading,summary,gear,toggle,item:null};
    const current=()=>!busy&&scope===accountScope()&&entry===deviceRows.get(binding);
    gear.onclick=()=>{
      if(!current()||deviceDialog.open)return;
      openDevice(entry.item);
    };
    toggle.onchange=()=>{
      const allowed=toggle.checked,item=entry.item;
      toggle.checked=connectionAllowed(item);
      if(!current()||toggle.hidden||toggle.disabled||allowed===toggle.checked)return;
      return call('access',{binding_id:binding,allowed,expected_revision:item.remote_revision||0});
    };
    row.append(title,gear,toggle);return entry;
  }
  function renderDevices(visible){
    const scope=accountScope(),bindings=new Set(visible.map(item=>item.binding_id));
    for(const binding of deviceRows.keys())if(!bindings.has(binding))deviceRows.delete(binding);
    const rows=visible.map(item=>{
      const binding=item.binding_id,name=deviceLabel(item),status=(item.device_alias&&item.device_name?item.device_name+'  ':'')+deviceSummary(item);
      const entry=deviceRows.get(binding)||createDeviceRow(binding,scope);
      entry.item=item;deviceRows.set(binding,entry);
      const {row,heading,summary,gear,toggle}=entry;
      if(heading.textContent!==name)heading.textContent=name;
      if(summary.textContent!==status)summary.textContent=status;
      gear.disabled=busy||!!state.credentials_migration_required;gear.title=t('Settings');gear.setAttribute('aria-label',name+' · '+gear.title);
      toggle.checked=connectionAllowed(item);toggle.hidden=item.remote_status==='pending';
      toggle.disabled=busy||!!state.credentials_migration_required||toggle.hidden||item.sync_state==='identity_changed'||(!toggle.checked&&(!state.enabled||!item.trusted||!!directoryError));
      const label=format('Allow connection for {name}',{name});
      toggle.title=label;toggle.setAttribute('aria-label',label);
      return row;
    });
    if(rows.length===directoryOrder.length&&rows.every((row,index)=>row===directoryOrder[index]))return;
    directoryOrder=rows;
    const focused=document.activeElement,binding=focused?.getAttribute('data-cloud-allow')||focused?.getAttribute('data-cloud-device-settings');
    $('devices').replaceChildren(...rows);
    if(binding){
      const entry=deviceRows.get(binding);
      if(focused===entry?.gear||focused===entry?.toggle)focusAvailable(focused);
      else focusCloudAction();
    }
  }
  function currentDevice(visible=visibleDevices()){
    if(deviceDialog.open&&selectedDevice?.scope===accountScope())return visible.find(item=>item.binding_id===selectedDevice.binding);
  }
  function clearDeviceDetails(){
    clearTimeout(pairingExpiry);
    $('device-account').textContent='';$('device-account').hidden=true;
    $('device-title').textContent='';$('device-state').textContent='';$('device-replaces').textContent='';
    $('device-model').textContent='';$('device-suffix').textContent='';
    $('device-alias').value='';$('device-alias').placeholder='';$('device-editor').hidden=true;
    $('pairing-image').removeAttribute('src');$('pairing-image').hidden=true;
    $('device-pairing').hidden=$('device-controls').hidden=true;
    $('delete').setAttribute('data-cloud-delete','');
  }
  function renderDeviceDetails(item){
    if(!item){deviceDialog.close();return;}
    const pending=item.remote_status==='pending',name=deviceLabel(item),allowed=connectionAllowed(item);
    const management=!pending&&!selectedDevice.pairing,success=selectedDevice.pairing&&allowed&&item.sync_state!=='unconfirmed';
    const status=pending?pairingStatus(item):t(item.sync_state==='unconfirmed'?'Connection blocked locally; cloud permission unconfirmed':allowed?'Connection allowed':item.trusted?'Connection disabled; verified keys are kept':'Waiting for desktop permission');
    deviceDialog.classList.toggle('is-paired',success);
    const incoming=pending&&selectedDevice.incoming;
    $('device-title').textContent=success?t('Pairing successful'):incoming?format('{name} wants to pair with this computer',{name:item.device_name||t('Phone')}):management?item.device_alias||item.device_name||t('Phone'):name;
    $('device-account').hidden=!incoming;
    $('device-account').textContent=incoming?[state.login||state.account_id,state.origin].join(' / '):'';
    $('close-device').textContent=incoming?t('Later'):t('Close');
    $('device-info').hidden=!management&&!success&&!incoming;
    $('device-model').textContent=success||item.device_alias?item.device_name||t('Phone'):'';
    $('device-suffix').textContent=format('Device identifier {id}',{id:deviceSuffix(item)});
    $('device-state').textContent=status;
    $('close-device').hidden=success;
    $('device-editor').hidden=!management||!item.trusted;
    $('device-alias').disabled=busy||$('device-editor').hidden;
    $('device-alias').placeholder=item.device_name||t('Phone');
    $('device-reset').disabled=busy||!$('device-alias').value;
    $('device-pairing').hidden=!pending;$('device-controls').hidden=pending;
    const image=pending&&!item.scan_verified&&!directoryError?item.pairing_image:'';
    const qr=$('pairing-image');qr.alt=t('Cloud pairing QR');qr.hidden=!image;
    if(image){if(qr.getAttribute('src')!==image)qr.setAttribute('src',image);}else qr.removeAttribute('src');
    $('copy-pairing').hidden=!image||!item.pairing_code;
    $('device-replaces').hidden=!pending||!item.replaces_binding_id;
    if(!$('device-replaces').hidden){
      const old=devices.find(entry=>entry.binding_id===item.replaces_binding_id);
      $('device-replaces').textContent=format('Replaces {name}',{name:old?deviceLabel(old):item.replaces_binding_id.slice(-8)});
    }
    const remove=$('delete');
    remove.hidden=!management;
    remove.setAttribute('data-cloud-delete',management?item.binding_id:'');
    remove.setAttribute('aria-label',format('Unpair {name}',{name}));remove.disabled=busy||!management||!!directoryError||!!state.credentials_migration_required;
    if(success&&deviceDialog.open)focusAvailable($('device-done'));
  }
  async function refreshDirectory(){
    if(readOnlyProfiles)return;
    if(!directoryDirty||busy||directoryReading||!state.configured||state.enabled===false||needsLogin(state)||state.credentials_migration_required||document.hidden)return;
    if(!selectedDevice?.incoming&&(root.closest('[hidden]')||profiles&&!accountDialog.open))return;
    const expected=accountScope(),revision=directoryRevision;directoryReading=true;directoryDirty=false;
    try{
      const result=await cloudRequest(scopedPayload('devices'));
      if(expected!==accountScope()||revision!==directoryRevision||expected!==accountScope({...result,configured:true}))return;
      devices=result.devices||[];directoryError='';renderDirectory();
    }catch(error){
      if(expected===accountScope()&&revision===directoryRevision){
        directoryError=error.message;
        if(selectedDevice?.incoming&&currentDevice()?.remote_status==='pending')deviceDialog.close();
        renderDirectory();
      }
    }finally{directoryReading=false;if(directoryDirty)void refreshDirectory();}
  }
  function directoryChanged(){directoryDirty=true;return refreshDirectory();}
  async function call(action,extra={}){
    if(busy||state.credentials_migration_required&&['entitlement','redeem','access','delete-device','rename-device'].includes(action))return;
    if(action==='signup-code'&&(authView!=='register'||!$('login').reportValidity()||($('server').value==='custom'&&!$('origin').reportValidity())))return;
    if(action==='signup-verify'&&(authView!=='register'||!$('login-form').reportValidity()))return;
    if(action==='register'){
      if(authView!=='password'||!canRegister()){clearRegistration();authView='register';setResult(errors.invalid_registration_token,true);render();return;}
      if(!$('login-form').reportValidity())return;
    }
    let confirmedLogin='',signedIn=false,migrated=false,redeemed=false,refreshError='';
    const expectedState=state,expectedAccount=accountScope(),expectedProfileDirectory=profileDirectory,deleting=action==='delete-device';
    if(['login','logout','redeem'].includes(action)){entitlementRead=null;entitlementFailed=false;}
    const scoped=action=>scopedPayload(action,{},expectedState);
    const directoryIsCurrent=()=>expectedProfileDirectory===profileDirectory;
    const loginScopeIsCurrent=()=>directoryIsCurrent()&&(accountScope()===expectedAccount||!!confirmedLogin&&accountScope()===confirmedLogin);
    const logoutScopeIsCurrent=()=>{
      if(!directoryIsCurrent())return false;
      if(profiles&&expectedState.profile_id){
        const current=profiles.find(profile=>profile.profile_id===expectedState.profile_id);
        return !current||accountScope(current)===expectedAccount;
      }
      return !state.configured||expectedAccount===accountScope();
    };
    if(action==='access'||deleting||action==='rename-device')directoryRevision++;
    const expectedDirectory=directoryRevision;
    if(action==='access'){
      devices=devices.map(item=>item.binding_id===extra.binding_id?{...item,allowed:false,sync_state:'unconfirmed'}:item);
    }
    busy=true;setResult('Working...');render();
    try{
      const origin=selectedOrigin();
      const payload={action,...extra};
      if(action==='login'&&api.cloudGenerationBound===true&&loginProfile)Object.assign(payload,{profile_id:loginProfile.profile_id,connection_generation:loginProfile.connection_generation});
      if(!['login','register','signup-code','signup-verify','forgot'].includes(action)&&expectedState.profile_id)payload.profile_id=expectedState.profile_id;
      if(['login','register','signup-code','signup-verify','forgot'].includes(action))payload.origin=origin;
      if(['login','register','signup-code','signup-verify','forgot'].includes(action))payload.login=$('login').value.trim();
      const requestScope=emailCodeScope();
      if(action==='signup-verify'){payload.verification_code=$('email-code').value.trim();$('email-code').value='';}
      if(action==='register'){payload.registration_token=registrationProof.token;registrationProof=null;}
      if(['login','register'].includes(action)){payload.password=$('password').value;$('password').value='';$('password-confirm').value='';}
      if(action==='redeem'){payload.code=$('code').value.trim();$('code').value='';}
      const result=await cloudRequest(payload);
      if(!directoryIsCurrent())return;
      if(action==='login'){
        if(!result?.configured||result.origin!==origin||!result.account_id||!result.gateway_id)throw Error(serviceMessages.loginUnconfirmed);
        confirmedLogin=accountScope(result);
        if(!loginScopeIsCurrent())return;
        const current=await cloudRequest(scopedPayload('status',{},result));
        if(!loginScopeIsCurrent())return;
        if(!current||accountScope(current)!==confirmedLogin)throw Error(serviceMessages.loginUnconfirmed);
        if(profiles&&current.profile_id)selectedProfile=current.profile_id;
        update(current);signedIn=true;
        refreshError=current.entitlement_error||'';
        setResult(refreshError?serviceMessages.loginRefreshFailed:serviceMessages.login,!!refreshError);return;
      }
      if(action==='logout'){
        if(!logoutScopeIsCurrent())return;
      }else if(expectedAccount&&expectedAccount!==accountScope())return;
      if(action==='migrate-credentials'){
        if(accountScope(result)!==expectedAccount||result.credentials_migration_required!==false)throw Error('Cloud sign-in migration could not be confirmed. Refresh status before trying again.');
        update(result);directoryError='';migrated=true;setResult(serviceMessages[action]);return;
      }
      if(action==='rename-device'){
        if(expectedDirectory!==directoryRevision)return;
        if(result?.binding_id!==extra.binding_id||result.device_alias!==extra.device_alias)throw Error(errors.device_alias_unavailable);
        devices=devices.map(item=>item.binding_id===extra.binding_id?{...item,device_alias:result.device_alias}:item);
        setResult('');
        if(currentDevice()?.binding_id===extra.binding_id)deviceDialog.close();
        return;
      }
      if(deleting){
        if(expectedDirectory!==directoryRevision)return;
        if(result?.deleted_binding_id!==extra.binding_id)throw Error(errors.device_delete_unconfirmed);
        devices=devices.filter(item=>item.binding_id!==extra.binding_id);
        setResult('Device unpaired.');return;
      }
      if(action==='web-access'){
        if(accountScope(result)!==expectedAccount||result.web_access?.allowed!==extra.allowed||result.web_access?.revision!==extra.expected_revision+1)throw Error('Web access status could not be confirmed. Refresh before trying again.');
        update(result);setResult(extra.allowed?'Web access allowed for this cloud account.':'Web access disabled. Open web sessions have been disconnected.');return;
      }
      if(action==='logout'){
        if(result?.configured!==false)throw Error('The cloud sign-out result could not be confirmed. Refresh status before trying again.');
        completeLogout(result);return;
      }
      if(action==='redeem'){
        if(result.redeemed!==true)throw Error(errors.redemption_result_unconfirmed);
        redeemed=true;refreshError=result.refresh_error||'';
        if(expectedAccount===accountScope()){
          entitlement=result.entitlement||null;
          if(result.cloud&&expectedAccount===accountScope(result.cloud))update(result.cloud);
        }
      }
      if(action==='access'&&result.remote_access_confirmed!==true)refreshError=result.access_error||'device_access_unconfirmed';
      if(Object.hasOwn(completionMessages,action)&&result.accepted!==true)throw Error('The account request could not be confirmed. Check your email and status before trying again.');
      if(action==='signup-code'&&result.verification_method!=='code')throw Error('The account request could not be confirmed. Check your email and status before trying again.');
      if(action==='signup-verify'){
        if(result.verified!==true||typeof result.registration_token!=='string'||!/^[A-Za-z0-9_-]{43}$/.test(result.registration_token)||!Number.isInteger(result.expires_in)||result.expires_in<1||result.expires_in>600||requestScope!==emailCodeScope())throw Error('The email verification result could not be confirmed. Request a new code before trying again.');
        registrationProof={scope:requestScope,token:result.registration_token,deadline:Date.now()+result.expires_in*1000};authView='password';
      }
      if(action==='register'&&result.registered!==true)throw Error('The registration result could not be confirmed. Try signing in or resetting your password before registering again.');
      if(action==='signup-code'){
        $('email-code').value='';
        codeRetries.set(requestScope,Date.now()+Math.min(300,Math.max(0,Number(result.retry_after)||60))*1000);
      }
      if(result.configured!==undefined)update(result);
      if(action==='register')authView='login';
      if(!['signup-code','signup-verify','register'].includes(action)){
        const current=await cloudRequest(scoped('status'));
        if(!directoryIsCurrent())return;
        if(expectedAccount&&expectedAccount!==accountScope())return;
        if(expectedAccount&&expectedAccount!==accountScope(current)){update(current);return;}
        update(current);
      }
      if(action==='access'&&expectedAccount===accountScope()){
        const current=await cloudRequest(scoped('devices'));
        if(expectedAccount===accountScope()){devices=current.devices||[];directoryError='';}
      }
      setResult(action==='access'?refreshError?errors.device_access_unconfirmed:extra.allowed?'Connection allowed on this desktop.':'Connection disabled. Verified keys are kept for a later restore.':action==='signup-verify'?'':action==='register'?'Account created. Sign in to continue.':Object.hasOwn(completionMessages,action)?completionMessages[action]:action==='redeem'&&refreshError?serviceMessages.redeemRefreshFailed:Object.hasOwn(serviceMessages,action)?serviceMessages[action]:'Done. If a write times out, refresh status; do not blindly replay it.',!!refreshError);
    }catch(error){
      if(!directoryIsCurrent())return;
      if(action==='login'){
        if(loginScopeIsCurrent())setResult(confirmedLogin?serviceMessages.loginUnconfirmed:error.message,true);
        return;
      }
      if((deleting||action==='rename-device')&&expectedDirectory!==directoryRevision)return;
      if(action==='register'){clearRegistration();authView='login';}
      if(action==='logout'){
        if(!logoutScopeIsCurrent())return;
        try{
          const current=await cloudRequest(scoped('status'));
          if(!logoutScopeIsCurrent())return;
          if(current?.configured===false){completeLogout(current);return;}
          update(current);
        }catch{}
        if(!logoutScopeIsCurrent())return;
      }
      if(action==='access'){
        if(expectedAccount!==accountScope())return;
        try{const current=await cloudRequest(scoped('status'));if(expectedAccount===accountScope())update(current);}catch{}
        if(expectedAccount!==accountScope())return;
      }
      if(action==='web-access'){
        if(expectedAccount!==accountScope())return;
        try{const current=await cloudRequest(scoped('status'));if(expectedAccount===accountScope()&&expectedAccount===accountScope(current))update(current);}catch{}
        if(expectedAccount!==accountScope())return;
      }
      setResult(action==='access'?/device_access_storage_error/.test(error.message)?errors.device_access_storage_error:errors.device_access_unconfirmed:redeemed?serviceMessages.redeemRefreshFailed:action==='register'&&/network_or_certificate_error/.test(error.message)?'The registration result could not be confirmed. Try signing in or resetting your password before registering again.':error.message,true);
    }
    finally{
      busy=false;render();
      if(migrated||['access','delete-device','login','logout','set-enabled'].includes(action))directoryDirty=true;
      if(directoryDirty)await refreshDirectory();
      if(signedIn&&dialog.open)dialog.close();
      else if(dialog.open&&['register','signup-code','signup-verify'].includes(action))$(authView==='password'?'password':authView==='register'?'email-code':'login').focus();
      else if(action==='logout'&&!state.configured)$('open-login').focus();
      void presentPairing();
    }
  }
  function changeServer(){
    if(busy)return;
    originEdited=true;const origin=selectedOrigin();
    if(origin!==draftOrigin){clearRegistration();if(authView==='password')authView='register';setResult('');}
    draftOrigin=origin;render();
  }
  function renderSponsorQR(){
    $('sponsor-qr-status').textContent=sponsorQrBusy?t(serviceMessages.sponsorQrLoading):sponsorQrError?t(serviceMessages.sponsorQrFailed):'';
    $('sponsor-qr-image').hidden=!sponsorQrImage;
    $('sponsor-qr-image').alt=t('Xianyu purchase QR code');
    if(sponsorQrImage)$('sponsor-qr-image').src=sponsorQrImage;
  }
  function webAddressScope(){return state.configured&&state.enabled!==false&&state.web_access?.allowed===true&&!state.web_access.error?accountScope():'';}
  function currentWebAddress(){return webAddress.scope===webAddressScope()?webAddress.origin:'';}
  function renderWebAddress(){
    const expected=webAddressScope(),origin=currentWebAddress(),status=webAddress.scope===expected?webAddress.status:'loading';
    $('web-address-panel').hidden=!expected;
    $('web-address-field').hidden=!origin;
    $('web-address').textContent=origin;
    $('web-address').disabled=busy||openingWeb;
    if(webQRDialog.open&&webQRSelection?.trigger===$('open-web-qr')&&(!origin||webQRSelection.origin!==origin))webQRDialog.close();
    $('web-address-status').textContent=expected&&!origin?t(webAddressMessages[status]):'';
    $('web-address-status').hidden=!expected||!!origin;
    $('web-address-refresh').hidden=!expected||!['failed','unavailable'].includes(status);
    $('web-address-refresh').disabled=busy;
    if(profiles===null)renderOverviewAddresses(origin&&state.enabled===true?[['',webAddress]]:[]);
  }
  async function refreshWebAddress(force=false){
    const expected=webAddressScope();
    if(!expected){webAddressRequest++;webAddress={scope:'',origin:'',status:'loading'};renderWebAddress();return;}
    if(!force&&webAddress.scope===expected)return;
    const revision=++webAddressRequest,origin=state.origin;
    webAddress={scope:expected,origin:'',status:'loading'};renderWebAddress();
    try{
      const capabilities=await cloudRequest({action:'capabilities',origin});
      if(revision!==webAddressRequest||expected!==webAddressScope())return;
      const entry=capabilities?.web_client;
      if(entry?.enabled===true){
        const value=entry.origin;
        if(typeof value!=='string'||value.length>2048||!/^[\x21-\x7e]+$/.test(value))throw Error('Invalid web origin');
        const url=new URL(value);
        if(url.protocol!=='https:'||url.origin!==value||url.href!==value+'/'||url.username||url.password)throw Error('Invalid web origin');
        webAddress={scope:expected,origin:value,status:'ready',image:capabilities.web_address_qr_image};
      }else webAddress={scope:expected,origin:'',status:'unavailable'};
    }catch{if(revision===webAddressRequest&&expected===webAddressScope())webAddress={scope:expected,origin:'',status:'failed'};}
    finally{
      if(revision===webAddressRequest){
        const entry=profileWebEntries.get(origin);
        if(entry){entry.origin=webAddress.origin;entry.image=webAddress.image;renderProfileAddresses();}
        renderWebAddress();
      }
    }
  }
  function webProfiles(){
    return (profiles||[]).filter(item=>item.configured&&item.enabled&&item.web_access?.allowed===true&&!item.web_access.error);
  }
  const writeWebAddress=origin=>navigator.clipboard.writeText(origin);
  function renderOverviewAddresses(entries){
    if(!overviewAddresses)return;
    if(statusError)entries=[];
    const language=BridgeI18n.language(),servers=new Set(),rows=[];
    for(const [server,entry] of entries){
      if(!entry?.origin)continue;
      servers.add(server);
      let cached=overviewAddressRows.get(server);
      if(cached?.entry!==entry||cached.origin!==entry.origin||cached.language!==language){
        const title=t('Web cloud address')+(server?' '+new URL(server).host:'');
        const row=createOverviewAddressRow({
          url:entry.origin,kind:'cloud',title,copyAddress:()=>writeWebAddress(entry.origin),
          openAddress:()=>server?openProfileWebAddress(server,entry):openWebAddress(),
          reportError:()=>feedback(t('Could not copy the web cloud address.'),true),
        });
        const qr=row.querySelector('.qr-pill-btn');
        if(webQRSelection&&webQRSelection.trigger===cached?.row.querySelector('.qr-pill-btn'))webQRSelection.trigger=qr;
        qr.querySelector('.entry-action-label').textContent=t('Scan');
        qr.setAttribute('aria-haspopup','dialog');
        qr.setAttribute('aria-controls',webQRDialog.id);
        qr.onclick=()=>openWebQR(entry,qr);
        cached={row,entry,origin:entry.origin,language};
        overviewAddressRows.set(server,cached);
      }
      cached.row.querySelector('.ghost-icon-btn').disabled=server?entry.opening:busy||openingWeb;
      cached.row.querySelector('.qr-pill-btn').disabled=busy;
      rows.push(cached.row);
    }
    for(const server of overviewAddressRows.keys())if(!servers.has(server))overviewAddressRows.delete(server);
    if(webQRDialog.open&&webQRSelection?.trigger.closest('#cloud-addresses')
      &&!entries.some(([,entry])=>entry&&entry===webQRSelection.entry&&entry.origin===webQRSelection.origin))webQRDialog.close();
    overviewAddresses.hidden=!rows.length;
    if(rows.length!==overviewAddresses.children.length||rows.some((row,index)=>row!==overviewAddresses.children[index])){
      overviewAddresses.replaceChildren(...rows);
    }
  }
  async function openProfileWebAddress(origin,entry){
    const profile=webProfiles().find(item=>item.origin===origin);
    if(!profile||profileWebEntries.get(origin)!==entry||!entry.origin||entry.opening)return;
    entry.opening=true;renderProfileAddresses();
    try{await requestOpenWeb(profile,entry.origin);}
    catch(error){
      if(webProfiles().some(item=>accountScope(item)===accountScope(profile)))feedback(errorText(error.message),true);
    }finally{entry.opening=false;renderProfileAddresses();}
  }
  function renderProfileAddresses(){
    if(profiles===null)return;
    const origins=new Set(webProfiles().map(item=>item.origin));
    renderOverviewAddresses(Array.from(origins,origin=>[origin,profileWebEntries.get(origin)]));
  }
  function refreshProfileAddresses(){
    if(profiles===null)return;
    const origins=new Set(webProfiles().map(item=>item.origin));
    for(const origin of profileWebEntries.keys())if(!origins.has(origin))profileWebEntries.delete(origin);
    for(const origin of origins){
      if(profileWebEntries.has(origin))continue;
      const entry={origin:'',image:'',opening:false};profileWebEntries.set(origin,entry);
      cloudRequest({action:'capabilities',origin}).then(result=>{
        if(profileWebEntries.get(origin)!==entry)return;
        const value=result?.web_client;
        if(value?.enabled===true){
          const url=new URL(value.origin);
          if(typeof value.origin!=='string'||value.origin.length>2048||!/^[\x21-\x7e]+$/.test(value.origin)||
            url.protocol!=='https:'||url.origin!==value.origin||url.href!==value.origin+'/'||url.username||url.password)throw Error('Invalid web origin');
          entry.origin=value.origin;entry.image=result.web_address_qr_image;
        }
      }).catch(()=>{}).finally(renderProfileAddresses);
    }
    renderProfileAddresses();
  }
  $('server').onchange=changeServer;$('origin').addEventListener('input',changeServer);
  $('server-source').onclick=()=>api.open('cloud-server-source').catch(error=>setResult(error.message,true));
  $('open-sponsor').onclick=async()=>{
    if(busy||$('sponsor').hidden||sponsorDialog.open)return;
    if(!sponsorQrBusy){sponsorQrError=false;sponsorQrImage='';}
    renderSponsorQR();sponsorDialog.showModal();$('close-sponsor').focus();
    if(sponsorQrBusy)return;
    sponsorQrBusy=true;renderSponsorQR();
    try{const result=await cloudRequest({action:'sponsorship',origin:officialOrigin});if(typeof result?.image!=='string'||result.image.length>65536||!/^data:image\/png;base64,[A-Za-z0-9+/]+={0,2}$/.test(result.image))throw Error('Invalid QR image');sponsorQrImage=result.image;}
    catch{sponsorQrError=true;}
    finally{sponsorQrBusy=false;renderSponsorQR();}
  };
  $('close-sponsor').onclick=()=>sponsorDialog.close();
  $('sponsor-qr-image').onerror=()=>{sponsorQrImage='';sponsorQrError=true;renderSponsorQR();};
  sponsorDialog.addEventListener('close',()=>{if(renewalDialog.open&&!$('sponsor').hidden)focusAvailable($('open-sponsor'));});
  $('web-address-refresh').onclick=()=>refreshWebAddress(true);
  function openWebQR(entry,trigger){
    const {origin}=entry;
    if(busy||!origin||webQRDialog.open)return;
    webQRSelection={entry,origin,trigger};
    $('web-qr-address').textContent=origin;
    const image=$('web-qr-image');
    image.hidden=!entry.image;$('web-qr-error').hidden=!image.hidden;
    image.alt=t('Web cloud QR code');
    if(entry.image)image.src=entry.image;
    webQRDialog.showModal();$('close-web-qr').focus();
  }
  $('web-qr-image').onerror=()=>{
    if(!webQRDialog.open)return;
    $('web-qr-image').hidden=true;$('web-qr-error').hidden=false;
  };
  $('open-web-qr').onclick=()=>{
    if(currentWebAddress())openWebQR(webAddress,$('open-web-qr'));
  };
  const copyWebAddress=async()=>{
    const origin=currentWebAddress();if(!origin||busy)return;
    try{await writeWebAddress(origin);feedback(t('Copied'));}
    catch{feedback(t('Could not copy the web cloud address.'),true);}
  };
  $('copy-web').onclick=copyWebAddress;
  function requestOpenWeb(profile,web_origin){
    const {origin,account_id,gateway_id}=profile;
    return cloudRequest(scopedPayload('open-web',{origin,account_id,gateway_id,
      expected_revision:profile.web_access.revision,web_origin},profile));
  }
  async function openWebAddress(){
    const web_origin=currentWebAddress();if(!web_origin||busy||openingWeb)return;
    const expected_revision=state.web_access.revision,scope=webAddressScope();
    openingWeb=true;renderWebAddress();
    try{await requestOpenWeb(state,web_origin);}
    catch(error){if(scope===webAddressScope()&&expected_revision===state.web_access?.revision)feedback(errorText(error.message),true);}
    finally{openingWeb=false;renderWebAddress();}
  }
  $('web-address').onclick=openWebAddress;
  $('close-web-qr').onclick=()=>webQRDialog.close();
  webQRDialog.addEventListener('close',()=>{
    if(webQRDialog.open)return;
    $('web-qr-address').textContent='';$('web-qr-image').removeAttribute('src');$('web-qr-image').hidden=true;
    focusAvailable(webQRSelection?.trigger);
    webQRSelection=null;
  });
  $('web-allow').onchange=async()=>{
    const control=$('web-allow'),allowed=control.checked;
    control.checked=state.web_access?.allowed===true&&!state.web_access.error;
    if(busy||control.hidden||control.disabled||allowed===control.checked)return;
    await call('web-access',{origin:state.origin,account_id:state.account_id,gateway_id:state.gateway_id,
      allowed,expected_revision:state.web_access.revision});
  };
  $('web-disable').onclick=()=>{
    if($('web-disable').hidden)return;
    return call('web-access',{origin:state.origin,account_id:state.account_id,gateway_id:state.gateway_id,
      allowed:false,expected_revision:state.web_access.revision});
  };
  $('open-renewal').onclick=()=>{
    if(busy||$('open-renewal').hidden||renewalDialog.open)return;
    renewalDialog.showModal();$('close-renewal').focus();
  };
  $('close-renewal').onclick=()=>renewalDialog.close();
  $('close-device').onclick=()=>deviceDialog.close();
  $('device-alias').oninput=()=>{$('device-reset').disabled=busy||!$('device-alias').value;};
  $('device-reset').onclick=()=>{
    $('device-alias').value='';$('device-reset').disabled=true;$('device-alias').focus();
  };
  $('device-alias').onkeydown=event=>{
    if(event.key==='Enter'&&!event.isComposing){event.preventDefault();$('device-done').onclick();}
  };
  $('device-done').onclick=()=>{
    const item=currentDevice();if(busy||!item||$('device-controls').hidden)return;
    const alias=$('device-alias').value.trim();
    if($('device-editor').hidden||alias===(item.device_alias||'')){deviceDialog.close();return;}
    if(Array.from(alias).length>80||/[\p{C}\p{Zl}\p{Zp}]/u.test(alias)){setResult(errors.invalid_device_alias,true);$('device-alias').focus();return;}
    const {origin,account_id,gateway_id}=state;
    return call('rename-device',{origin,account_id,gateway_id,binding_id:item.binding_id,device_alias:alias});
  };
  for(const modal of [renewalDialog,deviceDialog])modal.addEventListener('cancel',event=>{if(busy)event.preventDefault();});
  renewalDialog.addEventListener('close',()=>{if(!renewalDialog.open)focusCloudAction();});
  deviceDialog.addEventListener('close',()=>{
    if(deviceDialog.open)return;
    const gear=selectedDevice?.incoming?selectedDevice.trigger:selectedDevice?.scope===accountScope()?deviceRows.get(selectedDevice.binding)?.gear:null;
    if(selectedDevice?.incoming)resetDirectory();
    selectedDevice=null;clearDeviceDetails();
    if(gear)focusAvailable(gear);else focusCloudAction();
    if(resultTarget==='device-result'){resultTarget='';renderResult();}
  });
  $('delete').onclick=()=>{
    const item=currentDevice();if(busy||!item||$('delete').disabled)return;
    const {origin,account_id,gateway_id}=state;
    if(!window.confirm(format('Unpair {name}? This device will be disconnected and must pair again to reconnect.',{name:deviceLabel(item)})))return;
    return call('delete-device',{origin,account_id,gateway_id,binding_id:item.binding_id});
  };
  $('copy-pairing').onclick=async()=>{
    const item=currentDevice(),selection=selectedDevice;
    if(busy||!item||$('copy-pairing').hidden)return;
    try{await navigator.clipboard.writeText(item.pairing_code);feedback(t('Copied'));}
    catch{if(selection===selectedDevice)setResult('Could not copy pairing code.',true);}
  };
  function openLogin(profile){
    if(busy||dialog.open||profiles===null&&state.configured)return;
    clearRegistration();originEdited=true;authView='login';
    loginProfile=profile||null;
    if(profiles){
      draftOrigin=profile?.origin||officialOrigin;
      $('server').value=draftOrigin===officialOrigin?'official':'custom';
      $('origin').value=draftOrigin===officialOrigin?'':draftOrigin;
      $('login').value=profile?.login||'';
    }
    render();dialog.showModal();$(profile?'password':'server').focus();
  }
  $('open-login').onclick=()=>openLogin();
  $('profile-reauth').onclick=()=>{if(!busy&&needsLogin(state)){accountDialog.close();openLogin(state);}};
  $('refresh-entitlement').onclick=()=>refreshEntitlement(true);
  $('close-profile').onclick=()=>{if(!busy)accountDialog.close();};
  accountDialog.addEventListener('cancel',event=>{if(busy)event.preventDefault();});
  accountDialog.addEventListener('close',()=>{
    if(accountDialog.open)return;
    entitlementRead=null;entitlementFailed=false;
    closeCloudSettings();focusCloudAction();
  });
  $('close-login').onclick=()=>{if(!busy)dialog.close();};
  $('restart-registration').onclick=()=>showView('register');
  dialog.addEventListener('cancel',event=>{if(busy)event.preventDefault();});
  dialog.addEventListener('close',()=>{if(!dialog.open){clearRegistration();focusCloudAction();}});
  $('login').addEventListener('input',()=>{if(busy)return;clearRegistration();if(authView==='password')authView='register';setResult('');renderAuth();});
  $('email-code').addEventListener('input',renderAuth);
  $('password').addEventListener('input',renderAuth);$('password-confirm').addEventListener('input',renderAuth);
  $('login-form').onsubmit=event=>{event.preventDefault();event.stopPropagation();if(dialog.open)call(authAction());};
  all('[data-cloud-view]').forEach(button=>button.onclick=()=>showView(button.dataset.cloudView));
  all('[data-cloud-action]').filter(button=>button.type!=='submit').forEach(button=>button.onclick=()=>call(button.dataset.cloudAction));
  renewalDialog.addEventListener('keydown',event=>{
    if(event.key==='Enter'&&!event.isComposing&&event.target.hasAttribute('data-cloud-code')){
      event.preventDefault();event.stopPropagation();call('redeem');
    }
  });
  function authTick(){
    if(registrationProof&&registrationProof.deadline<=Date.now()&&!busy){clearRegistration();if(authView==='password')authView='register';setResult(errors.invalid_registration_token,true);render();}
    else renderCodeRetry();
  }
  document.addEventListener('visibilitychange',()=>{
    if(document.hidden)statusPanel=null;
    else {void directoryChanged();void presentPairing();}
  });
  document.addEventListener('close',()=>Promise.resolve().then(presentPairing),true);
  document.addEventListener('bridge-language',render);
  render();
  window.CloudPanel={update,directoryChanged,refreshDirectory,refreshStatus};
})();
