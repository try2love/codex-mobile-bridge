'use strict';
const {test,expect}=require('@playwright/test');

async function openAgent(page,provider,{completed=false}={}){
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async({provider,completed})=>{
    await BridgeFeatures.load('chat');
    const root=document.createElement('div');root.className='app';root.dataset.agentFixture='';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:20';document.body.append(root);
    const select=document.createElement('select'),fixture=window.agentFixture={calls:[],copies:[],notices:[]};
    const command='printf "你好 🧭" '+ 'long_argument_'.repeat(22),output=Array.from({length:32},(_,i)=>'line '+i+' '+ 'result '.repeat(15)).join('\n');
    fixture.command=command;fixture.output=output;
    const turn=completed?{turnId:'native-turn',turnStatus:'completed',turnStartedAt:Date.now()-46000,turnCompletedAt:Date.now()}:{turnId:'native-turn',turnStatus:'inProgress'},now=new Date().toISOString();
    fixture.messages=[{id:'user',key:'user',version:'1',role:'user',text:'请检查项目。',timestamp:now,...turn},
      {id:'command',key:'command',version:'1',role:'activity',kind:'commandExecution',text:command+'\n\n'+output,activityInputLength:Array.from(command).length,activityOutputOffset:Array.from(command).length+2,...turn},
      {id:'reasoning',key:'reasoning',version:'1',role:'reasoning',text:'核对实际结果。',...turn},
      {id:'answer',key:'answer',version:'1',role:'assistant',phase:'final_answer',text:'实际结果保留正文颜色。\n\n'+Array(10).fill('继续阅读正文。').join('\n\n'),timestamp:now,forkMessageId:'native-message',...turn}];
    fixture.detail=()=>({connected:true,session:{id:'fixture-chat',title:provider+' 会话',status:'idle',model:'native-model',effort:'high'},capabilities:{send:true,fork:provider==='claude',editMessage:false},messages:fixture.messages});
    const view=fixture.view=new DesktopSessionsView({root,select,notify:text=>fixture.notices.push(text),onSelect(){},csrf:()=>'',onUnauthorized(){},request:async(url,body)=>{
      fixture.calls.push({url,body});if(body)return {status:'accepted'};if(url.includes('/detail'))return fixture.detail();return {connected:true,sessions:[{id:'fixture-chat',title:provider+' 会话'}]};
    }});
    view.setClientStates([{id:provider,name:provider,enabled:true,connected:true,historyAvailable:true}]);await view.choose(provider);await view.open('fixture-chat');clearTimeout(view.timer);
    view.input.value='保留本地草稿';view.messages.scrollTop=0;view.reading={top:0,following:false};
    BridgeClipboard.copy=async getText=>{fixture.copies.push(await getText());return true;};
  },{provider,completed});
}

test.beforeEach(async({context,baseURL})=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
});

test('a local send receipt from a previous chat visit cannot move the current viewport',async({page})=>{
  await openAgent(page,'claude',{completed:true});
  const reading=await page.evaluate(async()=>{
    const {view}=agentFixture;
    const original=view.mutate.bind(view);
    view.mutate=async(...args)=>{
      const result=await original(...args);
      view.generation++;
      return result;
    };
    view.input.value='离开之前发送';view.updateComposer();await view.submit();
    return {top:view.messages.scrollTop,following:view.reading.following,sent:agentFixture.calls.some(c=>c.body&&c.url.includes('/send'))};
  });
  expect(reading).toEqual({top:0,following:false,sent:true});
});

for(const provider of ['claude','deepseek','zcode','antigravity'])test(provider+' follows a local send once and keeps desktop messages in place',async({page})=>{
  await openAgent(page,provider,{completed:true});
  const reading=()=>page.evaluate(()=>{
    const {messages,reading}=agentFixture.view;
    return {gap:messages.scrollHeight-messages.clientHeight-messages.scrollTop,top:messages.scrollTop,following:reading.following};
  });
  await page.evaluate(()=>{
    const f=agentFixture,v=f.view;
    f.messages.at(-1).text=Array(58).fill('已有长回复').join('\n\n');
    f.messages.at(-1).version='v2';v.applyDetail(f.detail());
    v.messages.scrollTop=310;v.rememberReading();
    f.incoming=role=>{
      const id='next-'+f.messages.length;
      f.messages.push({id,key:id,version:'1',role,text:'桌面更新',turnId:id,turnStatus:'completed'});
      v.applyDetail(f.detail());
    };
  });
  const before=await reading();
  expect(before.gap).toBeGreaterThan(300);
  await page.evaluate(()=>agentFixture.incoming('user'));
  expect(Math.abs((await reading()).top-before.top)).toBeLessThan(3);
  await page.evaluate(async()=>{
    const {view}=agentFixture;view.input.value='手机发出的消息';view.updateComposer();
    await view.submit();agentFixture.incoming('assistant');
  });
  expect(await page.evaluate(()=>agentFixture.calls.filter(c=>c.body&&c.url.includes('/send')).length)).toBe(1);
  await expect.poll(async()=>(await reading()).gap).toBeLessThan(2);
  await page.evaluate(()=>{const v=agentFixture.view;v.messages.scrollTop-=36;v.rememberReading();});
  const after=await reading();expect(after.following).toBe(false);
  await page.evaluate(()=>agentFixture.incoming('user'));
  expect(Math.abs((await reading()).top-after.top)).toBeLessThan(3);
});

async function reviewChat(page){
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    const fixture=agentFixture,{view}=fixture,detail=fixture.detail();
    const doc={id:'plan',name:'implementation_plan.md',reference:'file:///session/implementation_plan.md',needsFeedback:true,version:'d'.repeat(64)};
    Object.assign(detail.capabilities,{fork:true,revert:true,revertPreview:true,artifacts:true});
    detail.session.title='更新网关连接配置';
    detail.session.artifacts=[doc,{id:'tasks',name:'task.md',version:'e'.repeat(64)}];
    const prompt=fixture.messages[0],answer=fixture.messages.at(-1);
    Object.assign(prompt,{text:'请把配置中的 beta 改为 gamma，再整理一份实施计划。',revertStepIndex:0,revertMessageId:'c'.repeat(64)});
    Object.assign(answer,{text:'已更新配置，请审阅[实施计划]('+doc.reference+')。',forkMessageId:'6'});
    detail.messages=[prompt,answer];
    fixture.detail=()=>detail;
    const previous=view.request;
    view.request=async(url,body,...args)=>{
      const uri=new URL(url,location.origin);
      if(uri.pathname.endsWith('/revert-preview')){
        fixture.calls.push({url,body});
        return {stepIndex:0,messageId:prompt.revertMessageId,revision:'f'.repeat(64),laterPrompts:1,complete:true,
          fileCount:1,files:[{name:'bridge-probe.txt',added:1,removed:1}]};
      }
      if(uri.pathname.endsWith('/artifact')){
        fixture.calls.push({url,body});
        const id=uri.searchParams.get('id');
        return {id,version:uri.searchParams.get('version'),text:id==='plan'
          ?'# 配置更新计划\n\n1. 修改配置并保留已有的项目设置。\n2. 验证连接是否恢复。\n\n[未授权文件](file:///other/private.md)':'# 任务清单\n\n- 检查项目配置'};
      }
      return previous(url,body,...args);
    };
    view.applyDetail(detail);
  });
}

test('Antigravity fits the active badge and chooses a switch label by available width',async({page})=>{
  const clients=['codex','claude','deepseek','antigravity'].map(id=>({
    id,name:id==='antigravity'?'Antigravity':id,enabled:true,connected:true,configured:true,historyAvailable:true
  }));
  await page.route('**/api/clients',route=>route.fulfill({json:{clients}}));
  await page.route('**/api/desktop-sessions/*/list*',route=>route.fulfill({json:{sessions:[],complete:true}}));
  await page.goto('/?case=session-menu');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(()=>clientNavigation.choose('antigravity'));
  const badge=page.locator('.client-badge-name'),switcher=page.locator('#client-switch');
  await expect(badge).toHaveText('AGY');
  const item=switcher.getByRole('button',{name:'Antigravity',exact:true});
  await expect(item).toBeVisible();
  for(const [width,label] of [[210,'AGY'],[520,'Antigravity'],[210,'AGY']]){
    await switcher.evaluate((el,width)=>{el.style.flex='none';el.style.width=width+'px';},width);
    await expect(item).toHaveText(label);
    expect(await item.evaluate(b=>b.scrollWidth<=b.clientWidth+1)).toBe(true);
  }
});

test('Antigravity reply headings keep the turn model as the active selection changes',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  const heading=await page.evaluate(()=>{
    const f=agentFixture,v=f.view;
    v.setClientStates([{id:'antigravity',name:'Antigravity',enabled:true,connected:true}]);
    const page=f.detail();Object.assign(page.messages.at(-1),{model:'Gemini Neon',effort:'high'});
    v.applyDetail(page);v.applyDetail({...page,session:{...page.session,model:'NEW',effort:'medium'}});
    return v.messageList.querySelector('[data-key="answer"]').textContent;
  });
  expect(heading).toContain('Antigravity Gemini Neon high');
  expect(heading).not.toContain('NEW');
});

test('Antigravity sends and applies models on one watch and reopens without a reconnect flash',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  const trace=await page.evaluate(async()=>{
    const f=agentFixture,v=f.view,states=[],ids=[];
    v.stopSync();
    const pageFor=model=>({...f.detail(),session:{...f.detail().session,model,connectionState:'ready'},
      capabilities:{send:true,models:true},draftAccountIdentity:'fixture-scope',sourceVersion:'r1',
      index:f.messages.map(({key,version})=>({key,version})),rows:f.messages,turns:[]});
    let reads=0,model='first',release;
    const previous=v.request;
    v.request=async(url,body,...rest)=>{
      if(body){ids.push(body.id);if(body.model)model=body.model;return {status:'accepted'};}
      return previous(url,body,...rest);
    };
    const prior=window.BridgeChatSync,updates=window.BridgeUpdates;
    window.BridgeChatSync={...prior,foreground:()=>true,scope:()=>'test',begin:()=>null,
      read:async(_target,mode)=>{if(mode!=='recent')return null;reads++;if(reads===4)await new Promise(done=>release=done);return pageFor(model);}};
    let opens=0,closes=0;
    window.BridgeUpdates={...updates,listen(){opens++;return ()=>{closes++;};}};
    const status=v.setStatus.bind(v);v.setStatus=text=>{states.push(text);status(text);};
    try{
      await v.detail(v.generation);const first=v.syncTimeline;states.length=0;
      const painted=async condition=>{
        for(let i=0;i<90&&!condition();i++)await new Promise(done=>requestAnimationFrame(done));
        if(!condition())throw Error('missing in-place refresh');
      };
      v.input.value='hello';await v.submit();await painted(()=>reads===2&&!first.sync.reading);
      await v.mutate('settings',{model:'second'});await painted(()=>v.state.model==='second'&&!first.sync.reading);
      const after={same:first===v.syncTimeline,model:v.state.model,reads,opens,closes};
      v.backToList();const reopen=v.open('fixture-chat');
      await painted(()=>!!release);
      const early={status:v.statusKey,disabled:v.send.disabled};
      release?.();await reopen;
      return {after,early,states,writes:new Set(ids).size,ready:v.canMutate(),opens,closes};
    }finally{v.stopSync();window.BridgeChatSync=prior;window.BridgeUpdates=updates;}
  });
  expect(trace.after).toEqual({same:true,model:'second',reads:3,opens:1,closes:0});
  expect(trace.early).toEqual({status:'已连接',disabled:true});
  expect(trace.states.every(text=>text==='已连接')).toBeTruthy();
  expect(trace).toMatchObject({writes:2,ready:true,opens:2,closes:1});
});

async function sideQuestionFixture(page){
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    const f=agentFixture,v=f.view;
    f.writes=[];
    const request=async(url,body)=>{
      if(body){
        f.writes.push({url,body});
        if(url.includes('/create-side-chat'))return {status:'accepted',sessionId:'side-new'};
        return {status:'accepted'};
      }
      if(url.includes('/side-chat?'))return {chats:[{id:'side-first',title:'第一次提问',host:'local'}]};
      const sid=new URL(url,location.origin).searchParams.get('sessionId');
      return url.includes('/detail')?f.chat(sid):{connected:true,sessions:[{id:'fixture-chat',title:'主聊天'}]};
    };
    f.chat=id=>{
      const child=id.startsWith('side-'),detail=f.detail();
      return {...detail,session:{...detail.session,id,title:child?'独立提问':'主聊天',
        ...(child?{sideChatParent:{id:'fixture-chat'}}:{})},capabilities:{send:true,sideChat:!child}};
    };
    v.request=v.workbench.request=request;
    v.applyDetail(f.chat('fixture-chat'));
  });
}

test('Antigravity opens native side chats in the workbench with separate drafts and source IDs',async({page})=>{
  await sideQuestionFixture(page);
  await page.evaluate(()=>agentFixture.view.workbench.newTab());
  const button=page.locator('.wb-new-tab[open] [data-workspace-tool="sideChat"]');
  await expect(button).toBeEnabled();
  await button.click();
  const panel=page.locator('[data-agent-fixture] .wb-side-content');
  await expect(panel.getByText('新建临时侧聊')).toHaveCount(0);
  await panel.getByText('第一次提问').click();
  await expect.poll(()=>page.evaluate(()=>agentFixture.view.sid)).toBe('side-first');
  await expect.poll(()=>page.evaluate(()=>agentFixture.view.state?.sideChatParent?.id)).toBe('fixture-chat');
  const root=page.locator('[data-agent-fixture]'),tabs=root.locator('.wb-tab');
  await expect(tabs.locator('[role=tab]').filter({hasText:'独立提问'})).toHaveCount(1);
  await page.evaluate(()=>{const v=agentFixture.view;v.input.value='子聊天草稿';v.input.dispatchEvent(new Event('input',{bubbles:true}));});
  await root.locator('[data-tab="chat"] [role=tab]').click({timeout:3500});
  await expect.poll(()=>page.evaluate(()=>agentFixture.view.input.value)).toBe('保留本地草稿');
  await root.locator('[data-tab="child:side-first"] [role=tab]').click();
  await expect.poll(()=>page.evaluate(()=>agentFixture.view.input.value)).toBe('子聊天草稿');
  await root.locator('.ds-back').click({timeout:3500});
  await root.locator('[data-tab="sidechat"] [role=tab]').click();
  await panel.getByText('新建侧边聊天').click({timeout:3500});
  await panel.locator('textarea').fill('面板问题');
  await panel.getByRole('button',{name:'发送'}).click();
  await expect.poll(()=>page.evaluate(()=>agentFixture.view.sid)).toBe('side-new');
  const writes=await page.evaluate(()=>agentFixture.writes);
  expect(writes).toHaveLength(1);
  expect(writes[0].url).toContain('/antigravity/create-side-chat');
  expect(writes[0].body).toMatchObject({sessionId:'fixture-chat',text:'面板问题'});
});

test('Antigravity /btw sends only a side question and preserves the main draft on errors',async({page})=>{
  await sideQuestionFixture(page);
  const root=page.locator('[data-agent-fixture]'),input=root.locator('.ds-conversation textarea').last();
  await input.fill('/btw');
  await expect(root.locator('.composer-commands')).toContainText('侧边聊天');
  await page.evaluate(()=>{const v=agentFixture.view,send=v.request;v.request=async(url,body,...rest)=>{
    if(body&&!agentFixture.firstId){agentFixture.firstId=body.id;throw Error('offline');}
    return send(url,body,...rest);
  };});
  await input.fill('/btw 继续分析');
  await page.evaluate(()=>agentFixture.view.submit());
  await expect.poll(()=>page.evaluate(()=>agentFixture.notices.includes('offline'))).toBe(true);
  await expect(input).toHaveValue('/btw 继续分析');
  await page.evaluate(()=>agentFixture.view.submit());
  await expect.poll(()=>page.evaluate(()=>agentFixture.view.sid)).toBe('side-new');
  const {writes,firstId}=await page.evaluate(()=>({writes:agentFixture.writes,firstId:agentFixture.firstId}));
  expect(writes).toHaveLength(1);
  expect(writes[0].body).toMatchObject({text:'继续分析',sessionId:'fixture-chat',id:firstId});
  expect(writes[0].url).toContain('/create-side-chat');
});

test('Antigravity only shows local permissions and keeps inheritance and confirmation',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(async()=>{
    const f=agentFixture,v=f.view,old=v.request;
    f.permissions=[];
    v.state.capabilities.permissions=true;
    Object.assign(v.state,{permissionMode:'native-auto',permissionLabel:'Auto'});
    v.updateComposer();
    v.request=async(url,body,...args)=>{
      if(!url.includes('/access'))return old(url,body,...args);
      if(body)f.permissions.push([body.mode,body.confirmed]);
      return {title:'本地权限',status:'accepted',mode:body?.mode||'native-auto',inherited:!body,
        options:[{value:'native-request-review',label:'Request Review',description:'在沙箱中运行命令，敏感操作前先征求确认。'},
          {value:'native-auto',label:'Auto',description:'自动判断是否允许运行命令。',requiresConfirmation:true},
          {value:'native-turbo',label:'Turbo',description:'不受限制地运行所有命令。',requiresConfirmation:true}],
        approval:{mode:'desktop',options:[{value:'desktop',label:'电脑端处理'},{value:'mobile-ask',label:'手机端审批'}]}};
    };
    await v.permissions();
  });
  const dialog=page.locator('dialog[open]').last(),options=dialog.locator('.permission-option:visible');
  await expect(options).toHaveCount(3);
  await expect(options.nth(1)).toHaveAttribute('aria-pressed','true');
  await expect(options.nth(1).locator('strong')).toContainText('Auto');
  expect(await options.evaluateAll(rows=>rows.map(b=>b.querySelector('svg').dataset.icon)))
    .toEqual(['permission-lock','permission-shield','permission-full']);
  expect(await page.evaluate(()=>agentFixture.view.permissionsButton.textContent)).toBe('Auto');
  await expect(options.nth(1)).toContainText('来自设置');
  await expect(options.first().locator('small')).toContainText('沙箱');
  // Older gateways can still return the optional routing group.
  await expect(dialog.getByText('网关审批方式')).toHaveCount(0);
  await expect(dialog.getByText('手机端审批')).toHaveCount(0);
  await page.evaluate(()=>{BridgeI18n.setLanguage('en');BridgeI18n.apply();});
  await expect(options.nth(1).locator('strong')).toContainText('Auto');
  await expect(options.nth(1)).toContainText('From settings');
  await expect(options.first().locator('small')).toContainText('sandbox');
  await page.evaluate(()=>{BridgeI18n.setLanguage('zh');BridgeI18n.apply();});
  await expect(options.nth(1)).toContainText('Auto');
  await expect(options.nth(1)).toContainText('来自设置');
  expect(await dialog.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  await options.last().click();
  await expect(dialog.locator('input[type="checkbox"]')).toBeVisible();
  await expect(dialog.getByText('确认启用')).toBeDisabled();
  expect(await page.evaluate(()=>agentFixture.permissions)).toEqual([]);
  await dialog.locator('input[type="checkbox"]').check();
  await dialog.getByText('确认启用').click();
  expect(await page.evaluate(()=>agentFixture.permissions)).toEqual([['native-turbo',true]]);
});

test('Antigravity undo uses the shared icon and previews the exact target before submitting',async({page})=>{
  await reviewChat(page);
  const root=page.locator('[data-agent-fixture]'),undo=root.getByRole('button',{name:'撤销',exact:true});
  await expect(undo).toBeEnabled();
  await expect(undo).toHaveAttribute('title','撤销到这里');
  await expect(undo).toHaveCSS('text-indent','-10000px');
  const size=await undo.evaluate(button=>{
    const mask=getComputedStyle(button,'::before');
    return {width:parseFloat(mask.width),image:mask.maskImage||mask.webkitMaskImage};
  });
  expect(size.width).toBeGreaterThan(12);expect(size.image).toContain('image/svg+xml');
  const arc=await page.evaluate(()=>{
    const path=BridgeUIIcons.create('revert').querySelector('path'),length=path.getTotalLength();
    const samples=Array.from({length:81},(_,i)=>path.getPointAtLength(i*length/80));
    return [samples[0].x,samples[0].y,Math.max(...samples.map(p=>p.x)),
      samples.some(p=>p.x<4&&p.y<10)];
  });
  expect(arc[0]).toBeLessThan(9);expect(arc[1]).toBeGreaterThan(16);
  expect(arc[2]).toBeGreaterThan(19);expect(arc[3]).toBe(true);
  await undo.click();
  const form=page.locator('dialog[open] .ds-undo');
  await expect(form).toContainText('bridge-probe.txt');
  await expect(form.locator('.ds-added')).toHaveText('+1');
  await expect(form.getByRole('checkbox')).not.toBeChecked();
  await expect(form.locator('.ds-revert-warning')).toBeHidden();
  expect(await form.evaluate(node=>node.scrollWidth<=node.clientWidth+1)).toBeTruthy();
  await form.getByRole('checkbox').check();
  await expect(form.locator('.ds-revert-warning')).toBeVisible();
  expect(await form.evaluate(node=>{
    const color=sel=>getComputedStyle(node.querySelector(sel)).color;
    return new Set([color('.ds-added'),color('.ds-removed'),getComputedStyle(node).color]).size===3
      &&color('.ds-revert-warning')!==getComputedStyle(node).color;
  })).toBe(true);
  await form.getByRole('button',{name:'取消'}).click();
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
  await undo.click();await form.getByRole('button',{name:'确认撤销'}).click();
  await expect.poll(()=>page.evaluate(()=>agentFixture.calls.filter(call=>call.body).length)).toEqual(1);
  expect(await page.evaluate(()=>agentFixture.calls.find(call=>call.body).body)).toMatchObject({
    sessionId:'fixture-chat',stepIndex:0,messageId:'c'.repeat(64),revision:'f'.repeat(64),conversationOnly:true});
  expect(await page.evaluate(()=>agentFixture.view.input.value)).toBe('保留本地草稿');
});

test('Antigravity documents open from verified links and stage feedback in the current draft',async({page})=>{
  await reviewChat(page);
  const root=page.locator('[data-agent-fixture]'),docs=root.getByRole('button',{name:'会话文档'});
  await expect(docs).toBeVisible();
  await root.getByRole('button',{name:'实施计划'}).click();
  const dialog=page.locator('.ds-documents-dialog[open]');
  await expect(dialog.locator('h1')).toHaveText('配置更新计划');
  await expect(dialog.locator('a[href^="file:"],button.ds-document-link')).toHaveCount(0);
  expect(await dialog.evaluate(node=>node.scrollWidth<=node.clientWidth+1)).toBe(true);
  const text=dialog.getByRole('textbox',{name:'文档反馈'});
  await text.fill('请补充验收步骤。');
  await dialog.getByRole('button',{name:'任务清单'}).click();
  await expect(dialog.locator('h1')).toHaveText('任务清单');
  await expect(text).toHaveValue('');
  await dialog.getByRole('button',{name:'实施计划'}).click();
  await expect(text).toHaveValue('请补充验收步骤。');
  await dialog.getByRole('button',{name:'加入草稿'}).click();
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>agentFixture.view.input.value)).toBe('保留本地草稿\n\n关于《实施计划》的反馈\n请补充验收步骤。');
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
  await docs.click();await expect(dialog.locator('h1')).toHaveText('配置更新计划');
});

test('Antigravity keeps only verified Windows document aliases clickable',async({page})=>{
  await reviewChat(page);
  await page.evaluate(()=>{
    const detail=agentFixture.detail(),doc=detail.session.artifacts[0];
    doc.reference='file:///r%3A/User%20Name/brain/session/implementation_plan.md';
    const alias='file:///R:/USER%20NAME/brain/session/implementation_plan.md';
    doc.references=[doc.reference,alias];
    detail.messages.at(-1).text='[计划一]('+doc.reference+') [计划二](<'+alias+'>) [其他会话]('+alias.replace('/session/','/other/')+')';
    agentFixture.view.applyDetail(detail);
  });
  const root=page.locator('[data-agent-fixture]');
  await expect(root.locator('button.ds-document-link')).toHaveText(['计划一','计划二'],{timeout:5000});
  await expect(root.locator('a[href^="file:"]')).toHaveCount(0);
  await root.getByRole('button',{name:'计划二'}).click();
  await expect(page.locator('.ds-documents-dialog[open] h1')).toHaveText('配置更新计划');
  const requests=await page.evaluate(()=>agentFixture.calls.filter(call=>call.url.includes('/artifact?')));
  expect(requests).toHaveLength(1);
  const params=new URL(requests[0].url,'http://localhost').searchParams;
  expect(params.get('id')).toBe('plan');
  expect(params.get('version')).toBe('d'.repeat(64));
  expect(requests[0].url).not.toContain('User');
});

test('Codex slash menu keeps one picker, preserves the plus entry and resolves typed skills across pages',async({page},info)=>{
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');BridgeUpdates.suspend();
    $('login').hidden=true;$('app').hidden=false;$('welcome').hidden=true;$('chat').hidden=false;$('app').classList.add('chat-open');
    currentId='11111111-1111-4111-8111-111111111111';currentHost='local';desktopSessions.provider='codex';
    workbench.open(currentId,currentHost,{cwd:'/fixture'});
    state={id:currentId,connected:true,status:'idle',cwd:'/fixture',draftAccountIdentity:'first'};
    $('message').disabled=false;$('skills-button').hidden=false;$('skills-button').disabled=false;
    attachments.open(chatKey());attachments.setLocked(false);$('attach-button').disabled=false;composerToolbar.sync();
    window.mockSkillCalls=[];
    api=async(url,body)=>{
      mockSkillCalls.push({url,body});
      const query=new URL(url,location.href).searchParams.get('q');
      const skills=query?[{id:'selected-native-id',name:'review-project',displayName:'Review Project',description:'核对项目'}]:
        Array.from({length:200},(_,i)=>({id:'first-'+i,name:'ordinary-'+i,displayName:'Another '+i,description:'普通技能'}));
      return {skills,selectedSkills:skills.filter(s=>selectedSkills.has(s.id)),total:query?1:210};
    };
    await loadSkills();
  });
  const input=page.locator('#message'),menu=page.locator('#composer .composer-commands');
  await input.fill('/');
  const shortcut=menu.getByRole('option').filter({hasText:'/skills'});
  await expect(shortcut).toHaveCount(1);
  await expect(menu).not.toContainText('/ordinary');
  await page.screenshot({path:info.outputPath('command-only.png')});
  await shortcut.click();
  const picker=page.locator('#skills-dialog');
  await expect(picker).toBeVisible();
  await expect(picker.locator('.skill-option')).toHaveCount(200);
  await picker.locator('[data-close="skills-dialog"]').last().click();
  await expect(input).toHaveValue('');
  await input.fill('/review');
  await expect(menu).toBeHidden();
  expect(await page.evaluate(()=>mockSkillCalls.filter(c=>c.url.includes('kind=skills')&&new URL(c.url,location.href).searchParams.get('q')))).toEqual([]);
  await input.fill('/review-project 继续输入草稿');
  await page.evaluate(()=>$('composer').requestSubmit());
  await expect(page.locator('#skill-pills')).toContainText('Review Project');
  await page.locator('#attach-button').click();
  await page.locator('.attachment-menu[open]').getByRole('button',{name:'Skill (1)',exact:true}).click();
  await expect(picker).toBeVisible();
  await picker.locator('#skill-search').fill('review-project');
  await expect(picker.locator('.skill-option input[value="selected-native-id"]')).toBeChecked();
  await picker.locator('.skill-option input').uncheck();
  await expect(page.locator('#skill-pills .skill-pill')).toHaveCount(0);
  await picker.locator('.skill-option input').check();
  await picker.locator('[data-close="skills-dialog"]').last().click();
  expect(await page.evaluate(()=>[...selectedSkills])).toEqual(['selected-native-id']);
  expect(await page.evaluate(()=>mockSkillCalls.filter(call=>call.body))).toEqual([]);
  await expect(input).toHaveValue('继续输入草稿');
});

test('Antigravity system slash descriptions are localized while workflow names and native arguments survive',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(async()=>{
    const {view}=agentFixture,request=view.request;
    view.request=async(url,body)=>url.includes('/catalog')?{commands:[
      {id:'teamwork',category:'system',description:'Invoke the multi-agent team'},
      {id:'gdrive',category:'skill',description:'Drive access'},
      {id:'deploy-flow',category:'workflow',description:'Publish staging build'},
    ]}:request(url,body);
    const detail=agentFixture.detail;
    const capabilities={...view.state.capabilities,slashCommands:true,skills:true};
    agentFixture.detail=()=>({...detail(),capabilities});
    view.state.capabilities=capabilities;
    await view.ensureNativeCommands();
  });
  const root=page.locator('[data-agent-fixture]'),input=root.locator('.ds-conversation textarea').last();
  const menu=root.locator('.composer-commands');
  await input.fill('/');
  await expect(menu).toContainText('/teamwork');
  await expect(menu).not.toContainText('/gdrive');
  await input.fill('/gdrive');
  await expect(menu).toBeHidden();
  await input.fill('/协作');
  await expect(menu.getByRole('option')).toHaveCount(1);
  await expect(menu).toContainText('让多个智能体协作完成任务');
  await input.fill('/multi-agent');
  await expect(menu).toContainText('/teamwork');
  await input.fill('/deploy');
  await expect(menu).toContainText('工作流 · Publish staging build');
  await page.evaluate(()=>BridgeI18n.setLanguage('en'));
  await input.fill('/teamwork');
  await expect(menu).toContainText('Have multiple agents work together');
  await menu.getByRole('option').click();
  await expect(input).toHaveValue('/teamwork ');
  expect(await page.evaluate(()=>agentFixture.calls.some(c=>c.body))).toBe(false);
  await page.evaluate(()=>agentFixture.view.quotes.restore([{text:'reference'}]));
  await input.fill('/teamwork check files');
  await page.evaluate(()=>agentFixture.view.submit());
  expect(await page.evaluate(()=>agentFixture.calls.filter(c=>c.body).map(c=>[c.body.text,c.body.nativeCommand])))
    .toEqual([['/teamwork > reference\n\ncheck files',{id:'teamwork',category:'system'}]]);
  await input.fill('/gdrive explain this');
  await page.evaluate(()=>agentFixture.view.submit());
  expect(await page.evaluate(()=>agentFixture.calls.filter(c=>c.body).at(-1).body.nativeCommand)).toEqual({id:'gdrive',category:'skill'});
  await input.fill('ordinary text');
  await page.evaluate(()=>agentFixture.view.submit());
  expect(await page.evaluate(()=>agentFixture.calls.filter(c=>c.body).at(-1).body.nativeCommand)).toBeUndefined();
});

for(const provider of ['claude','deepseek','zcode'])test(provider+' slash suggestions omit skills and explicit selection keeps native IDs out of the prompt',async({page})=>{
  await openAgent(page,provider,{completed:true});
  const token=provider==='claude'?'package:check':'check-project';
  await page.evaluate(({provider,token})=>{
    const {view}=agentFixture,request=view.request;
    agentFixture.catalog=[];
    view.request=async(url,body)=>{
      if(!url.includes('/catalog'))return request(url,body);
      agentFixture.catalog.push(url);
      return {nativeSkillCommands:provider==='deepseek',skills:[
        {id:'selected-id',name:token,description:'项目检查',path:'private-path'},
        {id:'second',name:'check-long-namespace-name-without-spaces-or-separators',description:'检查说明'},
        {id:'plugin',kind:'plugin',name:'check-plugin'},
        {id:'hidden',name:'check-disabled',selectable:false},{id:'local',name:'delete'},
        {id:'dup1',name:'check-same'},{id:'dup2',name:'check-same'},
      ]};
    };
    Object.assign(view.state.capabilities,{skills:true,multiSkills:provider!=='claude'});
    view.updateComposer();
  },{provider,token});
  const root=page.locator('[data-agent-fixture]'),input=root.locator('.ds-conversation textarea').last();
  const menu=root.locator('.composer-commands');
  await input.fill('普通草稿');
  expect(await page.evaluate(()=>agentFixture.catalog)).toEqual([]);
  await input.fill('/');
  await expect(menu).toContainText('/skills');
  await expect(menu).not.toContainText('/check');
  expect(await page.evaluate(()=>agentFixture.catalog)).toEqual([]);
  await input.fill('/'+token+' 检查这份文件');
  await page.evaluate(()=>agentFixture.view.submit());
  await expect(input).toHaveValue('检查这份文件');
  await expect(root.locator('.skill-pill')).toContainText(token);
  expect(await page.evaluate(()=>agentFixture.catalog)).toEqual([expect.stringContaining('section=skills')]);
  expect(await page.evaluate(()=>agentFixture.calls.some(c=>c.body))).toBe(false);
  await input.fill('/check');
  await expect(menu).toBeHidden();
  await input.fill('/');
  await expect(menu).not.toContainText('项目检查');
  await expect(menu).not.toContainText('private-path');
  await input.fill('检查这份文件');
  await page.evaluate(()=>agentFixture.view.submit());
  expect(await page.evaluate(()=>agentFixture.calls.filter(c=>c.body).map(c=>[c.body.text,c.body.plugins]))).toEqual([['检查这份文件',['selected-id']]]);
});

test('Antigravity slash actions choose a loaded step locally and never send a command to the model',async({page})=>{
  await reviewChat(page);
  const root=page.locator('[data-agent-fixture]'),input=root.locator('.ds-conversation textarea').last();
  await input.fill('/rewind');
  const menu=root.locator('.composer-commands');
  await expect(menu.getByRole('option')).toHaveCount(1);
  await expect(menu).toContainText('/undo');
  await page.evaluate(()=>agentFixture.view.submit());
  await page.locator('dialog[open] .ds-review-point').click();
  await expect(page.locator('dialog[open] .ds-undo')).toBeVisible();
  await page.getByRole('button',{name:'取消',exact:true}).click();
  await input.fill('/fork');
  await input.press('Enter');
  await expect(page.locator('dialog[open] .ds-review-point')).toHaveCount(1);
  await expect(page.locator('dialog[open]')).toContainText('选择分支起点');
  await page.locator('dialog[open] .ds-review-point').click();
  await expect.poll(()=>page.evaluate(()=>agentFixture.calls.filter(call=>call.body).map(call=>[call.url.split('/').pop(),call.body.messageId]))).toEqual([['fork','6']]);
});

test('Antigravity keeps its steps above the composer and yields to an approval',async({page})=>{
  await openAgent(page,'antigravity');
  await page.evaluate(()=>{
    const f=agentFixture,detail=f.detail();
    Object.assign(detail.session,{status:'active',activeTaskCount:2,liveProgress:{
      focus:'检查文件变更',steps:[{title:'读取目录',status:'done'},{title:'执行检查',status:'in_progress'}],
    }});
    detail.capabilities.tasks=true;
    f.detail=()=>detail;
    f.view.applyDetail(detail);
  });
  const preview=page.locator('[data-agent-fixture]');
  const strip=preview.locator('.ds-live-progress');
  await expect(strip).toBeVisible();
  await expect(strip).toContainText('1/2');
  await strip.locator('summary').click();
  await expect(strip.locator('li')).toHaveCount(2);
  await expect(preview.locator('.ds-active-tasks')).toContainText('2');
  const bounds=await strip.boundingBox();
  expect(bounds.x).toBeGreaterThanOrEqual(0);
  expect(bounds.x+bounds.width).toBeLessThanOrEqual(page.viewportSize().width+1);
  await page.evaluate(()=>{
    const f=agentFixture,detail=f.detail();
    detail.session.requests=[{id:'approval',tool:'Confirm',input:{}}];
    f.view.applyDetail(detail);
  });
  await expect(strip).toBeHidden();
});

for(const provider of ['claude','deepseek','zcode','antigravity']){
  test(provider+' completed groups honor shared folding settings and preserve manual reading',async({page})=>{
    await openAgent(page,provider,{completed:true});
    const root=page.locator('[data-agent-fixture]'),outer=root.locator('.chat-turn-completion'),group=root.locator('.chat-process-group:not(.is-prose)'),inner=group.locator('.chat-process-group-toggle');
    const narrow=page.viewportSize().width<=720;
    if(!narrow){await expect(inner).toBeHidden();await expect(outer).toHaveAttribute('aria-expanded','true');return;}
    await expect(outer).toHaveAttribute('aria-expanded','false');await outer.click();await expect(inner).toHaveAttribute('aria-expanded','false');
    await inner.click();await expect(inner).toHaveAttribute('aria-expanded','true');
    await page.evaluate(()=>agentFixture.view.renderMessages(agentFixture.messages));await expect(inner).toHaveAttribute('aria-expanded','true');
    await page.evaluate(()=>BridgeChatCustomization.open(agentFixture.view.chat));const dialog=page.locator('.chat-customization');
    await dialog.getByRole('button',{name:'窄屏',exact:true}).click();
    const setting=dialog.getByLabel('完成后展开思考与执行',{exact:true});await setting.check();await setting.uncheck();
    await expect(dialog.locator('.chat-process-group:not(.is-prose) .chat-process-group-toggle')).toHaveAttribute('aria-expanded','false');
    await expect(inner).toHaveAttribute('aria-expanded','true');
    await dialog.getByRole('button',{name:'取消',exact:true}).click();await expect(dialog).toHaveCount(0);
    await expect(inner).toHaveAttribute('aria-expanded','true');
    await page.evaluate(()=>{const settings=BridgeAppearance.get();settings.chatLayouts.narrow.expandProcessGroups=true;BridgeAppearance.commit(settings);});
    await outer.click();await outer.click();await expect(inner).toHaveAttribute('aria-expanded','true');
    await inner.click();await page.evaluate(()=>agentFixture.view.renderMessages(agentFixture.messages));await expect(inner).toHaveAttribute('aria-expanded','false');
    await outer.click();await outer.click();await expect(inner).toHaveAttribute('aria-expanded','false');
    await page.evaluate(()=>{
      const f=agentFixture,common=f.messages[1],at=f.messages.findIndex(row=>row.id==='answer');
      f.messages.splice(at,0,{...common,id:'late-prose',key:'late-prose',role:'assistant',phase:'commentary',text:'补收执行结果。'},
        {...common,id:'late-thought',key:'late-thought',role:'reasoning',text:'保留原有阅读状态。'},
        {...common,id:'late-command',key:'late-command',text:'pwd\n\n/project',activityInputLength:3,activityOutputOffset:5});
      f.view.renderMessages(f.messages);
    });
    await expect(inner).toHaveCount(2);await expect(inner.first()).toHaveAttribute('aria-expanded','false');await expect(inner.last()).toHaveAttribute('aria-expanded','true');
    await expect(root.locator('.ds-composer textarea')).toHaveValue('保留本地草稿');
    expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
  });
  test(provider+' uses shared process cards and retains reading on refresh',async({page},info)=>{
    const errors=[];page.on('pageerror',error=>errors.push(error.message));await openAgent(page,provider);
    const root=page.locator('[data-agent-fixture]'),command=root.locator('[data-key=command]');
    await expect(root.locator('.chat-process-group')).toHaveCount(1);
    await expect(command.locator(':scope > summary')).toHaveCSS('display','flex');
    await command.locator(':scope > summary').click();await expect(command).toHaveAttribute('open');
    await expect.poll(()=>command.evaluate(node=>!node.__disclosureAnimation)).toBe(true);
    await expect(command.locator('[data-part=input] pre')).toHaveText(await page.evaluate(()=>agentFixture.command));
    await command.getByRole('button',{name:'复制命令',exact:true}).click();await command.getByRole('button',{name:'复制输出',exact:true}).click();
    await expect.poll(()=>page.evaluate(()=>agentFixture.copies)).toEqual(await page.evaluate(()=>[agentFixture.command,agentFixture.output]));
    const input=command.locator('[data-part=input]'),output=command.locator('[data-part=output]');
    await input.getByRole('button',{name:'取消自动换行',exact:true}).click();await output.locator('summary').click();await expect(output).not.toHaveAttribute('open');
    await page.evaluate(()=>{const f=agentFixture;f.messages=f.messages.map(row=>row.id==='command'?{...row,version:'2',text:row.text+'\nnew output'}:row);f.view.renderMessages(f.messages);});
    await expect(command).toHaveAttribute('open');await expect(input).toHaveAttribute('data-wrap','false');await expect(output).not.toHaveAttribute('open');
    await expect(root.locator('.ds-composer textarea')).toHaveValue('保留本地草稿');
    for(const [density,gap] of [['compact',4],['standard',6],['relaxed',8]]){
      expect(await page.evaluate(density=>{const p=BridgeAppearance.get();BridgeAppearance.preview({...p,density,fontSize:19});const n=agentFixture.view.messageNodes.get('answer').node;return {gap:parseFloat(getComputedStyle(n).marginTop),font:getComputedStyle(n.querySelector('.message-copy')).fontSize};},density)).toEqual({gap,font:'19px'});
    }
    await expect(root.locator('[data-key=answer] .message-fork')).toHaveCount(provider==='claude'?1:0);
    const geometry=await command.locator(':scope > summary').evaluate(n=>{const icon=n.querySelector('svg').getBoundingClientRect(),label=n.querySelector('.chat-activity-text').getBoundingClientRect();return {center:Math.abs(icon.top+icon.height/2-label.top-label.height/2),font:getComputedStyle(n).fontSize,overflow:n.scrollWidth-n.clientWidth};});
    expect(geometry.center).toBeLessThanOrEqual(1);expect(geometry.font).toBe('19px');expect(geometry.overflow).toBeLessThanOrEqual(1);
    const sizes=await root.evaluate(n=>({width:n.clientWidth,scroll:n.scrollWidth}));expect(sizes.scroll).toBeLessThanOrEqual(sizes.width+1);
    await page.screenshot({path:info.outputPath(provider+'-process.png'),animations:'disabled'});expect(errors).toEqual([]);
    expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
  });
}

async function openFoldingRun(page,provider,preferences){
  await openAgent(page,provider);
  await page.evaluate(preferences=>{
    const f=agentFixture,settings=BridgeAppearance.get();
    for(const layout of ['narrow','wide'])Object.assign(settings.chatLayouts[layout],preferences);
    BridgeAppearance.commit(settings);
    const turn={turnId:'parallel',turnStatus:'inProgress',turnStartedAt:Date.now()-12000};
    const step=(id,status)=>({...turn,id,key:id,version:'1',status,role:'activity',kind:'commandExecution',
      text:'pwd\n\n/'+id,activityInputLength:3,activityOutputOffset:5});
    f.messages=[{...turn,id:'question',key:'question',role:'user',text:'核对目录。'},
      step('past','completed'),step('first','inProgress'),step('second','inProgress')];
    f.view.renderMessages(f.messages);
  },preferences);
  return page.locator('[data-agent-fixture]');
}

for(const provider of ['antigravity','claude','deepseek','zcode'])test(provider+' finishes in place on a status-only update and stops the clock',async({page},info)=>{
  await openAgent(page,provider);
  await page.evaluate(async provider=>{
    const f=agentFixture,v=f.view;
    v.stopSync();v.prepareChat('fixture-chat');
    await BridgeChatSyncCache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'clock-fixture'});
    f.now=Date.now();Date.now=()=>f.now;
    const end=f.now+120000,start=end-135508;
    f.reads=[];
    const target={scope:BridgeChatSync.scope(provider,'local','fixture-chat'),url:'/fixture/clock',provider,updates:'native-clock',
      request:async url=>{
        const done=!!f.done,turnStatus=done?'completed':'inProgress';
        const turn={turnId:'turn',turnStatus,turnStartedAt:start,...(done?{turnCompletedAt:end}:{turnCompletionKnown:false})};
        const index=[
          {role:'user',key:'question'},
          {role:'activity',key:'timer',kind:'toolCall',activityType:'wait',toolName:'schedule',status:turnStatus,
            sleep:done?{durationMs:120000,elapsedMs:120253}:{durationMs:120000,startedAt:end-125000,running:true}},
          // Response text can reach its final phase before turn/end.
          {role:'assistant',key:'answer',phase:done||f.streaming?'final_answer':'commentary'},
        ].map((row,order)=>({...row,...turn,version:'unchanged-'+order,order,id:'native-'+row.key}));
        const rows=done||f.streaming?[]:index.map((item,i)=>({...item,text:['等待两分钟。','schedule','好的。'][i]}));
        f.reads.push({url,bodies:rows.length});
        return {connected:true,session:{id:'fixture-chat',status:done?'idle':'active'},capabilities:{send:true},index,rows,version:turnStatus,
          turns:[{id:'turn',status:turnStatus,startedAt:start,...(done?{completedAt:end}:{})}]};
      }};
    window.BridgeUpdates={...window.BridgeUpdates,listen:(key,change)=>{f.change=change;return ()=>{};}};
    await v.startHistorySync(target,{promise:BridgeChatSync.read(target,'recent').then(page=>({page})),valid:()=>true,close(){},cancel(){}},
      ()=>true,v.generation,v.detailRevision);
    v.input.value='下一条草稿';f.current=v.syncTimeline;
  },provider);
  const root=page.locator('[data-agent-fixture]'),clock=root.locator('.chat-turn-completion');
  await expect(clock).toHaveCount(1);
  await expect(root.getByText(/剩余 1分55秒/).first()).toBeVisible();
  await page.evaluate(async()=>{
    const f=agentFixture;f.streaming=true;await f.change();
    f.now+=12000;document.dispatchEvent(new Event('visibilitychange'));
  });
  expect(await clock.evaluate(n=>n.__chatTurn.answerKey)).toBe('native-answer');
  await expect(root.getByText(/剩余 1分43秒/).first()).toBeVisible();
  if(provider==='antigravity')await page.screenshot({path:info.outputPath('timer.png')});
  const state=await page.evaluate(async()=>{
    const f=agentFixture;f.done=true;await f.change();
    return {status:f.view.state.status,draft:f.view.input.value,same:f.current===f.view.syncTimeline,bodies:f.reads.map(r=>r.bodies)};
  });
  expect(state).toEqual({status:'idle',draft:'下一条草稿',same:true,bodies:[3,0,0]});
  await expect(clock).toHaveText('已完成，用时 2 分钟 15 秒');
  await expect(root.locator('.chat-turn-locator')).toHaveCount(0);
  await expect(root.locator('.chat-clock-parts').filter({hasText:'剩余'})).toHaveCount(0);
  if(provider==='antigravity')await page.screenshot({path:info.outputPath('completed.png')});
});

test('live sleep follows disclosure without losing the original command, step choice or draft',async({page})=>{
  const root=await openFoldingRun(page,'antigravity',{processDefault:'closed',runningGroupsOpen:false,runningDetails:'closed'});
  await page.evaluate(()=>{
    const f=agentFixture;f.now=Date.now();Date.now=()=>f.now;
    const sleep={durationMs:5400000,startedAt:f.now-10000,running:true};
    f.messages=f.messages.map(row=>({...row,turnStartedAt:f.now-12000,...(row.id==='second'?{
      sleep,activityType:'wait',text:'sleep 5400',activityInputLength:10,activityOutputOffset:10}: {})}));
    f.view.renderMessages(f.messages);
  });
  const turn=root.locator('.chat-turn-completion'),group=root.locator('.chat-process-group-toggle');
  const step=root.locator('[data-key=second]'),heading=step.locator('summary').first();
  await expect(turn).toHaveText('用时 00:12 · 等待 1小时30分钟 · 剩余 1小时29分50秒');
  await turn.click();
  await expect(turn).not.toContainText('剩余');
  if(page.viewportSize().width<=720){
    await expect(group).toHaveText('思考与执行 3 · 等待 1小时30分钟 · 剩余 1小时29分50秒');
    await group.click();
    await expect(group).not.toContainText('剩余');
  }
  await expect(heading).toHaveText('等待 1小时30分钟 · 剩余 1小时29分50秒');
  await heading.click();
  await expect(step.locator('pre').first()).toHaveText('sleep 5400');
  await page.evaluate(()=>{
    const f=agentFixture;f.node=f.view.messageList.querySelector('[data-key=second]');
    f.top=f.view.messages.scrollTop;f.now+=12000;
    Object.defineProperty(navigator,'onLine',{value:false,configurable:true});window.dispatchEvent(new Event('offline'));
  });
  await expect(heading).toHaveText('等待 1小时30分钟 · 预计剩余 1小时29分38秒');
  expect(await heading.locator('.chat-activity-text').evaluate(element=>
    [element,...element.children].every(n=>n.scrollWidth<=n.clientWidth+1))).toBe(true);
  expect(await heading.locator('.chat-clock-parts').evaluate(element=>{
    const row=element.getBoundingClientRect(),left=element.firstChild.getBoundingClientRect();
    const part=element.lastChild,separator=part.firstChild.getBoundingClientRect();
    return part.getBoundingClientRect().top>left.top+2?separator.right<=row.left+1:separator.left>=left.right-1;
  })).toBe(true);
  expect(await step.evaluate(n=>n===agentFixture.node&&Math.abs(agentFixture.view.messages.scrollTop-agentFixture.top)<2)).toBe(true);
  await expect(step).toHaveAttribute('open');
  await expect(root.locator('.ds-composer textarea')).toHaveValue('保留本地草稿');
  const heights=await heading.evaluate(node=>{
    const f=agentFixture,original=f.now;
    const heights=[0,1778000,1779000,5319000,5377000].map(delta=>{
      f.now=original+delta;document.dispatchEvent(new Event('visibilitychange'));
      return node.getBoundingClientRect().height;
    });
    f.now=original;document.dispatchEvent(new Event('visibilitychange'));
    return heights;
  });
  expect(new Set(heights).size).toBe(1);
  await page.evaluate(()=>{
    const f=agentFixture;delete navigator.onLine;
    f.messages=f.messages.map(row=>row.id==='second'?{...row,status:'completed',sleep:{durationMs:5400000,elapsedMs:22000}}:row);
    f.view.renderMessages(f.messages);
  });
  await expect(heading).toHaveText('已等待 22秒 · 计划 1小时30分钟');
  await expect(turn).not.toContainText('剩余');
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
});

test('deepseek follows parallel steps while preserving manual overrides across output changes',async({page})=>{
  const root=await openFoldingRun(page,'deepseek',{runningDetails:'active'});
  const past=root.locator('[data-key=past]'),first=root.locator('[data-key=first]'),second=root.locator('[data-key=second]');
  await expect(past).not.toHaveAttribute('open');
  await expect(first).toHaveAttribute('open');await expect(second).toHaveAttribute('open');
  await first.locator(':scope > summary').click();await expect(first).not.toHaveAttribute('open');
  await past.locator(':scope > summary').click();await expect(past).toHaveAttribute('open');
  await page.evaluate(()=>{
    const f=agentFixture;
    f.messages=f.messages.map(row=>row.role==='activity'?{...row,version:'2',text:row.text+'!',status:row.id==='second'?'completed':row.status}:row);
    f.view.renderMessages(f.messages);
  });
  await expect(first).not.toHaveAttribute('open');await expect(second).not.toHaveAttribute('open');
  await expect(past.locator('[data-part=output] pre')).toHaveText('/past!');
  await expect(past).toHaveAttribute('open');
  await expect(root.locator('.ds-composer textarea')).toHaveValue('保留本地草稿');
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
});

test('antigravity running turn disclosure preserves child choices when reopened',async({page})=>{
  const root=await openFoldingRun(page,'antigravity',{processDefault:'closed',runningGroupsOpen:false});
  const turn=root.locator('.chat-turn-completion'),group=root.locator('.chat-process-group-toggle');
  await expect(turn).toHaveAttribute('aria-expanded','false');
  await turn.click();await expect(turn).toHaveAttribute('aria-expanded','true');
  if(page.viewportSize().width<=720){
    await expect(group).toHaveAttribute('aria-expanded','false');
    await group.click();await expect(group).toHaveAttribute('aria-expanded','true');
    await turn.click();await turn.click();await expect(group).toHaveAttribute('aria-expanded','true');
  }else await expect(group).toBeHidden();
  await expect(root.locator('[data-key=first] > summary')).toBeVisible();
  await expect(root.locator('[data-key=first]')).not.toHaveAttribute('open');
});

test('zcode can start folded and open completed steps with independent input and output settings',async({page})=>{
  const root=await openFoldingRun(page,'zcode',{processDefault:'completed',runningGroupsOpen:false,expandProcessGroups:true,completedDetailsOpen:true,inputOpen:false,outputOpen:true});
  const turn=root.locator('.chat-turn-completion');
  await expect(turn).toHaveAttribute('aria-expanded','false');
  await page.evaluate(()=>{
    const f=agentFixture;
    f.messages.push({id:'final',key:'final',turnId:'parallel',role:'assistant',phase:'final_answer',text:'检查完成。'});
    f.messages=f.messages.map(row=>({...row,turnStatus:'completed',turnCompletedAt:Date.now(),status:'completed'}));
    f.view.reading={following:true,top:f.view.messages.scrollTop};f.view.renderMessages(f.messages);
  });
  await expect(turn).toHaveAttribute('aria-expanded','true');
  if(page.viewportSize().width<=720)await expect(root.locator('.chat-process-group-toggle')).toHaveAttribute('aria-expanded','true');
  await expect(root.locator('details.activity[open]')).toHaveCount(3);
  await expect(root.locator('[data-key=first] [data-part=input]')).not.toHaveAttribute('open');
  await expect(root.locator('[data-key=first] [data-part=output] pre')).toBeVisible();
  await expect(root.locator('[data-key=final]')).toContainText('检查完成。');
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
});

test('shared request cards keep exact native choices, scopes, focus and drafts',async({page},info)=>{
  await openAgent(page,'antigravity');
  await page.evaluate(()=>{
    const f=agentFixture;f.questions={id:'native-question',tool:'Question',needsInput:true,exclusiveWriteIn:true,canCancel:false,input:{questions:[{id:'single',question:'选择布局',options:[{label:'手机'},{label:'电脑'}]},{id:'multi',question:'检查内容',multiSelect:true,allowCustom:false,canSkip:true,options:[{label:'过程'},{label:'文件'}]}]}};
    f.view.renderRequests([f.questions]);
  });
  const root=page.locator('[data-agent-fixture]'),card=root.locator('.approval');
  await card.getByRole('combobox').selectOption('__custom__');const reply=card.getByRole('textbox');await reply.fill('平板横屏');
  await page.evaluate(()=>agentFixture.view.renderRequests([agentFixture.questions]));await expect(reply).toBeFocused();await expect(reply).toHaveValue('平板横屏');
  await card.getByLabel('过程',{exact:true}).check();await card.getByLabel('文件',{exact:true}).check();
  await expect(card.getByRole('button',{name:'拒绝',exact:true})).toHaveCount(0);await page.screenshot({path:info.outputPath('native-question.png'),animations:'disabled'});
  await card.getByRole('button',{name:'跳过',exact:true}).click();
  await expect(card.getByLabel('过程',{exact:true})).toBeHidden();
  await expect(reply).toHaveValue('平板横屏');
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
  await card.getByRole('button',{name:'撤销跳过',exact:true}).click();
  await expect(card.getByLabel('过程',{exact:true})).toBeChecked();
  await card.getByRole('button',{name:'发送',exact:true}).click();
  const sent=await page.evaluate(()=>agentFixture.calls.find(call=>call.body)?.body);expect(sent.requestId).toBe('native-question');expect(sent.decision).toBe('accept');expect(sent.answers).toEqual({single:{answers:['平板横屏']},multi:{answers:['过程','文件']}});
  await page.evaluate(()=>agentFixture.view.renderRequests([{id:'native-permission',tool:'运行命令',input:{command:'npm test'},decisions:[{id:'deny-once',label:'拒绝本次'},{id:'accept_once',label:'允许本次'}]}]));
  await expect(card.getByRole('button',{name:'允许本次',exact:true})).toBeVisible();await card.getByRole('button',{name:'拒绝本次',exact:true}).click();
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body).at(-1).body.decision)).toBe('deny-once');
});

test('native metadata renders without inventing child navigation or workspace patches',async({page})=>{
  await openAgent(page,'deepseek');
  await page.evaluate(()=>{
    const f=agentFixture;f.view.renderMessages([{id:'compact',role:'activity',kind:'contextCompaction',title:'上下文已压缩',text:''},{id:'result',role:'activity',text:'only output',activityInputLength:0,activityOutputOffset:0},{id:'child',role:'activity',agentEvent:{event:'observed',agents:[{id:'native-child',name:'reviewer',status:'running'}]}},{id:'files',key:'files',role:'fileChanges',fileSummary:{count:1,added:2,removed:1,files:[{path:'/fixture/very-long-name.test.js',added:2,removed:1}]}}]);
  });
  const root=page.locator('[data-agent-fixture]');await expect(root.locator('.chat-compaction')).toHaveText('上下文已压缩');
  await root.locator('[data-key=result] > summary').click();await expect(root.locator('[data-key=result] [data-part=input]')).toHaveCount(0);await expect(root.locator('[data-key=result] [data-part=output] pre')).toHaveText('only output');
  await expect(root.locator('.chat-agent-link')).toHaveText('reviewer运行中');await expect(root.locator('button.chat-agent-link')).toHaveCount(0);
  await root.locator('.edited-files-card > summary').click();await expect(root.locator('.chat-filename-extension')).toHaveText('.js');await expect(root.locator('button.edited-files-path')).toHaveCount(0);
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
});


test('native file evidence opens the shared diff without substituting the current workspace',async({page})=>{
  await openAgent(page,'zcode');
  await page.evaluate(()=>{
    const f=agentFixture;f.patchReads=[];f.view.syncTimeline={cached:false,syncTarget:{},sync:{read:async(kind,args)=>{f.patchReads.push({kind,args});return {key:'files',version:'v1',fileIndex:0,offset:0,next:null,available:true,text:'@@ -1 +1 @@\n-old value\n+new value\n'};}}};
    f.view.renderMessages([{id:'files',key:'files',version:'v1',detailCursor:'native-files',role:'fileChanges',fileSummary:{count:1,added:1,removed:1,files:[{path:'/fixture/example.js',added:1,removed:1}]}}]);
  });
  const root=page.locator('[data-agent-fixture]');await root.locator('.edited-files-card > summary').click();await root.locator('button.edited-files-path').click();
  await expect(root.locator('.chat-diff-line.added code')).toHaveText('new value');await expect(root.locator('.chat-diff-line.removed code')).toHaveText('old value');
  expect(await page.evaluate(()=>agentFixture.patchReads)).toEqual([{kind:'body',args:{key:'native-files',version:'v1',fileIndex:0,offset:0}}]);
  expect(await page.evaluate(()=>agentFixture.calls.some(call=>call.url.includes('/workspace')||call.body))).toBe(false);
  await expect(root.locator('.ds-composer textarea')).toHaveValue('保留本地草稿');
});

test('responsive groups keep manual reading and separate unknown from completed turns',async({page})=>{
  await openAgent(page,'claude');await page.setViewportSize({width:390,height:844});
  const root=page.locator('[data-agent-fixture]'),command=root.locator('[data-key=command]'),group=root.locator('.chat-process-group').first();
  await expect(group).not.toHaveClass(/is-wide/);await command.locator(':scope > summary').click();
  await expect(command).toHaveAttribute('open');expect(await group.locator('.chat-process-group-body').evaluate(n=>n.getBoundingClientRect().height)).toBeLessThanOrEqual(844*.35+1);
  await page.setViewportSize({width:1280,height:900});await expect(group).toHaveClass(/is-wide/);await expect(command).toHaveAttribute('open');
  await page.evaluate(()=>{const f=agentFixture;f.messages=f.messages.map(row=>({...row,turnStatus:'completed',turnCompletionKnown:false}));f.view.renderMessages(f.messages);});
  await page.setViewportSize({width:390,height:844});await expect(group).not.toHaveClass(/is-wide/);await expect(group).not.toHaveClass(/chat-process-collapsed/);await expect(command).toHaveAttribute('open');
  await page.evaluate(()=>{const f=agentFixture;f.messages=f.messages.map(row=>({...row,turnCompletionKnown:true,turnStartedAt:Date.parse('2026-12-09T01:00:00Z'),turnCompletedAt:Date.parse('2026-12-09T01:00:12Z')}));f.view.reading={following:true,top:0};f.view.messages.scrollTop=f.view.messages.scrollHeight;f.view.renderMessages(f.messages);});
  await expect(root.locator('.chat-turn-completion')).toContainText('12');
  await expect(group).toHaveClass(/chat-process-collapsed/);await expect(root.locator('.ds-composer textarea')).toHaveValue('保留本地草稿');
});

test('semantic icons stay centered and distinct in the shared production renderer',async({page},info)=>{
  const errors=[];page.on('pageerror',error=>errors.push(error.message));await openAgent(page,'claude');
  const result=await page.evaluate(()=>{
    const f=agentFixture;
    const kinds=['Read','Grep','Glob','Bash','Write','Skill','WebSearch','Task','future_tool'];
    f.messages=kinds.map((toolName,i)=>({id:'icon-'+i,role:'activity',kind:'tool',toolName,title:toolName,text:'原生记录',turnId:'icons',version:'1'}));
    f.view.renderMessages(f.messages);
    return kinds.map((_,i)=>f.view.messageNodes.get('icon-'+i).node.querySelector('summary svg').dataset.processIcon);
  });
  expect(result).toEqual(['file-read','text-search','file-search','command','file-edit','skill','web-search','agent','tool']);
  const root=page.locator('[data-agent-fixture]');
  for(const fontSize of [14,20,26]){
    await page.evaluate(fontSize=>BridgeAppearance.preview({...BridgeAppearance.get(),fontSize}),fontSize);
    const geometry=await root.locator('[data-key^="icon-"] > summary').evaluateAll(nodes=>nodes.map(node=>{
      const a=node.querySelector('svg').getBoundingClientRect(),b=node.querySelector('.chat-activity-text').getBoundingClientRect();
      return {center:Math.abs(a.top+a.height/2-b.top-b.height/2),size:a.width,font:parseFloat(getComputedStyle(node).fontSize)};
    }));
    for(const value of geometry){expect(value.center).toBeLessThanOrEqual(1);expect(value.size).toBeCloseTo(value.font,0);}
  }
  const first=root.locator('[data-key=icon-0]');await first.locator('summary').click();await expect(first).toHaveAttribute('open');
  await page.evaluate(()=>{const f=agentFixture;f.messages[0]={...f.messages[0],activityType:'file-create',version:'2'};f.view.renderMessages(f.messages);});
  await expect(first).toHaveAttribute('open');await expect(first.locator('summary > svg')).toHaveAttribute('data-process-icon','file-create');
  await expect(root.locator('.ds-composer textarea')).toHaveValue('保留本地草稿');
  await page.screenshot({path:info.outputPath('semantic-process-icons.png'),animations:'disabled'});
  expect(errors).toEqual([]);expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
});

test('all approved glyphs and permission icons use the same vectors in light and dark',async({page},info)=>{
  await openAgent(page,'antigravity');
  await page.evaluate(()=>{
    const root=document.createElement('section');root.dataset.iconCatalog='';root.style.cssText='position:fixed;inset:0;overflow:auto;padding:20px;z-index:100;background:var(--page);color:var(--text);display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;align-content:start';
    for(const [key,value] of Object.entries(BridgeProcessIcons.icons)){
      const row=document.createElement('div');row.style.cssText='display:flex;align-items:center;gap:10px;height:34px;font-size:18px';row.append(BridgeProcessIcons.create(key),value.label);root.append(row);
    }
    document.body.append(root);
  });
  await expect(page.locator('[data-icon-catalog] svg')).toHaveCount(37);
  for(const scheme of ['light','dark']){
    await page.emulateMedia({colorScheme:scheme});await page.screenshot({path:info.outputPath('icon-catalog-'+scheme+'.png'),animations:'disabled',fullPage:false});
  }
  await page.evaluate(()=>document.querySelector('[data-icon-catalog]').remove());
  await page.evaluate(()=>agentFixture.view.renderRequests([{id:'native-pending',tool:'运行命令',input:{command:'test'},decisions:[{id:'deny',label:'拒绝'},{id:'allow',label:'允许'}]}]));
  await expect(page.locator('.approval-heading svg')).toHaveAttribute('data-process-icon','permission');
});

for(const [provider,names,icons] of [
  ['deepseek',['read','terminal_send','web_search','todo_write','schedule_create'],['file-read','terminal-input','web-search','plan','schedule']],
  ['zcode',['Read','Bash','Agent','TodoRead','Skill'],['file-read','command','agent','plan','skill']],
  ['antigravity',['read_file','swarm','read_board','post_message','update_focus'],['file-read','collaboration','board-read','board-write','focus']],
])test(provider+' maps its verified native identities in the production view',async({page})=>{
  await openAgent(page,provider);
  const rendered=await page.evaluate(names=>{
    const f=agentFixture;f.messages=names.map((toolName,index)=>({id:'native-'+index,role:'activity',toolName,title:toolName,text:'原生输出',turnId:'native'}));f.view.renderMessages(f.messages);
    return names.map((_,index)=>f.view.messageNodes.get('native-'+index).node.querySelector('summary svg').dataset.processIcon);
  },names);
  expect(rendered).toEqual(icons);
  await expect(page.locator('[data-agent-fixture] .ds-composer textarea')).toHaveValue('保留本地草稿');
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
});

for(const provider of ['antigravity','claude','deepseek','zcode'])test(provider+' running clock estimates from the original input when native start is absent',async({page})=>{
  const root=await openFoldingRun(page,provider,{processDefault:'open'});
  await page.evaluate(()=>{
    const f=agentFixture;f.now=Date.now();Date.now=()=>f.now;
    f.messages=f.messages.map(({turnStartedAt,...row},index)=>({...row,turnCompletionKnown:false,
      timestamp:index?f.now-1000:f.now-65000,...(!index?{originalQuestion:true}:{})}));
    f.view.renderMessages(f.messages);
  });
  const timer=root.locator('.chat-turn-locator');
  await expect(timer).toHaveText('预计用时 01:05',{timeout:3000});
  await page.evaluate(()=>{agentFixture.now+=2000;});
  await expect(timer).toHaveText('预计用时 01:07');
  await page.evaluate(()=>{
    const f=agentFixture;
    f.view.renderMessages(f.messages.map(row=>({...row,turnStartedAt:f.now-3000})));
  });
  await expect(timer).toHaveText('用时 3 秒');
  await page.evaluate(()=>{
    const f=agentFixture;f.view.renderMessages(f.messages.slice(1));
  });
  await expect(timer).toHaveText('正在思考与执行…');
  await page.evaluate(()=>{
    const f=agentFixture;f.view.renderMessages(f.messages.map(row=>({...row,turnStatus:'completed',turnCompletionKnown:true})));
  });
  await expect(timer).toHaveCount(0);
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
});

test('Claude failure stops the live clock without offering to replay or replacing a draft',async({page},info)=>{
  await openAgent(page,'claude');
  const root=page.locator('[data-agent-fixture]');
  await page.evaluate(()=>{
    const f=agentFixture;
    f.messages=f.messages.slice(0,3);
    f.view.renderMessages(f.messages);
  });
  await expect(root.locator('.chat-turn-locator')).toHaveCount(1);
  await page.evaluate(()=>{
    const f=agentFixture;
    f.view.renderMessages([...f.messages,{id:'failure',key:'failure',version:'1',role:'error',kind:'error',status:'failed',
      text:'The selected model is unavailable.',turnId:'native-turn'}].map(row=>({...row,turnStatus:'failed',turnCompletionKnown:true})));
  });
  await expect(root.locator('.chat-turn-locator')).toHaveCount(0);
  await expect(root.locator('.chat-turn-completion')).toContainText('运行失败');
  await expect(root.getByText('The selected model is unavailable.',{exact:true})).toBeVisible();
  await expect(root.getByRole('button',{name:/重发|重新发送/})).toHaveCount(0);
  expect(await page.evaluate(()=>agentFixture.view.input.value)).toBe('保留本地草稿');
  expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
  await page.screenshot({path:info.outputPath('failure.png')});
});

for(const provider of ['antigravity','claude','deepseek','zcode'])test(provider+' shares question actions without adding unsupported decisions',async({page},info)=>{
  await openAgent(page,provider);
  await page.evaluate(provider=>{
    const options=[{label:'手机'},{label:'电脑'}],nativeSkip=provider==='antigravity';
    agentFixture.view.renderRequests([{id:'ask',needsInput:true,canCancel:nativeSkip,cancelLabel:'取消',
      exclusiveWriteIn:nativeSkip,input:{questions:[{id:'layout',question:'优先检查哪一种布局？',options,canSkip:nativeSkip}]}}]);
  },provider);
  const card=page.locator('[data-agent-fixture] .approval'),buttons=card.locator('.actions button');
  await expect(buttons).toHaveText(provider==='antigravity'?['取消','跳过','发送']:provider==='claude'?['取消','发送']:['发送']);
  await expect(card.getByRole('checkbox')).toHaveCount(0);
  expect(await card.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBe(true);
  if(provider==='antigravity'){
    await page.screenshot({path:info.outputPath('question.png'),animations:'disabled'});
    await card.getByRole('button',{name:'跳过',exact:true}).click();
  }else{
    await card.getByRole('combobox').selectOption('手机');
    await card.getByRole('button',{name:'发送',exact:true}).click();
  }
  const writes=await page.evaluate(()=>agentFixture.calls.filter(call=>call.body));
  expect(writes).toHaveLength(1);
  expect(writes[0].body.answers.layout).toEqual(provider==='antigravity'?{skipped:true,answers:[]}:{answers:['手机']});
});

test('independent suggestions use a single explicit request and never replace a draft',async({page})=>{
  await openAgent(page,'deepseek',{completed:true});
  await page.evaluate(()=>{
    const {view,detail}=agentFixture;
    const next=detail();
    next.draftAccountIdentity='fixture-owner';
    next.capabilities={send:true,models:true,effort:true};
    next.session.model='deepseek-account/current';
    next.session.composerPrediction={id:'abc',sourceTurnId:'t',status:'available',options:1};
    view.applyDetail(next);clearTimeout(view.timer);
    view.input.value='保留本地草稿';view.input.dispatchEvent(new Event('input',{bubbles:true}));
    view.readModelCatalog=async()=>({models:[
      {id:'deepseek-account/custom',name:'Custom',efforts:['auto-x']},
      {id:'unrelated/custom',name:'Do not cross providers'},
    ]});
    agentFixture.generated=[];
    const request=view.request.bind(view);
    view.request=async(url,body,...rest)=>{
      if(!url.includes('/prediction'))return request(url,body,...rest);
      agentFixture.generated.push({url,body});return {text:'继续测试'};
    };
    view.toolbar.requestSync();
  });
  const tools=page.locator('[data-agent-fixture] .toolbar-more:visible');
  await tools.click();
  await page.locator('.toolbar-menu[open] .toolbar-suggestion-settings').click();
  const dialog=page.locator('.suggestion-settings[open]');
  await expect(dialog).toContainText('当前账号');
  await dialog.getByRole('button',{name:'自定义'}).click();
  const model=dialog.getByLabel('建议模型');
  await expect(model.locator('option')).toHaveCount(2);
  await model.selectOption('deepseek-account/custom');
  await dialog.getByLabel('思考强度').selectOption('auto-x');
  await dialog.locator('textarea').fill('一句话');
  await dialog.getByRole('button',{name:'保存'}).click();
  expect(await page.evaluate(()=>agentFixture.generated)).toEqual([]);
  await tools.click();
  const generate=page.locator('.toolbar-menu[open] .toolbar-prediction');
  await expect(generate).toHaveCount(0);
  await page.evaluate(()=>agentFixture.view.toolbar.prediction.activate());
  expect(await page.evaluate(()=>agentFixture.generated)).toEqual([]);
  expect(await page.evaluate(()=>agentFixture.view.input.value)).toBe('保留本地草稿');
  await page.evaluate(()=>{
    const input=agentFixture.view.input;
    input.value='';input.dispatchEvent(new Event('input',{bubbles:true}));
  });
  await expect(generate).toContainText('生成输入建议');
  await generate.click();
  const input=page.locator('[data-agent-fixture] textarea').first();
  await expect(input).toHaveAttribute('placeholder','继续测试');
  await tools.click();
  await expect(generate).toContainText('采用建议');
  await generate.click();
  await expect(input).toHaveValue('继续测试');
  await tools.click();
  await expect(generate).toHaveCount(0);
  expect(await page.evaluate(()=>agentFixture.generated.map(r=>r.body))).toEqual([{
    sessionId:'fixture-chat',sourceTurnId:'t',predictionId:'abc',generate:true,
    options:{mode:'custom',model:'deepseek-account/custom',effort:'auto-x',prompt:'一句话',account:'fixture-owner'},
  }]);
});

for(const [provider,reason] of [['claude','Claude 暂无原生建议'],['antigravity','同一 Google 账号'],['zcode','当前 ZCode 未提供原生预测']]){
  test(provider+' history offers suggestion settings without sending a message',async({page})=>{
    await openAgent(page,provider,{completed:true});
    await page.evaluate(()=>{
      const {view}=agentFixture;
      view.input.value='';view.input.dispatchEvent(new Event('input',{bubbles:true}));
      view.toolbar.requestSync();
    });
    await page.locator('[data-agent-fixture] .toolbar-more:visible').click();
    await page.locator('.toolbar-menu[open] .toolbar-prediction').click();
    await expect(page.locator('.suggestion-settings[open]')).toContainText(reason);
    expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
  });
}

async function suggestOnAgent(page,provider,source,nativeOnly=false){
  await openAgent(page,provider,{completed:true});
  await page.evaluate(({source,nativeOnly})=>{
    const f=agentFixture,{view}=f;
    const next=f.detail();
    next.draftAccountIdentity='fixture-account';
    next.session.composerPrediction={id:'recent',sourceTurnId:'turn',status:source==='native'?'ready':'available',source,nativeOnly,options:1};
    const request=view.request.bind(view);
    f.samples=[];
    view.request=async(url,body,...args)=>{
      if(!url.includes('/prediction'))return request(url,body,...args);
      f.samples.push(body);return {text:'继续审阅'};
    };
    view.applyDetail(next);clearTimeout(view.timer);
    view.input.value='';view.input.dispatchEvent(new Event('input',{bubbles:true}));
    view.toolbar.requestSync();
  },{source,nativeOnly});
  return {tools:page.locator('[data-agent-fixture] .toolbar-more:visible'),action:page.locator('.toolbar-menu[open] .toolbar-prediction'),
    input:page.locator('[data-agent-fixture] textarea').first()};
}

for(const family of ['claude','deepseek','antigravity','zcode']){
  test(family+' hides suggestion tools until a running turn stops',async({page})=>{
    const {tools,action}=await suggestOnAgent(page,family,'manual');
    await tools.click();
    await expect(action).toBeVisible();
    await page.evaluate(()=>{
      const {view}=agentFixture;
      view.state.status='active';view.toolbar.requestSync();
    });
    await expect(action).toHaveCount(0);
    await expect(page.locator('.toolbar-menu[open] .toolbar-suggestion-settings')).toBeHidden();
    await page.evaluate(()=>{
      const {view}=agentFixture;
      view.state.status='idle';view.toolbar.requestSync();
    });
    await expect(action).toBeVisible();
    expect(await page.evaluate(()=>agentFixture.samples)).toEqual([]);
  });
}

test('Claude reuses the native suggestion once without a manual generation or CLI',async({page})=>{
  const {tools,input}=await suggestOnAgent(page,'claude','native');
  await expect(input).toHaveAttribute('placeholder','继续审阅');
  await input.fill('我先看看');
  await tools.click();
  await expect(page.locator('.toolbar-menu[open] .toolbar-prediction')).toHaveCount(0);
  await page.locator('.toolbar-menu[open] .toolbar-suggestion-settings').click();
  const dialog=page.locator('.suggestion-settings[open]');
  await expect(dialog.getByLabel('自动显示已有建议')).toBeChecked();
  await dialog.getByRole('button',{name:'取消'}).click();
  await input.fill('');
  await expect(input).toHaveAttribute('placeholder','继续审阅');
  expect(await page.evaluate(()=>agentFixture.samples)).toEqual([{sessionId:'fixture-chat',sourceTurnId:'turn',predictionId:'recent',generate:false}]);
});

test('Claude cross-account suggestion confirms once, cancellation and new drafts never submit',async({page})=>{
  const {tools,input,action}=await suggestOnAgent(page,'claude','claude-code-confirm');
  const dialog=page.locator('.suggestion-review[open]');
  await tools.click();await action.click();
  await expect(dialog).toContainText('最多 8 条');
  await dialog.getByRole('button',{name:'取消'}).click();
  await tools.click();await action.click();
  await expect(dialog).toBeVisible();
  await page.evaluate(()=>{
    const {input}=agentFixture.view;
    input.value='我的草稿';input.dispatchEvent(new Event('input',{bubbles:true}));
  });
  await expect(dialog).toHaveCount(0);
  await expect(input).toHaveValue('我的草稿');
  expect(await page.evaluate(()=>agentFixture.samples)).toEqual([]);
  await input.fill('');await tools.click();await action.click();
  await dialog.getByRole('button',{name:'本次生成'}).click();
  await expect(input).toHaveAttribute('placeholder','继续审阅');
  expect(await page.evaluate(()=>agentFixture.samples)).toEqual([{
    sessionId:'fixture-chat',sourceTurnId:'turn',predictionId:'recent',generate:true,
    options:{mode:'native',account:'fixture-account',confirmClaudeCode:true},
  }]);
});

for(const [provider,source] of [['zcode',''],['antigravity','agy'],['claude','claude-code']]){
  test(provider+' manual suggestion identifies its source and waits for a tap',async({page})=>{
    const {tools,action,input}=await suggestOnAgent(page,provider,source,provider==='zcode');
    await tools.click();
    await page.locator('.toolbar-menu[open] .toolbar-suggestion-settings').click();
    const dialog=page.locator('.suggestion-settings[open]');
    await expect(dialog).toContainText(({zcode:'ZCode 原生输入建议',antigravity:'Antigravity CLI',claude:'本机 Claude Code'})[provider]);
    if(provider==='zcode')await expect(dialog.getByRole('button',{name:'自定义'})).toHaveCount(0);
    await dialog.getByRole('button',{name:provider==='zcode'?'完成':'取消'}).click();
    expect(await page.evaluate(()=>agentFixture.samples)).toEqual([]);
    await tools.click();await action.click();
    await expect(input).toHaveAttribute('placeholder','继续审阅');
    expect(await page.evaluate(()=>agentFixture.samples)).toEqual([{
      sessionId:'fixture-chat',sourceTurnId:'turn',predictionId:'recent',generate:true,
      options:{mode:'native',account:'fixture-account'},
    }]);
    expect(await page.evaluate(()=>agentFixture.calls.filter(call=>call.body))).toEqual([]);
  });
}

async function installLocalReader(page){
  await page.evaluate(()=>{
    const r=window.readerEvents={spoken:[],ends:[],cancelled:0};
    window.BridgeDeviceReading={play(text,lang,rate,finish){
      r.spoken.push({text,lang,rate});
      r.ends.push(finish);
      return ()=>r.cancelled++;
    }};
  });
}

for(const provider of ['claude','deepseek','zcode','antigravity'])test(provider+' offers manual reading for progress but never for tool output',async({page})=>{
  await openAgent(page,provider);
  await installLocalReader(page);
  await page.evaluate(()=>{
    const {view,messages}=agentFixture;
    const progress={...messages.at(-1),key:'progress',id:'progress',phase:'commentary',text:'已完成检查。'};
    view.renderMessages([...messages.slice(0,-1),progress]);
  });
  const chat=page.locator('[data-agent-fixture]');
  await expect(chat.locator('.message-speak')).toHaveCount(1);
  await chat.locator('[data-key=progress] .message-speak').click();
  await expect.poll(()=>page.evaluate(()=>readerEvents.spoken.map(item=>item.text))).toEqual(['已完成检查。']);
});

test('voice discovery stays local until requested, verifies the selected style and groups public results',async({page})=>{
  await openAgent(page,'codex',{completed:true});
  await page.evaluate(()=>{
    const state=window.directoryFixture={requests:[],plays:[],installs:[]};
    const data={state:'available',bases:[{id:'zipvoice',ready:false,bytes:150000000}],users:[],speakers:[]};
    BridgeChatSyncCache.owner={gatewayId:'1'.repeat(32),identity:'2'.repeat(64)};
    window.BridgeVoiceDevice={voiceFiles:true,start(op,args,receive){
      if(op==='library')queueMicrotask(()=>receive('result',JSON.stringify(data)));
      else if(op==='acquire')state.installs.push(args);
      return {cancel(){}};
    }};
    const original=window.api;
    const project={state:'listed',repo:'example/voices',revision:'9'.repeat(40),ticket:'t',
      items:['轻快','从容优雅'].map((name,id)=>({id,name,group:'夏日',tone:'清晰',bytes:202000}))};
    window.api=async(path,body,...args)=>{
      if(path!=='/api/mobile/voice-source')return original(path,body,...args);
      state.requests.push(body);
      if(body.catalog)return {state:'directory',projects:[project]};
      if(body.search)return {state:'results',repos:['a/first','b/mirror','c/prompt','d/net','e/model']};
      if(body.url?.endsWith('/prompt'))return {state:'empty',reason:'unpaired',revision:'2'.repeat(40)};
      if(body.url?.endsWith('/net'))return {state:'limited'};
      if(body.url?.endsWith('/model'))return {state:'empty',reason:'weights',revision:'3'.repeat(40)};
      if(body.url)return project;
      if(body.check===0)await new Promise(resolve=>state.previous=resolve);
      if(body.check!=null)return {state:'checked',seconds:3.4,bytes:202500,words:'原声'+body.check};
      throw Error('unexpected request');
    };
    BridgeReaderVoices.open();
  });
  const sheet=page.locator('.reader-library');
  await sheet.getByRole('button',{name:'发现'}).click();
  const field=sheet.getByLabel('搜索音色、语气或粘贴链接');
  await expect(sheet.locator('.voice-result')).toHaveCount(1);
  await field.fill('夏日从容');
  await field.press('Enter');
  await expect(sheet.locator('.voice-result')).toContainText('从容优雅');
  expect(await page.evaluate(()=>directoryFixture.requests)).toEqual([{catalog:true}]);
  await field.fill('sk-test');
  await expect(sheet.getByRole('button',{name:'搜索'})).toHaveCount(0);
  await field.fill('新音色');
  await sheet.getByRole('button',{name:'搜索'}).click();
  await expect(sheet.locator('.voice-sources .voice-result')).toHaveCount(1);
  await expect(sheet.locator('.voice-sources')).toContainText('核对配文');
  await expect(sheet.locator('.voice-sources')).toContainText('限制访问');
  await expect(sheet.locator('.voice-other')).toContainText('只有模型文件');
  await sheet.locator('.voice-sources .voice-open').click();
  await expect(sheet.getByRole('button',{name:'安装',exact:true})).toHaveCount(0);
  await sheet.getByRole('button',{name:/从容优雅/}).first().click();
  await expect(sheet.locator('.voice-install')).toContainText('150.2 MB');
  await page.evaluate(()=>directoryFixture.previous());
  await expect(sheet.locator('.voice-words')).toContainText('原声1');
  await expect(sheet.locator('.voice-style [aria-pressed=true]')).toHaveCount(1);
  expect(await page.evaluate(()=>directoryFixture.installs)).toEqual([]);
  await sheet.getByRole('button',{name:'安装',exact:true}).click();
  await expect(sheet.locator('.voice-transfer')).toContainText('夏日 · 从容优雅');
  expect(await page.evaluate(()=>directoryFixture.installs.length)).toBe(1);
});

test('voice download waits for focus, retries only the missing part and reuses the installed reader',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    const state=window.downloadFixture={focused:true,attempts:[],parts:[],starts:0,cancels:0,preparing:true};
    Object.defineProperty(document,'hasFocus',{value:()=>state.focused});
    const user='a'.repeat(32), base={id:'zipvoice',ready:false,bytes:786432};
    const data={state:'available',bases:[base],speakers:[],users:[]};
    BridgeChatSyncCache.owner={gatewayId:'1'.repeat(32),identity:'2'.repeat(64)};
    window.BridgeVoiceDevice={voiceFiles:true,start(op,args,receive){
      const next=(base,offset=0)=>queueMicrotask(()=>receive('next',JSON.stringify({state:'transfer',base,offset})));
      const result=()=>queueMicrotask(()=>receive('result',JSON.stringify(data)));
      if(op==='library')result();
      else{state.starts++;next('zipvoice');}
      return {cancel(){state.cancels++;},reply({offset}){
        if(!state.focused)return false;
        state.parts.push(offset);
        if(base.ready){data.users.push({id:user,name:'Test',base:'zipvoice'});data.user=user;result();}
        else if(!offset)next(undefined,393216);
        else{base.ready=true;next('reference');}
        return true;
      }};
    }};
    const original=window.api;
    window.api=async(path,body,...args)=>{
      if(path==='/api/mobile/voice-source'&&body.catalog)return {state:'directory',projects:[]};
      if(path==='/api/mobile/voice-source'&&body.check===9)return {state:'checked',seconds:3,bytes:300,words:'Hi'};
      if(path==='/api/mobile/voice-source'&&body.url)
        return {state:'listed',repo:'test/voices',ticket:'t',items:[{id:9,group:'Demo',name:'Test',bytes:12}]};
      if(!path.startsWith('/api/mobile/voice-'))return original(path,body,...args);
      if(state.preparing)return {state:'preparing',downloaded:250,size:1000};
      state.attempts.push(body.offset);
      if(body.ticket)return {state:'ready',size:12,offset:0,data:'a'.repeat(16)};
      if(!body.offset)state.focused=false;
      else if(!state.restored)return {state:'failed'};
      return {state:'ready',size:base.bytes,offset:body.offset,data:'a'.repeat(524288)};
    };
    window.BridgeDeviceReading={play(text,lang,rate,finish){queueMicrotask(()=>finish('end'));return ()=>{};}};
    BridgeReaderVoices.open();
  });
  const sheet=page.locator('.reader-library'), transfer=sheet.locator('.voice-transfer');
  await sheet.getByRole('button',{name:'发现'}).click();
  await sheet.getByLabel('搜索音色、语气或粘贴链接').fill('https://github.com/test/voices');
  await sheet.getByRole('button',{name:'读取'}).click();
  await sheet.getByRole('button',{name:'安装',exact:true}).click();
  await expect(transfer).toContainText('Demo · Test');
  await expect(transfer).toContainText('网关正在下载基础包');
  await expect(transfer).toContainText('25%');
  await page.evaluate(()=>{downloadFixture.preparing=false;});
  await expect(transfer).toContainText('50%');
  expect(await page.evaluate(()=>downloadFixture.parts)).toEqual([]);
  await page.evaluate(()=>{downloadFixture.focused=true;window.dispatchEvent(new Event('focus'));});
  const resume=transfer.getByRole('button',{name:'继续下载'});
  await expect(resume).toBeVisible();
  await page.evaluate(()=>{downloadFixture.restored=true;});
  await resume.click();
  await expect(sheet.locator('.voice-choice[aria-pressed=true]')).toContainText('Test');
  expect(await page.evaluate(()=>downloadFixture)).toMatchObject({
    starts:1,cancels:0,attempts:[0,393216,393216,393216,393216,0],parts:[0,393216,0]
  });
  await expect(transfer).toBeHidden();
});

test('voice download retries in place and keeps direct progress when the picker closes',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    BridgeChatSyncCache.owner={gatewayId:'1'.repeat(32),identity:'2'.repeat(64)};
    const state=window.downloadFixture={attempts:0,cancels:0,focused:true};
    Object.defineProperty(document,'hasFocus',{value:()=>state.focused});
    window.BridgeVoiceDevice={voiceFiles:true,start(op,args,receive){
      if(op==='library'){
        const data={state:'available',users:[],speakers:[],bases:[{id:'chaowen',ready:false,bytes:200}]};
        queueMicrotask(()=>receive('result',JSON.stringify({...data,installing:'chaowen',downloaded:80})));
      }else if(++state.attempts===1)return null;
      else queueMicrotask(()=>receive('next',JSON.stringify({state:'transfer',base:'chaowen',offset:0})));
      return {reply(payload){state.direct=payload.direct;return true;},cancel(){state.cancels++;}};
    }};
    const original=window.api;
    window.api=async(path,body,...args)=>{
      if(path!=='/api/mobile/voice-pack')return original(path,body,...args);
      state.request=body;
      return {state:'failed'};
    };
    BridgeReaderVoices.open();
  });
  const sheet=page.locator('.reader-library'), transfer=sheet.locator('.voice-transfer');
  await sheet.getByRole('button',{name:'发现'}).click();
  await sheet.getByRole('button',{name:'下载'}).click();
  await expect(transfer).toContainText('手机未能开始下载');
  await transfer.getByRole('button',{name:'重试'}).click();
  await expect(transfer).toContainText('手机直连');
  await expect(transfer).toContainText('40%');
  await page.evaluate(()=>{downloadFixture.focused=false;document.querySelector('dialog.reader-library').close();});
  await expect(sheet).toHaveCount(0);
  expect(await page.evaluate(()=>downloadFixture)).toMatchObject({
    attempts:2,cancels:0,direct:true,request:{base:'chaowen',offset:0,retry:true}
  });
  await page.evaluate(()=>{downloadFixture.focused=true;window.dispatchEvent(new Event('focus'));});
  await page.evaluate(()=>BridgeReaderVoices.open());
  await expect(transfer).toContainText('40%');
  expect(await page.evaluate(()=>downloadFixture)).toMatchObject({attempts:2,cancels:0});
});

test('native voice download restores progress, never restarts or auto-plays on return, and supports cancel',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    BridgeChatSyncCache.owner={gatewayId:'1'.repeat(32),identity:'2'.repeat(64)};
    const state=window.bgVoice={runs:0,cancels:0,spoken:0,received:100};
    const base={id:'chaowen',ready:false,bytes:800};
    const library={state:'available',users:[],speakers:[],bases:[base]};
    window.BridgeVoiceRoute=()=>({grant:'a'.repeat(32),channel:''});
    window.BridgeDeviceReading={play(){state.spoken++;return ()=>{};}};
    window.BridgeVoiceDevice={voiceFiles:true,backgroundVoice:true,start(op,args,receive){
      if (op==='library') {
        const transfer={phase:'device',base:'chaowen',received:state.received,total:800};
        queueMicrotask(()=>receive('result',JSON.stringify({...library,transfer})));
      } else {
        if (!JSON.parse(args.background).grant) throw Error();
        state.runs++;
        state.finish=()=>{base.ready=true;receive('result','{"state":"available","installed":"chaowen"}');};
      }
      return {cancel(){state.cancels++;}};
    }};
    BridgeReaderVoices.open();
  });
  const sheet=page.locator('.reader-library'),transfer=sheet.locator('.voice-transfer');
  const start=async()=>{
    await sheet.getByRole('button',{name:'发现'}).click();
    await sheet.getByRole('button',{name:'下载'}).click();
    await expect(transfer).toContainText('12%');
  };
  await start();
  await transfer.getByRole('button',{name:'取消下载'}).click();
  await expect(transfer).toBeHidden();
  await start();
  await sheet.getByRole('button',{name:'收起'}).click();
  await expect(sheet).toHaveCount(0);
  await page.evaluate(()=>{bgVoice.received=600;BridgeReaderVoices.open();});
  await expect(transfer).toContainText('75%');
  await sheet.getByRole('button',{name:'收起'}).click();
  await expect(sheet).toHaveCount(0);
  await page.evaluate(()=>{bgVoice.finish();BridgeReaderVoices.open();});
  await expect(transfer).toBeHidden();
  await expect(sheet.locator('.voice-status')).toContainText('已安装');
  expect(await page.evaluate(()=>[bgVoice.runs,bgVoice.cancels,bgVoice.spoken])).toEqual([2,1,0]);
});

test('voice library imports one ZIP selection and previews the same profile after installing its reader',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    const user='4'.repeat(32);
    const data={state:'available',bases:[{id:'zipvoice',ready:false,bytes:6000}],speakers:[],users:[]};
    const state=window.zipFixture={data,calls:[]};
    BridgeChatSyncCache.owner={gatewayId:'1'.repeat(32),identity:'2'.repeat(64)};
    window.BridgeVoiceDevice={voiceFiles:true,start(op,args,receive){
      const reply=payload=>{
        state.choice=payload.choice;
        data.users.push({id:user,name:'Alto',base:'zipvoice'});
        queueMicrotask(()=>receive('result',JSON.stringify({...data,user})));
        return true;
      };
      queueMicrotask(()=>{
        if(op==='import')return receive('next',JSON.stringify({state:'details',options:['A','Alto']}));
        if(op==='acquire'){
          state.base=args.base;
          data.bases[0].ready=true;
        }
        receive('result',JSON.stringify(data));
      });
      return {cancel(){},reply};
    }};
    window.BridgeDeviceReading={play(text,lang,rate,finish,clock,offset,voice){
      state.calls.push({text,voice,rate});
      queueMicrotask(()=>finish('end'));
      return ()=>{};
    }};
    window.BridgeReaderVoices.open();
  });
  const sheet=page.locator('.reader-library');
  await sheet.getByRole('button',{name:'管理',exact:true}).click();
  await sheet.getByRole('button',{name:'选择文件'}).click();
  await sheet.getByLabel('选择音色').selectOption('1');
  await sheet.getByRole('button',{name:'导入',exact:true}).click();
  const profile=sheet.locator('.voice-row').filter({hasText:'Alto'});
  await expect(profile).toBeVisible();
  await sheet.getByLabel('自定义试听文本').fill('试读一句中文。');
  await profile.getByRole('button',{name:'下载'}).click();
  await expect.poll(()=>page.evaluate(()=>zipFixture.calls.length)).toBe(1);
  expect(await page.evaluate(()=>[zipFixture.choice,zipFixture.base,zipFixture.calls[0]])).toEqual([
    1,'zipvoice',{text:'试读一句中文。',voice:'pack:user:'+'4'.repeat(32),rate:1}
  ]);
  await expect(sheet.locator('.voice-choice[aria-pressed=true]')).toHaveText(/Alto/);
  await sheet.getByRole('button',{name:'取消'}).click();
});

test('browser reader offers distinct installed speakers, filters aliases and keeps English local',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    const list=[['云','zh-CN'],['云','zh-TW'],['中文','zh'],['中文 简体','zh-CN'],['zh_TW','zh-TW'],
      ['English','en-US'],['River','en-US'],['Other','zh-CN']];
    window.offered=list.map(([name,lang],i)=>({name,lang,voiceURI:'v'+i,localService:i!==7,default:i===6}));
    window.played=[];
    Object.defineProperty(window,'SpeechSynthesisUtterance',{value:class{constructor(text){this.text=text;}}});
    Object.defineProperty(window,'speechSynthesis',{value:{getVoices:()=>offered,cancel(){},
      speak(item){played.push(item.voice.voiceURI);queueMicrotask(()=>item.onend());}}});
    BridgeChatSyncCache.owner={gatewayId:'1'.repeat(32),identity:'2'.repeat(64)};
    BridgeReaderVoices.open();
  });
  const sheet=page.locator('.reader-library');
  await expect(sheet.locator('.voice-choice')).toHaveCount(3);
  await expect(sheet.getByRole('button',{name:'管理'})).toHaveCount(0);
  await sheet.getByRole('button',{name:/云/}).click();
  await expect.poll(()=>page.evaluate(()=>played)).toEqual(['v0','v6']);
  await sheet.getByRole('button',{name:'完成'}).click();
  await expect(sheet).toHaveCount(0);
  await page.evaluate(()=>BridgeReaderVoices.open());
  await expect(sheet.locator('.voice-choice[aria-pressed=true]')).toHaveText(/云/);
});

test('voice library previews without saving and reads a selected pack in the same chat',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    const user = '5'.repeat(32);
    const state = window.voices = {user,calls:[],library:{
      state:'available',bases:[{id:'zipvoice',ready:true,bytes:5,storage:10}],
      speakers:[],users:[{id:user,name:'Sample',base:'zipvoice'}]
    }};
    const cache = window.BridgeChatSyncCache;
    cache.owner = {gatewayId:'1'.repeat(32),identity:'2'.repeat(64)};
    window.BridgeVoiceDevice={voiceFiles:true,start(op,options,receive){
      if (op !== 'library') throw Error(op);
      queueMicrotask(()=>receive('result',JSON.stringify(state.library)));
      return {cancel(){}};
    }};
    window.BridgeDeviceReading={play(text,lang,rate,finish,clock,offset,voice){
      state.calls.push({lang,rate,voice});
      if (clock) state.clock=clock;
      if (!clock || state.finish) queueMicrotask(()=>finish('end'));
      return Object.assign(()=>{},{waiting:!!voice});
    }};
    document.dispatchEvent(new Event('bridge-voice-ready'));
  });
  const chat=page.locator('[data-agent-fixture]');
  await chat.locator('.message-speak').last().click();
  const strip=chat.locator('.reading-strip');
  const open=strip.getByRole('button',{name:'朗读音色'});
  await open.click();
  const dialog=page.locator('.reader-library');
  const title=dialog.locator('.picker-head h2');
  expect(await title.evaluate(el=>el.offsetHeight < 2*parseFloat(getComputedStyle(el).fontSize))).toBe(true);
  const sample=dialog.getByRole('button',{name:/Sample/});
  await sample.click();
  await expect(sample).toHaveAttribute('aria-pressed','true');
  await expect(dialog.locator('[aria-pressed=true].voice-choice')).toHaveCount(1);
  await dialog.getByLabel('朗读倍速').selectOption('2');
  await expect.poll(()=>page.evaluate(()=>voices.calls.slice(-2).map(c=>[c.lang,c.rate]))).toEqual([['zh-CN',2],['en-US',2]]);
  await dialog.getByRole('button',{name:'取消'}).click();
  await open.click();
  await expect(sample).toHaveAttribute('aria-pressed','false');
  await expect(dialog.getByLabel('朗读倍速')).toHaveValue('1');
  await sample.click();
  await dialog.getByLabel('使用范围').selectOption('chat');
  await dialog.getByRole('button',{name:'完成'}).click();
  const expected='pack:user:'+'5'.repeat(32);
  await expect.poll(()=>page.evaluate(()=>voices.calls.at(-1).voice)).toBe(expected);
  await expect(strip).toContainText('正在合成');
  await page.evaluate(()=>voices.clock.ready());
  await expect(strip).not.toContainText('正在合成');
  await strip.getByRole('button',{name:'停止朗读'}).click();
  await chat.locator('.message-speak').last().click();
  await expect.poll(()=>page.evaluate(()=>voices.calls.at(-1).voice)).toBe(expected);
  for (const end of ['stop','finish','switch']) {
    await open.click();
    await dialog.locator('[data-reader-voice=""]').click();
    await dialog.getByLabel('使用范围').selectOption('once');
    if (end==='finish') await page.evaluate(()=>{ voices.finish=true; });
    await dialog.getByRole('button',{name:'完成'}).click();
    await expect.poll(()=>page.evaluate(()=>voices.calls.at(-1).voice || '')).toBe('');
    if (end==='stop') await strip.getByRole('button',{name:'停止朗读'}).click();
    if (end==='switch') {
      await page.evaluate(()=>BridgeReadAloud.read(agentFixture.view.messages,{id:'another'},()=> '下一条回复。'));
    } else {
      await expect(strip).toHaveCount(0);
      await page.evaluate(()=>{ voices.finish=false; });
      await chat.locator('.message-speak').last().click();
    }
    await expect.poll(()=>page.evaluate(()=>voices.calls.at(-1).voice)).toBe(expected);
  }
  expect(await page.evaluate(async()=>{
    const view=agentFixture.view.messages;
    const root=view.closest('.timeline')||view;
    const prefs=window.BridgeReaderVoices.snapshot(BridgeChatSyncCache.owner);
    const saved=JSON.stringify(prefs);
    const matches=Object.keys(prefs.choices).length;
    window.BridgeChatSyncCache.owner={...BridgeChatSyncCache.owner,identity:'4'.repeat(64)};
    return [matches,!!(await BridgeReaderVoices.selected(root)),saved.includes('Sample')];
  })).toEqual([1,false,false]);
  expect(await strip.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBeTruthy();
});

test('reply speaker shares playback, scrubbing, speed and stop across agents',async({page})=>{
  await openAgent(page,'deepseek',{completed:true});
  await installLocalReader(page);
  const chat=page.locator('[data-agent-fixture]');
  const button=chat.locator('.message-speak');
  await expect(button).toHaveCount(1);
  await button.click();
  const player=chat.locator('.reading-strip');
  await expect(player).toBeVisible();
  await expect(player.getByRole('slider')).toHaveAttribute('aria-label','朗读进度');
  expect(await page.evaluate(()=>readerEvents.spoken)).toEqual([{text:'实际结果保留正文颜色。',lang:'zh-CN',rate:1}]);
  await player.getByRole('button',{name:'暂停朗读'}).click();
  await page.evaluate(()=>readerEvents.ends[0]('end'));
  expect(await page.evaluate(()=>readerEvents.spoken.length)).toBe(1);
  await player.getByRole('button',{name:'继续朗读'}).click();
  await player.getByRole('button',{name:'朗读倍速'}).click();
  expect(await page.evaluate(()=>readerEvents.spoken.at(-1).rate)).toBe(1.25);
  const box=await player.locator('input').boundingBox();
  await page.mouse.click(box.x+box.width*.75,box.y+box.height/2);
  await expect.poll(()=>page.evaluate(()=>readerEvents.spoken.at(-1).text)).toBe('继续阅读正文。');
  expect(await player.evaluate(el=>el.scrollWidth<=el.clientWidth+1)).toBeTruthy();
  await test.info().attach('local-reader',{contentType:'image/png',body:await chat.screenshot()});
  await player.getByRole('button',{name:'后退约 10 秒'}).click();
  await player.getByRole('button',{name:'前进约 10 秒'}).click();
  await player.getByRole('button',{name:'停止朗读'}).click();
  await expect(player).toHaveCount(0);
  expect(await page.evaluate(()=>agentFixture.calls.filter(c=>c.body))).toEqual([]);
  await button.click();
  await page.evaluate(()=>agentFixture.view.backToList());
  await expect(player).toHaveCount(0);
});

test('offline reading never sends punctuation alone and keeps numbers and closing quotes together',async({page})=>{
  await openAgent(page,'codex',{completed:true});
  const parts=await page.evaluate(()=>ReadAloudText.forVoice(
    '他说：“请重试。”……\n下一句是 3.14，完成 80%。 🎉\n'+ '长文。'.repeat(8)+'最后一句。', 'pack:user:'+'5'.repeat(32)
  ).map(p=>p.text));
  expect(parts[0]).toBe('他说：“请重试。”……');
  expect(parts.some(s=>s.includes('3.14')&&s.includes('80%'))).toBe(true);
  expect(parts.every(s=>/[\p{L}\p{N}]/u.test(s))).toBe(true);
  expect(parts.join('').match(/长文/g)).toHaveLength(8);
  expect(parts.at(-1)).toContain('最后一句。');
});

test('short openings keep new words and mixed numbers intact for a local reader',async({page})=>{
  await openAgent(page,'codex',{completed:true});
  const original=['这条特别长的语音将会在朗读开始时自然地停顿一下。','这段计算结果包括 1,234.56 元以及额外的百分之五手续费。','请在晚上六点整打开 GitHub-Mobile-Bridge 应用并查找对应功能。'];
  const groups=await page.evaluate(texts=>texts.map(text=>ReadAloudText.forVoice(text,'pack:user:'+'5'.repeat(32)).map(p=>p.text)),original);
  expect(groups[0][0].length).toBeLessThan(19);
  expect(groups[1].some(s=>s.includes('1,234.56 元'))).toBe(true);
  expect(groups[2].some(s=>s.includes('GitHub-Mobile-Bridge'))).toBe(true);
  expect(groups.map(group=>group.join('').replace(/\s/g,''))).toEqual(original.map(s=>s.replace(/\s/g,'')));
});

test('mixed reading keeps the return to Chinese in the same breath',async({page})=>{
  await openAgent(page,'codex',{completed:true});
  const lines=['如果用户下载了 Hello World 然后继续阅读这行内容，会感觉如何？',
    '如果你使用的是 GitHub 这个网站就可以直接下载。','你可以先阅读 README 然后打开这个项目。',
    '把这个文件复制到 Desktop 目录里。','这次先检查本地的文件夹再从这里运行 Hello World 然后继续阅读这段很长的正文并确认内容。',
    ...[25,26,31,32,38,43].map(n=>'读'.repeat(n)+'Hello World 然后继续阅读之前的内容。')];
  const parts=await page.evaluate(input=>input.map(line=>ReadAloudText.forVoice(line,'pack:user:'+'5'.repeat(32)).map(p=>p.text)),lines);
  expect(parts[0]).toEqual(['如果用户下载了 Hello World 然后继续阅读这行内容，','会感觉如何？']);
  for (let i=1;i<=3;i++) expect(parts[i]).toEqual([lines[i]]);
  for (const group of parts.slice(4)) {
    expect(group.some(p=>p.includes('Hello World 然后'))).toBeTruthy();
    expect(group.every(p=>Array.from(p).length<=38)).toBeTruthy();
  }
  expect(parts.map(p=>p.join('').replace(/\s/g,''))).toEqual(lines.map(s=>s.replace(/\s/g,'')));
});

test('fast local reading keeps the first breath and bounds work to the same speaker',async({page})=>{
  await openAgent(page,'codex',{completed:true});
  const calls=await page.evaluate(()=>{
    const calls=[];
    window.BridgeDeviceReading={play(text,lang,speed,finish,clock,offset,voice,next,after,upcoming){
      calls.push({text,next,after,upcoming});
      return ()=>{};
    }};
    const article='从这里出发，大家开始讨论下一站的安排。第二句。第三句。第四句。第五句。第六句。第七句。第八句。';
    const custom='pack:user:'+'5'.repeat(32);
    for (const speed of [1,1.5,2]) BridgeReadAloud.preview(custom,'',speed,()=>{},article)();
    BridgeReadAloud.preview('pack:chaowen','pack:kokoro:1',2,()=>{},'先读中文。Hello. 继续中文。')();
    return calls;
  });
  expect(calls[0].text).toBe('从这里出发，');
  expect(calls[0].upcoming).toEqual([]);
  expect(calls[1].upcoming).toEqual(['第四句。','第五句。']);
  expect(calls[2]).toEqual({text:'从这里出发，大家开始讨论下一站的安排。',next:'第二句。',after:'第三句。',
    upcoming:['第四句。','第五句。','第六句。','第七句。']});
  expect(calls[3]).toEqual({text:'先读中文。',next:'',after:'',upcoming:[]});
});

test('reading keeps a rejected phrase until explicit local fallback and then returns to the selected voice',async({page})=>{
  await openAgent(page,'deepseek',{completed:true});
  const voice='pack:user:'+'a'.repeat(32);
  await page.evaluate(voice=>{
    window.attempts=[];
    window.BridgeReaderVoices={...BridgeReaderVoices,selected:()=>({voice})};
    window.BridgeDeviceReading={play(text,lang,rate,done,clock,offset,chosen,next,after){
      attempts.push([text,chosen,next,after]);
      done(text==='こんにちは。' && chosen?'noVoice':'end');
      return Object.assign(()=>{},{waiting:true});
    }};
    const f=agentFixture;
    f.messages=f.messages.map(row=>row.id==='answer'?{...row,version:'2',text:'开始。こんにちは。继续。'}:row);
    f.view.renderMessages(f.messages);
  },voice);
  await page.locator('[data-agent-fixture] .message-speak').last().click();
  const strip=page.locator('.reading-strip');
  await expect(strip).toContainText('这段暂时无法朗读');
  expect(await page.evaluate(()=>attempts.length)).toBe(2);
  await strip.getByRole('button',{name:'重试',exact:true}).click();
  await expect.poll(()=>page.evaluate(()=>attempts.length)).toBe(3);
  await strip.getByRole('button',{name:'这段用系统音色'}).click();
  await expect.poll(()=>page.evaluate(()=>attempts)).toEqual([
    ['开始。',voice,'こんにちは。','继续。'],['こんにちは。',voice,'继续。',''],
    ['こんにちは。',voice,'继续。',''],
    ['こんにちは。','','',''],['继续。',voice,'','']
  ]);
  await expect(page.locator('.reading-strip')).toHaveCount(0);
});

test('reading highlights the rendered answer by word, ignores markup and clears stale callbacks',async({page})=>{
  await openAgent(page,'deepseek',{completed:true});
  await page.evaluate(()=>{
    const f=agentFixture;
    f.messages=f.messages.map(row=>row.id==='answer'?{...row,version:'2',
      text:'**你好** Hello 28！\n\n~~~\nHello 28\n~~~\n\n**你好** Hello 28！'}:row);
    f.view.renderMessages(f.messages);
    window.readingClocks=[];
    window.BridgeDeviceReading={play(text,lang,rate,finish,clock){
      readingClocks.push({clock,finish,text});
      return Object.assign(()=>{},{waiting:true});
    }};
  });
  const chat=page.locator('[data-agent-fixture]');
  await chat.locator('.message-speak').last().click();
  await expect.poll(()=>page.evaluate(()=>readingClocks.length)).toBe(1);
  const state=()=>page.evaluate(()=>{
    if (!CSS.highlights || !window.Highlight) return document.querySelector('.reading-highlight > span')?'overlay':'';
    const range=Array.from(CSS.highlights.get('bridge-reading')||[])[0];
    if (!range) return '';
    const parent=range.startContainer.parentElement.closest('p');
    return [range.toString(),Array.from(parent.parentNode.querySelectorAll('p')).indexOf(parent)];
  });
  expect(await state()).toEqual('');
  await page.evaluate(()=>readingClocks[0].clock(0,6));
  expect([['你好',0],'overlay']).toContainEqual(await state());
  await page.evaluate(()=>readingClocks[0].clock(4.8,6));
  expect([['28',0],'overlay']).toContainEqual(await state());
  await page.evaluate(()=>readingClocks[0].finish('end'));
  await expect.poll(()=>page.evaluate(()=>readingClocks.length)).toBe(2);
  await page.evaluate(()=>{
    readingClocks[1].clock.ready(6000);
    readingClocks[1].clock.boundary(3);
    readingClocks[0].clock.boundary(0);
  });
  expect([['Hello',1],'overlay']).toContainEqual(await state());
  await chat.getByRole('button',{name:'停止朗读'}).click();
  await page.evaluate(()=>readingClocks[1].clock(1,6));
  expect(await state()).toEqual('');
});

test('mobile reader negotiates timed controls and ignores stale or unauthorized callbacks',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    window.mobileCommands=[];
    window.prompt=(name,raw)=>{
      if(name!=='codexbridge-read-aloud:local-test')return null;
      const args=JSON.parse(raw);mobileCommands.push(args);
      return args.op==='play'?'timed':'queued';
    };
  });
  await page.evaluate(require('node:fs').readFileSync(require.resolve('../../mobile/shared/web/mobile-ui.js'),'utf8')
    .replaceAll('__BRIDGE_CLIPBOARD_TOKEN__','local-test'));
  const chat=page.locator('[data-agent-fixture]');
  await chat.locator('.message-speak').last().click();
  const strip=chat.locator('.reading-strip');
  await expect.poll(()=>page.evaluate(()=>mobileCommands.length)).toBe(1);
  const first=await page.evaluate(()=>mobileCommands[0]);
  expect(first).toMatchObject({clock:true,offset:0,lang:'zh-CN',text:'实际结果保留正文颜色。'});
  await page.evaluate(id=>{
    BridgeDeviceReading.receive('wrong',id,'end');
    BridgeDeviceReading.receive('local-test','old','end');
    BridgeDeviceReading.receive('local-test',id,'time',500,12000);
  },first.id);
  await strip.getByRole('button',{name:'朗读倍速'}).click();
  await strip.getByRole('button',{name:'暂停朗读'}).click();
  await strip.getByRole('button',{name:'停止朗读'}).click();
  expect(await page.evaluate(()=>mobileCommands.slice(1))).toEqual([
    {op:'speed',id:first.id,value:1.25},{op:'pause',id:first.id},{op:'cancel',id:first.id},
  ]);
  await page.evaluate(id=>BridgeDeviceReading.receive('local-test',id,'end'),first.id);
  await expect(strip).toHaveCount(0);
  expect(await page.evaluate(()=>mobileCommands.length)).toBe(4);
});

test('native player keeps the phrase and clock across speed, seek and pause',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    const record=window.clockFixture={calls:[],rates:[],phrases:[]};
    window.BridgeDeviceReading={play(text,lang,rate,finish,clock,offset){
      record.rates.push(rate);record.clock=clock;record.finish=finish;record.phrases.push(text);
      const cancel=()=>record.calls.push(['cancel']);
      cancel.control=(name,value)=>{record.calls.push([name,value]);return true;};
      return cancel;
    }};
  });
  const chat=page.locator('[data-agent-fixture]');
  await chat.locator('.message-speak').last().click();
  const strip=chat.locator('.reading-strip'),speed=strip.getByRole('button',{name:'朗读倍速'});
  const auto=strip.getByRole('button',{name:'自动朗读新回复'});
  await expect(auto).toHaveAttribute('aria-pressed','false');
  await auto.click();
  await expect(auto).toHaveAttribute('aria-pressed','true');
  await expect(page.locator('#auto-read-replies')).toBeChecked();
  await page.evaluate(()=>document.querySelector('#auto-read-replies').click());
  await expect(auto).toHaveAttribute('aria-pressed','false');
  await page.evaluate(()=>clockFixture.clock(0,12));
  await expect(strip.locator('span').first()).toHaveText(/^0:00/);
  await page.waitForTimeout(1100);
  await page.evaluate(()=>clockFixture.clock(1.1,12));
  await expect(strip.locator('span').first()).toHaveText(/^0:01/);
  for(let i=0;i<4;i++)await speed.click();
  await expect(speed).toHaveText('2×');
  await strip.getByRole('button',{name:'暂停朗读'}).click();
  const elapsed=await strip.locator('span').first().textContent();
  await page.waitForTimeout(1080);
  await page.evaluate(()=>clockFixture.clock(1.3,12));
  expect((await strip.locator('span').first().textContent()).split(' ')[0]).toBe(elapsed.split(' ')[0]);
  await strip.getByRole('button',{name:'继续朗读'}).click();
  await strip.getByRole('slider').evaluate(el=>{
    el.value='100';el.dispatchEvent(new Event('input'));el.dispatchEvent(new Event('change'));
  });
  const {rates,calls}=await page.evaluate(()=>({rates:clockFixture.rates,calls:clockFixture.calls}));
  expect(rates).toEqual([1]);
  expect(calls.filter(c=>c[0]==='speed').map(c=>c[1])).toEqual([1.25,1.5,1.75,2]);
  expect(calls.map(c=>c[0])).toEqual(['speed','speed','speed','speed','pause','resume','pause','seek','resume']);
  expect(calls.find(c=>c[0]==='seek')[1]).toBeGreaterThan(0);
  await page.evaluate(()=>clockFixture.finish('end'));
  await expect.poll(()=>page.evaluate(()=>clockFixture.phrases)).toEqual([
    '实际结果保留正文颜色。',Array(10).fill('继续阅读正文。').join(' '),
  ]);
  expect(await page.evaluate(()=>clockFixture.rates)).toEqual([1,2]);
  await strip.getByRole('button',{name:'停止朗读'}).click();
  expect(await page.evaluate(()=>clockFixture.calls.at(-1))).toEqual(['cancel']);
  await page.evaluate(()=>clockFixture.clock(10,12));
  await expect(strip).toHaveCount(0);
});

test('only reading intent primes the model and never synthesizes an idle history',async({page})=>{
  await openAgent(page,'claude',{completed:true});
  await page.evaluate(()=>{
    const {view,messages}=agentFixture;
    window.openings=[];
    window.BridgeDeviceReading={prime(...args){ openings.push(args); }, play(){ openings.push('played'); }};
    const voice='pack:user:'+'a'.repeat(32);
    window.BridgeReaderVoices={...window.BridgeReaderVoices,resolve:()=>voice};
    const rows=messages.map(row=>row.id==='answer'?{...row,text:'这是一段测试。后面还有很多内容。',version:'new',turnStatus:'completed'}:row);
    view.renderMessages(rows);
    view.state.status='idle';
    BridgeReadAloud.reset();
    view.observeReplies(rows);
    view.observeReplies(rows);
  });
  await page.waitForTimeout(550);
  expect(await page.evaluate(()=>openings)).toEqual([]);
  await page.evaluate(()=>{
    const {view,messages}=agentFixture;
    const auto=document.getElementById('auto-read-replies');
    auto.checked=true;
    auto.dispatchEvent(new Event('change'));
    view.state.status='active';
    view.state.connected=true;
    view.observeReplies(messages);
    view.observeReplies(messages);
  });
  await expect.poll(()=>page.evaluate(()=>openings)).toEqual([['pack:user:'+'a'.repeat(32)]]);
  await page.evaluate(()=>{
    const {view,messages}=agentFixture;
    BridgeReadAloud.reset();
    view.state.connected=false;
    view.observeReplies(messages);
  });
  expect(await page.evaluate(()=>openings.length)).toBe(1);
});

test('automatic reading ignores history, repeated snapshots and reconnects',async({page})=>{
  await openAgent(page,'claude',{completed:true});
  await installLocalReader(page);
  const count=()=>page.evaluate(()=>readerEvents.spoken.length);
  await page.evaluate(()=>{
    const {view,messages}=agentFixture;
    document.getElementById('auto-read-replies').click();
    window.deliverReply=(sid,running=false,phase)=>{
      const last={key:sid,id:sid,role:'assistant',phase,text:sid+'。',turnId:sid,turnStatus:running?'inProgress':'completed'};
      view.state.status=running?'active':'idle';
      view.observeReplies([...messages,{role:'user',key:'question'+sid,turnId:sid},last]);
    };
    view.observeReplies(messages);
    view.observeReplies(messages);
  });
  expect(await count()).toBe(0);
  await page.evaluate(()=>{deliverReply('进度',true,'commentary');deliverReply('进度',false,'commentary');});
  expect(await count()).toBe(0);
  await page.evaluate(()=>{deliverReply('新增',true);deliverReply('新增');});
  await expect.poll(count).toBe(1);
  await page.evaluate(()=>{readerEvents.ends[0]('end');deliverReply('新增');});
  expect(await count()).toBe(1);
  await page.evaluate(()=>{
    window.BridgeReadAloud.reset();
    deliverReply('重连');
    deliverReply('重连');
  });
  expect(await count()).toBe(1);
  await page.evaluate(()=>deliverReply('下一轮'));
  await expect.poll(count).toBe(2);
  await page.evaluate(()=>document.getElementById('auto-read-replies').click());
  await expect(page.locator('.reading-strip')).toHaveCount(0);
});

test('browser reader never selects a remote voice or speaks activity text',async({page})=>{
  await openAgent(page,'antigravity',{completed:true});
  await page.evaluate(()=>{
    window.speechLog=[];
    Object.defineProperty(window,'SpeechSynthesisUtterance',{value:class{constructor(text){this.text=text;}}});
    Object.defineProperty(window,'speechSynthesis',{value:{
      getVoices:()=>[{default:true,localService:false,lang:'zh-CN'},{localService:true,lang:'zh-CN'}],
      speak:part=>{speechLog.push([part.text,part.voice.localService]);},cancel:()=>{},
    }});
  });
  await page.locator('[data-agent-fixture] .message-speak').click();
  await expect.poll(()=>page.evaluate(()=>speechLog)).toEqual([['实际结果保留正文颜色。',true]]);
  await page.evaluate(()=>window.dispatchEvent(new Event('pagehide')));
  await expect(page.locator('.reading-strip')).toHaveCount(0);
});

test('reader controls and transient failures use the chosen interface language',async({page})=>{
  await openAgent(page,'claude',{completed:true});
  await page.evaluate(()=>BridgeI18n.setLanguage('en'));
  await installLocalReader(page);
  const chat=page.locator('[data-agent-fixture]');
  await chat.locator('.message-speak').click();
  const strip=chat.locator('.reading-strip');
  await expect(strip.getByRole('slider')).toHaveAttribute('aria-label','Reading progress');
  await expect(strip.getByRole('button',{name:'Pause reading'})).toBeVisible();
  await page.evaluate(()=>readerEvents.ends.at(-1)('error'));
  await expect(page.getByText('Playback failed. Tap the speaker to try again.',{exact:true})).toBeVisible();
  await expect(strip).toHaveCount(0);
  await chat.locator('.message-speak').click();
  await page.evaluate(()=>readerEvents.ends.at(-1)('noVoice'));
  await expect(page.getByText('No local system voice is available',{exact:true})).toBeVisible();
  await expect(strip).toHaveCount(0);
});
