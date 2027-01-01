'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
class Node{
  constructor(tag){Object.assign(this,{tag,children:[],attributes:{},dataset:{},style:{setProperty:(key,value)=>{this.style[key]=value;}}});}
  append(...children){this.children.push(...children);}replaceChildren(...children){this.children=children;}setAttribute(k,v){this.attributes[k]=v;}
}
global.document={createElement:tag=>new Node(tag)};
const {QuotaDisplay:Q,AccountQuotaIndicator}=require('../web/features/accounts/quota-display.js');
const windows=[{kind:'primary',remainingPercent:70,windowDurationMins:300,resetsAt:2000000000},{kind:'secondary',remainingPercent:0,windowDurationMins:10080}];
const quota=(key='a',percent=70)=>({visible:true,accountKey:key,updatedAt:100,limits:[{id:'codex',windows:[{...windows[0],remainingPercent:percent},windows[1]]}]});
const flatten=node=>[node,...node.children.flatMap(flatten)];
test('API balance distinguishes wallets, zero key budget, unknown and no limit',()=>{
  const root=new Node('div');
  function draw(balance){
    Q.summary(root,{balance});
    return flatten(root).map(n=>n.textContent||'').join(' ');
  }
  let text=draw({status:'ready',provider:'deepseek',wallets:[
    {currency:'CNY',remaining:'128.6000',toppedUp:'108.60',granted:'20.00'},
    {currency:'USD',remaining:'0.001000'}]});
  assert.match(text,/账户余额 · CNY.*¥ 128.60.*充值余额.*108.60.*赠送余额.*20.00.*账户余额 · USD.*\$ 0.001/);
  assert.equal(flatten(root).filter(n=>n.tag==='details').length,1);
  text=draw({provider:'openrouter',budget:{remaining:'0',limit:'12',reset:'monthly'},walletError:'permission'});
  assert.match(text,/密钥剩余预算.*\$ 0.*预算上限.*12.*每月重置.*无权/);
  assert.equal(flatten(root).find(n=>n.tag==='progress').value,0);
  assert.doesNotMatch(draw({budget:{unlimited:true}}),/\$|余额|¥/);
  assert.match(draw({status:'stale',wallets:[{currency:'USD',remaining:'1'}],updatedAt:1}),/保留上次结果.*额度更新于/);
  assert.match(draw({status:'unsupported',provider:'openai'}),/查看官方账单/);
  assert.doesNotMatch(draw({status:'unsupported'}),/查看官方账单|\$|¥/);
});
test('only supported gateways advertise on-demand API quota and no amounts enter indicator cache',async()=>{
  const input={loginType:'api',visible:false};
  const indicator=new AccountQuotaIndicator({context:()=>({key:'api'}),visible:()=>true,read:async()=>input});
  await indicator.refresh();assert.equal(indicator.root.hidden,true);
  Object.assign(input,{apiBalance:true,wallets:[{}]});
  await indicator.refresh(true);assert.equal(indicator.root.hidden,false);
  assert.deepEqual(indicator.value,{visible:true,apiBalance:true});
});
test('quota shortcuts require usable values and preserve zero balances',()=>{
  assert.equal(Q.hasReadings([{}],{groups:[{name:'empty'}]}),false);
  assert.equal(Q.hasReadings([],{groups:[{windows:[{remainingPercent:0}]}]}),true);
  assert.equal(Q.hasReadings([],{items:[{val:0}]}),true);
});
test('wallet displays trim redundant decimal places without rounding money or losing a zero balance',()=>{
  for(const [value,expected] of [['12.30000000','12.30'],['1020.000000','1020.00'],['3.00100000','3.001'],
    ['-0.000001000','-0.000001'],['12345678901234567890.123456789000','12345678901234567890.123456789'],
    [0,'0'],['0E-8','0'],['9.5','9.5'],['1000','1000'],['1E-7','1E-7'],['—','—'],[null,'']]){
    assert.equal(Q.walletAmount(value),expected);
  }
});
test('shared window projection supports Codex, Claude, daily token buckets and unknown data',()=>{
  assert.deepEqual(Q.windows(windows).map(Q.label),['5h','7d']);
  assert.equal(Q.windows([{windowDurationMins:1440,remainingPercent:45,remaining:9,total:20,unit:'tokens'}])[0].percent,45);
  for(const invalid of [undefined,null,NaN,Infinity,-1,101,'30'])assert.equal(Q.windows([{remainingPercent:invalid}])[0].percent,null);
  assert.equal(Q.windows([windows[1]])[0].percent,0);
});
test('weekly-only models keep their aligned column; detail includes exact quantities and safe text',()=>{
  const slots=Q.columns([windows]),badges=Q.badges([windows[1]],{slots});assert.match(badges.children[0].className,/placeholder/);assert.equal(badges.children[1].children.at(-1).textContent,'0%');
  const root=Q.pools([{name:'<script>fixture</script>',windows:[{windowDurationMins:1440,remaining:9,total:20,unit:'tokens',remainingPercent:45}],models:['M']}]);
  const text=flatten(root).map(row=>row.textContent||'').join('\n');assert.match(text,/9 \/ 20 tokens/);assert.match(text,/<script>fixture<\/script>/);assert.match(text,/共用模型/);
});
test('compact toolbar rings carry accessible details without numeric text clutter',()=>{
  const root=Q.badges(windows,{compact:true});assert.equal(root.children.length,2);assert.match(root.children[0].attributes['aria-label'],/5h.*70%/);assert.equal(root.children[0].children.length,1);
});
test('account indicator scopes pending responses and hides unsupported or background contexts',async()=>{
  let scope={key:'a'},visible=true,calls=0,resolve;const indicator=new AccountQuotaIndicator({context:()=>scope,visible:()=>visible,read:()=>{calls++;return new Promise(r=>resolve=r);}});
  const old=indicator.refresh();scope={key:'b'};indicator.read=async()=>quota('b',12);await indicator.refresh();resolve(quota('a',99));await old;
  assert.equal(indicator.value.accountKey,'b');assert.equal(Q.accountWindows(indicator.value)[0].remainingPercent,12);
  scope=null;await indicator.refresh();assert.equal(indicator.root.hidden,true);assert.equal(indicator.value,null);
  scope={key:'c'};visible=false;await indicator.refresh();assert.equal(calls,1);
});
test('failed refresh preserves same-account time, throttles retry, and discards a different account',async()=>{
  let now=1000,calls=0;const indicator=new AccountQuotaIndicator({context:()=>({key:'a'}),visible:()=>true,now:()=>now,read:async()=>{calls++;return quota();}});
  await indicator.refresh();await indicator.refresh();assert.equal(calls,1);
  indicator.read=async()=>({error:'offline',accountKey:'a'});await indicator.refresh(true);assert.equal(indicator.value.updatedAt,100);assert.match(indicator.root.title,/数据尚未更新/);
  indicator.read=async()=>{calls++;return quota();};await indicator.refresh();assert.equal(calls,1);now+=60001;await indicator.refresh();assert.equal(calls,2);
  indicator.read=async()=>({error:'offline',accountKey:'b'});await indicator.refresh(true);assert.equal(Q.accountWindows(indicator.value).length,0);
});

test('switching chats reuses pending and fresh usage only for the same verified scope',async()=>{
  let now=1,scope={key:'host/a'},reads=0,finish;
  const meter=new AccountQuotaIndicator({context:()=>scope,visible:()=>true,now:()=>now,
    read:()=>{reads++;return new Promise(resolve=>finish=resolve);}});
  const first=meter.refresh(),original=finish;scope=null;await meter.refresh();
  scope={key:'host/a'};const returned=meter.refresh();assert.equal(reads,1);original(quota());await Promise.all([first,returned]);
  for(let i=0;i<4;i++){
    scope=null;await meter.refresh();assert.equal(meter.value,null);
    scope={key:'host/a'};await meter.refresh();assert.equal(meter.value.accountKey,'a');
  }
  assert.equal(reads,1);
  now+=300001;const expired=meter.refresh();assert.equal(reads,2);assert.equal(meter.value.accountKey,'a');
  const late=finish;meter.clear();const next=meter.refresh();assert.equal(reads,3);
  late(quota('old'));await expired;assert.equal(meter.value,null);finish(quota('new'));await next;assert.equal(meter.value.accountKey,'new');
  scope={key:'other/a'};const host=meter.refresh();assert.equal(meter.value,null);finish(quota('other'));await host;
  scope={key:'host/a'};await meter.refresh();assert.equal(meter.value.accountKey,'new');
});
test('native quota pools replace legacy credits while no-pool accounts keep their fallback',()=>{
  const root=new Node('div');
  Q.summary(root,{groups:[{name:'Shared',windows}],credits:'Prompt: 100 / Flow: 200'});
  assert.equal(flatten(root).some(row=>row.className==='quota-credits'),false);
  assert.equal(flatten(root).filter(row=>row.className==='quota-detail').length,2);
  Q.summary(root,{groups:[],credits:'Prompt: 100 / Flow: 200'});
  assert.equal(flatten(root).find(row=>row.className==='quota-credits').textContent,'Prompt: 100 / Flow: 200');
});
