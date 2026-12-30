'use strict';
(() => {
  const t=text=>BridgeI18n.t(text),surfaces=new Set();
  const densityGap={compact:4,standard:6,relaxed:8};
  const foldingKeys=['processDefault','runningGroupsOpen','expandProcessGroups','runningDetails','completedDetailsOpen'];
  const labels={copy:'复制',quote:'引用',speak:'朗读',edit:'编辑并重新发送',fork:'从这里分支',revert:'撤销',time:'时间',files:'文件',terminal:'终端',git:'Git',sideChat:'侧边聊天',agents:'子智能体'};
  let settings=BridgeAppearance.get(),editor=null;
  const node=(tag,cls='',text)=>{const n=document.createElement(tag);n.className=cls;if(text!==undefined)n.textContent=t(text);return n;};
  function button(text,click,label){const b=node('button','plain',text);b.type='button';b.onclick=click;if(label){b.setAttribute('aria-label',t(label));b.title=t(label);}return b;}
  const layoutOf=surface=>BridgeLayout.isCompactViewport(surface.clientWidth||innerWidth)?'narrow':'wide';
  function activeSurface(){return [...surfaces].find(n=>n.clientWidth&&n.clientHeight)||document.getElementById('chat');}
  function wrapCard(card,value){
    card.dataset.wrap=String(value);const wrap=card.querySelector('.chat-process-action:not(.chat-process-copy)');
    if(wrap){wrap.setAttribute('aria-pressed',String(value));wrap.setAttribute('aria-label',t(value?'取消自动换行':'自动换行'));wrap.title=wrap.getAttribute('aria-label');}
  }
  function applySurface(surface,layout=layoutOf(surface)){
    const p=ChatPreferences.resolve(settings,layout),gap=densityGap[p.density];
    // Expanding a real, unloaded turn can fetch its history. Rehearse those
    // changes only in the local sample until the user saves.
    const sample=surface===editor?.preview;
    if(editor&&!sample){
      const saved=BridgeAppearance.get().chatLayouts[layout];
      for(const key of foldingKeys)p[key]=saved[key];
    }
    surface.dataset.chatLayout=layout;surface.dataset.chatDensity=p.density;surface.dataset.actionStyle=p.actionStyle;
    surface.dataset.workspaceMode=p.workspaceMode;
    for(const [key,value] of Object.entries({'--message-size':p.fontSize+'px','--message-meta-size':(p.metaSize??p.fontSize)+'px','--code-size':p.codeSize+'px','--message-gap':gap+'px','--process-gap':(p.processGap??gap)+'px','--message-leading':{compact:1.6,standard:1.8,relaxed:2}[p.density],'--turn-gap':{compact:6,standard:8,relaxed:10}[p.density]+'pt','--bubble-padding':(p.bubblePadding??gap)+'px','--message-icon-size':p.iconSize+'px','--user-actions-align':p.userAlign,'--assistant-actions-align':p.assistantAlign,'--process-max-height':p.processHeight?p.processHeight+'dvh':'none'}))surface.style.setProperty(key,value);
    p.actionOrder.forEach((id,index)=>{surface.style.setProperty('--action-'+id+'-order',index);surface.style.setProperty('--action-'+id+'-display',p.hiddenActions.includes(id)?'none':id==='time'?'block':'inline-flex');});
    const previous=surface.__chatPreferences;
    surface.__chatPreferences=p;
    if(previous){
      if(previous.inputOpen!==p.inputOpen||previous.outputOpen!==p.outputOpen)for(const card of surface.querySelectorAll('.chat-activity-card[data-part]')){const key=card.dataset.part==='input'?'inputOpen':'outputOpen';if(previous[key]!==p[key]&&card.tagName==='DETAILS')chatSetDisclosure(card,p[key]);}
      if(previous.codeWrap!==p.codeWrap)for(const card of surface.querySelectorAll('.chat-activity-card'))wrapCard(card,p.codeWrap);
      if(foldingKeys.some(key=>previous[key]!==p[key]))for(const control of surface.querySelectorAll('.chat-turn-completion'))control.__chatRefreshFolding?.(p,sample);
    }
    surface.__workbench?.updateNavigation?.();
  }
  function apply(value){settings=value;for(const surface of surfaces)applySurface(surface);if(editor){applySurface(editor.preview,editor.layout);editor.simulation?.refresh();}}
  const observer=new ResizeObserver(entries=>{for(const {target} of entries)if(target.clientWidth)applySurface(target);});
  function register(surface){if(surfaces.has(surface))return;surfaces.add(surface);observer.observe(surface);applySurface(surface);}
  function close(save=false){
    if(!editor)return;const state=editor;editor=null;
    state.simulation.dispose();state.disposeSplitter();state.confirm?.remove();
    if(save)BridgeAppearance.commit({...BridgeAppearance.get(),chatLayouts:state.draft.chatLayouts});
    else{
      BridgeAppearance.cancelPreview();
      for(const [card,open,wrap] of state.reading){
        if(card.tagName==='DETAILS')chatSetDisclosure(card,open);
        wrapCard(card,wrap!=='false');
      }
    }
    state.dialog.classList.add('is-closing');
    const finish=()=>{state.dialog.close();state.dialog.remove();state.opener?.focus?.({preventScroll:true});};
    if(matchMedia('(prefers-reduced-motion: reduce)').matches)finish();else setTimeout(finish,160);
  }
  function confirm(title,actions){
    if(editor.confirm)return;
    const state=editor,dialog=node('dialog','chat-customization-confirm'),heading=node('h2','',title),buttons=node('div','chat-customization-confirm-actions');
    heading.id='chat-customization-confirm-title';dialog.setAttribute('aria-labelledby',heading.id);state.confirm=dialog;
    const dismiss=()=>{dialog.close();dialog.remove();state.confirm=null;};
    for(const [label,action,style] of actions){const b=button(label,()=>{dismiss();action?.();});if(style)b.classList.add(style);buttons.append(b);}
    dialog.append(heading,buttons);document.body.append(dialog);
    dialog.addEventListener('cancel',event=>{event.preventDefault();dismiss();});dialog.showModal();
  }
  function fullPreview(value){
    const state=editor;state.full=value;state.dialog.classList.toggle('is-full-preview',value);
    state.title.textContent=t(value?'示例会话':'自定义界面');state.exit.textContent=t(value?'退出预览':'取消');
    state.exit.focus({preventScroll:true});
  }
  function requestExit(){
    if(!editor)return;
    if(editor.confirm){editor.confirm.dispatchEvent(new Event('cancel',{cancelable:true}));return;}
    if(editor.full){fullPreview(false);return;}
    if(JSON.stringify(editor.draft.chatLayouts)===JSON.stringify(editor.original.chatLayouts)){close();return;}
    confirm('有未保存的设置',[['保存并退出',()=>close(true),'primary'],['放弃修改',()=>close(),'destructive'],['继续编辑']]);
  }
  function setupSplitter(state,body,handle){
    const key='bridge-chat-customization-split';let ratios={narrow:.5,wide:.5};
    try{const saved=JSON.parse(localStorage.getItem(key));for(const layout of ['narrow','wide'])if(Number.isFinite(saved?.[layout]))ratios[layout]=Math.max(0,Math.min(1,saved[layout]));}catch{}
    const mode=()=>BridgeLayout.isCompactViewport()?'narrow':'wide';
    let current=.5;
    const resize=(value,remember=true)=>{
      if(state.full)return;
      const layout=mode(),narrow=layout==='narrow',size=narrow?body.clientHeight:body.clientWidth;
      if(!size)return;
      const first=narrow?120:300,second=narrow?160:300,enough=size>=first+second+24;
      const minimum=enough?(first+12)/size:.5,maximum=enough?1-(second+12)/size:.5;
      current=Math.max(minimum,Math.min(maximum,value));
      const timeline=state.simulation.timeline,anchor=timeline.capture(),following=timeline.following;
      body.style.setProperty('--chat-preview-ratio',current*100+'%');
      timeline.restore(anchor,following);
      handle.setAttribute('aria-orientation',narrow?'horizontal':'vertical');
      handle.setAttribute('aria-valuemin',String(Math.round(minimum*100)));handle.setAttribute('aria-valuemax',String(Math.round(maximum*100)));handle.setAttribute('aria-valuenow',String(Math.round(current*100)));
      if(remember){ratios[layout]=current;try{localStorage.setItem(key,JSON.stringify(ratios));}catch{}}
    };
    const dispose=BridgeSplitter.bind({handle,container:body,axis:()=>mode()==='narrow'?'y':'x',getRatio:()=>current,setRatio:resize,enabled:()=>!state.full,onDrag:value=>body.classList.toggle('is-resizing',value)});
    const observer=new ResizeObserver(()=>resize(ratios[mode()],false));observer.observe(body);
    state.resetSplit=()=>resize(.5);state.disposeSplitter=()=>{observer.disconnect();dispose();};
  }
  async function open(surface=activeSurface()){
    if(editor){editor.dialog.focus();return;}
    await BridgeFeatures.load('chat');
    if(editor)return;
    const original=BridgeAppearance.get(),dialog=node('dialog','chat-customization'),head=node('header','chat-customization-head');
    const title=node('h2','','自定义界面');title.id='chat-customization-title';dialog.setAttribute('aria-labelledby',title.id);
    const exit=button('取消',requestExit);head.append(title,exit);dialog.append(head);
    const scope=node('div','chat-customization-scope');scope.setAttribute('role','group');scope.setAttribute('aria-label',t('布局'));
    const preview=node('div','chat-customization-preview');preview.setAttribute('aria-label',t('示例会话'));
    const previewControls=node('div','chat-preview-controls'),stateSelect=node('select');stateSelect.setAttribute('aria-label',t('示例运行状态'));
    for(const [value,label] of [['inProgress','运行中'],['completed','已完成'],['failed','运行失败'],['interrupted','已停止'],['needsInput','等待回复'],['needsApproval','等待授权']]){const option=node('option','',label);option.value=value;stateSelect.append(option);}stateSelect.value='completed';
    const previewActions=node('div','chat-preview-actions');previewActions.append(button('恢复分区比例',()=>editor.resetSplit()),button('全屏预览',()=>fullPreview(true)));previewControls.append(stateSelect,previewActions);
    const content=node('div','chat-customization-content'),footer=node('footer','chat-customization-footer');
    const reading=[...surfaces].flatMap(surface=>[...surface.querySelectorAll('.chat-activity-card')].map(n=>[n,n.open,n.dataset.wrap]));
    editor={reading,original,draft:structuredClone(original),dialog,title,exit,layout:layoutOf(surface),preview,content,opener:document.activeElement};
    applySurface(preview,editor.layout);
    editor.simulation=new ChatCustomizationPreview({surface:preview,node,button,layout:()=>editor.layout});
    editor.simulation.onState=value=>stateSelect.value=value;stateSelect.onchange=()=>editor.simulation.setState(stateSelect.value);
    for(const [id,label] of [['narrow','窄屏'],['wide','宽屏']]){const b=button(label,()=>{editor.layout=id;render();});b.dataset.layout=id;scope.append(b);}
    const reset=button('恢复默认',()=>confirm(editor.layout==='narrow'?'恢复窄屏默认设置？':'恢复宽屏默认设置？',[
      ['恢复默认',()=>{editor.draft.chatLayouts[editor.layout]=ChatPreferences.defaults(editor.layout);previewChange();render();},'primary'],['取消']
    ]));
    const save=button('保存',()=>close(true));save.classList.add('primary');footer.append(reset,save);
    const body=node('div','chat-customization-body'),divider=node('div','chat-customization-divider');divider.tabIndex=0;divider.setAttribute('role','separator');divider.setAttribute('aria-label',t('调整预览与设置区域'));
    body.append(preview,divider,content);dialog.append(scope,previewControls,body,footer);document.body.append(dialog);setupSplitter(editor,body,divider);
    dialog.addEventListener('cancel',event=>{event.preventDefault();requestExit();});
    dialog.addEventListener('close',()=>{if(editor?.dialog===dialog){dialog.showModal();requestExit();}});
    render();dialog.showModal();
  }
  function previewChange(){
    editor.draft={...BridgeAppearance.get(),chatLayouts:editor.draft.chatLayouts};
    BridgeAppearance.preview(editor.draft);applySurface(editor.preview,editor.layout);
    const resolved=ChatPreferences.resolve(editor.draft,editor.layout);
    for(const row of editor.content.querySelectorAll('[data-slider]')){
      const key=row.dataset.slider,input=row.querySelector('input[type=range]');
      if(editor.draft.chatLayouts[editor.layout][key]!==null)continue;
      input.value=key==='metaSize'?resolved.fontSize:key==='bubblePadding'||key==='processGap'?densityGap[resolved.density]:resolved[key];
      row.querySelector('output').textContent=input.value+' '+row.dataset.unit;
    }
  }
  function change(key,value){editor.draft.chatLayouts[editor.layout][key]=value;previewChange();}
  function render(){
    const {dialog,content,layout,draft}=editor,p=draft.chatLayouts[layout],resolved=ChatPreferences.resolve(draft,layout);
    dialog.querySelectorAll('[data-layout]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.layout===layout)));
    content.replaceChildren();applySurface(editor.preview,layout);editor.simulation.refresh();
    function section(title){const field=node('fieldset'),legend=node('legend','',title);field.append(legend);content.append(field);return field;}
    function select(parent,label,key,options){const row=node('label','chat-customization-row'),name=node('span','',label),input=node('select');input.setAttribute('aria-label',t(label));
      for(const [value,text] of options){const option=node('option','',text);option.value=value;input.append(option);}input.value=p[key]??'';
      input.onchange=()=>change(key,input.value===''?null:input.value);row.append(name,input);parent.append(row);return input;}
    function slider(parent,label,key,min,max,value,unit='px',follow=false){const row=node('label','chat-customization-slider'),name=node('span','',label),output=node('output'),input=node('input');row.dataset.slider=key;row.dataset.unit=unit;input.type='range';input.min=min;input.max=max;input.step=1;input.value=value;input.setAttribute('aria-label',t(label));output.textContent=value+' '+unit;
      input.oninput=()=>{output.textContent=input.value+' '+unit;change(key,Number(input.value));};row.append(name,output,input);
      if(follow){const inherited=node('label','chat-customization-follow'),check=node('input');check.type='checkbox';check.checked=p[key]===null;input.disabled=check.checked;
        check.onchange=()=>{input.disabled=check.checked;change(key,check.checked?null:Number(input.value));};inherited.append(check,node('span','',key==='metaSize'?'跟随正文':'跟随外观设置'));row.append(inherited);}
      parent.append(row);}
    function toggle(parent,label,key){const row=node('label','chat-customization-row'),check=node('input');check.type='checkbox';check.checked=p[key];check.onchange=()=>change(key,check.checked);row.append(node('span','',label),check);parent.append(row);}
    const text=section('文字与间距');
    slider(text,'正文字号','fontSize',10,32,resolved.fontSize,'px',true);slider(text,'操作与时间字号','metaSize',10,32,p.metaSize??resolved.fontSize,'px',true);slider(text,'代码字号','codeSize',8,28,resolved.codeSize,'px',true);
    select(text,'阅读间距','density',[['','跟随外观设置'],['compact','紧凑'],['standard','标准'],['relaxed','宽松']]);
    slider(text,'气泡内边距','bubblePadding',0,24,p.bubblePadding??densityGap[resolved.density],'px',true);
    const actions=section('消息操作');select(actions,'按钮样式','actionStyle',[['icons','图标'],['text','文字'],['both','图标与文字']]);slider(actions,'图标大小','iconSize',14,28,p.iconSize);
    const align=[['start','靠左'],['center','居中'],['end','靠右']];select(actions,'用户操作对齐','userAlign',align);select(actions,'回复操作对齐','assistantAlign',align);orderControls(actions,'actionOrder',ChatPreferences.actions,'hiddenActions');
    const process=section('中间过程');foldingControls(process,p,layout);
    slider(process,'步骤间距','processGap',0,24,p.processGap??densityGap[resolved.density],'px',true);
    const limit=node('label','chat-customization-row'),check=node('input');check.type='checkbox';check.checked=p.processHeight!==0;check.onchange=()=>{change('processHeight',check.checked?35:0);render();};limit.append(node('span','','限制过程区域高度'),check);process.append(limit);
    if(p.processHeight)slider(process,'最大高度','processHeight',20,60,p.processHeight,'%');
    toggle(process,'默认展开输入','inputOpen');toggle(process,'默认展开输出','outputOpen');toggle(process,'代码自动换行','codeWrap');
    const workspace=section('工作区');select(workspace,'标签栏','workspaceMode',[['auto','按需显示'],['pinned','固定显示']]);orderControls(workspace,'toolOrder',ChatPreferences.tools);
  }
  function foldingControls(parent,p,layout){
    const compact=layout==='narrow',table=node('table','chat-folding');
    const head=table.createTHead().insertRow(),body=table.createTBody();
    for(const text of ['默认展开','运行中','完成后'])head.append(node('th','',text));
    const running=chatProcessDefaults(p,compact,'inProgress'),completed=chatProcessDefaults(p,compact,'completed');
    function row(label,icon){
      const tr=body.insertRow(),name=node('th'),title=node('span');
      name.scope='row';title.append(icon,node('span','',label));name.append(title);tr.append(name);return tr;
    }
    function preview(key,value,phase){
      change(key,value);
      editor.simulation.previewFolding(phase,key);
    }
    function check(tr,label,on,update){
      const hit=node('label'),input=node('input');input.type='checkbox';input.checked=on;
      input.setAttribute('aria-label',t(label));input.onchange=()=>update(input.checked);
      hit.append(input);tr.insertCell().append(hit);
    }
    const turn=row('用时',BridgeUIIcons.create('time'));
    function setTurn(phase){
      const mode=running.turn?(completed.turn?'open':'running'):(completed.turn?'completed':'closed');
      preview('processDefault',running.turn&&completed.turn===!compact?'auto':mode,phase);
    }
    check(turn,'运行中展开用时',running.turn,on=>{running.turn=on;setTurn('inProgress');});
    check(turn,'完成后展开用时',completed.turn,on=>{completed.turn=on;setTurn('completed');});
    if(compact){
      const group=row('思考与执行',chatProcessIcon('process'));
      check(group,'运行中展开思考与执行',running.group,on=>preview('runningGroupsOpen',on,'inProgress'));
      check(group,'完成后展开思考与执行',completed.group,on=>preview('expandProcessGroups',on,'completed'));
    }
    const step=row('执行详情',chatProcessIcon('command')),mode=node('select');
    mode.setAttribute('aria-label',t('运行中展开执行详情'));
    for(const [value,label] of [['closed','全部收起'],['active','仅执行中'],['open','全部展开']]){
      const option=node('option','',label);option.value=value;mode.append(option);
    }
    mode.value=p.runningDetails;mode.onchange=()=>preview('runningDetails',mode.value,'inProgress');
    step.insertCell().append(mode);
    check(step,'完成后展开执行详情',p.completedDetailsOpen,on=>preview('completedDetailsOpen',on,'completed'));
    parent.append(table);
  }
  function orderControls(parent,key,allowed,hiddenKey){
    const list=node('div','chat-customization-order'),values=editor.draft.chatLayouts[editor.layout][key];
    const reorder=(id,target)=>{const from=values.indexOf(id),to=values.indexOf(target);if(from<0||to<0||from===to)return;values.splice(from,1);values.splice(to,0,id);for(const item of values)list.append([...list.children].find(n=>n.dataset.item===item));update();previewChange();};
    function update(){[...list.children].forEach((row,i)=>{row.querySelector('[data-move=up]').disabled=i===0;row.querySelector('[data-move=down]').disabled=i===values.length-1;});}
    for(const id of values.filter(id=>allowed.includes(id))){const row=node('div','chat-customization-order-row');row.dataset.item=id;
      const drag=button('⠿',()=>{});drag.classList.add('chat-customization-drag');drag.setAttribute('aria-label',t('拖动排序')+' '+t(labels[id]));
      drag.onpointerdown=e=>{if(e.button!==0)return;drag.setPointerCapture(e.pointerId);row.classList.add('is-dragging');};
      drag.onpointermove=e=>{if(!drag.hasPointerCapture(e.pointerId))return;const target=document.elementFromPoint(e.clientX,e.clientY)?.closest('.chat-customization-order-row');if(target?.parentElement===list){reorder(id,target.dataset.item);drag.setPointerCapture(e.pointerId);row.classList.add('is-dragging');}};
      drag.onpointerup=e=>{if(drag.hasPointerCapture(e.pointerId))drag.releasePointerCapture(e.pointerId);row.classList.remove('is-dragging');};drag.onlostpointercapture=()=>row.classList.remove('is-dragging');
      const name=node('span','chat-customization-order-name');name.append(BridgeUIIcons.create(id),node('span','chat-customization-order-label',labels[id]));row.append(drag,name);
      if(hiddenKey){const visible=node('input');visible.type='checkbox';visible.checked=!editor.draft.chatLayouts[editor.layout][hiddenKey].includes(id);visible.setAttribute('aria-label',t('显示')+' '+t(labels[id]));visible.onchange=()=>{const hidden=editor.draft.chatLayouts[editor.layout][hiddenKey];change(hiddenKey,visible.checked?hidden.filter(x=>x!==id):[...hidden,id]);};row.append(visible);}
      for(const [direction,delta,label] of [['up',-1,'上移'],['down',1,'下移']]){const b=button(direction==='up'?'↑':'↓',()=>reorder(id,values[values.indexOf(id)+delta]));b.dataset.move=direction;b.setAttribute('aria-label',t(label)+' '+t(labels[id]));row.append(b);}list.append(row);
    }
    update();parent.append(list);
  }
  window.BridgeChatCustomization={apply,open,register,preferences:element=>element?.closest?.('[data-chat-layout]')?.__chatPreferences||ChatPreferences.resolve(settings,BridgeLayout.isCompactViewport()?'narrow':'wide')};
  document.querySelectorAll('.conversation-surface').forEach(register);
  const appearance=document.getElementById('appearance-dialog');
  appearance?.querySelector('[data-open-chat-customization]')?.addEventListener('click',()=>{appearance.close();open();});
})();
