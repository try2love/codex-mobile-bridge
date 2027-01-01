'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path');
const {generateKeyPairSync,createHash}=require('node:crypto');
const {releaseAssetNames,currentReleaseNotes,writeChecksums,verifyRelease}=require('../scripts/release-assets.cjs');
const {createPublisher} = require('./fixtures/rust-release-publisher.cjs');
const {version} = require('../package.json');

function addPackage(directory, name, bytes) {
  const file = path.join(directory, name);
  fs.writeFileSync(file, bytes);
  const hash = createHash('sha256').update(bytes).digest('hex');
  fs.writeFileSync(file + '.sha256', hash + '  ' + name + '\n');
}

function fixture(t) {
  const parent = path.join(__dirname, '../.tmp');
  fs.mkdirSync(parent, {recursive: true});
  const root = fs.mkdtempSync(path.join(parent, 'release-assets-'));
  t.after(() => fs.rmSync(root, {recursive: true, force: true}));
  const directory = path.join(root, 'release');
  fs.mkdirSync(directory);
  for (const name of releaseAssetNames()) {
    if (name.endsWith('.sha256') || name.endsWith('.json')) continue;
    if (releaseAssetNames().includes(name + '.sha256')) addPackage(directory, name, 'fixture ' + name);
    else fs.writeFileSync(path.join(directory, name), 'fixture ' + name);
  }
  const {privateKey, publicKey, script} = createPublisher(root);
  const publisher = require(script);
  fs.writeFileSync(path.join(directory, 'bridge-rust-update.json'), publisher.signDownloads(directory, 'Release notes', privateKey));
  fs.writeFileSync(path.join(directory, 'bridge-rust-windows-install.json'), publisher.signWindowsInstaller(directory, privateKey));
  writeChecksums(directory);
  return {directory, key: publicKey};
}
test('current release notes preserve both languages and exclude historical entries',()=>{
  const text='## v2.0.0 · Release\n\nChinese\n### English\nEnglish\n\n---\n\n## v1.4.0\nOld';
  assert.equal(currentReleaseNotes(text,'2.0.0'),'## v2.0.0 · Release\n\nChinese\n### English\nEnglish\n');
  assert.throws(()=>currentReleaseNotes(text,'2.0.1'),/Missing release notes/);
  assert.throws(()=>currentReleaseNotes('## v2x0x0\nWrong','2.0.0'),/Missing release notes/);
});
test('a complete signed desktop/mobile release has 23 checksummed assets including HarmonyOS',t=>{
  const {directory,key}=fixture(t);
  assert.deepEqual(verifyRelease(directory,{key}),{version,assets:23,checksums:23});
  const sums=fs.readFileSync(path.join(directory,'SHA256SUMS.txt'),'utf8');
  for(const name of ['Android.apk','iOS-unsigned.ipa','iOS-source.zip','HarmonyOS-unsigned.hap','HarmonyOS-source.zip','bridge-rust-update.json','bridge-rust-windows-install.json'])assert.ok(sums.includes(name));
});
for(const suffix of ['HarmonyOS-unsigned.hap','HarmonyOS-source.zip'])test(`Harmony delivery requires intact ${suffix}`,t=>{
  const {directory,key}=fixture(t),file=path.join(directory,`Codex-Mobile-Bridge-${version}-${suffix}`);
  fs.appendFileSync(file,'changed');
  assert.throws(()=>verifyRelease(directory,{key}),/Checksum mismatch/);
  fs.unlinkSync(file);
  assert.throws(()=>verifyRelease(directory,{key,write:true}),/incomplete/);
});
test('desktop-only release cannot pass final verification or replace checksums',t=>{
  const {directory,key}=fixture(t),before=fs.readFileSync(path.join(directory,'SHA256SUMS.txt'),'utf8');
  fs.unlinkSync(path.join(directory,`Codex-Mobile-Bridge-${version}-Android.apk`));
  assert.throws(()=>verifyRelease(directory,{key,write:true}),/incomplete/);
  assert.equal(fs.readFileSync(path.join(directory,'SHA256SUMS.txt'),'utf8'),before);
});
test('checksum failures, missing coverage and duplicate entries are rejected',t=>{
  const {directory,key}=fixture(t),sumFile=path.join(directory,'SHA256SUMS.txt');
  const original=fs.readFileSync(sumFile,'utf8');
  const mobile=path.join(directory,`Codex-Mobile-Bridge-${version}-Android.apk`);
  fs.appendFileSync(mobile,'modified');
  assert.throws(()=>verifyRelease(directory,{key}),/Checksum mismatch/);
  assert.equal(verifyRelease(directory,{key,write:true}).assets,23);
  fs.writeFileSync(sumFile,fs.readFileSync(sumFile,'utf8').split('\n').slice(1).join('\n'));
  assert.throws(()=>verifyRelease(directory,{key}),/cover every/);
  fs.writeFileSync(sumFile,original+original.split('\n')[0]+'\n');
  fs.writeFileSync(mobile,'fixture '+path.basename(mobile));
  assert.throws(()=>verifyRelease(directory,{key}),/duplicate/);
});
test('recomputed checksums cannot conceal a changed desktop ZIP or wrong signing identity',t=>{
  const {directory,key}=fixture(t);
  assert.throws(()=>verifyRelease(directory,{key:generateKeyPairSync('ed25519').publicKey,write:true}),/签名/);
  addPackage(directory, 'bridge-desktop-macos-arm64.zip', 'modified');
  writeChecksums(directory);
  assert.throws(()=>verifyRelease(directory,{key,write:true}),/Signed update asset mismatch/);
});
for (const name of ['bridge-desktop-linux-x64.tar.gz', 'bridge-desktop-windows-x64.zip', 'Codex-Mobile-Bridge-' + version + '-Windows-x64-Setup.exe']) {
  test('changing ' + name + ' and both checksum files cannot replace the signed payload', t => {
    const {directory, key} = fixture(t);
    addPackage(directory, name, 'changed');
    writeChecksums(directory);
    assert.throws(() => verifyRelease(directory, {key, write: true}), /Signed .* mismatch/);
  });
}

test('both CLI checksums and the independent install authorization are required', t => {
  const {directory, key} = fixture(t);
  for (const arch of ['x64', 'arm64']) {
    const name = 'bridge-cli-linux-' + arch + '.tar.gz';
    fs.appendFileSync(path.join(directory, name), 'changed');
    assert.throws(() => verifyRelease(directory, {key, write: true}), /Checksum mismatch/);
    addPackage(directory, name, 'fixture ' + name);
  }
  fs.copyFileSync(path.join(directory, 'bridge-rust-update.json'), path.join(directory, 'bridge-rust-windows-install.json'));
  assert.throws(() => verifyRelease(directory, {key, write: true}), /installer mismatch/);
});
test('release workflow prepares a draft and uses the packaged signing identity',()=>{
  const workflow=fs.readFileSync(path.join(__dirname,'../.github/workflows/release.yml'),'utf8');
  assert.ok(workflow.includes('desktop/features/updates/update-public-key.pem'));
  assert.ok(workflow.includes('release-assets.cjs notes'));
  assert.ok(workflow.includes('--draft --title'));
  assert.ok(!workflow.includes('--draft=false'));
  assert.ok(!workflow.includes('inputs.publish'));
});
test('the desktop release signs only the pinned build and checks it before upload', () => {
  const yaml = require('js-yaml');
  const load = file => yaml.load(fs.readFileSync(path.join(__dirname, '../.github/workflows', file), 'utf8'));
  const desktop = load('desktop.yml');
  const release = load('release.yml');
  const assembly = desktop.jobs['rust-assembly'];
  assert.deepEqual(assembly.needs, ['rust-windows', 'rust-linux', 'rust-macos']);
  for (const name of [...assembly.needs, 'rust-windows-helper', 'rust-assembly']) {
    const steps = desktop.jobs[name].steps;
    assert.equal(steps.find(step => step.uses === 'actions/checkout@v4').with.ref, '${{ inputs.source_ref || github.sha }}');
    assert.doesNotMatch(JSON.stringify(steps), /UPDATE_SIGNING_KEY|setup-python|:legacy/);
  }
  const builds = assembly.steps.find(step => step.uses === 'actions/download-artifact@v4');
  assert.deepEqual(builds.with, {pattern: 'bridge-desktop-*-rust-build', 'merge-multiple': false, path: 'dist/rust-builds'});
  const assemble = assembly.steps.findIndex(step => step.run?.includes('assemble-rust-release.cjs'));
  const roundTrip = assembly.steps.findIndex(step => step.run?.includes('rust-release-publisher.cjs dist/rust-release'));
  const exportFiles = assembly.steps.findIndex(step => step.uses === 'actions/upload-artifact@v4');
  assert.ok(assemble > assembly.steps.indexOf(builds) && roundTrip > assemble && exportFiles > roundTrip);
  assert.equal(desktop.on.workflow_call.secrets, undefined);
  assert.equal(release.jobs.build.secrets, undefined);
  assert.equal(desktop.on.workflow_dispatch, null);
  assert.equal(assembly.if, undefined);
  assert.deepEqual(release.jobs.build.with, {source_ref: '${{ needs.validate.outputs.source_sha }}'});
  assert.deepEqual(release.jobs.release.needs, ['validate', 'rust-release', 'ios']);
  const assembled = release.jobs.release.steps.filter(step => step.uses === 'actions/download-artifact@v4');
  assert.deepEqual(assembled.map(step => step.with.name), ['bridge-rust-signed-release', 'mobile-iOS']);
  assert.doesNotMatch(JSON.stringify(release.jobs.release), /UPDATE_SIGNING_KEY|sign-update\.cjs/);
  const job = release.jobs['rust-release'];
  assert.equal(job.if, undefined);
  assert.equal(assembly.steps[exportFiles].with.path, 'dist/rust-release/*');
  assert.deepEqual(job.permissions, {contents:'read', actions:'read'});
  const download = job.steps.find(step => step.uses === 'actions/download-artifact@v4');
  assert.deepEqual(download.with, {name:'bridge-rust-release-input', path:'dist/rust-release'});
  const sign = job.steps.findIndex(step => step.env?.CMB_UPDATE_SIGNING_KEY);
  const verify = job.steps.findIndex(step => step.run?.includes('staged_rust_release_verifies_every_published_target'));
  const upload = job.steps.findIndex(step => step.uses === 'actions/upload-artifact@v4');
  assert.ok(sign > job.steps.indexOf(download) && verify > sign && upload > verify);
  assert.ok(job.steps[sign].run.includes('sign-rust-update.cjs dist/rust-release --windows-install'));
  assert.equal(job.steps[upload].with.name, 'bridge-rust-signed-release');
});

test('mobile Intel build and supplement keep the same archive and regression checks',()=>{
  const yaml=require('js-yaml'),load=name=>yaml.load(fs.readFileSync(path.join(__dirname,'../.github/workflows/'+name),'utf8'));
  const mobile=load('mobile.yml'),ci=load('tests.yml');
  assert.equal(mobile.on.workflow_dispatch.inputs.intel_fallback.default,false);
  assert.equal(mobile.on.workflow_dispatch.inputs.checks_only.default,false);
  assert.equal(mobile.jobs.ios.if,'inputs.checks_only != true');
  assert.equal(mobile.jobs.ios['runs-on'],'macos-15-intel');
  const supplement=mobile.jobs['mobile-update-tests'];
  assert.equal(supplement.if,'inputs.intel_fallback == true || inputs.checks_only == true');assert.equal(supplement['runs-on'],'macos-15-intel');
  assert.deepEqual(supplement.steps.filter(step=>step.uses==='actions/setup-java@v4'||step.run?.startsWith('cargo run --locked --quiet -p bridge-tools --bin test-')),
    ci.jobs['mobile-update-tests'].steps.filter(step=>step.uses==='actions/setup-java@v4'||step.run?.startsWith('cargo run --locked --quiet -p bridge-tools --bin test-')));
  for(const job of [mobile.jobs.ios,supplement]){
    const validation=job.steps.find(step=>step.name==='Validate frozen Intel supplement source');assert.ok(validation);
    assert.equal(validation.run,'cargo run --locked --quiet -p bridge-tools --bin prepare-upgrade-acceptance -- intel');
    assert.equal(validation.env.SOURCE_REF,'${{ inputs.source_ref }}');
    const checkout=job.steps.find(step=>step.uses==='actions/checkout@v4');
    assert.ok(checkout.with.ref.includes('inputs.source_ref'));
    assert.ok(job.steps.indexOf(validation)>job.steps.indexOf(checkout));
  }
  assert.ok(mobile.jobs.ios.steps.some(step=>/^cargo run --locked -p bridge-tools --bin build-mobile-ios$/m.test(step.run||'')));
  assert.ok(mobile.jobs.ios.steps.some(step=>step.run?.includes('node --test mobile/tests/*.test.cjs')&&step.run.includes('cargo test --locked -p bridge-tools --bin build-mobile-ios')));
});

test('publication requires the frozen main source for stable and keeps same-version patches preview-only',()=>{
  const yaml=require('js-yaml'),vm=require('node:vm');
  const workflow=yaml.load(fs.readFileSync(path.join(__dirname,'../.github/workflows/preview-patch-assets.yml'),'utf8'));
  const guard=workflow.jobs.publish.steps.find(step=>step.id==='guard').run;
  const code=guard.split("node - <<'JS'\n")[1].split('for(const sha of ')[0];
  const source='a'.repeat(40);
  const run=(version,overrides={})=>vm.runInNewContext(code,{process:{env:{GITHUB_REPOSITORY:'try2love/codex-mobile-bridge',RELEASE_PLAN:JSON.stringify({tag:'v'+version,source,main:source,...overrides})}},require:name=>name==='./package.json'?{version}:require(name)});
  assert.doesNotThrow(()=>run('2.2.3'));
  assert.throws(()=>run('2.2.3',{main:'b'.repeat(40)}));
  assert.throws(()=>run('2.2.3',{hotfix:true}));
  assert.throws(()=>run('2.2.3',{tag:'v2.2.3-preview.4'}));
  assert.doesNotThrow(()=>run('2.2.4'));
  assert.throws(()=>run('2.2.4',{main:'b'.repeat(40)}));
  assert.throws(()=>run('2.2.4',{hotfix:true}));
  assert.throws(()=>run('2.2.4',{tag:'v2.2.4-preview.5'}));
  assert.doesNotThrow(()=>run('2.2.5'));
  assert.throws(()=>run('2.2.5',{main:'b'.repeat(40)}));
  assert.throws(()=>run('2.2.5',{hotfix:true}));
  assert.throws(()=>run('2.2.5',{tag:'v2.2.4'}));
  assert.throws(()=>run('2.2.6'));
  assert.doesNotThrow(()=>run('2.2.4-preview.1',{main:'b'.repeat(40)}));
  assert.throws(()=>run('2.2.4-preview.1',{hotfix:true}));
  assert.doesNotThrow(()=>run('2.2.4-preview.2',{main:'b'.repeat(40)}));
  assert.throws(()=>run('2.2.4-preview.2',{hotfix:true}));
  assert.doesNotThrow(()=>run('2.2.4-preview.3',{main:'b'.repeat(40)}));
  assert.throws(()=>run('2.2.4-preview.3',{hotfix:true}));
  assert.doesNotThrow(()=>run('2.2.4-preview.4',{main:'b'.repeat(40)}));
  assert.throws(()=>run('2.2.4-preview.4',{hotfix:true}));
  assert.doesNotThrow(()=>run('2.2.4-preview.5',{main:'b'.repeat(40)}));
  assert.throws(()=>run('2.2.4-preview.5',{hotfix:true}));
  assert.throws(()=>run('2.2.4-preview.6'));
  assert.doesNotThrow(()=>run('2.2.3-preview.4',{hotfix:true,main:'b'.repeat(40)}));
  const publish=workflow.jobs.publish.steps.find(step=>step.name==='Assemble, verify remote readback and publish the approved release').run;
  assert.ok(publish.includes("stable?['--prerelease=false','--latest=true']:['--prerelease','--latest=false']"));
  assert.ok(publish.indexOf('verifyRelease(readback)')<publish.indexOf("gh(['release','edit'"));
});
