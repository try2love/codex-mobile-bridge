'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {EventEmitter}=require('node:events');
const fs=require('node:fs');
const path=require('node:path');
const {createIconTheme}=require('../desktop/shell/icons.cjs');
const readAsset=file=>fs.readFileSync(path.join(__dirname,'..',file));

function fixture(platform){
  const nativeTheme=new EventEmitter();
  nativeTheme.shouldUseDarkColors=false;
  nativeTheme.shouldUseDarkColorsForSystemIntegratedUI=false;
  const windows=[],trays=[],docks=[],details=[];
  let window={isDestroyed:()=>false,setIcon:icon=>windows.push(icon),setAppDetails:value=>details.push(value)};
  const nativeImage={createFromPath:filename=>({filename,template:false,setTemplateImage(value){this.template=value;}})};
  const theme=createIconTheme({platform,nativeTheme,nativeImage,assetsDir:'assets',shellAssetsDir:'unpacked',getAppId:()=> 'example.bridge.review',
    app:{dock:{setIcon:icon=>docks.push(icon)}},getWindow:()=>window,getTray:()=>({setIcon:icon=>trays.push(icon)})});
  return {nativeTheme,theme,windows,trays,docks,details,close(){window=null;}};
}

test('Windows window follows app appearance while taskbar and tray follow the shell',()=>{
  const f=fixture('win32');f.theme.start();
  for(const [app,shell] of [[true,false],[true,true],[false,true],[false,false]]){
    f.nativeTheme.shouldUseDarkColors=app;
    f.nativeTheme.shouldUseDarkColorsForSystemIntegratedUI=shell;f.nativeTheme.emit('updated');
    assert.equal(path.basename(f.windows.at(-1)),app?'icon-dark.ico':'icon.ico');
    assert.equal(path.basename(f.trays.at(-1)),shell?'icon-dark.ico':'icon.ico');
    assert.deepEqual(f.details.at(-1),{appId:'example.bridge.review',appIconPath:path.join('unpacked',shell?'icon-dark.ico':'icon.ico'),appIconIndex:0});
  }
  f.theme.dispose();
});

test('macOS updates the Dock while retaining a system-tinted menu bar template',()=>{
  const f=fixture('darwin');f.theme.start();
  assert.equal(path.basename(f.docks.at(-1).filename),'icon.png');
  const template=f.trays.at(-1);assert.equal(template.template,true);
  f.nativeTheme.shouldUseDarkColors=true;f.nativeTheme.emit('updated');
  assert.equal(path.basename(f.docks.at(-1).filename),'icon-dark.png');
  assert.equal(f.trays.at(-1),template);assert.equal(f.windows.length,0);
  f.nativeTheme.shouldUseDarkColors=false;f.nativeTheme.emit('updated');
  assert.equal(path.basename(f.docks.at(-1).filename),'icon.png');
  f.theme.dispose();
});

test('older system-theme APIs fall back and late events after disposal do not touch native UI',()=>{
  const f=fixture('win32');delete f.nativeTheme.shouldUseDarkColorsForSystemIntegratedUI;
  f.nativeTheme.shouldUseDarkColors=true;f.theme.start();f.theme.start();
  assert.equal(f.nativeTheme.listenerCount('updated'),1);
  assert.equal(path.basename(f.theme.windowIcon()),'icon-dark.ico');
  f.close();f.nativeTheme.shouldUseDarkColors=false;f.nativeTheme.emit('updated');
  assert.equal(path.basename(f.trays.at(-1)),'icon.ico');
  const count=f.trays.length;f.theme.dispose();f.nativeTheme.emit('updated');
  assert.equal(f.nativeTheme.listenerCount('updated'),0);assert.equal(f.trays.length,count);
});

test('product demos reuse the current light icons and resolve the web icon within the demo',()=>{
  assert.deepEqual(readAsset('site/demo-product/desktop/assets/icon.png'),readAsset('desktop/assets/icon.png'));
  assert.deepEqual(readAsset('site/demo-product/web/icon.png'),readAsset('web/icon.png'));
  const manifest=JSON.parse(readAsset('site/demo-product/web/manifest.webmanifest'));
  const location='https://example.test/project/demo-product/web/manifest.webmanifest';
  assert.equal(new URL(manifest.icons[0].src,location).pathname,'/project/demo-product/web/icon.png');
});

test('HarmonyOS uses the same layers in both resource scopes and the light icon at launch',()=>{
  const appMedia='mobile/harmony/AppScope/resources/base/media';
  const entryMedia='mobile/harmony/entry/src/main/resources/base/media';
  for(const layer of ['background','foreground']){
    assert.deepEqual(readAsset(`${appMedia}/${layer}.png`),readAsset(`${entryMedia}/${layer}.png`));
  }
  assert.deepEqual(readAsset(`${entryMedia}/startIcon.png`),readAsset('desktop/assets/icon.png'));
});
