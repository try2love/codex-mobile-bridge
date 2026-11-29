// Production lists and appearance controls with synthetic rows only.
async function runChatListDensityChecks(){
  const checks=[],measurements=[],frame=()=>new Promise(requestAnimationFrame);
  const check=(value,label)=>{if(!value)throw Error(label);checks.push(label);};
  const root=document.getElementById('app'),density=document.getElementById('appearance-density');
  const originalDensity=density.value,wasActivityBusy=activityBusy;
  activityBusy=true;
  const rows=Array.from({length:72},(_,index)=>{
    const group=index%3,wsl=group===2,host=wsl?'wsl:fixture':'local',project=group===0?'Named project':'/synthetic/project-'+group;
    return {id:'density-'+index,host,hostLabel:wsl?'Ubuntu':'This computer',projectKey:host+'|'+group,projectName:project,
      ...(group===0?{projectId:'named'}:{}),cwd:'/synthetic/project-'+group,title:'Conversation '+index+' with a long title to keep its source visible',
      backend:wsl?'cli':'code',runtime:wsl?'wsl':'desktop',access:{source:wsl?'cli':index%2?'cli':'desktop',runtime:wsl?'wsl':'desktop'},
      recency:1795800000000-index*1000,updatedAt:1795800000000-index*1000,lastUserInputAt:index===5?null:1795800000000-index*1000,
      orphanedSideChat:index===1};
  });
  const setDensity=async value=>{density.value=value;density.onchange();await frame();await frame();};
  const firstVisible=list=>{const top=list.getBoundingClientRect().top;return [...list.querySelectorAll('.session')].find(node=>node.getBoundingClientRect().height&&node.getBoundingClientRect().bottom>top);};
  try{
    document.getElementById('login').hidden=true;root.hidden=false;root.classList.remove('chat-open');
    for(const provider of ['codex','claude','deepseek']){
      clientNavigation.provider=provider;desktopSessions.stopSync();clearTimeout(desktopSessions.timer);
      let list,input,render;
      if(provider==='codex'){
        root.classList.remove('desktop-mode');desktopSessions.container.hidden=true;list=document.getElementById('sessions');input=document.getElementById('message');
        listRows=rows;listHasMore=false;currentId=rows[10].id;currentHost=rows[10].host;
        sessionActivity.update(rows.map(row=>({...row,connected:true,status:'active'})));
        render=mode=>{document.getElementById('list-mode').value=mode;listRenderStamp='';renderList();};
      }else{
        root.classList.add('desktop-mode');desktopSessions.container.hidden=false;desktopSessions.container.classList.remove('ds-open');
        Object.assign(desktopSessions,{provider,rows,sid:rows[10].id,surfaceSelection:'all'});
        desktopSessions.activity.update(rows.map(row=>({...row,host:provider,connected:true,status:'active'})));
        desktopSessions.search.value='';desktopSessions.archived.checked=false;list=desktopSessions.rowsRoot;input=desktopSessions.input;
        render=mode=>{desktopSessions.listMode.value=mode;desktopSessions.listStamp='';desktopSessions.renderList();};
      }
      input.value='Unsent '+provider+' draft';
      for(const mode of ['recent','project']){
        render(mode);await frame();await frame();
        const group=list.querySelector('.project-group:last-of-type');if(group)group.open=false;
        const originalRows=[...list.querySelectorAll('.session')],selected=list.querySelector('.selected'),labels=originalRows.map(node=>(node.querySelector('.ds-session-type')||node.querySelector('.session-source')).textContent);
        const statuses=originalRows.map(node=>node.querySelector('.session-indicator')),font=getComputedStyle(originalRows[0].querySelector('strong')).fontSize;
        const heights=[];
        for(const [value,padding,metaGap] of [['compact',6,2],['standard',10,4],['relaxed',14,6],['compact',6,2]]){
          list.scrollTop=360;await frame();
          const anchor=firstVisible(list),offset=anchor.getBoundingClientRect().top-list.getBoundingClientRect().top;
          await setDensity(value);
          const first=originalRows[0],style=getComputedStyle(first),meta=first.querySelector('small'),height=first.getBoundingClientRect().height;
          check(parseFloat(style.paddingTop)===padding,provider+' '+mode+' '+value+' row padding follows reading density');
          check(parseFloat(getComputedStyle(meta).marginTop)===metaGap,provider+' '+mode+' '+value+' metadata gap follows reading density');
          const previous=originalRows.slice(0,originalRows.indexOf(anchor)).filter(node=>node.getBoundingClientRect().height).at(-1),bounds=anchor.getBoundingClientRect();
          const next=firstVisible(list),nextOffset=bounds.top-list.getBoundingClientRect().top,expectedOffset=Math.min(Math.max(offset,1-bounds.height),previous?bounds.top-previous.getBoundingClientRect().bottom:Infinity);
          check(next===anchor&&Math.abs(nextOffset-expectedOffset)<=1,provider+' '+mode+' '+value+' keeps the first visible conversation and offset '+JSON.stringify({before:anchor.dataset.id,after:next?.dataset.id,offset,nextOffset,expectedOffset,scroll:list.scrollTop}));
          check(originalRows.every(node=>node.isConnected)&&list.querySelector('.selected')===selected&&input.value==='Unsent '+provider+' draft'&&(!group||!group.open),provider+' '+mode+' '+value+' preserves rows selection draft and collapsed group');
          check(originalRows.every((node,index)=>(node.querySelector('.ds-session-type')||node.querySelector('.session-source')).textContent===labels[index]),provider+' '+mode+' '+value+' retains every source label');
          check(statuses.every((node,index)=>node&&originalRows[index].querySelector('.session-indicator')===node),provider+' '+mode+' '+value+' retains native activity indicators');
          check(getComputedStyle(first.querySelector('strong')).fontSize===font,provider+' '+mode+' '+value+' keeps font size independent');
          check(originalRows.filter(node=>node.getBoundingClientRect().height).every(node=>node.getBoundingClientRect().height>=44),provider+' '+mode+' '+value+' retains 44px row targets');
          heights.push(height);measurements.push({width:innerWidth,provider,mode,density:value,height,padding,metaGap,anchor:anchor.dataset.id,offset});
        }
        check(heights[0]<heights[1]&&heights[1]<heights[2],provider+' '+mode+' has three distinct row heights');
        const withTime=originalRows[0].querySelector('time');check(!!withTime?.textContent,provider+' '+mode+' retains the native interaction time');
        if(mode==='project'){
          check(originalRows.filter(node=>node.getBoundingClientRect().height).every(node=>!node.querySelector('small:empty')),provider+' project has no empty metadata row');
          const pathRow=originalRows.find(node=>node.dataset.id==='density-4');
          check(!pathRow.querySelector('small span'),provider+' project omits location already supplied by its header');
          const noMeta=originalRows.find(node=>node.dataset.id==='density-5');check(!noMeta.querySelector('small'),provider+' project omits metadata when no location or time remains');
          if(provider==='codex')check(originalRows.find(node=>node.dataset.id==='density-1').textContent.includes('侧边聊天'),provider+' project retains orphaned-chat status');
          const summary=list.querySelectorAll('.project-group>summary')[1];list.scrollTop+=summary.getBoundingClientRect().top-list.getBoundingClientRect().top+12;await frame();
          const anchor=firstVisible(list),offset=anchor.getBoundingClientRect().top-list.getBoundingClientRect().top;
          await setDensity('relaxed');
          check(firstVisible(list)===anchor&&Math.abs(anchor.getBoundingClientRect().top-list.getBoundingClientRect().top-offset)<=1,provider+' project preserves a positive row offset while reading its group header');
          check(summary.getBoundingClientRect().top<list.getBoundingClientRect().top&&summary.getBoundingClientRect().bottom>list.getBoundingClientRect().top,provider+' project keeps the partially visible group header in view');
        }else check(!!originalRows[0].querySelector('small span')?.textContent,provider+' recent retains project or working-directory context');
      }
    }
    return {passed:checks.length,checks,measurements};
  }finally{activityBusy=wasActivityBusy;await setDensity(originalDensity);}
}
