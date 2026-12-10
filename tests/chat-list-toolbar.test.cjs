'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');

test('list filters follow the selected label and language',()=>{
  const events={},documentEvents={};
  const measure={style:{},textContent:'',getBoundingClientRect(){return {width:this.textContent.length*8};}};
  const select=text=>({style:{},selectedOptions:[{textContent:text}],getBoundingClientRect(){return {width:parseInt(this.style.width,10)}}});
  const surface=select('All'),mode=select('Recent');
  const toolbar={querySelectorAll:()=>[surface,mode],addEventListener(name,fn){events[name]=fn;}};
  const context=vm.createContext({document:{createElement:()=>measure,body:{append(){}},addEventListener(name,fn){documentEvents[name]=fn;}},window:{addEventListener(){}},getComputedStyle:()=>({font:'12px sans-serif',letterSpacing:'normal'}),requestAnimationFrame:fn=>fn()});
  vm.runInContext(fs.readFileSync('web/features/clients/client-navigation.js','utf8'),context);
  vm.runInContext('bindChatListToolbar(toolbar)',Object.assign(context,{toolbar}));
  assert.equal(mode.style.width,'78px');assert.equal(surface.style.width,'54px');
  mode.selectedOptions[0].textContent='Project';events.change();assert.equal(mode.style.width,'86px');
  mode.selectedOptions[0].textContent='按项目';documentEvents['bridge-language']();assert.equal(mode.style.width,'54px');
});

test('project headers distinguish SSH and WSL without inventing a connection state',()=>{
  const context=vm.createContext({});vm.runInContext(fs.readFileSync('web/features/clients/client-navigation.js','utf8'),context);
  const render=vm.runInContext('chatProjectSummary',context);
  const node=(tag,cls='',text='')=>({tag,cls,textContent:text,children:[],setAttribute(){},append(...items){this.children.push(...items);},classList:{add(name){this.owner.cls+=' '+name;}}});
  const create=(...args)=>{const result=node(...args);result.classList.owner=result;return result;};
  for(const row of [{host:'local',hostLabel:'This computer'},{host:'codex:entry',hostLabel:'Profile'},{host:'wsl:entry',hostLabel:'Ubuntu',runtime:'wsl'},{host:'ssh-server',hostLabel:'ssh-demo'}]){
    const summary=render(create,'Project',row),icon=summary.children[0],host=summary.children[2];
    assert.equal(summary.children[1].textContent,'Project');
    assert.equal(icon.cls.includes('remote'),row.host==='ssh-server');
    if(row.host==='local'||row.host.startsWith('codex:'))assert.equal(host,undefined);
    else{assert.equal(host.textContent,row.hostLabel);assert.equal(host.title,(row.runtime==='wsl'?'WSL':'SSH')+' · '+row.hostLabel);}
    assert.equal(summary.connected,undefined);
  }
});
