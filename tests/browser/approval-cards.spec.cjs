'use strict';
const {test,expect}=require('@playwright/test');
test.beforeEach(async({page})=>{
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async()=>{await BridgeFeatures.load('chat');document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');currentId='approval-fixture';currentHost='local';window.sent=[];api=async(url,body)=>{sent.push(body);return {status:'accepted'};};});
});
test('question cards keep compact choices, optional free text and explicit submission',async({page},info)=>{
  await page.evaluate(()=>renderApprovals([{id:'choice',method:'bridge/requestUserInputAsync',supported:true,params:{questions:[{id:'layout',question:'希望先检查哪一种会话布局？',options:[{label:'窄屏',description:'适用于手机。'},{label:'宽屏',description:'适用于平板和电脑。'}]}]}}]));
  const card=page.locator('#approvals .approval'),choices=card.getByRole('combobox');await expect(choices).toHaveValue('');
  expect(Math.round((await choices.boundingBox()).height)).toBeGreaterThanOrEqual(44);
  await expect(card.locator('.approval-reply-region')).toHaveJSProperty('inert',true);
  expect(await card.locator('.approval-reply-region').evaluate(n=>n.getBoundingClientRect().height)).toBe(0);
  await choices.selectOption('宽屏');expect(await page.evaluate(()=>sent)).toEqual([]);
  await page.screenshot({animations:'disabled',path:info.outputPath('question-card.png')});
  await choices.selectOption('__custom__');await card.getByRole('textbox',{name:'输入你的回复'}).fill('先检查横屏');
  await card.getByRole('button',{name:'发送',exact:true}).click();
  expect(await page.evaluate(()=>sent)).toEqual([{requestId:'choice',response:{answers:{layout:['先检查横屏']}}}]);
  await expect(card.getByRole('button',{name:'已发送',exact:true})).toBeDisabled();
});
test('permission scope and allowed decisions survive the visual redesign',async({page},info)=>{
  await page.evaluate(()=>renderApprovals([{id:'permission',method:'item/commandExecution/requestApproval',supported:true,params:{reason:'运行项目测试',command:'npm test',cwd:'/fixture/project',availableDecisions:['accept','decline','cancel']}},{id:'restricted',method:'item/fileChange/requestApproval',supported:true,params:{reason:'此操作只能在电脑端确认',availableDecisions:['decline']}}]));
  const card=page.locator('[data-request=permission]');await expect(card.locator('pre')).toHaveText('npm test');await expect(card).toContainText('/fixture/project');
  await expect(page.locator('[data-request=restricted]').getByRole('button',{name:'本次允许'})).toHaveCount(0);
  await page.screenshot({animations:'disabled',path:info.outputPath('permission-card.png')});
  await card.getByRole('button',{name:'拒绝',exact:true}).click();expect(await page.evaluate(()=>sent)).toEqual([{requestId:'permission',response:{decision:'decline'}}]);
});

test('file approval displays the move and diff, and cancels the exact native request once', async ({page}) => {
  await page.evaluate(() => {
    renderApprovals([{
      id: 31, method: 'item/fileChange/requestApproval', supported: true,
      params: {changes: [{path: 'src/one.txt', kind: {type: 'update', move_path: 'src/two.txt'}, diff: '-before\n+after'}]},
    }]);
  });
  const card = page.locator('#approvals [data-request="31"]');
  for (const text of ['src/one.txt', 'src/two.txt', '-before', '+after']) {
    await expect(card.locator('pre')).toContainText(text);
  }
  const cancel = card.getByRole('button', {name: '取消', exact: true});
  await cancel.click();
  await expect(cancel).toBeDisabled();
  expect(await page.evaluate(() => sent)).toEqual([{requestId: 31, response: {decision: 'cancel'}}]);
  await page.evaluate(() => renderApprovals([{
    id: 31, method: 'item/fileChange/requestApproval', supported: false,
    params: {message: '审批条目已变化，请在 Codex 中处理'},
  }]));
  await expect(card).toContainText('审批条目已变化');
  await expect(card.locator('button, pre')).toHaveCount(0);
});

test('submission immediately reads current requests without repeating the decision',async({page})=>{
  await page.evaluate(()=>{
    window.refreshes=0;
    chatTimeline={sync:{readChange(){refreshes++;}}};
    renderApprovals([{id:'ask',method:'item/commandExecution/requestApproval',supported:true,
      params:{command:'npm test',cwd:'/fixture',availableDecisions:['accept','decline']}}]);
  });
  const reject=page.locator('[data-request=ask]').getByRole('button',{name:'拒绝',exact:true});
  await reject.click();
  await expect(reject).toBeDisabled();
  expect(await page.evaluate(()=>[sent.length,refreshes])).toEqual([1,1]);
});

test('a delayed answer shows progress at the send button and still posts only once',async({page})=>{
  await page.evaluate(()=>{
    api=(_url,body)=>{sent.push(body);return new Promise(done=>window.releaseAnswer=done);};
    renderApprovals([{id:'answer',method:'bridge/requestUserInputAsync',supported:true,
      params:{questions:[{id:'q',question:'A long choice '.repeat(100),options:[]}]}}]);
  });
  const card=page.locator('[data-request=answer]'),button=card.locator('button.primary');
  await card.locator('textarea').fill('yes');
  await button.click();
  await expect(button).toHaveText('正在发送…',{timeout:800});
  await expect(button).toBeDisabled();
  await expect(button).toBeInViewport();
  await page.evaluate(()=>{document.querySelector('[data-request=answer] button.primary').click();releaseAnswer({status:'accepted'});});
  await expect(button).toHaveText('已发送');
  await expect(button).toBeDisabled();
  expect(await page.evaluate(()=>sent.length)).toBe(1);
  await page.evaluate(()=>renderApprovals([]));
  await expect(card).toHaveCount(0);
});

test('approval receipts survive reordered fields, temporary removal and a late receipt',async({page})=>{
  const rows=await page.evaluate(async()=>{
    const rows=[];
    const requests=[
      ['bridge/requestUserInputAsync',{questions:[{id:'q',question:'Which option?',options:[]}]}],
      ['item/commandExecution/requestApproval',{command:'pwd',availableDecisions:['accept','decline']}],
      ['item/fileChange/requestApproval',{changes:['a'],grantRoot:'/example'}],
      ['item/permissions/requestApproval',{permissions:{fileSystem:{read:['a'],write:[]}}}],
      ['item/plan/requestImplementation',{planContent:'Run the checks'}],
      ['mcpServer/elicitation/request',{computerUse:{app:'Example',persistModes:['session']}}],
    ];
    const reorder=v=>Array.isArray(v)?v.map(reorder):v&&typeof v==='object'
      ?Object.fromEntries(Object.entries(v).reverse().map(([k,a])=>[k,reorder(a)])):v;
    const current=()=>$('approvals').firstElementChild;
    const action=()=>current().querySelector('button.primary');
    for(const [method,params] of requests){
      let resolve,writes=0;
      const card={id:method,supported:true,method,params};
      api=()=>{writes++;return new Promise(done=>{resolve=done;});};
      renderApprovals([card]);
      if(params.questions)current().querySelector('textarea').value='yes';
      const original=current();
      action().click();
      renderApprovals([reorder(card)]);
      const same=current()===original,guarded=action().disabled;
      currentId='other';renderApprovals([card]);
      const isolated=!action().disabled;
      currentId='approval-fixture';renderApprovals([card]);
      const reopened=action().disabled;
      resolve({status:'accepted'});await new Promise(done=>setTimeout(done,5));
      renderApprovals([reorder(card)]);
      const accepted=current().replyStatus==='accepted'&&action().disabled;
      action().click();
      rows.push({method,same,guarded,isolated,reopened,accepted,writes});
    }
    return rows;
  });
  for(const row of rows)expect(row,row.method).toMatchObject({same:true,guarded:true,isolated:true,reopened:true,accepted:true,writes:1});
});

test('changed question text, option order or account never inherits an earlier draft',async({page})=>{
  const results=await page.evaluate(()=>{
    const results=[],opts=[{label:'A'},{label:'B'}];
    const show=(question,options)=>renderApprovals([{id:'same',method:'bridge/requestUserInputAsync',supported:true,
      params:{questions:[{id:'q',question,options}]}}]);
    const field=()=>$('approvals').querySelector('textarea');
    show('First',opts);field().value='old';show('Second',opts);
    results.push($('approvals').querySelector('legend').textContent,field().value);
    field().value='second';show('Second',opts.slice().reverse());results.push(field().value);
    field().value='third';codexDraftScope={account:'other'};show('Second',opts.slice().reverse());
    results.push(field().value);
    return results;
  });
  expect(results).toEqual(['Second','','','']);
});

test('a confirmed answer retires just its card without waiting for history, receipt alone stays locked',async({page})=>{
  await page.evaluate(()=>{
    chatTimeline={sync:{afterWrite:()=>new Promise(()=>{})}};
    api=async(_,body)=>{sent.push(body);return {status:'accepted',answerState:body.requestId==='a'?'answered':'received'};};
    renderApprovals(['a','b'].map(id=>({id,method:'bridge/requestUserInputAsync',supported:true,
      params:{questions:[{id,question:'Test '+id,options:[{label:'Yes'}]}]}})));
  });
  for(const id of ['b','a']){
    const card=page.locator('#approvals [data-request='+id+']');
    await card.locator('select').selectOption({label:'Yes'});
    await card.locator('button.primary').click();
  }
  await expect(page.locator('#approvals [data-request=a]')).toHaveCount(0);
  const waiting=page.locator('#approvals [data-request=b]');
  await expect(waiting.locator('button.primary')).toBeDisabled();
  await expect(waiting.getByRole('status')).toHaveText('桌面已收到回复');
  expect(await page.evaluate(()=>sent.length)).toBe(2);
});
test('a lost command receipt offers a read only check and respects a second device response',async({page})=>{
  await page.evaluate(()=>{
    window.writes=0;window.reads=0;
    api=async()=>{writes++;throw new TypeError('interrupted');};
    chatTimeline={sync:{readChange:async()=>{reads++;renderApprovals([]);return true;}}};
    renderApprovals([{id:'command',method:'item/commandExecution/requestApproval',supported:true,params:{command:'pwd'}}]);
  });
  await page.locator('#approvals .primary').click();
  const check=page.locator('[data-action=check-reply]');
  await expect(check).toBeVisible({timeout:1000});
  await check.click();
  await expect(page.locator('#approvals .approval')).toHaveCount(0);
  expect(await page.evaluate(()=>[writes,reads])).toEqual([1,1]);
});
