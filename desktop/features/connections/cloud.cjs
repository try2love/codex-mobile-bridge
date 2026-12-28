'use strict';

const {qrImage}=require('./qr.cjs');
const fields={
  status:[],capabilities:['origin'],sponsorship:['origin'],entitlement:[],logout:[],'migrate-credentials':[],
  'set-enabled':['enabled'],
  'open-web':['origin','account_id','gateway_id','expected_revision','web_origin'],
  'web-access':['origin','account_id','gateway_id','allowed','expected_revision'],
  'delete-device':['origin','account_id','gateway_id','binding_id'],
  'rename-device':['origin','account_id','gateway_id','binding_id','device_alias'],
  'signup-code':['origin','login'],'signup-verify':['origin','login','verification_code'],
  devices:[],access:['binding_id','allowed','expected_revision','confirm_pairing','replace_binding_id'],login:['origin','login','password','name'],
  register:['origin','login','password','registration_token'],
  forgot:['origin','login'],redeem:['code']
};
const profileActions=new Set(['status','entitlement','logout','migrate-credentials','open-web','web-access','delete-device','rename-device','devices','access','redeem','set-enabled']);
const limits={origin:2048,web_origin:2048,login:320,password:1024,name:128,code:128,binding_id:36,replace_binding_id:36,account_id:36,gateway_id:36,verification_code:6,registration_token:43};

function isExactHttpsOrigin(value){
  if(typeof value!=='string'||value.length>limits.origin||!/^[\x21-\x7e]+$/.test(value))return false;
  try{
    const url=new URL(value);
    return url.protocol==='https:'&&url.origin===value&&url.href===value+'/'&&!url.username&&!url.password;
  }catch{return false;}
}

function advertisedWebOrigin(capabilities){
  const entry=capabilities?.web_client;
  return entry?.enabled===true&&isExactHttpsOrigin(entry.origin)?entry.origin:'';
}

async function withWebAddressQR(capabilities){
  const origin=advertisedWebOrigin(capabilities);
  let image='';
  if(origin){
    // A local encoding failure must not hide a valid browser address.
    try{image=await qrImage(origin);}catch{}
  }
  return {...capabilities,web_address_qr_image:image};
}

function webOpenAllowed(request,current,entry){
  return entry?.origin===request.origin&&entry.webOrigin===request.web_origin&&current?.configured===true&&
    (!request.profile_id||request.profile_id===current.profile_id)&&current.enabled!==false&&
    ['origin','account_id','gateway_id'].every(key=>request[key]===current[key])&&
    current.web_access?.allowed===true&&!current.web_access.error&&current.web_access.revision===request.expected_revision;
}

function validateCloud(value={action:'status'}){
  if(!value||Array.isArray(value)||typeof value!=='object')throw Error('Invalid cloud operation');
  const action=value.action||'status',allowed=fields[action];
  if(!allowed||Object.keys(value).some(key=>key!=='action'&&key!=='dataDir'&&!allowed.includes(key)&&!(key==='profile_id'&&profileActions.has(action))))throw Error('Invalid cloud operation');
  if(value.dataDir!==undefined&&(typeof value.dataDir!=='string'||!value.dataDir.length||value.dataDir.length>32768||value.dataDir.includes('\0')))throw Error('Invalid cloud operation');
  if(value.profile_id!==undefined&&(typeof value.profile_id!=='string'||!/^[0-9a-f]{64}$/.test(value.profile_id)))throw Error('Invalid cloud profile');
  if(action==='set-enabled'&&!value.profile_id)throw Error('Invalid cloud profile');
  for(const key of allowed){
    if(key==='device_alias'){
      if(typeof value[key]!=='string'||Array.from(value[key]).length>80||/[\p{C}\p{Zl}\p{Zp}]/u.test(value[key]))throw Error('Invalid cloud field: '+key);
      continue;
    }
    if(key==='name'&&value[key]===undefined)continue;
    if(action==='access'&&['confirm_pairing','replace_binding_id'].includes(key)&&value[key]===undefined)continue;
    if(key==='confirm_pairing'){if(value[key]!==true||value.allowed!==true)throw Error('Invalid pairing confirmation');continue;}
    if(key==='allowed'){if(typeof value[key]!=='boolean')throw Error('Invalid cloud switch');continue;}
    if(key==='enabled'){if(typeof value[key]!=='boolean')throw Error('Invalid cloud switch');continue;}
    if(key==='expected_revision'){if(!Number.isSafeInteger(value[key])||value[key]<0||(action==='web-access'&&value[key]===Number.MAX_SAFE_INTEGER))throw Error('Invalid cloud access revision');continue;}
    if(typeof value[key]!=='string'||!value[key].length||value[key].length>limits[key]||value[key].includes('\0'))throw Error('Invalid cloud field: '+key);
  }
  if(value.origin&&!isExactHttpsOrigin(value.origin))throw Error('An exact HTTPS origin is required');
  if(value.web_origin&&!isExactHttpsOrigin(value.web_origin))throw Error('An exact HTTPS origin is required');
  if(value.binding_id&&!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value.binding_id))throw Error('Invalid cloud binding');
  for(const key of ['account_id','gateway_id','replace_binding_id'])if(value[key]&&!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value[key]))throw Error('Invalid cloud field: '+key);
  if(value.replace_binding_id&&(!value.confirm_pairing||value.replace_binding_id===value.binding_id))throw Error('Invalid replacement binding');
  if(action==='signup-verify'&&!/^[0-9]{6}$/.test(value.verification_code))throw Error('Enter the six-digit email verification code.');
  if(action==='register'&&!/^[A-Za-z0-9_-]{43}$/.test(value.registration_token))throw Error('Invalid cloud field: registration_token');
  return {...value,action};
}

module.exports={validateCloud,withWebAddressQR,advertisedWebOrigin,webOpenAllowed};
