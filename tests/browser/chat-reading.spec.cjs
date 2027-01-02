'use strict';
const {test,expect}=require('@playwright/test');

test.beforeEach(async({page,context,baseURL})=>{
  await context.route('**/*',route=>new URL(route.request().url()).origin===baseURL?route.continue():route.abort());
  await page.goto('/?case=success');await page.waitForFunction(()=>document.getElementById('bootstrap-status')?.hidden);
  await page.evaluate(async()=>{await BridgeFeatures.load('chat');BridgeUpdates.suspend();});
});
async function mount(page,{cached=true,long=false,savedBody=false,native=false}={}){
  await page.evaluate(async({cached,long,savedBody,native})=>{
    document.getElementById('login').hidden=true;document.getElementById('app').hidden=false;
    document.getElementById('welcome').hidden=true;document.getElementById('chat').hidden=false;document.getElementById('app').classList.add('chat-open');
    workbench.open('reading-fixture','local',{cwd:'/fixture'});
    const f=window.readingFixture={calls:[],status:[]},container=document.getElementById('messages');container.replaceChildren();
    const row=(key,role,text,extra={})=>({key,id:key,version:'v1',role,text,turnId:'turn',turnStatus:'completed',phase:role==='assistant'?'final_answer':undefined,...extra});
    f.complete='## 完整回复\n\n'+Array.from({length:160},(_,i)=>`第 ${i+1} 段：保留长回复的完整内容和阅读位置。`).join('\n\n')+'\n\nFULL_REPLY_END';
    f.rows=[row('input','user','请展示完整内容。'),row('reply','assistant',long?f.complete.slice(0,100):'缓存里的完整回答。',{truncated:long,detailCursor:'reply'})];
    f.page={index:f.rows,rows:f.rows,files:[],turns:[],meta:{requests:[],connected:true},hasMore:false};
    f.initial=new Promise(resolve=>{f.release=()=>resolve({page:f.page});f.fail=()=>resolve({error:Error('fixture offline')});});
    await BridgeChatSyncCache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'reading-fixture'});
    const target={scope:BridgeChatSync.scope('codex','local','reading-fixture'),url:'/fixture/sync',authorized:()=>true,request:async url=>{
      const query=new URL(url,location.href).searchParams;f.calls.push(Object.fromEntries(query));
      if(query.get('mode')==='body'){
        if(f.bodyGate)await f.bodyGate;
        const offset=Number(query.get('offset')),chars=Array.from(f.complete),end=Math.min(chars.length,offset+1600);
        return {key:'reply',version:'v1',offset,text:chars.slice(offset,end).join(''),next:end===chars.length?null:end,files:[]};
      }
      return f.page;
    }};
    if(savedBody){
      const body={key:'reply',version:'v1',offset:0,text:f.complete,next:null,files:[]};
      await BridgeChatSyncCache.write(target.scope,'recent',{},f.page);
      await BridgeChatSyncCache.write(target.scope,'body',{key:'reply',version:'v1',offset:0},body);
      if(native){
        window.CodexBridgeNativeOffline={request:async event=>event.type==='read'&&event.body?{body}:{clearRevision:0,recordPages:1}};
        BridgeChatSyncCache.nativeReady=Promise.resolve({recordPages:1});
      }
    }
    f.timeline=new ChatTimeline({url:action=>'/fixture/'+action+'?id=fixture',request:target.request,
      renderMeta(){},renderText:(node,text,files,fullText)=>renderMarkdown(node,text,files,file=>f.timeline.fileUrl(file),{fullText}),
      status:text=>f.status.push(text),syncTarget:target,
      initialSync:{promise:f.initial,preview:cached?Promise.resolve(f.page):null,mayPreview:()=>true,valid:()=>true,close(){},cancel(){}}});
    // No real Agent, notification, send, owner activation or draft persistence.
    document.getElementById('message').value='保留这份未发送草稿';
    f.start=f.timeline.start();
  },{cached,long,savedBody,native});
}

test('reopening the retained Codex view primes only the selected model on reading intent',async({page})=>{
  await mount(page,{cached:false});
  const voice='pack:user:'+'a'.repeat(32);
  await page.evaluate(async voice=>{
    const f=readingFixture;
    f.openings=[];
    window.BridgeReaderVoices={...BridgeReaderVoices,resolve:()=>voice};
    window.BridgeDeviceReading={prime:(...args)=>f.openings.push(args),play:()=>f.openings.push('played')};
    f.release();await f.start;
    currentId='reading-fixture';currentHost='local';chatTimeline=f.timeline;clientNavigation.provider='codex';
    state={id:currentId,connected:true,status:'idle',requests:[],access:{source:'desktop',canSend:true}};
  },voice);
  const openings=()=>page.evaluate(()=>readingFixture.openings);
  await page.evaluate(async()=>{
    const f=readingFixture;
    f.reads=f.calls.length;
    $('app').classList.remove('chat-open');
    await openChat(currentId,currentHost,{fromList:true});
  });
  await page.waitForTimeout(550);
  expect(await openings()).toEqual([]);
  await page.locator('#messages .message-speak').dispatchEvent('pointerdown',{isPrimary:true,button:0});
  expect(await openings()).toEqual([[voice]]);
  expect(await page.evaluate(()=>readingFixture.calls.length-readingFixture.reads)).toBe(0);
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
});

test('only a local send receipt returns Codex to the latest progress, once',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(async()=>{
    const f=readingFixture;
    f.rows[1].text=Array(55).fill('之前的回复').join('\n\n');
    f.release();await f.start;
    currentId='reading-fixture';currentHost='local';chatTimeline=f.timeline;clientNavigation.provider='codex';
    state={id:currentId,connected:true,status:'idle',requests:[],access:{source:'desktop',canSend:true}};
    $('message').disabled=false;attachments.setLocked(false);composerToolbar.requestSync();
    f.incoming=(role,text)=>{
      const key='item-'+f.rows.length;
      f.rows.push({id:key,key,role,text,version:'v1',turnId:key,turnStatus:'completed'});
      f.timeline.sync.accept(f.page);
    };
    f.sent=0;
    api=async url=>{
      if(!String(url).includes('/send?'))throw Error('unexpected request');
      f.sent++;return {status:'accepted'};
    };
  });
  const top=()=>page.locator('#timeline').evaluate(el=>el.scrollTop);
  const gap=()=>page.locator('#timeline').evaluate(el=>el.scrollHeight-el.clientHeight-el.scrollTop);
  await expect.poll(gap).toBeLessThan(2);
  await page.locator('#timeline').evaluate(el=>el.scrollTop=300);
  await page.waitForFunction(()=>!readingFixture.timeline.following);
  const before=await top();
  await page.evaluate(()=>readingFixture.incoming('user','来自电脑的消息'));
  expect(Math.abs(await top()-before)).toBeLessThan(3);
  await page.evaluate(async()=>{
    const send=api;
    api=async()=>{
      $('timeline').dispatchEvent(new PointerEvent('pointerdown'));
      return {status:'accepted'};
    };
    $('message').value='等待回执时继续看历史';$('message').dispatchEvent(new Event('input',{bubbles:true}));
    await $('composer').onsubmit({preventDefault(){}});
    api=send;
  });
  expect(Math.abs(await top()-before)).toBeLessThan(3);
  await page.evaluate(async()=>{
    $('message').value='手机里的新消息';$('message').dispatchEvent(new Event('input',{bubbles:true}));
    await $('composer').onsubmit({preventDefault(){}});
    readingFixture.incoming('user','手机里的新消息');
  });
  expect(await page.evaluate(()=>readingFixture.sent)).toBe(1);
  await expect.poll(gap).toBeLessThan(2);
  await page.locator('#timeline').evaluate(el=>el.scrollTop-=36);
  await page.waitForFunction(()=>!readingFixture.timeline.following);
  const reading=await top();
  await page.evaluate(()=>readingFixture.incoming('assistant','新的回复'));
  expect(Math.abs(await top()-reading)).toBeLessThan(3);
});

test('notification detail consumes its completion before returning to a stale activity list',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(()=>{
    const f=readingFixture;
    currentId='reading-fixture';currentHost='local';clientNavigation.provider='codex';chatTimeline=f.timeline;
    f.timeline.onReady=reportVisibleChat;
    f.page.meta.status='idle';
    f.activity={id:currentId,host:currentHost,connected:true,status:'active',turnId:'turn',turnStatus:'inProgress'};
    sessionActivity.update([f.activity]);
    const button=document.createElement('button');button.className='session';button.dataset.id=currentId;button.dataset.host=currentHost;
    button.innerHTML='<strong>通知进入的聊天</strong>';$('sessions').replaceChildren(button);renderActivity();
  });
  await expect(page.locator('#sessions .session-indicator.running')).toHaveCount(1);
  await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  await expect(page.locator('#messages')).toContainText('缓存里的完整回答。');
  await page.evaluate(()=>{
    // The notification route never populated the activity list's terminal state.
    // This is the first list refresh after leaving the displayed conversation.
    $('app').classList.remove('chat-open');
    sessionActivity.update([{...readingFixture.activity,status:'idle',turnStatus:'completed'}]);renderActivity();
  });
  await expect(page.locator('#sessions .session-indicator')).toHaveCount(0);
  await page.evaluate(()=>{
    sessionActivity.update([{...readingFixture.activity,status:'idle',turnId:'next-unseen-turn',turnStatus:'completed'}]);renderActivity();
  });
  await expect(page.locator('#sessions .session-indicator.completed')).toHaveCount(1);
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
});

test('late native archive readiness shows saved content while the selected chat is still refreshing',async({page})=>{
 await mount(page,{cached:false});
 await page.evaluate(async()=>{
  const f=readingFixture,previous=f.timeline;previous.dispose();f.release();await f.start;
  let ready=false;
  window.CodexBridgeNativeOffline={request:async event=>{
    if(!ready)throw Error('Native archive unavailable');
    if(event.type==='read')return {page:{recordPage:1,rows:f.rows.map((row,i)=>({...row,order:i})),turns:[],syncedAt:Date.now()}};
    return {recordPages:1,clearRevision:'0',tombstones:{}};
  }};
  await BridgeChatSyncCache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'late-native-document'});
  await BridgeChatSyncCache.nativeReady;
  ready=true;await BridgeChatSyncCache.nativeChanged();
  const target={...previous.sync.target,scope:BridgeChatSync.scope('codex','local','reading-fixture'),
    request:()=>new Promise(resolve=>f.releaseNetwork=()=>resolve(f.page))};
  document.getElementById('messages').replaceChildren();
  f.timeline=new ChatTimeline({url:action=>'/fixture/'+action,request:target.request,renderMeta(){},renderText:renderMarkdown,status(){},
    syncTarget:target,initialSync:BridgeChatSync.begin(target,()=>true)});
  f.start=f.timeline.start();
 });
 await expect(page.locator('#messages')).toContainText('缓存里的完整回答。');
 await expect(page.locator('.chat-reading-feedback')).toContainText('正在刷新');
 await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
 await page.evaluate(async()=>{readingFixture.releaseNetwork();await readingFixture.start;});
 await expect(page.locator('#messages')).toContainText('缓存里的完整回答。');
});

test('Codex folds follow running steps and retain manual reading across reconnect and completion',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(()=>{
    const settings=BridgeAppearance.get();
    for(const layout of ['narrow','wide'])Object.assign(settings.chatLayouts[layout],{processDefault:'running',runningDetails:'active'});
    BridgeAppearance.commit(settings);
    const f=readingFixture;
    const rows=[{key:'ask',role:'user',text:'检查构建。'},{key:'unknown',role:'activity',kind:'step',text:'检查环境'},
      {key:'live',role:'activity',kind:'commandExecution',status:'inProgress',text:'pwd'},
      {key:'past',role:'activity',kind:'commandExecution',status:'completed',text:'ls'}];
    f.show=(cached,finished=false)=>{
      const items=finished?[...rows,{key:'answer',role:'assistant',phase:'final_answer',text:'构建完成。'}]:rows;
      const data=items.map((row,order)=>({...row,turnId:'build',id:row.key,version:'v1',order}));
      f.timeline.sync.accept({index:data,rows:data,turns:[{id:'build',status:finished?'completed':'inProgress'}],files:[],meta:{requests:[]}},{cached});
    };
    f.show(false);
  });
  const root=page.locator('#messages'),turn=root.locator('.chat-turn-completion');
  const live=root.locator('[data-key=live]'),past=root.locator('[data-key=past]');
  await expect(live).toHaveAttribute('open');await expect(root.locator('[data-key=unknown]')).not.toHaveAttribute('open');
  await past.locator('summary').first().click();await expect(past).toHaveAttribute('open');
  await turn.click();await expect(turn).toHaveAttribute('aria-expanded','false');
  await page.evaluate(()=>{readingFixture.show(true);readingFixture.show(false);});
  await expect(turn).toHaveAttribute('aria-expanded','false');
  await turn.click();await expect(past).toHaveAttribute('open');
  await page.evaluate(()=>{
    const f=readingFixture;f.timeline.following=true;
    const range=document.createRange();range.selectNodeContents(document.querySelector('[data-key=live] .activity-body'));
    const selection=getSelection();selection.removeAllRanges();selection.addRange(range);f.show(false,true);
  });
  await expect(turn).toHaveAttribute('aria-expanded','true');
  await expect(root.locator('[data-key=answer]')).toContainText('构建完成');
  expect(await turn.evaluate(n=>n.__chatRetained)).toBe(true);
  await expect(live).toHaveAttribute('open');
  await page.evaluate(()=>{getSelection().removeAllRanges();readingFixture.timeline.collapseRetained();});
  await expect(turn).toHaveAttribute('aria-expanded','true');
  await expect(live).not.toHaveAttribute('open');await expect(past).toHaveAttribute('open');
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
});

test('a streaming final reply cannot freeze the active turn or a later expanded wait',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(()=>{
    const f=readingFixture,s=f.timeline.sync,settings=BridgeAppearance.get();
    for(const layout of ['narrow','wide'])Object.assign(settings.chatLayouts[layout],{processDefault:'open',runningGroupsOpen:true});
    BridgeAppearance.commit(settings);
    const now=f.now=Date.now();Date.now=()=>f.now;
    const ask={key:'ask',role:'user',text:'核对进度',originalQuestion:true};
    const reply={key:'reply',role:'assistant',phase:'final_answer',text:'正在检查',timestamp:now};
    const wait={key:'wait',role:'activity',kind:'commandExecution',text:'sleep 120',status:'inProgress',
      sleep:{durationMs:120000,startedAt:now-10000,running:true}};
    f.paint=(rows,done=false,dated=true)=>{
      const data=rows.map((row,order)=>({turnId:'turn',order,version:'v1',...row}));
      const turn={id:'turn',startedAt:now-233000,status:done?'completed':'inProgress',...(done&&dated?{completedAt:now+13000}:{})};
      s.accept({index:data,rows:data,turns:[turn],files:[],meta:{connected:true,requests:[]}});
    };
    s.clearWindow();f.paint([ask,wait]);
    f.advance=()=>f.paint([ask,reply,wait]);
    f.finish=dated=>f.paint([ask,reply,wait],true,dated);
    f.control=document.querySelector('#messages .chat-turn-locator');f.reads=f.calls.length;
  });
  const clock=page.locator('#messages .chat-turn-locator'),step=page.locator('#messages [data-key=wait] .chat-activity-text');
  await expect(clock).toHaveText('用时 3 分钟 53 秒');
  await expect(step).toContainText('剩余 1分50秒');
  await step.click();
  const body=page.locator('#messages [data-key=wait] .chat-activity-detail');
  await expect(body).toBeVisible();
  await expect(body).toContainText('sleep 120');
  await page.evaluate(()=>{const f=readingFixture;f.advance();f.now+=12000;});
  // Let the real foreground timer run without dispatching a visibility or network event.
  await expect(clock).toHaveText('用时 4 分钟 5 秒',{timeout:3000});
  await expect(step).toContainText('剩余 1分38秒');
  await expect(body).toBeVisible();
  expect(await clock.evaluate(n=>n===readingFixture.control&&n.nextElementSibling?.dataset.key==='reply'&&
    readingFixture.calls.length===readingFixture.reads)).toBe(true);
  // Older providers may report the terminal state before its timestamp.
  await page.evaluate(()=>readingFixture.finish(false));
  await expect(clock).toHaveCount(0);
  await expect(step).not.toContainText('剩余');
  await page.evaluate(()=>{readingFixture.finish(true);readingFixture.now+=60000;document.dispatchEvent(new Event('visibilitychange'));});
  await expect(page.locator('#messages .chat-turn-completion')).toHaveText('已完成，用时 4 分钟 6 秒');
  await expect(step).not.toContainText('剩余');
});

test('unscoped trailing rows do not stop parallel waits or restart an older turn',async({page})=>{
  await mount(page,{cached:false});
  const samples=await page.evaluate(()=>{
    const f=readingFixture,s=f.timeline.sync,settings=BridgeAppearance.get();
    for(const layout of ['narrow','wide'])Object.assign(settings.chatLayouts[layout],{processDefault:'open',runningGroupsOpen:true});
    BridgeAppearance.commit(settings);
    const now=f.now=Date.now();Date.now=()=>f.now;
    const wait=(key,durationMs)=>({key,role:'activity',kind:'commandExecution',status:'inProgress',text:'sleep '+durationMs/1000,
      sleep:{durationMs,startedAt:now,running:true}});
    const tick=turnId=>{
      const rows=[{key:'ask',role:'user',text:'等待中'},wait('a',90000),wait('b',60000),
        {key:'notice',turnId,role:'activity',text:'状态更新',turnCompletionKnown:false}].map((r,order)=>({turnId:'live',version:'v1',order,...r}));
      s.accept({rows,index:rows,turns:[{id:'live',status:'inProgress',startedAt:now-6000}],files:[],meta:{connected:true,requests:[]}});
      f.now+=1000;document.dispatchEvent(new Event('visibilitychange'));
      return ['.chat-turn-locator','[data-key=a] .chat-activity-text','[data-key=b] .chat-activity-text']
        .map(selector=>document.querySelector('#messages '+selector).textContent);
    };
    s.clearWindow();return [tick('history'),tick(undefined),tick('next')];
  });
  expect(samples[0]).toEqual(['用时 7 秒','等待 1分钟30秒 · 剩余 1分29秒','等待 1分钟 · 剩余 59秒']);
  expect(samples[1]).toEqual(['用时 8 秒','等待 1分钟30秒 · 剩余 1分28秒','等待 1分钟 · 剩余 58秒']);
  expect(samples[2]).toEqual(['用时 8 秒','等待 1分钟30秒','等待 1分钟']);
});

test('native sleep ticks locally through network loss and foreground return without opening a process page',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(()=>{
    const f=readingFixture,s=f.timeline.sync,settings=BridgeAppearance.get();
    for(const layout of ['narrow','wide'])settings.chatLayouts[layout].processDefault='closed';
    BridgeAppearance.commit(settings);
    f.now=Date.now();Date.now=()=>f.now;
    const start=f.now-5000,sleep={durationMs:90000,startedAt:start,running:true};
    f.project=(state='inProgress',cached=false,wait=sleep)=>{
      const group={key:'pg',order:1,version:wait?'wait':'awake',processCursor:'pg',sleep:wait};
      const question={key:'ask',turnId:'live',version:'q',order:0,role:'user',text:'请等待。',originalQuestion:true};
      const data=[question,{...group,kind:'processPage',role:'activity',turnId:'live',text:''}];
      const turn={id:'live',status:state,startedAt:start-60000,processes:[group]};
      s.accept({rows:data,index:data,turns:[turn],files:[],meta:{requests:[]}},{cached});
    };
    s.clearWindow();f.project();
    f.advance=(ms,event)=>{f.now+=ms;window.dispatchEvent(new Event(event));};
    f.control=document.querySelector('#messages .chat-turn-completion');f.reads=f.calls.length;
  });
  const turn=page.locator('#messages .chat-turn-completion');
  await expect(turn).toHaveText('用时 01:05 · 等待 1分钟30秒 · 剩余 1分25秒');
  await expect(turn).toHaveAttribute('aria-expanded','false');
  await page.evaluate(()=>{
    Object.defineProperty(navigator,'onLine',{value:false,configurable:true});
    readingFixture.advance(21000,'offline');
  });
  await expect(turn).toHaveText('用时 01:26 · 等待 1分钟30秒 · 预计剩余 1分04秒');
  await page.evaluate(()=>{
    window.BridgeChatForeground=false;readingFixture.advance(0,'bridge-chat-foreground');
    readingFixture.advance(43500,'offline');
  });
  await expect(turn).toHaveText('用时 01:26 · 等待 1分钟30秒 · 预计剩余 1分04秒');
  await page.evaluate(()=>{window.BridgeChatForeground=true;readingFixture.advance(0,'bridge-chat-foreground');});
  await expect(turn).toHaveText('用时 02:09 · 等待 1分钟30秒 · 预计剩余 21秒');
  await page.evaluate(()=>readingFixture.advance(30000,'offline'));
  await expect(turn).toHaveText('用时 02:39 · 等待 1分钟30秒 · 等待时间已到 · 待同步');
  expect(await turn.evaluate(node=>node===readingFixture.control&&readingFixture.calls.length===readingFixture.reads)).toBe(true);
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
  // A route returning is not proof of the gateway identity. Delay the
  // synthetic auth receipt until after the offline estimate is checked.
  let confirm;
  const receipt=new Promise(resolve=>{confirm=resolve;});
  await page.route('**/api/auth',async route=>{
    await receipt;
    await route.fulfill({json:{authenticated:true,sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)}}});
  });
  await page.evaluate(()=>{delete navigator.onLine;readingFixture.advance(0,'online');});
  await expect(turn).toContainText('待同步');
  confirm();
  await page.waitForFunction(()=>!OfflineChatReader.enabled);
  await page.evaluate(()=>{
    readingFixture.project('inProgress',false,null);
  });
  await expect(turn).toHaveText('用时 2 分钟 39 秒');
  await page.evaluate(()=>readingFixture.project('interrupted',false,null));
  await expect(turn).toHaveText('已停止');
  await expect(turn).not.toHaveClass(/chat-turn-locator/);
});

test('an actual browser network cut keeps the English elapsed and sleep clocks local',async({page,context})=>{
  await mount(page,{cached:false});
  await page.evaluate(()=>{
    const f=readingFixture,s=f.timeline.sync,settings=BridgeAppearance.get();
    for(const layout of ['narrow','wide'])settings.chatLayouts[layout].processDefault='closed';
    BridgeAppearance.commit(settings);BridgeI18n.setLanguage('en');
    f.now=Date.now();Date.now=()=>f.now;
    const rows=[{key:'q',turnId:'t',role:'user',text:'Wait',order:0,version:'a'}];
    const wait={key:'p',turnId:'t',role:'activity',kind:'processPage',order:1,processCursor:'p',version:'b',
      sleep:{durationMs:75000,startedAt:f.now-1000,running:true}};
    rows.push(wait);
    s.clearWindow();s.accept({rows,index:rows,turns:[{id:'t',status:'inProgress',startedAt:f.now-65000,processes:[wait]}]});
    f.clockNode=document.querySelector('#messages .chat-turn-completion');f.reads=f.calls.length;
  });
  const turn=page.locator('#messages .chat-turn-completion');
  await expect(turn).toHaveText('Elapsed 01:05 · Waiting 1m 15s · 1m 14s left');
  await context.setOffline(true);
  await page.waitForFunction(()=>!navigator.onLine);
  await page.evaluate(()=>{readingFixture.now+=21000;});
  await expect(turn).toHaveText('Elapsed 01:26 · Waiting 1m 15s · Est. 53s left');
  expect(await turn.evaluate(node=>node===readingFixture.clockNode&&readingFixture.calls.length===readingFixture.reads)).toBe(true);
  await page.evaluate(()=>{readingFixture.timeline.dispose();readingFixture.now+=10000;window.dispatchEvent(new Event('pageshow'));});
  await expect(turn).toHaveText('Elapsed 01:26 · Waiting 1m 15s · Est. 53s left');
});

test('offline sleep reopening estimates only the latest task of a bound gateway, never a retained archive',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(()=>{
    const f=readingFixture,s=f.timeline.sync,settings=BridgeAppearance.get();
    for(const layout of ['narrow','wide'])settings.chatLayouts[layout].processDefault='closed';
    BridgeAppearance.commit(settings);
    const now=Date.now(),start=now-101000;
    f.now=now;Date.now=()=>f.now;
    f.timeline.syncTarget.offline=true;
    f.reopen=(historyOnly,reply=false)=>{
      window.OfflineChatReader={enabled:true,historyOnly};
      const turns=['older','current'].map((id,index)=>({id,status:'inProgress',startedAt:start-30000,
        processes:[{key:'g'+id,processCursor:id,order:index*2+1,version:'v',sleep:{durationMs:3600000,startedAt:start,running:true}}]}));
      const rows=turns.map(({id},i)=>({turnId:id,key:'q'+i,role:'user',order:i*2,version:'q',text:'任务 '+i}));
      if(reply)rows.push({turnId:'current',key:'reply',role:'assistant',phase:'final_answer',order:4,version:'r',text:'仍在等待。'});
      s.clearWindow();s.accept({recordPage:1,rows,index:rows,turns,files:[],meta:{}},{cached:true});
    };
    f.reopen(false);
  });
  const labels=page.locator('#messages .chat-turn-completion');
  await expect(labels.first()).not.toContainText('剩余');
  await expect(labels.last()).toHaveText('用时 02:11 · 等待 1小时 · 预计剩余 58分19秒');
  await page.evaluate(()=>{readingFixture.now+=10000;readingFixture.reopen(false);});
  await expect(labels.last()).toHaveText('用时 02:21 · 等待 1小时 · 预计剩余 58分09秒');
  await page.evaluate(()=>{readingFixture.reopen(false,true);readingFixture.now+=1000;window.dispatchEvent(new Event('offline'));});
  await expect(labels.last()).toHaveText('用时 02:22 · 等待 1小时 · 预计剩余 58分08秒');
  await page.evaluate(()=>{readingFixture.reopen(true,true);readingFixture.now+=80000;window.dispatchEvent(new Event('offline'));});
  await expect(labels.last()).not.toContainText('剩余');
  await expect(labels.last()).not.toContainText('预计');
});

test('cached running input stays above the timer as process pages and live history arrive',async({page})=>{
 await mount(page,{cached:false});
 await page.evaluate(()=>{
  const f=readingFixture,s=f.timeline.sync;s.clearWindow();
  f.question={key:'running-input',version:'v',role:'user',originalQuestion:true,turnId:'running',order:80,text:'执行中的原始输入'};
  f.step={key:'running-step',version:'v',role:'assistant',phase:'commentary',turnId:'running',order:1,text:'正在执行当前任务。'};
  f.turns=[{id:'running',status:'inProgress',startedAt:Date.now()-60000}];
  s.accept({recordPage:1,index:[f.step,f.question],rows:[f.step,f.question],turns:f.turns},{cached:true});
 });
 const order=()=>page.locator('#messages > [data-key]').evaluateAll(nodes=>nodes.map(node=>node.dataset.key));
 expect((await order())[0]).toBe('running-input');
 await expect(page.locator('#messages .chat-turn-locator')).toHaveCount(1);
 await page.evaluate(()=>{
  const f=readingFixture;f.timeline.sync.accept({rows:[f.step,{...f.step,key:'next-step',order:2}],turns:f.turns});
 });
 expect((await order())[0]).toBe('running-input');
 await page.evaluate(async()=>{
  const f=readingFixture;f.page={index:[f.question,f.step],rows:[{...f.question,order:0},f.step],turns:f.turns,meta:{connected:true},files:[]};
  f.release();await f.start;
 });
 expect((await order())[0]).toBe('running-input');
 await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
});

for(const native of [false,true])test((native?'native':'browser')+' saved complete reply paints before network and survives live promotion',async({page})=>{
  await mount(page,{long:true,savedBody:true,native});
  await expect(page.locator('#messages')).toContainText('FULL_REPLY_END');
  expect(await page.evaluate(()=>readingFixture.calls.length)).toBe(0);
  await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  await expect(page.locator('#messages')).toContainText('FULL_REPLY_END');
  expect(await page.evaluate(()=>readingFixture.calls.length)).toBe(0);
  expect(await page.evaluate(()=>{const t=readingFixture.timeline;return t.fullText(t.rows.get('reply').row);})).toBe(await page.evaluate(()=>readingFixture.complete));
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
});

test('slow live updates stay quiet while explicit refresh and failures remain visible',async({page})=>{
  await mount(page);await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  await page.evaluate(()=>{
    const f=readingFixture,s=f.timeline.sync;f.liveReads=0;
    s.target.request=()=>{f.liveReads++;return new Promise(resolve=>{f.releaseLive=()=>resolve(f.page);});};
    f.live=s.readChange();
  });
  await expect.poll(()=>page.evaluate(()=>readingFixture.liveReads)).toBe(1);
  await page.waitForTimeout(350);
  await expect(page.locator('#timeline > .chat-reading-feedback')).not.toHaveClass(/is-visible/);
  await expect(page.locator('#messages')).toContainText('缓存里的完整回答。');
  await page.evaluate(async()=>{readingFixture.releaseLive();await readingFixture.live;});
});

test('cached first screen stays readable under slow refresh and failed retry',async({page},info)=>{
  const errors=[];page.on('pageerror',e=>errors.push(e.message));await mount(page);
  await expect(page.locator('#messages')).toContainText('缓存里的完整回答。');
  const hint=page.locator('#timeline > .chat-reading-feedback');
  await expect(hint.locator('button')).toHaveText('正在刷新…');await expect(hint).toHaveClass(/is-visible/);
  await expect(page.locator('#older')).toBeHidden();
  const before=await page.locator('#messages').evaluate(n=>n.getBoundingClientRect().top);
  await hint.evaluate(n=>Promise.all(n.getAnimations({subtree:true}).map(a=>a.finished)));
  await page.screenshot({path:info.outputPath('cache-refresh.png')});
  await page.evaluate(async()=>{readingFixture.fail();await readingFixture.start;});
  await expect(hint.locator('button')).toHaveText('暂未更新，点击重试');
  await expect(page.locator('#messages')).toContainText('缓存里的完整回答。');
  await hint.getByRole('button').click();await expect(hint).not.toHaveClass(/is-visible/);
  expect(await page.locator('#messages').evaluate(n=>n.getBoundingClientRect().top)).toBeCloseTo(before,0);
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
  expect(await page.locator('#timeline').evaluate(n=>n.scrollWidth<=n.clientWidth+1)).toBe(true);expect(errors).toEqual([]);
});

test('chat diagnostics survive a failed read, show only local state and clear on demand',async({page})=>{
  await mount(page);
  await page.evaluate(async()=>{
    const f=readingFixture;f.fail();await f.start;
    BridgeReadDiagnostics.record('inactive',{provider:'private-account',mode:'private-session'});
    document.getElementById('appearance-dialog').showModal();
  });
  await page.locator('#open-read-diagnostics').click();
  const summary=page.locator('#read-diagnostics-summary');
  await expect(summary).toBeVisible();
  await expect(summary).toContainText('inactive');
  await expect(summary).not.toContainText(/private|保留这份|缓存里的|fixture|\/api/);
  expect(await page.locator('#read-diagnostics-dialog').evaluate(node=>node.scrollWidth<=node.clientWidth+1)).toBe(true);
  await page.locator('#read-diagnostics-clear').click();
  await expect(summary).not.toContainText('inactive');
  await page.evaluate(()=>BridgeReadDiagnostics.record('resume'));
  await page.locator('#read-diagnostics-refresh').click();await expect(summary).toContainText('resume');
  await page.locator('[data-close="read-diagnostics-dialog"]').click();
  await page.evaluate(()=>document.getElementById('appearance-dialog').close());
  await page.locator('.chat-reading-feedback.is-visible button').click();
  await expect(page.locator('.chat-reading-feedback.is-visible')).toHaveCount(0);
  expect(await page.evaluate(()=>BridgeReadDiagnostics.summary())).toContain('retry');
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
});

test('native online reports let the selected chat retry despite a stale WebView offline flag',async({page})=>{
  await mount(page);
  await expect(page.locator('#messages')).toContainText('缓存里的完整回答。');
  await page.evaluate(async()=>{
    const f=readingFixture;f.fail();await f.start;
    window.CodexBridgeNativeOffline={request:async()=>({recordPages:1})};
    window.BridgeChatForeground=true;
    Object.defineProperty(navigator,'onLine',{value:false,configurable:true});
    window.dispatchEvent(new CustomEvent('codexbridge-native-offline-state',{detail:{foreground:true,networkAvailable:true}}));
    f.page.rows[1]={...f.page.rows[1],version:'v2',text:'已取回最新回复。'};
  });
  const hint=page.locator('#timeline > .chat-reading-feedback');
  await expect(hint.locator('button')).toHaveText('暂未更新，点击重试');
  await hint.getByRole('button').click();
  await expect.poll(()=>page.evaluate(()=>readingFixture.calls.map(call=>call.mode))).toEqual(['recent']);
  await expect(page.locator('#messages')).toContainText('已取回最新回复。');
  await expect(hint).not.toHaveClass(/is-visible/);
  expect(await page.evaluate(()=>readingFixture.timeline.sync.watching())).toBe(true);
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
});

test('workbench never remembers the empty opening frame or a moving bottom as a reading position',async({page})=>{
  await mount(page,{cached:false,long:true});
  const empty=await page.evaluate(async()=>{
    const f=readingFixture,session=workbench.current;
    f.remember=()=>{workbench.rememberScroll();return session.chatScroll?.get(session.chatId)??null;};
    const empty=f.remember();
    f.release();await f.start;
    return empty;
  });
  expect(empty).toBeNull();
  await expect(page.locator('#messages')).toContainText('FULL_REPLY_END');
  const result=await page.evaluate(()=>{
    const {remember,timeline:{viewport:v}}=readingFixture;
    const bottom=remember();
    v.scrollTop=0;const history=remember();
    v.scrollTop=v.scrollHeight;const latest=remember();
    return {bottom,history,latest};
  });
  expect(result).toEqual({bottom:null,history:0,latest:null});
});

test('running process backfill never pushes the newest commentary away from the bottom',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(async()=>{
    const f=readingFixture;f.release();await f.start;
    const s=f.timeline.sync;s.clearWindow();
    const step=i=>({role:'assistant',phase:'commentary',key:'step'+i,version:'1',turnId:'live',order:i,text:'Reading step '+i+' … '.repeat(20)});
    s.read=async(mode,params)=>{
      if(mode!=='process')throw Error('unexpected read');
      if(params.before)return new Promise(resolve=>{f.earlier=()=>resolve({rows:[step(0)]});});
      return {rows:Array.from({length:20},(_,i)=>step(i+1)),previous:'first-page'};
    };
    f.refresh=version=>{
      const rows=[{key:'query',turnId:'live',role:'user',text:'检查当前进度'},{key:'steps',turnId:'live',kind:'processPage',role:'activity',version}];
      s.accept({index:rows,rows,files:[],meta:f.page.meta,turns:[{id:'live',status:'inProgress',processes:[{key:'steps',version,processCursor:version}]}]});
    };
    f.position=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>{
      const t=f.timeline;resolve(t.findNode('step20').getBoundingClientRect().bottom-t.viewport.getBoundingClientRect().bottom);
    })));
    f.refresh('v1');
  });
  await page.waitForFunction(()=>!!readingFixture.earlier);
  const loading=await page.evaluate(()=>readingFixture.position());
  const ready=await page.evaluate(()=>{readingFixture.earlier();readingFixture.earlier=null;return readingFixture.position();});
  await page.evaluate(()=>readingFixture.refresh('v2'));
  await page.waitForFunction(()=>!!readingFixture.earlier);
  const refreshed=await page.evaluate(()=>readingFixture.position());
  expect(ready).toBeLessThanOrEqual(1);
  expect(ready).toBeGreaterThan(-200);
  expect(Math.abs(loading-ready)).toBeLessThanOrEqual(1);
  expect(Math.abs(refreshed-ready)).toBeLessThanOrEqual(1);
});

test('refreshing an already visible process keeps commentary and the first step still during backfill',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(async()=>{
    const f=readingFixture;f.release();await f.start;
    const t=f.timeline,s=t.sync;s.clearWindow();
    const row=(key,role,text,extra={})=>({key,role,text,turnId:'live',version:'1',...extra});
    const steps=[row('progress','assistant','已经推送修复。',{phase:'commentary',timestamp:new Date().toISOString()}),
      ...Array.from({length:25},(_,i)=>row('step'+i,'activity','pwd',{kind:'commandExecution'}))];
    s.read=async(mode,params)=>{
      if(mode!=='process')throw Error('unexpected read');
      if(params.before)return new Promise(resolve=>{f.releaseEarlier=()=>{
        f.releaseEarlier=null;resolve({rows:steps.slice(0,-20)});
      };});
      return {rows:steps.slice(-20),previous:steps.at(-20).key};
    };
    f.refresh=version=>{
      const rows=[row('input','user','查看进度'),row('steps','activity','',{kind:'processPage',version})];
      s.accept({rows,index:rows,files:[],meta:f.page.meta,turns:[{id:'live',status:'inProgress',
        processes:[{key:'steps',version,processCursor:version}]}]});
    };
    f.sample=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>{
      const step=t.findNode('step0'),body=step.__chatProcessGroup.__body;
      resolve([t.findNode('progress').querySelector('.message-body').getBoundingClientRect().top,
        step.getBoundingClientRect().top,body.scrollTop,t.viewport.scrollTop]);
    })));
    f.refresh('1');
  });
  const pager=page.locator('#messages .chat-process-page[role=status]');
  await expect(pager).toBeVisible();
  await page.evaluate(()=>readingFixture.releaseEarlier());
  await expect(page.locator('#messages [data-key=progress]')).toBeVisible();
  const before=await page.evaluate(()=>readingFixture.sample());
  await page.evaluate(()=>readingFixture.refresh('2'));
  await page.waitForFunction(()=>!!readingFixture.releaseEarlier);
  const during=await page.evaluate(()=>readingFixture.sample());
  await expect(pager).not.toBeVisible();
  const after=await page.evaluate(()=>{readingFixture.releaseEarlier();return readingFixture.sample();});
  expect(during).toEqual(before);
  expect(after).toEqual(before);
  await expect(page.locator('#messages details.activity')).toHaveCount(25);
});

test('running assistant commentary uses the reply toolbar and reads only its own text',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(async()=>{
    const f=readingFixture;f.release();await f.start;
    f.spoken=[];window.BridgeDeviceReading={play(text){f.spoken.push(text);return ()=>{};}};
    const rows=[{key:'ask',role:'user',text:'查看进度'},{key:'tool',role:'activity',kind:'commandExecution',text:'pwd'},
      {key:'update',role:'assistant',phase:'commentary',text:'已经推送修复。',timestamp:new Date().toISOString()}]
      .map(row=>({...row,turnId:'live',version:'1'}));
    const s=f.timeline.sync;s.clearWindow();
    s.accept({rows,index:rows,files:[],meta:f.page.meta,turns:[{id:'live',status:'inProgress'}]});
  });
  const actions=page.locator('#messages [data-key=update] .message-actions');
  for(const item of ['copy','quote','speak','time'])await expect(actions.locator('.message-'+item)).toBeVisible();
  await expect(page.locator('#messages .message-speak')).toHaveCount(1);
  await actions.locator('.message-speak').click();
  await expect.poll(()=>page.evaluate(()=>readingFixture.spoken)).toEqual(['已经推送修复。']);
});

test('a cache miss has a small initial hint and a quick response never flashes it',async({page})=>{
  await mount(page,{cached:false});const hint=page.locator('#timeline > .chat-reading-feedback');
  await expect(hint.locator('button')).toHaveText('正在加载…');await expect(hint).toHaveClass(/is-visible/);
  await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});await expect(hint).not.toHaveClass(/is-visible/);
  await page.evaluate(()=>readingFixture.timeline.dispose());
  await mount(page,{cached:false});
  await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  await expect(hint).not.toHaveClass(/is-visible/);
});

test('long Codex replies fill all chunks automatically without losing cached content or drafts',async({page},info)=>{
  const errors=[];page.on('pageerror',e=>errors.push(e.message));await mount(page,{long:true});
  await expect(page.locator('#messages')).toContainText('完整回复');
  expect(await page.evaluate(()=>readingFixture.calls.length)).toBe(0,'cached cursors cannot fetch bodies before live verification');
  await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  await expect(page.locator('#messages')).toContainText('FULL_REPLY_END');
  await expect(page.locator('#messages .detail-more:visible')).toHaveCount(0);
  expect(await page.evaluate(()=>readingFixture.calls.filter(c=>c.mode==='body').length)).toBeGreaterThan(2);
  expect(await page.evaluate(()=>readingFixture.timeline.fullText(readingFixture.rows[1]))).toBe(await page.evaluate(()=>readingFixture.complete));
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
  await page.locator('#timeline').evaluate(n=>n.scrollTop=0);await page.screenshot({path:info.outputPath('complete-reply.png')});expect(errors).toEqual([]);
});

async function mountAgent(page,provider){
  await page.evaluate(async provider=>{
    const root=document.createElement('div');root.className='app';root.dataset.agentReading='';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:20';document.body.append(root);
    const f=window.agentReading={provider,calls:[]},select=document.createElement('select');
    f.bodyGate=new Promise(resolve=>{f.releaseBody=resolve;});
    f.text='完整模型输出\n\n'+Array(100).fill('长回复应自动显示，保留中文与🧭。').join('\n\n')+'\n\nAGENT_REPLY_END';
    const row={id:'reply',key:'reply',version:'v1',role:'assistant',phase:'final_answer',text:f.text.slice(0,80),truncated:true,detailCursor:'reply',order:0};
    f.page={index:[row],rows:[row],turns:[],files:[],session:{id:'fixture',title:'独立阅读测试',status:'idle'},connected:true,capabilities:{send:false}};
    const view=f.view=new DesktopSessionsView({root,select,notify(){},onSelect(){},csrf:()=>'',onUnauthorized(){},request:async url=>url.includes('/detail')?{session:{id:'fixture',title:'独立阅读测试'},messages:[],connected:true}:{sessions:[],connected:true}});
    view.setClientStates([{id:provider,name:provider,enabled:true,connected:true,historyAvailable:true}]);await view.choose(provider);view.prepareChat('fixture');
    view.input.value='保留 Agent 草稿';view.readFeedback=BridgeChatReading.feedback({viewport:view.messages,hasContent:()=>!!view.historyMessages?.length,retry(){}});
    const promise=new Promise(resolve=>{f.release=()=>resolve({page:f.page});});
    await BridgeChatSyncCache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'reading-fixture'});
    const target={scope:BridgeChatSync.scope(provider,'local','fixture'),url:'/fixture/sync',provider,authorized:()=>true,request:async url=>{
      const q=new URL(url,location.href).searchParams,offset=Number(q.get('offset'));f.calls.push({mode:q.get('mode'),offset});
      if(offset===0)await f.bodyGate;
      if(f.parts)return f.parts.get(offset);
      const chars=Array.from(f.text),end=Math.min(chars.length,offset+900);
      return {key:'reply',version:'v1',offset,text:chars.slice(offset,end).join(''),next:end===chars.length?null:end,files:[]};
    }};
    f.target=target;
    f.start=view.startHistorySync(target,{promise,preview:Promise.resolve(f.page),valid:()=>true,mayPreview:()=>true,close(){},cancel(){}},()=>true,view.generation,view.detailRevision);
  },provider);
}

for(const provider of ['codex','deepseek'])test(provider+' shares long answer chunks with the speaker while the body is loading',async({page})=>{
  if(provider==='codex')await mount(page,{cached:false,long:true});
  else await mountAgent(page,provider);
  await page.evaluate(async()=>{
    const f=window.longSpeaker=window.readingFixture||window.agentReading;
    f.bodyGate=new Promise(resolve=>{f.releaseBody=resolve;});
    f.offsets=()=>f.calls.filter(c=>c.mode==='body').map(c=>Number(c.offset));
    f.spoken=[];
    window.BridgeDeviceReading={play(text){f.spoken.push(text);return ()=>{};}};
    f.release();await f.start;
  });
  await page.waitForFunction(()=>longSpeaker.offsets().length);
  await page.locator(provider==='codex'?'#messages .message-speak':'[data-agent-reading] .message-speak').click();
  expect(await page.evaluate(()=>[longSpeaker.spoken,longSpeaker.offsets()])).toEqual([[],[0]]);
  await page.evaluate(()=>longSpeaker.releaseBody());
  await expect(page.locator('.reading-strip')).toHaveCount(1);
  const count=await page.evaluate(()=>{
    const f=longSpeaker;
    const offsets=f.offsets();
    return [offsets.length,new Set(offsets).size,f.spoken.length];
  });
  expect(count[0]).toBeGreaterThan(1);
  expect(count).toEqual([count[0],count[0],1]);
  await page.getByRole('button',{name:'停止朗读'}).click();
});

for(const provider of ['codex','claude'])test(provider+' keeps the chosen reading position across a hidden viewport scroll',async({page})=>{
  if(provider==='codex')await mount(page,{cached:false,long:true});
  else await mountAgent(page,provider);
  await page.evaluate(async()=>{
    const f=window.reopen=window.readingFixture||window.agentReading;
    f.releaseBody?.();f.release();await f.start;
    f.viewport=(f.timeline||f.view.syncTimeline).viewport;
    f.frames=()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(done)));
    f.show=async()=>{
      const v=f.viewport;
      v.style.display='none';await f.frames();
      v.style.removeProperty('display');
      // A restored WebKit scroll can precede the first visible resize.
      v.scrollTop-=166;v.dispatchEvent(new Event('scroll'));
      await f.frames();
    };
  });
  await page.waitForFunction(()=>reopen.viewport.textContent.includes('REPLY_END'));
  const result=await page.evaluate(async()=>{
    const f=reopen,v=f.viewport;
    await f.frames();const bottom=v.scrollHeight-v.clientHeight;
    await f.show();const restored=v.scrollTop;
    v.scrollTop=Math.round(bottom/2);await f.frames();
    const history=v.scrollTop;await f.show();
    return {bottom,restored,history,after:v.scrollTop};
  });
  expect(result.bottom).toBeGreaterThan(1000);
  expect(Math.abs(result.restored-result.bottom)).toBeLessThan(2);
  expect(Math.abs(result.history-result.bottom/2)).toBeLessThan(2);
  expect(Math.abs(result.after-result.history)).toBeLessThan(2);
});

test('a body that advances before the recent page refreshes silently catches up once',async({page})=>{
  await mount(page,{cached:false,long:true});
  await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  const reply=page.locator('#messages .assistant .message-body');
  await expect(reply).toContainText('FULL_REPLY_END');
  await page.evaluate(()=>{
    const f=readingFixture,sync=f.timeline.sync;
    const recent=version=>{
      const rows=[f.rows[0],{...f.rows[1],version}];
      return {...f.page,rows,index:rows};
    };
    f.refreshes=0;sync.loop=true;
    sync.target.request=async url=>{
      const query=new URL(url,location.href).searchParams;
      if(query.get('mode')==='recent'){
        f.refreshes++;
        return new Promise(resolve=>{f.releaseRecent=()=>resolve(recent('v3'));});
      }
      return {key:'reply',version:'v3',offset:0,text:f.complete+' newest',next:null,files:[]};
    };
    sync.accept(recent('v2'));
  });
  await page.waitForFunction(()=>!!readingFixture.releaseRecent);
  await expect(page.locator('#messages .detail-more:visible')).toHaveCount(0,{timeout:700});
  await expect(reply).toContainText('FULL_REPLY_END');
  await page.evaluate(()=>readingFixture.releaseRecent());
  await expect(reply).toContainText('FULL_REPLY_END newest');
  expect(await page.evaluate(()=>readingFixture.refreshes)).toBe(1);
});

for(const provider of ['codex','claude'])test(provider+' keeps a streaming reply visible while the new body catches up',async({page})=>{
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  if(provider==='codex')await mount(page,{cached:false,long:true});
  else await mountAgent(page,provider);
  const reply=page.locator(provider==='codex'?'#messages .assistant .message-body':'[data-agent-reading] .assistant .message-body');
  await page.evaluate(async()=>{
    const f=window.stream=window.readingFixture||window.agentReading;
    f.releaseBody?.();f.release();await f.start;
  });
  await expect(reply).toContainText(/(FULL|AGENT)_REPLY_END/);
  await page.evaluate(()=>{
    const f=stream,t=f.timeline||f.view.syncTimeline,sync=t.sync;
    f.viewport=t.viewport;
    f.original=f.complete||f.text;
    f.row=f.page.rows.at(-1);
    f.pending={};
    sync.read=async(mode,{key,version,offset})=>{
      if(mode!=='body')throw Error('unexpected request');
      return new Promise((resolve,reject)=>{f.pending[version]=(text,next=null)=>{
        delete f.pending[version];
        if(text===null)reject(Error('offline'));
        else resolve({key,version,offset,text,next,files:[]});
      };});
    };
    f.change=(version,text=f.original.slice(0,64),truncated=true)=>{
      const row={...f.row,version,text,truncated,turnStatus:'inProgress'};
      const rows=[...f.page.rows.slice(0,-1),row];
      sync.accept({...f.page,index:rows,rows});
    };
    f.change('v2');
  });
  const read=async(version,operation)=>{
    await page.waitForFunction(v=>!!stream.pending[v],version);
    await page.evaluate(operation);
  };
  const visible=await reply.textContent();
  expect(visible).toMatch(/(FULL|AGENT)_REPLY_END/);
  const rendered=await reply.locator('.markdown-body').elementHandle();
  await read('v2',()=>{
    const f=stream,part=Array.from(f.original).slice(0,400).join('');
    f.pending.v2(part,400);
  });
  await page.waitForFunction(()=>!!stream.pending.v2);
  expect(await reply.textContent()).toBe(visible);
  await page.evaluate(()=>stream.change('v3'));
  expect(await reply.locator('.markdown-body').evaluate((body,before)=>body===before,rendered)).toBe(true);
  await read('v3',()=>stream.pending.v3(stream.original+' updated'));
  await expect(reply).toContainText('REPLY_END updated');
  await read('v2',()=>stream.pending.v2('late'));
  await expect(reply).toContainText('REPLY_END updated');
  expect(await page.evaluate(()=>{const v=stream.viewport;return Math.abs(v.scrollHeight-v.scrollTop-v.clientHeight);})).toBeLessThan(3);
  const top=await page.evaluate(async()=>{
    const f=stream;
    await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    f.viewport.scrollTop=Math.round(f.viewport.scrollHeight/2);
    return f.viewport.scrollTop;
  });
  expect(top).toBeGreaterThan(0);
  await page.waitForFunction(()=>!(stream.timeline||stream.view.syncTimeline).following);
  await page.evaluate(()=>stream.change('scroll'));
  expect(Math.abs(await page.evaluate(()=>stream.viewport.scrollTop)-top)).toBeLessThan(2);
  await read('scroll',()=>stream.pending.scroll(stream.original+' updated again'));
  await expect(reply).toContainText('REPLY_END updated again');
  expect(Math.abs(await page.evaluate(()=>stream.viewport.scrollTop)-top)).toBeLessThan(2);
  // A new full response may legitimately shorten, diverge from or revoke an old one.
  await page.evaluate(()=>stream.change('v4'));
  await read('v4',()=>stream.pending.v4(stream.original.slice(0,300)));
  await expect(reply).not.toContainText('REPLY_END');
  await page.evaluate(()=>stream.change('v5'));
  await read('v5',()=>{
    const part=stream.original.slice(0,64)+' rewritten';
    stream.pending.v5(part,Array.from(part).length);
  });
  await expect(reply).toContainText('rewritten');
  await read('v5',()=>stream.pending.v5(null));
  const retry=page.locator(provider==='codex'?'#messages .detail-more:visible':'[data-agent-reading] .detail-more:visible');
  await expect(retry).toBeVisible();await retry.click();
  await read('v5',()=>stream.pending.v5(' recovered'));
  await expect(reply).toContainText('rewritten recovered');
  await page.evaluate(()=>{
    const f=stream;
    f.change('v6','~~~js\nconst x = 1;\n~~~',false);
    f.code=f.viewport.querySelector('.code-copy');
    f.change('v7','~~~js\nconst ',true);
    window.BridgeClipboard={copy:async get=>{f.copied=await get();}};
    if(f.view)f.view.syncMessageText=async row=>'```js\n'+row.version+'\n```';
    else f.timeline.fullText=async row=>'```js\n'+row.version+'\n```';
    f.code.click();
  });
  expect(await page.evaluate(()=>[stream.code.isConnected,stream.copied])).toEqual([true,'v7\n']);
  await read('v7',()=>stream.pending.v7('replacement'));
  await expect(reply).toHaveText('replacement');
  await page.evaluate(()=>{
    const f=stream;
    (f.timeline||f.view.syncTimeline).sync.accept({...f.page,rows:[],index:[],deleted:['reply']});
  });
  await expect(reply).toHaveCount(0);
  expect(errors).toEqual([]);
});

test('a multi-megabyte single line remains readable and copyable through its last character',async({page})=>{
  await mountAgent(page,'claude');
  await page.evaluate(async()=>{
    const f=agentReading,render=window.renderMarkdown;
    f.paints=0;window.renderMarkdown=(...args)=>{f.paints++;return render(...args);};
    // Offset counts Unicode characters, including the pair at the layout boundary.
    const start=f.page.rows[0].text+'\n\n',data='a'.repeat(16383)+'🧭'+'b'.repeat(6*1024*1024);
    f.text=start+data+'\n\nAGENT_REPLY_END';f.parts=new Map();
    let offset=0;
    for(let pos=0;pos<f.text.length;pos+=16000){
      const text=f.text.slice(pos,pos+16000),next=pos+text.length===f.text.length?null:offset+Array.from(text).length;
      f.parts.set(offset,{key:'reply',version:'v1',offset,text,next,files:[]});offset=next;
    }
    f.releaseBody();f.release();await f.start;
  });
  await page.waitForFunction(()=>agentReading.view.messageNodes.get('reply')?.node.__completeText!==undefined);
  const result=await page.evaluate(async()=>{
    const f=agentReading,msg=f.view.messages,runs=msg.querySelectorAll('.markdown-run');
    const line='a'.repeat(16383)+'🧭'+'b'.repeat(6*1024*1024);
    return {exact:(await f.view.syncMessageText(f.page.rows[0]))===f.text,
      visible:runs[0]?.parentElement.textContent===line&&msg.textContent.includes('AGENT_REPLY_END'),
      intact:[...runs].every(el=>!/^[\udc00-\udfff]|[\ud800-\udbff]$/.test(el.textContent)),
      limited:f.paints<f.parts.size/4,draft:f.view.input.value};
  });
  expect(result).toEqual({exact:true,visible:true,intact:true,limited:true,draft:'保留 Agent 草稿'});
  for(const ratio of [.99,.75,.5,.25,0,.75]){
    await page.evaluate(ratio=>{
      const msg=agentReading.view.messages,runs=msg.querySelectorAll('.markdown-run');
      const el=agentReading.targetRun=runs[Math.floor(runs.length*ratio)];
      msg.scrollTop+=el.getBoundingClientRect().top-msg.getBoundingClientRect().top;
    },ratio);
    await expect.poll(()=>page.evaluate(async()=>{
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      const f=agentReading,box=f.targetRun.getBoundingClientRect(),viewport=f.view.messages.getBoundingClientRect();
      return box.height>0&&Math.abs(box.top-viewport.top)<4;
    })).toBe(true);
  }
  // Reopening first paints a short preview. It must not replace the saved
  // reading position while the matching body is still arriving.
  await page.evaluate(async()=>{
    const f=agentReading,view=f.view;
    view.prepareChat('second');view.prepareChat('fixture');
    view.readFeedback=BridgeChatReading.feedback({viewport:view.messages,hasContent:()=>!!view.historyMessages?.length,retry(){}});
    await view.startHistorySync(f.target,{promise:Promise.resolve({page:f.page}),preview:Promise.resolve(f.page),
      valid:()=>true,mayPreview:()=>true,close(){},cancel(){}},()=>true,view.generation,view.detailRevision);
  });
  await expect.poll(()=>page.evaluate(()=>{
    const f=agentReading,msg=f.view.messages,runs=msg.querySelectorAll('.markdown-run');
    return f.view.messageNodes.get('reply')?.node.__completeText===f.text&&
      Math.abs(runs[Math.floor(runs.length*.75)].getBoundingClientRect().top-msg.getBoundingClientRect().top)<4;
  })).toBe(true);
});

for(const provider of ['claude','deepseek','zcode','antigravity'])test(provider+' uses the same top feedback and automatic full replies',async({page})=>{
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await mountAgent(page,provider);
  const root=page.locator('[data-agent-reading]');await expect(root.locator('.ds-message-list,.ds-messages')).toContainText('完整模型输出');
  await expect(root.locator('.chat-reading-feedback button')).toHaveText('正在刷新…');
  expect(await page.evaluate(()=>agentReading.calls.length)).toBe(0);
  await page.evaluate(async()=>{agentReading.release();await agentReading.start;});
  await expect.poll(()=>page.evaluate(()=>agentReading.calls.length)).toBe(1);
  // A file-list refresh replaces the row while its first body chunk is in flight.
  await page.evaluate(()=>{
    const f=agentReading,view=f.view;f.oldNode=view.messageNodes.get('reply').node;
    view.sessionFiles=[{id:'file-refresh',path:'/fixture/readme.md',reference:'readme.md'}];view.renderMessages(view.historyMessages);
  });
  expect(await page.evaluate(()=>agentReading.oldNode.isConnected)).toBe(false);
  await page.evaluate(()=>agentReading.releaseBody());
  await expect(root).toContainText('AGENT_REPLY_END');await expect(root.locator('.detail-more:visible')).toHaveCount(0);
  const offsets=await page.evaluate(()=>agentReading.calls.filter(call=>call.mode==='body').map(call=>call.offset));
  expect(new Set(offsets).size).toBe(offsets.length);
  await expect(root.locator('.ds-composer textarea')).toHaveValue('保留 Agent 草稿');expect(errors).toEqual([]);
});

test('a running turn without a final answer keeps its shaded locator through reconnection',async({page},info)=>{
  await mount(page,{cached:false});
  await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  await page.evaluate(()=>{
    const f=readingFixture,t=f.timeline;f.startTime=Date.now()-125000;
    f.running=[{key:'question',id:'question',version:'v1',role:'user',text:'执行中的原始输入',turnId:'running-turn',order:0},
      {key:'progress',id:'progress',version:'v1',role:'assistant',phase:'commentary',text:Array(50).fill('正在执行，尚未生成最终回复。').join('\n\n'),turnId:'running-turn',order:1}];
    f.runningPage={index:f.running,rows:f.running,turns:[{id:'running-turn',status:'inProgress',startedAt:f.startTime}],meta:{connected:true,requests:[]},files:[]};
    t.sync.clearWindow();t.sync.accept(f.runningPage);t.following=false;
    t.viewport.scrollTop=0;
  });
  const timer=page.locator('#messages .chat-turn-locator'),viewport=page.locator('#timeline');
  await expect(timer).toHaveCount(1);await expect(timer).toContainText('用时 2 分钟');
  await page.waitForFunction(()=>!readingFixture.timeline.suppress);
  await viewport.evaluate(n=>n.scrollTop=0);
  await expect(timer).not.toHaveClass(/is-stuck/);await expect(timer).toHaveCSS('background-color','rgba(0, 0, 0, 0)');
  await viewport.evaluate(n=>n.scrollTop=n.scrollHeight);
  await expect(timer).toHaveClass(/is-stuck/);await expect(timer).not.toHaveCSS('background-color','rgba(0, 0, 0, 0)');
  await timer.evaluate(n=>Promise.all(n.getAnimations({subtree:true}).map(a=>a.finished)));
  await page.screenshot({path:info.outputPath('running-without-final.png')});
  const start=await timer.evaluate(n=>n.__chatTurn.start);
  // A deferred geometry pass must not expose an unshaded frame on each live update.
  expect(await timer.evaluate(n=>{
    const timeline=readingFixture.timeline;
    for(let i=0;i<3;i++){
      timeline.sync.paint({cached:false});
      if(!n.isConnected||!n.classList.contains('is-stuck'))return false;
    }
    return true;
  })).toBe(true);
  await page.evaluate(async()=>{
    const f=readingFixture,t=f.timeline;f.clockText=t.container.querySelector('.chat-turn-locator').textContent;
    t.readFeedback.begin('manual');
    t.sync.paint({cached:true});
    await t.sync.mergeRecent({index:[],rows:[],meta:{loadingHistory:true,connected:false}},'live');
  });
  await expect(timer).toHaveClass(/is-stuck/);
  const hint=page.locator('#timeline > .chat-reading-feedback');
  await expect(hint).toHaveClass(/is-visible/);
  const overlap=await page.evaluate(()=>{
    const a=document.querySelector('#messages .chat-turn-locator').getBoundingClientRect(),b=document.querySelector('#timeline > .chat-reading-feedback button').getBoundingClientRect();
    return Math.min(a.right,b.right)-Math.max(a.left,b.left)>0&&Math.min(a.bottom,b.bottom)-Math.max(a.top,b.top)>0;
  });
  expect(overlap,'refresh feedback and the pinned clock must remain separately readable').toBe(false);
  await hint.evaluate(n=>Promise.all(n.getAnimations({subtree:true}).map(a=>a.finished)));
  await page.screenshot({path:info.outputPath('timer-refresh.png')});
  expect(await timer.innerText()).toBe(await page.evaluate(()=>readingFixture.clockText));
  await page.evaluate(async()=>{await readingFixture.timeline.sync.mergeRecent(readingFixture.runningPage,'live');});
  expect(await timer.evaluate(n=>n.__chatTurn.start)).toBe(start);await expect(timer).toHaveClass(/is-stuck/);
  await timer.click();await expect(timer).not.toHaveClass(/is-stuck/);await expect(timer).toHaveCSS('background-color','rgba(0, 0, 0, 0)');
  await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
  // Native completion removes only floating behavior and keeps the recorded duration.
  await page.evaluate(()=>{const f=readingFixture;f.timeline.sync.accept({...f.runningPage,turns:[{id:'running-turn',status:'completed',startedAt:f.startTime,completedAt:f.startTime+130000}]});});
  await expect(page.locator('#messages .chat-turn-locator')).toHaveCount(0);
  await expect(page.locator('#messages .chat-turn-completion')).toContainText('2 分钟 10 秒');
});

test('a saved script previews its input immediately and shares one delayed detail read',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(async()=>{
    const f=readingFixture;
    f.release();await f.start;
    const sync=f.timeline.sync;
    sync.clearWindow();
    const input='// @exec: {"yield_time_ms": 10}\nconst plan = read();';
    const rows=[{key:'q',role:'user',text:'检查文件',turnId:'t',version:'q'},
      {key:'script',role:'activity',kind:'storedToolEvent',title:'exec',text:input,truncated:true,
       activityInputLength:input.length,activityOutputOffset:input.length+2,detailCursor:'script',turnId:'t',version:'v'}];
    f.reads=0;
    sync.read=async(mode,params)=>{
      if(mode!=='body'||params.key!=='script')throw Error('unexpected request');
      f.reads++;
      return new Promise(done=>{f.done=()=>done({key:'script',version:'v',offset:0,next:null,
        activityInputLength:input.length,activityOutputOffset:input.length+2,text:input+'\n\nFILE_RESULT'});});
    };
    sync.accept({rows,index:rows,turns:[{id:'t',status:'inProgress'}],meta:{connected:true,requests:[]},files:[]});
  });
  const activity=page.locator('details.activity').filter({hasText:'exec const plan'});
  const heading=activity.locator(':scope > summary');
  await expect(heading).toHaveText('exec const plan = read();');
  expect(await page.evaluate(()=>readingFixture.reads)).toBe(0);
  await heading.click();
  await expect(activity.locator('[data-part=input]')).toContainText('const plan');
  await expect(activity).not.toContainText('FILE_RESULT');
  await page.evaluate(()=>readingFixture.done());
  await expect(activity.locator('[data-part=output]')).toContainText('FILE_RESULT');
  await heading.click();await heading.click();
  await expect(heading).toHaveText('exec const plan = read();');
  expect(await page.evaluate(()=>readingFixture.reads)).toBe(1);
});

test('earlier process pages keep the same visible step and defer closed command details',async({page})=>{
  await mount(page,{cached:false});
  await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  const samples=await page.evaluate(async()=>{
    const t=readingFixture.timeline,s=t.sync,frame=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    const row=(key,role,text,extra={})=>({key,id:key,role,text,version:'v',turnId:'active',...extra});
    const actions=(from,n)=>Array.from({length:n},(_,i)=>row('step'+(from+i),'activity','pwd\n\n/output-'+(from+i),
      {kind:'commandExecution',activityInputLength:3,activityOutputOffset:5}));
    const prose=key=>row(key,'assistant',Array(25).fill(key).join('\n\n'),{phase:'commentary'});
    const rows=[row('input','user','任务输入'),prose('before'),...actions(80,40),prose('after')];
    s.clearWindow();
    s.accept({rows,index:rows,turns:[{id:'active',status:'inProgress',startedAt:Date.now()-70000}],meta:{connected:true,requests:[]},files:[]});
    await frame();
    const target=t.findNode('step90'),inner=target.__chatProcessGroup.__body,outer=t.viewport;
    inner.scrollTop=250;
    outer.scrollTop+=target.getBoundingClientRect().top-outer.getBoundingClientRect().top-140;
    await frame();
    t.following=false;t.anchor=t.capture();
    const sample=()=>({key:t.capture().key,y:target.getBoundingClientRect().top,outer:outer.scrollTop,nested:inner.scrollTop>0});
    const samples=[sample()];
    for(let i=60;i>=0;i-=20){
      s.rows.splice(2,0,...actions(i,20));s.paint({process:true});await frame();
      samples.push(sample());
    }
    return samples;
  });
  const first=samples[0];
  expect(first.key).toMatch(/^step/);
  for(const sample of samples.slice(1)){
    expect(sample.key).toBe(first.key);
    expect(Math.abs(sample.y-first.y)).toBeLessThanOrEqual(1);
    if(first.nested)expect(Math.abs(sample.outer-first.outer)).toBeLessThanOrEqual(1);
  }
  await expect(page.locator('#messages details.activity')).toHaveCount(120);
  await expect(page.locator('#messages .chat-activity-card')).toHaveCount(0);
  const step=page.locator('#messages [data-key=step90]');
  await step.locator(':scope > summary').click();
  await expect(step.locator('[data-part=input] pre')).toHaveText('pwd');
  await expect(step.locator('[data-part=output] pre')).toHaveText('/output-90');
  await expect(page.locator('#messages .chat-activity-card')).toHaveCount(2);
});

test('automatic reply completion above the reading position does not move the visible message',async({page})=>{
  await mount(page,{cached:false});await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  await page.evaluate(()=>{
    const f=readingFixture,t=f.timeline;
    f.longPart=new Promise(resolve=>{f.finishBody=()=>resolve({key:'long',version:'v1',offset:0,text:Array(140).fill('补齐较早回复的正文。').join('\n\n'),next:null,files:[]});});
    t.readDetails=()=>f.longPart;
    const rows=[{key:'long',id:'long',version:'v1',role:'assistant',text:'较早回复预览',truncated:true,detailCursor:'long',order:0},
      {key:'anchor',id:'anchor',version:'v1',role:'assistant',text:Array(60).fill('继续阅读这里，不要跳转。').join('\n\n'),order:1}];
    t.sync.clearWindow();t.sync.accept({index:rows,rows,meta:{requests:[]},files:[],turns:[]});
  });
  await page.waitForFunction(()=>!readingFixture.timeline.suppress);
  await page.evaluate(()=>{const t=readingFixture.timeline,node=t.findNode('anchor');t.viewport.scrollTop+=node.getBoundingClientRect().top-t.viewport.getBoundingClientRect().top;t.following=false;t.anchor=t.capture();});
  const anchor=page.locator('#messages [data-key=anchor]'),before=await anchor.evaluate(n=>n.getBoundingClientRect().top);
  await page.evaluate(()=>readingFixture.finishBody());
  await expect(page.locator('#messages [data-key=long] .message-body')).toContainText('补齐较早回复的正文。');
  expect(Math.abs(await anchor.evaluate(n=>n.getBoundingClientRect().top)-before)).toBeLessThanOrEqual(1);
});

test('a long reply interrupted during reading resumes automatically on the next live refresh',async({page})=>{
  await mount(page,{cached:false,long:true});
  await page.evaluate(()=>{
    const f=readingFixture,t=f.timeline,read=t.readDetails.bind(t);f.bodyFailure=true;
    t.readDetails=(row,offset)=>offset>0&&f.bodyFailure?Promise.reject(Error('fixture dropped connection')):read(row,offset);
    f.release();
  });
  await expect(page.locator('#messages .detail-more:visible')).toHaveText('读取失败，点击重试');
  await expect(page.locator('#messages')).toContainText('第 20 段');
  await page.evaluate(async()=>{readingFixture.bodyFailure=false;await readingFixture.timeline.sync.mergeRecent(readingFixture.page,'live');});
  await expect(page.locator('#messages')).toContainText('FULL_REPLY_END');await expect(page.locator('#messages .detail-more:visible')).toHaveCount(0);
});

for(const provider of ['claude','deepseek'])test(provider+' retries failed history from the real feedback button',async({page})=>{
  const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.evaluate(async provider=>{
    const root=document.createElement('div');root.className='app';root.dataset.retryAgent='';root.style.cssText='position:fixed;inset:0;background:var(--page);z-index:20';document.body.append(root);
    const f=window.retryAgent={reads:0},row={id:'answer',key:'answer',version:'v1',role:'assistant',phase:'final_answer',text:'恢复后的完整回复。',order:0};
    f.page={index:[row],rows:[row],turns:[],files:[],session:{id:'retry-fixture',title:'独立重试测试',status:'idle'},connected:true,capabilities:{send:false}};
    await BridgeChatSyncCache.bind({sessionSync:{version:1,gatewayId:'a'.repeat(32),identity:'b'.repeat(64)},listCacheIdentity:'retry-fixture'});
    const view=f.view=new DesktopSessionsView({root,select:document.createElement('select'),notify(){},onSelect(){},csrf:()=>'',onUnauthorized(){},request:async url=>{
      if(new URL(url,location.href).searchParams.get('mode')==='recent'){
        f.reads++;if(f.reads===1)throw Error('fixture disconnected');
        return new Promise(resolve=>{f.release=()=>resolve(f.page);});
      }
      return {sessions:[],connected:true};
    }});
    view.setClientStates([{id:provider,name:provider,enabled:true,connected:true,historyAvailable:true}]);await view.choose(provider);view.prepareChat('retry-fixture');
    view.input.value='保留重试草稿';await view.detail(view.generation);
  },provider);
  const root=page.locator('[data-retry-agent]'),hint=root.locator('.chat-reading-feedback');
  await expect(hint.getByRole('button')).toHaveText('暂未更新，点击重试');
  expect(await page.evaluate(()=>retryAgent.reads)).toBe(1);
  await hint.getByRole('button').click();
  await expect.poll(()=>page.evaluate(()=>retryAgent.reads)).toBe(2);
  await expect(hint.getByRole('button')).toBeDisabled();
  await page.evaluate(async()=>{retryAgent.release();await retryAgent.view.syncTimeline.sync.starting;});
  await expect(root.locator('.ds-message-list,.ds-messages')).toContainText('恢复后的完整回复。');
  await expect(hint).not.toHaveClass(/is-visible/);await expect(root.locator('.ds-composer textarea')).toHaveValue('保留重试草稿');
  expect(errors).toEqual([]);
});

test('a running turn without process rows or native start time still has a state locator',async({page})=>{
  await mount(page,{cached:false});await page.evaluate(async()=>{readingFixture.release();await readingFixture.start;});
  await page.evaluate(()=>{
    const f=readingFixture,t=f.timeline,row={key:'running-input',id:'running-input',version:'v1',role:'user',text:'等待原生运行结果',turnId:'running',order:0};
    f.noClock={index:[row],rows:[row],turns:[{id:'running',status:'inProgress'}],meta:{connected:true,requests:[]},files:[]};
    t.sync.clearWindow();t.sync.accept(f.noClock);
  });
  const locator=page.locator('#messages .chat-turn-locator');
  await expect(locator).toHaveText('正在思考与执行…');await expect(locator).toBeEnabled();
  await locator.click();expect(await locator.evaluate(n=>n.__chatTurn.start)).toBeUndefined();
  await page.evaluate(()=>readingFixture.timeline.sync.paint({cached:true}));await expect(locator).toHaveText('正在思考与执行…');
  await page.evaluate(async()=>{await readingFixture.timeline.sync.mergeRecent(readingFixture.noClock,'live');});
  await expect(locator).toHaveText('正在思考与执行…');
  await page.evaluate(()=>{const f=readingFixture;f.timeline.sync.accept({...f.noClock,turns:[{id:'running',status:'completed'}]});});
  await expect(locator).toHaveCount(0);await expect(page.locator('#message')).toHaveValue('保留这份未发送草稿');
});
