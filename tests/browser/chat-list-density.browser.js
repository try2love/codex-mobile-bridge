// Production lists and appearance controls with synthetic rows only.
async function runChatListDensityChecks(){
  const checks=[],measurements=[],frame=()=>new Promise(requestAnimationFrame);
  const check=(value,label)=>{if(!value)throw Error(label);checks.push(label);};
  const root=document.getElementById('app'),control=id=>document.getElementById('appearance-'+id);
  const original=JSON.parse(localStorage.getItem('bridge-appearance')||'{}');
  const restore=async value=>{document.dispatchEvent(new CustomEvent('bridge-appearance-restored',{detail:value}));await frame();await frame();};
  const change=async(id,value)=>{
    const node=control(id),output=node.querySelector('output');
    if(output){
      const diff=value-Number(output.getAttribute('aria-valuenow'));
      for(let i=0;i<Math.abs(diff);i++)node.querySelector(diff>0?'button:last-child':'button:first-child').click();
    }else{node.value=value;node.onchange();}
    await frame();await frame();
  };
  const saved=()=>JSON.parse(localStorage.getItem('bridge-appearance'));
  const probe=document.createElement('p');probe.className='message';probe.style.cssText='position:fixed;left:-9999px;top:0';probe.textContent='Synthetic reading content';document.body.append(probe);
  const rows=Array.from({length:72},(_,index)=>{
    const group=index%4,wsl=group===3,host=group===1?'fixture-ssh':wsl?'wsl:fixture':'local',project=['示例','api','DEMOA','/synthetic/wsl'][group];
    return {id:'density-'+index,host,hostLabel:group===1?'ssh-demo':wsl?'Ubuntu':'This computer',projectKey:host+'|'+group,projectName:project,
      ...(group===0?{projectId:'named'}:{}),cwd:'/synthetic/project-'+group,title:'Conversation '+index+' with a long title to keep its source visible',
      backend:wsl?'cli':'code',runtime:wsl?'wsl':'desktop',access:{source:wsl?'cli':index%2?'cli':'desktop',runtime:wsl?'wsl':'desktop'},
      recency:1795800000000-index*1000,updatedAt:1795800000000-index*1000,lastUserInputAt:index===5?null:1795800000000-index*1000,
      orphanedSideChat:index===1};
  });
  const firstVisible=list=>{const top=list.getBoundingClientRect().top;return [...list.querySelectorAll('.session')].find(node=>node.getBoundingClientRect().height&&node.getBoundingClientRect().bottom>top);};
  try{
    await restore({fontSize:19,codeSize:14,density:'compact'});
    check(document.documentElement.dataset.listDensity==='compact','legacy content density initializes the independent list preference');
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
        const originalRows=[...list.querySelectorAll('.session')],first=originalRows[0],selected=list.querySelector('.selected');
        const labels=originalRows.map(node=>(node.querySelector('.ds-session-type')||node.querySelector('.session-source'))?.textContent||null);
        const statuses=originalRows.map(node=>node.querySelector('.session-indicator'));
        const baseline={height:first.getBoundingClientRect().height,font:getComputedStyle(first.querySelector('strong')).fontSize,padding:getComputedStyle(first).paddingTop};
        await change('font',24);await change('density','relaxed');
        check(first.getBoundingClientRect().height===baseline.height&&getComputedStyle(first).paddingTop===baseline.padding&&getComputedStyle(first.querySelector('strong')).fontSize===baseline.font,provider+' '+mode+' content settings leave list geometry unchanged');
        check(getComputedStyle(probe).fontSize==='24px','content font changes independently');
        await change('list-font',18);check(getComputedStyle(first.querySelector('strong')).fontSize==='18px'&&getComputedStyle(probe).fontSize==='24px',provider+' '+mode+' list font changes independently');
        await change('list-font',28);await change('list-density','compact');
        const largeRows=originalRows.slice(0,2).map(node=>({row:node.getBoundingClientRect(),title:node.querySelector('strong').getBoundingClientRect()}));
        check(getComputedStyle(first.querySelector('strong')).fontSize==='28px'&&largeRows.every(({row,title})=>title.top>=row.top&&title.bottom<=row.bottom)&&largeRows[1].row.top>=largeRows[0].row.bottom,provider+' '+mode+' 28px list titles expand without vertical clipping or overlap');
        if(mode==='project'){
          const heading=list.querySelector('summary'),label=heading.querySelector('.project-group-name');
          check(label.getBoundingClientRect().top>=heading.getBoundingClientRect().top&&label.getBoundingClientRect().bottom<=heading.getBoundingClientRect().bottom,provider+' 28px project headings expand without clipping');
        }
        await restore({...saved(),listFontSize:null,listSessionGap:null,listHeaderGap:0});
        const content={font:getComputedStyle(probe).fontSize,leading:getComputedStyle(probe).lineHeight,gap:getComputedStyle(probe).marginTop},heights=[],centers=[];
        for(const [value,padding,metaGap] of [['compact',2,2],['standard',10,4],['relaxed',14,6],['compact',2,2]]){
          list.scrollTop=360;await frame();const anchor=firstVisible(list),offset=anchor.getBoundingClientRect().top-list.getBoundingClientRect().top;
          await change('list-density',value);
          const style=getComputedStyle(first),height=first.getBoundingClientRect().height,meta=first.querySelector('small');
          check(parseFloat(style.paddingTop)===padding,provider+' '+mode+' '+value+' uses its independent list density');
          check(mode==='project'?!meta:parseFloat(getComputedStyle(meta).marginTop)===metaGap,provider+' '+mode+' metadata follows the selected display mode');
          const previous=originalRows.slice(0,originalRows.indexOf(anchor)).filter(node=>node.getBoundingClientRect().height).at(-1),bounds=anchor.getBoundingClientRect();
          const next=firstVisible(list),nextOffset=bounds.top-list.getBoundingClientRect().top,expectedOffset=Math.min(Math.max(offset,1-bounds.height),previous?bounds.top-previous.getBoundingClientRect().bottom:Infinity);
          const top=list.getBoundingClientRect().top,meaningful=[...list.querySelectorAll('.session')].find(node=>node.getBoundingClientRect().height&&node.getBoundingClientRect().bottom>top+1);
          const sameAnchor=next===anchor||next&&next.getBoundingClientRect().bottom-top<=1&&meaningful===anchor;
          check(sameAnchor&&Math.abs(nextOffset-expectedOffset)<=1,provider+' '+mode+' '+value+' retains the visible conversation within one CSS pixel '+JSON.stringify({before:anchor.dataset.id,after:next?.dataset.id,offset,nextOffset,expectedOffset}));
          check(originalRows.every(node=>node.isConnected)&&list.querySelector('.selected')===selected&&input.value==='Unsent '+provider+' draft'&&(!group||!group.open),provider+' '+mode+' '+value+' preserves rows selection draft and collapsed group');
          check(originalRows.every((node,index)=>((node.querySelector('.ds-session-type')||node.querySelector('.session-source'))?.textContent||null)===labels[index]),provider+' '+mode+' '+value+' keeps mode-specific source labels');
          check(statuses.every((node,index)=>node&&originalRows[index].querySelector('.session-indicator')===node),provider+' '+mode+' '+value+' retains native activity indicators');
          check(getComputedStyle(probe).fontSize===content.font&&getComputedStyle(probe).lineHeight===content.leading&&getComputedStyle(probe).marginTop===content.gap,provider+' '+mode+' list density leaves content settings unchanged');
          const minimum=value==='compact'?26:44;
          check(originalRows.filter(node=>node.getBoundingClientRect().height).every(node=>node.getBoundingClientRect().height>=minimum),provider+' '+mode+' '+value+' retains its density target minimum');
          const titles=originalRows.slice(0,2).map(node=>node.querySelector('strong').getBoundingClientRect()),centerDistance=titles[1].top+titles[1].height/2-titles[0].top-titles[0].height/2;
          if(mode==='project'&&value==='compact'){
            const heading=list.querySelector('.project-group-name').getBoundingClientRect();
            for(const distance of [titles[1].top-titles[0].bottom,titles[0].top-heading.bottom])
              check(distance>=3.9&&distance<=6.5,provider+' compact title boxes stay separated by 4–6px: '+distance);
          }
          centers.push(centerDistance);heights.push(height+parseFloat(style.marginBottom));measurements.push({width:innerWidth,provider,mode,density:value,height,padding,minimum,centerDistance,metaGap:meta?metaGap:null,anchor:anchor.dataset.id,offset});
        }
        check(heights[0]<heights[1]&&heights[1]<heights[2],provider+' '+mode+' has distinct row spacing even when the minimum target height applies');
        check(centers[0]<centers[1]-4,provider+' '+mode+' compact visibly shortens adjacent title center spacing');
        await change('list-session-gap',9);await change('list-header-gap',12);await change('list-density','relaxed');
        check(getComputedStyle(first).marginBottom==='9px'&&getComputedStyle(probe).marginTop===content.gap,provider+' '+mode+' custom chat gap stays independent of both densities');
        if(mode==='project'){
          check(originalRows.every(node=>!node.querySelector('small,.session-source,.ds-session-type,time')),provider+' project rows contain only titles and activity');
          check(getComputedStyle(selected).backgroundColor!==getComputedStyle(first).backgroundColor,provider+' project keeps its selected background in list mode');
          const summary=list.querySelector('summary'),icon=summary.querySelector('.project-group-icon'),open=getComputedStyle(icon).getPropertyValue('--project-folder-icon');
          summary.parentElement.open=false;check(getComputedStyle(icon).getPropertyValue('--project-folder-icon')!==open,provider+' folder icon reflects its collapsed state');summary.parentElement.open=true;
          check(Math.abs(first.getBoundingClientRect().top-summary.getBoundingClientRect().bottom-12)<=1,provider+' custom heading gap measures 12px');
          const remote=list.querySelector('.project-group-icon.remote');check(!!remote&&remote.closest('summary').querySelector('.project-group-host').textContent==='ssh-demo',provider+' SSH has a separate icon and host label without invented connectivity');
          const header=list.querySelectorAll('.project-group>summary')[1];list.scrollTop+=header.getBoundingClientRect().top-list.getBoundingClientRect().top+12;await frame();
          const anchor=firstVisible(list),offset=anchor.getBoundingClientRect().top-list.getBoundingClientRect().top;
          await change('list-density','compact');
          check(firstVisible(list)===anchor&&Math.abs(anchor.getBoundingClientRect().top-list.getBoundingClientRect().top-offset)<=1,provider+' keeps its partially visible project heading');
          if(provider==='codex')check(originalRows.find(node=>node.dataset.id==='density-1').getAttribute('aria-label').includes('侧边聊天'),provider+' project preserves orphaned-chat status accessibly');
        }else{
          check(!!first.querySelector('small span')?.textContent&&!!first.querySelector('time')?.textContent&&!!labels[0],provider+' recent retains location source and last input time');
        }
        await restore({...saved(),listFontSize:null,listSessionGap:null,listHeaderGap:0});
      }
    }
    return {passed:checks.length,checks,measurements};
  }finally{probe.remove();localStorage.setItem('bridge-appearance',JSON.stringify(original));await restore(original);}
}

function showProjectListPreview(){
  clientNavigation.provider='codex';document.getElementById('app').classList.remove('desktop-mode');desktopSessions.container.hidden=true;
  const now=1795800000000;
  listRows=[['assets','DEMOA','local','此电脑','资料整理'],['ssh','api','fixture-ssh','ssh-demo','接口联调'],['notes-a','示例','local','此电脑','检查示例列表与输入框样式'],['notes-b','示例','local','此电脑','检查示例项目的跨平台显示效果']].map(([id,projectName,host,hostLabel,title],index)=>({id,projectName,host,hostLabel,title,projectKey:host+'|'+projectName,recency:now-index,access:{source:'desktop'},lastUserInputAt:now}));
  currentId='notes-a';currentHost='local';document.getElementById('list-mode').value='project';listRenderStamp='';renderList();
  for(const group of document.querySelectorAll('#sessions .project-group'))group.open=group.querySelector('.project-group-name').textContent==='示例';
}
