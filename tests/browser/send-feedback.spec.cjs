'use strict';
const {test,expect}=require('@playwright/test');

test.beforeEach(async({context,request,baseURL})=>{
 await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
 expect(await(await request.get('/__fixture_health')).json()).toEqual({fixture:'cmb-browser-regression'});
});
test('Codex progress follows current compaction through a delayed answer and resets on disconnect',async({page})=>{
 await page.goto('/?case=success');
 await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden===true);
 await page.evaluate(()=>BridgeFeatures.load('chat'));
 await page.evaluate(()=>{
  api=async()=>({models:[],skills:[]});$('login').hidden=true;$('app').hidden=false;
  currentId=crypto.randomUUID();currentHost='local';workbench.open(currentId,currentHost);
  attachments.open(chatKey());$('chat').hidden=false;$('welcome').hidden=true;$('app').classList.add('chat-open');
  window.showProgress=patch=>renderState({id:currentId,title:'Compact',requests:[],submissions:[],status:'active',
    connected:true,access:{source:'desktop',canSend:true,canApprove:true},...patch});
  window.asks=[{id:'ask',method:'bridge/requestUserInputAsync',supported:true,
    params:{questions:[{id:'q',question:'Which option?',options:[]}]}}];
  showProgress({contextCompacting:true,requests:asks});
  window.replyCount=0;
  api=url=>url.includes('/respond')?new Promise(done=>{replyCount++;window.finishReply=done;}):Promise.resolve({});
 });
 const progress=page.locator('#working');
 await expect(progress).toContainText('正在压缩上下文',{timeout:1000});
 const card=page.locator('[data-request=ask]');
 await expect(card).toBeVisible();
 await card.locator('textarea').fill('yes');
 await card.locator('.primary').click();
 await expect(card.locator('.primary')).toHaveText('正在发送…');
 await page.evaluate(()=>{showProgress({requests:asks});finishReply({status:'accepted'});});
 await expect(progress).toContainText('等待你的确认');
 await expect(card.locator('.primary')).toHaveText('已发送');
 await page.evaluate(()=>showProgress({contextCompacting:true}));
 await expect(card).toHaveCount(0);
 await expect(progress).toContainText('正在压缩上下文');
 expect(await page.evaluate(()=>replyCount)).toBe(1);
 await page.evaluate(()=>showProgress({}));
 await expect(progress).toContainText('正在工作…');
 await page.evaluate(()=>showProgress({contextCompacting:true,connected:false}));
 await expect(progress).not.toContainText('正在压缩上下文');
 await page.evaluate(()=>showProgress({status:'idle'}));
 await expect(progress).toBeHidden();
});

test('cloud recovery unlocks attachments only after fresh session authority arrives',async({page})=>{
 await page.goto('/?case=success');
 // CSS visibility can settle before the deferred shell has initialized its globals.
 await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden===true);
 await page.evaluate(()=>BridgeFeatures.load('chat'));
 await page.evaluate(()=>{
  api=async()=>({models:[],skills:[]});$('login').hidden=true;$('app').hidden=false;
  currentId=crypto.randomUUID();currentHost='local';workbench.open(currentId,currentHost);
  attachments.open(chatKey());$('chat').hidden=false;$('welcome').hidden=true;$('app').classList.add('chat-open');
  window.recoveredView={id:currentId,title:'Cloud recovery',requests:[],submissions:[],status:'idle',connected:true,loadingHistory:false,access:{source:'desktop',canSend:true,canSelectSkills:true}};
  renderState({...recoveredView,connected:false,access:{source:'history',readOnly:true}});
  // Offline exit precedes the authoritative session refresh.
  attachments.setLocked(true);
  renderState(recoveredView);
 });
 expect(await page.evaluate(()=>attachments.locked)).toBe(false);
 await page.locator('#attach-button').click();
 await expect(page.locator('.attachment-menu[open]')).toBeVisible();
 await expect(page.locator('.attachment-menu[open] button').first()).toBeEnabled();
 await page.evaluate(()=>{document.querySelector('.attachment-menu').close();renderState({...recoveredView,connected:false,access:{source:'history',readOnly:true}});});
 await expect(page.locator('#attach-button')).toBeDisabled();
 expect(await page.evaluate(()=>attachments.locked)).toBe(true);
});
test('DSH opens its original session automatically and chat notices dismiss without changing authority',async({page},info)=>{
 await page.goto('/?case=success');await expect(page.locator('#bootstrap-status')).toBeHidden();
 await page.waitForFunction(()=>typeof DesktopSessionsView==='function');
 await page.evaluate(async()=>{
  const root=document.createElement('div');root.id='dsh-auto';root.className='app';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:10';document.body.append(root);
  const test=window.dshAuto={writes:[],connected:false,notice:'原会话提示'};
  const detail=()=>({session:{id:'cold',title:'DSH原生会话',status:'idle',connectionState:test.connected?'ready':'detached',controlScope:'session'},
   capabilities:{resume:!test.connected,send:test.connected},notice:test.notice,messages:[{id:'old',role:'assistant',text:'原有聊天内容'}]});
  const view=test.view=new DesktopSessionsView({root,select:document.createElement('select'),notify(){},onSelect(){},csrf:()=>'',onUnauthorized(){},request:async(url,body)=>{
   if(body){test.writes.push({url,body});test.connected=true;return {status:'ready'};}
   if(url.includes('/detail'))return detail();if(url.includes('/workspace'))return {entries:[],total:0,project:'/fixture'};
   return {sessions:[detail().session],connected:true};
  }});
  view.setClientStates([{id:'deepseek',enabled:true,connected:true,historyAvailable:true}]);await view.choose('deepseek');test.listWrites=test.writes.length;await view.open('cold');clearTimeout(view.timer);
 });
 expect(await page.evaluate(()=>dshAuto.listWrites)).toBe(0);expect(await page.evaluate(()=>dshAuto.writes.map(row=>row.url))).toEqual(['/api/desktop-sessions/deepseek/resume']);
 const root=page.locator('#dsh-auto'),notice=root.locator('.notice');await expect(root.locator('.message-body')).toContainText('原有聊天内容');
 await expect(notice).toBeVisible();await notice.getByRole('button',{name:'关闭提示',exact:true}).click();await expect(notice).toBeHidden();
 await page.evaluate(async()=>{await dshAuto.view.refresh();clearTimeout(dshAuto.view.timer);});await expect(notice).toBeHidden();
 expect(await page.evaluate(()=>dshAuto.writes.length)).toBe(1);expect(await page.evaluate(()=>dshAuto.view.canMutate())).toBe(true);
 await page.evaluate(()=>{dshAuto.view.detailNotice='原会话连接已变化';dshAuto.view.renderNotice();});await expect(notice).toBeVisible();
 const image=info.outputPath('dsh-notice.png');await page.screenshot({path:image});await info.attach('dsh-notice',{path:image,contentType:'image/png'});
 await notice.getByRole('button',{name:'关闭提示',exact:true}).click();await expect(notice).toBeHidden();
 await page.evaluate(()=>{dshAuto.view.sid='other';dshAuto.view.renderNotice();});await expect(notice).toBeVisible();
});
test('merged controls send queue and steer through the real submit handler and stop without clearing a draft', async ({
  page,
}) => {
  await page.goto('/?case=success');
  await expect(page.locator('#bootstrap-status')).toBeHidden();
  await page.waitForFunction(() => typeof DesktopSessionsView === 'function');
  await page.evaluate(async () => {
    const root = document.createElement('div');
    root.id = 'merged-live';
    root.className = 'app';
    root.style.cssText = 'position:fixed;inset:0;background:var(--page);z-index:10';
    document.body.append(root);
    const fixture = (window.mergedLive = { writes: [], status: 'active' });
    const detail = () => ({
      connected: true,
      session: {
        id: 'merged-test',
        title: '合并按钮验证',
        backend: 'code',
        status: fixture.status,
        capabilities: {
          send: true,
          queue: true,
          steer: true,
          stop: true,
          attachments: true,
          projectReferences: true,
        },
      },
      messages: [],
    });
    const view = (fixture.view = new DesktopSessionsView({
      root,
      select: document.createElement('select'),
      notify() {},
      onSelect() {},
      csrf: () => '',
      onUnauthorized() {},
      request: async (url, body) => {
        if (body) {
          fixture.writes.push({ url, body });
          if (url.includes('/stop')) fixture.status = 'idle';
          return { status: url.includes('/send') && body.mode === 'queue' ? 'queued' : 'accepted' };
        }
        if (url.includes('/detail')) return detail();
        if (url.includes('/workspace')) return { entries: [], total: 0, project: '/fixture' };
        return { sessions: [detail().session] };
      },
    }));
    await view.choose('claude');
    await view.open('merged-test');
    clearTimeout(view.timer);
  });
  const root = page.locator('#merged-live .ds-composer'),
    input = root.locator('textarea'),
    send = root.locator('button[type=submit]'),
    caret = root.locator('.composer-submit-caret'),
    menu = page.locator('.composer-submit-menu[open]');
  await expect(root.locator('.composer-submit-stop')).toBeVisible();
  await expect(caret).toBeHidden();
  await input.fill('完成后执行');
  await expect(send).toContainText('排队');
  await send.click();
  await expect.poll(() => page.evaluate(() => mergedLive.writes.length)).toBe(1);
  expect(await page.evaluate(() => mergedLive.writes[0].body.mode)).toBe('queue');
  await expect(input).toHaveValue('');
  await input.fill('补充当前任务');
  await caret.click();
  await menu.locator('[data-send-mode=steer]').click();
  expect(await page.evaluate(() => mergedLive.writes.length)).toBe(1);
  await send.click();
  await expect.poll(() => page.evaluate(() => mergedLive.writes.length)).toBe(2);
  expect(await page.evaluate(() => mergedLive.writes[1].body.mode)).toBe('steer');
  await expect(input).toHaveValue('');
  await input.fill('停止后继续保留');
  await caret.click();
  await menu.locator('.composer-submit-menu-stop').click();
  await expect.poll(() => page.evaluate(() => mergedLive.writes.length)).toBe(3);
  expect(await page.evaluate(() => mergedLive.writes[2].url)).toContain('/stop');
  await expect(input).toHaveValue('停止后继续保留');
  await expect(caret).toBeHidden();
  await expect(send).toContainText('发送');
  await send.click();
  await expect.poll(() => page.evaluate(() => mergedLive.writes.length)).toBe(4);
  expect(await page.evaluate(() => mergedLive.writes[3].body.mode)).toBe('send');
  expect(await page.evaluate(() => mergedLive.view.toolbar.preferences.value.followUpMode)).toBe(
    'steer',
  );
  await page.evaluate(() => {
    const v = mergedLive.view;
    mergedLive.status = 'active';
    v.state.status = 'active';
    v.input.value = '';
    v.attachments.rows = [
      { id: 'reference-test', reference: { path: 'README.md' }, name: 'README.md' },
    ];
    v.updateComposer();
  });
  await expect(caret).toBeVisible();
  await expect(root.locator('.composer-submit-stop')).toBeHidden();
  await page.evaluate(() => {
    const v = mergedLive.view;
    v.attachments.rows = [];
    v.quotes.quotes = [{ text: '只有引用', source: 'assistant' }];
    v.quotes.render();
    v.updateComposer();
  });
  await expect(caret).toBeVisible();
  await page.evaluate(() => {
    const v = mergedLive.view;
    v.quotes.quotes = [];
    v.quotes.render();
    v.updateComposer();
  });
  await expect(caret).toBeHidden();
  await expect(root.locator('.composer-submit-stop')).toBeVisible();
  await page.evaluate(() => {
    const v = mergedLive.view;
    v.input.value = '操作期间保留的草稿';
    v.busy = true;
    v.updateComposer();
  });
  await expect(send).toBeDisabled();
  await expect(send).not.toContainText('正在发送');
  await expect(caret).toBeDisabled();
  await page.evaluate(() => {
    const v = mergedLive.view;
    v.busy = false;
    v.state.capabilities.sendModes = { send: false, queue: false, steer: true };
    v.toolbar.preferences.update({ followUpMode: 'queue' });
    v.updateComposer();
  });
  await expect(send).toContainText('引导');
  expect(await page.evaluate(() => mergedLive.view.mode.value)).toBe('steer');
  expect(await page.evaluate(() => mergedLive.view.toolbar.preferences.value.followUpMode)).toBe('queue');
  await expect(send).toBeEnabled();
  await caret.click();
  await expect(menu.locator('[data-send-mode=queue]')).toBeDisabled();
  await expect(menu.locator('[data-send-mode=steer]')).toBeEnabled();
  expect(
    await page.evaluate(
      () => mergedLive.view.mode.options[0].disabled && mergedLive.view.mode.options[1].disabled,
    ),
  ).toBe(true);
  await page.keyboard.press('Escape');
  await page.evaluate(() => {
    const v = mergedLive.view;
    v.state.status = 'idle';
    v.updateComposer();
    v.form.requestSubmit();
  });
  await expect(send).toHaveText('发送');
  await expect(send).toBeDisabled();
  expect(await page.evaluate(() => mergedLive.writes.length)).toBe(4);
  await expect(input).toHaveValue('操作期间保留的草稿');
  await page.evaluate(() => {
    const v = mergedLive.view;
    v.state.status = 'active';
    v.state.capabilities.sendModes = { send: true, queue: true, steer: true };
    v.updateComposer();
  });
  await expect(send).toHaveText('排队');
  expect(await page.evaluate(() => mergedLive.view.mode.value)).toBe('queue');
  await page.evaluate(() => {
    const v=mergedLive.view;
    v.input.value='';v.state.status='idle';v.state.capabilities.stop=true;v.freshDetail=false;
    v.pendingWrites.add({scope:v.writeScope(),action:'send'});v.busy=true;v.stopping=false;v.updateComposer();
  });
  await expect(root.locator('.composer-submit-stop')).toBeVisible({timeout:3000});
  await expect(root.locator('.composer-submit-stop')).toBeEnabled({timeout:3000});
  await page.evaluate(()=>{
    const v=mergedLive.view;v.pendingWrites.clear();v.busy=false;v.freshDetail=true;v.state.status='active';v.stopping=true;v.updateComposer();
  });
  await expect(root.locator('.composer-submit-stop')).toBeDisabled();

});
for(const [provider,backend] of [['claude','code'],['claude','cowork'],['deepseek','desktop'],['antigravity','app'],['zcode','desktop']])test(`${provider} ${backend} has immediate, scoped send feedback`,async({page},testInfo)=>{
 await page.goto('/?case=success');await expect(page.locator('#bootstrap-status')).toBeHidden();await page.waitForFunction(()=>typeof DesktopSessionsView==='function');
 await page.evaluate(async({provider,backend})=>{
  await BridgeFeatures.load('chat');document.getElementById('login').hidden=true;
  const root=document.createElement('div');root.className='app';root.id='send-feedback-root';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:10';document.body.append(root);
  const select=document.createElement('select');['codex','claude','deepseek','antigravity','zcode'].forEach(id=>select.add(new Option(id,id)));
  const fixture=window.sendFeedbackFixture={writes:[],notices:[],finish:null};
  const detail={session:{id:'feedback-test',title:'发送交互验证',backend,status:'idle',cwd:provider==='zcode'?'/fixture':'',capabilities:{send:true,attachments:true,projectReferences:true,stop:true,hostReferences:provider==='antigravity',referenceDelivery:provider==='zcode'?'attachment':undefined}},messages:[{id:'reply',role:'assistant',text:'可以发送一条测试消息。'}],connected:true};
  const view=fixture.view=new DesktopSessionsView({root,select,notify:text=>fixture.notices.push(text),onSelect(){},csrf:()=>'',onUnauthorized(){},request:async(url,body)=>{
   if(body){fixture.writes.push(body);return new Promise(resolve=>fixture.finish=resolve);}
   if(url.includes('/detail'))return detail;if(url.includes('/workspace'))return {entries:[],total:0,project:'/fixture'};
   return {sessions:[detail.session]};
  }});
  await view.choose(provider);await view.open('feedback-test');clearTimeout(view.timer);
 },{provider,backend});
 const composer=page.locator('#send-feedback-root .ds-composer'),input=composer.locator('textarea'),send=composer.locator('button[type=submit]'),feedback=composer.locator('.ds-send-feedback');
 await input.fill('请检查这条消息的发送状态，暂不执行任何任务。');
 await expect(send).toBeEnabled();
 const geometry=()=>composer.evaluate(form=>[form,form.querySelector('textarea'),form.querySelector('[type=submit]'),document.querySelector('#send-feedback-root .ds-messages')].map(node=>{
  const {height,top,width}=node.getBoundingClientRect();return [height,top,width].map(Math.round);
 }));
 await page.evaluate(()=>document.fonts.ready);
 // Measure after the typed draft has wrapped, before the submit can resize anything.
 await page.waitForFunction(()=>!sendFeedbackFixture.view.toolbar.inputResizeFrame);
 const beforeSend=await geometry();
 await send.click();
 await expect(feedback).toHaveCount(0);await expect(send).toHaveAttribute('aria-busy','true');
 await expect(send).toHaveAccessibleName('正在发送…');await expect(send).toBeDisabled();
 expect(await geometry()).toEqual(beforeSend);
 expect(await page.evaluate(()=>sendFeedbackFixture.notices)).toEqual([]);
 for(const theme of ['light','dark']){
  await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);
  await expect(send).toBeInViewport();
  await page.screenshot({path:testInfo.outputPath(provider+'-'+backend+'-'+theme+'-sending.png')});
 }
 await input.fill('下一条草稿');
 await page.evaluate(()=>sendFeedbackFixture.finish({status:'accepted'}));
 await expect(send).toHaveAttribute('aria-busy','false');await expect(input).toHaveValue('下一条草稿');
 expect(await page.evaluate(()=>sendFeedbackFixture.notices)).toEqual([]);
 await send.click();await expect(send).toHaveAttribute('aria-busy','true');
 await page.evaluate(()=>sendFeedbackFixture.finish({status:'unknown',message:'发送结果待核对'}));
 await expect(send).toHaveAttribute('aria-busy','false');await expect(input).toHaveValue('下一条草稿');
 await expect(composer.locator('.error')).toBeVisible();
 await expect(composer.locator('.error')).toHaveText('发送结果待核对');
 expect(await page.evaluate(()=>sendFeedbackFixture.writes.length)).toBe(2);
 expect(await page.evaluate(()=>sendFeedbackFixture.notices)).toEqual([]);
 // A successful submission is distinct from ongoing native work. The indicator
 // remains in the real chat timeline and never reuses the send acknowledgement.
 await page.evaluate(()=>{const v=sendFeedbackFixture.view;v.applyDetail({connected:true,session:{...v.state,status:'active',requests:[]},messages:v.historyMessages});});
 const progress=page.locator('#send-feedback-root .ds-messages .working');
 await expect(progress).toBeVisible();await expect(progress).toContainText('正在工作…');
 expect(await progress.evaluate(node=>node.scrollWidth<=node.clientWidth+1)).toBe(true);
 await page.screenshot({path:testInfo.outputPath(`${provider}-${backend}-native-working.png`)});
 await page.evaluate(()=>sendFeedbackFixture.view.staleDetail());
 await expect(progress).toContainText('运行状态暂不可用');
 await page.evaluate(()=>{const v=sendFeedbackFixture.view;v.applyDetail({connected:true,session:{...v.state,status:'idle',requests:[]},messages:v.historyMessages});});
 await expect(progress).toBeHidden();
 const imageId='a'.repeat(64),png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a8XcAAAAASUVORK5CYII=','base64');
 await page.route('**/api/desktop-sessions/*/images/*',route=>route.fulfill({status:200,contentType:'image/png',body:png}));
 await page.evaluate(imageId=>{const v=sendFeedbackFixture.view;v.applyDetail({connected:true,session:v.state,messages:[{id:'history-image',role:'user',text:'',attachments:[{type:'image',name:'photo.png',desktopId:imageId}]}]});},imageId);
 const image=page.locator('#send-feedback-root .attachment-image');await expect(image).toBeVisible();
 await expect.poll(()=>image.evaluate(node=>node.naturalWidth)).toBe(1);
 await image.click();await expect(page.locator('#image-preview-dialog')).toBeVisible();
 await page.screenshot({path:testInfo.outputPath(`${provider}-${backend}-history-image.png`)});
 await page.keyboard.press('Escape');await expect(page.locator('#image-preview-dialog')).toBeHidden();
 await page.evaluate(()=>{const v=sendFeedbackFixture.view;document.documentElement.dataset.showProcess='true';v.applyDetail({connected:true,session:v.state,messages:[{id:'context',role:'activity',kind:'context',title:'上下文',text:'项目说明与自动注入内容'}]});});
 const context=page.locator('#send-feedback-root .activity');await expect(context.locator('pre')).toBeHidden();
 await expect(context.locator('summary')).toBeVisible();await context.locator('summary').click();await expect(context.locator('pre')).toBeVisible();
 await page.screenshot({path:testInfo.outputPath(`${provider}-${backend}-context-expanded.png`)});
 if(provider==='antigravity'||provider==='zcode'){
  await page.evaluate(()=>{
   const v=sendFeedbackFixture.view;
   if(v.provider==='antigravity'&&v.state.cwd)throw Error('fixture must have no project');
   v.workbench.request=async url=>{
    if(new URL(url,location.href).searchParams.get('scope')!=='host')throw Error('expected explicit host scope');
    const file={name:'report.md',path:'/host/report.md',absolutePath:'/host/report.md',projectPath:null,size:42,kind:'file'};
    return url.includes('/info?')?file:{path:'/host',entries:[file],parentPath:'/',nextOffset:null};
   };
  });
  await composer.locator('.attach-button').click();
  await page.getByRole('button',{name:'引用宿主机文件',exact:true}).click();
  const item=page.locator('.host-file-picker .wb-file').filter({hasText:'report.md'});
  await item.click();
  if(provider==='zcode'){
    const prompt=page.locator('.reference-confirm');
    await expect(prompt).toContainText('/host/report.md');
    await expect(prompt).toContainText('文件的完整内容');
    await page.screenshot({path:testInfo.outputPath('outside-file.png')});
    await prompt.getByRole('button',{name:'取消'}).click();
    expect(await page.evaluate(()=>sendFeedbackFixture.view.attachments.references())).toEqual([]);
    await expect(page.locator('.host-file-picker').getByRole('button',{name:'引用此文件夹'})).toHaveCount(0);
    await item.click();
    await prompt.getByRole('button',{name:'加入草稿'}).click();
    await expect(composer.locator('.attachment-chip')).toContainText('发送文件内容');
  }
  await expect(input).toHaveValue('下一条草稿');
  expect(await page.evaluate(()=>sendFeedbackFixture.view.attachments.references())).toEqual([
   {scope:'host',path:'/host/report.md',absolutePath:'/host/report.md',...(provider==='zcode'?{asAttachment:true}:{})}]);
 }
 await page.evaluate(()=>{const v=sendFeedbackFixture.view;v.workbench.request=async()=>({name:'photo.png',path:'images/photo.png',absolutePath:'/fixture/images/photo.png',size:4,kind:'file'});BridgeFileActions.menu(v.workbench,v.workbench.current,{name:'photo.png',path:'images/photo.png',kind:'file'});});
 await page.getByRole('button',{name:'引用到消息',exact:true}).click();await expect(input).toBeVisible();await expect(input).toHaveValue('下一条草稿');await expect(page.locator('#send-feedback-root .attachment-chip').filter({hasText:'photo.png'})).toBeVisible();
 expect(await page.evaluate(()=>sendFeedbackFixture.writes.length)).toBe(2);
 await page.screenshot({path:testInfo.outputPath(`${provider}-${backend}-project-reference.png`)});
 if(provider==='claude'&&backend==='code'){
  await page.evaluate(()=>{
   window.BridgeUploadSource=()=>true;
   const v=sendFeedbackFixture.view;v.state.cwd='/fixture';v.updateComposer();
   v.workbench.request=async()=>({project:'/fixture',entries:Array.from({length:60},(_,i)=>({name:`file-${i}.txt`,path:`file-${i}.txt`,kind:'file',size:10})),nextOffset:null});
  });
  await composer.locator('.attach-button').click();
  await expect(page.locator('.attachment-menu button')).toHaveCount(4);
  await expect(page.locator('.attachment-menu').getByRole('button',{name:'Skill',exact:true})).toBeDisabled();
  await expect(page.getByRole('button',{name:'拍照或录像',exact:true})).toHaveCount(0);
  // Opening the sheet by touch/pointer must not paint a keyboard focus ring
  // on Photos; keyboard navigation still reaches every action.
  expect(await page.locator('.attachment-menu').evaluate(node=>document.activeElement===node)).toBe(true);
  await page.keyboard.press(process.platform==='darwin'&&testInfo.project.name.startsWith('webkit')?'Alt+Tab':'Tab');
  await expect(page.getByRole('button',{name:'照片图库',exact:true})).toBeFocused();
  await page.keyboard.press('Escape');
  await composer.locator('.attach-button').click();
  await page.screenshot({path:testInfo.outputPath('attachment-menu-chat.png')});
  await page.getByRole('button',{name:'引用宿主机文件',exact:true}).click();
  const picker=page.locator('.host-file-picker'),list=picker.locator('.wb-file-list'),search=picker.getByRole('searchbox');
  await expect(list.locator('.wb-file')).toHaveCount(60);
  const before=await search.boundingBox();
  await list.locator('.wb-file').first().hover();await page.mouse.wheel(0,450);
  await expect.poll(()=>list.evaluate(node=>node.scrollTop)).toBeGreaterThan(100);
  expect((await search.boundingBox()).y).toBe(before.y);
  expect(await picker.evaluate(node=>node.scrollTop)).toBe(0);
  await page.screenshot({path:testInfo.outputPath('host-file-picker-scrolled-chat.png')});
  await page.keyboard.press('Escape');
 }
 await page.evaluate(()=>sendFeedbackFixture.view.clear());
});
