'use strict';
// Import only the release owner's signed, isolated Mac ARM64 acceptance result.
const assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const {createHash,verify}=require('node:crypto'),{execFileSync}=require('node:child_process');
const version='2.2.3-preview.4';
const baselines=['2.2.1','2.2.2-preview.1','2.2.2-preview.2','2.2.2-preview.3','2.2.2-preview.4','2.2.2','2.2.3-preview.3'];
const names=[`Codex-Mobile-Bridge-${version}-macOS-arm64.dmg`,`Codex-Mobile-Bridge-${version}-macOS-arm64.zip`,'bridge-vnt-source.tar.gz'];
const checks=['sourceTests','runtimePrivacy','packagePrivacy','archiveOwnerPrivacy','signatures','appLaunch','notifications','login','pairing','updaterRecovery','uiUpdateController','zcodeNativeHandoff'];
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
function verifyReceipt(bytes,key){
  const envelope=JSON.parse(bytes),payload=Buffer.from(envelope.payload,'base64');
  assert.equal(verify(null,payload,key,Buffer.from(envelope.signature,'base64')),true,'Local Mac receipt signature');
  const receipt=JSON.parse(payload);
  assert.equal(receipt.schema,1);assert.equal(receipt.version,version);assert.equal(receipt.platform,'darwin');assert.equal(receipt.arch,'arm64');
  assert.match(receipt.source,/^[a-f0-9]{40}$/);assert.match(receipt.acceptanceSource,/^[a-f0-9]{40}$/);assert.equal(receipt.environment,'local-mac-arm64');
  for(const name of checks)assert.equal(receipt.checks[name],true,'Missing Mac check: '+name);
  assert.deepEqual(receipt.assets.map(a=>a.name).sort(),[...names].sort());
  for(const asset of receipt.assets){assert.match(asset.sha256,/^[a-f0-9]{64}$/);assert.ok(Number.isSafeInteger(asset.size)&&asset.size>0);}
  assert.equal(receipt.upgrade.ok,true);assert.deepEqual(receipt.upgrade.results.map(r=>r.baseline),baselines);
  const zip=receipt.assets.find(a=>a.name.endsWith('.zip'));
  for(const row of receipt.upgrade.results){
    assert.equal(row.ok,true);assert.equal(row.candidate,version);assert.equal(row.returned,'2.2.1');
    assert.equal(row.candidateSha256,zip.sha256,'Upgrade must exercise the imported ZIP');
    assert.deepEqual(row.phases,['baseline','candidate','cancelled-return','recovered-candidate','returned-stable']);
    assert.equal(row.configurationBytes,true);assert.equal(row.accountBytes,true);assert.equal(row.persistedBrowserCookie,true);
    assert.equal(row.trustedBindings,2);assert.equal(row.drafts,2);assert.equal(row.accounts,2);
  }
  return receipt;
}
function releaseAsset(release,name,expected){
  const assets=release.assets.filter(a=>a.name===name);assert.equal(assets.length,1,'Unique staged asset: '+name);
  const asset=assets[0];assert.equal(asset.state,'uploaded');assert.equal(asset.size,expected.size);assert.equal(asset.digest,'sha256:'+expected.sha256);
  assert.ok(Number.isSafeInteger(asset.id)&&asset.id>0);return asset;
}
function main(){
  const plan=JSON.parse(process.env.LOCAL_MAC_PLAN),source=process.env.SOURCE_REF,repo=process.env.GITHUB_REPOSITORY;
  assert.equal(repo,'try2love/codex-mobile-bridge');assert.match(source,/^[a-f0-9]{40}$/);assert.equal(plan.source,source);
  assert.equal(execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim(),source);
  assert.ok(Number.isSafeInteger(plan.releaseId)&&plan.releaseId>0);assert.match(plan.receipt.sha256,/^[a-f0-9]{64}$/);
  assert.ok(Number.isSafeInteger(plan.receipt.size)&&plan.receipt.size>0&&plan.receipt.size<100000);
  const api=route=>JSON.parse(execFileSync('gh',['api',`repos/${repo}${route}`],{encoding:'utf8'}));
  const release=api('/releases/'+plan.releaseId);
  assert.equal(release.draft,true);assert.equal(release.prerelease,true);assert.equal(release.tag_name,'v'+version);assert.equal(release.target_commitish,source);
  const root=path.resolve('.tmp/local-mac-import');fs.mkdirSync(root,{recursive:true});
  const download=(name,expected)=>{
    const asset=releaseAsset(release,name,expected),target=path.join(root,name),output=fs.openSync(target,'wx');
    try{execFileSync('gh',['api',`repos/${repo}/releases/assets/${asset.id}`,'-H','Accept: application/octet-stream'],{stdio:['ignore',output,'pipe']});}finally{fs.closeSync(output);}
    const bytes=fs.readFileSync(target);assert.equal(bytes.length,expected.size);assert.equal(sha(bytes),expected.sha256);return bytes;
  };
  const bytes=download('preview4-local-mac-receipt.json',plan.receipt);
  const key=fs.readFileSync('desktop/features/updates/update-public-key.pem','utf8'),receipt=verifyReceipt(bytes,key);
  const check="import importlib.util,subprocess,sys; s=importlib.util.spec_from_file_location('p','scripts/prepare-upgrade-acceptance.py'); m=importlib.util.module_from_spec(s); s.loader.exec_module(m); c=set(subprocess.check_output(['git','diff','--name-only',sys.argv[1],sys.argv[2]],text=True).splitlines()); assert not c-m.ACCEPTANCE_FILES, sorted(c-m.ACCEPTANCE_FILES)";
  for(const origin of [receipt.source,receipt.acceptanceSource]){
    execFileSync('git',['merge-base','--is-ancestor',origin,source]);execFileSync('python3',['-c',check,origin,source]);
  }
  for(const asset of receipt.assets)download(asset.name,asset);
  fs.writeFileSync(path.join(root,'verified-receipt.json'),JSON.stringify(receipt,null,2)+'\n');
  console.log(JSON.stringify({ok:true,source:receipt.source,packages:2,upgradeBaselines:receipt.upgrade.results.length}));
}
module.exports={verifyReceipt,releaseAsset,baselines,names,checks};
if(require.main===module)main();
