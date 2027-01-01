'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {createHash}=require('node:crypto');
const {releaseAssetNames}=require('../scripts/preview-release-assets.cjs');
const {validateExisting,replaceAssets,stagedName,backupName,bodyHash}=require('../scripts/publish-preview-hotfix.cjs');
const hash=text=>createHash('sha256').update(text).digest('hex');
function fixture(){
  const names=[...releaseAssetNames('2.2.3-preview.4'),'SHA256SUMS.txt'].sort();
  const original=names.map((name,index)=>({id:index+1,name,size:100+index,digest:'sha256:'+hash('old '+name),state:'uploaded'}));
  const plan={hotfix:true,tag:'v2.2.3-preview.4',releaseId:123,source:'a'.repeat(40),tagSource:'b'.repeat(40),
    previousAssets:original,previousNotesSha256:bodyHash('Original notes\n')};
  const expected=names.map((name,index)=>({name,size:200+index,sha256:hash('new '+name)}));
  const staged=expected.map((want,index)=>({id:101+index,name:stagedName(plan,want.name),canonical:want.name,
    size:want.size,digest:'sha256:'+want.sha256,state:'uploaded'}));
  const android=expected.find(w=>w.name.endsWith('-Android.apk'));
  plan.android={...android,stagingName:stagedName(plan,android.name)};
  const release={id:123,tag_name:plan.tag,target_commitish:plan.tagSource,draft:false,prerelease:true,
    body:'Original notes\n',assets:[...original,staged.find(a=>a.canonical===android.name)]};
  const rows=new Map([...original,...staged].map(a=>[a.id,{...a}])),events=[],journals=[];
  let restored=false,verified=false;
  const options={plan,original,staged,expected,get:async id=>({...rows.get(id)}),
    rename:async(id,name)=>{assert.ok(![...rows.values()].some(a=>a.id!==id&&a.name===name));rows.get(id).name=name;events.push(['rename',id,name]);},
    remove:async id=>{assert.equal(verified,true);events.push(['delete',id]);rows.delete(id);},
    verify:async()=>{verified=true;events.push(['verify']);},restoreBody:async()=>{restored=true;},
    save:value=>journals.push(JSON.parse(JSON.stringify(value)))};
  return {plan,release,original,staged,expected,rows,events,journals,options,get restored(){return restored;}};
}
test('existing release guard accepts only its original assets plus the exact staged Android file',()=>{
  const f=fixture();validateExisting(f.plan,f.release);
  for(const change of [
    r=>{r.target_commitish='c'.repeat(40);},r=>{r.draft=true;},r=>{r.prerelease=false;},
    r=>{r.body='Another editor changed the notes';},r=>{r.assets[0].digest='sha256:'+'c'.repeat(64);},
    r=>{r.assets.pop();},r=>{r.assets.push({id:999,name:'unexpected.zip'});},
    r=>{r.assets.at(-1).size+=1;},
  ]){
    const release=JSON.parse(JSON.stringify(f.release));change(release);
    assert.throws(()=>validateExisting(f.plan,release));
  }
});
test('publishing swaps packages before checksums and manifest, then verifies before deleting old IDs',async()=>{
  const f=fixture();await replaceAssets(f.options);
  assert.deepEqual(f.events.filter(e=>e[0]==='rename').slice(-4).map(e=>e[2]),[
    backupName(f.plan,'SHA256SUMS.txt'),'SHA256SUMS.txt',backupName(f.plan,'bridge-update.json'),'bridge-update.json']);
  const verification=f.events.findIndex(e=>e[0]==='verify');
  assert.ok(f.events.every((e,i)=>e[0]!=='delete'||i>verification));
  assert.deepEqual([...f.rows.values()].map(a=>a.name).sort(),f.expected.map(a=>a.name).sort());
  assert.ok([...f.rows.keys()].every(id=>id>=101));assert.equal(f.restored,false);
  assert.equal(f.journals.at(-1).phase,'complete');
});
for(const target of ['Codex-Mobile-Bridge-2.2.3-preview.4-Windows-x64.zip','bridge-update.json']){
  for(const ambiguous of [false,true])test(`failed ${target} rename restores original IDs, including unknown completion=${ambiguous}`,async()=>{
    const f=fixture(),rename=f.options.rename;let failed=false;
    f.options.rename=async(id,name)=>{
      if(!failed&&name===target&&id>=101){failed=true;if(ambiguous)await rename(id,name);throw Error('transport interrupted');}
      await rename(id,name);
    };
    await assert.rejects(replaceAssets(f.options),/transport interrupted/);
    for(const old of f.original)assert.deepEqual(f.rows.get(old.id),old);
    for(const next of f.staged)assert.equal(f.rows.get(next.id).name,next.name);
    assert.ok(f.restored);assert.ok(!f.events.some(e=>e[0]==='delete'));assert.equal(f.journals.at(-1).phase,'rolled-back');
  });
}
test('a failed public readback restores every original package and notes without deleting recovery assets',async()=>{
  const f=fixture();f.options.verify=async()=>{throw Error('public digest mismatch');};
  await assert.rejects(replaceAssets(f.options),/public digest mismatch/);
  for(const old of f.original)assert.deepEqual(f.rows.get(old.id),old);
  assert.ok(f.restored);assert.ok(!f.events.some(e=>e[0]==='delete'));
});
test('cleanup failure keeps verified new assets rather than attempting rollback after old bytes were removed',async()=>{
  const f=fixture(),remove=f.options.remove;let calls=0;
  f.options.remove=async id=>{if(++calls===2)throw Error('cleanup unavailable');await remove(id);};
  await assert.rejects(replaceAssets(f.options),/cleanup unavailable/);
  for(const next of f.staged)assert.equal(f.rows.get(next.id).name,next.canonical);
  assert.equal(f.restored,false);assert.equal(f.journals.at(-1).phase,'verified');assert.equal(f.journals.at(-1).removed.length,1);
});
