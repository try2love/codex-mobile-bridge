'use strict';

// Hash one bounded upload block even on ordinary HTTP origins without SubtleCrypto.
function uploadSha256(input) {
  const constants=[0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
    0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
    0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
    0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
    0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
    0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
    0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
    0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2];
  const bytes=new Uint8Array(Math.ceil((input.length+9)/64)*64),view=new DataView(bytes.buffer);
  bytes.set(input);bytes[input.length]=128;view.setUint32(bytes.length-4,input.length*8);
  const state=[0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19],words=new Uint32Array(64);
  const rotate=(x,n)=>(x>>>n)|(x<<(32-n));
  for(let offset=0;offset<bytes.length;offset+=64){
    for(let i=0;i<16;i++)words[i]=view.getUint32(offset+i*4);
    for(let i=16;i<64;i++){const x=words[i-15],y=words[i-2];words[i]=(words[i-16]+(rotate(x,7)^rotate(x,18)^(x>>>3))+words[i-7]+(rotate(y,17)^rotate(y,19)^(y>>>10)))>>>0;}
    let [a,b,c,d,e,f,g,h]=state;
    for(let i=0;i<64;i++){
      const first=(h+(rotate(e,6)^rotate(e,11)^rotate(e,25))+((e&f)^(~e&g))+constants[i]+words[i])>>>0;
      const second=((rotate(a,2)^rotate(a,13)^rotate(a,22))+((a&b)^(a&c)^(b&c)))>>>0;
      h=g;g=f;f=e;e=(d+first)>>>0;d=c;c=b;b=a;a=(first+second)>>>0;
    }
    [a,b,c,d,e,f,g,h].forEach((value,i)=>state[i]=(state[i]+value)>>>0);
  }
  return state.map(value=>value.toString(16).padStart(8,'0')).join('');
}

const FileFont=(()=>{
  const key='bridge-file-font-size',controls=new Set();
  const allowed=value=>Number.isInteger(Number(value))&&Number(value)>=6&&Number(value)<=24;
  let size=14;try{const saved=localStorage.getItem(key);if(allowed(saved))size=Number(saved);}catch{}
  function paint(control){control.value.textContent=control.zoom?Math.round(size/14*100)+'%':size+'px';control.decrease.disabled=size<=6;control.increase.disabled=size>=24;}
  function update(value){
    if(!allowed(value))return;
    size=Number(value);document.documentElement?.style?.setProperty('--wb-file-font-size',size+'px');
    document.documentElement?.style?.setProperty('--wb-file-preview-zoom',String(size/14));
    for(const control of controls)paint(control);
  }
  globalThis.addEventListener?.('storage',event=>{if(event.key===key)update(event.newValue===null?14:event.newValue);});
  return {
    size:()=>size,
    set(value){if(!allowed(value))return;update(value);try{localStorage.setItem(key,String(size));}catch{}},
    control(workbench){
      const element=workbench.node('div','wb-file-font');element.setAttribute('role','group');
      element.dataset.i18nAriaLabel='所有文件字号';element.setAttribute('aria-label',BridgeI18n.t('所有文件字号'));
      const decrease=workbench.button('−',()=>FileFont.set(size-1),'减小所有文件字号');
      const value=workbench.node('output','wb-file-font-value');
      const increase=workbench.button('+',()=>FileFont.set(size+1),'增大所有文件字号');
      element.append(decrease,value,increase);
      const control={element,decrease,value,increase};controls.add(control);update(size);
      return {...control,setZoom(zoom){control.zoom=zoom;const label=zoom?'HTML 预览缩放':'所有文件字号';element.dataset.i18nAriaLabel=label;element.setAttribute('aria-label',BridgeI18n.t(label));paint(control);},dispose:()=>controls.delete(control)};
    }
  };
})();

// Only the explicit workspace GET call sites use this pool. One consumer may
// leave (e.g. a thumbnail scrolled away) while another still needs the read.
class WorkspaceReads {
  constructor(workbench) {
    this.workbench=workbench;
    this.pending=new Map();
    this.saved=new Map();
    this.bytes=0;
  }
  key(session,url) {
    return JSON.stringify([session.key,session.cwd,session.binding,url]);
  }
  // One in-memory budget across all project tabs. Never persist paths or
  // patches. A saved response is display data, never a write precondition.
  forget(key) {
    const entry=this.saved.get(key);
    if(entry){this.saved.delete(key);this.bytes-=entry.size;}
  }
  remember(session,kind,url,value) {
    const key=this.key(session,url);
    this.forget(key);
    const size=2*(key.length+JSON.stringify(value).length);
    if(size>4*1024*1024)return;
    if(kind==='thumbnail'){
      // A long image grid must not evict the directory needed for Back.
      const thumbnails=[...this.saved].filter(([,entry])=>entry.kind==='thumbnail');
      if(thumbnails.length>=16)this.forget(thumbnails[0][0]);
    }
    this.saved.set(key,{session,kind,value,size,at:Date.now()});
    this.bytes+=size;
    while(this.bytes>4*1024*1024||this.saved.size>32)this.forget(this.saved.keys().next().value);
  }
  recent(session,url,maxAge=5*60*1000) {
    if(window.OfflineChatReader?.enabled||window.OfflineChatReader?.cold)return;
    const key=this.key(session,url),entry=this.saved.get(key);
    if(!entry||entry.session!==session)return;
    const age=Date.now()-entry.at;
    if(age<0||age>maxAge){this.forget(key);return;}
    this.saved.delete(key);this.saved.set(key,entry);
    return entry.value;
  }
  invalidate(session,kind) {
    if(session&&kind==='list')session.listEpoch=(session.listEpoch||0)+1;
    for(const [key,entry] of this.saved){
      if((!session||entry.session===session)&&(!kind||entry.kind===kind||kind==='list'&&entry.kind==='thumbnail'))this.forget(key);
    }
  }
  projectDirectory(session,tab,path) {
    // A sort or local search may project only a complete, recently checked
    // directory. A partial page must never stand in for the whole directory.
    if(!tab.loaded||!tab.watch||!this.observeQuery(session)||path!==session.directory)return;
    const url=this.workbench.directoryUrl(session,path,0,'','name-asc');
    const saved=this.recent(session,url),base=saved?.result,age=Date.now()-saved?.checked;
    if(!base||base.workspaceWatch!==tab.watch.key||base.path!==path||base.nextOffset!==null||
       base.entries.length!==base.total||base.total>200||!(age>=0&&age<10000))return;
    const search=session.search||'',sort=session.sort||'name-asc';
    if(!search&&sort==='name-asc')return base;
    // Python casefold and JS lowercasing can disagree (e.g. Straße).
    // Defer unfamiliar case mappings to the actual filesystem provider.
    const simple=text=>/^[\x20-\x7e\u3000-\u30ff\u3400-\u9fff]*$/.test(text);
    if(search.length>200||search&&(!simple(search)||!base.entries.every(entry=>simple(entry.name))))return;
    const needle=search.toLowerCase(),[field,order]=sort.split('-');
    const entries=base.entries.filter(item=>item.name.toLowerCase().includes(needle));
    // Start in canonical server order, reversing its tie breakers as a unit.
    if(order==='desc')entries.reverse();
    entries.sort((a,b)=>{
      const folders=Number(b.kind==='directory')-Number(a.kind==='directory');
      if(folders||field==='name')return folders;
      return ((a[field]||0)-(b[field]||0))*(order==='desc'?-1:1);
    });
    return {...base,sort,entries,total:entries.length,viewVersion:undefined};
  }
  observeQuery(session) {
    const host=session.host||'local';
    if(!(host==='local'||host.startsWith('codex:'))||!window.BridgeUpdates?.canObserveWorkspace?.())return '';
    // Scopes a reader's baseline to this window. This is never an access token.
    if(!this.observer){
      const bytes=window.crypto?.getRandomValues?.(new Uint8Array(8));
      if(!bytes)return '';
      this.observer=Array.from(bytes,b=>b.toString(16).padStart(2,'0')).join('');
    }
    return '&observe='+this.observer;
  }
  stopWatching(tab) {
    tab.watch?.stop?.();
    tab.watch=null;
  }
  observe(session,tab,key) {
    if(tab.watch?.key===key)return;
    if(!this.observeQuery(session)||!/^[a-f0-9]{32}$/.test(key))return this.stopWatching(tab);
    const previous=tab.watch,wb=this.workbench;
    const active=()=>tab.watch===watch&&session.files.includes(tab)&&wb.isVisible(session,tab);
    const watch=tab.watch={key};
    const refresh=async()=>{
      if(!active())return;
      if(tab.git){
        return tab.git.changed();
      }else if(tab.fileChanged){
        this.stopWatching(tab);
        tab.fileChanged();
      }else{
        if(tab.loading||wb.locateState?.session===session)return false;
        // Keep other visited directories warm. A late response or thumbnail
        // from this folder must not become current after the notification.
        const current=this.recent(session,tab.listKey);
        this.invalidateFolder(session,session.directory);
        if(current)this.remember(session,'list',tab.listKey,current);
        await wb.directory(session,tab,session.directory);
      }
    };
    watch.stop=window.BridgeUpdates.listen({kind:'workspace',watch:key},refresh,{
      active,failed:error=>{
        if(tab.watch!==watch)return;
        if(tab.git)tab.git.observedAt=0;
        if(tab.id==='files')this.invalidateFolder(session,session.directory);
        // A transport drop will re-arm against the last checked baseline.
        if(error?.code==='source_unavailable'||[400,401,403,404,410,422].includes(error?.status))this.stopWatching(tab);
      },
    });
    // Register first so a quick return can retain the previous watch.
    previous?.stop?.();
  }
  invalidateFolder(session,path) {
    session.listEpoch=(session.listEpoch||0)+1;
    for(const [key,entry] of this.saved){
      if(entry.session===session&&(entry.kind==='thumbnail'||entry.kind==='list'&&entry.value.result.path===path))this.forget(key);
    }
  }
  read(session, url, signal, generation) {
    const cancelled=()=>Object.assign(Error('Aborted'),{name:'AbortError'});
    if(signal?.aborted)return Promise.reject(cancelled());
    const key=this.key(session,[url,generation]);
    let task=this.pending.get(key);
    if(!task||task.session!==session){
      const controller=new AbortController();
      task={session,controller,users:0};
      this.pending.set(key,task);
      const finish=()=>{if(this.pending.get(key)===task)this.pending.delete(key);};
      try{
        task.promise=Promise.resolve(this.workbench.request(url,undefined,controller.signal)).finally(finish);
      }catch(error){finish();return Promise.reject(error);}
    }
    task.users++;
    return new Promise((resolve,reject)=>{
      let done=false;
      const leave=()=>{
        if(done)return false;
        done=true;
        signal?.removeEventListener('abort',abort);
        task.users--;
        return true;
      };
      const abort=()=>{
        if(!leave())return;
        reject(cancelled());
        // A replacement view may acquire the very same GET in this event.
        if(!task.users)Promise.resolve().then(()=>{
          if(!task.users&&this.pending.get(key)===task){
            this.pending.delete(key);task.controller.abort();
          }
        });
      };
      signal?.addEventListener('abort',abort,{once:true});
      if(signal?.aborted)abort();
      task.promise.then(value=>{
        if(!leave())return;
        if(task.controller.signal.aborted)reject(cancelled());
        else resolve(value);
      },error=>{
        if(!leave())return;
        if([400,401,403,404,410].includes(error.status))this.invalidate(session);
        reject(error);
      });
    });
  }
  clear(session) {
    for(const tab of session?.files||[])this.stopWatching(tab);
    this.invalidate(session);
    for(const [key,task] of this.pending)if(!session||task.session===session){
      this.pending.delete(key);
      task.controller.abort();
    }
  }
}

class Workbench {
  get reads(){return this.workspaceReads ||= new WorkspaceReads(this);}
  constructor({chat, request, csrf, notify, onUnauthorized, openChat, composer, onReference}) {
    Object.assign(this, {chat, request, csrf, notify, onUnauthorized, openChat, composer, onReference});
    window.BridgeFileActions?.register(chat,this);
    chat.classList.add('conversation-surface');chat.__workbench=this;
    this.sessions = new Map();
    this.mermaidScope=window.BridgeMermaidCards?.createScope();
    this.scrollPositions = new WeakMap();
    this.strip = this.node('nav', 'workbench-tabs'); this.strip.dataset.i18nAriaLabel='工作台标签';this.strip.setAttribute("data-i18n-aria-label",'工作台标签');this.strip.setAttribute('aria-label', BridgeI18n.t('工作台标签'));
    this.tabs = this.node('div', 'wb-tabs'); this.tabs.setAttribute('role', 'tablist');
    const add = this.button('＋', () => this.newTab(), BridgeI18n.t('新标签页')); add.className = 'wb-add';
    this.mainLabel=this.button('主会话',()=>{this.chat.querySelector('.timeline').focus();},'主会话');this.mainLabel.className='wb-main-label';
    this.toolStrip=this.node('div','wb-tool-strip');this.toolStrip.append(this.tabs,add);this.strip.append(this.mainLabel,this.toolStrip);
    const plus=document.createElementNS('http://www.w3.org/2000/svg','svg');plus.setAttribute('viewBox','0 0 24 24');plus.setAttribute('aria-hidden','true');plus.innerHTML='<path d="M12 5v14M5 12h14"/>';add.replaceChildren(plus);
    this.panel = this.node('section', 'workbench-panel'); this.panel.hidden = true;
    this.layout = this.node('div', 'wb-layout');
    this.mainPane = this.node('div', 'wb-main-pane');
    for (const child of [...chat.children]) if (!child.matches('.chat-head')) this.mainPane.append(child);
    this.divider = this.node('div', 'wb-divider'); this.divider.tabIndex=0;
    this.divider.setAttribute('role','separator'); this.divider.setAttribute('aria-orientation','vertical');
    this.divider.dataset.i18nAriaLabel='调整分屏宽度'; this.divider.setAttribute('aria-label',BridgeI18n.t('调整分屏宽度'));
    this.dropZone = this.node('div','wb-split-drop','拖到这里，在右侧打开');
    this.layout.append(this.mainPane,this.divider,this.panel,this.dropZone);
    chat.querySelector('.chat-head').after(this.strip,this.layout);
    this.workspaceEntry=this.button('',()=>this.newTab(),'工作区');this.workspaceEntry.className='wb-workspace-entry';
    this.workspaceEntry.append(window.BridgeUIIcons.create('workspace'));
    chat.querySelector('.chat-head').append(this.workspaceEntry);
    window.BridgeChatCustomization?.register(chat);
    this.splitButton=this.button('',()=>this.toggleSplit(),'在右侧分屏');
    this.splitButton.className='wb-split-button';this.toolStrip.append(this.splitButton);
    const splitIcon=document.createElementNS('http://www.w3.org/2000/svg','svg');splitIcon.setAttribute('viewBox','0 0 24 24');splitIcon.setAttribute('aria-hidden','true');splitIcon.innerHTML='<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M12 4v16"/>';this.splitButton.append(splitIcon);
    BridgeSplitter.bind({handle:this.divider,container:this.layout,enabled:()=>this.splitMode,getRatio:()=>this.current.splitRatio??.5,setRatio:value=>this.setRatio(value),onDrag:value=>this.layout.classList.toggle('wb-resizing',value)});
    this.dropZone.ondragover=event=>{if(this.dragTab&&this.canSplit()){event.preventDefault();event.dataTransfer.dropEffect='move';}};
    this.dropZone.ondrop=event=>{event.preventDefault();if(this.dragTab)this.split(this.dragTab);this.endDrag();};
    this.resizeObserver=new ResizeObserver(()=>{const eligible=this.canSplit();if(eligible!==this.splitEligible){this.rememberScroll();this.paint();}else if(this.splitMode)this.setRatio(this.current.splitRatio??.5,false);});
    this.resizeObserver.observe(chat);
    this.mobileObserver=new MutationObserver(()=>this.paint());this.mobileObserver.observe(document.documentElement,{attributes:true,attributeFilter:['class']});

  }
  canSplit(){return BridgeLayout.canSplit(this.chat.clientWidth);}
  get splitMode(){return this.canSplit()&&!!this.current?.splitTab;}
  isVisible(session,tab){return this.current===session&&(this.splitMode?session.splitTab===tab.id:session.active===tab.id);}
  setRatio(value,remember=true){
    if(!this.current)return;
    const width=this.layout.clientWidth,divider=parseFloat(getComputedStyle(this.chat).getPropertyValue('--wb-divider-width'))||8;
    const minimum=Math.min(.5,(320+divider/2)/Math.max(width,1));
    const ratio=Math.max(minimum,Math.min(1-minimum,value));if(remember)this.current.splitRatio=ratio;
    this.chat.style.setProperty('--wb-left',`calc(${ratio*100}% - var(--wb-divider-width, 8px) / 2)`);
    this.divider.setAttribute('aria-valuemin',String(Math.round(minimum*100)));this.divider.setAttribute('aria-valuemax',String(Math.round((1-minimum)*100)));this.divider.setAttribute('aria-valuenow',String(Math.round(ratio*100)));
  }
  splitTarget(session=this.current){
    if(!session)return null;
    const eligible=tab=>tab&&!tab.chatId;
    if(eligible(session.files.find(t=>t.id===session.active)))return session.active;
    if(session.lastToolTab&&eligible(session.files.find(t=>t.id===session.lastToolTab)))return session.lastToolTab;
    return session.files.find(t=>t.id==='files')?.id||session.files.find(eligible)?.id||null;
  }
  toggleSplit(){
    if(!this.current)return;
    if(this.splitMode)return this.unsplit();
    if(!this.canSplit())return;
    const target=this.splitTarget();
    if(target)return this.split(target);
    this.files(true);
  }
  split(id){if(!this.canSplit()||!this.current?.files.some(t=>t.id===id&&!t.chatId))return;if(id!=='files')this.cancelLocate();this.rememberScroll();this.current.lastToolTab=id;this.current.splitTab=id;this.current.active=id;this.paint();}
  unsplit(){if(!this.current)return;this.current.active=this.current.splitTab||this.current.active;this.current.splitTab=null;this.paint();}
  endDrag(){this.dragTab=null;this.layout.classList.remove('wb-dragging');}
  node(tag, cls = '', text) { const n = document.createElement(tag); n.className = cls; if (text !== undefined) { n._rawText=text;n.textContent = ['pre','code'].includes(tag)?text:BridgeI18n.t(text); const source=BridgeI18n.source(text); if(source&&!['pre','code'].includes(tag))n.dataset.i18n=source; } return n; }
  button(text, action, title = text) { const b = this.node('button', '', text); b.type = 'button'; b._rawTitle=title;b.title = BridgeI18n.t(title); b.setAttribute('aria-label', BridgeI18n.t(title)); const source=BridgeI18n.source(title); if(source){b.dataset.i18nTitle=source;b.dataset.i18nAriaLabel=source;} b.onclick = action; return b; }
  raw(node) { if(node._rawText!==undefined)node.textContent=node._rawText;if(node._rawTitle!==undefined){node.title=node._rawTitle;node.setAttribute('aria-label',node._rawTitle);}delete node.dataset.i18n;delete node.dataset.i18nTitle;delete node.dataset.i18nAriaLabel;return node; }
  relabel() {
    const refresh=root=>{for(const n of root.querySelectorAll('[data-i18n]'))if(![n.dataset.i18n,BridgeI18n.dictionary[n.dataset.i18n]].includes(n.children.length?[...n.childNodes].find(c=>c.nodeType===3)?.textContent:n.textContent))delete n.dataset.i18n;BridgeI18n.apply(root);for(const n of root.querySelectorAll('.wb-status,.wb-empty'))if(!n.children.length)n.textContent=BridgeI18n.t(n.textContent);};
    refresh(this.strip);refresh(this.panel);
    for(const session of this.sessions.values())for(const tab of session.files){refresh(tab.body);tab.sideChat?.relabel();}
    for(const dialog of document.querySelectorAll('.picker'))refresh(dialog);
  }
  size(bytes) { return bytes < 1024 ? bytes + ' B' : bytes < 1048576 ? (bytes / 1024).toFixed(1) + ' KB' : (bytes / 1048576).toFixed(1) + ' MB'; }
  fileIcon(entry) {
    const extension = entry.name.includes('.') ? entry.name.split('.').pop().toLowerCase() : '';
    const groups = {py:'python',pyw:'python',cmd:'terminal',bat:'terminal',sh:'terminal',bash:'terminal',zsh:'terminal',ps1:'terminal',js:'script',jsx:'script',ts:'typescript',tsx:'typescript',json:'config',yaml:'config',yml:'config',toml:'config',ini:'config',env:'config',md:'document',txt:'document',pdf:'pdf',png:'image',jpg:'image',jpeg:'image',gif:'image',webp:'image',svg:'image',zip:'archive',gz:'archive',tar:'archive','7z':'archive',rar:'archive',html:'web',css:'web',swift:'code',java:'code',go:'code',rs:'code',c:'code',cpp:'code'};
    const type = entry.kind === 'directory' ? 'folder' : entry.kind === 'blocked' ? 'blocked' : groups[extension] || 'file';
    const icon = this.node('span', 'wb-file-icon wb-icon-' + type); icon.setAttribute('aria-hidden', 'true');
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); svg.setAttribute('viewBox', '0 0 36 40'); svg.setAttribute('focusable', 'false');
    const path = (d, cls) => { const p = document.createElementNS(svg.namespaceURI, 'path'); p.setAttribute('d', d); p.setAttribute('class', cls); svg.append(p); };
    if (type === 'folder') {
      path('M3 11a3 3 0 0 1 3-3h8l4 4h12a3 3 0 0 1 3 3v17H3Z', 'wb-icon-fill');
      path('M3 16h30v15a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3Z', 'wb-folder-front');
    } else if (type === 'terminal') {
      path('M5 4h26a3 3 0 0 1 3 3v26a3 3 0 0 1-3 3H5a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3Z', 'wb-icon-fill');
      path('m9 11 5 5-5 5m10 0h7', 'wb-icon-stroke');
    } else {
      path('M7 2h15l9 9v24a3 3 0 0 1-3 3H7a3 3 0 0 1-3-3V5a3 3 0 0 1 3-3Z', 'wb-icon-paper');
      path('M22 2v9h9', 'wb-icon-stroke');
      if (type === 'image') path('M8 23l5-6 5 5 4-4 5 5M11 12h.01', 'wb-icon-stroke');
      if (type === 'blocked') path('M11 27 25 13m-10 0h10v10', 'wb-icon-stroke');
    }
    if (!['folder', 'blocked'].includes(type)) {
      const label = document.createElementNS(svg.namespaceURI, 'text'); label.setAttribute('x', '18'); label.setAttribute('y', type === 'terminal' ? '31' : '33'); label.setAttribute('text-anchor', 'middle');
      label.textContent = (extension || 'FILE').slice(0, 4).toUpperCase(); svg.append(label);
    }
    icon.append(svg);
    if (entry.kind === 'file' && /^(png|jpe?g|gif|webp)$/.test(extension) && entry.size <= 20 * 1024 * 1024) {
      icon.dataset.imagePath=entry.path;
      if(Number.isFinite(entry.modified))icon.dataset.imageVersion=entry.modified+':'+entry.size;
    }
    return icon;
  }
  setThumbnails(enabled) {
    if (this.showThumbnails === enabled) return;
    this.showThumbnails = enabled;
    this.chat.classList.toggle('wb-show-thumbnails', enabled);
    this.refreshThumbnails();
  }
  stopThumbnails() { this.thumbnailObserver?.disconnect(); this.thumbnailController?.abort(); }
  refreshThumbnails() {
    this.stopThumbnails();
    const session = this.current;
    if (!this.showThumbnails || !session || !this.isVisible(session, {id: 'files'})) return;
    const controller = this.thumbnailController = new AbortController(), queue = [];
    let running = 0;
    const pump = () => {
      while (!controller.signal.aborted && running < 2 && queue.length) {
        const icon = queue.shift(); running++;
        this.thumbnail(session, icon, controller.signal).finally(() => { running--; pump(); });
      }
    };
    this.thumbnailObserver = new IntersectionObserver((entries, observer) => {
      for (const entry of entries) if (entry.isIntersecting) { observer.unobserve(entry.target); queue.push(entry.target); }
      pump();
    }, {root:this.panel, rootMargin:'80px'});
    for (const icon of this.panel.querySelectorAll('[data-image-path]')) if (!icon.querySelector('img') && !icon.dataset.thumbnailFailed) this.thumbnailObserver.observe(icon);
  }
  async thumbnail(session, icon, signal) {
    try {
      const url=this.url(session,'preview',icon.dataset.imagePath);
      const key=icon.dataset.imageVersion&&[url,icon.dataset.imageVersion];
      const display=src=>{
        const image=this.node('img','wb-thumbnail');image.alt='';image.src=src;
        icon.append(image);icon.classList.add('wb-has-thumbnail');
      };
      if(signal.aborted)return;
      const saved=key&&this.reads.recent(session,key);
      if(saved)return display(saved);
      const result=await this.reads.read(session,url,signal);
      if (signal.aborted) return;
      if (result.kind !== 'image') throw Error('No image preview');
      const source = new Image(); source.src = 'data:' + result.mime + ';base64,' + result.data;
      await source.decode();
      if (signal.aborted) return;
      // Keep only a small bitmap in the list, not the original image payload.
      const canvas = document.createElement('canvas'), scale = Math.min(1, 96 / Math.max(source.naturalWidth, source.naturalHeight));
      canvas.width = Math.max(1, Math.round(source.naturalWidth * scale)); canvas.height = Math.max(1, Math.round(source.naturalHeight * scale));
      canvas.getContext('2d').drawImage(source, 0, 0, canvas.width, canvas.height);
      const preview=canvas.toDataURL('image/png');
      if(key)this.reads.remember(session,'thumbnail',key,preview);
      display(preview);
    } catch (error) { if (!signal.aborted) icon.dataset.thumbnailFailed = 'true'; }
  }
  async resolveChat(id, host, read) {
    let rootId=id, title, cwd;
    const seen=new Set();
    for (;;) {
      if(seen.has(rootId))throw Error('侧边聊天的父会话关系无效');
      seen.add(rootId);
      const metadata=await read(rootId);
      if(rootId===id)title=metadata.title;
      cwd=metadata.cwd;
      const parent=metadata.attachedParent;
      if(!parent)break;
      if(!parent.available||typeof parent.id!=='string'||parent.host!==host)throw Error('主聊天不可用');
      rootId=parent.id;
    }
    return {rootId,title,cwd};
  }
  open(id, host, {rootId=id, title, cwd} = {}) {
    this.rememberScroll();
    const key = (this.provider&&this.provider!=='codex'?this.provider+'|':'')+host + '|' + rootId;
    if (this.current?.key !== key) this.cancelLocate();
    if (this.previewFullscreen && this.previewFullscreen.session.key !== key) this.closePreviewFullscreen();
    if (!this.sessions.has(key)) this.sessions.set(key, {id:rootId, host, key, provider:this.provider, active: 'chat', files: [], directory: '', search: '', hidden: false, scroll: 0});
    this.current = this.sessions.get(key);
    this.current.chatId = id;
    if(cwd!==undefined&&this.current.cwd!==cwd){
      if(this.current.cwd!==undefined)this.discardWorkspace(this.current);
      this.current.cwd=cwd;
    }
    this.current.scroll = this.current.chatScroll?.get(id) || 0;
    if (id !== rootId && !this.current.files.some(tab => tab.chatId === id)) this.current.files.push({id:'child:'+id, chatId:id, name:title||BridgeI18n.t('侧边聊天'), body:this.node('div')});
    this.current.active = id === rootId ? 'chat' : 'child:'+id;
    this.paint();
  }
  bindWorkspace(cwd,account,gateway) {
    const session=this.current;
    if(!session)return;
    const binding=JSON.stringify([gateway,account]);
    const moved=cwd!==undefined&&session.cwd!==undefined&&cwd!==session.cwd;
    const switched=session.binding!==undefined&&session.binding!==binding;
    if(moved||switched)this.discardWorkspace(session);
    if(cwd!==undefined)session.cwd=cwd;
    session.binding=binding;
    if(moved||switched)this.paint();
  }
  discardHost(host) {
    for(const session of this.sessions.values())if(session.host===host)this.discardWorkspace(session);
    if(this.current?.host===host)this.paint();
  }
  discardWorkspace(session) {
    this.workspaceReads?.clear(session);
    if(this.locateState?.session===session)this.cancelLocate();
    if(this.previewFullscreen?.session===session)this.closePreviewFullscreen();
    if(this.current===session)this.stopThumbnails();
    // Preserve the chat, attached sessions and terminal connections.
    for(const tab of [...session.files]){
      if(tab.id!=='files'&&tab.id!=='git'&&!tab.id.startsWith('file:'))continue;
      tab.controller?.abort();tab.git?.dispose();tab.pdf?.dispose();tab.html?.dispose();tab.markdown?.dispose();tab.fileFont?.dispose();
      session.files.splice(session.files.indexOf(tab),1);
      if(session.active===tab.id)session.active='chat';
      if(session.splitTab===tab.id)session.splitTab=null;
      if(session.lastToolTab===tab.id)session.lastToolTab=null;
    }
    Object.assign(session,{directory:'',project:'',search:'',hidden:false});
  }
  reset(provider=null) {
    if(provider)window.BridgeMermaidCards?.resetScope(this.mermaidScope);
    else{window.BridgeMermaidCards?.clearScope(this.mermaidScope);this.mermaidScope=window.BridgeMermaidCards?.createScope();}
    if (!provider || this.locateState?.session.provider === provider) this.cancelLocate();
    if (this.previewFullscreen && (!provider || this.previewFullscreen.session.provider === provider)) this.closePreviewFullscreen();
    const visible=!provider||this.current?.provider===provider;
    if(visible){this.stopThumbnails();this.uploadController?.abort();}
    for(const [key,session] of this.sessions)if(!provider||session.provider===provider){this.workspaceReads?.clear(session);for(const tab of session.files){tab.controller?.abort();tab.pdf?.dispose();tab.html?.dispose();tab.markdown?.dispose();tab.fileFont?.dispose();tab.git?.dispose();tab.terminal?.dispose();tab.agents?.dispose();tab.sideChat?.dispose();tab.review?.dispose();}this.sessions.delete(key);}
    if(visible){this.current=null;this.mainPane.inert=false;this.chat.classList.remove('workbench-active','wb-split','chat-review-overlay');this.panel.classList.remove('chat-review-sheet');this.endDrag();this.panel.replaceChildren();this.panel.hidden=true;this.tabs.replaceChildren();}
  }
  get isFileVisible() { return !!this.current && !this.splitMode && this.current.active !== 'chat' && !this.current.active.startsWith('child:'); }
  endpoint(session, action) {
    const path = session.provider && session.provider !== 'codex'
      ? ClientIdentity.path(session.provider,action,session.id)
      : '/api/sessions/'+session.id+'/'+action+'?host='+encodeURIComponent(session.host);
    return window.BridgeRelayURL?.(path)||path;
  }
  url(session, operation = '', path = '', scope = 'host') {
    const fileOperation=['','info','preview','download','upload','rename'].includes(operation);
    if(fileOperation && session.access?.workspaceScope==='project') {
      const root=(session.project || session.cwd || '').replaceAll('\\','/').replace(/\/+$/,'');
      const full=path.replaceAll('\\','/');
      if(root && (full===root || full.startsWith(root+'/')))path=full.slice(root.length+1);
      return this.endpoint(session,'workspace'+(operation?'/'+operation:''))+'&path='+encodeURIComponent(path)+'&scope=project';
    }
    return this.endpoint(session,'workspace'+(operation?'/'+operation:''))+'&path='+encodeURIComponent(path)+
      (scope==='host'&&fileOperation?'&scope=host':'');
  }
  rememberScroll() {
    const timeline=this.chat.querySelector('.timeline'),session=this.current;
    if(!session||this.chat.classList.contains('workbench-active')||!timeline.clientHeight)return;
    // A split-layout resize may run before the first page arrives. Only a
    // scrollable transcript can supply a position to restore on a later open.
    const bottom=timeline.scrollHeight-timeline.clientHeight;
    if(bottom<=0)return;
    const id=session.chatId||session.id;
    session.scroll=timeline.scrollTop;
    if(bottom-session.scroll<=1)session.chatScroll?.delete(id);
    else (session.chatScroll||=new Map()).set(id,session.scroll);
  }
  select(id) {
    if (!this.current) return;
    const target = id === 'chat' ? this.current.id : this.current.files.find(tab => tab.id === id)?.chatId;
    if (target && target !== (this.current.chatId || this.current.id)) return this.openChat(target, this.current.host);
    if(id!=='terminal')this.current.files.find(tab=>tab.id==='terminal')?.terminal?.clearCompletion?.();
    if (id !== 'files') this.cancelLocate();
    if (this.previewFullscreen && this.previewFullscreen.tab.id !== id) this.closePreviewFullscreen();
    this.rememberScroll(); this.current.active = id; const selectedTab=this.current.files.find(tab=>tab.id===id); if(selectedTab&&!selectedTab.chatId){this.current.lastToolTab=id;if(this.current.splitTab)this.current.splitTab=id;} this.paint();
    if(id==='terminal')this.current.files.find(tab=>tab.id==='terminal')?.terminal?.focusOnSelect?.();
    if(id==='sidechat')this.current.files.find(tab=>tab.id==='sidechat')?.sideChat?.load();
    if (id === 'chat') { const session = this.current; requestAnimationFrame(() => { if (session === this.current && session.active === 'chat') this.chat.querySelector('.timeline').scrollTop = session.scroll; }); }
  }
  paint() {
    const session = this.current; if (!session) return;
    const review=session.files.find(tab=>tab.id===session.active&&tab.review);
    if(review)session.splitTab=this.canSplit()?review.id:null;
    this.panel.classList.toggle('chat-review-sheet',!!review&&!this.canSplit());
    this.chat.classList.toggle('chat-review-overlay',!!review&&!this.canSplit());
    this.mainPane.inert=!!review&&!this.canSplit();
    const restoreMain=this.chat.classList.contains('workbench-active')&&!this.isFileVisible;
    for (const node of this.panel.querySelectorAll('.wb-file-list,.wb-preview-content,.wb-git-list,.wb-git-diff,.wb-branch-list,.wb-side-messages')) this.scrollPositions.set(node, node.scrollTop);
    for (const stage of this.panel.querySelectorAll('.wb-pdf-stage,.wb-source-body')) this.scrollPositions.set(stage, {top:stage.scrollTop, left:stage.scrollLeft});
    this.splitEligible=this.canSplit();
    this.tabs.replaceChildren();
    for (const tab of [{id: 'chat', name: BridgeI18n.t('聊天')}, ...session.files]) {
      const group = this.node('div', 'wb-tab');group.dataset.tab=tab.id; group.classList.toggle('selected', this.splitMode ? [session.chatId&&session.chatId!==session.id?'child:'+session.chatId:'chat',session.splitTab].includes(tab.id) : session.active === tab.id);
      const select = this.button(tab.name, () => this.select(tab.id)); if(tab.id.startsWith('file:'))this.raw(select); select.setAttribute('role', 'tab'); select.setAttribute('aria-selected', String(this.splitMode?[session.chatId&&session.chatId!==session.id?'child:'+session.chatId:'chat',session.splitTab].includes(tab.id):session.active===tab.id));
      group.append(select);
      group.draggable=this.splitEligible&&tab.id!=='chat'&&!tab.chatId;
      group.ondragstart=event=>{if(!group.draggable){event.preventDefault();return;}this.dragTab=tab.id;event.dataTransfer.setData('text/plain',tab.id);event.dataTransfer.effectAllowed='move';this.layout.classList.add('wb-dragging');};
      group.ondragend=()=>this.endDrag();
      if (tab.id !== 'chat') group.append(this.button('×', () => this.close(tab.id), BridgeI18n.t('关闭')));
      this.tabs.append(group);
    }
    this.chat.classList.toggle('workbench-active', this.isFileVisible); this.panel.hidden = !this.isFileVisible&&!this.splitMode;
    this.chat.classList.toggle('wb-split',this.splitMode);this.splitButton.hidden=!this.splitEligible;this.splitButton.disabled=!this.splitEligible;
    const splitLabel=this.splitMode?'退出分屏':'在右侧分屏';this.splitButton.dataset.i18nTitle=splitLabel;this.splitButton.dataset.i18nAriaLabel=splitLabel;this.splitButton.title=BridgeI18n.t(splitLabel);this.splitButton.setAttribute('aria-label',BridgeI18n.t(splitLabel));this.splitButton.setAttribute('aria-pressed',String(this.splitMode));if(this.splitMode)this.setRatio(session.splitRatio??.5,false);
    const active = session.files.find(t => !t.chatId && t.id === (this.splitMode?session.splitTab:session.active));
    // Keep the visible tool mounted across resizing (including its focus and scroll).
    if(this.panel.firstElementChild!==active?.body)this.panel.replaceChildren(...(active?[active.body]:[]));
    if (active) {
      if(active.renamed){
        const entry=active.renamed;
        delete active.renamed;
        this.loadFile(session,active,entry);
      }
      for (const node of active.body.querySelectorAll('.wb-file-list,.wb-preview-content,.wb-git-list,.wb-git-diff,.wb-branch-list,.wb-side-messages')) node.scrollTop = this.scrollPositions.get(node) || 0;
      for (const stage of active.body.querySelectorAll('.wb-pdf-stage,.wb-source-body')) { const position=this.scrollPositions.get(stage); if(position){stage.scrollTop=position.top;stage.scrollLeft=position.left;} }
    }
    if(restoreMain)this.chat.querySelector('.timeline').scrollTop=session.scroll;
    this.refreshThumbnails();
    this.updateNavigation();
    window.BridgeUpdates?.sync();
  }
  updateNavigation(){
    const prefs=this.chat.__chatPreferences;
    const attached=this.createSideQuestion&&this.current?.files.some(tab=>tab.chatId);
    const collapsed=prefs?.workspaceMode==='auto'&&!this.isFileVisible&&!this.splitMode&&!attached;
    this.strip.classList.toggle('is-collapsed',collapsed);this.strip.inert=collapsed;this.strip.setAttribute('aria-hidden',String(collapsed));
  }
  back() {
    if (this.previewFullscreen) { this.closePreviewFullscreen(); return true; }
    const review=this.current?.files.find(tab=>tab.id===this.current.active&&tab.review);
    if(review){void this.close(review.id);return true;}
    const floating=this.panel.querySelector('.wb-float'); if(floating){floating.querySelector('.wb-float-close').click();return true;}
    const session=this.current,files=session?.files.find(tab=>tab.id==='files');
    const viewingFiles=files&&(this.splitMode?session.splitTab==='files':session.active==='files');
    if(viewingFiles&&files.parentPath!=null&&session.directory!==files.initialDirectory){this.directoryUp(session,files);return true;}
    if(this.splitMode){if(!viewingFiles)return false;session.splitTab=null;this.select('chat');return true;}
    if(!this.isFileVisible){
      if(this.createSideQuestion&&session?.chatId&&session.id!==session.chatId){this.select('chat');return true;}
      return false;
    }
    this.select('chat');return true;
  }
  async close(id) {
    const session = this.current;let index = session.files.findIndex(t => t.id === id);
    if (index < 0) return;
    const review=session.files[index].review,returnState=session.files[index].returnState;
    if(review){
      if(review.closing)return;review.closing=true;review.tab.body.classList.add('is-closing');
      if(!matchMedia('(prefers-reduced-motion: reduce)').matches)await new Promise(resolve=>setTimeout(resolve,180));
      index=session.files.findIndex(tab=>tab.id===id);if(index<0)return;
    }
    review?.dispose();
    if (session.files[index].chatId) {
      const selected = session.chatId === session.files[index].chatId;
      session.files.splice(index, 1);
      if (selected) return this.openChat(session.id, session.host);
      this.paint(); return;
    }
    this.workspaceReads?.stopWatching(session.files[index]);
    if (id === 'files') {this.cancelLocate();this.workspaceReads?.invalidate(session,'list');}
    if (this.previewFullscreen?.tab === session.files[index]) this.closePreviewFullscreen();
    if (!session.files[index] || session.files[index].id !== id) return;
    session.files[index].controller?.abort(); session.files[index].pdf?.dispose(); session.files[index].html?.dispose(); session.files[index].markdown?.dispose(); session.files[index].fileFont?.dispose(); session.files[index].git?.dispose(); session.files[index].terminal?.dispose(); session.files[index].agents?.dispose(); session.files[index].sideChat?.dispose(); session.files.splice(index, 1);
    if(session.splitTab===id)session.splitTab=(session.files.slice(index).find(tab=>!tab.chatId)||session.files.slice(0,index).reverse().find(tab=>!tab.chatId))?.id||null;
    if(session.lastToolTab===id)session.lastToolTab=session.splitTab||session.files.find(t=>!t.chatId)?.id||null;
    const wasActive=session.active===id;
    if(wasActive)session.active=session.splitTab||(session.files.some(t=>t.id==='files')?'files':'chat');
    if(wasActive&&review){session.active=returnState.active;session.splitTab=returnState.splitTab;}
    if (this.current !== session) return;
    if (wasActive) this.select(session.active); else this.paint();
    if(wasActive&&review)requestAnimationFrame(()=>returnState.focus?.isConnected&&returnState.focus.focus({preventScroll:true}));
  }
  files(split = false) {
    const session = this.current; if (!session) return;
    if (!session.files.some(t => t.id === 'files')) {
      const tab = {id: 'files', name: BridgeI18n.t('文件'), body: this.node('div', 'wb-browser')}; session.files.unshift(tab);
      this.directory(session, tab, session.directory);
    }
    if (split && this.canSplit()) this.split('files');
    else this.select('files');
  }
  referenceFile(session, info) {
    const input=this.composer;
    if(session!==this.current||!input||input.disabled||input.readOnly)return false;
    if(info.projectPath===null)info={...info,path:info.absolutePath,scope:'host'};
    else if(typeof info.projectPath==='string')info={...info,path:info.projectPath,scope:'project'};
    if(!this.attachReference?.(info))return false;
    this.select('chat');this.onReference?.();input.focus();return true;
  }
  cancelLocate() {
    this.locateGeneration=(this.locateGeneration||0)+1;
    const state=this.locateState;if(!state)return;
    this.locateState=null;
    if(state.frame!==undefined)cancelAnimationFrame(state.frame);
    if(state.timer!==undefined)clearTimeout(state.timer);
    this.stopLocateInput(state);
    state.row?.classList.remove('wb-locate-highlight');
  }
  stopLocateInput(state) {
    if(!state.motionList)return;
    for(const event of ['wheel','touchstart','pointerdown'])state.motionList.removeEventListener(event,state.motionInterrupt);
    state.motionList=null;
  }
  watchLocateInput(state,list) {
    state.motionList=list;
    state.motionInterrupt=()=>{if(this.locateState===state)this.cancelLocate();};
    for(const event of ['wheel','touchstart','pointerdown'])list.addEventListener(event,state.motionInterrupt,{passive:true});
  }
  locateValid(state) {
    return this.locateState===state&&this.current===state.session&&this.sessions.get(state.session.key)===state.session&&
      state.session.files.includes(state.tab)&&this.isVisible(state.session,state.tab)&&state.session.directory===state.directory;
  }
  async locate(session,path) {
    if(session!==this.current)return;
    this.cancelLocate();
    const generation=this.locateGeneration;
    const projectOnly=session.access?.workspaceScope==='project';
    if(projectOnly||!/^(?:[a-z]:[\\/]|\/)/i.test(path)){
      const info=await this.reads.read(session,this.url(session,'info',path));
      if(session!==this.current||generation!==this.locateGeneration)return;
      path=projectOnly?info.projectPath:info.absolutePath;
    }
    path=path.replaceAll('\\','/');
    const slash=path.lastIndexOf('/'),directory=slash<0?'':path.slice(0,slash)||(path.startsWith('/')?'/':'');
    const parent=/^[a-z]:$/i.test(directory)?directory+'/':directory;
    let tab=session.files.find(t=>t.id==='files');
    const loadedRow=tab?.list&&Array.from(tab.list.children).find(row=>row.dataset.path===path);
    const reusable=tab?.loaded&&tab.list&&session.directory===parent&&session.search===''&&
      (loadedRow||(session.hidden&&Number.isInteger(tab.next)));
    session.search='';if(!reusable)session.hidden=true;
    if(!tab){tab={id:'files',name:BridgeI18n.t('文件'),body:this.node('div','wb-browser')};session.files.unshift(tab);}
    const state=this.locateState={session,tab,directory:parent,row:null};
    this.select('files');
    if(!reusable){const reading=this.directory(session,tab,parent,false,state);this.watchLocateInput(state,tab.list);await reading;}
    else{
      if(tab.loading&&loadedRow){tab.controller?.abort();tab.loading=false;}
      this.watchLocateInput(state,tab.list);
    }
    while(this.locateValid(state)&&Number.isInteger(tab.next)&&!Array.from(tab.list.children).some(row=>row.dataset.path===path)){
      const next=tab.next;await this.directory(session,tab,state.directory,true,state);if(tab.next===next)break;
    }
    if(!this.locateValid(state))return;
    const row=Array.from(tab.list.children).find(row=>row.dataset.path===path);
    if(!row){this.cancelLocate();return;}
    state.row=row;
    const list=tab.list,view=list.getBoundingClientRect(),bounds=row.getBoundingClientRect();
    const reduced=window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    const arrive=()=>{
      if(!this.locateValid(state)||tab.list!==list||!list.contains(row))return;
      state.frame=undefined;this.stopLocateInput(state);row.focus({preventScroll:true});row.classList.remove('wb-locate-highlight');
      // Restart the visual cue when the same row is located again.
      void row.offsetWidth;row.classList.add('wb-locate-highlight');
      state.timer=setTimeout(()=>{if(this.locateState===state){row.classList.remove('wb-locate-highlight');this.locateState=null;}},reduced?3000:3400);
    };
    if(bounds.top>=view.top&&bounds.bottom<=view.bottom){arrive();return;}
    const height=bounds.bottom-bounds.top;
    const target=Math.max(0,Math.min(list.scrollHeight-list.clientHeight,list.scrollTop+bounds.top-view.top-(list.clientHeight-height)/2));
    if(reduced){list.scrollTop=target;arrive();return;}
    const from=list.scrollTop,delta=target-from;
    if(!delta){arrive();return;}
    let start=null;
    const tick=now=>{
      if(!this.locateValid(state))return;
      if(!Number.isFinite(now)){list.scrollTop=target;arrive();return;}
      if(start===null)start=now;
      const progress=Math.min(1,(now-start)/300),eased=1-(1-progress)**3;
      list.scrollTop=from+delta*eased;
      if(progress<1)state.frame=requestAnimationFrame(tick);else arrive();
    };
    state.frame=requestAnimationFrame(tick);
  }
  newTab() {
    if(!this.current)return;
    const dialog=this.node('dialog','picker wb-new-tab'),head=this.node('div','picker-head');
    head.append(this.node('h2','',BridgeI18n.t('工作区')),this.button('×',()=>dialog.close(),BridgeI18n.t('关闭')));dialog.append(head);
    const openPages=this.node('div','wb-open-pages');
    for(const tab of [{id:'chat',name:BridgeI18n.t('聊天')},...this.current.files]){
      const b=this.button(tab.name,()=>{dialog.close();this.select(tab.id);});b.setAttribute('aria-pressed',String(this.current.active===tab.id));openPages.append(b);
    }
    dialog.append(openPages);
    const choices=this.node('div','wb-tab-choices'),entries={files:['文件',()=>this.files()],git:['Git',()=>this.git()],terminal:['终端',()=>this.terminal()],sideChat:['侧边聊天',()=>this.sideChat()],agents:['子智能体',()=>this.agents()]};
    for(const id of this.chat.__chatPreferences?.toolOrder||['files','terminal','git','sideChat','agents']){
      const [label,action]=entries[id],b=this.button('',()=>{dialog.close();action();},label);b.dataset.workspaceTool=id;b.append(window.BridgeUIIcons.create(id),this.node('strong','',BridgeI18n.t(label)));
      const capability=id==='terminal'?'terminal':id==='sideChat'?'sideChat':null;
      const unavailable=this.current.provider&&(id==='sideChat'&&this.current.capabilities?.sideChat!==true||id==='agents'&&this.current.capabilities?.tasks!==true)
        ||this.current.access?.gateway==='rust'&&['files','git'].includes(id)&&this.current.access.workspaceScope!=='project'
        ||id==='sideChat'&&this.current.access?.canUseSideChat===false
        ||id==='agents'&&(this.current.access?.canReadSubagents??this.current.access?.canUseSideChat)===false
        ||capability&&this.current.capabilities?.[capability]===false;
      if(unavailable){b.disabled=true;b.title=BridgeI18n.t('当前客户端尚未提供此能力');}choices.append(b);
    }
    dialog.append(choices);
    const customize=this.button('自定义界面',()=>{dialog.close();window.BridgeChatCustomization?.open(this.chat);});customize.className='plain wb-customize-entry';dialog.append(customize);
    dialog.addEventListener('close',()=>dialog.remove());document.body.append(dialog);dialog.showModal();
  }

  git() {
    const session = this.current; if (!session) return;
    if (!session.files.some(tab => tab.id === 'git')) {
      const tab = {id: 'git', name: 'Git', body: this.node('div', 'wb-git')};
      session.files.push(tab); tab.git = new GitPanel(this, session, tab); tab.git.load();
    }
    this.select('git');
  }
  agents() {
    const session=this.current;if(!session)return;
    if(!session.files.some(tab=>tab.id==='agents')) {
      const tab={id:'agents',name:BridgeI18n.t('子智能体'),body:this.node('div','wb-agents')};
      session.files.push(tab);tab.agents=new AgentsPanel(this,session,tab);
    }
    this.select('agents');
  }
  reviewTurn(options){
    const session=this.current;if(!session)return;
    const id='review:'+(session.chatId||session.id)+':'+(options.agent?'agent:'+options.agent.id:options.row.key+':'+options.row.version);
    let tab=session.files.find(tab=>tab.id===id);
    if(!tab){
      this.rememberScroll();
      tab={id,name:BridgeI18n.t(options.agent?'子智能体':'本轮文件变更'),body:this.node('div','chat-review'),
        returnState:{active:session.active,splitTab:session.splitTab,focus:document.activeElement}};
      session.files.push(tab);tab.review=new ChatTurnReview(this,session,tab,options);
    }
    this.select(id);if(options.index!==undefined)tab.review.select(options.index);
    requestAnimationFrame(()=>tab.body.querySelector('button')?.focus({preventScroll:true}));
  }
  sideChat() {
    const session=this.current;if(!session||session.access?.canUseSideChat===false||
      session.provider&&session.capabilities?.sideChat!==true)return;
    if(!session.files.some(tab=>tab.id==='sidechat')) {
      const tab={id:'sidechat',name:BridgeI18n.t('侧边聊天'),body:this.node('div','wb-side-content')};
      session.files.push(tab);tab.sideChat=new SideChatPanel(this,session,tab);
    }
    this.select('sidechat');
  }
  async terminal() {
    const session=this.current;if(!session)return;
    try { if(window.BridgeFeatures)await window.BridgeFeatures.load('terminal'); }
    catch(error){this.notify(BridgeI18n.t('终端加载失败，请重试'));return;}
    if(this.current!==session)return;
    if(!session.files.some(tab=>tab.id==='terminal')) {
      const tab={id:'terminal',name:BridgeI18n.t('终端'),body:this.node('div','wb-terminal')};
      session.files.push(tab);tab.terminal=new TerminalPanel(this,session,tab);
    }
    this.select('terminal');
  }
  fontMenu(tab,control,label='字号') {
    const settings=this.node('details','wb-font-menu'),toggle=this.node('summary','','Aa');
    toggle.dataset.i18nAriaLabel=label;toggle.setAttribute('aria-label',BridgeI18n.t(label));
    settings.append(toggle,control);
    // WebKit may blur the summary without focusing a tapped button inside it.
    tab.body.onpointerdown=event=>{if(settings.open&&!settings.contains(event.target))settings.open=false;};
    settings.addEventListener('focusout',event=>{if(event.relatedTarget&&!settings.contains(event.relatedTarget))settings.open=false;});
    settings.addEventListener('keydown',event=>{
      if(event.key==='Escape'&&settings.open){event.stopPropagation();settings.open=false;toggle.focus();}
    });
    return settings;
  }
  fileMenu(anchor,items) {
    const menu=this.node('dialog','attachment-menu wb-file-menu');
    menu.setAttribute('aria-label',anchor.getAttribute('aria-label'));
    menu.append(...items);
    menu.onclick=event=>{if(event.target===menu||event.target.closest('button'))menu.close();};
    menu.addEventListener('close',()=>menu.remove());
    document.body.append(menu);menu.showModal();
    const rect=anchor.getBoundingClientRect();
    menu.style.left=Math.max(8,Math.min(rect.left,innerWidth-menu.offsetWidth-8))+'px';
    menu.style.top=Math.max(8,Math.min(rect.bottom,innerHeight-menu.offsetHeight-8))+'px';
  }
  fileNavigation(session,{onUp,onDirectory,onSearch,onFile,onError}) {
    const icon=window.BridgeUIIcons.create;
    const toolbar=this.node('div','wb-toolbar wb-file-tools'),nav=this.node('div','wb-crumbs');
    const places=this.button('',()=>{
      const items=[this.raw(this.node('p','wb-full-path',path))];
      for(let dir=parent;dir!=null;dir=this.directoryParent(dir)){
        items.push(this.raw(this.button(basename(dir),()=>onDirectory(dir),dir)));
      }
      this.fileMenu(places,items);
    },'查看目录层级与完整路径');
    places.append(icon('computer'));
    const up=this.button('',onUp,'上一级目录'),separator=icon('chevronRight');
    const label=this.node('span'),current=this.button('',()=>{setValue(path);input.focus();input.select();},'输入完整路径');
    up.className='wb-up';current.className='wb-path';delete current.dataset.i18nTitle;current.append(label,icon('edit'));
    nav.append(places,separator,up,icon('chevronRight'),current);
    const form=this.node('form','wb-address wb-search'),input=this.node('input');
    input.type='search';input.autocomplete='off';input.autocapitalize='off';input.spellcheck=false;
    input.dataset.i18nPlaceholder=input.dataset.i18nAriaLabel='搜索名称或输入完整路径';
    input.placeholder=BridgeI18n.t(input.dataset.i18nPlaceholder);input.setAttribute('aria-label',input.placeholder);
    const clear=this.button('×',()=>{setValue('');input.focus();onSearch('');},'清空搜索');
    const go=this.button('前往',()=>form.requestSubmit());
    clear.className='wb-clear';go.className='wb-go';
    form.append(icon('search'),input,clear,go);toolbar.append(nav,form);
    let path='',parent=null,timer,lookup;
    const basename=value=>value.replace(/[/\\]+$/,'').split(/[/\\]/).pop()||value;
    const isPath=()=>/^(?:\/|[a-z]:[\\/]|\\\\)/i.test(input.value.trim());
    const cancel=()=>{if(timer)clearTimeout(timer);lookup?.abort();};
    const update=()=>{
      cancel();clear.hidden=!input.value;go.hidden=!isPath();
      input.enterKeyHint=go.hidden?'search':'go';
    };
    const setValue=value=>{input.value=value;update();};
    const resolve=async(target,referenceFolder=false)=>{
      cancel();
      const controller=lookup=new AbortController();
      const valid=()=>!controller.signal.aborted&&toolbar.isConnected&&session===this.current;
      try{
        const info=await this.reads.read(session,this.url(session,'info',target),controller.signal);
        if(!valid())return;
        if(info.kind==='directory'&&!referenceFolder)onDirectory(info.path);
        else await onFile(info);
      }catch(error){if(valid())onError(BridgeI18n.t(error.message));}
    };
    const location=(value,above)=>{
      path=value;parent=above;
      label.textContent=basename(path);current.title=path;
      places.disabled=current.disabled=!path;
      up.textContent=above==null?'':basename(above);
      up.disabled=up.hidden=above==null;separator.style.display=up.hidden?'none':'';
    };
    // A path is actionable only on an explicit submit, never as the user types.
    input.oninput=event=>{
      update();
      if(!event.isComposing&&!isPath())timer=setTimeout(()=>{if(input.isConnected&&this.current===session)onSearch(input.value);},240);
    };
    form.onsubmit=event=>{
      event.preventDefault();
      if(isPath())resolve(input.value.trim());
      else{cancel();onSearch(input.value);}
    };
    setValue('');location('',null);
    return {toolbar,nav,up,form,setValue,location,resolve,cancel};
  }
  fileCount(total) {
    return total===1?[this.node('span','','1 项')]:[this.node('span','',String(total)),this.node('span','',' 项')];
  }
  fileName(entry,tag='span') {
    const name=this.node(tag,'wb-file-name');
    const dot=entry.name.lastIndexOf('.');
    if(entry.kind!=='directory'&&dot>0&&entry.name.length-dot<12){
      name.classList.add('wb-with-extension');
      const stem=this.node('span');stem.textContent=entry.name.slice(0,dot);
      name.append(stem,entry.name.slice(dot));
    }else name.textContent=entry.name;
    return name;
  }
  fileRow(entry,open,reference=false) {
    const row=this.raw(this.button('',open,entry.name));
    row.className='wb-file';row.dataset.path=entry.path;row.disabled=entry.kind==='blocked';
    row.append(this.fileIcon(entry),this.fileName(entry));
    if(entry.kind==='directory')row.append(window.BridgeUIIcons.create('chevronRight'));
    else{
      row.append(this.node('span','wb-file-meta',row.disabled?'链接或特殊文件':this.size(entry.size||0)));
      if(reference&&!row.disabled)row.append(window.BridgeUIIcons.create('addCircle'));
    }
    return row;
  }
  directoryParent(path){
    const value=path.replaceAll('\\','/').replace(/\/+$/,'');
    if(!/^(?:\/|[a-z]:\/)/i.test(value)||/^\/\/[^/]+\/[^/]+$/.test(value))return null;
    const parent=value.slice(0,value.lastIndexOf('/'))||'/';
    return /^[a-z]:$/i.test(parent)?parent+'/':parent;
  }
  directoryUrl(session,path,offset=0,search=session.search,sort=session.sort||'name-asc') {
    return this.url(session,'',path)+'&hidden='+session.hidden+'&search='+encodeURIComponent(search)+
      '&offset='+offset+'&sort='+sort;
  }
  enterDirectory(session,tab,path) {
    const parents=tab.parents ||= [];
    parents.push({from:path,path:session.directory,search:session.search,sort:session.sort,hidden:session.hidden});
    if(parents.length>32)parents.shift();
    session.search='';
    return this.directory(session,tab,path);
  }
  directoryUp(session,tab) {
    const last=tab.parents?.at(-1);
    if(last&&last.from===session.directory&&last.path===tab.parentPath){
      tab.parents.pop();
      session.search=last.search;session.sort=last.sort;session.hidden=last.hidden;
    }else{tab.parents=[];session.search='';}
    return this.directory(session,tab,tab.parentPath);
  }
  async directory(session, tab, path, append = false, locateState = null, reshape = false) {
    const projection=reshape&&this.reads.projectDirectory(session,tab,path);
    if(this.locateState&&this.locateState!==locateState)this.cancelLocate();
    tab.controller?.abort(); const controller = tab.controller = new AbortController();tab.loading=true;
    const url=this.directoryUrl(session,path),same=!locateState&&tab.loaded&&tab.listKey===url,epoch=session.listEpoch;
    const last=tab.listKey&&this.reads.recent(session,tab.listKey);
    if(last&&tab.loaded)last.scroll=tab.list.scrollTop;
    const saved=locateState&&!append?null:this.reads.recent(session,url);
    const returning=!same&&!append&&saved&&path!==session.directory;
    if(!tab.list){
      const jump=target=>{session.search='';tab.parents=[];tab.tools.setValue('');this.directory(session,tab,target);};
      const tools=tab.tools=this.fileNavigation(session,{
        onUp:()=>this.directoryUp(session,tab),onDirectory:jump,
        onSearch:value=>{session.search=value;this.directory(session,tab,session.directory,false,null,true);},
        onFile:info=>this.preview(session,info),onError:message=>this.notify(message),
      });
      tab.up=tools.up;
      tab.upload=this.button('',()=>this.uploadDialog(session,tab,session.directory),'上传');
      tab.upload.append(window.BridgeUIIcons.create('upload'));
      const options=this.button('',()=>{
        const refresh=this.button('刷新目录',()=>this.directory(session,tab,session.directory));
        refresh.disabled=tab.loading;
        const items=[refresh];
        const project=session.access?.workspaceScope==='project'?'':session.project;
        if(project!=null&&session.directory!==project)items.push(this.button('返回项目文件夹',()=>jump(project)));
        const hidden=this.button('显示隐藏文件',()=>{
          session.hidden=!session.hidden;
          this.directory(session,tab,session.directory);
        });
        hidden.setAttribute('role','checkbox');hidden.setAttribute('aria-checked',String(session.hidden));
        this.fileMenu(options,[...items,hidden]);
      },'文件选项');
      options.append(window.BridgeUIIcons.create('more'));tools.nav.append(tab.upload,options);
      tab.list=this.node('div','wb-file-list');
      tab.status=this.node('p','wb-status');tab.status.setAttribute('role','status');
      const summary=this.node('div','wb-file-summary');
      const sort=tab.sort=this.node('select','wb-file-sort');sort.setAttribute('aria-label',BridgeI18n.t('文件排序'));sort.dataset.i18nAriaLabel='文件排序';
      for(const [value,label] of [['name-asc','名称 ↑'],['name-desc','名称 ↓'],['modified-desc','修改时间 ↓'],['modified-asc','修改时间 ↑'],['size-desc','大小 ↓'],['size-asc','大小 ↑']]){
        const option=this.node('option','',label);option.value=value;sort.append(option);
      }
      sort.onchange=()=>{session.sort=sort.value;this.directory(session,tab,session.directory,false,null,true);};
      summary.append(tools.form,tab.status,sort);tools.toolbar.append(summary);tab.body.append(tools.toolbar,tab.list);
    }
    if(!append&&!same&&!projection){
      if(session===this.current)this.stopThumbnails();
      if(!tab.listKey||path!==session.directory||locateState)tab.tools.setValue(session.search||'');
      session.directory=path;tab.listKey=null;tab.parentPath=this.directoryParent(path);tab.next=null;tab.loaded=false;
      tab.tools.location(path,tab.parentPath);tab.upload.disabled=true;
      tab.sort.value=session.sort||'name-asc';tab.list.replaceChildren();tab.list.scrollTop=0;
      tab.body.querySelector('.wb-load-more')?.remove();
      tab.status.classList.remove('wb-count','error');tab.status.textContent=BridgeI18n.t('正在读取目录…');
    }
    const summary=result=>{
      tab.status.classList.remove('error');
      tab.status.classList.toggle('wb-count',!!result.total);
      delete tab.status.dataset.i18n;
      if(!result.total){tab.status.replaceChildren(this.node('span','','当前目录没有匹配的文件'));return;}
      tab.status.replaceChildren(...this.fileCount(result.total));
      if(session.host!=='local'){
        const host=this.node('span','wb-count-host');
        host.append(' · ',this.node('span','','SSH 文件'));tab.status.append(host);
      }
    };
    const present=(result,scroll)=>{
      session.project=result.project;session.directory=result.path;
      if(!path)tab.initialDirectory=result.path;
      if(locateState)locateState.directory=result.path;
      tab.parentPath=result.parentPath;tab.projectPath=result.projectPath;tab.upload.disabled=result.canUpload===false;
      tab.tools.location(result.path,result.parentPath);
      summary(result);
      tab.body.querySelector('.wb-load-more')?.remove();
      if(!append)tab.list.replaceChildren();
      for (const entry of result.entries) {
        const row=this.fileRow(entry,()=>entry.kind==='directory'?this.enterDirectory(session,tab,entry.path):this.preview(session,entry));
        window.BridgeFileActions?.bindRow(row,this,session,entry);
        tab.list.append(row);
      }
      tab.next = result.nextOffset;tab.loaded=true;
      if (tab.next !== null) { const more = this.button(BridgeI18n.t('加载更多'), () => this.directory(session, tab, session.directory, true)); more.className = 'wb-load-more'; tab.body.append(more); }
      tab.listKey=this.directoryUrl(session,result.path);
      if(!append&&scroll)tab.list.scrollTop=scroll;
      if (session === this.current) this.refreshThumbnails();
    };
    const current=()=>!controller.signal.aborted&&tab.controller===controller&&
      this.sessions.get(session.key)===session&&session.files.includes(tab)&&session.directory===path;
    try {
      if(projection){
        present(projection,0);
        tab.list.scrollTop=0;
        return;
      }
      if(returning){
        present(saved.result,saved.scroll);
        this.reads.observe(session,tab,saved.result.workspaceWatch);
        const age=Date.now()-saved.checked;
        if(age>=0&&age<10000)return;
      }
      tab.list.setAttribute('aria-busy','true');
      const previous=tab.loaded&&saved?.result.viewVersion;
      const target=(append?this.directoryUrl(session,path,tab.next):url)+'&view='+(previous||'1')+this.reads.observeQuery(session);
      // A new locate target supersedes a pending page of the previous search.
      const result=await this.reads.read(session,target,controller.signal,[epoch,locateState?this.locateGeneration:null]);
      if(!current())return;
      if(epoch!==session.listEpoch)return this.directory(session,tab,path,false,locateState);
      this.reads.observe(session,tab,result.workspaceWatch);
      if(result.unchanged&&previous&&result.viewVersion===previous&&!append){
        saved.result.workspaceWatch=result.workspaceWatch;
        saved.checked=Date.now();
        summary(saved.result);
        return;
      }
      if(append&&previous&&result.viewVersion&&previous!==result.viewVersion){
        // Never join pages from different directory versions.
        this.reads.invalidate(session,'list');
        return this.directory(session,tab,path,false,locateState);
      }
      present(result,tab.loaded?tab.list.scrollTop:0);
      const rows=append&&saved?[...saved.result.entries,...result.entries]:result.entries;
      if(result.viewVersion&&rows.length<=1000&&(!append||saved)){
        this.reads.remember(session,'list',tab.listKey,{result:{...result,entries:rows},scroll:tab.list.scrollTop,checked:Date.now()});
      }else this.reads.forget(this.reads.key(session,tab.listKey));
    } catch (error) {
      if(!current()||error.name==='AbortError')return;
      if([400,401,403,404,410].includes(error.status)){
        this.reads.stopWatching(tab);
        tab.list.replaceChildren();tab.loaded=false;tab.next=null;tab.upload.disabled=true;
        tab.body.querySelector('.wb-load-more')?.remove();
      }
      tab.status.classList.remove('wb-count');tab.status.textContent=BridgeI18n.t(error.message);tab.status.classList.add('error');
    } finally {
      if(tab.controller===controller){tab.loading=false;tab.list.setAttribute('aria-busy','false');}
    }
  }
  openPreviewFullscreen(session, tab, content, trigger) {
    if (this.previewFullscreen || session !== this.current || !tab.body.contains(content)) return;
    const body = tab.body, inerted = [];
    for (let node = body; node.parentElement; node = node.parentElement) {
      for (const sibling of node.parentElement.children) if (sibling !== node && !sibling.inert) { sibling.inert = true; inerted.push(sibling); }
    }
    const onKeydown = event => {
      if (event.key === 'Escape') { event.preventDefault(); this.closePreviewFullscreen(); return; }
      if (event.key !== 'Tab') return;
      const controls = [...body.querySelectorAll('a[href],button,iframe,[tabindex]')].filter(node => !node.hidden && !node.disabled && node.getClientRects().length);
      const first = controls[0], last = controls.at(-1);
      if (!first) { event.preventDefault(); trigger.focus(); }
      else if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
    };
    const onFocus = event => { if (!body.contains(event.target)) trigger.focus(); };
    this.previewFullscreen = {body, trigger, tab, session, inerted, onKeydown, onFocus};
    body.classList.add('wb-preview-fullscreen');
    body.setAttribute('role', 'dialog'); body.setAttribute('aria-modal', 'true'); body.setAttribute('aria-label', tab.name);
    this.previewFullscreenLabel(trigger, true);
    document.addEventListener('keydown', onKeydown, true);
    document.addEventListener('focusin', onFocus, true);
    trigger.focus({preventScroll:true});
  }
  closePreviewFullscreen() {
    const state = this.previewFullscreen; if (!state) return;
    this.previewFullscreen = null;
    const {body, trigger, inerted, onKeydown, onFocus} = state;
    document.removeEventListener('keydown', onKeydown, true);
    document.removeEventListener('focusin', onFocus, true);
    body.classList.remove('wb-preview-fullscreen');
    body.removeAttribute('role'); body.removeAttribute('aria-modal'); body.removeAttribute('aria-label');
    for (const node of inerted) node.inert = false;
    this.previewFullscreenLabel(trigger, false);
    if (trigger.isConnected) trigger.focus({preventScroll:true});
  }
  previewFullscreenLabel(button, active) {
    const label = active ? '退出全屏' : '全屏', description = active ? '退出全屏' : '全屏预览';
    button.dataset.i18n = label; button.textContent = BridgeI18n.t(label);
    button.dataset.i18nAriaLabel = description; button.dataset.i18nTitle = description;
    button.setAttribute('aria-label', BridgeI18n.t(description)); button.title = BridgeI18n.t(description);
  }
  markdownPreview(session, tab, content, result) {
    const modes=this.node('div','wb-preview-modes');
    const reading=this.button('阅读',()=>show('reading',true));
    const source=this.button('源代码',()=>show('source',true));
    const copy=this.button('复制',()=>window.BridgeClipboard.copyWithFeedback(()=>result.text,copy,this.notify),'复制代码');
    reading.className=source.className='wb-preview-mode';copy.className='wb-source-copy message-copy';modes.append(reading,source);
    const positions={reading:{top:0,left:0},source:{top:0,left:0}};
    let mode=null,scope=null,sourceView=null,sourcePosition={top:0,left:0};
    const dispose=()=>{window.BridgeMermaidCards?.clearScope(scope);scope=null;};
    const show=(next,remember=false)=>{
      if(mode===next)return;
      if(mode)positions[mode]={top:content.scrollTop,left:content.scrollLeft};
      if(mode==='source'){const body=sourceView.querySelector('.wb-source-body');sourcePosition={top:body.scrollTop,left:body.scrollLeft};}
      dispose();mode=next;
      if(remember)try{localStorage.setItem('bridge-file-markdown-mode',mode);}catch{}
      reading.setAttribute('aria-pressed',String(mode==='reading'));source.setAttribute('aria-pressed',String(mode==='source'));
      if(mode==='reading'){
        scope=window.BridgeMermaidCards?.createScope();content.__mermaidScope=scope;content.__mermaidIdentity=session.key+'|'+tab.id;
        content.replaceChildren();renderMarkdown(content,result.text);
      }else{
        delete content.__mermaidScope;delete content.__mermaidIdentity;
        sourceView ||= BridgeSourceView.create({name:result.name,text:result.text,location:tab.sourceLocation});
        content.replaceChildren(sourceView);
        const body=sourceView.querySelector('.wb-source-body');body.scrollTop=sourcePosition.top;body.scrollLeft=sourcePosition.left;
      }
      content.scrollTop=positions[mode].top;content.scrollLeft=positions[mode].left;
      this.scrollPositions.set(content,content.scrollTop);
    };
    tab.markdown={dispose};
    tab.showSourceLocation=()=>{show('source');BridgeSourceView.locate(content.firstChild,tab.sourceLocation.start,tab.sourceLocation.end);};
    let initial='reading';try{if(localStorage.getItem('bridge-file-markdown-mode')==='source')initial='source';}catch{}
    show(tab.sourceLocation?'source':initial);
    return {modes,copy};
  }
  async openSourceLocation(session, path, start, end = start) {
    if (session !== this.current || !path || !Number.isInteger(start) || start < 1 || start > 1000000 || !Number.isInteger(end) || end < start || end > 1000000) return;
    await this.preview(session, {path, name:path.split('/').pop(), sourceLocation:{start,end}});
  }
  async renameEntry(session,entry,name) {
    const files=session.files.find(tab=>tab.id==='files'),directory=session.directory;
    if(this.current!==session||!files||!entry.renameVersion)return;
    const result=await this.request(this.url(session,'rename',entry.path),{name,version:entry.renameVersion});
    if(this.sessions.get(session.key)!==session||!session.files.includes(files))return;
    this.reads.invalidate(session,'list');
    this.reads.invalidate(session,'diff');
    // Refresh affected previews only when the user next opens them.
    const from='file:'+entry.path,to='file:'+result.path;
    const moved=id=>id===from||id?.startsWith(from+'/')?to+id.slice(from.length):id;
    for(const tab of session.files){
      if(tab.previous)tab.previous=moved(tab.previous);
      const id=moved(tab.id);
      if(id===tab.id)continue;
      this.reads.stopWatching(tab);
      tab.controller?.abort();
      tab.id=id;tab.name=id.split('/').pop();tab.renamed={path:id.slice(5),name:tab.name};
    }
    for(const key of ['active','splitTab','lastToolTab'])session[key]=moved(session[key]);
    if(this.current===session)this.paint();
    if(directory===session.directory)await this.directory(session,files,directory);
  }
  async preview(session, entry) {
    if (session !== this.current) return;
    const id = 'file:' + entry.path;
    const existing=session.files.find(t=>t.id===id);
    if(existing){
      if(session.active!==id)existing.previous=session.active;
      this.select(id);
      if(entry.sourceLocation){existing.sourceLocation=entry.sourceLocation;existing.showSourceLocation?.();}
      return;
    }
    if (session.files.filter(t => t.id.startsWith('file:')).length >= 8) { this.notify(BridgeI18n.t('最多同时打开 8 个文件，请先关闭一个标签')); return; }
    const tab = {id, name: entry.name, previous:session.active, sourceLocation:entry.sourceLocation, body: this.node('div', 'wb-preview')}; session.files.push(tab);
    this.select(id);
    return this.loadFile(session,tab,entry);
  }
  loadFile(session,tab,entry) {
    const imageContext={provider:session.provider||'codex',id:session.id,host:session.host||'local'};
    const imageComposerScope=window.BridgeImageViewer?.composerScope(imageContext);
    tab.body.replaceChildren(this.node('p', 'wb-status', BridgeI18n.t('正在读取文件…')));
    return this.readPreview(session,tab,entry,imageContext,imageComposerScope);
  }
  async readPreview(session,tab,entry,imageContext,imageComposerScope,retry) {
    const {id}=tab;
    const controller=tab.controller=new AbortController();
    if(retry)retry.disabled=true;
    try {
      const pdf = /\.pdf$/i.test(entry.name);
      const downloadUrl = this.url(session, 'download', entry.path);
      const observe=this.reads.observeQuery(session);
      const result = pdf
        ? {...await this.reads.read(session,downloadUrl+'&info=1'+observe,controller.signal),kind:'pdf'}
        : await this.reads.read(session,this.url(session,'preview',entry.path)+observe,controller.signal);
      if (window.BridgeFeatures && ['pdf','text'].includes(result.kind)) {
        await window.BridgeFeatures.load('files');
        if(result.kind==='text')await window.BridgeFeatures.load('syntax').catch(()=>{});
      }
      if (window.BridgeFeatures && result.kind === 'text' && /\.md$/i.test(result.name)) await window.BridgeFeatures.load('chat');
      if (controller.signal.aborted || this.sessions.get(session.key)!==session || !session.files.includes(tab)) return;
      const previous=retry&&tab.body.querySelector('.wb-preview-content');
      const offset=node=>node&&({left:node.scrollLeft,top:node.scrollTop});
      const position=offset(previous),code=offset(previous?.querySelector('.wb-source-body'));
      const sourceSelected=retry&&tab.body.querySelector('.wb-preview-modes button:nth-child(2)')?.getAttribute('aria-pressed')==='true';
      const fullscreen=this.previewFullscreen?.tab===tab;
      if(fullscreen)this.closePreviewFullscreen();
      for(const key of ['pdf','html','markdown','fileFont']){tab[key]?.dispose();tab[key]=null;}
      tab.showSourceLocation=null;
      const head = this.node('div', 'wb-preview-head'), title = this.node('div', 'wb-preview-title'), actions = this.node('div', 'wb-preview-actions');
      const back=this.button('',()=>this.select(session.files.some(item=>item.id===tab.previous)?tab.previous:'chat'),'返回');
      back.className='wb-preview-back';
      const folder=entry.path.endsWith(result.name)?entry.path.slice(0,-result.name.length):entry.path;
      const metadata=this.raw(this.node('small','',[this.size(result.size),folder].filter(Boolean).join(' · ')));
      metadata.title=entry.path;
      title.append(this.fileName(result,'strong'),metadata);
      head.append(back,title);
      tab.fileChanged=()=>{
        // Do not fetch a second copy or replace an active selection unasked.
        const refresh=this.button('有更新，刷新',()=>this.readPreview(session,tab,entry,imageContext,imageComposerScope,refresh),'文件已更改，刷新');
        refresh.className='wb-preview-refresh';
        title.setAttribute('aria-live','polite');
        title.querySelector('small')?.replaceWith(refresh);
      };
      this.reads.observe(session,tab,result.workspaceWatch);
      if (result.downloadable !== false) {
        const download=this.node('a','wb-download','下载');
        download.href=pdf&&result.size>result.clickDownloadMiB*1024*1024?downloadUrl+'&explicit=1':downloadUrl;
        download.download=result.name;download.dataset.i18nAriaLabel='下载文件';
        download.setAttribute('aria-label',BridgeI18n.t('下载文件'));head.append(download);
      }
      const content = this.node('div', 'wb-preview-content');
      let modes = null, copyAction = null;
      if (result.kind === 'pdf') {
        tab.pdf = BridgePdfPreview.create({url:downloadUrl, info:result});
        content.classList.add('wb-pdf-content'); content.append(tab.pdf.element);
      } else if (result.kind === 'image') { const image = this.node('img'); image.src = 'data:' + result.mime + ';base64,' + result.data; image.alt = result.name; window.BridgeImageViewer?.registerWorkspaceImage(image, result, imageContext, imageComposerScope, downloadUrl); content.append(image); }
      else if (result.kind === 'text') {
        tab.fileFont=FileFont.control(this);
        if (/\.md$/i.test(result.name)) { const markdown=this.markdownPreview(session,tab,content,result);modes=markdown.modes;copyAction=markdown.copy; }
        else if (/\.html?$/i.test(result.name)) {
          modes = this.node('div', 'wb-preview-modes');
          const preview = this.button('预览', () => show('preview'));
          const source = this.button('源代码', () => show('source'));
          const copy = this.button('复制', () => window.BridgeClipboard.copyWithFeedback(() => result.text, copy, this.notify), '复制代码');
          preview.className = source.className = 'wb-preview-mode'; copy.className = 'wb-source-copy message-copy';
          modes.append(preview, source); copyAction = copy;
          const show = mode => {
            tab.html?.dispose(); tab.html = null;
            preview.setAttribute('aria-pressed', String(mode === 'preview'));
            source.setAttribute('aria-pressed', String(mode === 'source'));
            copy.hidden = mode !== 'source';
            tab.fileFont.setZoom(mode === 'preview');
            if (mode === 'preview') { tab.html = BridgeHtmlPreview.create({text:result.text, onEscape:() => { if (this.previewFullscreen?.tab === tab) this.closePreviewFullscreen(); }}); content.replaceChildren(tab.html.element); }
            else content.replaceChildren(BridgeSourceView.create({name:result.name, text:result.text, location:tab.sourceLocation}));
          };
          tab.showSourceLocation = () => { show('source'); BridgeSourceView.locate(content.firstChild, tab.sourceLocation.start, tab.sourceLocation.end); };
          show(sourceSelected||tab.sourceLocation ? 'source' : 'preview');
        }
        else {
          const copy = this.button('复制', () => window.BridgeClipboard.copyWithFeedback(() => result.text, copy, this.notify), '复制代码');
          copy.className = 'wb-source-copy message-copy'; copyAction = copy;
          content.append(BridgeSourceView.create({name:result.name, text:result.text, location:tab.sourceLocation}));
        }
      } else content.append(this.node('p', 'wb-empty', BridgeI18n.t(result.size > 512 * 1024 ? '文件超过 512 KB，无法在线预览。可下载后打开。' : '此文件不是 UTF-8 文本或可预览图片，可下载后打开。')));
      if(modes)actions.append(modes);
      if(tab.fileFont)actions.append(this.fontMenu(tab,tab.fileFont.element));
      if (copyAction) actions.append(copyAction);
      if (['pdf','image','text'].includes(result.kind)) {
        const fullscreen = this.button('全屏', () => this.previewFullscreen?.tab === tab ? this.closePreviewFullscreen() : this.openPreviewFullscreen(session, tab, content, fullscreen), '全屏预览');
        fullscreen.className = 'wb-preview-expand'; actions.append(fullscreen);
      }
      tab.body.replaceChildren(head,content,actions);
      if (result.kind === 'text') {
        tab.showSourceLocation ||= () => { content.replaceChildren(BridgeSourceView.create({name:result.name, text:result.text, location:tab.sourceLocation})); BridgeSourceView.locate(content.firstChild, tab.sourceLocation.start, tab.sourceLocation.end); };
        if (tab.sourceLocation) tab.showSourceLocation();
      }
      if (tab.pdf) tab.pdf.load();
      if(fullscreen){
        const expand=actions.querySelector('.wb-preview-expand');
        if(expand)this.openPreviewFullscreen(session,tab,content,expand);
      }
      if(position){
        content.scrollTop=position.top;content.scrollLeft=position.left;
        const sourceBody=code&&content.querySelector('.wb-source-body');
        if(sourceBody){sourceBody.scrollTop=code.top;sourceBody.scrollLeft=code.left;}
      }
    } catch (error) {
      if(error.name==='AbortError'||controller.signal.aborted)return;
      if(retry&&(!error.status||error.status>=500)){
        retry.disabled=false;this.notify(error.message);return;
      }
      if(this.previewFullscreen?.tab===tab)this.closePreviewFullscreen();
      this.reads.stopWatching(tab);
      tab.body.replaceChildren(this.node('p','wb-status error',error.message),this.button(BridgeI18n.t('重试'),()=>{this.close(id);this.preview(session,entry);}));
    }
  }
  uploadDialog(session, tab, directory) {
    if(typeof directory!=='string')return;
    const viewedDirectory=session.directory;
    const dialog = this.node('dialog', 'picker wb-upload'), form = this.node('form');
    const file = this.node('input'); file.type = 'file'; file.required = true; file.setAttribute("data-i18n-aria-label",'选择上传文件');file.setAttribute('aria-label', BridgeI18n.t('选择上传文件'));
    const name = this.node('input'); name.required = true; name.setAttribute("data-i18n-aria-label",'保存文件名');name.setAttribute('aria-label', BridgeI18n.t('保存文件名')); name.setAttribute("data-i18n-placeholder",'保存文件名');name.placeholder = BridgeI18n.t('保存文件名');
    file.onchange = () => { name.value = file.files[0]?.name || ''; };
    const error = this.node('p', 'error'); error.setAttribute('role', 'alert'); const progress = this.node('progress'); progress.max = 100; progress.value = 0; progress.hidden = true;
    const status = this.node('p', 'wb-status'); status.setAttribute('role', 'status');
    const submit = this.node('button', 'primary', BridgeI18n.t('上传到此目录')); submit.type = 'submit';
    const cancel = this.button(BridgeI18n.t('取消'), () => dialog.close()); cancel.className = 'wb-upload-cancel'; const actions = this.node('div', 'wb-upload-actions'); actions.append(cancel, submit);
    const policyHint=this.node('p','muted',BridgeI18n.t('正在读取文件大小设置…'));
    submit.disabled=true;
    this.request(window.BridgeRelayURL?.('/api/file-transfer')||'/api/file-transfer').then(policy=>{
      if(!Number.isInteger(policy.clickDownloadMiB)||policy.clickDownloadMiB<1)throw Error(BridgeI18n.t('无法读取文件大小设置，请重新打开上传。'));
      policyHint.textContent=BridgeI18n.t('单个文件最多 {limit} MiB。同名文件不会被覆盖。').replace('{limit}',policy.clickDownloadMiB);submit.disabled=false;
    }).catch(failure=>{error.textContent=BridgeI18n.t(failure.message);});
    form.append(this.node('h2', '', BridgeI18n.t('上传文件')), this.node('p', 'wb-upload-target', BridgeI18n.t('保存到：') + directory), file, name, policyHint, progress, status, error, actions);
    dialog.append(form); document.body.append(dialog);
    dialog.onclose = () => { this.uploadController?.abort(); this.uploadController = null; dialog.remove(); };
    form.onsubmit = async event => {
      event.preventDefault(); const selected = file.files[0]; if (!selected || submit.disabled) return;
      if(this.current!==session||!session.files.includes(tab)||session.directory!==viewedDirectory){dialog.close();return;}
      if (!name.value || /[\\/:\x00-\x1f]/.test(name.value) || ['.', '..'].includes(name.value)) { error.textContent = BridgeI18n.t('请填写不含路径的文件名'); return; }
      error.textContent = ''; progress.hidden = false; progress.value = 0; submit.disabled = true; file.disabled = name.disabled = true;
      const path = directory.replace(/\/+$/,'') + '/' + name.value;
      try {
        this.reads.invalidate(session,'list');
        const result = await this.upload(this.url(session, 'upload', path), selected, value => { progress.value = value; status.textContent = value === 100 ? BridgeI18n.t('正在确认保存结果…') : BridgeI18n.t('正在上传 ') + value + '%'; });
        this.reads.invalidate(session,'list');
        this.reads.invalidate(session,'diff');
        dialog.close(); this.notify(result.existing ? BridgeI18n.t('同名文件内容一致，已核对保存结果') : BridgeI18n.t('文件已上传到项目目录'));
        if (this.sessions.has(session.key) && session.files.includes(tab) && session.directory === viewedDirectory) this.directory(session, tab, viewedDirectory);
      } catch (failure) { error.textContent=BridgeI18n.t(failure.message); status.textContent = ''; }
      finally { submit.disabled = false; file.disabled = name.disabled = false; }
    };
    dialog.showModal();
  }
  upload(url, file, progress) {
    const controller=this.uploadController=new AbortController(),random=crypto.getRandomValues(new Uint8Array(16));
    random[6]=(random[6]&15)|64;random[8]=(random[8]&63)|128;
    const hex=Array.from(random,value=>value.toString(16).padStart(2,'0')).join('');
    const id=[hex.slice(0,8),hex.slice(8,12),hex.slice(12,16),hex.slice(16,20),hex.slice(20)].join('-');
    const uncertain=()=>Error(BridgeI18n.t('上传结果未确认，请刷新目录核对，或重试同一文件；不会覆盖已有文件。'));
    // A queued block (including cancellation) belongs to the original
    // login. A verified channel handoff preserves this CSRF value.
    const owner=this.csrf();
    let started=false,finished=false;
    const send=async(action,offset=0,body=new Uint8Array(),digest='0'.repeat(64),signal=controller.signal)=>{
      if(this.csrf()!==owner)throw uncertain();
      const target=url+'&'+new URLSearchParams({uploadId:id,uploadAction:action,total:String(file.size),offset:String(offset),digest});
      const timeout=setTimeout(()=>controller.abort(),120000);
      try{
        const response=await fetch(target,{method:'POST',credentials:'same-origin',redirect:'error',headers:{'X-CSRF-Token':owner,'Content-Type':'application/octet-stream'},body,signal});
        const result=await response.json();if(response.status===401)this.onUnauthorized();
        if(!response.ok)throw Error(BridgeI18n.t(result.error||'上传失败'));
        return result;
      }finally{clearTimeout(timeout);}
    };
    return (async()=>{
      try{
        const policy=await this.request(window.BridgeRelayURL?.('/api/file-transfer')||'/api/file-transfer',undefined,controller.signal);
        if(!Number.isInteger(policy.clickDownloadMiB)||policy.clickDownloadMiB<1)throw Error(BridgeI18n.t('无法读取文件大小设置，请重新打开上传。'));
        if(file.size>policy.clickDownloadMiB*1024*1024)throw Error(BridgeI18n.t('文件超过上传大小设置'));
        started=true;const initial=await send('start');if(initial.offset!==0)throw uncertain();
        let chain='0'.repeat(64);
        for(let offset=0;offset<file.size;offset+=1024*1024){
          const turn=window.BridgePageLifecycle?.beforeTransfer?.(controller.signal);
          if(turn)await turn;
          if(controller.signal.aborted)throw uncertain();
          const block=new Uint8Array(await file.slice(offset,offset+1024*1024).arrayBuffer()),digest=uploadSha256(block);
          const response=await send('append',offset,block,digest);
          if(response.offset!==offset+block.length)throw uncertain();
          const hashes=new Uint8Array(64);for(let index=0;index<32;index++){hashes[index]=parseInt(chain.slice(index*2,index*2+2),16);hashes[index+32]=parseInt(digest.slice(index*2,index*2+2),16);}
          chain=uploadSha256(hashes);progress(Math.floor(response.offset/file.size*100));
        }
        if(controller.signal.aborted)throw uncertain();
        const result=await send('finish',file.size,new Uint8Array(),chain);finished=true;progress(100);return result;
      }catch(error){
        if(error?.name==='TypeError'||error?.name==='AbortError'||controller.signal.aborted)throw uncertain();
        throw error;
      }finally{
        if(started&&!finished){
          const cancel=new AbortController(),timer=setTimeout(()=>cancel.abort(),3000);
          send('cancel',0,new Uint8Array(),'0'.repeat(64),cancel.signal).catch(()=>{}).finally(()=>clearTimeout(timer));
        }
      }
    })();
  }
}
