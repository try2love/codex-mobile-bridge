'use strict';

// Import only user-selected static API settings. No file lookup, login tokens or network calls.
const ClientApiImport=(()=>{
  const maxBytes=256*1024;
  const formats=['anthropic-messages','openai-chat-completions','openai-responses'];
  const defaults={
    codex:['https://api.openai.com/v1','openai-responses'],
    claude:['https://api.anthropic.com','anthropic-messages'],
    deepseek:['https://api.deepseek.com','openai-chat-completions'],
    zcode:['','']
  };
  const object=value=>!!value&&typeof value==='object'&&!Array.isArray(value);
  const reject=(reason='invalid')=>{throw new Error(reason);};
  function field(...values){
    const supplied=values.filter(value=>value!==undefined&&value!==null&&value!=='');
    if(supplied.some(value=>typeof value!=='string'||value!==supplied[0]))reject();
    return supplied[0]||'';
  }
  function endpoint(value){
    let url;
    try{url=new URL(value);}catch{reject('url');}
    const local=['localhost','127.0.0.1','[::1]'].includes(url.hostname);
    if(value.length>2000||!/^(?:http|https):\/\/[^/]/i.test(value)||/[\s\\@?#\x00-\x1f\x7f]/.test(value)
      ||url.username||url.password||!url.hostname||!(url.protocol==='https:'||url.protocol==='http:'&&local))reject('url');
    return url.href.replace(/\/+$/,'');
  }
  function normalize(row,provider){
    if(!object(row)||!Object.hasOwn(defaults,provider))reject();
    const env=row.env??{},config=row.config??row;
    if(!object(env)||!object(config))reject();
    // Codex API exports may include empty OAuth placeholders.
    // A non-empty credential envelope never belongs in an API-key form.
    const mode=field(row.auth_mode);
    const codexApi=mode==='apikey',claudeApi=mode==='api_key',desktopApi=mode==='desktop_gateway';
    if(mode&&!codexApi&&!claudeApi&&!desktopApi)reject('login');
    if(codexApi&&provider!=='codex'||(claudeApi||desktopApi)&&provider!=='claude')reject('format');
    if([row,env,config].some(item=>item.tokens!=null&&(!codexApi||!object(item.tokens)||
      Object.values(item.tokens).some(value=>value!==''&&value!=null))))reject('login');
    if([row,env,config].some(item=>['refresh_token','refreshToken','accessToken','access_token','id_token','cookie','cookies','apiKeyHelper','agent_identity',
      'CLAUDE_CODE_OAUTH_TOKEN','claude_credentials_raw','claudeAiOauth','OPENAI_ACCESS_TOKEN']
      .some(k=>item[k]!=null&&item[k]!==''))||config.inferenceCredentialKind&&config.inferenceCredentialKind!=='static')reject('login');
    if(desktopApi&&row.desktop_gateway_credential_kind!=='static')reject('login');
    const [official,fixed]=defaults[provider];
    const claude=field(env.ANTHROPIC_API_KEY,row.ANTHROPIC_API_KEY);
    const bearer=field(env.ANTHROPIC_AUTH_TOKEN,row.ANTHROPIC_AUTH_TOKEN);
    const openai=field(env.OPENAI_API_KEY,row.OPENAI_API_KEY,row.openai_api_key);
    const deepseek=field(env.DEEPSEEK_API_KEY,row.DEEPSEEK_API_KEY);
    const gateway=desktopApi||config.inferenceGatewayBaseUrl||config.inferenceGatewayApiKey;
    const anthropic=claude||bearer||gateway||env.ANTHROPIC_BASE_URL||row.ANTHROPIC_BASE_URL||env.ANTHROPIC_MODEL||row.ANTHROPIC_MODEL;
    const responses=openai||env.OPENAI_BASE_URL||row.OPENAI_BASE_URL||env.OPENAI_MODEL||row.OPENAI_MODEL;
    if(claude&&bearer||anthropic&&responses||anthropic&&!['claude','zcode'].includes(provider)||
       responses&&!['codex','zcode'].includes(provider)||deepseek&&provider!=='deepseek'||
       config.access?.apiKey&&provider!=='zcode')reject('format');
    const apiKey=field(row.apiKey,row.api_key,claude,bearer,openai,deepseek,config.inferenceGatewayApiKey,config.access?.apiKey);
    if(apiKey&&(!/^[\x21-\x7e]{1,8192}$/.test(apiKey)||apiKey.startsWith('$')))reject();
    const rawUrl=field(row.baseUrl,row.base_url,row.api_base_url,env.OPENAI_BASE_URL,row.OPENAI_BASE_URL,
      env.ANTHROPIC_BASE_URL,row.ANTHROPIC_BASE_URL,config.inferenceGatewayBaseUrl,config.api?.baseUrl);
    if(!rawUrl&&(!apiKey||desktopApi||row.api_provider_mode==='custom'||claudeApi&&row.api_provider_id))reject();
    const baseUrl=endpoint(rawUrl||official);
    if(provider==='deepseek'&&baseUrl!==official)reject('format');
    const apiFormat=field(row.apiFormat,config.api?.type)||fixed;
    if(!formats.includes(apiFormat)||fixed&&apiFormat!==fixed||
      anthropic&&apiFormat!=='anthropic-messages'||responses&&apiFormat==='anthropic-messages')reject('format');
    const tokenField=claudeApi?field(row.api_key_field):'';
    if(tokenField&&!['ANTHROPIC_API_KEY','ANTHROPIC_AUTH_TOKEN'].includes(tokenField))reject('format');
    const nativeScheme=apiFormat==='anthropic-messages'?'x-api-key':'bearer';
    const authScheme=field(row.authScheme,config.inferenceGatewayAuthScheme,row.desktop_gateway_auth_scheme,
      bearer?'bearer':claude?'x-api-key':'',tokenField==='ANTHROPIC_AUTH_TOKEN'?'bearer':tokenField?'x-api-key':'')
      ||(gateway||claudeApi&&baseUrl!==official?'bearer':nativeScheme);
    if(!['x-api-key','bearer'].includes(authScheme)||provider!=='claude'&&authScheme!==nativeScheme)reject('format');
    const primary=field(row.model,env.ANTHROPIC_MODEL,row.ANTHROPIC_MODEL,env.OPENAI_MODEL,row.OPENAI_MODEL,
      claudeApi?row.api_extra_env?.ANTHROPIC_MODEL:null);
    const list=row.models??config.inferenceModels??config.personalModelIds??row.api_model_catalog??
      row.desktop_gateway_upstream_models??row.desktop_gateway_models??[];
    if(!Array.isArray(list)||list.length>200)reject();
    const models=[...new Set([...(primary?[primary]:[]),...list.map(item=>object(item)?item.name:item)])];
    if(models.length>200||models.some(model=>typeof model!=='string'||!/^[^\s\p{C}]{1,200}$/u.test(model)))reject();
    const name=field(row.name,row.providerName,row.api_provider_name)||(codexApi&&field(row.account_name))||new URL(baseUrl).hostname;
    if(!/^[^\x00-\x1f\x7f]{1,80}$/.test(name)||!name.trim()||
       (apiKey&&[name,baseUrl,...models].some(value=>value===apiKey||apiKey.length>=8&&value.includes(apiKey))))reject();
    return {name:name.trim(),baseUrl,models,apiKey,apiFormat,authScheme};
  }
  function preview(text,provider){
    if(typeof text!=='string'||text.length>maxBytes||new TextEncoder().encode(text).length>maxBytes)reject('size');
    let data;
    try{data=JSON.parse(text.replace(/^\uFEFF/,''));}catch{reject('json');}
    const rules=provider==='zcode'&&data?.config?.providerConfigRules?.providerRules;
    const input=Array.isArray(data)?data:Array.isArray(rules)?rules:[data];
    if(!input.length||input.length>100)reject();
    const rows=[];
    let reason;
    for(const item of input){
      if(Array.isArray(rules)&&item?.config?.access?.type!=='api-key')continue;
      try{rows.push(normalize(item,provider));}
      catch(error){reason??=error.message;}
    }
    if(!rows.length)reject(reason);
    return {rows,skipped:input.length-rows.length};
  }
  // Use the same create-only operations as the individual editors. Never forward
  // arbitrary fields from a file, including saved IDs, paths or switch flags.
  function creation(row,provider,cli=false){
    const {name,apiKey,baseUrl,authScheme,apiFormat,models}=row;
    if(!apiKey)return null;
    const model=models[0]||'';
    if(cli)return provider==='claude'?{provider,action:'saveApi',name,apiKey,baseUrl,model,authScheme}:null;
    if(provider==='deepseek')return {action:'save-api',name,apiKey};
    if(!model||!/^[^\s\p{C}]{1,200}$/u.test(model)||model===apiKey)return null;
    if(provider==='codex')return {action:'addApi',name,apiKey,baseUrl,model};
    if(provider==='zcode')return {action:'save-api',name,apiKey,baseUrl,models,apiFormat};
    if(provider==='claude')return {action:'save-api',name,apiKey,baseUrl,models,authScheme};
    return null;
  }
  return {preview,maxBytes,creation};
})();
if(typeof module!=='undefined')module.exports=ClientApiImport;
