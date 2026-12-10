#!/usr/bin/env node
'use strict';
const fs=require('node:fs');
const path=require('node:path');
const {icons}=require('../web/shared/process-icons.js');
const directory=path.resolve(__dirname,'../assets/process-icons');
const attributes='fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"';
const escape=value=>String(value).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('"','&quot;');
const entries=Object.entries(icons),files=new Map();
for(const [key,icon] of entries)files.set(key+'.svg',`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" ${attributes}><title>${escape(icon.label)}</title><path d="${icon.path}"/></svg>\n`);
const rows=Math.ceil(entries.length/3),height=100+rows*64;
const cells=entries.map(([key,icon],index)=>{
  const x=28+(index%3)*300,y=88+Math.floor(index/3)*64;
  return `<g transform="translate(${x} ${y})"><text y="5" font-size="12" fill="#777c85">${String(icon.number).padStart(2,'0')}</text><svg x="32" y="-15" width="28" height="28" viewBox="0 0 24 24" ${attributes}><path d="${icon.path}"/></svg><text x="74" y="5" font-size="16">${escape(icon.label)}</text></g>`;
});
files.set('catalog.svg',`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 944 ${height}" width="944" height="${height}"><rect width="944" height="${height}" fill="white"/><g fill="#292d35" color="#505563" font-family="system-ui, -apple-system, 'PingFang SC', sans-serif"><text x="28" y="38" font-size="24" font-weight="600">中间过程图标</text>${cells.join('')}</g></svg>\n`);
if(process.argv.includes('--check')){
  const stale=[...files].filter(([name,content])=>!fs.existsSync(path.join(directory,name))||fs.readFileSync(path.join(directory,name),'utf8')!==content).map(([name])=>name);
  const extra=fs.existsSync(directory)?fs.readdirSync(directory).filter(name=>name.endsWith('.svg')&&!files.has(name)):[];
  if(stale.length||extra.length)throw Error('Process SVGs need regeneration: '+[...stale,...extra].join(', '));
  console.log(`${entries.length} process icons and catalog match the source.`);
}else{
  fs.mkdirSync(directory,{recursive:true});
  for(const [name,content] of files)fs.writeFileSync(path.join(directory,name),content);
  console.log(`Exported ${entries.length} process icons and catalog.`);
}
