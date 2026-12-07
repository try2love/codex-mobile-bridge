'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const {readApplicationIdentity}=require('../desktop/shared/application-identity.cjs');
const {writeIdentity}=require('../scripts/finalize-desktop-package.cjs');

test('packaged identity follows the final build override, independently of source product and display name',t=>{
  const root=fs.mkdtempSync(path.resolve(__dirname,'../.tmp/app-identity-'));
  t.after(()=>fs.rmSync(root,{recursive:true,force:true}));
  const resources=path.join(root,'resources');fs.mkdirSync(resources);
  fs.writeFileSync(path.join(root,'package.json'),JSON.stringify({build:{appId:'example.bridge.production'}}));
  assert.equal(readApplicationIdentity({packaged:false,root}).appId,'example.bridge.production');
  for(const id of ['example.bridge.review','example.bridge.next-test']){
    writeIdentity({appOutDir:root,electronPlatformName:'win32',packager:{appInfo:{id,productFilename:'Same visible name'}}});
    assert.equal(readApplicationIdentity({packaged:true,resources,root}).appId,id);
    for(const name of ['icon.ico','icon-dark.ico'])assert.deepEqual(fs.readFileSync(path.join(resources,'icons',name)),fs.readFileSync(path.join(__dirname,'../desktop/assets',name)));
  }
  fs.unlinkSync(path.join(resources,'application-identity.json'));
  assert.throws(()=>readApplicationIdentity({packaged:true,resources,root}));
  for(const value of [{},{appId:''},{appId:'bad identity'},{appId:'x'.repeat(129)}]){
    fs.writeFileSync(path.join(resources,'application-identity.json'),JSON.stringify(value));
    assert.throws(()=>readApplicationIdentity({packaged:true,resources,root}),/identity/);
  }
});
