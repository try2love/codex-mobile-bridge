'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const {preview,maxBytes,creation}=require('../desktop/features/clients/api-import.js');
const parse=(text,provider)=>preview(text,provider).rows;
const read=(provider,data)=>parse(JSON.stringify(data),provider);
const basic={name:'Work',apiKey:'test-key-123',baseUrl:'https://example.invalid/v1/',model:'first'};

test('batch saves only the supported fields and never forwards edit or switch commands',()=>{
  const {name,apiKey,model}=basic,baseUrl='https://example.invalid/v1',models=[model,'next'];
  const item={...basic,models,action:'switch',id:'existing',entry:'elsewhere',confirmed:true};
  const [codex]=read('codex',item),[claude]=read('claude',item);
  assert.deepEqual(creation(codex,'codex'),{action:'addApi',name,apiKey,baseUrl,model});
  assert.deepEqual(creation(claude,'claude'),{action:'save-api',name,apiKey,baseUrl,authScheme:'x-api-key',models});
  assert.deepEqual(creation(claude,'claude',true),{action:'saveApi',provider:'claude',name,apiKey,baseUrl,model,authScheme:'x-api-key'});
  const apiFormat='openai-responses';
  assert.deepEqual(creation(read('zcode',{...item,apiFormat})[0],'zcode'),{action:'save-api',name,apiKey,baseUrl,models,apiFormat});
  assert.deepEqual(creation(read('deepseek',{name,apiKey})[0],'deepseek'),{action:'save-api',name,apiKey});
  assert.equal(creation({...codex,apiKey:''},'codex'),null);
  assert.equal(creation({...codex,models:[]},'codex'),null);
  assert.equal(creation({...claude,models:[]},'claude'),null);
  assert.equal(creation({...claude,models:[]},'claude',true).model,'');
  assert.equal(creation(codex,'antigravity'),null);
});

test('API draft import normalizes a selected array without mutating or applying a profile',()=>{
  const [one,two]=read('codex',[{...basic,models:['first','next']},{OPENAI_API_KEY:'other-key'}]);
  assert.deepEqual(one,{name:'Work',baseUrl:'https://example.invalid/v1',apiKey:'test-key-123',
    models:['first','next'],apiFormat:'openai-responses',authScheme:'bearer'});
  assert.equal(two.baseUrl,'https://api.openai.com/v1');
  assert.deepEqual(two.models,[]);
  assert.equal(read('codex',{base_url:'http://127.0.0.1:8080/v1',api_key:'local'})[0].apiKey,'local');
  assert.equal(read('codex',{baseUrl:'http://[::1]:8080/v1'})[0].apiKey,'');
  assert.equal(read('deepseek',{DEEPSEEK_API_KEY:'test-key'})[0].baseUrl,'https://api.deepseek.com');
});

test('Claude Code and Desktop imports preserve model order, gateway and authentication scheme',()=>{
  const [cli]=read('claude',{env:{ANTHROPIC_AUTH_TOKEN:'local-token',ANTHROPIC_MODEL:'alpha',ANTHROPIC_BASE_URL:basic.baseUrl}});
  assert.equal(cli.authScheme,'bearer');
  assert.deepEqual(cli.models,['alpha']);
  assert.equal(cli.baseUrl,'https://example.invalid/v1');
  const [desktop]=read('claude',{config:{inferenceGatewayBaseUrl:basic.baseUrl,inferenceGatewayApiKey:'local-key',
    inferenceGatewayAuthScheme:'x-api-key',inferenceModels:[{name:'first'},'other']}});
  assert.equal(desktop.authScheme,'x-api-key');
  assert.deepEqual(desktop.models,['first','other']);
  assert.equal(read('claude',{env:{ANTHROPIC_API_KEY:'fixture'}})[0].baseUrl,'https://api.anthropic.com');
});

test('ZCode reads only supported personal API rules and keeps the native protocol',()=>{
  const rules=['anthropic-messages','openai-responses','openai-chat-completions'].map(type=>({
    providerName:type,config:{access:{type:'api-key',apiKey:'fixture-key'},api:{baseUrl:basic.baseUrl,type},personalModelIds:['alpha','beta']}}));
  const rows=read('zcode',{config:{providerConfigRules:{providerRules:[{},...rules]}}});
  assert.deepEqual(rows.map(r=>r.apiFormat),rules.map(r=>r.providerName));
  assert.deepEqual(rows[1].models,['alpha','beta']);
  assert.throws(()=>read('zcode',basic),/format/);
});

test('mixed account exports yield only static Codex and Claude API drafts',()=>{
  const api={auth_mode:'apikey',api_provider_mode:'custom',api_provider_name:'Work',openai_api_key:basic.apiKey,
    api_base_url:basic.baseUrl,tokens:{id_token:'',access_token:'',refresh_token:null}};
  const oauth={auth_mode:'oauth',tokens:{access_token:'private'},email:'private'};
  const result=preview(JSON.stringify([oauth,api,{...api,tokens:{id_token:'private'}}]),'codex');
  assert.equal(result.skipped,2);
  assert.equal(result.rows.length,1);
  assert.equal(result.rows[0].name,'Work');
  assert.equal(result.rows[0].apiKey,basic.apiKey);
  assert.equal(result.rows[0].baseUrl,'https://example.invalid/v1');
  assert.ok(!JSON.stringify(result).includes('private'));
  assert.throws(()=>read('codex',{...api,api_base_url:null}));
  assert.equal(read('codex',{...api,api_provider_name:null,account_name:'Personal'})[0].name,'Personal');
  assert.throws(()=>read('codex',{...api,model:'bad\u200Bmodel'}));
  const cli={auth_mode:'api_key',api_key:basic.apiKey,api_key_field:'ANTHROPIC_AUTH_TOKEN',
    api_provider_name:'Service',api_base_url:basic.baseUrl,api_model_catalog:['a','b'],api_extra_env:{ANTHROPIC_MODEL:'b'}};
  const [row]=read('claude',cli);
  assert.equal(row.authScheme,'bearer');
  assert.deepEqual(row.models,['b','a']);
  assert.equal(row.name,'Service');
  assert.throws(()=>read('codex',cli));
  assert.throws(()=>read('claude',{...cli,env:{CLAUDE_CODE_OAUTH_TOKEN:'test'}}));
  assert.throws(()=>read('claude',{...cli,claude_credentials_raw:{type:'oauth'}}));
  const gateway={auth_mode:'desktop_gateway',api_key:basic.apiKey,api_base_url:basic.baseUrl,desktop_gateway_auth_scheme:'x-api-key',
    desktop_gateway_credential_kind:'static',desktop_gateway_models:['one','two']};
  assert.deepEqual(read('claude',gateway)[0].models,['one','two']);
  assert.throws(()=>read('claude',{...gateway,desktop_gateway_auth_scheme:'sso'}));
  assert.throws(()=>read('claude',{...gateway,desktop_gateway_credential_kind:'helper'}));
  assert.throws(()=>read('claude',{...cli,api_key_field:'SHELL'}));
  assert.throws(()=>read('claude',{...cli,auth_mode:'setup_token'}));
});

test('reject mixed provider environments, mismatched destinations and unsupported protocol overrides',()=>{
  assert.throws(()=>read('codex',{env:{OPENAI_API_KEY:'demo',ANTHROPIC_BASE_URL:basic.baseUrl}}));
  assert.throws(()=>read('claude',{ANTHROPIC_API_KEY:'demo',OPENAI_BASE_URL:basic.baseUrl}));
  assert.throws(()=>read('zcode',{baseUrl:basic.baseUrl,OPENAI_API_KEY:'demo',apiFormat:'anthropic-messages'}));
  assert.throws(()=>read('zcode',{...basic,apiFormat:'anthropic-messages',authScheme:'bearer'}));
  assert.throws(()=>read('deepseek',{...basic,baseUrl:undefined,OPENAI_MODEL:'not-here'}));
  assert.equal(read('claude',{config:{inferenceGatewayBaseUrl:basic.baseUrl,inferenceGatewayApiKey:'demo'}})[0].authScheme,'bearer');
});

test('reject unsupported auth, protocol and destination without echoing secrets',()=>{
  for(const invalid of [{},[],null,Array(101).fill(basic),{...basic,tokens:{refresh_token:'private'}},
    {...basic,apiFormat:'anthropic-messages'},{...basic,apiKey:'line\nbreak'},{...basic,api_key:'other'},
    {...basic,models:[{}]},{...basic,model:'model\nx'},{...basic,model:'x'.repeat(201)},
    {...basic,name:basic.apiKey},{...basic,apiKey:'${ENV_KEY}'},
    ...['https://user@host','http://example.invalid','javascript:1','https://host/?k=private','https://host/#abc','https://one\\two'].map(baseUrl=>({...basic,baseUrl}))]){
    assert.throws(()=>read('codex',invalid),error=>['login','format','invalid','url'].includes(error.message));
  }
  assert.throws(()=>read('deepseek',basic),/format/);
  assert.throws(()=>read('claude',{env:{ANTHROPIC_API_KEY:'one',ANTHROPIC_AUTH_TOKEN:'two'}}));
  assert.throws(()=>read('antigravity',basic));
  assert.throws(()=>parse('not json private','codex'),/^Error: json$/);
  assert.throws(()=>parse('字'.repeat(maxBytes/2),'codex'),/size/);
});
