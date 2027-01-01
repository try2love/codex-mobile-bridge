'use strict';
const {test, expect} = require('@playwright/test');
const {readFileSync} = require('node:fs');
const path = require('node:path');

test.beforeEach(async ({page, context, baseURL}) => {
  await context.route('**/*', route => new URL(route.request().url()).origin === baseURL ? route.continue() : route.abort());
  await page.goto('/?case=success');
  await page.waitForFunction(() => document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(['workbench','floating-panel','git-panel'].map(name=>
    readFileSync(path.join(__dirname,'../../web/features/workspace',name+'.js'),'utf8')
  ).join('\n')+'\nwindow.PagedGitPanel=GitPanel;window.FileWorkbench=Workbench;');
  await page.evaluate(() => {
    const node=(tag,cls='',text)=>{const n=document.createElement(tag);n.className=cls;if(text!==undefined)n.textContent=text;return n;};
    const body=node('div');body.id='paged-git-fixture';body.style.cssText='position:fixed;inset:0;background:var(--page);z-index:99999;overflow:auto';document.body.append(body);
    const session={host:'local',files:[]},tab={body};session.files.push(tab);
    window.gitCalls=[];window.gitFixtureKind='folder';window.gitFixtureStale=false;
    const staged=Array.from({length:240},(_,i)=>({path:'file-'+String(i).padStart(3,'0')+'.txt',index:'A',worktree:'.'}));
    const base={available:true,branch:'main',project:'fixture',scope:'.',version:'canonical',commit:'abc'};
    const workbench={node,raw:n=>n,button(text,action,label){const n=node('button','',text);n.onclick=action;if(label)n.setAttribute('aria-label',label);return n;},url:(_,op)=>'/fixture?operation='+op,notify:()=>{},
      async request(url,body) {
        const q=new URL(url,location.href).searchParams;gitCalls.push({query:Object.fromEntries(q),body});
        if(body)return {outcome:'success',message:'done'};
        if(gitFixtureStale&&q.has('version'))throw Error('仓库已发生变化，请刷新并核对后继续查看');
        const offset=Number(q.get('offset')||0);
        if(gitFixtureKind==='staged')return {...base,counts:{total:240,staged:240,unstaged:0,untracked:0,conflict:0},entries:staged.slice(offset,offset+200),total:240,offset,nextOffset:offset?null:200};
        if(q.get('untrackedPath'))return {...base,counts:{total:10000,staged:0,unstaged:0,untracked:10000,conflict:0},entries:Array.from({length:200},(_,i)=>({path:'bulk/'+String(offset+i)+'.txt',index:'?',worktree:'?',untracked:true})),total:10000,offset,nextOffset:offset+200};
        return {...base,counts:{total:10000,staged:0,unstaged:0,untracked:10000,conflict:0},entries:[{path:'bulk/',index:'?',worktree:'?',untracked:true,directory:true,count:10000}],total:1,offset:0,nextOffset:null};
      }};
    Object.setPrototypeOf(workbench,FileWorkbench.prototype);
    window.pagedGit=new PagedGitPanel(workbench,session,tab);pagedGit.mode='changes';
  });
});

test('an agent keeps the same symbol in chat, its list and task details',async({page})=>{
  const result=await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    const {tab}=pagedGit,workbench=Object.create(FileWorkbench.prototype);
    const agents=['child-1','child-2'].map(id=>({id,parentId:'root',nickname:id,title:'Task',role:'worker'}));
    const data=new Map(agents.map(agent=>[agent.id,renderChatAgentEvent({agentEvent:{event:'started',agents:[{...agent,name:'reviewer'}]}}).querySelector('path').getAttribute('d')]));
    tab.body.replaceChildren();tab.body.className='wb-agents';
    workbench.request=async url=>url.includes('&id=')?{turns:[],historyComplete:true}:{agents};
    workbench.isVisible=()=>false;
    const panel=new AgentsPanel(workbench,{id:'root',host:'local'},tab);
    await panel.load();
    const rows=[...panel.list.querySelectorAll('.wb-agent-card')];
    const paths=rows.map(row=>row.querySelector('.chat-agent-symbol path').getAttribute('d'));
    rows[0].click();await panel.readDetail();
    const detail=panel.detail.querySelector('.chat-agent-symbol path').getAttribute('d');
    panel.dispose();return {paths,expected:[...data.values()],detail};
  });
  expect(new Set(result.paths).size).toBe(2);
  expect(result.paths).toEqual(result.expected);
  expect(result.detail).toBe(result.paths[0]);
});

test('workbench panels retain complete paths, task status and keyboard controls at phone widths',async({page},info)=>{
  await page.setViewportSize({width:360,height:680});
  const root=page.locator('#paged-git-fixture');
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');BridgeI18n.setLanguage('zh');
    const {workbench,tab}=pagedGit;
    tab.body.className='wb-git';
    workbench.request=async()=>({available:true,branch:'feature/mobile',project:'项目开发',scope:'.',version:'v1',commit:'abc',
      entries:[{path:'web/features/chat/attachments.js',index:'.',worktree:'M'},{path:'web/features/workspace/'.repeat(3)+'工作台.css',index:'A',worktree:'.'}]});
    await pagedGit.load();
  });
  await expect(root.locator('.wb-git-path strong').first()).toHaveText('attachments.js');
  await expect(root.locator('.wb-git-path small').first()).toHaveText('web/features/chat');
  await expect(root.getByRole('button',{name:'暂存 web/features/chat/attachments.js'})).toBeInViewport();
  await expect(root.getByRole('button',{name:'提交 · 1'})).toBeInViewport();
  await expect(root.locator('.wb-tool-head>button')).toHaveCSS('align-items','center');
  await page.screenshot({path:info.outputPath('git.png')});
  await page.evaluate(async()=>{
    const {tab}=pagedGit,workbench=Object.create(FileWorkbench.prototype);
    tab.body.className='wb-agents';tab.body.replaceChildren();
    workbench.request=async()=>({tasks:[
      {id:'1',title:'检查工作区交互',subtitle:'核对目录和文件动作',status:'running',expandable:true,cancellable:true},
      {id:'2',title:'run-browser-tests'.repeat(5),status:'completed'}]});
    workbench.stopTask=()=>{};workbench.isVisible=()=>false;
    tab.agents=new AgentsPanel(workbench,{id:'test',provider:'antigravity'},tab);
  });
  await expect(root.locator('.wb-task-state').first()).toHaveText('运行中');
  await expect(root.getByRole('button',{name:'停止此任务'})).toHaveCount(1);
  await page.screenshot({path:info.outputPath('tasks.png')});
  await page.evaluate(async()=>{
    await BridgeFeatures.load('terminal');
    const {tab}=pagedGit,wb=Object.create(FileWorkbench.prototype);
    tab.agents.dispose();tab.body.className='wb-terminal';tab.body.style.background='';tab.body.replaceChildren();
    const terminal=Object.assign(Object.create(TerminalPanel.prototype),{
      workbench:wb,tab,operations:[],inputMode:'draft',running:true,queueResize(){},term:null
    });
    terminal.render({host:'local',shell:'/bin/zsh',cwd:'/projects/'+'mobile-bridge/'.repeat(6)});
    terminal.status.textContent='连续会话 · 关闭标签将结束终端';
    terminal.term.write('$ git status --short\r\n M web/features/chat/attachments.js\r\n$ ');
  });
  await expect(root.locator('.wb-terminal-head strong')).toHaveText('zsh');
  await expect(root.locator('.wb-terminal-keys').getByText('Enter')).toBeInViewport();
  await page.screenshot({path:info.outputPath('terminal.png')});
  await page.setViewportSize({width:320,height:610});
  await root.locator('.wb-font-menu summary').click();
  const plus=root.getByRole('button',{name:'增大所有终端字号'});
  await plus.click();await plus.click();
  await expect(root.locator('.wb-terminal-font-value')).toHaveText('16px');
  await root.getByRole('button',{name:'更多',exact:true}).click();
  await expect(root.locator('.wb-font-menu')).not.toHaveAttribute('open');
  await expect(page.locator('.wb-full-path')).toContainText('/projects/');
  await expect(page.getByRole('button',{name:'清屏',exact:true})).toBeInViewport();
  await page.keyboard.press('Escape');
  await root.getByRole('button',{name:'切换为终端直接输入模式'}).click();
  await expect(root.locator('.wb-terminal-input')).toBeHidden();
  expect(await root.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
});

test('large Git lists expand directories and paginate without staging synthetic paths',async({page})=>{
  await page.evaluate(()=>pagedGit.load());
  const root=page.locator('#paged-git-fixture');
  await expect(root.locator('.wb-git-file')).toHaveCount(1);
  await expect(root).toContainText('10000');
  await expect(root.getByRole('button',{name:'暂存 bulk/',exact:true})).toHaveCount(0);
  await root.getByRole('button',{name:'展开未跟踪目录 bulk/',exact:true}).click();
  await expect(root.locator('.wb-git-file')).toHaveCount(200);
  await expect(root.locator('.wb-git-pages')).toContainText('1–200 / 10000');
  await root.getByRole('button',{name:'下一页',exact:true}).click();
  await expect(root.locator('.wb-git-pages')).toContainText('201–400 / 10000');
  expect(await page.evaluate(()=>gitCalls.at(-1).query)).toMatchObject({limit:'200',offset:'200',untrackedPath:'bulk/',version:'canonical'});
  expect(await page.evaluate(()=>gitCalls.some(call=>call.body))).toBe(false);
  await root.getByRole('button',{name:'返回项目变更',exact:true}).click();
  await expect(root.locator('.wb-git-file')).toHaveCount(1);
  expect(await root.evaluate(n=>n.scrollWidth<=n.clientWidth+1)).toBe(true);
});

test('a confirmed Git page replaces the list without a second read, uncertain writes are never repeated',async({page})=>{
  const result=await page.evaluate(async()=>{
    const panel=pagedGit, calls=[], oldRequest=panel.workbench.request;
    const page={available:true,branch:'main',project:'fixture',scope:'.',version:'a'.repeat(64),commit:'abc',
      section:'all',untrackedPath:'',offset:0,total:1,nextOffset:null,counts:{staged:1,total:1},
      entries:[{path:'a.txt',index:'M',worktree:'.'}]};
    let response;
    panel.workbench.request=async(url,body)=>{
      calls.push(body?'write':'read');
      if(!body)return oldRequest(url);
      if(response instanceof Error)throw response;
      return response;
    };
    await panel.load();
    const run=async value=>{
      response=value;calls.length=0;
      await panel.execute({action:'stage-all'}).catch(()=>{});
      return [calls.join(','),panel.state.version];
    };
    const success=await run({outcome:'success',state:page});
    const legacy=await run({outcome:'success'});
    const mismatch=await run({outcome:'success',state:{...page,project:'other'}});
    const conflict=await run({outcome:'conflict',state:page,message:'conflict'});
    const unknown=await run(Error('uncertain'));
    panel.offset=200;
    const later=await run({outcome:'success',state:page});
    panel.untrackedPath='bulk/';
    const filtered=await run({outcome:'success',state:page});
    return {success,legacy,mismatch,conflict,unknown,later,filtered};
  });
  expect(result.success).toEqual(['write','a'.repeat(64)]);
  for(const key of ['legacy','mismatch','conflict','unknown','later','filtered'])
    expect(result[key]).toEqual(['write,read','canonical']);
});

test('staging a different file keeps the active reader controls usable',async({page})=>{
  const result=await page.evaluate(async()=>{
    const p=pagedGit,tag='e'.repeat(24);
    const state=staged=>({available:true,branch:'main',project:'fixture',scope:'.',version:(staged?'2':'1').repeat(64),
      section:'all',untrackedPath:'',offset:0,total:2,nextOffset:null,counts:{total:2,staged:+staged,unstaged:2-staged},
      entries:[{path:'a',index:'.',worktree:'M'},{path:'b',index:staged?'M':'.',worktree:staged?'.':'M'}],
      keptDiffs:staged?[tag]:[]});
    p.workbench.request=async(url,body)=>{
      if(body)return {outcome:'success',state:state(true)};
      if(url.includes('git-diff'))return {kind:'diff',path:'a',section:'unstaged',diffVersion:tag,text:'+a\n'};
      return state(false);
    };
    await p.load();
    await p.show(p.state.entries[0],'unstaged',p.list.querySelector('.wb-git-file'));
    const close=p.tab.body.querySelector('.wb-float-close');
    await p.execute({action:'stage',path:'b'});
    const same=close===p.tab.body.querySelector('.wb-float-close');
    close.click();
    return {same,closed:!p.floating};
  });
  expect(result).toEqual({same:true,closed:true});
});

test('commit review covers all staged pages and rejects a stale preview',async({page})=>{
  await page.evaluate(async()=>{gitFixtureKind='staged';await pagedGit.load();});
  const root=page.locator('#paged-git-fixture');
  await root.getByRole('button',{name:'下一页',exact:true}).click();
  await expect(root.locator('.wb-git-file')).toHaveCount(40);
  await root.getByRole('button',{name:'提交 · 240',exact:true}).click();
  const dialog=page.locator('.wb-git-dialog');
  await expect(dialog.locator('li')).toHaveCount(200);
  await expect(dialog).toContainText('整个项目');
  await dialog.getByRole('button',{name:'加载更多',exact:true}).click();
  await expect(dialog.locator('li')).toHaveCount(240);
  await dialog.getByRole('textbox',{name:'提交说明'}).fill('all staged files');
  await dialog.getByRole('button',{name:'确认提交',exact:true}).click();
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>gitCalls.filter(c=>c.body).map(c=>c.body))).toEqual([{action:'commit',message:'all staged files',version:'canonical',limit:200}]);
  await page.evaluate(()=>{gitFixtureStale=true;pagedGit.commitDialog();});
  await expect(dialog.locator('.wb-status.error')).toContainText('仓库已发生变化');
  await expect(dialog.getByRole('button',{name:'确认提交',exact:true})).toBeDisabled();
  expect(await page.evaluate(()=>gitCalls.filter(c=>c.body).length)).toBe(1);
});

test('a background Git refresh keeps the list, locks stale actions and drops denied data',async({page})=>{
  const result=await page.evaluate(async()=>{
    const panel=pagedGit,body=panel.tab.body,tag='1'.repeat(24),old=panel.workbench.request;
    gitFixtureKind='staged';
    panel.workbench.request=async url=>({...await old(url),viewVersion:tag});
    await panel.load();
    const row=body.querySelector('.wb-git-file'),action=body.querySelector('.wb-git-row-action');
    let complete,hasTag;
    panel.workbench.request=url=>new Promise(done=>{complete=done;hasTag=new URL(url,location.href).searchParams.get('view')===tag;});
    const loading=panel.load();
    const held=action.disabled&&row.isConnected&&body.getAttribute('aria-busy')==='true';
    complete({unchanged:true,viewVersion:tag,version:'a'.repeat(64)});await loading;
    const unchanged=body.querySelector('.wb-git-file')===row&&!action.disabled;
    panel.workbench.request=async()=>{throw Error('offline');};
    await panel.load();
    const preserved=body.contains(row)&&action.disabled&&!!body.querySelector('[role=alert]');
    panel.workbench.request=async()=>({unchanged:true,viewVersion:tag,version:'a'.repeat(64)});
    await panel.load();
    const recovered=body.contains(row)&&!action.disabled&&!body.querySelector('[role=alert]');
    panel.workbench.request=async()=>{throw Object.assign(Error('denied'),{status:403});};
    await panel.load();
    return {hasTag,held,unchanged,preserved,recovered,denied:!body.contains(row)&&body.innerText.includes('denied')};
  });
  expect(result).toEqual({hasTag:true,held:true,unchanged:true,preserved:true,recovered:true,denied:true});
});

test('the branch view uses one status with branches or falls back on a legacy gateway',async({page})=>{
  const result=await page.evaluate(async()=>{
    const panel=pagedGit,requests=[],old=panel.workbench.request;
    const branches=[{id:'a'.repeat(40),name:'main',current:true}],counts=[];
    panel.mode='branches';
    for(const modern of [false,true]){
      panel.workbench.request=async url=>{
        const q=new URL(url,location.href).searchParams;
        requests.push(q.get('operation'));
        if(q.get('operation')==='git-branches')return {branches};
        const result=await old(url);
        if(modern&&q.get('includeBranches')==='true')result.branches=branches;
        return result;
      };
      await panel.load();counts.push(panel.tab.body.querySelectorAll('.wb-branch-card').length);
    }
    return {requests,counts};
  });
  expect(result).toEqual({requests:['git-status','git-branches','git-status'],counts:[1,1]});
});

test('workspace patches follow per-file validation and lose reuse on a legacy response',async({page})=>{
  const result=await page.evaluate(async()=>{
    const p=pagedGit,seen=[],checks=[],versions={a:'a'.repeat(24),b:'b'.repeat(24)};
    let old=false;
    p.workbench.url=(_,op,path='')=>'/fixture?op='+op+'&path='+path;
    p.workbench.request=async url=>{
      const q=new URL(url,location.href).searchParams,path=q.get('path');
      if(q.get('op')==='git-diff'){
        seen.push(path);
        return {kind:'diff',path,section:'unstaged',text:'+'+versions[path]+'\n',
          ...!old&&q.has('versioned')?{diffVersion:versions[path]}:{}};
      }
      const keep=q.getAll('keepDiff');
      checks.push(keep.length);
      return {available:true,branch:'main',scope:'.',version:'v'+checks.length,project:'test',
        entries:['a','b'].map(path=>({path,index:'.',worktree:'M'})),
        ...old?{}:{keptDiffs:keep.filter(key=>Object.values(versions).includes(key))}};
    };
    const show=async path=>p.show(p.state.entries.find(e=>e.path===path),'unstaged',p.list.querySelector('[data-path="'+path+'"]'));
    await p.load();await show('a');await show('b');await show('a');
    const reader=p.tab.body.querySelector('.wb-git-diff');
    versions.b='c'.repeat(24);await p.load();
    const retained=p.tab.body.querySelector('.wb-git-diff')===reader&&p.list.querySelector('.selected')?.dataset.path==='a';
    await show('a');await show('b');
    const visible=p.tab.body.querySelector('.wb-git-diff').textContent;
    p.tab.body.querySelector('.wb-float-close').click();
    old=true;await p.load();await show('a');await show('a');
    return {seen,checks,visible,retained};
  });
  expect(result.retained).toBe(true);
  expect(result.seen).toEqual(['a','b','b','a','a']);
  expect(result.checks).toEqual([0,2,2]);
  expect(result.visible).toContain('c'.repeat(24));
});

test('a content-only edit refreshes the open patch and write version without redrawing rows',async({page})=>{
  const result=await page.evaluate(async()=>{
    const p=pagedGit,tag='a'.repeat(24),reads=[];
    p.workbench.request=async url=>{
      const q=new URL(url,location.href).searchParams;
      if(q.get('operation')==='git-diff'){
        reads.push('patch');
        return {kind:'diff',path:'a',section:'unstaged',text:'+'+reads.length+'\n',diffVersion:String(reads.length).repeat(24)};
      }
      if(q.get('view')===tag){
        reads.push(q.get('keepDiff'));
        return {unchanged:true,viewVersion:tag,version:'2'.repeat(64),keptDiffs:[]};
      }
      return {available:true,branch:'main',scope:'.',version:'1'.repeat(64),viewVersion:tag,
        project:'test',entries:[{path:'a',index:'.',worktree:'M'}]};
    };
    await p.load();
    const row=p.list.querySelector('.wb-git-file');
    await p.show(p.state.entries[0],'unstaged',row);
    await p.load();
    return {same:p.list.querySelector('.selected')===row,reads,version:p.state.version};
  });
  expect(result).toEqual({same:true,reads:['patch','1'.repeat(24),'patch'],version:'2'.repeat(64)});
  await expect(page.locator('#paged-git-fixture .wb-git-diff')).toContainText('3');
});

test('history reuses one scoped commit and its file diffs with either gateway generation',async({page})=>{
  const results=await page.evaluate(async()=>{
    const panel=pagedGit,results=[];
    panel.mode='history';
    for(const modern of [true,false]){
      const id=(modern?'b':'a').repeat(40), requests=[];
      const file=path=>({kind:'diff',path,text:'+'+path+'\n'});
      panel.workbench.url=(_,op,path='')=>'/fixture?op='+op+'&path='+path;
      panel.workbench.request=async url=>{
        const q=new URL(url,location.href).searchParams;
        requests.push(q.get('op'));
        if(q.get('op')==='git-commit')return {id,message:'title',date:'today',parents:[],
          entries:['a','b'].map(path=>({path,change:'M'})),...modern&&q.has('firstDiff')?{firstDiff:file('a')}:{}};
        return file(q.get('path'));
      };
      await panel.showCommit({id});
      const picker=panel.tab.body.querySelector('.wb-history-file');
      for(const path of ['b','a','b']){picker.value=path;await picker.onchange();}
      const text=panel.tab.body.querySelector('.wb-git-diff').textContent;
      panel.tab.body.querySelector('.wb-float-close').click();
      await panel.showCommit({id});
      const reopened=panel.tab.body.querySelector('.wb-git-diff').textContent;
      results.push({requests,text,reopened});
    }
    return results;
  });
  expect(results[0].requests).toEqual(['git-commit','git-history-diff']);
  expect(results[1].requests).toEqual(['git-commit','git-history-diff','git-history-diff']);
  for(const result of results){
    expect(result.text).toContain('b');
    expect(result.reopened).toContain('a');
  }
});

test('directory revisits reuse only the scaled thumbnail for a matching image revision',async({page})=>{
  const result=await page.evaluate(async()=>{
    const wb=Object.create(FileWorkbench.prototype),session={key:'demo',id:'id',host:'local'};
    const image=document.createElement('canvas');image.width=300;image.height=200;
    const data=image.toDataURL('image/png').split(',')[1];
    let reads=0;
    wb.request=async()=>{reads++;return {kind:'image',mime:'image/png',data};};
    const show=async modified=>{
      const icon=wb.fileIcon({kind:'file',name:'a.png',path:'/a.png',modified,size:100});
      await wb.thumbnail(session,icon,new AbortController().signal);
      const preview=icon.querySelector('img');await preview.decode();
      return [reads,preview.naturalWidth];
    };
    const first=await show(1),second=await show(1),changed=await show(2);
    wb.reads.invalidate(session,'list');
    return [first,second,changed,await show(2)];
  });
  expect(result).toEqual([[1,96],[1,96],[2,96],[3,96]]);
});

test('file return restores loaded pages, search and reading position, refresh retains rows until verified',async({page})=>{
  await page.addStyleTag({url:'/workbench.css'});
  const results=await page.evaluate(async()=>{
    const wb=Object.create(FileWorkbench.prototype),body=document.createElement('div');
    body.className='wb-browser';body.style.cssText='position:fixed;inset:0;height:550px;background:var(--page);z-index:100000';
    document.body.append(body);
    const tab={id:'files',body},session={id:'thread',key:'fixture',host:'ssh',directory:'',search:'demo',sort:'size-desc',hidden:true,files:[tab]};
    const calls=[],tag='b'.repeat(24);
    Object.assign(wb,{current:session,sessions:new Map([[session.key,session]]),refreshThumbnails(){},
      async request(url){
        const q=new URL(url,location.href).searchParams;
        const path=q.get('path')||'/demo',offset=Number(q.get('offset'));
        calls.push([path,offset]);
        const count=path==='/demo'?201:1, limit=Math.min(count-offset,200);
        return {project:'/demo',parentPath:path==='/demo'?'/':'/demo',path,total:count,
          viewVersion:tag,entries:Array.from({length:limit},(_,i)=>({kind:'directory',name:'demo '+(offset+i),path:path+'/'+(offset+i)})),
          nextOffset:count>offset+limit?offset+limit:null};
      }});
    await wb.directory(session,tab,'');
    await wb.directory(session,tab,'/demo',true);
    tab.list.scrollTop=600;
    await wb.enterDirectory(session,tab,'/demo/2');
    await wb.directoryUp(session,tab);
    const returned=[calls.length,tab.list.children.length,tab.list.scrollTop,body.querySelector('input[type=search]').value,body.querySelector('select').value];
    const row=tab.list.lastElementChild;
    let resolve,view;
    wb.request=url=>new Promise(done=>{view=new URL(url,location.href).searchParams.get('view');resolve=done;});
    const read=wb.directory(session,tab,'/demo');
    const retained=tab.list.lastElementChild===row&&tab.list.getAttribute('aria-busy')==='true';
    tab.list.scrollTop=720;
    resolve({unchanged:true,viewVersion:tag});await read;
    const same=tab.list.lastElementChild===row&&tab.list.scrollTop===720;
    wb.request=async()=>{throw Object.assign(Error('denied'),{status:403});};
    await wb.directory(session,tab,'/demo');
    const denied=[tab.list.children.length,tab.loaded,tab.upload.disabled,wb.reads.bytes];
    return {returned,retained,same,denied,view};
  });
  expect(results.returned).toEqual([3,201,600,'demo','size-desc']);
  expect(results.retained&&results.same).toBe(true);
  expect(results.denied).toEqual([0,false,true,0]);
  expect(results.view).toBe('b'.repeat(24));
});

test('upload follows the viewed host directory even without a project or at a filesystem root',async({page})=>{
  await page.evaluate(async()=>{
    const wb=window.fileWorkbench=Object.create(FileWorkbench.prototype),body=document.createElement('div');body.id='file-host-fixture';body.style.cssText='position:fixed;inset:0;background:var(--page);z-index:99999;overflow:auto';document.body.append(body);
    const tab=window.fileTab={id:'files',body},session=window.fileSession={id:'thread',host:'remote:ssh',key:'fixture',directory:'/outside',project:'',search:'',hidden:false,files:[tab]};
    Object.assign(wb,{current:session,sessions:new Map([['fixture',session]]),stopThumbnails(){},refreshThumbnails(){},notify(){},uploads:[],listQueries:[],
      async request(url){if(url==='/api/file-transfer')return {clickDownloadMiB:60};const params=new URL(url,location.href).searchParams;this.listQueries.push(Object.fromEntries(params));const path=params.get('path')||'/outside';return {path,project:'',projectPath:null,parentPath:path==='/'?null:'/',entries:[],total:0,nextOffset:null};},
      async upload(url,file){this.uploads.push({query:Object.fromEntries(new URL(url,location.href).searchParams),name:file.name});return {name:file.name};}
    });
    await wb.directory(session,tab,'/outside');
  });
  const root=page.locator('#file-host-fixture');
  await expect(root.getByRole('button',{name:'上传',exact:true})).toBeEnabled();
  for(const target of ['/outside','/']){
    if(target==='/')await page.evaluate(()=>fileWorkbench.directory(fileSession,fileTab,'/'));
    await root.getByRole('button',{name:'上传',exact:true}).click();
    await expect(page.locator('.wb-upload-target')).toHaveText('保存到：'+target);
    await page.getByLabel('选择上传文件',{exact:true}).setInputFiles({name:'test.txt',mimeType:'text/plain',buffer:Buffer.from('hello')});
    await page.getByRole('button',{name:'上传到此目录',exact:true}).click();
    await expect(page.locator('.wb-upload')).toHaveCount(0);
  }
  expect(await page.evaluate(()=>fileWorkbench.uploads)).toEqual([
    {query:{host:'remote:ssh',path:'/outside/test.txt',scope:'host'},name:'test.txt'},
    {query:{host:'remote:ssh',path:'/test.txt',scope:'host'},name:'test.txt'}]);
  await expect(root.getByLabel('文件排序')).toHaveValue('name-asc');
  await root.getByRole('button',{name:'文件选项'}).click();
  const hidden=page.getByRole('checkbox',{name:'显示隐藏文件'});
  await expect(hidden).not.toBeChecked();
  await hidden.click();
  await expect.poll(()=>page.evaluate(()=>fileWorkbench.listQueries.at(-1).hidden)).toBe('true');
  await root.getByRole('button',{name:'文件选项'}).click();
  await expect(hidden).toBeChecked();
  await page.getByRole('button',{name:'刷新目录'}).click();
  for(const sort of ['name-asc','name-desc','modified-asc','modified-desc','size-asc','size-desc']){
    await root.getByLabel('文件排序').selectOption(sort);
    await expect(root.getByLabel('文件排序')).toHaveValue(sort);
    expect(await page.evaluate(()=>fileWorkbench.listQueries.at(-1))).toMatchObject({sort,offset:'0',path:'/'});
  }
  expect(await root.evaluate(n=>n.scrollWidth<=n.clientWidth+1)).toBe(true);
});

test('both session lists display last user input as HH:mm MM/dd even today',async({page})=>{
  const result=await page.evaluate(()=>{
    const input=new Date();input.setHours(3,4,0,0);
    const pad=n=>String(n).padStart(2,'0'),expected='03:04 '+pad(input.getMonth()+1)+'/'+pad(input.getDate());
    listRows=[{id:'clock-fixture',host:'local',title:'Clock fixture',projectName:'Project',projectKey:'local|test',recency:Date.now(),lastUserInputAt:input.toISOString()}];
    renderList();const codex=document.querySelector('#sessions .session time').textContent;
    listRows[0].recency+=3600000;renderList();const afterOutput=document.querySelector('#sessions .session time').textContent;
    listRows[0].lastUserInputAt=null;renderList();const missing=document.querySelector('#sessions .session time')?.textContent||'';
    desktopSessions.provider='deepseek';desktopSessions.rows=[{id:'native-clock',title:'Clock fixture',cwd:'/project',updatedAt:Date.now()+3600000,lastUserInputAt:input.getTime()}];
    desktopSessions.renderList();const native=desktopSessions.rowsRoot.querySelector('time').textContent;
    return {codex,afterOutput,missing,native,expected};
  });
  expect(result.codex).toBe(result.expected);expect(result.native).toBe(result.expected);
  expect(result.afterOutput).toBe(result.expected);expect(result.missing).toBe('');
});

test('rename uses the selected version, keeps conflicts editable and moves open previews',async({page},info)=>{
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    const body=document.createElement('div');body.className='wb-browser';
    body.style.cssText='position:fixed;inset:0;z-index:100000;background:var(--page)';document.body.append(body);
    const tab={id:'files',body},preview={id:'file:/demo/src/old.txt',name:'old.txt',body:document.createElement('div')};
    const session={id:'fixture',key:'files',host:'local',directory:'',search:'',hidden:false,active:'files',files:[tab,preview]};
    const names=['src','notes.md'];
    const wb=window.renameBrowser=Object.assign(Object.create(FileWorkbench.prototype),{
      current:session,sessions:new Map([[session.key,session]]),refreshThumbnails(){},paint(){},writes:[],
      async request(url,body){
        const q=new URL(url,location.href).searchParams;
        if(body){
          if(!url.includes('/workspace/rename?')||q.get('scope')!=='host')throw Error('scope');
          this.writes.push([q.get('path'),body]);
          if(names.includes(body.name))throw Error('同名文件或文件夹已存在');
          const index=names.findIndex(name=>'/demo/'+name===q.get('path'));
          if(index===-1||body.version!=='version-'+index)throw Error('selection');
          names[index]=body.name;return {path:'/demo/'+body.name,name:body.name};
        }
        const entries=names.map((name,i)=>({kind:i?'file':'directory',path:'/demo/'+name,name,renameVersion:'version-'+i}));
        return {path:'/demo',project:'/demo',parentPath:'/',total:2,entries,nextOffset:null};
      },
    });
    await wb.directory(session,tab,'');
  });
  const rows=page.locator('.wb-browser .wb-file'),sheet=page.locator('.wb-rename');
  await rows.last().click({button:'right'});
  await page.getByRole('button',{name:'重命名',exact:true}).click();
  const input=sheet.getByRole('textbox');
  expect(await input.evaluate(n=>n.value.slice(n.selectionStart,n.selectionEnd))).toBe('notes');
  await input.fill('src');await input.press('Enter');
  await expect(sheet.getByRole('alert')).toContainText('已存在');
  await input.fill('readme.md');await input.press('Enter');
  await expect(rows.last()).toContainText('readme.md');
  await rows.first().press('Shift+F10');
  await page.getByRole('button',{name:'重命名',exact:true}).click();
  await input.fill('新目录');
  await page.screenshot({path:info.outputPath('rename.png')});
  await sheet.getByRole('button',{name:'重命名'}).click();
  await expect(rows.first()).toContainText('新目录');
  expect(await page.evaluate(()=>[renameBrowser.current.files[1].id,renameBrowser.writes.length])).toEqual(['file:/demo/新目录/old.txt',3]);
});

test('file controls follow language without translating file names',async({page})=>{
  await page.evaluate(()=>BridgeFeatures.load('chat'));
  await page.evaluate(readFileSync(path.join(__dirname,'workbench-settings-ui.browser.js'),'utf8')+'\nrunWorkbenchFileLanguageTests()');
});

test('one field filters names and only resolves submitted host paths in either file view',async({page},testInfo)=>{
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    document.documentElement.dataset.theme='light';
    const body=document.createElement('div');body.className='wb-browser';
    body.style.cssText='position:fixed;inset:0;z-index:100000;background:var(--page)';document.body.append(body);
    const tab={id:'files',body},session={id:'fixture',key:'file',host:'local',directory:'',search:'',hidden:false,active:'files',files:[tab]};
    const wb=window.hostBrowser=Object.assign(Object.create(FileWorkbench.prototype),{
      current:session,composer:document.createElement('textarea'),sessions:new Map([[session.key,session]]),
      refreshThumbnails(){},canSplit:()=>false,notify(){},opened:[],refs:[],queries:[],
      preview(_,info){this.opened.push(info.path);},referenceFile(_,info){this.refs.push(info.path);return true;},
      async request(url){
        const q=new URL(url,location.href).searchParams,path=q.get('path')||'/本地文稿/想法';
        if(q.get('scope')!=='host')throw Error('host scope missing');
        this.queries.push([path,q.get('search')]);
        if(url.includes('/info?')){
          if(path==='/slow.md')await new Promise(done=>this.finish=done);
          return {path,name:path.split('/').pop(),kind:path.endsWith('.md')?'file':'directory'};
        }
        const names=['agent-bridge-connectors','chat-activity-fold','codex-mobile-bridge','codex-mobile-bridge-v2.1.6-handbook','dsh-codex-mobile-bridge','项目说明.md','AGENTS.md','aoci.code.txt','aoci.meta.txt','aoci.txt','README.md','a'.repeat(80)+'.json'];
        const entries=names.map((name,i)=>({name,path:path+'/'+name,kind:i<5?'directory':'file',size:7168})).filter(e=>e.name.includes(q.get('search')));
        return {project:'/本地文稿/想法',path,parentPath:this.directoryParent(path),entries,total:entries.length,nextOffset:null};
      },
    });
    await wb.directory(session,tab,'');
  });
  for(const pick of [false,true]){
    if(pick)await page.evaluate(()=>BridgeFileActions.pickReference(hostBrowser));
    const root=page.locator(pick?'.host-file-picker':'.wb-browser');
    const input=root.getByRole('searchbox'),rows=root.locator('.wb-file');
    await expect(rows).toHaveCount(12);await expect(root.locator('input')).toHaveCount(1);
    await expect(root.locator('.wb-up')).toHaveText('本地文稿');
    await expect(root.locator('.wb-path')).toHaveText('想法');
    if(!pick){
      const summary=root.locator('.wb-file-summary');
      expect(await summary.evaluate(row=>{
        const [search,count,sort]=Array.from(row.children,n=>n.getBoundingClientRect());
        return search.right<=count.left&&count.right<=sort.left&&Math.abs(search.y+search.height/2-sort.y-sort.height/2)<2;
      })).toBe(true);
    }
    expect(await root.evaluate(n=>[n,...n.querySelectorAll('.wb-file-tools,.wb-file-list,.wb-file')].every(e=>e.scrollWidth<=e.clientWidth+1))).toBe(true);
    await page.screenshot({path:testInfo.outputPath(pick?'reference.png':'files.png')});
    await input.evaluate(el=>{el.value='拼';el.dispatchEvent(new InputEvent('input',{isComposing:true}));});
    await page.waitForTimeout(320);
    await expect(rows).toHaveCount(12);
    expect(await page.evaluate(()=>hostBrowser.queries.some(([,q])=>q==='拼'))).toBe(false);
    await input.fill('项目');await expect(rows).toHaveCount(1);await expect(input).toBeFocused();
    await expect(rows).toHaveText(/项目说明\.md/);
    await root.getByLabel('清空搜索').click();await expect(rows).toHaveCount(12);
    await rows.first().click();await expect(root.locator('.wb-path')).toHaveText('agent-bridge-connectors');
    await root.getByLabel('上一级目录').click();await expect(root.locator('.wb-path')).toHaveText('想法');
    await root.locator('.wb-path').click();await expect(input).toHaveValue('/本地文稿/想法');
    await page.evaluate(()=>{hostBrowser.queries=[];});
    await input.fill('/slow.md');await input.press('Enter');
    await expect.poll(()=>page.evaluate(()=>!!hostBrowser.finish)).toBe(true);
    await input.fill('C:\\Users\\示例');await expect(root.getByRole('button',{name:'前往'})).toBeVisible();
    await page.waitForTimeout(320);
    expect(await page.evaluate(()=>hostBrowser.queries.some(([path,q])=>path.startsWith('C:')||q?.startsWith('C:')))).toBe(false);
    await page.evaluate(()=>{hostBrowser.finish();delete hostBrowser.finish;});
    await root.getByRole('button',{name:'前往'}).click();await expect(root.locator('.wb-path')).toHaveText('示例');
    await expect(input).toHaveValue('');
    await input.fill('\\\\host\\share\\readme.md');
    await input.press('Enter');
    await expect.poll(()=>page.evaluate(()=>[hostBrowser.opened,hostBrowser.refs])).toEqual([['\\\\host\\share\\readme.md'],pick?['\\\\host\\share\\readme.md']:[]]);
    if(!pick){
      await root.getByLabel('文件选项').click();await page.getByText('返回项目文件夹',{exact:true}).click();
      await root.getByLabel('查看目录层级与完整路径').click();
      await expect(page.locator('.wb-full-path')).toHaveText('/本地文稿/想法');await page.keyboard.press('Escape');
    }
  }
});

test('folder hints retain search, address and scroll while sorting a full page needs no read',async({page})=>{
  await page.addStyleTag({url:'/workbench.css'});
  const result=await page.evaluate(async()=>{
    const wb=Object.create(FileWorkbench.prototype),body=document.createElement('div');
    body.className='wb-browser';body.style.cssText='position:fixed;inset:0;height:480px;z-index:100000';
    document.body.append(body);
    const tab={id:'files',body},session={id:'thread',key:'test',host:'local',directory:'',search:'',hidden:false,active:'files',files:[tab]};
    let hint,count=0;
    window.BridgeUpdates={canObserveWorkspace:()=>true,listen(spec,cb){hint=cb;return ()=>{};}};
    Object.assign(wb,{current:session,sessions:new Map([[session.key,session]]),refreshThumbnails(){},canSplit:()=>false,
      async request(url){
        const q=new URL(url,location.href).searchParams;
        if(!q.has('observe'))throw Error('missing observer');
        count++;
        const entries=Array.from({length:80},(_,i)=>({kind:'file',name:String(i).padStart(2,'0'),path:'/demo/'+i,size:i}));
        return {path:'/demo',parentPath:'/',projectPath:'/demo',total:80,entries,nextOffset:null,
          viewVersion:String(count).repeat(24),workspaceWatch:'a'.repeat(32)};
      }});
    await wb.directory(session,tab,'');
    const search=body.querySelector('input[type=search]'),sort=body.querySelector('select'),path=body.querySelector('.wb-path');
    sort.value='size-desc';sort.onchange();
    const first=tab.list.firstChild.dataset.path;
    search.value='77';search.form.onsubmit({preventDefault(){}});
    const filtered=tab.list.children.length;
    search.value='';search.form.onsubmit({preventDefault(){}});
    const reads=count;
    path.click();if(search.value!=='/demo')throw Error('missing full path');
    search.value='/unsubmitted';search.focus();
    tab.list.scrollTop=350;
    await hint();
    return {first,filtered,reads,count,focus:document.activeElement===search,search:search.value,path:path.title,scroll:tab.list.scrollTop};
  });
  expect(result).toEqual({first:'/demo/79',filtered:1,reads:1,count:2,focus:true,search:'/unsubmitted',path:'/demo',scroll:350});
});

test('file actions preserve the extension and reader controls stay reachable on narrow screens',async({page},info)=>{
  await page.setViewportSize({width:320,height:680});
  const name='移动端验收记录_'+'v2-screenshot-'.repeat(10)+'说明.md';
  await page.evaluate(async name=>{
    await BridgeFeatures.load('chat');BridgeI18n.setLanguage('zh');
    document.documentElement.dataset.theme='light';
    const chat=document.getElementById('paged-git-fixture');chat.className='chat';chat.replaceChildren();
    const session={id:'11111111-1111-4111-8111-111111111111',key:'reader',host:'local',active:'chat',files:[]};
    const work=Object.assign(Object.create(FileWorkbench.prototype),{
      current:session,sessions:new Map([[session.key,session]]),scrollPositions:new WeakMap(),canSplit:()=>false,
      select(id){session.active=id;chat.replaceChildren(session.files.find(t=>t.id===id)?.body||'');},
      async request(url){
        if(url.includes('info=1'))return {kind:'file',name,path:name,locatable:true,size:6750,clickDownloadMiB:1};
        return {kind:'text',name,size:6750,text:'# 工作台体验清单\n\n## 阅读与导航\n\n保留原文中的 **重点** 和文件名。\n\n> 复核附件与正文\n\n```js\nconst total = 42;\n```\n\n'+('正文内容。\n\n'.repeat(40))};
      }
    });
    BridgeFileActions.register(chat,work);
    const anchor=document.createElement('a');anchor.href='/api/sessions/'+session.id+'/files/'+'a'.repeat(64);
    anchor.textContent=name;chat.append(anchor);anchor.click();
  },name);
  const sheet=page.locator('.wb-file-sheet[open]'),title=sheet.locator('.wb-sheet-title');
  await expect(sheet.getByText('预览文件')).toBeVisible();await expect(title).toBeEnabled();
  await expect(title.locator('strong')).toHaveText(name);await expect(sheet.getByText('完整名称')).toBeVisible();
  const fits=el=>el.scrollWidth<=el.clientWidth+1&&el.getBoundingClientRect().right<=innerWidth+1;
  expect(await sheet.evaluate(fits)).toBe(true);
  await expect(sheet.getByRole('button',{name:'关闭',exact:true})).toBeInViewport();
  await page.screenshot({path:info.outputPath('actions.png')});
  await title.click();await expect(title).toHaveAttribute('aria-expanded','true');
  expect(await sheet.evaluate(fits)).toBe(true);await expect(sheet.locator('[download]')).toBeInViewport();
  await sheet.getByText('预览文件').click();
  const reader=page.locator('.wb-preview'),toolbar=reader.locator('.wb-preview-actions');
  await expect(reader.locator('h1')).toHaveText('工作台体验清单');
  await expect(reader.locator('.wb-download')).toBeInViewport();await expect(toolbar).toBeInViewport();
  expect(await toolbar.evaluate(fits)).toBe(true);
  const heading=reader.locator('h1');
  expect(await heading.evaluate(h=>getComputedStyle(h).color===getComputedStyle(h.closest('.wb-preview-content')).color)).toBe(true);
  for(const item of ['.wb-source-copy','.wb-preview-expand','.wb-font-menu summary']){
    const action=toolbar.locator(item);
    await expect(action).toHaveCSS('display','flex');
    await expect(action).toHaveCSS('align-items','center');
    await expect(action).toHaveCSS('justify-content','center');
  }
  await page.screenshot({path:info.outputPath('reader.png')});
  await toolbar.getByText('Aa').click();await toolbar.getByRole('button',{name:'增大所有文件字号'}).click();
  await expect(toolbar.locator('output')).toHaveText('15px');
  await toolbar.getByRole('button',{name:'增大所有文件字号'}).click();
  await expect(toolbar.locator('output')).toHaveText('16px');await heading.click();
  await expect(toolbar.locator('output')).toBeHidden();
  await toolbar.getByText('源代码').click();await expect(reader.locator('.wb-source')).toContainText('# 工作台体验清单');
  await toolbar.getByText('阅读',{exact:true}).click();await expect(heading).toBeVisible();
  await page.evaluate(()=>{document.documentElement.dataset.theme='dark';BridgeI18n.setLanguage('en');BridgeI18n.apply(document.querySelector('.wb-preview'));});
  expect(await toolbar.evaluate(fits)).toBe(true);
  await page.screenshot({path:info.outputPath('reader-dark.png')});
  await toolbar.locator('.wb-preview-expand').click();await expect(reader.locator('.wb-preview-head')).toBeHidden();
  await expect(toolbar.locator('.wb-preview-expand')).toBeInViewport();await expect(toolbar.locator('.wb-font-menu')).toBeHidden();
  await page.keyboard.press('Escape');await expect(reader.locator('.wb-preview-head')).toBeVisible();
  await reader.locator('.wb-preview-back').click();await expect(reader).toHaveCount(0);
});

test('changed file offers an accessible refresh without refetching or replacing the visible text',async({page})=>{
  await page.addStyleTag({url:'/workbench.css'});
  const before=await page.evaluate(async()=>{
    const wb=Object.create(FileWorkbench.prototype),session={id:'thread',key:'read',host:'local',files:[]};
    let hint;
    window.previewReads=0;
    window.BridgeUpdates={canObserveWorkspace:()=>true,listen(spec,cb){hint=cb;return ()=>{};}};
    Object.assign(wb,{current:session,sessions:new Map([[session.key,session]]),notify(){},canSplit:()=>false,
      select(id){
        session.active=id;
        const view=session.files[0].body;
        view.style.cssText='position:fixed;inset:0;height:540px;background:var(--page);z-index:100000';
        document.body.append(view);
      },
      async request(){
        ++previewReads;
        return {workspaceWatch:'a'.repeat(32),name:'notes.txt',kind:'text',size:2000,text:('version '+previewReads+'\n').repeat(180)};
      }});
    await wb.preview(session,{name:'notes.txt',path:'/demo/notes.txt'});
    const body=session.files[0].body;
    const reading=body.querySelector('.wb-preview-content');
    reading.scrollTop=210;
    await hint();
    return {calls:previewReads,stored:reading.isConnected&&reading.textContent.includes('version 1'),scroll:reading.scrollTop};
  });
  expect(before).toEqual({calls:1,stored:true,scroll:210});
  const reload=page.getByRole('button',{name:'文件已更改，刷新'});
  await expect(reload).toBeVisible();
  expect(await reload.evaluate(button=>{
    const range=document.createRange();range.selectNodeContents(button);
    return range.getClientRects().length;
  })).toBe(1);
  await expect(page.locator('.wb-preview-head')).toBeInViewport();
  expect(await page.locator('.wb-preview-head').evaluate(n=>n.scrollWidth<=n.clientWidth+1)).toBe(true);
  await reload.click();
  await expect(page.locator('.wb-preview .wb-source-body')).toContainText('version 2');
  expect(await page.evaluate(()=>[previewReads,document.querySelector('.wb-preview-content').scrollTop])).toEqual([2,210]);
});

test('a change hint defers replacing an open diff and never discards a commit draft',async({page})=>{
  const result=await page.evaluate(async()=>{
    const p=pagedGit;
    p.workbench.isVisible=()=>true;
    const original=p.workbench.request;
    let reads=0;
    p.workbench.request=async(url,body)=>{
      reads++;
      const q=new URL(url,location.href).searchParams;
      if(q.get('operation')==='git-diff')return {kind:'diff',path:'file-000.txt',section:'staged',text:'+draft\n',diffVersion:'a'.repeat(24)};
      return original(url,body);
    };
    window.gitFixtureKind='staged';
    await p.load();
    await p.show(p.state.entries[0],'staged',p.list.querySelector('[data-path]'));
    const detail=p.detail.querySelector('.wb-git-diff'),a=reads;
    await p.changed();
    const held=detail.isConnected&&p.deferred&&reads===a&&!!p.detail.querySelector('.wb-preview-refresh');
    p.tab.body.querySelector('.wb-float-close').click();
    while(p.loading)await new Promise(resolve=>requestAnimationFrame(resolve));
    const refreshed=reads>a;
    p.commitDialog();
    const draft=p.openDialog.querySelector('textarea');draft.value='work in progress';draft.focus();
    await p.changed();
    const kept=p.openDialog.open&&draft.value==='work in progress'&&p.deferred;
    p.openDialog.close();
    return {held,refreshed,kept};
  });
  expect(result).toEqual({held:true,refreshed:true,kept:true});
});
