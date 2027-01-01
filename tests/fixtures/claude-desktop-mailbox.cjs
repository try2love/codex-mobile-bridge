// Execute the exact Console source emitted by Rust against isolated native file APIs.
'use strict';
const assert = require('node:assert/strict');
const {webcrypto, randomUUID} = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const [workspace, profile, mode] = process.argv.slice(2);
const folder = path.join(profile, 'pending-uploads', randomUUID(), randomUUID());
const source = fs.readFileSync(0, 'utf8');
const session = {sessionId:'same-id', title:'Code history', cwd:workspace, isRunning:false, isArchived:false,
  pendingToolPermissions:[{requestId:'private',input:{name:'PRIVATE_INPUT'}}]};
const control=mode==='control';
if(control) Object.assign(session,{permissionMode:'default',model:'initial',pendingToolPermissions:[]});
const mutations=[];
let created, branch;
const descendant={...session,sessionId:'nested',spawnedFrom:{sessionId:session.sessionId}};
function record(method,...args){
  if(!control)process.exit(21);
  mutations.push([method,...args]);
  fs.writeFileSync(path.join(workspace,'mutations.json'),JSON.stringify(mutations));
}
const code = {
  async getAll() {return [session,control&&descendant,created,branch].filter(Boolean)},
  async getSession(id) {
    if(created && id===created.sessionId)return created;
    if(branch && id===branch.sessionId)return branch;
    if(id===descendant.sessionId)return descendant;
    assert.equal(id,session.sessionId);return session;
  },
  async getTranscript() {return control?[{type:'assistant',uuid:'reply',message:{content:'原版回复'}}]:[]},
  async forkSession(id,child,anchor) {
    assert.equal(id,session.sessionId);assert.equal(anchor,'reply');
    assert.match(child,/^local_[a-f0-9-]{36}$/);
    record('fork',child,anchor);
    branch={...session,sessionId:child};
    return {sessionId:child};
  },
  async archive(id,options) {
    assert.equal(id,session.sessionId);assert.equal(options.cleanupWorktree,false);
    assert.equal(session.isRunning,false);assert.equal(descendant.isRunning,false);
    record('archive',options.cleanupWorktree);
    session.isArchived=true;descendant.isArchived=true;
  },
  async unarchive(id) {
    assert.equal(id,session.sessionId);assert.equal(session.isArchived,true);
    record('unarchive');session.isArchived=false;
  },
  async getTranscriptTail(id, limit) {
    assert.equal(id,session.sessionId);assert.equal(limit,2);
    return {messages:[{type:'user',uuid:'question',message:{content:'问题'}},
      {type:'assistant',uuid:'reply',message:{content:[{type:'text',text:'原版回复'}]}}],hasMore:true};
  },
  async getTranscriptPage(id, cursor, limit) {
    assert.equal(cursor,'question');assert.equal(limit,2);assert.equal(id,session.sessionId);
    return {messages:[{type:'assistant',uuid:'earlier',message:{content:'较早记录'}}],hasMore:false,found:true};
  },
  async getContextUsageSummary() {return {totalTokens:12,rawMaxTokens:200}},
  async checkTrust(root) {assert.equal(root,workspace);return {trusted:true}},
  async readFileAtCwd(root,name) {
    assert.equal(root,workspace);assert.ok(['request.json','staged-ack.json'].includes(name));
    return {contents:fs.readFileSync(path.join(root,name),'utf8')};
  },
  async writeSessionFile(id,name,text) {
    assert.notEqual(mode,'staged');assert.equal(id,'same-id');assert.equal(name,'response.json');
    fs.writeFileSync(path.join(workspace,name),text);
    return {hash:'fixture'};
  },
  async start(options) {
    if(!control)process.exit(20);
    assert.equal(options.cwd,workspace);assert.equal(options.useWorktree,false);
    assert.equal(options.generateTitleViaCli,true);
    record('create',options.message);
    created={...session,sessionId:'new-code-id',title:'new'};
    return {sessionId:created.sessionId};
  },
  async sendMessage(id,text,...args) {
    assert.equal(id,session.sessionId);
    assert.equal(args.length,6);
    assert.ok(args.slice(0,-1).every(value=>value===undefined));
    record('send',text,args.at(-1));
    if(text==='uncertain')throw Error('no confirmation');
    if(text==='question'){
      session.isRunning=true;
      session.pendingToolPermissions=[{requestId:'native-id',toolName:'AskUserQuestion',input:{questions:[{id:'choice',question:'下一步？'}]}}];
    }
  },
  async respondToToolPermission(id,decision,updated){
    assert.equal(id,'native-id');assert.equal(decision,'once');
    assert.equal(updated.answers['下一步？'],'继续');
    record('respond',decision);session.pendingToolPermissions=[];
  },
  async interrupt(id){
    assert.equal(id,session.sessionId);record('interrupt');session.isRunning=false;
  },
  async updateSession(id,{title,titleSource}){
    assert.equal(id,session.sessionId);assert.equal(titleSource,'user');record('rename',title);session.title=title;
  },
  async getSupportedCommands({sessionId}){
    assert.equal(sessionId,session.sessionId);return [{name:'compact',builtin:true,userInvocable:true}];
  },
  async setModel(id,model){assert.equal(id,session.sessionId);record('model',model);session.model=model},
  async setEffort(id,effort){assert.equal(id,session.sessionId);record('effort',effort);session.effort=effort},
};
if (mode==='staged') session.cwd='other';
const cowork = {
  async getAll(){return [{...session,title:'Cowork history',isArchived:true}]},
  async getSession(){return {...session,sessionId:'wrong-id'}},
  async getTranscript(){return []},
};
const FileSystem = {
  async savePastedFile(encoded, mime, name) {
    assert.equal(mode,'staged');assert.equal(mime,'application/octet-stream');
    fs.mkdirSync(folder,{recursive:true});
    const target=path.join(folder,randomUUID()+'-'+name);
    fs.writeFileSync(target,Buffer.from(encoded,'base64'));
    return {path:target};
  },
};
const settings = {
  async getLoginDesktop3pStatus() {return control?{enabled:true,thirdPartyConfigured:true,provider:'fixture'}:{enabled:false}},
  bootstrapStateStore:{async getState(){return {modelSelectorCatalog:[
    {id:'code',models:[{id:'claude-fixture',displayName:'Fixture',efforts:['high'],secret:'PRIVATE_MODEL'}]},
    {id:'cowork',models:[]},
  ]}}},
};
const window={'claude.web':{LocalSessions:code,LocalAgentModeSessions:cowork,FileSystem},
  'claude.settings':{Custom3pSetup:settings}};
const timer=setTimeout(()=>process.exit(22),control?90000:45000);
vm.runInNewContext(source,{window,TextEncoder,crypto:webcrypto,btoa,setTimeout,clearTimeout,
  console:{error:()=>process.exit(23),info:()=>{}}}).then(()=>{
  clearTimeout(timer);
  if(window.__codingRemoteInjectionError) process.exit(24);
},()=>process.exit(25));
