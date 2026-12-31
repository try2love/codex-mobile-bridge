'use strict';
const {test,expect}=require('@playwright/test');

async function messageGeometry(page,key){
  return page.locator('[data-key="'+key+'"]').evaluate(n=>{
    const rect=x=>{const r=x.getBoundingClientRect();return {left:r.left,right:r.right,width:r.width};};
    const body=n.querySelector('.message-body'),actions=n.querySelector('.message-actions');
    const visible=[...actions.children].filter(x=>x.getBoundingClientRect().width&&getComputedStyle(x).display!=='none');
    return {row:rect(n),body:rect(body),actions:visible.map(rect),overflow:n.scrollWidth-n.clientWidth};
  });
}

async function chat(page){
  await page.evaluate(async()=>{
    await BridgeFeatures.load('chat');
    document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');
    workbench.open('layout-fixture','local',{cwd:'/fixture'});
    const container=document.getElementById('messages');container.replaceChildren();
    const rows=[{key:'user',role:'user',version:'1',text:'请检查会话界面的布局，保留配置和草稿。',timestamp:new Date().toISOString(),turnId:'one',editable:true},
      {key:'answer',role:'assistant',version:'1',text:'正文与操作区分别排列。\n\n'+Array(12).fill('可以展开过程，也可以继续阅读回复。').join('\n\n'),timestamp:new Date().toISOString(),turnId:'one',forkable:true}];
    window.customActions=[];
    window.customTimeline=new ChatTimeline({container,viewport:document.getElementById('timeline'),renderText:renderMarkdown,request:async()=>({}),url:()=>'/fixture',canEdit:()=>true,onAction:action=>customActions.push(action)});
    customTimeline.meta={latestUserTurnId:'one',status:'idle'};
    for(const row of rows){customTimeline.rows.set(row.key,{row});const node=customTimeline.renderRow(row,false);node.dataset.key=row.key;customTimeline.nodes.set(row.key,{node});container.append(node);}
    customTimeline.refreshActions();document.getElementById('message').value='保留未发送草稿';
  });
}
test.beforeEach(async({page,context,baseURL})=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);await chat(page);
});

test('attachment gallery groups without duplicate captions, defers hidden images and preserves zoom',async({page},info)=>{
  const id='12345678-1234-4234-9234-123456789012';
  const paths=Array.from({length:5},(_,i)=>'/api/sessions/'+id+'/uploads/'+id.slice(0,-1)+i+'/preview');
  const reads=[];
  await page.route(url=>paths.includes(url.pathname),route=>{
    reads.push(new URL(route.request().url()).pathname);
    return route.fulfill({contentType:'image/svg+xml',body:'<svg xmlns="http://www.w3.org/2000/svg" width="360" height="900"><rect width="360" height="900" fill="#8eabc6"/></svg>'});
  });
  await page.evaluate(paths=>{
    const row=document.querySelector('[data-key=user]');
    row.querySelector('.message-body').textContent='图片';
    window.renderGroup=(count,files=[])=>renderChatAttachments(row,[...paths.slice(0,count).map((path,i)=>({type:'image',name:i+'.png',path})),
      ...files],{url:item=>({preview:item.path,original:item.path+'?variant=original'})});
    renderGroup(2,[{type:'file',name:'notes.txt'}]);
  },paths);
  const row=page.locator('[data-key=user]'),gallery=row.locator('.attachment-gallery');
  const pictures=gallery.locator('.attachment-image');
  await gallery.scrollIntoViewIfNeeded();
  await expect(pictures).toHaveCount(2);
  await expect.poll(()=>pictures.evaluateAll(images=>images.every(i=>i.naturalWidth===360))).toBe(true);
  const [first,second]=await pictures.evaluateAll(images=>images.map(i=>i.getBoundingClientRect()));
  expect(first.y).toBe(second.y);expect(first.width).toBeGreaterThan(100);expect(first.height).toBeLessThan(250);
  await expect(row.locator('.timeline-attachments small')).toContainText('notes.txt');
  await expect(row.locator('.timeline-attachments')).not.toContainText('0.png');
  if(page.viewportSize().width<720)await page.setViewportSize({width:320,height:640});
  await page.evaluate(()=>renderGroup(5,[{type:'file',name:'report.pdf',path:'/report.pdf'}]));
  await expect(row.locator('.timeline-attachments small')).toContainText('report.pdf');
  await expect(pictures).toHaveCount(3);await expect(gallery.getByText('+2')).toBeVisible();
  expect((await pictures.first().boundingBox()).width).toBeGreaterThan(75);
  await expect(row.locator('.timeline-attachments')).not.toContainText('notes.txt');
  const {body,row:bounds,overflow}=await messageGeometry(page,'user');
  expect(overflow).toBeLessThanOrEqual(1);expect(body.width).toBeLessThan(100);expect(body.right).toBeCloseTo(bounds.right,0);
  expect(reads).not.toContain(paths[3]);expect(reads).not.toContain(paths[4]);
  await page.screenshot({path:info.outputPath('gallery.png')});
  await pictures.nth(2).click();const position=page.locator('#image-preview-position');
  await expect(position).toHaveText('3 / 5');
  const strip=page.locator('.image-preview-thumbs'),surface=page.locator('.image-preview-content');
  await expect(strip.locator('button')).toHaveCount(5);
  await expect(strip.locator('canvas')).toHaveCount(3);
  expect(reads).not.toContain(paths[3]);expect(reads).not.toContain(paths[4]);
  await page.screenshot({path:info.outputPath('viewer.png')});
  await surface.click();await expect(position).toBeHidden();await expect(strip).toBeHidden();
  await surface.click();await expect(strip).toBeVisible();await expect(position).toBeVisible();
  await surface.dblclick();await expect(page.locator('#image-preview-scale')).toHaveText('200%');
  await page.locator('#image-preview-scale').click();
  await expect(page.locator('#image-preview-scale')).toHaveText('100%');
  // A later body chunk repaints file links while the viewer still owns the gallery.
  await row.evaluate(node=>{
    const link=document.createElement('a');
    link.href='/fixture/report.pdf';link.dataset.chatFilePath='/report.pdf';link.textContent='report.pdf';
    node.querySelector('.message-body').append('\ncontinued reply ',link);
    node.__refreshAttachmentLinks();
  });
  await expect(row.locator('.timeline-attachments small')).toHaveCount(0);
  await page.keyboard.press('ArrowRight');await expect(position).toHaveText('4 / 5');
  await expect(page.locator('#image-preview-title')).toHaveText('3.png');
  await page.locator('#image-preview-zoom-in').click();
  const swipe=async()=>{
    const surface=page.locator('.image-preview-content'),bounds=await surface.boundingBox();
    await page.mouse.move(bounds.x+bounds.width*.8,bounds.y+100);
    await page.mouse.down();await page.mouse.move(bounds.x+bounds.width*.2,bounds.y+100,{steps:4});await page.mouse.up();
  };
  await swipe();await expect(position).toHaveText('4 / 5');
  await page.locator('#image-preview-fit').click();await swipe();await expect(position).toHaveText('5 / 5');
  await page.locator('#image-preview-previous').click();await expect(position).toHaveText('4 / 5');
  await strip.locator('button').first().click();await expect(position).toHaveText('1 / 5');
  await expect(strip.locator('button').first()).toHaveAttribute('aria-pressed','true');
  await page.locator('#image-preview-close').click();
  await page.evaluate(()=>renderGroup(1));await pictures.click();await expect(position).toBeHidden();
});

test('offline attachment gallery uses only local previews and retains missing-file actions',async({page})=>{
  const outbound=[];
  page.on('request',request=>{if(request.url().includes('/uploads/'))outbound.push(request.url());});
  await page.evaluate(()=>{
    const raster='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=';
    window.OfflineChatReader={enabled:true,raster:value=>value===raster?value:null,openAttachment:async(item,id,button)=>{
      if(item.offlineImage)return BridgeImageViewer.openOffline(button,{url:raster,name:item.name});
      throw Error('offline fixture');
    }};
    const row=document.querySelector('[data-key=user]');
    renderChatAttachments(row,[{type:'image',offlineImage:raster,name:'first.png'},{type:'image',offlineImage:raster,name:'second.png'},
      {type:'image',name:'third.png'}],{offlineTurnId:'test-turn',url:()=>{throw Error('unexpected network URL');}});
  });
  const row=page.locator('[data-key=user]');
  await expect(row.locator('.attachment-image')).toHaveCount(2);
  await row.getByRole('button',{name:'first.png'}).click();
  await page.locator('#image-preview-next').click();await expect(page.locator('#image-preview-title')).toHaveText('second.png');
  await page.locator('#image-preview-close').click();
  await row.getByText('third.png').click();await expect(row).toContainText('offline fixture');
  expect(outbound).toEqual([]);
});

test('a failed inline image recovers from a successful full preview and survives a link refresh',async({page})=>{
  const id='12345678-1234-4234-9234-123456789012',path='/api/sessions/'+id+'/uploads/'+id+'/preview';
  let requests=0;
  await page.route(url=>url.pathname===path,route=>!new URL(route.request().url()).searchParams.has('variant')?(requests++,route.abort()):route.fulfill({
    contentType:'image/png',body:Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=','base64')}));
  await page.evaluate(path=>{
    const node=document.querySelector('[data-key=user]');
    renderChatAttachments(node,[{type:'localImage',name:'example.png'}],{url:()=>({preview:path,original:path+'?variant=original'})});
  },path);
  const image=page.locator('[data-key=user] .attachment-image');
  await expect(image).toHaveAttribute('hidden','');
  expect(requests).toBeGreaterThan(0);
  expect(requests).toBeLessThanOrEqual(2);
  await page.getByRole('link',{name:'example.png',exact:true}).click();
  await expect.poll(()=>image.evaluate(img=>img.naturalWidth)).toBe(1);
  await page.evaluate(()=>{
    document.getElementById('image-preview-dialog').close();
    document.querySelector('[data-key=user]').__refreshAttachmentLinks();
  });
  await expect(image).toBeVisible();
  await expect.poll(()=>image.evaluate(img=>img.naturalWidth)).toBe(1);
});

test('completed turn expansion and nested process expansion are separate preferences',async({page},info)=>{
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.locator('.chat-customization');
  await dialog.getByRole('button',{name:'窄屏',exact:true}).click();
  const preview=dialog.locator('.chat-customization-preview'),outer=preview.locator('.chat-turn-completion'),inner=preview.locator('.chat-process-group:not(.is-prose) .chat-process-group-toggle');
  await expect(outer).toHaveAttribute('aria-expanded','false');await outer.click();
  await expect(inner).toBeVisible();await expect(inner).toHaveAttribute('aria-expanded','false');
  await inner.click();await expect(inner).toHaveAttribute('aria-expanded','true');
  await outer.click();await outer.click();await expect(inner).toHaveAttribute('aria-expanded','true');
  const preference=dialog.getByLabel('完成后展开思考与执行',{exact:true});await preference.check();
  await expect(inner).toHaveAttribute('aria-expanded','true');
  await inner.click();await expect(inner).toHaveAttribute('aria-expanded','false');
  await outer.click();await outer.click();await expect(inner).toHaveAttribute('aria-expanded','false');
  await dialog.getByRole('button',{name:'保存',exact:true}).click();await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>BridgeAppearance.get().chatLayouts.narrow.expandProcessGroups)).toBe(true);
  await page.evaluate(()=>BridgeChatCustomization.open());await dialog.getByRole('button',{name:'窄屏',exact:true}).click();
  await expect(preference).toBeChecked();
  await dialog.getByRole('button',{name:'恢复默认',exact:true}).click();await page.locator('.chat-customization-confirm').getByRole('button',{name:'恢复默认',exact:true}).click();
  await expect(preference).not.toBeChecked();
  await dialog.getByLabel('示例运行状态').selectOption('inProgress');await expect(inner).toHaveAttribute('aria-expanded','true');
  await page.screenshot({path:info.outputPath('customization-split.png'),animations:'disabled'});
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await page.getByRole('button',{name:'放弃修改',exact:true}).click();await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>BridgeAppearance.get().chatLayouts.narrow.expandProcessGroups)).toBe(true);
});

test('folding matrix previews each phase, keeps child choices and isolates layout defaults',async({page},info)=>{
  await page.evaluate(()=>BridgeChatCustomization.open());
  const dialog=page.locator('.chat-customization'),sample=dialog.locator('.chat-customization-preview');
  const matrix=dialog.locator('.chat-folding'),turn=sample.locator('.chat-turn-completion');
  const group=sample.locator('.chat-process-group:not(.is-prose) .chat-process-group-toggle');
  const step=sample.locator('[data-key=preview-command]'),thought=sample.locator('[data-key=preview-reasoning]');
  const state=dialog.getByLabel('示例运行状态'),details=matrix.getByLabel('运行中展开执行详情');
  const running=matrix.getByLabel('运行中展开用时'),completed=matrix.getByLabel('完成后展开用时');
  await dialog.getByRole('button',{name:'窄屏',exact:true}).click();
  await expect(running).toBeChecked();await expect(completed).not.toBeChecked();
  await details.selectOption('active');await expect(state).toHaveValue('inProgress');
  await expect(step).toHaveAttribute('open');await expect(thought).not.toHaveAttribute('open');
  await expect(turn).not.toHaveClass(/is-stuck/);
  await matrix.evaluate(n=>n.scrollIntoView({block:'start'}));
  await page.screenshot({animations:'disabled',path:info.outputPath('folding.png')});
  await details.selectOption('open');await expect(thought).toHaveAttribute('open');
  await matrix.getByLabel('运行中展开思考与执行').uncheck();
  await expect(group).toHaveAttribute('aria-expanded','false');
  await running.uncheck();await expect(turn).toHaveAttribute('aria-expanded','false');
  await expect(details).toHaveValue('open');await expect(details).toBeEnabled();
  await completed.check();await expect(state).toHaveValue('completed');
  await expect(turn).toHaveAttribute('aria-expanded','true');await expect(group).toHaveAttribute('aria-expanded','false');
  await matrix.getByLabel('完成后展开思考与执行').check();await expect(step).not.toHaveAttribute('open');
  await matrix.getByLabel('完成后展开执行详情').check();await expect(step).toHaveAttribute('open');
  await expect(step.locator('[data-part=output] pre')).toBeVisible();
  await state.selectOption('failed');await expect(sample.locator('.chat-turn-outcome')).toContainText('测试超时');
  await sample.locator('.chat-preview-timeline').evaluate(n=>n.scrollTop=0);await turn.click();
  await expect(turn).toHaveAttribute('aria-expanded','false');await expect(sample.locator('.chat-turn-outcome')).toBeVisible();
  await dialog.getByRole('button',{name:'宽屏',exact:true}).click();
  await expect(matrix.getByText('思考与执行')).toHaveCount(0);await expect(running).toBeChecked();await expect(completed).toBeChecked();
  await expect(details).toHaveValue('closed');await completed.uncheck();
  await expect(turn).toHaveAttribute('aria-expanded','false');
  await dialog.getByRole('button',{name:'保存',exact:true}).click();
  const saved=await page.evaluate(()=>BridgeAppearance.get().chatLayouts);
  expect(saved.narrow).toMatchObject({processDefault:'completed',runningGroupsOpen:false,expandProcessGroups:true,runningDetails:'open',completedDetailsOpen:true});
  expect(saved.wide).toMatchObject({processDefault:'running',runningDetails:'closed',completedDetailsOpen:false});
});

test('preview splitter preserves edits and sample reading, clamps and remembers each viewport',async({page},info)=>{
  const narrow=page.viewportSize().width<=720;
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.locator('.chat-customization'),handle=dialog.getByRole('separator',{name:'调整预览与设置区域'});
  const before=await page.evaluate(()=>localStorage.getItem('bridge-appearance'));
  await expect(handle).toHaveAttribute('aria-orientation',narrow?'horizontal':'vertical');
  await dialog.getByLabel('示例运行状态').selectOption('needsInput');
  const preview=dialog.locator('.chat-customization-preview'),output=preview.locator('[data-part=output]');
  await preview.locator('[data-key=preview-command]>summary').click();
  await output.locator('summary').click();await expect(output).not.toHaveAttribute('open');
  await preview.getByLabel('示例消息').fill('示例草稿');
  await dialog.getByLabel('按钮样式',{exact:true}).selectOption('both');
  const initial=await dialog.locator('.chat-customization-content').evaluate(n=>n.scrollTop);
  await preview.locator('.chat-preview-timeline').evaluate(n=>{n.scrollTop=70;window.splitPreviewNode=n.querySelector('[data-key=preview-command]');const top=n.getBoundingClientRect().top;window.splitReadingNode=[...n.querySelectorAll('.message[data-key]')].find(row=>row.getBoundingClientRect().bottom>top);window.splitReadingOffset=splitReadingNode.getBoundingClientRect().top-top;});
  expect(await preview.locator('.chat-preview-timeline').evaluate(n=>n.scrollHeight-n.clientHeight-n.scrollTop)).toBeGreaterThan(100);
  const box=await handle.boundingBox(),x=box.x+box.width/2,y=box.y+box.height/2;
  await page.mouse.move(x,y);await page.mouse.down();await page.mouse.move(x+(narrow?0:80),y+(narrow?60:0),{steps:8});await page.mouse.up();
  const ratio=Number(await handle.getAttribute('aria-valuenow'));expect(ratio).toBeGreaterThan(50);
  expect(await dialog.locator('.chat-customization-content').evaluate(n=>n.scrollTop)).toBe(initial);
  const reading=await preview.locator('.chat-preview-timeline').evaluate(n=>({same:n.querySelector('[data-key=preview-command]')===splitPreviewNode,offset:Math.abs(splitReadingNode.getBoundingClientRect().top-n.getBoundingClientRect().top-splitReadingOffset)}));
  expect(reading.same).toBe(true);expect(reading.offset).toBeLessThanOrEqual(1);
  await expect(output).not.toHaveAttribute('open');await expect(preview.getByLabel('示例消息')).toHaveValue('示例草稿');await expect(dialog.getByLabel('按钮样式',{exact:true})).toHaveValue('both');
  await handle.focus();await page.keyboard.press(narrow?'ArrowUp':'ArrowLeft');expect(Number(await handle.getAttribute('aria-valuenow'))).toBeLessThan(ratio);
  await page.keyboard.press('Home');await expect(handle).toHaveAttribute('aria-valuenow','50');
  const boundary=await handle.boundingBox();await page.mouse.move(boundary.x+boundary.width/2,boundary.y+boundary.height/2);await page.mouse.down();await page.mouse.move(narrow?boundary.x+boundary.width/2:0,narrow?0:boundary.y+boundary.height/2);await page.mouse.up();
  expect(await handle.getAttribute('aria-valuenow')).toBe(await handle.getAttribute('aria-valuemin'));
  await dialog.getByRole('button',{name:'恢复分区比例',exact:true}).click();await expect(handle).toHaveAttribute('aria-valuenow','50');
  await handle.focus();await page.keyboard.press(narrow?'ArrowDown':'ArrowRight');const remembered=await handle.getAttribute('aria-valuenow');
  await dialog.getByRole('button',{name:'全屏预览',exact:true}).click();await expect(handle).toBeHidden();
  await dialog.getByRole('button',{name:'退出预览',exact:true}).click();await expect(handle).toHaveAttribute('aria-valuenow',remembered);await expect(output).not.toHaveAttribute('open');
  await page.screenshot({path:info.outputPath('splitter-reading-preserved.png'),animations:'disabled'});
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await page.getByRole('button',{name:'放弃修改',exact:true}).click();await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>localStorage.getItem('bridge-appearance'))).toBe(before);
  await page.evaluate(()=>BridgeChatCustomization.open());await expect(handle).toHaveAttribute('aria-valuenow',remembered);
  await page.setViewportSize(narrow?{width:1280,height:900}:{width:390,height:844});
  await expect(handle).toHaveAttribute('aria-orientation',narrow?'vertical':'horizontal');await expect(handle).toHaveAttribute('aria-valuenow','50');
  await page.setViewportSize(narrow?{width:390,height:844}:{width:1280,height:900});await expect(handle).toHaveAttribute('aria-valuenow',remembered);
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await expect(dialog).toHaveCount(0);await expect(page.locator('.chat-customization-confirm')).toHaveCount(0);
});

test('touch resizing is confined to the divider and cancellation releases the gesture',async({page,browserName})=>{
  test.skip(browserName!=='chromium'||page.viewportSize().width>720,'Chromium touch input at phone width');
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.locator('.chat-customization'),handle=dialog.getByRole('separator');
  const cdp=await page.context().newCDPSession(page);await cdp.send('Emulation.setTouchEmulationEnabled',{enabled:true});
  const start=await handle.boundingBox(),x=start.x+start.width/2,y=start.y+start.height/2;
  await cdp.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{x,y}]});
  await page.waitForTimeout(450);
  await cdp.send('Input.dispatchTouchEvent',{type:'touchMove',touchPoints:[{x,y:y-60}]});
  await expect.poll(async()=>Number(await handle.getAttribute('aria-valuenow'))).toBeLessThan(50);
  await cdp.send('Input.dispatchTouchEvent',{type:'touchCancel',touchPoints:[]});
  await expect(dialog.locator('.chat-customization-body')).not.toHaveClass(/is-resizing/);
  expect(await page.evaluate(()=>getSelection().toString())).toBe('');
  const ratio=await handle.getAttribute('aria-valuenow'),content=await dialog.locator('.chat-customization-content').boundingBox();
  await cdp.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{x:content.x+12,y:content.y+content.height-30}]});
  await cdp.send('Input.dispatchTouchEvent',{type:'touchMove',touchPoints:[{x:content.x+12,y:content.y+50}]});
  await cdp.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});
  await expect(handle).toHaveAttribute('aria-valuenow',ratio);
  expect(await dialog.locator('.chat-customization-content').evaluate(n=>n.scrollTop)).toBeGreaterThan(0);
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await expect(dialog).toHaveCount(0);
});

test('short viewports retain both panes and keep save and reset in reach',async({page},info)=>{
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.locator('.chat-customization');
  await dialog.evaluate(n=>Promise.all(n.getAnimations().map(animation=>animation.finished)));
  for(const size of [{width:320,height:568},{width:820,height:520}]){
    await page.setViewportSize(size);const handle=dialog.getByRole('separator');
    await expect(handle).toHaveAttribute('aria-orientation',size.width<=720?'horizontal':'vertical');
    await expect.poll(()=>dialog.locator('.chat-customization-content').evaluate(n=>n.clientHeight)).toBeGreaterThanOrEqual(160);
    const geometry=await dialog.evaluate(n=>{
      const preview=n.querySelector('.chat-customization-preview'),content=n.querySelector('.chat-customization-content');
      return {overflow:n.scrollWidth-n.clientWidth,preview:preview.clientHeight,settings:content.clientHeight,footer:n.querySelector('footer').getBoundingClientRect().bottom};
    });
    expect(geometry.overflow).toBeLessThanOrEqual(1);expect(geometry.preview).toBeGreaterThanOrEqual(120);expect(geometry.settings).toBeGreaterThanOrEqual(160);expect(geometry.footer).toBeLessThanOrEqual(size.height);
    await expect(dialog.getByRole('button',{name:'恢复分区比例',exact:true})).toBeVisible();await expect(dialog.getByRole('button',{name:'保存',exact:true})).toBeVisible();
    await page.screenshot({path:info.outputPath('editor-'+size.width+'.png'),animations:'disabled'});
  }
});

test('picture captions stay compact and plain bubbles follow their visible actions',async({page},info)=>{
  await page.evaluate(()=>{
    customTimeline.url=()=>'/icon-ui.png';
    for(const key of ['user','answer']){
      const row=customTimeline.rows.get(key).row;if(key==='user')row.text='好';row.attachments=[{type:'image',uploadId:'picture',name:key+'.png'}];
      const old=document.querySelector('[data-key='+key+']'),next=customTimeline.renderRow(row,false);next.dataset.key=key;old.replaceWith(next);customTimeline.nodes.set(key,{node:next});
    }
    customTimeline.refreshActions();
  });
  const image=page.locator('[data-key=user] .attachment-image');await image.scrollIntoViewIfNeeded();await expect(image).toBeVisible();
  await expect.poll(()=>image.evaluate(n=>n.complete&&n.naturalWidth>0)).toBe(true);
  const picture=await image.boundingBox(),initial=await messageGeometry(page,'user');
  expect(Math.abs(picture.x+picture.width-initial.row.right)).toBeLessThanOrEqual(1);
  const check=async()=>{const g=await messageGeometry(page,'user');expect(g.overflow).toBeLessThanOrEqual(1);expect(Math.abs(g.body.right-g.row.right)).toBeLessThanOrEqual(1);for(const action of g.actions)expect(g.body.left).toBeLessThanOrEqual(action.left+1);return g;};
  expect(initial.overflow).toBeLessThanOrEqual(1);
  expect(initial.body.width).toBeLessThan(100);
  expect(Math.abs(initial.body.right-initial.row.right)).toBeLessThanOrEqual(1);
  expect(initial.actions.length).toBeGreaterThan(0);
  expect(initial.actions.some(action=>action.left<initial.body.left-1)).toBe(true);
  for(const action of initial.actions){
    expect(action.left).toBeGreaterThanOrEqual(initial.row.left-1);
    expect(action.right).toBeLessThanOrEqual(initial.row.right+1);
  }
  await page.screenshot({animations:'disabled',path:info.outputPath('user-short-image.png')});
  await page.evaluate(()=>document.querySelector('[data-key=user] .timeline-attachments').remove());
  const all=await check();
  await page.evaluate(()=>{const p=BridgeAppearance.get(),layout=document.getElementById('chat').dataset.chatLayout;Object.assign(p.chatLayouts[layout],{hiddenActions:['quote','edit','fork','time']});BridgeAppearance.commit(p);});
  const copyOnly=await check();expect(copyOnly.body.width).toBeLessThan(all.body.width);
  await page.screenshot({animations:'disabled',path:info.outputPath('user-copy-only.png')});
  await page.evaluate(()=>{const p=BridgeAppearance.get(),layout=document.getElementById('chat').dataset.chatLayout;Object.assign(p.chatLayouts[layout],{hiddenActions:[],actionOrder:['time','edit','quote','copy','fork'],actionStyle:'both',metaSize:28,userAlign:'center'});BridgeAppearance.commit(p);});
  await check();await expect(page.locator('[data-key=user] .message-actions')).toHaveCSS('justify-content','center');
  await page.screenshot({animations:'disabled',path:info.outputPath('user-large-actions.png')});
  await page.evaluate(()=>{document.querySelector('[data-key=user] .message-body').textContent='这是一条较长的用户消息，需要在窄屏和宽屏保留完整内容。'.repeat(15);});
  const long=await check();expect(long.body.width).toBeGreaterThan(copyOnly.body.width);
  await page.screenshot({animations:'disabled',path:info.outputPath('user-long-message.png')});
  await page.evaluate(()=>{const body=document.querySelector('[data-key=user] .message-body');body.replaceChildren();renderMarkdown(body,'![图片](/fixture/picture.png)',[{reference:'/fixture/picture.png',image:true}],()=>'/icon-ui.png');});
  const inlineImage=page.locator('[data-key=user] .artifact-image');await inlineImage.scrollIntoViewIfNeeded();await expect.poll(()=>inlineImage.evaluate(n=>n.complete&&n.naturalWidth>0)).toBe(true);
  expect(await inlineImage.evaluate(n=>{const body=n.closest('.message-body');return Math.abs(n.getBoundingClientRect().right-body.getBoundingClientRect().right+parseFloat(getComputedStyle(body).paddingRight));})).toBeLessThanOrEqual(1);
  await expect(page.locator('#message')).toHaveValue('保留未发送草稿');
  await page.locator('[data-key=answer] .attachment-image').scrollIntoViewIfNeeded();
  const assistant=await page.locator('[data-key=answer]').boundingBox(),assistantImage=await page.locator('[data-key=answer] .attachment-image').boundingBox();
  expect(Math.abs(assistantImage.x-assistant.x)).toBeLessThanOrEqual(1);
});

test('workspace and sorting labels pair each icon with text on one row',async({page},info)=>{
  await page.locator('#chat .wb-workspace-entry').click();
  const choices=page.locator('.wb-tab-choices [data-workspace-tool]');await expect(choices).toHaveCount(5);
  const horizontal=async locator=>locator.evaluateAll(nodes=>nodes.map(n=>{const icon=n.querySelector('svg'),label=n.querySelector('strong, .chat-customization-order-label');if(!icon||!label)return false;const a=icon.getBoundingClientRect(),b=label.getBoundingClientRect();return a.width>0&&b.width>0&&a.right<=b.left+1&&a.top<b.bottom&&a.bottom>b.top;}));
  expect(await horizontal(choices)).toEqual(Array(5).fill(true));
  await page.screenshot({animations:'disabled',path:info.outputPath('workspace-labels.png')});
  await page.getByRole('button',{name:'自定义界面',exact:true}).click();
  const dialog=page.getByRole('dialog',{name:'自定义界面'}),rows=dialog.locator('.chat-customization-order-row');
  await rows.first().scrollIntoViewIfNeeded();
  await expect(rows).toHaveCount(12);
  await expect(dialog.locator('[data-item="revert"]')).toHaveCount(1);
  expect(await horizontal(rows)).toEqual(Array(12).fill(true));
  await dialog.getByRole('button',{name:'上移 时间',exact:true}).click();
  await dialog.getByLabel('显示 引用',{exact:true}).uncheck();
  expect(await horizontal(rows)).toEqual(Array(12).fill(true));
  await page.screenshot({animations:'disabled',path:info.outputPath('action-order-icons.png')});
  await rows.last().scrollIntoViewIfNeeded();await page.screenshot({animations:'disabled',path:info.outputPath('tool-order-icons.png')});
  expect(await dialog.evaluate(n=>n.scrollWidth-n.clientWidth)).toBeLessThanOrEqual(1);
});

test('message content and actions share the text size outside the bubble',async({page},info)=>{
  const errors=[];page.on('pageerror',error=>errors.push(error.message));
  const user=page.locator('[data-key=user]'),answer=page.locator('[data-key=answer]');
  const sizes=await user.evaluate(n=>{const css=x=>getComputedStyle(n.querySelector(x));return {body:css('.message-body').fontSize,action:css('.message-copy').fontSize,time:css('.message-time').fontSize,bubble:css('.message-body').backgroundColor,outer:getComputedStyle(n).backgroundColor,align:css('.message-actions').justifyContent};});
  expect(sizes.body).toBe(sizes.action);expect(sizes.body).toBe(sizes.time);expect(sizes.outer).toBe('rgba(0, 0, 0, 0)');expect(sizes.bubble).not.toBe(sizes.outer);expect(sizes.align).toBe('end');
  await expect(answer.locator('.message-actions')).toHaveCSS('justify-content','start');
  await user.getByRole('button',{name:'引用',exact:true}).click();
  await user.getByRole('button',{name:'编辑并重新发送',exact:true}).click();
  await answer.getByRole('button',{name:'从这里分支',exact:true}).click();
  expect(await page.evaluate(()=>customActions)).toEqual(['edit','fork']);
  await page.evaluate(()=>{BridgeClipboard.copy=async(getText,button,ack)=>{window.copiedText=await getText();ack?.();return true;};});
  await user.getByRole('button',{name:'复制',exact:true}).click();await expect(user.locator('.message-copy')).toHaveAttribute('data-copied','true');
  expect(await page.evaluate(()=>copiedText)).toContain('保留配置和草稿');await expect(user.locator('.message-copy')).not.toHaveAttribute('data-copied','true',{timeout:4000});
  expect(errors).toEqual([]);
  await page.screenshot({animations:'disabled',path:info.outputPath('messages.png')});
});

test('preview cancels without writing and save survives reload with separate layouts',async({page},info)=>{
  const narrow=info.project.name.endsWith('narrow'),layout=narrow?'narrow':'wide';
  const before=await page.evaluate(()=>localStorage.getItem('bridge-appearance'));
  await page.locator('#chat .wb-workspace-entry').click();await page.getByRole('button',{name:'自定义界面',exact:true}).click();
  const dialog=page.getByRole('dialog',{name:'自定义界面'});
  await dialog.getByLabel('跟随外观设置',{exact:true}).first().uncheck();
  for(let i=0;i<6;i++)await dialog.getByRole('button',{name:'增大正文字号'}).click();
  await expect(page.locator('[data-key=user] .message-body')).toHaveCSS('font-size','22px');
  await expect(dialog.getByRole('spinbutton',{name:'操作与时间字号'})).toHaveAttribute('aria-valuenow','22');
  await expect(dialog.locator('[data-setting=metaSize] output')).toHaveText('22 px');
  expect(await page.evaluate(()=>localStorage.getItem('bridge-appearance'))).toBe(before);
  await page.screenshot({animations:'disabled',path:info.outputPath('customize.png')});
  await dialog.getByRole('button',{name:'取消',exact:true}).click();if(await page.getByRole('dialog',{name:'有未保存的设置'}).count())await page.getByRole('button',{name:'放弃修改',exact:true}).click();await expect(dialog).toHaveCount(0);
  await expect(page.locator('[data-key=user] .message-body')).toHaveCSS('font-size','16px');
  await page.evaluate(()=>BridgeChatCustomization.open());
  await dialog.getByLabel('跟随外观设置',{exact:true}).first().uncheck();for(let i=0;i<5;i++)await dialog.getByRole('button',{name:'增大正文字号'}).click();
  await dialog.getByLabel('按钮样式').selectOption('both');await dialog.getByRole('button',{name:'上移 时间',exact:true}).click();
  await dialog.getByRole('button',{name:'保存',exact:true}).click();await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(layout=>JSON.parse(localStorage.getItem('bridge-appearance')).chatLayouts[layout],layout)).toMatchObject({fontSize:21,actionStyle:'both',actionOrder:['copy','quote','speak','edit','fork','time','revert']});
  await expect(page.locator('#message')).toHaveValue('保留未发送草稿');
  await page.reload();await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);await chat(page);
  await expect(page.locator('[data-key=user] .message-body')).toHaveCSS('font-size','21px');
  await page.setViewportSize(narrow?{width:1440,height:900}:{width:390,height:844});
  await expect(page.locator('#chat')).toHaveAttribute('data-chat-layout',narrow?'wide':'narrow');
  await expect(page.locator('[data-key=user] .message-body')).toHaveCSS('font-size','16px');
  await expect(page.locator('#message')).toHaveValue('保留未发送草稿');
});

test('workspace entry preserves tabs and reset only changes the selected layout',async({page},info)=>{
  const narrow=info.project.name.endsWith('narrow');
  await expect(page.locator('#chat .workbench-tabs')).toHaveAttribute('aria-hidden',String(narrow));
  await page.evaluate(()=>{const body=document.createElement('div');body.textContent='文件内容';workbench.current.files.push({id:'file:fixture',name:'fixture.js',body});workbench.select('file:fixture');});
  await expect(page.locator('#chat .workbench-tabs')).toHaveAttribute('aria-hidden','false');
  await page.getByRole('tab',{name:'聊天',exact:true}).click();await expect(page.locator('#message')).toHaveValue('保留未发送草稿');
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.getByRole('dialog',{name:'自定义界面'});
  await dialog.getByLabel('标签栏').selectOption(narrow?'pinned':'auto');
  await expect(page.locator('#chat .workbench-tabs')).toHaveAttribute('aria-hidden',String(!narrow));
  await dialog.getByRole('button',{name:'恢复默认',exact:true}).click();await page.locator('.chat-customization-confirm').getByRole('button',{name:'恢复默认',exact:true}).click();
  await expect(page.locator('#chat .workbench-tabs')).toHaveAttribute('aria-hidden',String(narrow));
  await dialog.getByRole('button',{name:'取消',exact:true}).click();if(await page.getByRole('dialog',{name:'有未保存的设置'}).count())await page.getByRole('button',{name:'放弃修改',exact:true}).click();await expect(dialog).toHaveCount(0);
  await page.locator('#chat .wb-workspace-entry').click();await page.getByRole('button',{name:'fixture.js',exact:true}).click();
  await expect(page.locator('#chat .workbench-panel')).toHaveText('文件内容');
});


test('process spacing previews separately from text and persists per layout',async({page},info)=>{
  const layout=info.project.name.endsWith('narrow')?'narrow':'wide';
  await page.evaluate(()=>BridgeChatCustomization.open());
  const dialog=page.locator('.chat-customization'),sample=dialog.locator('.chat-customization-preview');
  const row=dialog.locator('[data-setting=processGap]'),follow=row.getByRole('checkbox'),gap=row.getByRole('spinbutton');
  await expect(follow).toBeChecked({timeout:3000});
  await expect(gap).toHaveAttribute('aria-disabled','true');
  await dialog.getByLabel('阅读间距',{exact:true}).selectOption('relaxed');
  await expect(gap).toHaveAttribute('aria-valuenow','8');
  const step=sample.locator('[data-key=preview-command]'),first=sample.locator('[data-key=preview-reasoning]');
  await expect(step).toHaveCSS('margin-top','8px');
  await follow.uncheck();
  await gap.press('Home');
  await expect(step).toHaveCSS('margin-top','0px');
  await expect(first).toHaveCSS('margin-top','0px');
  await expect(step.locator(':scope > summary')).toHaveCSS('min-height','28px');
  expect(await sample.evaluate(n=>getComputedStyle(n).getPropertyValue('--message-gap'))).toBe('8px');
  await dialog.getByLabel('阅读间距',{exact:true}).selectOption('compact');
  await expect(step.locator(':scope > summary')).toHaveCSS('min-height',layout==='wide'?'28px':'24px');
  await dialog.getByLabel('运行中展开执行详情').selectOption('open');
  await expect(step).toHaveAttribute('open');
  await expect(step.locator('.chat-activity-detail')).toHaveCSS('gap','0px');
  await expect(step.locator('.chat-activity-detail')).toHaveCSS('margin-top','0px');
  await expect(step.locator('.chat-activity-card-head').first()).toHaveCSS('min-height','28px');
  await expect(step.locator('.activity-body').first()).toHaveCSS('padding-bottom','4px');
  await dialog.getByRole('button',{name:'保存',exact:true}).click();
  await page.reload();await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  const prefs=await page.evaluate(()=>BridgeAppearance.get().chatLayouts);
  expect(prefs[layout].processGap).toBe(0);
  expect(prefs[layout==='wide'?'narrow':'wide'].processGap).toBeNull();
});

test('process controls preview existing content and cancellation restores manual reading state',async({page})=>{
  await page.evaluate(()=>{
    const activity=document.createElement('details');activity.className='activity';activity.open=true;
    const body=document.createElement('div');body.className='chat-activity-detail';activity.append(body);document.getElementById('messages').prepend(activity);
    renderChatActivityBody(body,'pwd\n\n/fixture',{kind:'commandExecution',activityInputLength:3,activityOutputOffset:5},()=> 'pwd\n\n/fixture');
  });
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.getByRole('dialog',{name:'自定义界面'});
  await dialog.getByLabel('默认展开输出',{exact:true}).uncheck();
  await expect(page.locator('#messages [data-part=output]')).not.toHaveAttribute('open');
  await expect(page.locator('#messages [data-part=input]')).toHaveAttribute('open');
  await dialog.getByLabel('代码自动换行',{exact:true}).uncheck();await expect(page.locator('#messages [data-part=output]')).toHaveAttribute('data-wrap','false');
  await dialog.getByLabel('显示 引用',{exact:true}).uncheck();await expect(page.locator('[data-key=user] .message-quote')).toBeHidden();
  await dialog.getByRole('button',{name:'取消',exact:true}).click();if(await page.getByRole('dialog',{name:'有未保存的设置'}).count())await page.getByRole('button',{name:'放弃修改',exact:true}).click();await expect(dialog).toHaveCount(0);
  await expect(page.locator('#messages [data-part=output]')).toHaveAttribute('open');await expect(page.locator('#messages [data-part=output]')).toHaveAttribute('data-wrap','true');
  await expect(page.locator('#messages [data-part=output] .chat-process-action').first()).toHaveAttribute('aria-pressed','true');
  await expect(page.locator('[data-key=user] .message-quote')).toBeVisible();
});

test('large text and English controls remain usable in dark mode',async({page},info)=>{
  await page.evaluate(()=>{
    BridgeI18n.setLanguage('en');
    const settings=BridgeAppearance.get(),layout=document.getElementById('chat').dataset.chatLayout;
    settings.theme='dark';Object.assign(settings.chatLayouts[layout],{fontSize:32,actionStyle:'both'});BridgeAppearance.commit(settings);
    document.getElementById('timeline').scrollTop=0;
  });
  const overflow=await page.locator('[data-key=user] .message-actions').evaluate(n=>n.scrollWidth-n.clientWidth);
  expect(overflow).toBeLessThanOrEqual(1);
  await page.evaluate(()=>BridgeChatCustomization.open());
  const dialog=page.getByRole('dialog',{name:'Customize layout'});await expect(dialog).toBeVisible();
  expect(await dialog.evaluate(n=>n.scrollWidth-n.clientWidth)).toBeLessThanOrEqual(1);
  const save=dialog.getByRole('button',{name:'Save',exact:true});await expect(save).toBeVisible();
  const bounds=await save.boundingBox();expect(bounds.y+bounds.height).toBeLessThanOrEqual(page.viewportSize().height);
  if(info.project.name.endsWith('narrow'))await page.setViewportSize({width:320,height:700});
  const matrix=dialog.locator('.chat-folding');
  await matrix.getByRole('combobox').selectOption('active');
  await matrix.evaluate(n=>n.scrollIntoView({block:'start'}));
  expect(await matrix.evaluate(n=>[n.parentElement,...n.querySelectorAll('th,td')].every(cell=>cell.scrollWidth<=cell.clientWidth+1))).toBe(true);
  await page.screenshot({animations:'disabled',path:info.outputPath('folding-dark-en.png')});
  await dialog.locator('.chat-customization-content').evaluate(n=>n.scrollTop=n.scrollHeight);
  await expect(dialog.getByLabel('Tab bar',{exact:true})).toBeVisible();
  await page.screenshot({animations:'disabled',path:info.outputPath('customize-dark-en.png')});
  await matrix.getByRole('combobox').selectOption('closed');
  await dialog.getByRole('button',{name:'Cancel',exact:true}).click();await expect(dialog).toHaveCount(0);
});

test('native appearance updates cannot persist an unconfirmed preview',async({page})=>{
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.getByRole('dialog',{name:'自定义界面'});
  await dialog.getByLabel('跟随外观设置',{exact:true}).first().uncheck();
  for(let i=0;i<7;i++)await dialog.getByRole('button',{name:'增大正文字号'}).click();
  await page.evaluate(()=>{window.BridgeNativeTheme={theme:'dark',dark:true};document.dispatchEvent(new CustomEvent('bridge-native-theme'));});
  const saved=await page.evaluate(()=>JSON.parse(localStorage.getItem('bridge-appearance')));
  expect(saved.theme).toBe('dark');expect(saved.chatLayouts.narrow.fontSize).toBeNull();expect(saved.chatLayouts.wide.fontSize).toBeNull();
  await expect(page.locator('[data-key=user] .message-body')).toHaveCSS('font-size','23px');
  await dialog.getByRole('button',{name:'取消',exact:true}).click();if(await page.getByRole('dialog',{name:'有未保存的设置'}).count())await page.getByRole('button',{name:'放弃修改',exact:true}).click();await expect(dialog).toHaveCount(0);
  await expect(page.locator('[data-key=user] .message-body')).toHaveCSS('font-size','16px');await expect(page.locator('html')).toHaveAttribute('data-theme','dark');
});

test('one pointer drag crosses multiple action rows without losing capture',async({page})=>{
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.getByRole('dialog',{name:'自定义界面'});
  await page.evaluate(()=>{window.dragTrace=[];for(const type of ['pointerdown','pointermove','lostpointercapture'])document.addEventListener(type,e=>{if(!e.target.closest?.('.chat-customization-order'))return;const button=document.querySelector('[data-item=time] .chat-customization-drag');dragTrace.push({type,y:e.clientY,capture:button.hasPointerCapture(e.pointerId),hit:document.elementFromPoint(e.clientX,e.clientY)?.closest('[data-item]')?.dataset.item,order:[...button.closest('.chat-customization-order').children].map(n=>n.dataset.item)});});});
  const handle=dialog.getByRole('button',{name:'拖动排序 时间',exact:true});await handle.scrollIntoViewIfNeeded();
  const from=await handle.boundingBox(),fourth=await dialog.locator('[data-item=fork]').boundingBox(),third=await dialog.locator('[data-item=edit]').boundingBox();
  const x=from.x+from.width/2;
  await page.mouse.move(x,from.y+from.height/2);await page.mouse.down();
  await page.mouse.move(x,fourth.y+fourth.height/2);
  await page.mouse.move(x,third.y+third.height/2);await page.mouse.up();
  expect(await dialog.locator('.chat-customization-order').first().locator('[data-item]').evaluateAll(nodes=>nodes.map(n=>n.dataset.item)),JSON.stringify(await page.evaluate(()=>dragTrace))).toEqual(['copy','quote','speak','time','edit','fork','revert']);
  await dialog.getByRole('button',{name:'保存',exact:true}).click();await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>BridgeAppearance.get().chatLayouts[document.getElementById('chat').dataset.chatLayout].actionOrder)).toEqual(['copy','quote','speak','time','edit','fork','revert']);
});

test('sample chat supports full preview, tools, local sends and safe exit',async({page},info)=>{
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  const before=await page.evaluate(()=>({settings:localStorage.getItem('bridge-appearance'),wrap:localStorage.getItem('bridge-git-wrap'),body:document.getElementById('messages').textContent}));
  await page.evaluate(()=>BridgeChatCustomization.open());
  let dialog=page.locator('.chat-customization');const preview=dialog.locator('.chat-customization-preview');
  await expect(preview.locator('[data-key=preview-user]')).toBeVisible();
  await dialog.getByLabel('示例运行状态').selectOption('inProgress');
  await dialog.getByRole('button',{name:'全屏预览',exact:true}).click();
  await expect(dialog).toHaveClass(/is-full-preview/);
  await expect(dialog.getByRole('button',{name:'退出预览',exact:true})).toBeVisible();
  const clock=preview.locator('.chat-turn-locator');await expect(clock).toBeVisible();
  await preview.locator('.chat-preview-timeline').evaluate(n=>n.scrollTop=0);await expect(clock).not.toHaveClass(/is-stuck/);
  await clock.click();await expect(clock).toHaveAttribute('aria-expanded','false');
  await clock.click();await expect(clock).toHaveAttribute('aria-expanded','true');
  const command=preview.locator('[data-key=preview-command]');
  if(!await command.isVisible())await preview.locator('.chat-process-group-toggle').first().click();
  await expect(command).toBeVisible();
  await command.locator(':scope > summary').click();
  await expect(command.locator('[data-part=output]')).toHaveAttribute('open');
  await command.locator('[data-part=output]>summary').click();await expect(command.locator('[data-part=output]')).not.toHaveAttribute('open');
  await preview.locator('.chat-agent-link').click();await expect(preview.getByRole('region',{name:'子智能体'})).toBeVisible();
  await preview.getByRole('button',{name:'关闭',exact:true}).click();
  await dialog.getByLabel('示例运行状态').selectOption('completed');
  await preview.locator('[data-key=preview-files]>summary').click();
  await preview.locator('[data-key=preview-files] .edited-files-path').first().click();
  await expect(preview.locator('.chat-diff-line.added')).toHaveCount(2);
  await preview.getByRole('button',{name:'自动换行',exact:true}).or(preview.getByRole('button',{name:'原始行宽',exact:true})).click();
  expect(await page.evaluate(()=>localStorage.getItem('bridge-git-wrap'))).toBe(before.wrap);
  await preview.getByRole('button',{name:'关闭',exact:true}).click();
  await preview.locator('[data-key=preview-user]').getByRole('button',{name:'引用',exact:true}).click();
  await expect(preview.getByLabel('示例消息')).toHaveValue(/^> /);
  await expect(page.locator('#message')).toHaveValue('保留未发送草稿');
  await preview.getByLabel('示例消息').fill('本地示例消息');await preview.getByRole('button',{name:'发送',exact:true}).click();
  await expect(preview.locator('[data-key=preview-user] .message-body')).toHaveText('本地示例消息');
  await expect(dialog.getByLabel('示例运行状态')).toHaveValue('inProgress');
  await page.screenshot({animations:'disabled',path:info.outputPath('full-preview.png')});
  await dialog.getByRole('button',{name:'退出预览',exact:true}).click();
  await expect(dialog).not.toHaveClass(/is-full-preview/);
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(()=>({settings:localStorage.getItem('bridge-appearance'),wrap:localStorage.getItem('bridge-git-wrap'),body:document.getElementById('messages').textContent}))).toEqual(before);
  expect(errors).toEqual([]);
});

test('dirty exit and reset require separate confirmation and preserve edits on cancel',async({page})=>{
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.locator('.chat-customization');
  await dialog.getByLabel('按钮样式').selectOption('both');
  await page.keyboard.press('Escape');const confirmation=page.locator('.chat-customization-confirm');
  await expect(confirmation).toHaveAccessibleName('有未保存的设置');await confirmation.getByRole('button',{name:'继续编辑',exact:true}).click();
  await expect(dialog.getByLabel('按钮样式')).toHaveValue('both');
  await dialog.getByRole('button',{name:'恢复默认',exact:true}).click();await confirmation.getByRole('button',{name:'取消',exact:true}).click();
  await expect(dialog.getByLabel('按钮样式')).toHaveValue('both');
  // Native back dispatches cancel on the first open dialog, even under a confirmation.
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await page.evaluate(()=>document.querySelector('dialog[open]').dispatchEvent(new Event('cancel',{cancelable:true})));
  await expect(confirmation).toHaveCount(0);await expect(dialog).toBeVisible();
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await confirmation.getByRole('button',{name:'保存并退出',exact:true}).click();
  expect(await page.evaluate(()=>BridgeChatCustomization.preferences(document.getElementById('messages')).actionStyle)).toBe('both');
});

test('workspace and message icons have matching paths and desktop tooltips',async({page})=>{
  await page.locator('#chat .wb-workspace-entry').click();
  for(const id of ['files','terminal','git','sideChat','agents'])await expect(page.locator('[data-workspace-tool='+id+'] svg')).toHaveCount(1);
  await page.keyboard.press('Escape');
  const fork=page.locator('[data-key=answer] .message-fork');await fork.hover();
  await expect(page.getByRole('tooltip')).toHaveText('从这里分支');
  await page.keyboard.press('Escape');await expect(page.getByRole('tooltip')).toHaveCount(0);
  const mask=await fork.evaluate(n=>getComputedStyle(n,'::before').maskImage);expect(mask).toContain('data:image/svg+xml');
  const paths=await page.evaluate(()=>({shared:BridgeUIIcons.paths.fork,menu:SessionMenu.prototype.icon.call({},'fork').querySelector('path').getAttribute('d')}));
  expect(paths.menu).toBe(paths.shared);expect(decodeURIComponent(mask)).toContain(paths.shared);
  expect(await page.evaluate(()=>BridgeUIIcons.paths.quote)).toMatch(/H4z.*h-6z/);
});

test('new process cards and preview requests use the selected layout without real requests',async({page},info)=>{
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.locator('.chat-customization'),preview=dialog.locator('.chat-customization-preview');
  await dialog.getByRole('button',{name:'宽屏',exact:true}).click();await dialog.getByLabel('默认展开输出',{exact:true}).uncheck();
  await dialog.getByLabel('示例运行状态').selectOption('inProgress');
  await expect(preview.locator('[data-part=output]')).not.toHaveAttribute('open');
  await dialog.getByRole('button',{name:'窄屏',exact:true}).click();await expect(preview.locator('[data-part=output]')).toHaveAttribute('open');
  await dialog.getByRole('button',{name:'全屏预览',exact:true}).click();
  await dialog.getByLabel('示例运行状态').selectOption('needsInput');
  await preview.getByRole('combobox',{name:'优先检查哪一种布局？'}).selectOption('窄屏');
  expect((await preview.boundingBox()).width).toBeLessThanOrEqual(430);
  await preview.locator('.approval').scrollIntoViewIfNeeded();await page.screenshot({animations:'disabled',path:info.outputPath('preview-question.png')});
  await preview.locator('.approval').getByRole('button',{name:'发送',exact:true}).click();await expect(dialog.getByLabel('示例运行状态')).toHaveValue('completed');
  await dialog.getByLabel('示例运行状态').selectOption('needsApproval');
  await preview.locator('.approval').scrollIntoViewIfNeeded();await page.screenshot({animations:'disabled',path:info.outputPath('preview-permission.png')});
  await preview.locator('.approval').getByRole('button',{name:'拒绝',exact:true}).click();await expect(dialog.getByLabel('示例运行状态')).toHaveValue('interrupted');
  await expect(page.locator('#message')).toHaveValue('保留未发送草稿');
  await dialog.getByRole('button',{name:'退出预览',exact:true}).click();
  await dialog.getByRole('button',{name:'取消',exact:true}).click();await page.getByRole('button',{name:'放弃修改',exact:true}).click();
});

test('run timer only gains a background after sticking to the viewport edge',async({page},info)=>{
  await page.setViewportSize({width:info.project.name.endsWith('narrow')?390:1280,height:540});
  await page.evaluate(()=>BridgeChatCustomization.open());const dialog=page.locator('.chat-customization');
  await dialog.getByLabel('示例运行状态').selectOption('inProgress');await dialog.getByRole('button',{name:'全屏预览',exact:true}).click();
  const viewport=dialog.locator('.chat-preview-timeline'),timer=viewport.locator('.chat-turn-locator');
  await viewport.evaluate(n=>{n.style.paddingTop='17px';n.scrollTop=0;});await expect(timer).not.toHaveClass(/is-stuck/);await expect(timer).toHaveCSS('background-color','rgba(0, 0, 0, 0)');
  await viewport.evaluate(n=>n.scrollTop=n.scrollHeight);
  await expect(timer).toHaveClass(/is-stuck/);await expect(timer).not.toHaveCSS('background-color','rgba(0, 0, 0, 0)');
  await page.screenshot({animations:'disabled',path:info.outputPath('timer-stuck.png')});
  await timer.click();await expect(timer).not.toHaveClass(/is-stuck/);await expect(timer).toHaveCSS('background-color','rgba(0, 0, 0, 0)');
  await page.screenshot({animations:'disabled',path:info.outputPath('timer-inline.png')});
});

test('settings groups chat preferences with the other navigation buttons',async({page})=>{
  await page.goto('/?case=session-menu');
  await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden&&window.BridgeWorkbench);
  await page.evaluate(()=>{ BridgeI18n.setLanguage('zh');document.querySelector('#appearance-dialog').showModal(); });
  const grid=page.locator('#appearance-dialog .settings-action-row').first();
  const customize=grid.locator('[data-open-chat-customization]');
  await expect(customize).toBeVisible();
  await expect(customize).toHaveCSS('border-top-style','solid');
  expect(await grid.evaluate(row=>row.scrollWidth<=row.clientWidth+1)).toBe(true);
  await customize.click();
  await expect(page.locator('.chat-customization')).toBeVisible();
});

test('speaker visibility and order are independent of quote and survive saving',async({page})=>{
  const speaker=page.locator('[data-key=answer] .message-speak');
  const quote=page.locator('[data-key=answer] .message-quote');
  await expect(speaker).toBeVisible();
  await page.evaluate(()=>BridgeChatCustomization.open());
  const dialog=page.locator('.chat-customization');
  const show=dialog.getByLabel('显示 朗读',{exact:true});
  await expect(show).toBeChecked();
  await show.uncheck();
  await expect(speaker).toBeHidden();
  await expect(quote).toBeVisible();
  await show.check();
  await dialog.getByRole('button',{name:'上移 朗读',exact:true}).click();
  await dialog.getByRole('button',{name:'保存',exact:true}).click();
  await expect(dialog).toHaveCount(0);
  expect(await speaker.evaluate(n=>Number(getComputedStyle(n).order))).toBeLessThan(
    await quote.evaluate(n=>Number(getComputedStyle(n).order)));
  await page.evaluate(()=>BridgeChatCustomization.open());
  await show.uncheck();
  await dialog.getByRole('button',{name:'保存',exact:true}).click();
  await expect(speaker).toBeHidden();
  await expect(quote).toBeVisible();
  await expect(page.locator('[data-key=user] .message-speak')).toHaveCount(0);
});
