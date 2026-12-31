'use strict';
// Appearance is cached locally; authenticated gateways can share display settings
// across entry URLs without changing native client or account settings.
const ChatLayoutPreferences=typeof ChatPreferences==='undefined'?require('./chat-preferences.js'):ChatPreferences;
const ChatAppearance=(()=>{
  const defaults={theme:'system',accent:'#4664ed',fontSize:16,codeSize:13,density:'standard',listFontSize:null,listDensity:'standard',listSessionGap:null,listHeaderGap:0,showReasoning:true,showProcess:true,showToolImages:true,showActivity:true,showComputer:true,showPushplus:true,showAccounts:true,showFileThumbnails:true,chatLayouts:ChatLayoutPreferences.layouts()};
  function normalize(value={}){
    if(!value||typeof value!=='object')value={};
    return {chatLayouts:ChatLayoutPreferences.layouts(value.chatLayouts),theme:['system','light','dark'].includes(value.theme)?value.theme:defaults.theme,
      accent:/^#[0-9a-f]{6}$/i.test(value.accent)?value.accent:defaults.accent,
      fontSize:Number.isInteger(value.fontSize)&&value.fontSize>=10&&value.fontSize<=32?value.fontSize:defaults.fontSize,
      codeSize:Number.isInteger(value.codeSize)&&value.codeSize>=8&&value.codeSize<=28?value.codeSize:defaults.codeSize,
      density:['compact','standard','relaxed'].includes(value.density)?value.density:defaults.density,
      listFontSize:Number.isInteger(value.listFontSize)&&value.listFontSize>=10&&value.listFontSize<=28?value.listFontSize:defaults.listFontSize,
      listDensity:['compact','standard','relaxed'].includes(value.listDensity)?value.listDensity:['compact','standard','relaxed'].includes(value.density)?value.density:defaults.listDensity,
      listSessionGap:Number.isInteger(value.listSessionGap)&&value.listSessionGap>=0&&value.listSessionGap<=40?value.listSessionGap:defaults.listSessionGap,
      listHeaderGap:Number.isInteger(value.listHeaderGap)&&value.listHeaderGap>=0&&value.listHeaderGap<=40?value.listHeaderGap:defaults.listHeaderGap,
      showReasoning:typeof value.showReasoning==='boolean'?value.showReasoning:defaults.showReasoning,
      showProcess:typeof value.showProcess==='boolean'?value.showProcess:defaults.showProcess,
      showToolImages:typeof value.showToolImages==='boolean'?value.showToolImages:defaults.showToolImages,
      showPushplus:typeof value.showPushplus==='boolean'?value.showPushplus:defaults.showPushplus,
      showAccounts:typeof value.showAccounts==='boolean'?value.showAccounts:defaults.showAccounts,
      showFileThumbnails:typeof value.showFileThumbnails==='boolean'?value.showFileThumbnails:defaults.showFileThumbnails,
      showComputer:typeof value.showComputer==='boolean'?value.showComputer:defaults.showComputer,
      showActivity:typeof value.showActivity==='boolean'?value.showActivity:defaults.showActivity};
  }
  function luminance(hex){
    const rgb=hex.match(/[0-9a-f]{2}/gi).map(v=>parseInt(v,16)/255).map(v=>v<=.04045?v/12.92:((v+.055)/1.055)**2.4);
    return rgb[0]*.2126+rgb[1]*.7152+rgb[2]*.0722;
  }
  function contrast(a,b){const x=luminance(a),y=luminance(b);return (Math.max(x,y)+.05)/(Math.min(x,y)+.05);}
  function colors(accent,dark){
    const background=dark?'#17181c':'#ffffff';
    let text=accent;
    const rgb=accent.match(/[0-9a-f]{2}/gi).map(v=>parseInt(v,16));
    for(let step=1;contrast(text,background)<4.5&&step<=20;step++){
      text='#'+rgb.map(v=>Math.round(v+((dark?255:0)-v)*step/20).toString(16).padStart(2,'0')).join('');
    }
    return {text,ink:contrast(accent,'#ffffff')>=contrast(accent,'#000000')?'#ffffff':'#000000'};
  }
  return {defaults,normalize,colors};
})();
if(typeof module!=='undefined')module.exports=ChatAppearance;

function appearanceStepper(row,label,min,max,unit,onChange){
  const group=document.createElement('div'),output=document.createElement('output');
  group.className='value-stepper';
  output.setAttribute('role','spinbutton');
  output.setAttribute('aria-valuemin',min);
  output.setAttribute('aria-valuemax',max);
  let current=min;
  const step=value=>{
    const next=Math.max(min,Math.min(max,value));
    if(next===current||output.getAttribute('aria-disabled')==='true')return;
    update(next);onChange(next);
  };
  const button=(symbol,direction)=>{
    const b=document.createElement('button');b.type='button';b.textContent=symbol;
    b.onclick=()=>step(current+direction);
    return b;
  };
  const less=button('−',-1),more=button('+',1);
  group.append(less,output,more);row.append(group);
  group.onkeydown=event=>{
    const keys={ArrowUp:current+1,ArrowRight:current+1,ArrowDown:current-1,ArrowLeft:current-1,Home:min,End:max};
    if(!Object.hasOwn(keys,event.key)||event.altKey||event.ctrlKey||event.metaKey)return;
    event.preventDefault();step(keys[event.key]);
  };
  function update(value,disabled=false){
    current=Number(value);
    const name=BridgeI18n.t(label);
    less.setAttribute('aria-label',BridgeI18n.t('减小{label}').replace('{label}',name));
    more.setAttribute('aria-label',BridgeI18n.t('增大{label}').replace('{label}',name));
    output.setAttribute('aria-label',name);
    output.setAttribute('aria-valuenow',current);
    output.setAttribute('aria-valuetext',current+' '+unit);
    output.setAttribute('aria-disabled',String(disabled));
    output.tabIndex=disabled?-1:0;output.textContent=current+' '+unit;
    less.disabled=disabled||current<=min;more.disabled=disabled||current>=max;
  }
  return {update,get value(){return current;}};
}

if(typeof document!=='undefined')(()=>{
  const get=id=>document.getElementById(id),root=document.documentElement;
  const key='bridge-appearance',system=window.matchMedia('(prefers-color-scheme: dark)');
  let saved;try{saved=JSON.parse(localStorage.getItem(key));}catch{}
  let settings=ChatAppearance.normalize(saved),previewSettings=null;
  const composer=get('composer');
  function preserveReading(change){
    const timeline=typeof chatTimeline==='undefined'?null:chatTimeline;
    const anchor=timeline?.capture(),bottom=timeline?.following;
    const lists=[...document.querySelectorAll('.sessions')].filter(list=>list.clientHeight>0).map(list=>{
      const top=list.getBoundingClientRect().top,scroll=list.scrollTop;
      const rows=scroll>0?[...list.querySelectorAll('.session')].filter(node=>node.getBoundingClientRect().height>0):[],index=rows.findIndex(node=>node.getBoundingClientRect().bottom>top),row=rows[index];
      return {list,scroll,row,previous:rows[index-1],offset:row?row.getBoundingClientRect().top-top:0};
    });
    change();
    requestAnimationFrame(()=>{
      if(timeline&&timeline===chatTimeline)timeline.restore(anchor,bottom);
      for(const {list,scroll,row,previous,offset} of lists){
        if(!list.isConnected||!list.clientHeight)continue;
        if(row?.isConnected&&list.contains(row)){
          const bounds=row.getBoundingClientRect(),gap=previous?.isConnected?bounds.top-previous.getBoundingClientRect().bottom:Infinity;
          const visibleOffset=Math.min(Math.max(offset,1-bounds.height),gap);
          list.scrollTop+=bounds.top-list.getBoundingClientRect().top-visibleOffset;
        }
        else list.scrollTop=scroll;
      }
    });
  }
  function save(notify=true){try{localStorage.setItem(key,JSON.stringify(settings));}catch{}if(notify)document.dispatchEvent(new CustomEvent('bridge-appearance-change',{detail:{...settings}}));}
  function apply(values=previewSettings||settings){
    const settings=values;
    const dark=settings.theme==='dark'||settings.theme==='system'&&(window.BridgeNativeTheme?.dark??system.matches);
    const colors=ChatAppearance.colors(settings.accent,dark);
    root.dataset.theme=dark?'dark':'light';root.dataset.density=settings.density;root.dataset.listDensity=settings.listDensity;
    root.dataset.showActivity=String(settings.showActivity);
    root.dataset.showComputer=String(settings.showComputer);get('appearance-computer').checked=settings.showComputer;
    root.dataset.showPushplus=String(settings.showPushplus);root.dataset.showAccounts=String(settings.showAccounts);
    root.dataset.showFileThumbnails=String(settings.showFileThumbnails);
    get('appearance-file-thumbnails').checked=settings.showFileThumbnails;
    window.BridgeWorkbench?.setThumbnails(settings.showFileThumbnails);
    get('appearance-pushplus').checked=settings.showPushplus;get('appearance-accounts').checked=settings.showAccounts;
    root.dataset.showReasoning=String(settings.showReasoning);root.dataset.showProcess=String(settings.showProcess);
    root.dataset.showToolImages=String(settings.showToolImages);
    get('appearance-tool-images').checked=settings.showToolImages;
    if(typeof chatTimeline!=='undefined')chatTimeline?.setVisibility(settings);
    root.style.setProperty('--accent',settings.accent);
    root.style.setProperty('--accent-ink',colors.ink);
    root.style.setProperty('--green',colors.text);
    root.style.setProperty('--soft',settings.accent+(dark?'29':'12'));
    root.style.setProperty('--message-size',settings.fontSize+'px');
    root.style.setProperty('--code-size',settings.codeSize+'px');
    for(const [name,value] of [['--session-font-size',settings.listFontSize],['--session-meta-size',settings.listFontSize===null?null:Math.max(10,settings.listFontSize-3)],['--session-source-size',settings.listFontSize===null?null:Math.max(10,settings.listFontSize-4)],['--session-gap',settings.listSessionGap]]){
      if(value===null)root.style.removeProperty(name);else root.style.setProperty(name,value+'px');
    }
    root.style.setProperty('--session-header-gap',settings.listHeaderGap+'px');
    document.querySelector('meta[name="theme-color"]').content=dark?'#17181c':'#ffffff';
    for(const [id,value] of Object.entries({theme:settings.theme,accent:settings.accent,density:settings.density}))get('appearance-'+id).value=value;
    steppers.font.update(settings.fontSize);steppers.code.update(settings.codeSize);
    listControls();
    window.BridgeChatCustomization?.apply(settings);
    get('appearance-activity').checked=settings.showActivity;get('appearance-reasoning').checked=settings.showReasoning;get('appearance-process').checked=settings.showProcess;
    document.querySelectorAll('[data-accent]').forEach(button=>button.setAttribute('aria-pressed',String(button.dataset.accent===settings.accent.toLowerCase())));
  }
  function listControls(){
    const font=settings.listFontSize??(BridgeLayout.isCompactViewport()?14:13),gap=settings.listSessionGap??{compact:0,standard:2,relaxed:4}[settings.listDensity];
    for(const [id,value] of [['list-font',font],['list-session-gap',gap],['list-header-gap',settings.listHeaderGap]]){
      steppers[id].update(value);
    }
    get('appearance-list-density').value=settings.listDensity;
  }
  window.BridgeAppearance={get:()=>structuredClone(settings),preview:values=>preserveReading(()=>{previewSettings=ChatAppearance.normalize(values);apply();}),cancelPreview:()=>preserveReading(()=>{previewSettings=null;apply();}),commit:values=>preserveReading(()=>{previewSettings=null;settings=ChatAppearance.normalize(values);apply();save();})};
  function change(values){preserveReading(()=>{settings=ChatAppearance.normalize({...settings,...values});apply();save();if(Object.hasOwn(values,'theme'))document.dispatchEvent(new CustomEvent('bridge-theme-change',{detail:{theme:settings.theme}}));});}
  function nativeTheme(){
    const value=window.BridgeNativeTheme;
    if(!value||!['system','light','dark'].includes(value.theme)||typeof value.dark!=='boolean')return;
    preserveReading(()=>{settings=ChatAppearance.normalize({...settings,theme:value.theme});apply();save(false);});
  }
  document.addEventListener('bridge-native-theme',nativeTheme);
  document.addEventListener('bridge-appearance-restored',event=>{preserveReading(()=>{settings=ChatAppearance.normalize(event.detail);apply();});});
  const resizeMessage=()=>composerToolbar.resizeInput();
  const chatStyle=get('chat').style;
  const composerSize=new ResizeObserver(([entry])=>{
    const height=Math.ceil(entry.borderBoxSize?.[0]?.blockSize??composer.getBoundingClientRect().height);
    const value=height+'px';
    if(chatStyle.getPropertyValue('--composer-height')!==value)chatStyle.setProperty('--composer-height',value);
  });
  composerSize.observe(composer,{box:'border-box'});
  const pageState=new MutationObserver(()=>document.body.classList.toggle('chat-detail',!get('app').hidden&&get('app').classList.contains('chat-open')));
  pageState.observe(get('app'),{attributes:true,attributeFilter:['hidden','class']});
  document.querySelectorAll('[data-open-appearance]').forEach(button=>button.onclick=()=>{get('appearance-dialog').showModal();window.loadNotificationDefaults?.();});
  get('chat-details-button').onclick=()=>window.openCodexSessionMenu(get('chat-details-button'));
  // This script is loaded after app.js, which binds the existing close controls.
  get('appearance-language').onchange=()=>{get('phone-language').value=get('appearance-language').value;get('phone-language').onchange();get('appearance-language').value=BridgeI18n.language();};
  get('appearance-theme').onchange=()=>change({theme:get('appearance-theme').value});
  get('appearance-accent').oninput=()=>change({accent:get('appearance-accent').value});
  const steppers={};
  for(const [id,key] of Object.entries({font:'fontSize',code:'codeSize','list-font':'listFontSize',
      'list-session-gap':'listSessionGap','list-header-gap':'listHeaderGap'})){
    const row=get('appearance-'+id);
    steppers[id]=appearanceStepper(row,row.firstElementChild.dataset.i18n,+row.dataset.min,+row.dataset.max,'px',
      value=>change({[key]:value}));
  }
  document.addEventListener('bridge-language',()=>apply());
  get('appearance-density').onchange=()=>change({density:get('appearance-density').value});
  get('appearance-list-density').onchange=()=>change({listDensity:get('appearance-list-density').value});
  get('appearance-reasoning').onchange=()=>change({showReasoning:get('appearance-reasoning').checked});
  get('appearance-computer').onchange=()=>change({showComputer:get('appearance-computer').checked});
  get('appearance-activity').onchange=()=>change({showActivity:get('appearance-activity').checked});
  get('appearance-file-thumbnails').onchange=()=>change({showFileThumbnails:get('appearance-file-thumbnails').checked});
  get('appearance-process').onchange=()=>change({showProcess:get('appearance-process').checked});
  get('appearance-tool-images').onchange=()=>change({showToolImages:get('appearance-tool-images').checked});
  document.querySelectorAll('[data-accent]').forEach(button=>button.onclick=()=>change({accent:button.dataset.accent}));
  get('appearance-pushplus').onchange=()=>change({showPushplus:get('appearance-pushplus').checked});
  get('appearance-accounts').onchange=()=>change({showAccounts:get('appearance-accounts').checked});
  get('appearance-reset').onclick=()=>change(ChatAppearance.defaults);
  system.addEventListener('change',()=>{if(settings.theme==='system')preserveReading(apply);});
  window.addEventListener('resize',listControls);
  const revealMessage=()=>composerToolbar.setCollapsed(false);
  window.BridgePresentation={resizeMessage,openChat:()=>requestAnimationFrame(revealMessage),showError:revealMessage};
  apply();nativeTheme();resizeMessage();
  document.body.classList.toggle('chat-detail',!get('app').hidden&&get('app').classList.contains('chat-open'));
})();
