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
  await expect(card.getByRole('button',{name:'发送',exact:true})).toBeDisabled();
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
