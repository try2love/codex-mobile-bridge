'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const {stripTypeScriptTypes}=require('node:module');
const source=fs.readFileSync('mobile/harmony/entry/src/main/ets/pages/Index.ets','utf8');
function fixture(){
 const app={hidden:false},button={hidden:false,expanded:'true',clicks:0,
  getAttribute(){return this.expanded;},click(){this.clicks++;this.expanded=this.expanded==='true'?'false':'true';}};
 let current='https://gateway.example/',generation=1,foreground=true,wait=null,present=true;
 const document={getElementById:id=>id==='app'?app:id==='client-switch-toggle'&&present?button:null};
 const web=vm.createContext({document}),context=vm.createContext({});
 const constant=source.slice(source.indexOf('const CLIENT_ICONS_CONTROL'),source.indexOf('\n',source.indexOf('const CLIENT_ICONS_CONTROL')));
 const methods=source.slice(source.indexOf('  private closeMenu'),source.indexOf('  private webAction'));
 vm.runInContext(stripTypeScriptTypes(constant+'\nclass Menu { '+methods+' };globalThis.Menu=Menu;'),context);
 const menu=new context.Menu();Object.assign(menu,{webModal:'closed',menuOpen:false,menuRevision:0,clientIconsAvailable:false,clientIconsHidden:false,controllerAttached:true,inWeb:true});
 menu.animate=action=>action();menu.guard={get generation(){return generation;},accepts:(url,now,expected=generation)=>foreground&&expected===generation&&url===now};
 menu.controller={getUrl:()=>current,async runJavaScript(script){const value=JSON.stringify(vm.runInContext(script,web));const pending=wait;if(pending)await pending;return value;}};
 return {menu,app,button,remove:()=>present=false,background:()=>foreground=false,
  navigate:()=>{generation++;},url:value=>current=value,delay:value=>wait=value};
}
test('Harmony blocks menu actions while a dialog or immersive image covers the page',async()=>{
 const {menu}=fixture();
 for(const state of ['open','immersive']){
  menu.webModal=state;
  await menu.toggleMenu();
  assert.equal(menu.menuOpen,false);
  assert.equal(menu.menuRevision,0);
 }
 menu.webModal='closed';
 await menu.toggleMenu();
 assert.equal(menu.menuOpen,true);
});
test('Harmony menu reflects the page icon state and toggles the same control once',async()=>{
 const {menu,button}=fixture();await menu.toggleMenu();
 assert.equal(menu.clientIconsAvailable,true);assert.equal(menu.clientIconsHidden,false);
 menu.toggleClientIcons();assert.equal(menu.menuOpen,false);assert.equal(button.clicks,1);
 await menu.toggleMenu();assert.equal(menu.clientIconsHidden,true);
 menu.toggleClientIcons();assert.equal(button.clicks,2);assert.equal(button.expanded,'true');
});
test('Harmony hides unavailable icon actions and rechecks availability when clicked',async()=>{
 for(const unavailable of [f=>f.app.hidden=true,f=>f.button.hidden=true,f=>f.remove()]){
  const f=fixture();await f.menu.toggleMenu();assert.equal(f.menu.clientIconsAvailable,true);
  unavailable(f);f.menu.toggleClientIcons();assert.equal(f.button.clicks,0);
  await f.menu.toggleMenu();assert.equal(f.menu.clientIconsAvailable,false);
 }
 const f=fixture();f.background();await f.menu.toggleMenu();f.menu.toggleClientIcons();assert.equal(f.button.clicks,0);
});
test('Harmony ignores menu reads after close, document replacement, URL change or backgrounding',async()=>{
 for(const change of [f=>f.menu.closeMenu(),f=>f.navigate(),f=>f.url('https://gateway.example/other'),f=>f.background(),f=>f.menu.inWeb=false]){
  const f=fixture();let finish;f.delay(new Promise(resolve=>finish=resolve));const pending=f.menu.toggleMenu();
  change(f);finish();await pending;assert.equal(f.menu.clientIconsAvailable,false);
 }
});
test('Harmony ignores a late previous menu read after a newer menu has opened',async()=>{
 const f=fixture();let finish;f.delay(new Promise(resolve=>finish=resolve));const previous=f.menu.toggleMenu();
 f.menu.closeMenu();f.button.expanded='false';f.delay(null);await f.menu.toggleMenu();
 assert.equal(f.menu.clientIconsHidden,true);finish();await previous;assert.equal(f.menu.clientIconsHidden,true);
});
