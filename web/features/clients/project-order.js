'use strict';
function desktopProjectKey(row,project){
  return JSON.stringify([row.host||'local',Object.hasOwn(row,'projectId')||row.sectionId?row.backend||'desktop':'',row.projectId??project,row.sectionId||'']);
}
// Reorder only complete project containers. Filtered-out projects keep their
// saved slots; newly discovered projects stay in the provider's default order.
function arrangeChatProjects(root,identity,provider){
  if(!/^[a-f0-9]{64}$/.test(identity||'')||window.OfflineChatReader?.cold)return;
  const groups=Array.from(root.children).filter(node=>node.classList.contains('project-group'));
  if(groups.length<2)return;
  const key='project-order-v1:'+identity+':'+provider;
  let saved=[],storage;
  try{
    storage=window.BridgeLocalStateStorage||localStorage;
    const order=JSON.parse(storage.getItem(key)||'[]');
    if(Array.isArray(order))saved=[...new Set(order.filter(id=>typeof id==='string'))];
  }catch{}
  const rank=new Map(saved.map((id,i)=>[id,i]));
  groups.sort((a,b)=>(rank.get(a.dataset.project)??rank.size)-(rank.get(b.dataset.project)??rank.size));
  function update(){
    for(const [index,group] of groups.entries()){
      const buttons=group.querySelectorAll('.project-move');
      buttons[0].disabled=index===0;buttons[1].disabled=index===groups.length-1;
    }
  }
  for(const group of groups){
    const bar=document.createElement('span');bar.className='project-order';
    for(const step of [-1,1]){
      const button=document.createElement('button');button.className='project-move';button.type='button';
      button.title=BridgeI18n.language()==='en'?(step<0?'Move project up':'Move project down'):(step<0?'上移项目':'下移项目');
      button.setAttribute('aria-label',button.title);button.dataset.direction=step<0?'up':'down';
      button.onclick=event=>{
        event.stopPropagation();event.preventDefault();
        const position=groups.indexOf(group),other=groups[position+step];
        if(!other)return;
        const order=new Set(saved);
        for(const item of groups)order.add(item.dataset.project);
        saved=[...order];
        const a=saved.indexOf(group.dataset.project),b=saved.indexOf(other.dataset.project);
        [saved[a],saved[b]]=[saved[b],saved[a]];
        try{storage.setItem(key,JSON.stringify(saved));}catch{}
        groups[position]=other;groups[position+step]=group;
        if(step<0)other.before(group);else other.after(group);
        update();
        const focus=button.disabled?bar.querySelector('button:enabled'):button;
        focus?.focus({preventScroll:true});bar.scrollIntoView({block:'nearest'});
      };
      bar.append(button);
    }
    group.querySelector('summary').append(bar);
    root.append(group);
  }
  update();
}
