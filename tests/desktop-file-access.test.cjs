'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path');
const {createFileAccess}=require('../desktop/shell/file-access.cjs');
function fixture(t,options={}){
  fs.mkdirSync(path.join(__dirname,'../.tmp'),{recursive:true});
  const dir=fs.mkdtempSync(path.join(__dirname,'../.tmp/file-access-'));
  t.after(()=>fs.rmSync(dir,{recursive:true,force:true}));
  const dialogs=[],opened=[];
  const value=createFileAccess({app:{isPackaged:true,getPath:()=>dir},getWindow:()=>({}),platform:'darwin',
    execPath:'/Applications/Bridge Review Test.app/Contents/MacOS/Bridge Review Test',
    dialog:{showMessageBox:async(_parent,config)=>{dialogs.push(config);return {response:1};}},
    shell:{openExternal:async url=>opened.push(url)},...options});
  return {value,dialogs,opened,marker:path.join(dir,'file-access-guidance.json')};
}
test('first visible launch offers guidance once; later choice never claims access',async t=>{
  const f=fixture(t);await f.value.show({automatic:true});await f.value.show({automatic:true});
  assert.equal(f.dialogs.length,1);assert.equal(f.opened.length,0);
  assert.match(f.dialogs[0].detail,/Bridge Review Test.app/);
  assert.deepEqual(JSON.parse(fs.readFileSync(f.marker)),{version:1});
  await f.value.show();assert.equal(f.dialogs.length,2);
});
test('explicit setup opens only the system privacy pane and duplicate calls share the dialog',async t=>{
  let finish,calls=0;const opened=[];
  const f=fixture(t,{dialog:{showMessageBox:()=>{calls++;return new Promise(resolve=>finish=resolve);}},shell:{openExternal:async url=>opened.push(url)}});
  const first=f.value.show();assert.equal(f.value.show(),first);assert.equal(calls,1);
  finish({response:0});await first;
  assert.deepEqual(opened,['x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles']);
});
test('failed settings launch remains retryable and does not record a completed guide',async t=>{
  const f=fixture(t,{dialog:{showMessageBox:async()=>({response:0})},shell:{openExternal:async()=>{throw Error('unavailable');}}});
  await assert.rejects(f.value.show(),/unavailable/);assert.equal(fs.existsSync(f.marker),false);
  await assert.rejects(f.value.show(),/unavailable/);
});
test('development and other platforms neither prompt nor write a marker',async t=>{
  for(const options of [{platform:'win32'},{platform:'linux'},{app:{isPackaged:false}}]){
    const f=fixture(t,options);await f.value.show({automatic:true});await f.value.show();
    assert.equal(f.dialogs.length,0);assert.equal(fs.existsSync(f.marker),false);
  }
});
