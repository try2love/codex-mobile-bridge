import assert from 'node:assert/strict';
import {mkdir,mkdtemp,readFile,realpath,rm,stat,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {apply} from '../bridge/clients/deepseek/host.mjs';

await mkdir('.tmp',{recursive:true});
const folder=await mkdtemp(join('.tmp','dsh-project-directory-'));
const endpoint=join(folder,'endpoint.json'),configPath=join(folder,'config.json');
await writeFile(configPath,JSON.stringify({token:'project-fixture',endpoint}));
const calls=[],disposers=[],workspaces=[];
const ctx={profileContext:{runtimeVersion:'0.4.0-rc.2'},
  sessionController:{list:async()=>({items:workspaces.flatMap(workspace=>workspace.sessionIds.map(sessionId=>({sessionId,cwd:workspace.directory,running:false})))}),
    create:async value=>{calls.push(value);const workspace=workspaces.find(row=>row.id===value.workspaceId);assert.ok(workspace,'Native project creation must include workspaceId');workspace.sessionIds.push(value.sessionId);return {sessionId:value.sessionId};},
    rename:async value=>calls.push(value),
    selectModel:async value=>{calls.push({selection:value});return {selected:{provider:value.provider,model:value.model,reasoningEffort:value.reasoningEffort}};},
    prompt:async()=>{throw Error('Project creation must not call a model');}},
  workspaceRegistry:{list:()=>workspaces,
    environments:{mainDirectory:id=>workspaces.find(row=>row.defaultEnvironmentId===id).directory},
    resolveByPath:async path=>workspaces.find(row=>row.directory===path),
    create:async path=>{const row={id:'native-workspace',defaultEnvironmentId:'native-env',directory:path,title:'Project',sessionIds:[]};workspaces.push(row);return row;}},
  on:()=>{},effect:setup=>disposers.push(setup()),
};
await apply(ctx,{configPath});
const {port}=JSON.parse(await readFile(endpoint,'utf8'));
const request=async(action,body={})=>fetch(`http://127.0.0.1:${port}/mobile`,{
  method:'POST',headers:{Authorization:'Bearer project-fixture','Content-Type':'application/json'},
  body:JSON.stringify({action,body:{revision:15,...body}}),
});
try{
  assert.deepEqual((await(await request('projects')).json()).projects,[]);
  assert.equal(calls.length,0);
  const projectPath=join(folder,'new-project');await mkdir(projectPath);
  const cwd=await realpath(projectPath),identity=await stat(cwd);
  const projectDirectory={cwd,device:identity.dev,inode:identity.ino};
  const created=await request('create',{id:'explicit-project',title:'New project',projectDirectory});
  assert.equal(created.status,200);
  assert.deepEqual(calls,[{sessionId:'session-explicit-project',workspaceId:'native-workspace'},{sessionId:'session-explicit-project',title:'New project'}]);
  assert.equal(workspaces.length,1);
  assert.equal(workspaces[0].directory,cwd);
  assert.deepEqual(workspaces[0].sessionIds,['session-explicit-project']);
  assert.equal((await(await request('projects')).json()).projects[0].workspaceId,'native-workspace');
  await request('create',{id:'same-project',projectDirectory});
  assert.equal(workspaces.length,1,'A second chat reuses the native workspace');
  assert.deepEqual(workspaces[0].sessionIds,['session-explicit-project','session-same-project']);
  const selectionStart=calls.length;
  const selected=await request('create',{id:'selected-model',projectDirectory,model:'fixture-provider/fixture-model',effort:'low',manualModel:true,manualEffort:true});
  assert.equal(selected.status,200);assert.deepEqual(calls.slice(selectionStart),[
    {sessionId:'session-selected-model',workspaceId:'native-workspace'},
    {selection:{sessionId:'session-selected-model',provider:'fixture-provider',model:'fixture-model',reasoningEffort:'low'}}]);
  const before=calls.length;
  // NTFS inode values can exceed Number.MAX_SAFE_INTEGER, so +1 may be unchanged.
  const changedInode=identity.ino===0?1:identity.ino*2;
  assert.notEqual(changedInode,identity.ino);
  assert.equal((await request('create',{id:'changed-directory',projectDirectory:{...projectDirectory,inode:changedInode}})).status,400);
  assert.equal((await request('create',{id:'missing-directory',projectDirectory:{...projectDirectory,cwd:join(cwd,'missing')}})).status,400);
  assert.equal(calls.length,before);
}finally{
  for(const dispose of disposers.reverse())await dispose();
  await rm(folder,{recursive:true,force:true});
}
