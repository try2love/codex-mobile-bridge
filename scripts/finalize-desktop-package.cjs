'use strict';
const fs=require('node:fs'),path=require('node:path');
const verifyQR=require('./verify-packaged-qr.cjs');
const {applicationId}=require('../desktop/shared/application-identity.cjs');

function writeIdentity(context){
  const info=context.packager.appInfo;
  const resources=context.electronPlatformName==='darwin'
    ?path.join(context.appOutDir,`${info.productFilename}.app`,'Contents','Resources')
    :path.join(context.appOutDir,'resources');
  fs.writeFileSync(path.join(resources,'application-identity.json'),JSON.stringify({appId:applicationId(info.id)})+'\n');
  // Windows Shell cannot load an icon through Electron's virtual ASAR filesystem.
  if(context.electronPlatformName==='win32'){
    const directory=path.join(resources,'icons');fs.mkdirSync(directory,{recursive:true});
    for(const name of ['icon.ico','icon-dark.ico'])fs.copyFileSync(path.join(__dirname,'../desktop/assets',name),path.join(directory,name));
  }
}
module.exports=async context=>{await verifyQR(context);writeIdentity(context);};
module.exports.writeIdentity=writeIdentity;
