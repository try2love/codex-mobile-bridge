'use strict';
// Assemble locally signed mobile files alongside the CI desktop artifacts, then:
// node scripts/release-assets.cjs verify <artifact-dir> --write-checksums
// Download the complete draft and run verify again without --write-checksums.
const fs=require('node:fs'),path=require('node:path');
const {createHash, verify} = require('node:crypto');
const {targets, packageNames} = require('./assemble-rust-release.cjs');
const {readSidecar} = require('./package-rust-update-manifest.cjs');
const {downloadPayload, windowsInstallerPayload} = require('./sign-rust-update.cjs');
const {version} = require('../package.json');
const publicKey = fs.readFileSync(path.join(__dirname, '../desktop/features/updates/update-public-key.pem'));
const download = 'bridge-rust-update.json';
const install = 'bridge-rust-windows-install.json';
const digest = file => createHash('sha256').update(fs.readFileSync(file)).digest('hex');

function releaseAssetNames(v = version) {
  const packages = targets.flatMap(target => packageNames(target, v));
  const mobile = ['Android.apk', 'iOS-unsigned.ipa', 'iOS-source.zip', 'HarmonyOS-unsigned.hap', 'HarmonyOS-source.zip'];
  return [
    ...packages.flatMap(name => [name, name + '.sha256']), download, install,
    ...mobile.map(name => 'Codex-Mobile-Bridge-' + v + '-' + name),
  ].sort();
}

function signedPayload(directory, name, key) {
  const file = path.join(directory, name);
  if (fs.lstatSync(file).size > 256 * 1024) throw Error('Oversized signature envelope: ' + name);
  const envelope = JSON.parse(fs.readFileSync(file, 'utf8'));
  const bytes = Buffer.from(envelope.payload, 'base64');
  if (!verify(null, bytes, key, Buffer.from(envelope.signature, 'base64'))) throw Error('更新清单签名无效: ' + name);
  return bytes;
}

function verifyPackages(directory, key) {
  for (const arch of ['x64', 'arm64']) {
    const name = 'bridge-cli-linux-' + arch + '.tar.gz';
    readSidecar(path.join(directory, name), name);
  }
  const payload = signedPayload(directory, download, key);
  const notes = JSON.parse(payload).notes;
  if (!payload.equals(downloadPayload(directory, notes))) throw Error('Signed update asset mismatch');
  if (!signedPayload(directory, install, key).equals(windowsInstallerPayload(directory))) {
    throw Error('Signed Windows installer mismatch');
  }
}
function currentReleaseNotes(text,v=version){
  const escaped=v.replace(/[.*+?^${}()|[\]\\]/g,'\\$&');
  const heading=new RegExp(`^## v${escaped}(?:[ \\t].*)?$`,'m').exec(text);
  if(!heading)throw Error(`Missing release notes for v${v}.`);
  const remainder=text.slice(heading.index),next=remainder.slice(heading[0].length).search(/^## /m);
  return (next<0?remainder:remainder.slice(0,heading[0].length+next)).replace(/\s*---\s*$/,'').trim()+'\n';
}
function writeChecksums(directory){
  const names=fs.readdirSync(directory).filter(name => name !== 'SHA256SUMS.txt').sort();
  const sums=names.map(name=>digest(path.join(directory,name))+'  '+name);
  fs.writeFileSync(path.join(directory,'SHA256SUMS.txt'),sums.join('\n')+'\n');
}
function verifyRelease(directory,{write=false,key=publicKey}={}){
  const names=releaseAssetNames(),actual=fs.readdirSync(directory).filter(name => name !== 'SHA256SUMS.txt').sort();
  if(JSON.stringify(actual)!==JSON.stringify(names))throw Error('Release assets are incomplete or unexpected. Required: '+names.join(', '));
  for(const name of names){
    const stat=fs.lstatSync(path.join(directory,name));
    if(!stat.isFile()||stat.size===0)throw Error('Release asset must be a nonempty regular file: '+name);
  }
  verifyPackages(directory, key);
  if(write)writeChecksums(directory);
  const lines=fs.readFileSync(path.join(directory,'SHA256SUMS.txt'),'utf8').trim().split('\n');
  const checked=new Set();
  for(const line of lines){
    const match=/^([a-f0-9]{64})  ([^/\\\r\n]+)$/.exec(line);
    if(!match||!names.includes(match[2])||checked.has(match[2]))throw Error('Unexpected or duplicate checksum entry.');
    if(digest(path.join(directory,match[2]))!==match[1])throw Error('Checksum mismatch: '+match[2]);
    checked.add(match[2]);
  }
  if(checked.size!==names.length)throw Error('Checksums do not cover every release asset.');
  return {version,assets:names.length,checksums:checked.size};
}
if(require.main===module){
  const [command,input,output]=process.argv.slice(2);
  if(command==='notes'&&input&&output){
    const notes=currentReleaseNotes(fs.readFileSync(input,'utf8'));
    fs.mkdirSync(path.dirname(output),{recursive:true});fs.writeFileSync(output,notes);
  }else if(command==='verify'&&input&&(!output||output==='--write-checksums')){
    console.log(JSON.stringify(verifyRelease(input,{write:output==='--write-checksums'})));
  }else throw Error('Usage: release-assets.cjs notes <notes-file> <output-file> | verify <artifact-dir> [--write-checksums]');
}
module.exports={releaseAssetNames,currentReleaseNotes,writeChecksums,verifyRelease};
