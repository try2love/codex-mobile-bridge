'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const {stripTypeScriptTypes}=require('node:module');
const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/pages/Index.ets','utf8');
function fixture(){
 const files=new Map(),sources=new Map(),closed=[],removed=[];let serial=0,valid=true;
 const fileIo={OpenMode:{READ_ONLY:0},
  async open(uri){if(!sources.has(uri))throw Error('permission');return {fd:uri};},
  async stat(fd){return {size:sources.get(fd),isFile:()=>true};},
  async mkdir(){},async copyFile(fd,path){files.set(path,sources.get(fd));},async close(file){closed.push(file.fd);},
  unlinkSync(path){removed.push(path);files.delete(path);},rmdirSync(){}};
 const statfs={getFreeSizeSync:()=>100*1024*1024};
 const context=vm.createContext({fileIo,statfs,util:{generateRandomUUID:()=>String(++serial)}});
 const methods=source.slice(source.indexOf('  private cleanupStagedUploads'),source.indexOf('  private toast'))+
  source.slice(source.indexOf('  private showWebDialog'),source.indexOf('  private async connect'));
 vm.runInContext(stripTypeScriptTypes('class Picker { '+methods+' };globalThis.Picker=Picker;'),context);
 const picker=new context.Picker();picker.stagedUploads=[];
 picker.guard={generation:1,accepts:()=>valid};picker.controller={getUrl:()=> 'https://gateway.example'};
 return {picker,fileIo,statfs,files,sources,closed,removed,invalidate:()=>{valid=false;}};
}
test('Harmony picker preserves names, closes source handles and leaves earlier selections readable',async()=>{
 const f=fixture();f.sources.set('file://docs/report%20%E4%B8%AD%E6%96%87.txt',12);
 const first=await f.picker.stageSelectedUploads({cacheDir:'/cache'},[...f.sources.keys()]);
 assert.match(first.chosen[0],/\/report 中文\.txt$/);f.picker.stagedUploads.push(...first.copied);
 const second=await f.picker.stageSelectedUploads({cacheDir:'/cache'},[...f.sources.keys()]);
 assert.equal(f.files.has(first.chosen[0]),true);assert.notEqual(first.chosen[0],second.chosen[0]);assert.equal(f.closed.length,2);
 f.picker.cleanupStagedUploads(second.copied);assert.equal(f.files.has(first.chosen[0]),true);
 f.picker.cleanupStagedUploads();assert.equal(f.files.size,0);
});
test('Harmony generic picker accepts files above the old chat cap, bounds disk space and cleans failed copies',async()=>{
 const f=fixture();f.sources.set('file://docs/large.txt',21*1024*1024);
 const result=await f.picker.stageSelectedUploads({cacheDir:'/cache'},[...f.sources.keys()]);assert.equal(result.chosen.length,1);
 f.picker.cleanupStagedUploads(result.copied);f.statfs.getFreeSizeSync=()=>20*1024*1024;
 await assert.rejects(f.picker.stageSelectedUploads({cacheDir:'/cache'},[...f.sources.keys()]),/文件大小/);
 assert.equal(f.files.size,0);assert.equal(f.closed.length,2);
 f.sources.set('file://docs/small.txt',10);f.fileIo.copyFile=async(fd,path)=>{f.files.set(path,4);throw Error('disk full');};
 await assert.rejects(f.picker.stageSelectedUploads({cacheDir:'/cache'},['file://docs/small.txt']),/无法读取附件/);
 assert.equal(f.files.size,0);assert.equal(f.closed.length,3);
});
test('Harmony dialogs settle cancellation after synchronous failure and after navigation',async()=>{
 const f=fixture();let confirmed=0,cancelled=0,finish;
 f.picker.getUIContext=()=>({getPromptAction:()=>({showDialog(){throw Error('no window');}})});
 f.picker.showWebDialog('https://gateway.example','标题','问题',true,()=>confirmed++,()=>cancelled++);
 assert.equal(cancelled,1);assert.equal(confirmed,0);
 f.picker.getUIContext=()=>({getPromptAction:()=>({showDialog:()=>new Promise(resolve=>{finish=resolve;})})});
 f.picker.showWebDialog('https://gateway.example','标题','问题',true,()=>confirmed++,()=>cancelled++);
 f.invalidate();finish({index:1});await new Promise(setImmediate);
 assert.equal(cancelled,2);assert.equal(confirmed,0);
});
