'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {generateKeyPairSync,sign}=require('node:crypto');
const {verifyReceipt,releaseAsset,baselines,names,checks}=require('../scripts/import-preview-local-mac.cjs');
function fixture(){
  const keys=generateKeyPairSync('ed25519'),assets=names.map(name=>({name,size:123,sha256:'a'.repeat(64)}));
  const receipt={schema:1,version:'2.2.3-preview.4',platform:'darwin',arch:'arm64',source:'b'.repeat(40),acceptanceSource:'c'.repeat(40),environment:'local-mac-arm64',
    assets,checks:Object.fromEntries(checks.map(name=>[name,true])),upgrade:{ok:true,results:baselines.map(baseline=>({baseline,ok:true,
      candidate:'2.2.3-preview.4',returned:'2.2.1',candidateSha256:'a'.repeat(64),
      phases:['baseline','candidate','cancelled-return','recovered-candidate','returned-stable'],
      configurationBytes:true,accountBytes:true,persistedBrowserCookie:true,trustedBindings:2,drafts:2,accounts:2}))}};
  const envelope=()=>{const payload=Buffer.from(JSON.stringify(receipt));return JSON.stringify({payload:payload.toString('base64'),signature:sign(null,payload,keys.privateKey).toString('base64')});};
  return {keys,receipt,envelope};
}
test('signed Mac receipt binds complete build and seven upgrades to exact imported bytes',()=>{
  const f=fixture();assert.deepEqual(verifyReceipt(f.envelope(),f.keys.publicKey),f.receipt);
});
test('invalid signature cannot import local packages',()=>{
  const f=fixture();assert.throws(()=>verifyReceipt(f.envelope(),generateKeyPairSync('ed25519').publicKey),/signature/);
});
for(const [name,mutate] of [
  ['wrong platform',r=>r.platform='win32'],['wrong architecture',r=>r.arch='x64'],
  ['unverified check',r=>r.checks.pairing=false],['missing baseline',r=>r.upgrade.results.pop()],
  ['wrong ZIP',r=>r.upgrade.results[0].candidateSha256='c'.repeat(64)],
  ['missing rollback',r=>r.upgrade.results[0].phases.pop()],
  ['lost draft',r=>r.upgrade.results[0].drafts=1],['lost account',r=>r.upgrade.results[0].accountBytes=false],
  ['extra package',r=>r.assets.push({name:'other.zip',size:1,sha256:'a'.repeat(64)})]
])test('reject '+name,()=>{const f=fixture();mutate(f.receipt);assert.throws(()=>verifyReceipt(f.envelope(),f.keys.publicKey));});
test('staging asset must be unique, complete and match its signed digest',()=>{
  const expected={name:names[0],size:123,sha256:'a'.repeat(64)};
  const asset={id:1,name:expected.name,size:123,digest:'sha256:'+expected.sha256,state:'uploaded'};
  assert.equal(releaseAsset({assets:[asset]},expected.name,expected),asset);
  for(const assets of [[],[asset,asset],[{...asset,state:'starter'}],[{...asset,size:124}],[{...asset,digest:'sha256:'+'b'.repeat(64)}]])
    assert.throws(()=>releaseAsset({assets},expected.name,expected));
});
test('local upgrade exception rejects daily checkouts, wrong targets and missing explicit selection',()=>{
  const {acceptanceEnvironment}=require('../scripts/smoke-published-upgrade.cjs'),path=require('node:path');
  const workspace=path.resolve('/workspace'),root=path.join(workspace,'.tmp','release','source');
  const env={CMB_LOCAL_MAC_ACCEPTANCE:require('../package.json').version,CMB_LOCAL_MAC_ACCEPTANCE_ROOT:root};
  assert.equal(acceptanceEnvironment(env,'darwin','arm64',root,root),'local-mac-arm64');
  for(const args of [[{},'darwin','arm64',root,root],[env,'linux','arm64',root,root],[env,'darwin','x64',root,root],
    [env,'darwin','arm64',workspace,root],[{...env,CMB_LOCAL_MAC_ACCEPTANCE_ROOT:workspace},'darwin','arm64',root,root],
    [{...env,CMB_LOCAL_MAC_ACCEPTANCE_ROOT:workspace},'darwin','arm64',workspace,workspace]])assert.throws(()=>acceptanceEnvironment(...args));
  assert.equal(acceptanceEnvironment({GITHUB_ACTIONS:'true',RUNNER_ENVIRONMENT:'github-hosted'},'linux','x64'), 'github-hosted');
});
