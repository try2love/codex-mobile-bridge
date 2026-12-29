'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const {stripTypeScriptTypes}=require('node:module'),{DatabaseSync}=require('node:sqlite');

// ArkData's ordinary queries use a read connection, separate from pending writes.
async function fixture(){
 fs.mkdirSync('.tmp',{recursive:true});const dir=fs.mkdtempSync(path.resolve('.tmp/harmony-rdb-'));
 const writer=new DatabaseSync(path.join(dir,'archive.db'));writer.exec('PRAGMA journal_mode=WAL');
 const reader=new DatabaseSync(path.join(dir,'archive.db'));
 function query(db,sql,values=[]){
  const statement=db.prepare(sql),columns=statement.columns().map(column=>column.name),rows=statement.all(...values);let index=-1;
  return {columnCount:columns.length,goToNextRow:()=>++index<rows.length,getValue:column=>rows[index][columns[column]],close(){}};
 }
 const execute=async(sql,values=[])=>writer.prepare(sql).run(...values);
 const store={
  executeSql:execute,querySql:async(sql,values)=>query(reader,sql,values),
  beginTransaction:()=>writer.exec('BEGIN'),commit:()=>writer.exec('COMMIT'),rollBack:()=>writer.exec('ROLLBACK'),
  createTransaction:async()=>{
   writer.exec('BEGIN');return {execute,querySql:async(sql,values)=>query(writer,sql,values),
    commit:async()=>writer.exec('COMMIT'),rollback:async()=>writer.exec('ROLLBACK')};
  }
 };
 const context=vm.createContext({Uint8Array,Promise,relationalStore:{SecurityLevel:{S3:3},getRdbStore:async()=>store},
  util:{TextEncoder:class{encodeInto(value){return new TextEncoder().encode(value);}}}});
 for(const name of ['ArchiveDatabase','OfflineArchive']){
  const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/services/'+name+'.ets','utf8').replace(/^import .*;\r?\n/gm,'').replace(/^export /gm,'');
  vm.runInContext(stripTypeScriptTypes(source),context);
 }
 const db=vm.runInContext('new RdbArchiveDatabase()',context);await db.init({});
 context.db=db;const archive=vm.runInContext('new OfflineArchive(db)',context);await archive.init();
 return {db,archive,writer,reader,close(){reader.close();writer.close();fs.rmSync(dir,{recursive:true,force:true});}};
}

test('Harmony native adapter reads its own pending writes and commits them atomically',async()=>{
 const f=await fixture();
 try{
  await f.db.run('CREATE TABLE probe(id INTEGER PRIMARY KEY,value TEXT)');
  await f.db.run('BEGIN');await f.db.run('INSERT INTO probe VALUES(?,?)',[1,'pending']);
  assert.equal(f.reader.prepare('SELECT COUNT(*) AS n FROM probe').get().n,0);
  assert.equal((await f.db.rows('SELECT value FROM probe WHERE id=?',[1]))[0]?.[0],'pending');
  await f.db.run('COMMIT');
  assert.equal(f.reader.prepare('SELECT value FROM probe').get().value,'pending');
  assert.equal((await f.db.rows('SELECT value FROM probe'))[0][0],'pending');
 }finally{f.close();}
});

test('Harmony native adapter rolls back failed work and accepts the next transaction',async()=>{
 const f=await fixture();
 try{
  await f.db.run('CREATE TABLE probe(id INTEGER PRIMARY KEY,value TEXT)');
  await assert.rejects(f.archive.transaction(async()=>{
   await f.db.run('INSERT INTO probe VALUES(?,?)',[1,'discard']);
   await f.db.run('INSERT INTO probe VALUES(?,?)',[1,'duplicate']);
  }));
  assert.equal((await f.db.rows('SELECT value FROM probe')).length,0);
  await f.archive.transaction(async()=>{await f.db.run('INSERT INTO probe VALUES(?,?)',[2,'retained']);});
  assert.equal((await f.db.rows('SELECT value FROM probe'))[0][0],'retained');
 }finally{f.close();}
});

test('Harmony native archive merges new turns and clears history without losing drafts or bindings',async()=>{
 const f=await fixture();
 try{
  const account=await f.archive.bind('https://fixture.invalid','Computer','a'.repeat(32),'b'.repeat(64));
  const sessionId='["codex","local","rdb"]';
  await f.archive.merge(account,{sessionId,title:'Native archive',source:'live',syncedAt:100,clearRevision:account.revision,
   turns:[{id:'turn',questionTime:10,messages:[{key:'answer',version:'v1',role:'assistant',text:'Saved answer',order:0,row:{phase:'final_answer'}}]}]});
  assert.equal((await f.archive.page(account,sessionId,{})).rows[0].text,'Saved answer');
  const value={draft:{text:'Keep draft'},outbox:[{id:'queued',text:'Keep queued'}]};
  await f.archive.composer(account,'composerWrite',{sessionId,revision:0,value});
  await f.archive.clear(account,0,100);
  const current=await f.archive.forAddress('https://fixture.invalid');
  assert.equal(current.id,account.id);assert.equal(current.status,'valid');
  assert.equal((await f.archive.page(current,sessionId,{})).rows.length,0);
  assert.equal(JSON.stringify((await f.archive.composer(current,'composerRead',{sessionId})).value),JSON.stringify(value));
 }finally{f.close();}
});
