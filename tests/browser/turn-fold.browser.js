// Production renderer with native-shaped synthetic rows; no model/account calls.
async function runTurnFoldBrowserChecks(){
  await BridgeFeatures.load('chat');
  const checks=[],check=(value,label)=>{if(!value)throw Error(label);checks.push(label);};
  const wait=()=>new Promise(resolve=>setTimeout(resolve,260));
  const root=document.createElement('div');root.style.cssText='position:fixed;inset:60px 0 0;z-index:40;background:var(--page)';
  const viewport=document.createElement('div'),container=document.createElement('div'),older=document.createElement('button'),newer=document.createElement('button');
  viewport.style.cssText='height:100%;overflow:auto;padding:16px';viewport.append(container);root.append(viewport,older,newer);document.body.append(root);
  const timeline=new ChatTimeline({url:action=>'/synthetic/'+action+'?',elements:{viewport,container,older,newer},
    renderMeta(){},renderText:(node,text)=>renderMarkdown(node,text,[]),status(){},request:async()=>{throw Error('Unexpected history/detail request');}});
  let sequence=0;const start=1700000000000;
  const rows=[{key:'input',role:'user',text:'Initial question'},
    {key:'thought',role:'activity',kind:'reasoning',text:'Native reasoning'},
    ...Array.from({length:24},(_,i)=>({key:'tool-'+i,role:'activity',kind:'commandExecution',text:'command '+i+'\n'+('output\n'.repeat(80))})),
    {key:'agent',role:'activity',kind:'subAgentActivity',agentEvent:{event:'completed',agents:[{id:'child',name:'/root/review'}]}},
    {key:'compact',role:'activity',kind:'contextCompaction'},
    {key:'supplement',role:'user',text:'Keep this supplement visible'},
    {key:'answer',role:'assistant',phase:'final_answer',text:'Final answer remains visible',timestamp:start+123000},
  ].map((row,index)=>({...row,order:index,version:'v1',turnId:'native-turn',turnStatus:'inProgress',turnStartedAt:start}));
  const apply=(input,reset=false)=>timeline.apply({epoch:'fold-fixture',sequence:++sequence,rows:input,meta:{requests:[]},files:[],hasMore:false},reset);
  const node=key=>timeline.nodes.get(key).node;
  const visible=key=>!node(key).closest('.chat-process-collapsed,.is-closed')&&!node(key).hidden;
  try{
    apply(rows,true);await wait();
    check(visible('thought')&&visible('tool-0'),'running process stays visible');
    check(container.querySelectorAll('.chat-process-group').length===1,'continuous process is one stable group');
    const first=node('tool-0'),second=node('tool-1');first.open=second.open=true;await wait();
    first.querySelector('.activity-body').scrollTop=60;
    const group=container.querySelector('.chat-process-group-body');group.scrollTop=100;
    const inner=first.querySelector('.activity-body').scrollTop,groupTop=group.scrollTop;
    const complete=rows.map(row=>({...row,turnStatus:'completed',turnCompletedAt:start+125000}));
    apply(complete);await wait();
    let control=container.querySelector('.chat-turn-completion');
    check(visible('tool-0')===!timeline.compact,'completion defaults differ by available chat width');
    check(visible('agent')&&visible('compact')&&visible('supplement')&&visible('answer'),'agent, compaction, supplement and answer stay outside folded process');
    check(control.textContent.includes('2')&&control.textContent.includes('5'),'completion uses native 125 second duration');
    if(!timeline.compact){control.click();await wait();}
    check(!visible('tool-0'),'explicit parent collapse conceals only process');
    control.click();await wait();
    check(node('tool-0').open&&node('tool-1').open,'parent reopen retains multiple independent children');
    check(node('tool-0').querySelector('.activity-body').scrollTop===inner,'parent reopen retains child output scroll');
    if(timeline.compact)check(group.scrollTop===groupTop,'parent reopen retains group scroll');
    const stable=node('tool-0');apply(complete);await wait();
    check(node('tool-0')===stable,'unchanged source preserves tool DOM');
    const keys=[...container.querySelectorAll('.timeline-row[data-key]')].map(node=>node.dataset.key);
    check(keys.join(',')===rows.map(row=>row.key).join(','),'grouping preserves native chronological order');
    if(!timeline.compact)check(control.nextElementSibling===node('answer'),'wide duration sits immediately before final answer');
    const toggle=container.querySelector('.chat-process-group-toggle');
    if(timeline.compact){toggle.click();await wait();check(!visible('tool-0'),'nested group collapses separately');control.click();control.click();await wait();check(!visible('tool-0'),'parent does not reopen a collapsed nested group');toggle.click();await wait();}
    timeline.setVisibility({showProcess:false,showReasoning:false});check(node('tool-0').hidden&&node('thought').hidden,'display preferences still hide process and reasoning');
    timeline.setVisibility({showProcess:true,showReasoning:true});
    apply(complete,true);await wait();
    check(visible('tool-0')===!timeline.compact,'new projection resets old manual state');
    apply(rows.map(row=>({...row,turnStatus:'failed'})),true);await wait();check(visible('tool-0'),'failed turn retains process evidence');
    apply(complete.map(row=>({...row,turnCompletionKnown:false})),true);await wait();
    check(visible('tool-0')&&!container.querySelector('.chat-turn-completion'),'unverified completion cannot conceal process');
    check(root.scrollWidth<=root.clientWidth+1,'process does not create horizontal page overflow');
    return {passed:checks.length,checks};
  }finally{timeline.dispose();root.remove();}
}
