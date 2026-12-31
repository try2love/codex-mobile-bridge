'use strict';
const {test,expect}=require('@playwright/test');

for(const provider of ['claude','deepseek','zcode','antigravity'])test(provider+' opens applied edits from the desktop chat footer',async({page,context,baseURL})=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  const errors=[],reads=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.on('request',request=>{
    const url=new URL(request.url());
    if(url.pathname==='/__turn_review/'+provider&&url.searchParams.get('mode')==='body')reads.push(Object.fromEntries(url.searchParams));
  });
  await page.goto('/?case=success');
  await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async provider=>{
    await BridgeFeatures.load('chat');BridgeUpdates.suspend();
    const root=document.createElement('div');root.className='app';root.dataset.reviewAgent='';
    root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:20';document.body.append(root);
    const view=new DesktopSessionsView({root,select:document.createElement('select'),notify(){},onSelect(){},csrf:()=>'',onUnauthorized(){},
      request:async()=>({sessions:[],connected:true})});
    view.setClientStates([{id:provider,name:provider,enabled:true,connected:true,historyAvailable:true}]);
    await view.choose(provider);view.prepareChat('fixture');
    await BridgeChatSyncCache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'edit-fixture'});
    const target={scope:BridgeChatSync.scope(provider,'local','fixture'),provider,url:'/__turn_review/'+provider,
      offline:true,request:async url=>(await fetch(url)).json()};
    const initial={promise:BridgeChatSync.read(target,'recent').then(page=>({page})),valid:()=>true,close(){},cancel(){}};
    await view.startHistorySync(target,initial,()=>true,view.generation,view.detailRevision);
  },provider);
  const root=page.locator('[data-review-agent]');
  await root.locator('.edited-files-label').click();
  const button=root.locator('button.edited-files-path');
  await expect(button).toContainText('名字.py');
  expect(reads).toHaveLength(0);
  await button.click();
  await expect(root.locator('.chat-diff-line.removed')).toContainText('before');
  await expect(root.locator('.chat-diff-line.added')).toContainText('after');
  const addedNumber=root.locator('.chat-diff-line.added .chat-diff-number').last();
  if(['deepseek','antigravity'].includes(provider))await expect(addedNumber).toBeHidden();
  else await expect(addedNumber).toHaveText('13');
  expect(reads).toHaveLength(1);
  expect(reads[0]).toMatchObject({fileIndex:'0',offset:'0'});
  expect(reads[0].key&&reads[0].version&&!reads[0].path).toBeTruthy();
  expect(errors).toEqual([]);
});

test('edited files fetch only the selected native patch through session sync',async({page,context,baseURL},testInfo)=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  const reads=[];
  page.on('request',request=>{
    const url=new URL(request.url());
    if(url.pathname==='/__turn_review'&&url.searchParams.get('mode')==='body')reads.push(Object.fromEntries(url.searchParams));
  });
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  const refreshed=await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');BridgeUpdates.suspend();
    document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');
    workbench.open('review-fixture','local',{cwd:'/fixture'});
    await BridgeChatSyncCache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'review-fixture'});
    const target={scope:BridgeChatSync.scope('codex','local','review-fixture'),url:'/__turn_review',request:async url=>(await fetch(url)).json()};
    const timeline=new ChatTimeline({url:()=>target.url,request:target.request,syncTarget:target,renderMeta(){},status(){},renderText:renderMarkdown,
      onFile:(path,row,index,reader)=>workbench.reviewTurn({row,index,readPatch:(...args)=>reader.readPatch(...args)})});
    const legacy=await target.request('/__turn_review_legacy?mode=recent');
    await BridgeChatSyncCache.write(target.scope,'recent',{},legacy);
    timeline.sync.accept(legacy,{cached:true});
    const old=legacy.rows.find(row=>row.fileSummary);
    const recent=await timeline.sync.read('recent');
    timeline.sync.accept(recent);
    const current=recent.rows.find(row=>row.fileSummary);
    return current.key===old.key&&current.version!==old.version;
  });
  expect(refreshed).toBe(true);
  await page.locator('.edited-files-label').click();
  const files=page.locator('button.edited-files-path');
  await expect(files).toHaveCount(3);
  expect(reads).toHaveLength(0);
  await files.nth(1).click();
  const cards=page.locator('.chat-diff-file');
  await expect(cards.nth(1).locator('.chat-diff-line.removed')).toContainText('ready = False');
  await expect(cards.nth(1).locator('.chat-diff-line.added')).toContainText('ready = True');
  await expect(page.locator('.chat-diff-line')).toHaveCount(2);
  await cards.first().locator('summary').first().click();
  await expect(cards.first().locator('.chat-diff-line.added')).toContainText('new_title');
  await expect.poll(()=>cards.first().evaluate(node=>node.getAnimations().length)).toBe(0);
  await expect(cards.first().locator('.chat-diff-line.added')).toBeVisible();
  await expect(page.locator('.chat-review-state')).toHaveCount(0);
  await page.screenshot({path:testInfo.outputPath('native-patches.png')});
  await cards.last().locator('summary').first().click();
  await expect(cards.last().locator('.chat-review-state')).toHaveText('此记录未保存补丁');
  expect(reads.map(r=>r.fileIndex)).toEqual(['1','0','2']);
  expect(reads.every(r=>r.key&&r.version&&r.offset==='0'&&!r.path)).toBe(true);
});

test('turn context expands in both directions and shows only the historical file',async({page,context,baseURL},testInfo)=>{
  const errors=[],reads=[];
  page.on('pageerror',error=>errors.push(error.message));
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  page.on('request',request=>{
    const url=new URL(request.url());
    if(url.pathname==='/__turn_context'&&url.searchParams.has('fileContext'))reads.push(Object.fromEntries(url.searchParams));
  });
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');BridgeUpdates.suspend();
    document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');
    workbench.open('context-fixture','local',{cwd:'/fixture'});
    const target={url:'/__turn_context',request:async url=>(await fetch(url)).json()};
    const timeline=new ChatTimeline({url:()=>target.url,request:target.request,syncTarget:target,renderMeta(){},status(){},renderText:renderMarkdown,
      onFile:(path,row,index,reader)=>workbench.reviewTurn({row,index,readPatch:(...args)=>reader.readPatch(...args)})});
    timeline.sync.accept(await timeline.sync.read('recent'));
  });
  await page.locator('.edited-files-label').click();
  await page.locator('button.edited-files-path').click();
  const root=page.locator('.chat-diff-file[open]');
  const click=name=>root.getByRole('button',{name,exact:true}).click();
  const code=root.locator('.chat-diff-line code');
  await expect(code).toHaveCount(17);
  await expect(code.first()).toContainText('line 23');
  await expect(code.last()).toContainText('line 63');
  await expect(root).not.toContainText('@@');
  await expect(root.locator('.chat-diff-gap')).toHaveCount(3);
  expect(reads).toHaveLength(0);
  await expect.poll(()=>root.evaluate(node=>node.closest('.chat-review').getAnimations().length)).toBe(0);
  await page.screenshot({path:testInfo.outputPath('context.png')});
  await click('展开上方 20 行');
  await expect(code.first()).toContainText('line 3');
  await click('展开上方 2 行');
  await expect(code.first()).toContainText('line 1"');
  await click('向上展开 20 行');
  await expect(code.filter({hasText:'line 37"'})).toHaveCount(1);
  await click('展开中间 7 行');
  await click('展开下方 20 行');
  await expect(code.last()).toContainText('line 83');
  const last=root.locator('.chat-diff-line').last();
  await expect(last.locator('.chat-diff-number')).toHaveText(['83','84']);
  await click('文件选项');await click('查看完整文件');
  await expect(code).toHaveCount(101);
  await expect(root.locator('.chat-diff-line.removed,.chat-diff-line.added')).toHaveCount(0);
  await expect(code.nth(25)).toContainText('changed 26');
  await expect(code.nth(60)).toContainText('extra');
  await expect(code.last()).toContainText('line 100');
  await click('返回差异');
  await expect(code.last()).toContainText('line 83');
  await click('文件选项');await click('收起未修改的行');
  await expect(code).toHaveCount(17);
  expect(reads.map(r=>r.offset).sort()).toEqual(['0','20','40','60','80']);
  expect(reads.every(r=>r.key&&r.version&&r.fileIndex==='0'&&!r.path&&r.fileContext==='1')).toBe(true);
  await page.evaluate(()=>document.documentElement.dataset.theme='dark');
  await click('文件选项');
  await page.screenshot({path:testInfo.outputPath('context-dark.png')});
  await page.keyboard.press('Escape');
  await expect(root.locator('.chat-diff-menu')).toHaveCount(0);
  await expect(root).toBeVisible();
  expect(errors).toEqual([]);
});

test('process cards use density, exact copies, bounded scrolling and safe native trailers',async({page,context,baseURL},testInfo)=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  const compact=!testInfo.project.name.endsWith('wide');
  await page.evaluate(async compact=>{
    await BridgeFeatures.load('chat');
    document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');
    workbench.open('process-fixture','local',{cwd:'/fixture'});
    const viewport=document.getElementById('timeline'),container=document.getElementById('messages');container.replaceChildren();
    window.processCommand='printf "你好 🧭" '+'long_argument_'.repeat(50)+'\nsecond command';
    window.processOutput=Array.from({length:50},(_,i)=>'output '+i+' '+ 'content '.repeat(10)).join('\n');
    const row={key:'command',version:'1',turnId:'t',turnStatus:'inProgress',role:'activity',kind:'commandExecution',text:processCommand+'\n\n'+processOutput,activityInputLength:Array.from(processCommand).length,activityOutputOffset:Array.from(processCommand).length+2};
    window.fixtureTimeline=new ChatTimeline({viewport,container,request:async()=>({}),url:()=>'',renderText:renderMarkdown});fixtureTimeline.rows.set('command',{row});
    const command=fixtureTimeline.renderRow(row,true);command.dataset.key=row.key;
    const second=fixtureTimeline.renderRow({...row,key:'command2',text:'echo done',activityInputLength:9,activityOutputOffset:9},false);second.dataset.key='command2';
    container.append(...groupChatProcessNodes(container,[command,second],{compact}));
    container.append(renderChatAgentEvent({agentEvent:{event:'completed',agents:[{id:'fixture-agent',name:'reviewer',status:'completed'}]}}));
    const answer=fixtureTimeline.renderRow({key:'answer',role:'assistant',phase:'commentary',text:'Visible explanation\n\n'+Array.from({length:60},()=> 'Answer content.').join('\n\n')},false);answer.dataset.key='answer';container.append(answer);
    window.clipboardCopies=[];BridgeClipboard.copy=async getText=>{clipboardCopies.push(await getText());return true;};
  },compact);
  await expect(page.locator('[data-key=command] > summary .chat-process-icon')).toBeVisible();
  expect(await page.locator('[data-key=command] > summary .chat-activity-text').evaluate(n=>n.scrollWidth>n.clientWidth)).toBe(true);
  const command=page.locator('[data-key=command]');
  await command.getByRole('button',{name:'复制命令',exact:true}).click();
  await command.getByRole('button',{name:'复制输出',exact:true}).click();
  expect(await page.evaluate(()=>clipboardCopies[0]===processCommand&&clipboardCopies[1]===processOutput)).toBe(true);
  await expect(command.locator('.chat-process-copy[data-copied=true]')).toHaveCount(2);
  await expect(command.locator('.chat-process-copy[data-copied=true]')).toHaveCount(0,{timeout:4000});
  const input=command.locator('[data-part=input]');
  await input.getByRole('button',{name:'取消自动换行',exact:true}).click();
  expect(await input.locator('pre').evaluate(n=>n.scrollWidth>n.clientWidth)).toBe(true);
  await input.locator('summary').click();await expect(input).not.toHaveAttribute('open');
  await input.locator('summary').click();await expect(input).toHaveAttribute('open');await expect.poll(()=>input.evaluate(n=>!!n.__disclosureAnimation)).toBe(false);
  const output=command.locator('[data-part=output]');
  await expect(output.locator('summary')).toBeVisible();
  await output.locator('summary').click();await expect(output).not.toHaveAttribute('open');
  await expect(input).toHaveAttribute('open');
  await output.getByRole('button',{name:'复制输出',exact:true}).click();
  await expect(output).not.toHaveAttribute('open');
  expect(await page.evaluate(()=>clipboardCopies.at(-1)===processOutput)).toBe(true);
  await output.locator('summary').click();await expect(output).toHaveAttribute('open');
  await expect.poll(()=>output.evaluate(n=>!!n.__disclosureAnimation)).toBe(false);
  for(const [density,gap] of [['compact',4],['standard',6],['relaxed',8]]){
    const values=await page.evaluate(density=>{
      BridgeAppearance.preview({...BridgeAppearance.get(),density,fontSize:19});
      const answer=document.querySelector('[data-key=answer]');return {gap:parseFloat(getComputedStyle(answer).marginTop),agentGap:parseFloat(getComputedStyle(document.querySelector('.chat-agent-event')).marginTop),font:getComputedStyle(answer.querySelector('.message-copy')).fontSize,who:getComputedStyle(answer.querySelector('.who')).fontSize};
    },density);
    expect(values).toEqual({gap,agentGap:gap,font:'19px',who:'19px'});
  }
  if(compact){
    const group=page.locator('.chat-process-group-body').first();
    expect(await group.evaluate(n=>n.getBoundingClientRect().height/innerHeight)).toBeCloseTo(.35,2);
    await group.evaluate(n=>n.scrollTop=n.scrollHeight);await group.hover();
    const before=await page.locator('#timeline').evaluate(n=>n.scrollTop);await page.mouse.wheel(0,180);
    await expect.poll(()=>page.locator('#timeline').evaluate(n=>n.scrollTop)).toBeGreaterThan(before);
    await group.evaluate(n=>n.scrollTop=0);await group.hover();const middle=await page.locator('#timeline').evaluate(n=>n.scrollTop);await page.mouse.wheel(0,-120);
    await expect.poll(()=>page.locator('#timeline').evaluate(n=>n.scrollTop)).toBeLessThan(middle);
    await command.locator(':scope > summary').click();await expect(command).not.toHaveAttribute('open');
    const contentHeight=await group.evaluate(n=>[...n.children].reduce((sum,child)=>sum+child.getBoundingClientRect().height+parseFloat(getComputedStyle(child).marginTop),0));
    expect(await group.evaluate(n=>n.getBoundingClientRect().height)).toBeCloseTo(contentHeight,0);
    expect(contentHeight).toBeLessThan(100);
    const parent=page.locator('.chat-process-group').first();
    await parent.locator('.chat-process-group-toggle').click();
    await expect.poll(()=>parent.locator('.chat-process-group-region').evaluate(n=>n.getBoundingClientRect().height)).toBeLessThan(1);
  }
  const sanitized=await page.evaluate(()=>{
    const n=document.createElement('div');n.__visualizeAssistant=true;n.__chatAttachments=[{type:'localImage',path:'/fixture/image.png'}];
    renderMarkdown(n,'Visible answer\n\n<oai-mem-citation>\n<citation_entries>\nMEMORY.md:1-2\n</citation_entries>\n<rollout_ids>\nx\n</rollout_ids>\n</oai-mem-citation>');
    const text=n.textContent;renderMarkdown(n,'Image\n\n<image name=[Image #1] path="/fixture/image.png">\n</image>');
    renderChatAttachments(n,[{type:'localImage',name:'image.png',path:'/fixture/image.png',desktopId:'image'}],{url:()=>({original:'/authorized/image',preview:'/authorized/thumb'})});
    return {text,images:n.querySelector('.attachment-tile')?.getAttribute('href'),raw:n.textContent.includes('<image')};
  });
  expect(sanitized).toEqual({text:'Visible answer',images:'/authorized/image',raw:false});
});

test('completed file summary keeps readable counts and separates the next input',async({page,context,baseURL},testInfo)=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');
    workbench.open('footer-fixture','local',{cwd:'/fixture'});
    const container=document.getElementById('messages');container.replaceChildren();
    const timeline=new ChatTimeline({viewport:document.getElementById('timeline'),container,request:async()=>({}),url:()=>'',renderText:renderMarkdown,onFile:(path,row,index)=>{window.selectedFile={path,key:row.key,index};}});
    const files=[{path:'src/'+('long_filename_'.repeat(12))+'.py',added:12,removed:5},{path:'src/app.js',added:3,removed:1}];
    for(const row of [{key:'compact',role:'activity',kind:'contextCompaction',turnId:'first'},
      {key:'done',role:'assistant',text:'Changes are ready.',turnId:'first',phase:'final_answer'},
      {key:'footer',role:'fileChanges',turnId:'first',fileSummary:{count:2,added:15,removed:6,basis:'net',files}},
      {key:'input',role:'user',turnId:'second',text:'Please continue.'}]){
      const node=timeline.renderRow(row,true);node.dataset.key=row.key;container.append(node);
    }
  });
  const footer=page.locator('.edited-files-card');
  await expect(footer.locator('.chat-filename-extension')).toHaveText(['.py','.js']);
  for(const theme of ['light','dark']){
    await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);
    const counts=await footer.locator('li').first().evaluate(node=>({
      added:getComputedStyle(node.querySelector('.edited-files-added')).color,
      removed:getComputedStyle(node.querySelector('.edited-files-removed')).color,
      name:[node.querySelector('button'),...node.querySelector('button').children].map(n=>getComputedStyle(n).textDecorationLine),
      accent:getComputedStyle(document.documentElement).getPropertyValue('--accent').trim(),
      error:getComputedStyle(document.documentElement).getPropertyValue('--error').trim()
    }));
    const resolved=await page.evaluate(({accent,error})=>{const n=document.createElement('span');document.body.append(n);n.style.color=accent;const a=getComputedStyle(n).color;n.style.color=error;const e=getComputedStyle(n).color;n.remove();return {a,e};},counts);
    expect(counts.added).toBe(resolved.a);expect(counts.removed).toBe(resolved.e);
    expect(counts.name.every(value=>value==='none')).toBe(true);
  }
  for(const [density,pt] of [['compact',6],['standard',8],['relaxed',10]]){
    const gap=await page.evaluate(density=>{BridgeAppearance.preview({...BridgeAppearance.get(),density});const before=document.querySelector('[data-key=footer]'),after=document.querySelector('[data-key=input]');return after.getBoundingClientRect().top-before.getBoundingClientRect().bottom;},density);
    expect(gap).toBeCloseTo(pt*4/3,1);
  }
  await footer.locator('button.edited-files-path').nth(1).click();
  expect(await page.evaluate(()=>selectedFile)).toEqual({path:'src/app.js',key:'footer',index:1});
  await page.screenshot({path:testInfo.outputPath('polished-files.png')});
});

test('native patch syntax, change colors and shared message spacing survive wrap and theme changes',async({page,context,baseURL},testInfo)=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  const compact=!testInfo.project.name.endsWith('wide');
  await page.evaluate(async compact=>{
    await BridgeFeatures.load('chat');
    document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');
    workbench.open('syntax-review','local',{cwd:'/fixture'});
    const timeline=new ChatTimeline({viewport:document.getElementById('timeline'),container:document.getElementById('messages'),request:async()=>({}),url:()=>'',renderText:renderMarkdown});
    const container=document.getElementById('messages');container.replaceChildren();container.classList.toggle('chat-compact-layout',compact);
    for(const role of ['user','assistant'])container.append(timeline.renderRow({key:role,role,kind:role==='user'?'userMessage':'agentMessage',text:'First paragraph.\n\nSecond paragraph.',model:'gpt-5',effort:'high',timestamp:1700000000000},false));
    window.patchSource=['diff --git a/source.cjs b/source.cjs','--- a/source.cjs','+++ b/source.cjs','@@ -1,4 +1,4 @@','-/* previous comment','-const retired = 1;','-*/','-const label = "old";','+const next = `first','+second`;','+// current comment','+const label = "<img src=x onerror=alert(1)>";','@@ -5 +5 @@','---old;','+++next;','@@ @@','--- previous;','+++ current;'].join('\n');
    window.patchReads=0;window.patchSplit=patchSource.indexOf('onerror')+3;
    workbench.reviewTurn({row:{key:'colors',version:'v1',fileSummary:{basis:'recorded',files:[{path:'source.cjs',added:5,removed:5}]}},index:0,readPatch:async()=>{
      const first=++patchReads===1;return {available:true,text:first?patchSource.slice(0,patchSplit):patchSource.slice(patchSplit),next:first?patchSplit:null};
    }});
  },compact);
  await expect(page.locator('.chat-diff-line.added .token.keyword').first()).toHaveText('const');
  const options=page.getByRole('button',{name:'文件选项',exact:true});
  const copy=page.getByRole('button',{name:'复制差异文本',exact:true});
  await expect(copy).toHaveCount(0);
  await options.click();await expect(copy).toBeDisabled();await options.click();
  await page.getByRole('button',{name:'加载后续补丁',exact:true}).click();
  await options.click();await expect(copy).toBeEnabled();await options.click();
  await expect(page.locator('.chat-diff-line.added')).toHaveCount(6);
  await expect(page.locator('.chat-diff-line.removed')).toHaveCount(6);
  await expect(page.locator('.chat-diff-line.removed').nth(1).locator('.token.comment')).toContainText('const retired');
  await expect(page.locator('.chat-diff-line.added').nth(1).locator('.token.string').first()).toContainText('second');
  await expect(page.locator('.chat-diff-line.added').nth(4)).toContainText('+++next;');
  await expect(page.locator('.chat-diff-line.added').last()).toContainText('+++ current;');
  await expect(page.locator('.chat-diff-line.removed').last()).toContainText('--- previous;');
  await expect(page.locator('.chat-diff-line.added .chat-diff-number').last()).toBeHidden();
  expect(await page.locator('.chat-diff-content img').count()).toBe(0);
  for(const theme of ['light','dark']){
    await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);
    const colors=await page.evaluate(()=>{
      const added=document.querySelector('.chat-diff-line.added'),removed=document.querySelector('.chat-diff-line.removed');
      return {added:getComputedStyle(added).backgroundColor,removed:getComputedStyle(removed).backgroundColor,keyword:getComputedStyle(added.querySelector('.token.keyword')).color,code:getComputedStyle(added.querySelector('code')).color};
    });
    expect(colors.added).toBe(theme==='light'?'rgb(231, 243, 235)':'rgb(32, 56, 41)');
    expect(colors.removed).toBe(theme==='light'?'rgb(251, 233, 235)':'rgb(67, 41, 41)');
    expect(colors.keyword).not.toBe(colors.code);
  }
  await page.evaluate(()=>{window.BridgeClipboard.copy=getText=>{window.copiedPatch=getText();return true;};});
  await options.click();await copy.click();
  await expect(options.locator('svg')).toHaveCount(1);
  await expect(page.locator('.chat-diff-copied')).toHaveText('已复制');
  expect(await page.evaluate(()=>copiedPatch===patchSource&&patchReads===2)).toBe(true);
  await page.locator('.chat-review-head button[aria-label="关闭"]').click();await expect(page.locator('.chat-review')).toHaveCount(0);
  const gaps=await page.evaluate(()=>{
    const user=document.querySelector('.message.user'),assistant=document.querySelector('.message.assistant');
    const measure=node=>({bodyToActions:node.querySelector('.message-actions').getBoundingClientRect().top-node.querySelector('.message-body').getBoundingClientRect().bottom,
      trailingParagraph:parseFloat(getComputedStyle(node.querySelector('.markdown-body').lastElementChild).marginBottom),buttonHeight:node.querySelector('.message-copy').getBoundingClientRect().height,
      outerGap:parseFloat(getComputedStyle(node).marginTop),configuredGap:parseFloat(getComputedStyle(node).getPropertyValue('--message-gap'))});
    return {user:measure(user),assistant:measure(assistant),bottom:parseFloat(getComputedStyle(user.querySelector('.message-body')).paddingBottom),heading:parseFloat(getComputedStyle(assistant.querySelector('.who')).marginBottom)};
  });
  expect(gaps.user.bodyToActions).toBe(6);
  expect(gaps.assistant.bodyToActions).toBe(6);
  expect(gaps.bottom).toBe(6);expect(gaps.heading).toBe(6);
  expect(gaps.user.trailingParagraph).toBe(0);expect(gaps.assistant.trailingParagraph).toBe(0);
  expect(gaps.user.outerGap).toBe(0);
  expect(gaps.assistant.outerGap).toBeCloseTo(gaps.assistant.configuredGap,1);
  expect(gaps.user.buttonHeight).toBeGreaterThanOrEqual(32);
});

test('password fallback is reachable even with an authenticated gateway session',async({page,context,baseURL})=>{
  const writes=[];
  await context.route('**/*',route=>{
    if(new URL(route.request().url()).origin!==baseURL)return route.abort();
    if(route.request().method()==='POST')writes.push(new URL(route.request().url()).pathname);
    return route.continue();
  });
  await page.goto('/?case=session-menu&login=password#saved-chat~local');
  await expect(page.locator('#credentials')).toBeVisible();
  await expect(page.locator('#app')).toBeHidden();
  await expect(page.locator('#password')).toBeVisible();
  expect(new URL(page.url()).searchParams.has('login')).toBe(false);
  expect(new URL(page.url()).hash).toBe('#saved-chat~local');
  expect(writes.filter(path=>/logout|revoke|pair/.test(path))).toEqual([]);
});

test('turn diff and child details retain chat, draft, file extension and viewport state',async({page,context,baseURL},testInfo)=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');
    workbench.open('review-fixture','local',{cwd:'/fixture'});
    document.getElementById('message').value='Unsent review draft';
    document.getElementById('messages').textContent='Saved conversation reading position';
    const path='src/'+('long-file-name-'.repeat(9))+'.typescript';
    window.reviewEvidence={calls:[],row:{key:'native-footer',version:'native-v1',turnId:'old-turn',fileSummary:{count:2,added:2,removed:2,basis:'net',files:[{path,added:1,removed:1},{path:'deleted.py',added:0,removed:1}]}}};
    window.openTurnReview=()=>workbench.reviewTurn({row:reviewEvidence.row,index:0,readPatch:async(row,fileIndex,offset)=>{
      reviewEvidence.calls.push({key:row.key,version:row.version,fileIndex,offset});
      return {key:row.key,version:row.version,fileIndex,offset,available:true,text:fileIndex===0?'@@ -1 +1 @@\n-old\n+native turn patch '+('long_identifier_'.repeat(45)):'@@ -1 +0,0 @@\n-deleted',next:null};
    }});
    openTurnReview();
  });
  await expect(page.locator('.chat-diff-line.added')).toContainText('native turn patch');
  await expect(page.locator('.chat-filename-extension').first()).toHaveText('.typescript');
  expect(await page.evaluate(()=>workbench.splitMode)).toBe(testInfo.project.name.endsWith('wide'));
  expect(await page.evaluate(()=>getComputedStyle(workbench.mainPane).display)).not.toBe('none');
  await expect(page.locator('#message')).toHaveValue('Unsent review draft');
  const wrap=page.locator('.chat-review-icon[aria-pressed]');
  const compact=!testInfo.project.name.endsWith('wide');
  await expect(wrap).toHaveAttribute('aria-pressed',String(compact));
  if(compact)await wrap.click();
  const horizontal=await page.locator('.chat-diff-lines').first().evaluate(node=>{
    window.savedPatchNodes=[...node.children];window.savedPatchText=node.textContent;
    node.scrollLeft=80;return {scroll:node.scrollLeft,overflow:node.scrollWidth-node.clientWidth};
  });
  expect(horizontal.overflow).toBeGreaterThan(80);expect(horizontal.scroll).toBe(80);
  const patchReads=await page.evaluate(()=>reviewEvidence.calls.length);
  await wrap.click();
  expect(await page.locator('.chat-diff-lines').first().evaluate(node=>node.scrollWidth-node.clientWidth)).toBeLessThanOrEqual(1);
  expect(await page.locator('.chat-diff-lines').first().evaluate(node=>node.textContent===savedPatchText&&savedPatchNodes.every((line,i)=>line===node.children[i]))).toBe(true);
  await expect(page.locator('.chat-diff-file[open]')).toHaveCount(1);
  await wrap.click();
  expect(await page.locator('.chat-diff-lines').first().evaluate(node=>node.scrollLeft)).toBe(80);
  await wrap.click();
  expect(await page.evaluate(()=>reviewEvidence.calls.length)).toBe(patchReads);
  const before=await page.evaluate(()=>{window.savedReviewBody=workbench.panel.firstElementChild;return reviewEvidence.calls.length;});
  const wide=testInfo.project.name.endsWith('wide');await page.setViewportSize(wide?{width:390,height:844}:{width:1440,height:900});
  await expect.poll(()=>page.evaluate(()=>workbench.splitMode)).toBe(!wide);
  expect(await page.evaluate(()=>savedReviewBody===workbench.panel.firstElementChild)).toBe(true);
  await expect(wrap).toHaveAttribute('aria-pressed','true');
  expect(await page.evaluate(()=>reviewEvidence.calls.length)).toBe(before);
  await page.locator('.chat-diff-file').nth(1).locator('summary').first().click();
  await expect(page.locator('.chat-diff-line.removed').last()).toContainText('-deleted');
  await page.locator('.chat-review-head button[aria-label="收起所有文件"]').click();
  await expect(page.locator('.chat-diff-file[open]')).toHaveCount(0);
  await page.locator('.chat-review-head button[aria-label="关闭"]').click();
  await expect(page.locator('.chat-review')).toHaveCount(0);
  await expect(page.locator('#message')).toHaveValue('Unsent review draft');
  await page.evaluate(()=>openTurnReview());
  await expect(page.locator('.chat-review-icon[aria-pressed]')).toHaveAttribute('aria-pressed','true');
  await page.locator('.chat-review-head button[aria-label="关闭"]').click();
  await expect(page.locator('.chat-review')).toHaveCount(0);
  await page.evaluate(()=>workbench.reviewTurn({row:reviewEvidence.row,agent:{id:'child-only',name:'review'},readAgent:async id=>{
    reviewEvidence.agent=id;return {historyComplete:true,turns:[{status:'completed',messages:[{role:'assistant',text:'Recorded child result'}]}]};
  }}));
  await expect(page.locator('.chat-review-agent-message')).toContainText('Recorded child result');
  await expect(page.locator('.chat-review-agent-summary')).toContainText('最近记录');
  expect(await page.evaluate(()=>reviewEvidence.agent)).toBe('child-only');
  expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);
  await page.screenshot({path:testInfo.outputPath('review.png')});
});
