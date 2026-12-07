'use strict';
const fs=require('node:fs'),path=require('node:path');

function applicationId(value){
  if(typeof value!=='string'||!value||value.length>128||!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(value)){
    throw Error('Application identity is missing or invalid; rebuild this application.');
  }
  return value;
}
function readApplicationIdentity({packaged,resources,root}){
  const file=packaged?path.join(resources,'application-identity.json'):path.join(root,'package.json');
  const value=JSON.parse(fs.readFileSync(file,'utf8'));
  return {appId:applicationId(packaged?value.appId:value.build?.appId)};
}
module.exports={applicationId,readApplicationIdentity};
