'use strict';
// Replace one reviewed, published Preview 4 in place. Product builds stay frozen.
const fs=require('node:fs'),path=require('node:path'),cp=require('node:child_process');
const assert=require('node:assert/strict'),{createHash}=require('node:crypto');
const {releaseAssetNames,verifyRelease}=require('./preview-release-assets.cjs');
const {Updater}=require('../desktop/features/updates/updater.cjs');
const ROOT='.tmp/preview4-release',REPO='try2love/codex-mobile-bridge',TAG='v2.2.3-preview.4';
const names=()=>[...releaseAssetNames(TAG.slice(1)),'SHA256SUMS.txt'].sort();
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const bodyHash=body=>hash(Buffer.from(body.trimEnd()+'\n'));
const stagedName=(plan,name)=>'patch-'+plan.source.slice(0,12)+'-'+name;
const backupName=(plan,name)=>'previous-'+plan.source.slice(0,12)+'-'+name;
function matches(asset,want,name=want.name){
  assert.equal(asset.name,name);assert.equal(asset.state,'uploaded');
  assert.equal(asset.size,want.size);assert.equal(asset.digest,want.digest||'sha256:'+want.sha256);
}
function validateExisting(plan,release){
  assert.equal(plan.hotfix,true);assert.equal(plan.tag,TAG);assert.equal(release.id,plan.releaseId);
  assert.equal(release.tag_name,TAG);assert.equal(release.target_commitish,plan.tagSource);
  assert.equal(release.draft,false);assert.equal(release.prerelease,true);
  assert.equal(bodyHash(release.body),plan.previousNotesSha256);
  assert.deepEqual(plan.previousAssets.map(a=>a.name).sort(),names());
  assert.equal(new Set(plan.previousAssets.map(a=>a.id)).size,names().length);
  assert.equal(plan.android.stagingName,stagedName(plan,'Codex-Mobile-Bridge-2.2.3-preview.4-Android.apk'));
  assert.deepEqual(release.assets.map(a=>a.name).sort(),[...names(),plan.android.stagingName].sort());
  for(const want of plan.previousAssets){
    assert.ok(Number.isSafeInteger(want.id)&&want.id>0);assert.match(want.digest,/^sha256:[a-f0-9]{64}$/);
    const asset=release.assets.find(a=>a.id===want.id);assert.ok(asset);matches(asset,want);
  }
  matches(release.assets.find(a=>a.name===plan.android.stagingName),plan.android,plan.android.stagingName);
}
// Resolve actual names after a failed API call: a timeout may follow a completed rename.
async function replaceAssets({plan,original,staged,expected,get,rename,remove,verify,restoreBody,save}){
  const ordered=expected.filter(a=>!['bridge-update.json','SHA256SUMS.txt'].includes(a.name))
    .concat(expected.filter(a=>a.name==='SHA256SUMS.txt'),expected.filter(a=>a.name==='bridge-update.json'));
  const journal={phase:'staged',swapped:[],removed:[]};save(journal);
  try{
    for(const want of ordered){
      const old=original.find(a=>a.name===want.name),next=staged.find(a=>a.canonical===want.name);
      assert.ok(old&&next);matches(await get(old.id),old);matches(await get(next.id),want,next.name);
      await rename(old.id,backupName(plan,want.name));
      await rename(next.id,want.name);journal.swapped.push(want.name);save(journal);
    }
    await verify();journal.phase='verified';save(journal);
  }catch(error){
    journal.phase='rolling-back';journal.error=error.message;save(journal);
    for(const want of [...ordered].reverse()){
      const old=original.find(a=>a.name===want.name),next=staged.find(a=>a.canonical===want.name);
      const current=await get(next.id);
      if(current.name===want.name){matches(current,want);await rename(next.id,next.name);}
      else matches(current,want,next.name);
      const previous=await get(old.id);
      if(previous.name===backupName(plan,want.name)){matches(previous,old,previous.name);await rename(old.id,want.name);}
      else matches(previous,old);
    }
    await restoreBody();journal.phase='rolled-back';save(journal);throw error;
  }
  // Never roll back after verified old assets start being removed.
  for(const old of original){
    matches(await get(old.id),old,backupName(plan,old.name));await remove(old.id);
    journal.removed.push(old.name);save(journal);
  }
  journal.phase='complete';save(journal);
}
function runtime(){
  assert.equal(process.env.GITHUB_ACTIONS,'true');assert.equal(process.env.RUNNER_ENVIRONMENT,'github-hosted');
  assert.equal(process.env.GITHUB_REPOSITORY,REPO);
  const plan=JSON.parse(fs.readFileSync(path.join(ROOT,'plan.json'),'utf8'));
  assert.equal(plan.hotfix,true);assert.equal(plan.tag,TAG);
  const gh=args=>cp.execFileSync('gh',args,{encoding:'utf8',stdio:['ignore','pipe','pipe'],maxBuffer:8*1024*1024});
  const api=(route,data)=>JSON.parse(cp.execFileSync('gh',['api',...(data?['--method','PATCH','--input','-']:[]),'repos/'+REPO+route],
    {encoding:'utf8',input:data?JSON.stringify(data):undefined,maxBuffer:8*1024*1024}));
  const boundaries=()=>{
    assert.equal(api('/git/ref/heads/main').object.sha,plan.main);
    assert.equal(api('/git/ref/tags/'+TAG).object.sha,plan.tagSource);
    assert.equal(api('/releases/latest').tag_name,plan.stableTag);
    const r=api('/releases/'+plan.releaseId);
    assert.equal(r.tag_name,TAG);assert.equal(r.target_commitish,plan.tagSource);
    assert.equal(r.draft,false);assert.equal(r.prerelease,true);return r;
  };
  return {plan,gh,api,boundaries};
}
function prepare(){
  const {plan,gh,boundaries}=runtime(),release=boundaries();validateExisting(plan,release);
  const stage=path.join(ROOT,'assets'),incoming=path.join(ROOT,'incoming');fs.mkdirSync(incoming);
  gh(['release','download',TAG,'--repo',REPO,'--pattern',plan.android.stagingName,'--dir',incoming]);
  const android=path.join(incoming,plan.android.stagingName),bytes=fs.readFileSync(android);
  assert.equal(bytes.length,plan.android.size);assert.equal(hash(bytes),plan.android.sha256);
  fs.renameSync(android,path.join(stage,'Codex-Mobile-Bridge-2.2.3-preview.4-Android.apk'));
  // Bind all ten desktop files to the hashes used by the successful upgrade run.
  const accepted=fs.readFileSync(path.join(stage,'SHA256SUMS.txt'),'utf8').trim().split('\n');
  const desktop=names().filter(n=>/-(Windows|macOS|Linux)-/.test(n));
  for(const name of desktop){
    const entry=accepted.filter(line=>line.endsWith('  '+name));assert.equal(entry.length,1);
    assert.equal(hash(fs.readFileSync(path.join(stage,name))),entry[0].slice(0,64));
  }
  verifyRelease(stage,{write:true});
  fs.writeFileSync(path.join(ROOT,'original-release.json'),JSON.stringify(release,null,2)+'\n');
  console.log('Verified all frozen desktop package hashes, mobile inputs and original release before signing.');
}
async function catalogue(plan,expected){
  const key=fs.readFileSync('desktop/features/updates/update-public-key.pem','utf8'),results=[];
  const read=(url,options={})=>fetch(url,{...options,headers:{...options.headers,
    ...(new URL(url).origin==='https://api.github.com'?{Authorization:'Bearer '+process.env.GH_TOKEN}:{})}});
  for(const [platform,arch,formats] of [['darwin','arm64',['zip','dmg']],['darwin','x64',['zip','dmg']],
    ['win32','x64',['zip','exe']],['linux','x64',['deb','AppImage']],['linux','arm64',['deb','AppImage']]]){
    for(const format of formats){
      const updater=new Updater({current:'2.2.3-preview.4',platform,arch,format,key,fetch:read,catalogueFetch:read,
        directory:path.join(ROOT,'catalogue-'+platform+'-'+arch+'-'+format),install:async()=>{throw Error('Read-only verification must not install');}});
      const list=await updater.listVersions(),row=list.releases.find(r=>r.version==='2.2.3-preview.4');
      assert.ok(row);assert.equal(row.channel,'preview');const asset=row.assets.find(a=>a.format===format);assert.ok(asset);
      const selected=await updater.selectVersion(asset.id);assert.equal(selected.state,'available');
      assert.equal(selected.version,'2.2.3-preview.4');const want=expected.find(a=>a.name===asset.name);assert.ok(want);
      assert.equal(updater.candidate.asset.sha256,want.sha256);assert.equal(updater.candidate.asset.size,want.size);
      const automatic=['zip','deb','AppImage'].includes(format);
      if(automatic){
        const previous=new Updater({current:'2.2.3-preview.3',platform,arch,format,key,fetch:read,catalogueFetch:read,
          directory:path.join(ROOT,'previous-'+platform+'-'+arch+'-'+format)});
        const check=await previous.check();assert.equal(check.state,'available');assert.equal(check.version,'2.2.3-preview.4');
        assert.equal(previous.candidate.asset.sha256,want.sha256);
      }
      results.push({platform,arch,format,name:want.name,sha256:want.sha256,sameVersionSelection:true,automaticUpdate:automatic});
    }
  }
  fs.writeFileSync(path.join(ROOT,'catalogue-verification.json'),JSON.stringify({ok:true,source:plan.source,results},null,2)+'\n');
}
async function publish(){
  const {plan,gh,api,boundaries}=runtime(),stage=path.join(ROOT,'assets');
  const original=JSON.parse(fs.readFileSync(path.join(ROOT,'original-release.json'),'utf8'));
  validateExisting(plan,boundaries());verifyRelease(stage);
  const notes=fs.readFileSync(path.join(ROOT,'notes.md'),'utf8');assert.equal(bodyHash(notes),plan.notesSha256);
  const expected=names().map(name=>{const bytes=fs.readFileSync(path.join(stage,name));return {name,size:bytes.length,sha256:hash(bytes)};});
  const uploads=path.join(ROOT,'uploads');fs.mkdirSync(uploads);
  for(const want of expected){
    const temporary=stagedName(plan,want.name);if(temporary===plan.android.stagingName)continue;
    const filename=path.join(uploads,temporary);fs.linkSync(path.join(stage,want.name),filename);
    gh(['release','upload',TAG,filename,'--repo',REPO]);
  }
  const before=boundaries(),staged=[];
  assert.equal(bodyHash(before.body),plan.previousNotesSha256);
  assert.deepEqual(before.assets.map(a=>a.name).sort(),[...names(),...names().map(n=>stagedName(plan,n))].sort());
  for(const old of plan.previousAssets){const actual=before.assets.find(a=>a.id===old.id);assert.ok(actual);matches(actual,old);}
  for(const want of expected){
    const asset=before.assets.find(a=>a.name===stagedName(plan,want.name));assert.ok(asset);matches(asset,want,asset.name);
    staged.push({...asset,canonical:want.name});
  }
  const setBody=body=>{
    const r=boundaries();assert.ok([plan.previousNotesSha256,plan.notesSha256].includes(bodyHash(r.body)));
    api('/releases/'+plan.releaseId,{body,prerelease:true,make_latest:'false'});
  };
  await replaceAssets({plan,original:plan.previousAssets,staged,expected,
    get:id=>api('/releases/assets/'+id),rename:(id,name)=>api('/releases/assets/'+id,{name}),
    remove:id=>gh(['api','--method','DELETE','repos/'+REPO+'/releases/assets/'+id]),
    save:journal=>fs.writeFileSync(path.join(ROOT,'hotfix-journal.json'),JSON.stringify(journal,null,2)+'\n'),
    restoreBody:()=>setBody(original.body),
    verify:async()=>{
      const release=boundaries();
      for(const want of expected){const asset=release.assets.find(a=>a.name===want.name);assert.ok(asset);matches(asset,want);}
      const readback=path.join(ROOT,'readback');fs.mkdirSync(readback);
      gh(['release','download',TAG,'--repo',REPO,'--dir',readback,...expected.flatMap(a=>['--pattern',a.name])]);
      verifyRelease(readback);
      for(const want of expected)assert.equal(hash(fs.readFileSync(path.join(readback,want.name))),want.sha256);
      setBody(notes);await catalogue(plan,expected);boundaries();
    }});
  const release=boundaries();assert.deepEqual(release.assets.map(a=>a.name).sort(),names());
  assert.equal(bodyHash(release.body),plan.notesSha256);
  const result={ok:true,release:release.html_url,source:plan.source,publicationSource:process.env.GITHUB_SHA,
    fullHostedReadback:true,signatureVerified:true,sameVersionSelection:true,mainUnchanged:true,tagUnchanged:true,
    stableUnchanged:true,assets:expected};
  fs.writeFileSync(path.join(ROOT,'verification.json'),JSON.stringify(result,null,2)+'\n');
  console.log(JSON.stringify({ok:true,assets:expected.length,publicUpdateChoices:10,tagUnchanged:true,stableUnchanged:true}));
}
if(require.main===module){
  const action=process.argv[2];Promise.resolve().then(()=>{
    if(action==='prepare')return prepare();if(action==='publish')return publish();throw Error('Expected prepare or publish');
  }).catch(error=>{console.error(error.message);process.exitCode=1;});
}
module.exports={validateExisting,replaceAssets,stagedName,backupName,bodyHash};
