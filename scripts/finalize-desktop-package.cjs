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
}
module.exports=async context=>{await verifyQR(context);writeIdentity(context);};
module.exports.writeIdentity=writeIdentity;
