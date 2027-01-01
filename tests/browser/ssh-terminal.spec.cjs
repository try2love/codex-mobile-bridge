'use strict';
const {transferTest,expect}=require('./transfer-gateway.cjs');
const test=transferTest({terminalSsh:true});

test('original SSH terminal retains its shell across browser transport reconnect and closes explicitly',async({page,context,transfer},info)=>{
  const {origin,thread}=transfer;
  const polling=info.project.name.endsWith('-narrow');
  if(polling)await context.addInitScript(()=>{window.WebSocket=undefined;});
  await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.goto(origin);
  await page.locator('#username').fill('fixture');
  await page.locator('#password').fill('session-transfer-test-only');
  await page.locator('#login-button').click();
  await page.locator('#sessions .session').first().click();
  await page.waitForFunction(()=>!!window.BridgeWorkbench?.current);
  await page.evaluate(async thread=>{
    BridgeWorkbench.open(thread,'remote:terminal');
    await BridgeWorkbench.terminal();
  },thread);
  const ready=()=>page.waitForFunction(polling=>{
    const panel=BridgeWorkbench.current.files.find(tab=>tab.id==='terminal')?.terminal;
    return panel?.running&&(polling||panel.duplexReady);
  },polling);
  await ready();
  const original=await page.evaluate(()=>{
    const panel=BridgeWorkbench.current.files.find(tab=>tab.id==='terminal').terminal;
    panel.enqueue('fixture input\r');
    return panel.id;
  });
  await expect(page.locator('.wb-terminal-shell-location')).toContainText('/remote/project');
  await page.waitForFunction(()=>{
    const panel=BridgeWorkbench.current.files.find(tab=>tab.id==='terminal').terminal;
    return !panel.operations.length&&panel.term.buffer.active.getLine(0)?.translateToString(true).includes('remote 中文🙂');
  });
  if(!polling){
    await page.evaluate(()=>{
      const panel=BridgeWorkbench.current.files.find(tab=>tab.id==='terminal').terminal;
      window.previousTerminalSocket=panel.duplex;panel.duplex.close();
    });
    await page.waitForFunction(()=>{
      const panel=BridgeWorkbench.current.files.find(tab=>tab.id==='terminal').terminal;
      return panel.duplex!==window.previousTerminalSocket&&panel.duplexReady;
    });
    const rejected=await page.evaluate(()=>new Promise(resolve=>{
      const panel=BridgeWorkbench.current.files.find(tab=>tab.id==='terminal').terminal;
      const socket=new WebSocket(panel.duplex.url,['terminal.v1','wrong-csrf']);
      socket.onopen=()=>{socket.close();resolve(false);};socket.onclose=()=>resolve(true);
    }));
    expect(rejected).toBe(true);
  }
  const closed=await page.evaluate(async original=>{
    const workbench=BridgeWorkbench,panel=workbench.current.files.find(tab=>tab.id==='terminal').terminal;
    if(panel.id!==original)throw Error('Terminal UUID changed');
    const url=panel.url('&id='+original+'&after=0&waitMs=0');
    workbench.close('terminal');
    for(let i=0;i<100;i++){
      const state=await workbench.request(url);
      if(!state.running)return {host:state.host,mode:state.mode,output:state.output};
      await new Promise(resolve=>setTimeout(resolve,50));
    }
    throw Error('Terminal did not close');
  },original);
  expect(closed).toEqual({host:'remote:terminal',mode:'pty',output:'remote 中文🙂'});
});

test('original SSH command panel sends once, follows output and stops at the current cursor',async({page,context,transfer})=>{
  const {origin,thread}=transfer;
  await context.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.goto(origin);
  await page.locator('#username').fill('fixture');
  await page.locator('#password').fill('session-transfer-test-only');
  await page.locator('#login-button').click();
  await page.locator('#sessions .session').first().click();
  await page.waitForFunction(()=>!!window.BridgeWorkbench?.current);
  await page.evaluate(async thread=>{
    const workbench=BridgeWorkbench;workbench.open(thread,'remote:terminal');
    await BridgeFeatures.load('terminal');
    const session=workbench.current,tab={id:'command-terminal',name:'终端',body:workbench.node('div','wb-terminal')};
    session.files.push(tab);tab.terminal=new CommandTerminalPanel(workbench,session,tab);workbench.select(tab.id);
  },thread);
  await expect(page.locator('.wb-terminal-location')).toContainText('/remote/project');
  const input=page.getByRole('textbox',{name:'终端命令'});
  await input.fill('fixture command');
  await page.getByRole('button',{name:'运行 ↵',exact:true}).click();
  await expect(page.locator('.wb-terminal-output')).toContainText('command 中文🙂');
  const id=await page.evaluate(()=>BridgeWorkbench.current.files.find(tab=>tab.id==='command-terminal').terminal.id);
  await page.getByRole('button',{name:'停止',exact:true}).click();
  await expect(page.locator('.wb-terminal-output')).toContainText('stopped');
  await expect(page.getByRole('button',{name:'运行 ↵',exact:true})).toBeEnabled();
  const result=await page.evaluate(()=>{
    const panel=BridgeWorkbench.current.files.find(tab=>tab.id==='command-terminal').terminal;
    return {id:panel.id,running:panel.running,output:panel.output};
  });
  expect(result).toEqual({id,running:false,output:'command 中文🙂\nstopped\n'});
});
