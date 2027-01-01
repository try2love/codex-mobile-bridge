'use strict';
const standard=require('./playwright.config.cjs');
module.exports={...standard,webServer:undefined,testMatch:['ssh-terminal.spec.cjs'],
  outputDir:require('node:path').resolve(__dirname,'../../.tmp/ssh-terminal-browser'),
  reporter:[['list'],['json',{outputFile:require('node:path').resolve(__dirname,'../../.tmp/ssh-terminal-browser-report.json')}]],
  timeout:90000};
