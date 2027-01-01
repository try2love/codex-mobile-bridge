'use strict';
function bindChatListToolbar(toolbar){
  const selects=[...toolbar.querySelectorAll('select')];
  const measure=document.createElement('span');
  measure.style.cssText='position:absolute;visibility:hidden;white-space:pre;pointer-events:none';
  document.body.append(measure);
  const update=()=>{
    for(const select of selects){
      const style=getComputedStyle(select);
      measure.style.font=style.font;
      measure.style.letterSpacing=style.letterSpacing;
      measure.textContent=select.selectedOptions[0]?.textContent||'';
      // Reserve the native arrow and its spacing; only the selected label determines width.
      select.style.width=Math.ceil(measure.getBoundingClientRect().width+30)+'px';
    }
  };
  const later=()=>requestAnimationFrame(update);
  toolbar.addEventListener('change',update);
  document.addEventListener('bridge-language',later);
  window.addEventListener('resize',update);
  if(typeof ResizeObserver!=='undefined')new ResizeObserver(update).observe(toolbar);
  later();
}
function chatProjectSummary(node,project,row){
  const summary=node('summary'),icon=node('span','project-group-icon'),name=node('span','project-group-name',project);
  icon.setAttribute('aria-hidden','true');name.title=project;summary.append(icon,name);
  const host=row.host||'local',remote=host!=='local'&&!host.startsWith('codex:')&&!host.startsWith('wsl:')&&row.runtime!=='wsl'&&row.access?.runtime!=='wsl';
  const wsl=row.runtime==='wsl'||row.access?.runtime==='wsl'||host.startsWith('wsl:');
  if(remote||wsl){if(remote)icon.classList.add('remote');const label=node('span','project-group-host',row.hostLabel||host);label.title=(remote?'SSH':'WSL')+' · '+(row.hostLabel||host);summary.append(label);}
  return summary;
}
function isCodexEntry(id){return typeof id==='string'&&/^(?:wsl|codex):[0-9a-f]{32}$/.test(id);}
function isCodexClient(id){return id==='codex'||isCodexEntry(id);}
function clientShortName(id,name){
  return id==='antigravity'&&name==='Antigravity'?'AGY':name;
}

// Keep the pressed text node alive across status refreshes. Replacing it
// between pointerdown and pointerup can cancel the click in WebKit.
function updateNavigationLabel(node,label){
  if(node.textContent!==label)node.textContent=label;
}

class ClientNavigation {
  constructor({view,request,notify}) {
    Object.assign(this,{view,request,notify});this.clients=[];this.revision=0;this.pending=new Set();this.restoreClientSelection();
    view.startAntigravity=surface=>{
      const control=ClientLifecycle.antigravityControl(this.clients.find(row=>row.id==='antigravity'),surface);
      if(control?.payload.operation==='start')return this.controlAntigravity(control);
    };
    this.heading=document.querySelector('#sidebar .list-heading');this.sidebar=document.getElementById('sidebar');
    this.listToggle=document.createElement('button');this.listToggle.type='button';this.listToggle.className='chat-list-toggle';this.view.list.id='desktop-chat-list';this.listToggle.setAttribute('aria-controls','sidebar desktop-chat-list');this.listToggle.onclick=()=>{this.preference('chat-list-collapsed',!this.preference('chat-list-collapsed',undefined,false));this.paintChatList();};document.getElementById('app').append(this.listToggle);
    this.footer=document.querySelector('.sidebar-foot');this.footer.classList.add('client-functions');
    this.navigation=document.createElement('div');this.navigation.className='client-navigation';this.sidebar.append(this.navigation);this.navigation.append(this.footer);
    document.addEventListener('bridge-channels-ready',()=>{if(this.clientPicker)this.clientPicker.disabled=false;});
    this.switcher=document.createElement('nav');this.switcher.className='client-switch';this.switcher.dataset.i18nAriaLabel='切换应用';this.switcher.setAttribute('aria-label',BridgeI18n.t('切换应用'));this.switchDock=document.createElement('div');this.switchDock.className='client-switch-dock';this.switchToggle=document.createElement('button');this.switchToggle.type='button';this.switchToggle.className='plain';this.switchToggle.id='client-switch-toggle';this.switcher.id='client-switch';this.switchToggle.setAttribute('aria-controls',this.switcher.id);this.switchToggle.onclick=()=>{if(this.switchToggle.hidden)return;this.preference('switch-collapsed',!this.preference('switch-collapsed',undefined,false));this.paint();document.getElementById('appearance-dialog').close();};this.switchDock.append(this.switcher);this.navigation.append(this.switchDock);
    document.getElementById('harness-open').hidden=true;
    this.footer.querySelector(':scope > span')?.remove();
    const make=(label,action)=>{const b=document.createElement('button');b.type='button';b.className='plain';b.dataset.i18n=label;b.textContent=BridgeI18n.t(label);b.onclick=action;return b;};
    this.manage=make('应用管理',()=>this.openManager());this.manage.id='clients-button';
    const reader=window.OfflineChatReader;
    if(reader?.cold){
      // A bundled offline document cannot follow the online app's home URL.
      this.home=make('返回电脑列表',()=>reader.close?reader.close():reader.back());
      this.home.removeAttribute('data-i18n');
    }else{
      this.home=document.createElement('a');this.home.className='plain';this.home.textContent=BridgeI18n.t('返回电脑列表');
      this.syncHome();new MutationObserver(()=>this.syncHome()).observe(document.documentElement,{attributes:true,attributeFilter:['class']});
    }
    this.home.id='computers-button';this.home.dataset.i18nAriaLabel='返回电脑列表';this.home.setAttribute('aria-label',BridgeI18n.t('返回电脑列表'));
    this.footer.append(this.manage,this.home);
    document.getElementById('logout').hidden=true;
    this.badge=document.createElement('span');this.badge.className='client-badge';
    const headingTitle=this.heading.querySelector('h2');this.clientPicker=document.createElement('button');this.clientPicker.type='button';this.clientPicker.className='client-picker plain';this.clientPicker.setAttribute('aria-haspopup','dialog');this.clientPicker.setAttribute('aria-expanded','false');this.clientPicker.append(this.badge);headingTitle.replaceChildren(this.clientPicker);this.clientPicker.onclick=()=>this.openClientPicker();
    this.switchPosition=0;this.switchNodes=new Map();
    this.switcher.addEventListener('scroll',()=>{if(this.restoringSwitch||!this.switcher.clientWidth)return;this.switchPosition=this.switcher.scrollLeft;this.paintSwitchOverflow();},{passive:true});
    for(const [direction,label,symbol] of [[-1,'向左滚动应用','‹'],[1,'向右滚动应用','›']]){const arrow=document.createElement('button');arrow.type='button';arrow.className='client-switch-arrow '+(direction<0?'previous':'next');arrow.textContent=symbol;arrow.dataset.i18nAriaLabel=label;arrow.setAttribute('aria-label',BridgeI18n.t(label));arrow.hidden=true;arrow.onclick=()=>this.switcher.scrollBy({left:direction*this.switcher.clientWidth*.7,behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});this.switchDock.append(arrow);}
    for(const event of ['pointerdown','touchstart','wheel','keydown'])this.switcher.addEventListener(event,()=>{cancelAnimationFrame(this.switchFrame);this.restoringSwitch=false;this.switchPosition=this.switcher.scrollLeft;},{passive:true});
    this.switchResize=typeof ResizeObserver==='undefined'?null:new ResizeObserver(()=>this.restoreSwitchPosition());this.switchResize?.observe(this.switcher);
    this.computer=document.getElementById('connected-computer');this.computerName=document.getElementById('computer-name');
    const more=this.heading.querySelector('.appearance-button')||make('•••',()=>{});more.textContent='•••';more.className='list-more appearance-button plain';more.dataset.i18nAriaLabel='详细设置';more.setAttribute('aria-label',BridgeI18n.t('详细设置'));more.onclick=()=>{document.getElementById('appearance-dialog').showModal();window.loadNotificationDefaults?.();};this.heading.append(more);
    this.heading.addEventListener('click',e=>{if(e.target.closest('#new-chat')&&!isCodexClient(this.provider)){e.preventDefault();e.stopImmediatePropagation();if(this.clients.find(row=>row.id===this.provider)?.capabilities?.create===false){notify('请先在原 App 中创建聊天');return;}if(this.provider)this.view.create().catch(error=>notify(error.message));}},true);
    const preferences=document.getElementById('appearance-activity').closest('fieldset');
    for(const [key,label] of [['clients','应用管理']]){const row=document.createElement('label'),box=document.createElement('input');row.className='display-option';box.type='checkbox';box.id='appearance-'+key;box.checked=this.preference(key);box.onchange=()=>{this.preference(key,box.checked);this.paint();};const caption=document.createElement('span');caption.dataset.i18n=label;caption.textContent=BridgeI18n.t(label);row.append(caption,box);preferences.append(row);}
    const oldShortcuts=document.getElementById('appearance-accounts').closest('fieldset');
    for(const [id,label] of [['appearance-accounts','账号管理'],['appearance-pushplus','显示第三方通知入口']]){const row=document.getElementById(id).closest('label'),caption=row.querySelector('span');caption.dataset.i18n=label;caption.textContent=BridgeI18n.t(label);preferences.append(row);}
    if(BridgeHost.isLegacySharedRelay())document.getElementById('appearance-pushplus').closest('label').hidden=true;
    oldShortcuts.hidden=true;
    const settings=document.getElementById('appearance-dialog');this.settingsActions=document.createElement('div');this.settingsActions.className='settings-action-row';settings.querySelector('.picker-head').after(this.settingsActions);this.settingsActions.append(this.switchToggle);
    const switchPreferences=document.createElement('fieldset');switchPreferences.className='appearance-section';const switchTitle=document.createElement('legend');switchTitle.dataset.i18n='底部应用切换';switchTitle.textContent=BridgeI18n.t('底部应用切换');switchPreferences.append(switchTitle);
    preferences.after(switchPreferences);this.switchPreferences=switchPreferences;
    const swipeRow=document.createElement('label'),swipeBox=document.createElement('input'),swipeCaption=document.createElement('span');swipeRow.className='display-option';swipeBox.type='checkbox';swipeBox.id='appearance-swipe-clients';swipeBox.checked=this.preference('swipe-clients',undefined,true);swipeBox.onchange=()=>{this.preference('swipe-clients',swipeBox.checked);this.cancelListSwipe();};swipeCaption.dataset.i18n='左右滑动切换应用';swipeCaption.textContent=BridgeI18n.t('左右滑动切换应用');swipeRow.append(swipeCaption,swipeBox);switchPreferences.append(swipeRow);this.bindListGestures();
    const applications=make('应用管理',()=>{settings.close();this.openManager();});applications.dataset.i18nAriaLabel='应用管理';applications.setAttribute('aria-label',BridgeI18n.t('应用管理'));this.settingsNotifications=make('第三方通知',()=>{if(BridgeHost.isLegacySharedRelay())return;settings.close();this.notifications.click();});this.settingsNotifications.removeAttribute('data-i18n');this.settingsNotifications.dataset.i18nAriaLabel='第三方通知';this.settingsNotifications.setAttribute('aria-label',BridgeI18n.t('第三方通知'));this.settingsActions.append(applications,this.settingsNotifications,document.getElementById('open-session-diagnostics'));
    const messageAction=document.getElementById('open-message-management'),oldMessageRow=messageAction.parentElement;
    this.settingsActions.append(...['cli-connections-button','history-transfer-open','transfer-usage','open-chat-customization','open-suggestion-settings','open-message-management','open-read-diagnostics'].map(id=>document.getElementById(id)));
    const markRead=make('全部已读',async()=>{
      if(!this.provider||markRead.disabled)return;
      markRead.disabled=true;
      try{await this.markAllRead();}finally{markRead.disabled=false;}
    });
    markRead.id='mark-all-read';markRead.hidden=true;this.heading.querySelector('.list-actions').prepend(markRead);
    this.view.onIndicatorsChanged=()=>this.syncReadAction();
    if(!oldMessageRow.children.length)oldMessageRow.remove();
    this.account=document.getElementById('accounts-button');this.notifications=document.getElementById('pushplus-settings');
    // Older native shells move these controls after page load. Keep the new
    // two-row navigation intact while preserving their native home action.
    const restore=()=>{
      if(this.footer.parentElement!==this.navigation)this.navigation.prepend(this.footer);
      this.footer.querySelector('a[href="codexbridge://home"]:not(#computers-button)')?.remove();
      if(this.notifications.parentElement!==this.footer)this.footer.insertBefore(this.notifications,this.manage);
    };
    new MutationObserver(restore).observe(document.body,{childList:true});
    new MutationObserver(restore).observe(settings,{childList:true});
    document.querySelector('#chat .chat-info').before(this.icon('codex'));
    new MutationObserver(()=>document.body.classList.toggle('gateway-authenticated',!document.getElementById('app').hidden)).observe(document.getElementById('app'),{attributes:true,attributeFilter:['hidden']});
    document.addEventListener('bridge-language',()=>{this.paint();BridgeI18n.apply();});
    window.BridgeUpdates?.listen({kind:'clients'},()=>this.refresh({silent:true}),{
      active:()=>!document.getElementById('app').hidden&&!this.hasUncertain(),
    });this.paint();
  }
  syncHome(){
    const native=BridgeHost.hasNativeLayout();
    this.home.hidden=!native&&!window.BridgeCloudWeb;
    this.home.href=native?'codexbridge://home':'/';
  }
  restoreClientSelection(){
    this.provider=localStorage.getItem('bridge-client')||'codex';const requested=new URLSearchParams(location.search).get('client');
    if(requested&&/^[a-z][a-z0-9:-]*$/.test(requested))this.provider=requested;
    if(isCodexEntry(this.provider)){this.initialHost=this.provider;this.codexEntry=this.provider;this.provider='codex';if(this.initialHost.startsWith('wsl:'))localStorage.setItem('bridge-client','codex');}
  }
  paintSettingsActions(){
    this.settingsNotifications.hidden=BridgeHost.isLegacySharedRelay();
    const count=[...this.settingsActions.children].filter(node=>!node.hidden).length;
    this.settingsActions.classList.toggle('three-actions',count===3);
    this.settingsActions.classList.toggle('two-actions',count===2);
  }
  preference(key,value,fallback=true){if(value!==undefined)localStorage.setItem('navigation:'+key,String(value));const saved=localStorage.getItem('navigation:'+key);return saved==null?fallback:saved!=='false';}
  bindListGestures(){
    this.swipeSnapshots=new Map();
    window.addEventListener('resize',()=>this.cancelListSwipe());
    document.addEventListener('visibilitychange',()=>this.cancelListSwipe());
    new MutationObserver(()=>{if(document.getElementById('app').hidden){this.cancelListSwipe();this.swipeSnapshots.clear();}}).observe(document.getElementById('app'),{attributes:true,attributeFilter:['hidden']});
    for(const list of [this.sidebar,this.view.list]){
      list.addEventListener('touchstart',event=>this.listTouch('start',event,list),{passive:true});
      list.addEventListener('touchmove',event=>this.listTouch('move',event,list),{passive:false});
      list.addEventListener('touchend',event=>this.listTouch('end',event,list),{passive:false});
      list.addEventListener('touchcancel',()=>this.cancelListSwipe(),{passive:true});
      list.addEventListener('click',event=>{if(Date.now()<(this.suppressListClickUntil||0)){event.preventDefault();event.stopImmediatePropagation();}},true);
    }
  }
  listTouch(phase,event,list){
    if(!this.preference('swipe-clients',undefined,true)||document.querySelector('dialog[open]')||this.clients.filter(c=>c.enabled).length<2){this.cancelListSwipe();return;}
    if(phase==='start'){
      const settling=this.swipePreview;
      if(settling?.commitTarget&&settling.provider===this.activeClient()&&this.clients.some(client=>client.id===settling.commitTarget&&client.enabled))this.choose(settling.commitTarget).catch(error=>this.notify(error.message));
      this.cancelListSwipe();const touch=event.touches[0],control=event.target.closest('input,select,textarea,button,a,[contenteditable="true"],summary');
      if(event.touches.length!==1||!touch||touch.clientX<28||touch.clientX>innerWidth-28||event.target.closest('.list-heading,.chat-list-toolbar,.client-navigation')||(control&&!control.closest('.session'))||window.getSelection()?.toString())return;
      this.listGesture={list,paintList:isCodexClient(this.provider)?this.sidebar:this.view.list,provider:this.activeClient(),id:touch.identifier,x:touch.clientX,y:touch.clientY,time:Date.now(),horizontal:false};return;
    }
    const gesture=this.listGesture;if(!gesture||gesture.list!==list)return;if(gesture.provider!==this.activeClient()){this.cancelListSwipe();return;}
    if(event.touches.length>(phase==='end'?0:1)){this.cancelListSwipe();return;}
    const touch=[...(phase==='end'?event.changedTouches:event.touches)].find(t=>t.identifier===gesture.id);if(!touch){this.cancelListSwipe();return;}
    const dx=touch.clientX-gesture.x,dy=touch.clientY-gesture.y;
    if(!gesture.horizontal){
      if(Math.abs(dy)>10&&Math.abs(dy)>=Math.abs(dx)/1.5){this.cancelListSwipe();return;}
      if(Math.abs(dx)>12&&Math.abs(dx)>Math.abs(dy)*1.5)gesture.horizontal=true;
    }
    if(gesture.horizontal&&event.cancelable)event.preventDefault();
    if(phase!=='end'){if(gesture.horizontal)this.dragListSwipe(gesture,dx);return;}this.listGesture=null;
    if(!gesture.horizontal)return;this.suppressListClickUntil=Date.now()+400;
    const enabled=this.clients.filter(c=>c.enabled),index=enabled.findIndex(c=>c.id===this.activeClient()),next=enabled[index+(dx<0?1:-1)];
    this.finishListSwipe(gesture,dx,Math.abs(dx)>=60?next?.id:null);
  }
  swipeRows(){return isCodexClient(this.provider)?document.getElementById('sessions'):this.view.rowsRoot;}
  copySwipeRows(source){
    const clone=source.cloneNode(true);clone.classList.add('client-swipe-rows');
    const gutter=source.offsetWidth-source.clientWidth;
    if(gutter>0)clone.style.paddingRight=(parseFloat(getComputedStyle(source).paddingRight)+gutter)+'px';
    // A preview is visual only: no duplicate IDs, focus targets or native actions.
    for(const node of [clone,...clone.querySelectorAll('*')]){
      for(const attr of [...node.attributes])if(['id','name','href','autofocus'].includes(attr.name)||attr.name.startsWith('on'))node.removeAttribute(attr.name);
    }
    return {clone,scroll:source.scrollTop};
  }
  rememberSwipeList(){
    const source=this.swipeRows();if(!source.getBoundingClientRect().width)return;
    this.swipeSnapshots.set(this.activeClient(),{...this.copySwipeRows(source),epoch:this.view.providerReadEpochs.get(this.provider),language:BridgeI18n.language()});
  }
  cancelListSwipe(){
    this.listGesture=null;const preview=this.swipePreview;if(!preview)return;
    this.swipePreview=null;for(const animation of preview.animations||[])animation.cancel();preview.root.remove();
  }
  dragListSwipe(gesture,dx){
    const enabled=this.clients.filter(c=>c.enabled),index=enabled.findIndex(c=>c.id===gesture.provider),next=enabled[index+(dx<0?1:-1)],direction=dx<0?1:-1;
    let preview=this.swipePreview;
    if(preview&&(preview.next!==next?.id||preview.direction!==direction)){this.cancelListSwipe();this.listGesture=gesture;preview=null;}
    if(!preview){
      const source=this.swipeRows(),rect=source.getBoundingClientRect(),listRect=(gesture.paintList||gesture.list).getBoundingClientRect();
      const root=document.createElement('div');root.className='client-swipe-preview';root.setAttribute('aria-hidden','true');root.inert=true;
      Object.assign(root.style,{left:listRect.left+'px',top:rect.top+'px',width:listRect.width+'px',height:Math.max(0,this.navigation.getBoundingClientRect().top-rect.top)+'px'});
      const current=document.createElement('div'),incoming=document.createElement('div');current.className=incoming.className='client-swipe-page';
      const currentRows=this.copySwipeRows(source);current.append(currentRows.clone);root.append(current,incoming);
      const title=document.createElement('div');title.className='client-swipe-caption';
      if(next){
        title.append(this.icon(next.id),document.createTextNode(next.name));incoming.append(title);
        const snapshot=this.swipeSnapshots.get(next.id),saved=snapshot?.language===BridgeI18n.language()&&(isCodexClient(next.id)||this.view.providerViews.has(next.id)&&snapshot?.epoch===this.view.providerReadEpochs.get(next.id))?snapshot:null;
        if(saved){const rows=saved.clone.cloneNode(true);incoming.append(rows);incoming._rows=rows;incoming._scroll=saved.scroll;}
        else{
          // Use only already-prefetched titles; previewing never starts a request.
          const rows=document.createElement('div');rows.className='sessions client-swipe-rows';
          const cached=isCodexClient(next.id)?null:this.view.providerViews.get(next.id);
          if(next.id===this.activeClient()&&isCodexClient(next.id)){const savedCodex=this.copySwipeRows(document.getElementById('sessions'));incoming._rows=savedCodex.clone;incoming._scroll=savedCodex.scroll;incoming.append(savedCodex.clone);}
          else{for(const row of (cached?.rows||[]).filter(row=>!row.archived).slice(0,30)){const item=document.createElement('div'),label=document.createElement('strong');item.className='session';label.textContent=row.title||BridgeI18n.t('新会话');item.append(label);rows.append(item);}incoming.append(rows);}
        }
      }
      document.body.append(root);currentRows.clone.scrollTop=currentRows.scroll;if(incoming._rows)incoming._rows.scrollTop=incoming._scroll;
      preview=this.swipePreview={root,current,incoming,next:next?.id,direction,width:listRect.width,provider:gesture.provider};
    }
    preview.offset=next?Math.max(-preview.width,Math.min(preview.width,dx)):Math.sign(dx)*Math.min(52,Math.abs(dx)*.22);
    preview.current.style.transform=`translate3d(${preview.offset}px,0,0)`;
    preview.incoming.style.transform=`translate3d(${preview.offset+preview.direction*preview.width}px,0,0)`;
  }
  async finishListSwipe(gesture,dx,next){
    this.dragListSwipe(gesture,dx);const preview=this.swipePreview,commit=next&&preview.next===next;
    preview.commitTarget=commit?next:null;
    const end=commit?-preview.direction*preview.width:0;
    try{
      if(!window.matchMedia('(prefers-reduced-motion: reduce)').matches){
        preview.animations=[preview.current,preview.incoming].map((node,i)=>node.animate([{transform:node.style.transform},{transform:`translate3d(${end+i*preview.direction*preview.width}px,0,0)`}],{duration:commit?210:180,easing:'cubic-bezier(.22,.7,.22,1)',fill:'forwards'}));
        await Promise.all(preview.animations.map(animation=>animation.finished));
      }
      if(this.swipePreview!==preview)return;
      if(commit&&this.activeClient()===gesture.provider&&this.clients.some(client=>client.id===next&&client.enabled))this.choose(next).catch(error=>this.notify(error.message));
    }catch(error){if(error.name!=='AbortError')this.notify(error.message);}
    finally{if(this.swipePreview===preview)this.cancelListSwipe();}
  }
  activeClient(){return this.provider==='codex'&&this.codexEntry?.startsWith('codex:')?this.codexEntry:this.provider;}
  syncSwitchPreferences(){
    if(!this.switchPreferences)return;
    const signature=JSON.stringify(this.clients.map(({id,name})=>[id,name]));if(this.switchPreferencesSignature===signature)return;this.switchPreferencesSignature=signature;
    this.switchPreferences.querySelectorAll('[data-client-switch]').forEach(row=>row.remove());
    const anchor=this.switchPreferences.querySelector('p');
    for(const client of this.clients){const row=document.createElement('label'),box=document.createElement('input'),caption=document.createElement('span');row.className='display-option';row.dataset.clientSwitch=client.id;box.type='checkbox';box.id='appearance-switch-'+client.id;box.checked=this.preference('switch:'+client.id);box.onchange=()=>{this.preference('switch:'+client.id,box.checked);this.paint();};caption.textContent=client.name;row.append(caption,box);this.switchPreferences.insertBefore(row,anchor);}
  }
  visibleClients(){return this.clients.filter(client=>client.enabled&&this.preference('switch:'+client.id));}
  icon(id){const n=document.createElement('span');n.className='client-icon client-'+id;n.setAttribute('aria-hidden','true');const img=document.createElement('img');img.src=(globalThis.BridgeRelayBase||'')+'/client-icons/'+ClientIdentity.family(id)+'.png';img.alt='';n.append(img);return n;}
  applyClients(data){
    if(data.instanceError&&data.instanceError!==this.instanceError)this.notify(data.instanceError);this.instanceError=data.instanceError||'';
    this.clientsKnown=true;
    this.clients=data.clients;this.wslSupported=data.wslSupported??this.wslSupported;this.gatewayRunning=data.gatewayRunning??this.gatewayRunning;
    this.wslDistributions=data.wslDistributions??this.wslDistributions;
    this.enabledClients=this.managementClients().filter(client=>client.enabled).map(client=>client.id);
    this.windowsSession=data.windowsSession??this.windowsSession;
    this.syncViewClients();
    this.syncSwitchPreferences();
    if(data.computer){this.computer.dataset.deviceName=data.computer;this.computerName.textContent=data.computer;document.dispatchEvent(new Event('bridge-computer'));}
    const enabled=this.clients.filter(c=>c.enabled);
    const active=this.activeClient(),id=enabled.some(c=>c.id===active)?active:enabled[0]?.id||null;
    if(this.pendingChatLink){this.paint();}
    else if(id!==active||this.view.provider!==(isCodexClient(id)?'codex':id||'codex'))this.choose(id,{activate:false,fromStatus:true}).catch(error=>this.notify(error.message));
    else{if(id&&this.view.previewOnly)this.view.confirmCachedList();this.paint();}
    this.onClientStates?.(this.clients);
  }
  async refresh({silent=false}={}){
    if(this.loading||this.pending.size||this.choosing||document.hidden||document.getElementById('app').hidden)return;
    this.loading=true;const revision=this.revision,initialClients=this.clients,visit=this.listVisit;
    try{const data=await ClientLifecycle.request(signal=>this.request('/api/clients',undefined,signal),{timeout:this.statusTimeout??25000,uncertain:false,message:'客户端状态读取超时，请重试。'});if(revision===this.revision){this.statusPending=data.pending===true;if(data.refreshError)throw Error(data.refreshError);if(!this.statusPending){ClientLifecycle.reconcile(this.operationFailures,this.managementClients(data.clients));this.applyClients(data);}}}
    catch(error){if(!(silent&&this.clientsKnown))this.notify(error.message);return false;}finally{this.loading=false;this.paint();}
    // A selection during startup invalidates the old read. Fetch the names for
    // the new selection, but never carry a read across clear() or logout.
    if(visit!==this.listVisit&&initialClients===this.clients&&!this.clientsKnown&&!this.clients.length){
      return this.refresh({silent});
    }
    if(this.clientsKnown&&this.pendingChatLink&&!document.getElementById('app').hidden){const {hash,openCodex}=this.pendingChatLink;this.pendingChatLink=null;try{await this.openChatLink(hash,openCodex);}catch(error){this.notify(error.message);}}
  }
  clear(){this.revision++;this.clients=[];this.clientsKnown=false;this.enabledClients=null;this.pendingChatLink=null;this.choosing=null;this.startingWsl=null;this.wslDistributions=[];this.pending.clear();this.operationFailures?.clear();this.swipeSnapshots.clear();}
  async controlAntigravity(control){
    if(!control||this.gatewayRunning===false||this.pending.size||this.choosing||this.hasUncertain())return;
    const {payload,label}=control,stop=payload.operation==='stop';
    if(stop&&!window.confirm(BridgeI18n.t('确认{action}？请先保存工作。').replace('{action}',BridgeI18n.t(label))))return;
    const launch=this.view.trackRuntime?.(payload);
    this.choosing='antigravity';const revision=++this.revision;this.paint();
    try{
      const result=await ClientLifecycle.request(signal=>this.request('/api/clients',payload,signal),{timeout:35000});
      if(revision!==this.revision)return;
      if(launch)this.view.runtimeStarted(launch,result.connected);
      else{
        this.notify(BridgeI18n.t(control.notice(result)));
        if(this.view.provider==='antigravity'&&this.view.sid)await this.view.detail(this.view.generation,{refresh:true});
      }
    }catch(error){
      if(revision===this.revision){
        if(launch&&error.uncertain)this.view.runtimeStarted(launch,false);
        else this.notify(BridgeI18n.t(error.message));
      }
    }
    finally{
      if(launch?.pending)this.view.endRuntimeCheck(launch);
      if(revision===this.revision){this.choosing=null;this.revision++;this.paint();await this.refresh();}
    }
  }
  async startWsl(distribution){
    if(window.BridgeSharedRelay||!this.gatewayRunning||this.pending.size||this.choosing||this.hasUncertain()||
        !this.wslDistributions?.some(row=>row.distribution===distribution))return;
    this.choosing='start-wsl';this.startingWsl=distribution;const revision=++this.revision;this.paint();
    try{
      const value=await ClientLifecycle.request(signal=>this.request('/api/clients/wsl/start',{distribution},signal),{timeout:this.lifecycleTimeout??120000});
      if(revision!==this.revision)return;
      this.applyClients(value);
      if(value.errors?.length)this.notify(value.errors.map(row=>BridgeI18n.t(row.error)).join('\n'));
      else if(value.wslDistributions?.some(row=>row.distribution===distribution))this.notify(BridgeI18n.t('未发现可接入的 Codex 或 Claude Code 配置'));
    }catch(error){if(revision===this.revision)this.notify(BridgeI18n.t(error.message));}
    finally{if(revision===this.revision){this.startingWsl=null;this.choosing=null;this.revision++;this.paint();}}
  }
  async scanWsl(button){
    if(this.pending.size||this.choosing||this.hasUncertain())return;
    this.choosing='scan-wsl';const revision=++this.revision;button.disabled=true;this.paint();
    try{const value=await this.request('/api/clients',{action:'scan-wsl'});if(revision!==this.revision)return;this.applyClients(value);if(value.errors?.length)this.notify(value.errors.map(row=>row.distribution+'：'+row.error).join('\n'));}
    catch(error){if(revision===this.revision)this.notify(error.message);}
    finally{if(revision===this.revision){this.choosing=null;this.revision++;button.disabled=false;this.paint();}}
  }
  connection(client){return ClientLifecycle.connection({...client,pendingEnable:this.gatewayRunning!==false&&this.pending.has(client.id)&&client.enabled});}
  managementClients(clients=this.clients){return clients.flatMap(client=>client.id==='codex'&&client.entries?.length?client.entries.map(entry=>({...entry,id:entry.id==='desktop'?'codex':entry.id,parentId:'codex'})):client.id==='claude'&&client.entries?.length?[{...client,enabled:client.nativeEnabled??client.enabled,parentId:'claude'},...client.entries.map(entry=>({...entry,parentId:'claude'}))]:[client]);}
  withClientEnabled(id,enabled){return this.clients.map(client=>{if(client.id==='codex'&&client.entries?.length){const entries=client.entries.map(entry=>(entry.id==='desktop'?'codex':entry.id)===id?{...entry,enabled}:entry);return {...client,entries,desktopEnabled:entries.find(entry=>entry.id==='desktop')?.enabled,enabled:entries.some(entry=>entry.enabled)};}if(client.id==='claude'&&client.entries?.length){const entries=client.entries.map(entry=>entry.id===id?{...entry,enabled}:entry),nativeEnabled=client.id===id?enabled:client.nativeEnabled??client.enabled;return {...client,entries,nativeEnabled,enabled:nativeEnabled||entries.some(entry=>entry.enabled)};}return client.id===id?{...client,enabled}:client;});}
  hasUncertain(){return [...(this.operationFailures?.values()||[])].some(value=>value.uncertain);}
  syncViewClients(){this.view.setClientStates?.(this.clients.map(client=>({...client,operationFailure:this.operationFailures?.get(client.id),operationUncertain:this.hasUncertain(),pendingEnable:this.gatewayRunning!==false&&this.pending.has(client.id)&&client.enabled})),id=>this.toggle(id,true),id=>this.initialize(id),()=>this.refresh(),id=>this.reconnect(id));}
  retryOperation(id){const failure=this.operationFailures?.get(id);if(!failure||this.hasUncertain())return;return failure.action==='connect-wsl'?this.connectWsl(id):failure.action==='initialize'?this.initialize(id):this.toggle(id,failure.action==='enable',{connectionMode:failure.connectionMode});}
  async choose(id,{activate=true,fromStatus=false,loadList=true}={}){
    if(/^wsl-claude:[0-9a-f]{32}$/.test(id))id='claude';
    if(!fromStatus)this.pendingChatLink=null;
    this.cancelListSwipe();
    const previousClient=this.activeClient(),host=isCodexEntry(id)?id:undefined;if(host)id='codex';
    const resetCodex=id==='codex'&&!host&&!!this.codexEntry;if(id==='codex')this.codexEntry=host||null;
    if(id)localStorage.setItem('bridge-client',host?.startsWith('codex:')?host:id);
    if(id===this.provider&&this.view.provider===(isCodexClient(id)?'codex':id||'codex')){
      if(host&&host!==previousClient||resetCodex){++this.revision;this.listReadDone=false;this.listVisit=(this.listVisit||0)+1;this.paint();await this.onApplicationChange?.(id,id,{activate,host:host||'local',loadList});}
      return;
    }
    ++this.revision;
    const restoreCodex=id==='codex'&&this.provider===null&&this.view.provider==='codex'&&!this.pending.has('codex');
    this.rememberSwipeList();
    const previous=this.provider;this.listReadDone=false;this.listVisit=(this.listVisit||0)+1;this.provider=id;
    const ready=this.view.choose(isCodexClient(id)?'codex':id||'codex',{loadList});if(restoreCodex)this.view.onSelect?.('codex');this.paint();
    await this.onApplicationChange?.(previous,id,{activate,loadList,...(id==='codex'?{host:host||'local'}:{})});await ready;
  }
  acknowledgeList(provider,value){
    if(provider?.startsWith('wsl:')||provider!==this.provider||document.hidden||document.getElementById('app').hidden||value.connected===false||value.complete===false||value.unavailableHosts?.length)return;
    const list=isCodexClient(provider)?this.sidebar:this.view.list;if(list?.getBoundingClientRect().width===0)return;
    const visit=this.listVisit;const read=value.notificationRead;if(!read||!Number.isSafeInteger(read.cursor))return;
    const client=this.activeClient();
    const body={provider,streamId:read.streamId,through:read.cursor,...(provider==='codex'?{entry:client}:{})};
    this.listBookmark={client,visit,body};
    if(this.listReadDone)return;
    this.listReadDone=true;
    this.request('/api/mobile/events/read',body).catch(()=>{if(this.provider===provider&&this.listVisit===visit)this.listReadDone=false;});
  }
  syncReadAction(){
    const rows=isCodexClient(this.provider)?document.getElementById('sessions'):this.view.rowsRoot;
    document.getElementById('mark-all-read').hidden=!this.provider||!rows.querySelector(
      '.session-indicator.completed,.session-indicator.ended,.session-indicator.unknown');
  }
  async markAllRead(){
    const client=this.activeClient(),provider=this.provider,visit=this.listVisit,bookmark=this.listBookmark;
    const current=()=>client===this.activeClient()&&visit===this.listVisit&&!document.hidden&&!document.getElementById('app').hidden;
    if(!client||!current())return;
    const count=this.readIndicators(client);
    if(window.OfflineChatReader?.enabled||window.OfflineChatReader?.cold){
      this.notify(count?'已清除本机未读标记':'暂无未读标记');return;
    }
    try{
      // A completion can repaint the dots without a complete list reload. For
      // an explicit click take a fresh cursor, without requesting event bodies.
      const {streamId,cursor}=await this.request('/api/mobile/events?after='+Number.MAX_SAFE_INTEGER);
      if(!current())return;
      const previous=bookmark?.client===client&&bookmark.visit===visit?bookmark.body:null;
      if(!streamId||typeof streamId!=='string'||!Number.isSafeInteger(cursor)||cursor<0||
         previous&&(streamId!==previous.streamId||cursor<previous.through))throw Error('Invalid inbox checkpoint');
      await this.request('/api/mobile/events/read',{provider,streamId,through:cursor,...(provider==='codex'?{entry:client}:{})});
      if(current())this.notify('当前客户端已全部标为已读');
    }catch{
      if(current()){
        this.listReadDone=false;
        this.notify('本机未读标记已清除，刷新列表可重试通知同步');
      }
    }
  }
  acknowledgeChat(host,threadId,read){
    if(document.hidden||document.getElementById('app').hidden||!read||read.host!==host||read.threadId!==threadId||
       typeof read.streamId!=='string'||!read.streamId||!Number.isSafeInteger(read.cursor)||read.cursor<0)return;
    const provider=isCodexClient(this.provider)?'codex':this.provider;
    if((host.startsWith('desktop:')?host.slice(8):'codex')!==provider)return;
    const key=JSON.stringify([provider,host,threadId,read.streamId,read.cursor]);
    if(this.chatReadDone===key||this.chatReadPending===key)return;
    this.chatReadPending=key;
    this.request('/api/mobile/events/read',{provider,streamId:read.streamId,through:read.cursor,host,threadId})
      .then(()=>{if(this.chatReadPending===key)this.chatReadDone=key;})
      .catch(()=>{}).finally(()=>{if(this.chatReadPending===key)this.chatReadPending=null;});
  }
  chatTarget(hash){
    try{
      const value=hash.replace(/^#/,''),at=value.indexOf('~'),id=decodeURIComponent(at<0?value:value.slice(0,at)),host=at<0?'local':decodeURIComponent(value.slice(at+1));
      if(!id||id.length>512||host.length>256||/[\x00-\x1f\x7f]/.test(id+host))return null;
      const quota=/^quota-([a-f0-9]{32})-([1-9]\d{0,14})$/.exec(id);
      if(quota&&(host==='local'||/^codex:[a-f0-9]{32}$/.test(host)||host==='desktop:antigravity'))
        return {provider:host==='desktop:antigravity'?'antigravity':'codex',host,route:id,stream:quota[1],sequence:Number(quota[2])};
      if(host.startsWith('desktop:')&&ClientIdentity.desktop(host.slice(8)))return {provider:host.slice(8),id,host};
      if(host.startsWith('desktop:')||!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(id))return null;
      if(host.startsWith('wsl:')&&!isCodexClient(host))return null;
      return {provider:'codex',id,host};
    }catch{return null;}
  }
  async openChatLink(hash,openCodex){
    const target=this.chatTarget(hash);if(!target)return false;
    if(!this.clientsKnown&&!this.clients.length&&!Array.isArray(this.enabledClients)){this.pendingChatLink={hash,openCodex};this.statusPending=true;return true;}
    this.pendingChatLink=null;
    const entry=target.provider==='codex'?(isCodexEntry(target.host)?target.host:'codex'):target.provider;
    const enabled=this.clientsKnown||this.clients.length?this.managementClients().some(client=>client.id===entry&&client.enabled):this.enabledClients.includes(entry);
    if(!enabled){this.notify('尚未启用应用，请打开应用管理。');return true;}
    if(target.route){
      const revision=this.revision,generation=this.view.generation;
      const inbox=await this.request('/api/mobile/events?after='+(target.sequence-1));
      const event=inbox.streamId===target.stream&&inbox.events?.find(row=>row.sequence===target.sequence&&
        row.quotaRoute===target.route&&row.host===target.host&&row.provider===target.provider);
      if(this.revision!==revision||generation!==this.view.generation||document.getElementById('app').hidden)return true;
      await this.choose(entry);
      if(this.activeClient()===entry)this.openQuotaNotice?.(event||{quotaNumber:-1});
      return true;
    }
    const ready=this.choose(isCodexEntry(target.host)?target.host:target.provider,{loadList:false}),generation=this.view.generation,revision=this.revision;await ready;
    if(this.provider!==target.provider||generation!==this.view.generation||revision!==this.revision)return true;
    if(this.view.previewOnly)this.view.confirmCachedList();
    if(isCodexClient(target.provider))await openCodex(target.id,target.host);else await this.view.open(target.id);
    return true;
  }
  async initialize(id){
    const client=this.managementClients().find(row=>row.id===id),state=client&&this.connection(client);if(this.gatewayRunning===false||this.pending.size||this.choosing||this.hasUncertain()||!state||!(state.canInitialize||state.canStartDesktop))return;
    this.choosing=id;++this.revision;this.paint();let confirmed=false;
    try{confirmed=await ClientLifecycle.chooseInitialize(client);}finally{this.choosing=null;this.paint();}
    if(confirmed&&id==='codex'){
      this.pending.add(id);this.operationFailures??=new Map();this.operationFailures.delete(id);++this.revision;this.paint();
      try{
        await ClientLifecycle.request(signal=>this.request('/api/clients',{
          provider:'codex',enabled:true,initializeDesktop:true,...ClientLifecycle.codexInitialization(confirmed)},signal),{timeout:this.lifecycleTimeout??45000});
        this.notify('正在初始化 Codex 连接');
      }catch(error){this.operationFailures.set(id,ClientLifecycle.failure('initialize',error));this.notify(error.message);}
      finally{this.pending.delete(id);++this.revision;await this.refresh();}
      return;
    }
    if(confirmed)return this.toggle(id,true,{initialization:confirmed});
  }
  async selectConnectionMode(id,mode){
    const client=this.managementClients().find(row=>row.id===id);if(!client||this.pending.size||this.choosing||this.hasUncertain())return;
    this.choosing=id;++this.revision;this.paint();let accepted;
    try{accepted=await ClientLifecycle.confirmConnectionMode(client,mode);}finally{this.choosing=null;this.paint();}
    if(accepted){await this.toggle(id,true,{connectionMode:mode});this.notify('已选择连接方式');}
  }
  bindAccountManagement(panel,id){
    const render=()=>{
      const client=this.managementClients().find(row=>row.id===id);
      panel.setManagementAction(ClientLifecycle.connectionModes(client).length>1?{
        client,
        disabled:this.pending.size>0||!!this.choosing||this.hasUncertain(),
        select:mode=>this.selectConnectionMode(id,mode).catch(error=>this.notify(error.message))
      }:null);
    };
    this.accountManagementRenderers??=new Set();this.accountManagementRenderers.add(render);render();
    return ()=>this.accountManagementRenderers.delete(render);
  }
  async toggle(id,enabled,{initialization=false,connectionMode}={}){
    const client=this.managementClients().find(row=>row.id===id);if(this.pending.size||this.choosing||this.hasUncertain()||!client||(enabled&&!(client.selectable??client.configured)))return;
    let quitDesktop=false;
    if(!enabled&&this.gatewayRunning!==false&&client.canQuitDesktop!==false){
      this.choosing=id;++this.revision;this.paint();
      try{quitDesktop=await ClientLifecycle.chooseDisable(client);}
      finally{this.choosing=null;this.paint();}
      if(quitDesktop===null)return;
    }
    const intent={...ClientLifecycle.initializationFields(initialization),...(connectionMode?{connectionMode}:{})};
    const acknowledgeUnavailable=quitDesktop==='recovery',forceDesktop=quitDesktop==='force';quitDesktop=quitDesktop===true||forceDesktop||acknowledgeUnavailable;
    const before=this.clients.map(c=>({...c})),previous=this.provider;
    this.operationFailures??=new Map();this.operationFailures.delete(id);let failed=false;
    this.pending.add(id);this.pendingQuitDesktop=quitDesktop;this.pendingForceDesktop=forceDesktop;++this.revision;
    if(!(id==='codex'&&client.quitConfirmationSupported===true&&quitDesktop&&!forceDesktop))this.applyClients({clients:this.withClientEnabled(id,enabled)});
    try{const data=await ClientLifecycle.toggleRequest(client,{provider:id,enabled,...(!enabled?{quitDesktop}:{}),...(forceDesktop?{forceDesktop:true,forceConfirmed:true}:{}),...(acknowledgeUnavailable?{acknowledgeUnavailable:true}:{}),...intent},(payload,signal)=>this.request('/api/clients',payload,signal),{timeout:this.lifecycleTimeout??45000});this.applyClients(data);if(enabled&&id==='codex'&&previous===null)this.view.onSelect?.('codex');}
    catch(error){failed=true;this.operationFailures.set(id,{...ClientLifecycle.failure(initialization?'initialize':enabled?'enable':forceDesktop?'force':quitDesktop?'quit':'disable',error),connectionMode:intent.connectionMode});this.provider=previous;this.applyClients({clients:before});throw error;}
    finally{this.pending.delete(id);this.pendingQuitDesktop=false;this.pendingForceDesktop=false;++this.revision;this.paint();if(failed)await this.refresh();}
  }
  async updateComponent(client){
    if(this.gatewayRunning===false||this.pending.size||this.choosing||this.hasUncertain())return;
    this.choosing=client.id;
    try{
      const payload=await ClientLifecycle.chooseComponentUpdate(client);
      if(!payload||this.managementClients().find(row=>row.id===client.id)?.componentUpdate?.target!==payload.target)return;
      this.pending.add(client.id);this.revision++;this.paint();
      const result=await ClientLifecycle.request(signal=>this.request('/api/clients',payload,signal),{timeout:90000});
      this.applyClients(result);
    }finally{
      const sent=this.pending.delete(client.id);this.choosing=null;this.revision++;this.paint();
      if(sent)await this.refresh();
    }
  }
  async connectWsl(id){
    const client=this.managementClients().find(row=>row.id===id);
    if(window.BridgeSharedRelay||!client||this.pending.size||this.choosing||this.hasUncertain()||this.gatewayRunning===false||!this.connection(client).canConnectWsl)return;
    this.operationFailures??=new Map();this.operationFailures.delete(id);
    this.pending.add(id);this.connectingWsl=id;++this.revision;this.paint();
    try{await ClientLifecycle.connectWsl(client,(payload,signal)=>this.request('/api/wsl-accounts',payload,signal),{timeout:this.lifecycleTimeout??120000});}
    catch(error){this.operationFailures.set(id,ClientLifecycle.failure('connect-wsl',error));throw error;}
    finally{this.pending.delete(id);this.connectingWsl=null;++this.revision;this.paint();await this.refresh();}
  }
  async reconnect(id){
    const client=this.clients.find(row=>row.id===id);if(this.pending.size||this.hasUncertain()||ClientIdentity.family(id)!=='claude'||!this.connection(client||{}).canReconnect)return;
    this.pending.add(id);this.reconnecting=id;++this.revision;this.paint();
    try{const data=await this.request('/api/clients/claude/reconnect'+(ClientIdentity.entry(id)?'?entry='+encodeURIComponent(id):''),{});this.applyClients(data);const connected=data.clients.find(row=>row.id===id)?.connected;this.notify(connected?'Claude 已连接':'已发起重新连接');if(connected&&this.provider===id)await this.view.refresh();}
    finally{this.pending.delete(id);this.reconnecting=null;++this.revision;this.paint();}
  }
  paintChatList(){
    const collapsed=this.preference('chat-list-collapsed',undefined,false),label=BridgeI18n.t(collapsed?'展开聊天列表':'收起聊天列表');
    if(collapsed&&(this.sidebar.contains(document.activeElement)||this.view.list.contains(document.activeElement)))this.listToggle.focus();
    document.getElementById('app').classList.toggle('chat-list-collapsed',collapsed);
    updateNavigationLabel(this.listToggle,collapsed?'›':'‹');this.listToggle.title=label;this.listToggle.setAttribute('aria-label',label);this.listToggle.setAttribute('aria-expanded',String(!collapsed));
  }
  paint(){
    this.paintChatList();
    for(const render of this.accountManagementRenderers||[])render();
    if((this.listGesture||this.swipePreview)&&(!this.clients.some(c=>c.id===this.activeClient()&&c.enabled)||this.swipePreview&&this.swipePreview.provider!==this.activeClient()))this.cancelListSwipe();
    this.syncViewClients();
    const provider=this.provider,row=this.clients.find(c=>c.id===this.activeClient()),badgeName=row?.name||(provider?'Codex':BridgeI18n.t('应用'));if(this.badge.dataset.provider!==provider||this.badge.dataset.name!==badgeName){const name=document.createElement('span');name.className='client-badge-name';name.textContent=clientShortName(row?.id,badgeName);name.title=badgeName;this.clientPicker.setAttribute('aria-label',badgeName);this.badge.replaceChildren();if(provider)this.badge.append(this.icon(provider));this.badge.append(name);this.badge.dataset.provider=provider||'';this.badge.dataset.name=badgeName;}
    if(this.switcher.clientWidth&&!this.restoringSwitch)this.switchPosition=this.switcher.scrollLeft;
    const target=provider&&!isCodexClient(provider)?this.view.list:this.sidebar,navigationMoved=this.navigation.parentElement!==target;let switchChanged=navigationMoved;if(this.heading.parentElement!==target)target.prepend(this.heading);if(navigationMoved)target.append(this.navigation);
    this.account.classList.toggle('navigation-hidden',!provider||row?.capabilities?.accounts===false||(isCodexClient(provider)&&BridgeHost.isLegacySharedRelay()));this.notifications.classList.toggle('navigation-hidden',!provider||row?.capabilities?.notifications===false);this.manage.hidden=!this.preference('clients');
    const alerts=BridgeI18n.language()==='en'?'Push alerts':'第三方通知';
    updateNavigationLabel(this.account,BridgeI18n.t('账号管理'));this.account.removeAttribute('data-i18n');
    updateNavigationLabel(this.notifications,alerts);this.notifications.removeAttribute('data-i18n');this.notifications.setAttribute('aria-label',BridgeI18n.t('第三方通知'));
    updateNavigationLabel(this.home,BridgeI18n.language()==='en'?'Computers':'返回电脑列表');
    const enabled=this.clients.filter(c=>c.enabled),visible=this.visibleClients();const collapsed=this.preference('switch-collapsed',undefined,false),switchWasHidden=this.switchDock.hidden;this.switchToggle.hidden=enabled.length<2||!visible.length;this.paintSettingsActions();this.switchDock.hidden=this.switchToggle.hidden||collapsed;this.navigation.classList.toggle('switch-dock-hidden',this.switchDock.hidden);updateNavigationLabel(this.switchToggle,BridgeI18n.t(collapsed?'显示底部 APP 图标':'隐藏底部 APP 图标'));this.switchToggle.setAttribute('aria-expanded',String(!collapsed));this.switchToggle.setAttribute('aria-label',BridgeI18n.t(collapsed?'展开应用图标':'收起应用图标'));this.switchToggle.title=this.switchToggle.getAttribute('aria-label');updateNavigationLabel(this.settingsNotifications,alerts);
    this.clientPicker.disabled=enabled.length<2&&!window.BridgeMobileChannels;switchChanged ||= switchWasHidden!==this.switchDock.hidden;
    for(const [id,node] of this.switchNodes)if(!visible.some(client=>client.id===id)){node.remove();this.switchNodes.delete(id);switchChanged=true;}
    visible.forEach((client,index)=>{let button=this.switchNodes.get(client.id);if(!button){button=document.createElement('button');button.type='button';button.dataset.clientId=client.id;button.onclick=()=>this.choose(client.id).catch(e=>this.notify(e.message));this.switchNodes.set(client.id,button);}if(button.dataset.name!==client.name){button.replaceChildren(this.icon(client.id),document.createTextNode(client.name));button.dataset.name=client.name;
      const short=clientShortName(client.id,client.name);
      if(short!==client.name){button.dataset.shortName=short;button.title=client.name;button.setAttribute('aria-label',client.name);}
      else{delete button.dataset.shortName;button.removeAttribute('title');button.removeAttribute('aria-label');}
      switchChanged=true;}button.classList.toggle('selected',client.id===this.activeClient());button.setAttribute('aria-pressed',String(client.id===this.activeClient()));if(this.switcher.children[index]!==button){this.switcher.insertBefore(button,this.switcher.children[index]||null);switchChanged=true;}});
    if(switchChanged)this.restoreSwitchPosition();else this.paintSwitchOverflow();this.paintClientPicker();
    document.getElementById('desktop-backend').hidden=true;
    this.syncReadAction();
    document.getElementById('new-chat').disabled=!provider||row?.capabilities?.create===false||this.view.previewOnly===true;document.getElementById('new-chat').hidden=false;
    this.sidebar.classList.toggle('no-client',!provider);document.getElementById('app').classList.toggle('no-enabled-client',!provider);
    let empty=this.sidebar.querySelector('.no-client-message');if(!empty){empty=document.createElement('p');empty.className='no-client-message muted';empty.dataset.i18n='尚未启用应用，请打开应用管理。';this.heading.after(empty);}empty.textContent=BridgeI18n.t(empty.dataset.i18n||'尚未启用应用，请打开应用管理。');empty.hidden=!!provider;this.renderManager();
  }
  fitSwitchLabels(){
    for(const button of this.switchNodes.values()){
      const {name,shortName}=button.dataset;
      if(!shortName||!button.clientWidth)continue;
      const probe=document.createElement('span');probe.className='client-name-measure';
      probe.textContent=name;button.append(probe);
      const style=getComputedStyle(button);
      const available=button.clientWidth-parseFloat(style.paddingLeft)-parseFloat(style.paddingRight);
      const label=probe.getBoundingClientRect().width<=available?name:shortName;
      probe.remove();
      if(button.lastChild.textContent!==label)button.lastChild.textContent=label;
    }
  }
  restoreSwitchPosition(){
    this.restoringSwitch=true;cancelAnimationFrame(this.switchFrame);
    this.fitSwitchLabels();
    this.switchFrame=requestAnimationFrame(()=>{if(this.switcher.clientWidth){this.switcher.scrollLeft=this.switchPosition;this.switchPosition=this.switcher.scrollLeft;}this.paintSwitchOverflow();this.restoringSwitch=false;});
  }
  paintSwitchOverflow(){
    const width=this.switcher.clientWidth,left=this.switcher.scrollLeft;
    this.switchDock.querySelector('.previous').hidden=!width||left<=1;
    this.switchDock.querySelector('.next').hidden=!width||left+width>=this.switcher.scrollWidth-1;
  }
  openClientPicker(){
    if((this.clients.filter(client=>client.enabled).length<2&&!window.BridgeMobileChannels)||this.pickerDialog?.open)return;
    const dialog=this.view.dialog('切换应用');dialog.classList.add('client-picker-dialog');this.pickerDialog=dialog;this.pickerRows=document.createElement('div');this.pickerRows.className='client-picker-options';dialog.append(this.pickerRows);this.clientPicker.setAttribute('aria-expanded','true');
    dialog.addEventListener('close',()=>{this.clientPicker.setAttribute('aria-expanded','false');this.pickerDialog=null;this.pickerRows=null;this.clientPicker.focus();},{once:true});dialog.showModal();this.paintClientPicker();window.BridgeMobileChannels?.mount(dialog);
  }
  paintClientPicker(){
    if(!this.pickerDialog?.open)return;
    const clients=this.clients.filter(row=>row.enabled);
    const signature=JSON.stringify([this.activeClient(),clients.map(({id,name})=>[id,name])]);
    if(this.pickerRows.dataset.signature===signature)return;
    this.pickerRows.dataset.signature=signature;this.pickerRows.replaceChildren();
    for(const client of clients){const button=document.createElement('button'),name=document.createElement('span'),check=document.createElement('span');button.type='button';button.dataset.clientId=client.id;name.textContent=client.name;check.textContent=client.id===this.activeClient()?'✓':'';check.setAttribute('aria-hidden','true');button.setAttribute('aria-pressed',String(client.id===this.activeClient()));button.append(this.icon(client.id),name,check);button.onclick=()=>{this.pickerDialog.close();this.choose(client.id).catch(error=>this.notify(error.message));};this.pickerRows.append(button);}
  }
  managementState(client){
    if(this.operationFailures?.get(client.id)?.uncertain)return '结果待确认';
    if(this.pending.has(client.id))return this.gatewayRunning===false?'正在保存…':client.enabled?'开启中…':this.pendingForceDesktop?'正在后台强制结束…':this.pendingQuitDesktop?'正在退出应用…':'正在停用接入…';
    if(this.gatewayRunning===false)return client.enabled?'已选择，下次启动生效':'未选择，下次启动生效';
    return client.enabled?'已启用':'未启用';
  }
  runtimeState(client){
    return this.connection(client).label;
  }
  renderManager(){
    const manager=this.manager;if(!manager?.dialog.open)return;
    this.renderNetworkAdaptation();
    const {list,note}=manager;list.replaceChildren();
    const groups=new Map();
    for(const client of this.managementClients()){
      let parent=list;if(client.parentId){if(!groups.has(client.parentId)){const group=document.createElement('section'),title=document.createElement('h3'),name=client.parentId==='codex'?'Codex':'Claude';group.className='client-management-group';group.setAttribute('aria-label',name);title.textContent=name;group.append(title);list.append(group);groups.set(client.parentId,group);}parent=groups.get(client.parentId);}
      const row=document.createElement('div');row.className='client-management-row';row.dataset.clientId=client.id;
      const text=document.createElement('span'),name=document.createElement('strong'),status=document.createElement('small'),reason=document.createElement('small'),control=document.createElement('span'),label=document.createElement('span'),toggle=document.createElement('button');
      const state=this.connection(client),failure=this.operationFailures?.get(client.id),message=failure?ClientLifecycle.failureMessage(failure):ClientLifecycle.componentStatus(client)||state.reason;name.textContent=client.parentId==='codex'&&client.id==='codex'?'APP / CLI':client.name;status.textContent=BridgeI18n.t(state.label)+(state.modeLabel?' / '+BridgeI18n.t(state.modeLabel):'');status.setAttribute('role','status');status.setAttribute('aria-busy',String(state.waiting));status.classList.toggle('client-connection-waiting',state.waiting);reason.textContent=BridgeI18n.t(message);reason.hidden=!message||reason.textContent===status.textContent;text.append(name,status);
      if(client.description)name.title=BridgeI18n.t(client.description);
      reason.className='client-management-reason';
      status.classList.toggle('client-ready',state.ready&&!failure);
      control.className='client-management-control';label.className='client-toggle-status';label.setAttribute('role','status');label.textContent=BridgeI18n.t(this.managementState(client));
      toggle.type='button';toggle.className='client-management-switch';toggle.setAttribute('role','switch');toggle.setAttribute('aria-checked',String(client.enabled));toggle.setAttribute('aria-label',BridgeI18n.t('启用')+' '+client.name);toggle.setAttribute('aria-busy',String(this.pending.has(client.id)));toggle.disabled=(!client.enabled&&!(client.selectable??client.configured))||this.pending.size>0||!!this.choosing||this.hasUncertain();
      const actions=document.createElement('span');
      actions.className='client-management-actions';
      label.hidden=!toggle.disabled&&this.gatewayRunning!==false;
      toggle.append(document.createElement('span'));control.append(toggle,label);
      row.append(this.icon(client.id),text,reason);parent.append(row);
      toggle.onclick=()=>this.toggle(client.id,!client.enabled).catch(error=>this.notify(error.message));
      if(!window.BridgeSharedRelay&&!failure&&(state.canConnectWsl||this.connectingWsl===client.id)&&this.gatewayRunning!==false){const connect=document.createElement('button');connect.type='button';connect.textContent=BridgeI18n.t(this.connectingWsl===client.id?'正在连接，请稍候…':'启动并连接 WSL');connect.disabled=this.pending.size>0||!!this.choosing||this.hasUncertain();connect.onclick=()=>this.connectWsl(client.id).catch(error=>this.notify(error.message));actions.append(connect);}
      if(ClientLifecycle.connectionModes(client).length>1){const methods=document.createElement('div');methods.className='client-management-methods';row.append(methods);ClientLifecycle.mountConnectionModes(methods).update(client,{disabled:this.pending.size>0||!!this.choosing||this.hasUncertain(),select:mode=>this.selectConnectionMode(client.id,mode).catch(error=>this.notify(error.message))});}
      row.append(actions,control);
      if(client.id==='antigravity'&&this.gatewayRunning!==false)for(const runtime of client.runtimes||[]){
        const operation=ClientLifecycle.antigravityControl(client,runtime.id);
        if(!operation)continue;
        const button=document.createElement('button');button.type='button';button.textContent=BridgeI18n.t(operation.label);
        button.disabled=this.pending.size>0||!!this.choosing||this.hasUncertain();
        button.onclick=()=>this.controlAntigravity(operation);actions.append(button);
      }
      const update=ClientLifecycle.componentStatus(client);
      if(!failure&&update&&client.componentUpdate.state==='waiting'&&this.gatewayRunning!==false){
        const button=document.createElement('button');button.type='button';button.textContent=BridgeI18n.t('更新接入组件');
        button.disabled=this.pending.size>0||!!this.choosing||this.hasUncertain();
        button.onclick=()=>this.updateComponent(client).catch(error=>this.notify(error.message));actions.append(button);
      }
      if(!client.enabled&&client.running&&client.canQuitDesktop!==false&&this.gatewayRunning!==false){const quit=document.createElement('button');quit.type='button';quit.textContent=BridgeI18n.t('关闭电脑 App…');quit.disabled=this.pending.size>0||!!this.choosing||this.hasUncertain();quit.onclick=()=>this.toggle(client.id,false).catch(error=>this.notify(error.message));actions.append(quit);}
      if(failure){const retry=document.createElement('button');retry.type='button';retry.textContent=BridgeI18n.t(failure.uncertain?'刷新状态':ClientLifecycle.retryLabel(failure.action));retry.disabled=this.pending.size>0||!!this.choosing||!!this.loading||(!failure.uncertain&&this.hasUncertain());retry.onclick=()=>Promise.resolve(failure.uncertain?this.refresh():this.retryOperation(client.id)).catch(error=>this.notify(error.message));actions.append(retry);}
      if(!failure&&state.retryable&&this.gatewayRunning!==false){const retry=document.createElement('button');retry.type='button';retry.textContent=BridgeI18n.t('重试连接');retry.disabled=this.pending.size>0||!!this.choosing||this.hasUncertain();retry.onclick=()=>this.toggle(client.id,true).catch(error=>this.notify(error.message));actions.append(retry);}
      if(!failure&&state.canReconnect&&this.gatewayRunning!==false){const reconnect=document.createElement('button');reconnect.type='button';reconnect.textContent=BridgeI18n.t('重新连接');reconnect.disabled=this.pending.size>0||!!this.choosing||this.hasUncertain();reconnect.onclick=()=>this.reconnect(client.id).catch(error=>this.notify(error.message));actions.append(reconnect);}
      if(!failure&&(!update||['failed','initialization'].includes(client.componentUpdate.state))&&state.canInitialize&&this.gatewayRunning!==false){const initialize=document.createElement('button');initialize.type='button';initialize.textContent=BridgeI18n.t(state.initializeLabel);initialize.disabled=this.pending.size>0||!!this.choosing||this.hasUncertain();initialize.onclick=()=>this.initialize(client.id).catch(error=>this.notify(error.message));actions.append(initialize);}
      if(!failure&&state.canStartDesktop&&this.gatewayRunning!==false){const start=document.createElement('button');start.type='button';start.textContent=BridgeI18n.t('启动 Desktop');start.disabled=this.pending.size>0||!!this.choosing||this.hasUncertain();start.onclick=()=>this.initialize(client.id).catch(error=>this.notify(error.message));actions.append(start);}
    }
    for(const item of ClientLifecycle.wslDiscovery(this.wslDistributions,{starting:this.startingWsl,running:this.gatewayRunning,
      relay:window.BridgeSharedRelay,blocked:this.pending.size>0||!!this.choosing||this.hasUncertain()})){
      const row=document.createElement('div'),text=document.createElement('span'),status=document.createElement('small'),button=document.createElement('button');
      row.className='client-management-row wsl-distribution';text.textContent=item.distribution;
      status.textContent=BridgeI18n.t(item.label);text.append(status);button.type='button';button.textContent=BridgeI18n.t(item.action);
      button.disabled=item.disabled;button.setAttribute('aria-label',button.textContent+' '+item.distribution);
      button.onclick=()=>this.startWsl(item.distribution);row.append(text,button);list.append(row);
    }
    if(note.parentElement&&this.gatewayRunning===false)note.parentElement.open=true;
    note.textContent=BridgeI18n.t(this.gatewayRunning===false?'网关未启动，开关仅保存下次启动时的选择，不会打开或退出应用。':'安装和登录请在电脑端完成。关闭接入可保留或退出电脑 App。macOS Claude 默认后台启动并尝试恢复已有连接；“初始化连接”经确认后使用电脑前台。Windows 优先尝试后台初始化。')+' '+BridgeI18n.t(ClientLifecycle.sessionNotice(this.windowsSession));
  }
  openManager(){
    if(this.manager?.dialog.open)return;
    const dialog=this.view.dialog('应用管理'),list=document.createElement('div'),note=document.createElement('p');
    dialog.classList.add('client-manager');list.className='client-management-list';note.className='muted';
    const help=document.createElement('details'),summary=document.createElement('summary');
    help.className='client-management-help';summary.textContent=BridgeI18n.t('查看详情');help.append(summary,note);
    if(this.wslSupported){const scan=document.createElement('button');scan.type='button';scan.textContent=BridgeI18n.t('扫描 WSL 应用');scan.onclick=()=>this.scanWsl(scan);dialog.append(scan);}
    const title=dialog.querySelector('.picker-head h2');title.classList.add('dialog-content-start');title.tabIndex=-1;title.autofocus=true;dialog.append(list,help);this.manager={dialog,list,note};
    this.createNetworkAdaptation();
    dialog.addEventListener('close',()=>{if(this.manager?.dialog===dialog)this.manager=null;});dialog.showModal();this.renderManager();this.refresh();this.readNetworkAdaptation();
  }

  createNetworkAdaptation(){
    if(window.BridgeSharedRelay)return;
    const section=document.createElement('section'),heading=document.createElement('div'),title=document.createElement('h3'),refresh=document.createElement('button'),label=document.createElement('label'),caption=document.createElement('span'),box=document.createElement('input'),hint=document.createElement('p'),status=document.createElement('p');
    section.className='gateway-network-settings';heading.className='gateway-network-heading';title.dataset.i18n='网关连接';title.textContent=BridgeI18n.t('网关连接');
    refresh.type='button';refresh.className='plain';refresh.dataset.i18n='刷新状态';refresh.textContent=BridgeI18n.t('刷新状态');refresh.onclick=()=>this.readNetworkAdaptation();heading.append(title,refresh);
    label.className='display-option';caption.dataset.i18n='网络变化自动恢复';caption.textContent=BridgeI18n.t('网络变化自动恢复');box.type='checkbox';box.disabled=true;box.setAttribute('aria-describedby','network-adaptation-help');label.append(caption,box);
    hint.id='network-adaptation-help';hint.className='muted';hint.dataset.i18n='默认关闭。开启后检测网络变化，更新所选网卡的 IP 入口，并恢复失效的临时 HTTPS 连接。开关即时保存，无需重启网关。';hint.textContent=BridgeI18n.t(hint.dataset.i18n);status.className='muted';status.setAttribute('role','status');
    box.onchange=()=>this.setNetworkAdaptation(box.checked);
    section.append(heading,label,hint,status);this.manager.dialog.append(section);this.manager.networkAdaptation={section,box,status,refresh};
  }
  renderNetworkAdaptation(){
    const panel=this.manager?.networkAdaptation;if(!panel)return;
    const state=this.networkAdaptationState,known=typeof state?.enabled==='boolean',busy=!!this.networkAdaptationBusy;
    panel.section.hidden=!!window.BridgeSharedRelay;
    panel.box.checked=state?.enabled===true;panel.box.disabled=busy||!known||state?.canEdit===false;
    panel.box.setAttribute('aria-busy',String(busy));panel.refresh.disabled=busy;
    panel.status.textContent=BridgeI18n.t(busy?(this.networkAdaptationBusy==='write'?'正在保存…':'正在读取网络恢复设置…'):this.networkAdaptationError||(state?.canEdit===false?'免密访问下不能远程修改此设置，请在网关 App 中调整。':known?(state.enabled?'已启用':'未启用'):'正在读取网络恢复设置…'));
  }
  async readNetworkAdaptation(){
    if(window.BridgeSharedRelay||this.networkAdaptationBusy)return;
    this.networkAdaptationBusy='read';this.networkAdaptationError='';this.renderNetworkAdaptation();
    try{this.networkAdaptationState=await this.networkAdaptationRequest();}
    catch(error){this.networkAdaptationState=null;this.networkAdaptationError=error.status===404?'请更新网关以使用网络变化自动恢复。':'网络恢复设置读取失败，请刷新状态。';}
    finally{this.networkAdaptationBusy=false;this.renderNetworkAdaptation();}
  }
  networkAdaptationRequest(body){
    return ClientLifecycle.request(signal=>this.request('/api/network-adaptation',body,signal),{timeout:10000,uncertain:body!==undefined,message:'网络恢复设置尚未确认，请刷新状态后重试。'}).then(state=>{if(typeof state?.enabled!=='boolean')throw Error('网络恢复设置读取失败，请刷新状态。');return state;});
  }
  async setNetworkAdaptation(enabled){
    if(window.BridgeSharedRelay||this.networkAdaptationBusy||typeof this.networkAdaptationState?.enabled!=='boolean'||this.networkAdaptationState.canEdit===false)return;
    this.networkAdaptationBusy='write';this.networkAdaptationError='';this.renderNetworkAdaptation();
    try{this.networkAdaptationState=await this.networkAdaptationRequest({enabled});}
    catch(error){
      this.networkAdaptationError=error.status>=400&&error.status<500?error.message:'网络恢复设置尚未确认，请刷新状态后重试。';
      // A lost response is not permission to replay a state-changing request.
      try{this.networkAdaptationState=await this.networkAdaptationRequest();if(this.networkAdaptationState.enabled===enabled)this.networkAdaptationError='';}
      catch{this.networkAdaptationState=null;}
    }finally{this.networkAdaptationBusy=false;this.renderNetworkAdaptation();}
  }
}
