'use strict';

const TerminalFont=(()=>{
  const key='bridge-terminal-font-size',panels=new Set();
  const allowed=value=>Number.isInteger(Number(value))&&Number(value)>=6&&Number(value)<=24;
  const valid=value=>allowed(value)?Number(value):14;
  let size=14;try{size=valid(localStorage.getItem(key));}catch{}
  function update(value){size=valid(value);for(const panel of panels)panel.applyFontSize(size);}
  function paint(control,value){control.value.textContent=value+'px';control.decrease.disabled=value<=6;control.increase.disabled=value>=24;}
  globalThis.addEventListener?.('storage',event=>{if(event.key===key)update(event.newValue);});
  return {
    size:()=>size,
    register(panel){panels.add(panel);panel.applyFontSize(size);},
    unregister:panel=>panels.delete(panel),
    set(value){if(!allowed(value))return;update(value);try{localStorage.setItem(key,String(size));}catch{}},
    step(delta){if(delta!==-1&&delta!==1)return;this.set(size+delta);},
    paint,
    control(workbench){
      const label=workbench.node('div','wb-terminal-font');
      label.setAttribute('data-i18n-title','所有终端字号');label.title=BridgeI18n.t('所有终端字号');
      label.setAttribute('data-i18n-aria-label','所有终端字号');label.setAttribute('aria-label',BridgeI18n.t('所有终端字号'));
      const decrease=workbench.button('−',()=>TerminalFont.step(-1),'减小所有终端字号');
      const value=workbench.node('output','wb-terminal-font-value');
      const increase=workbench.button('+',()=>TerminalFont.step(1),'增大所有终端字号');
      label.append(decrease,value,increase);
      const control={label,decrease,value,increase};paint(control,size);return control;
    },
  };
})();

function terminalHeader(panel, action, clear) {
  const {workbench:wb,tab}=panel, head=wb.node('div','wb-terminal-head');
  const identity=wb.node('div','wb-terminal-identity');
  panel.shell=wb.node('strong');
  panel.location=wb.node('small','wb-terminal-location');
  identity.append(panel.shell,panel.location);
  panel.fontControl=TerminalFont.control(wb);
  const more=wb.button('⋯',()=>wb.fileMenu(more,[
    wb.raw(wb.node('p','wb-full-path',panel.location.title)),wb.button('清屏',clear),
  ]),'更多');
  head.append(identity,action,wb.fontMenu(tab,panel.fontControl.label,'所有终端字号'),more);
  return head;
}

function terminalLocation(panel,{host,cwd,shell}) {
  panel.shell.textContent=[shell?.split(/[\\/]/).pop()||BridgeI18n.t('终端'),host&&host!=='local'?host:''].filter(Boolean).join(' · ');
  panel.location.textContent=cwd||'';
  panel.location.title=[host,cwd,shell].filter(Boolean).join(' — ');
}

class CommandTerminalPanel {
  constructor(workbench, session, tab, directory='project') {
    Object.assign(this, {workbench, session, tab, directory:directory==='home'?'home':'project'}); this.disposed=false; this.cursor=0; this.output='';
    this.visibility=()=>{if(document.hidden)this.readController?.abort();};
    document.addEventListener('visibilitychange',this.visibility);
    this.key='terminal:'+session.key;
    try { this.id=sessionStorage.getItem(this.key); } catch {}
    const n=(...args)=>workbench.node(...args), b=(...args)=>workbench.button(...args);
    this.stop=b(BridgeI18n.t('停止'),()=>this.cancel());this.stop.disabled=true;
    const head=terminalHeader(this,this.stop,()=>{this.output='';this.screen.textContent='';});
    this.shell.textContent=BridgeI18n.t('正在读取项目…');
    this.status=n('p','wb-status');this.status.setAttribute('role','status');
    this.screen=n('pre','wb-terminal-output');this.screen.tabIndex=0;this.screen.setAttribute('aria-label',BridgeI18n.t('命令输出'));
    this.form=n('form','wb-terminal-form');this.command=n('textarea');this.command.rows=1;this.command.placeholder=BridgeI18n.t('输入命令…');this.command.setAttribute('aria-label',BridgeI18n.t('终端命令'));this.command.spellcheck=false;
    this.command.setAttribute('autocapitalize','off');this.command.setAttribute('autocorrect','off');
    this.prompt=n('span','wb-terminal-prompt','$');this.prompt.setAttribute('aria-hidden','true');
    this.run=n('button','',BridgeI18n.t('运行 ↵'));this.run.type='submit';this.run.disabled=true;
    this.form.append(this.prompt,this.command,this.run);this.form.onsubmit=e=>{e.preventDefault();this.start();};
    this.command.onkeydown=e=>{if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing&&!BridgeHost.hasNativeLayout()&&!BridgeLayout.isCompactViewport(innerWidth)){e.preventDefault();this.form.requestSubmit();}};
    const help=n('details','wb-terminal-help');help.append(n('summary','',BridgeI18n.t('命令终端 · 使用说明')),n('p','',BridgeI18n.t('每条命令从项目目录运行，沿用当前系统用户权限。Enter 运行，Shift+Enter 换行。支持脚本与构建输出，暂不支持 vim、密码输入等交互式程序。单次最多运行 30 分钟。')));
    tab.body.append(head,this.screen,this.form,this.status,help);
    TerminalFont.register(this);
    this.load();
  }
  applyFontSize(size){TerminalFont.paint(this.fontControl,size);this.screen.style.fontSize=size+'px';this.command.style.fontSize=Math.max(16,size)+'px';this.prompt.style.fontSize=size+'px';}
  url(extra='') {return this.workbench.endpoint(this.session,'terminal')+(this.directory==='home'?'&directory=home':'')+extra;}
  async load() {
    try {
      const info=await this.workbench.request(this.url());if(this.disposed)return;
      terminalLocation(this,info);
      this.cwd=info.cwd;this.run.disabled=false;
      this.prompt.textContent=/cmd(?:\.exe)?$/i.test(info.shell)?'>':'$';
      if(this.id){this.running=true;this.run.disabled=true;await this.readOutput();this.watchOutput();}
    } catch(e){if(!this.disposed)this.status.textContent=e.message;}
  }
  remember(){try{if(this.id)sessionStorage.setItem(this.key,this.id);else sessionStorage.removeItem(this.key);}catch{}}
  async start() {
    const command=this.command.value.trim();if(!command||this.running||this.run.disabled)return;
    this.running=true;this.run.disabled=true;this.stop.disabled=true;this.id=uuid();this.remember();this.cursor=0;
    this.output='';this.commandText=this.prompt.textContent+' '+command+'\n';this.screen.textContent=this.commandText;this.status.textContent=BridgeI18n.t('正在启动…');
    try {
      const result=await this.workbench.request(this.url(),{action:'start',id:this.id,command,directory:this.directory});
      if(this.disposed)return;this.command.value='';this.apply(result);
    } catch(e){if(!this.disposed)this.status.textContent=e.message+BridgeI18n.t(' · 正在查询执行状态，不会重复执行。');}
    finally{this.watchOutput();}
  }
  apply(result) {
    const follow=this.screen.scrollHeight-this.screen.clientHeight-this.screen.scrollTop<48;
    // Render output as text; strip terminal escape sequences, including OSC links.
    const text=result.output.replace(/\x1b\][^\x07]*(?:\x07|\x1b\\)/g,'').replace(/\x1b\[[0-?]*[ -/]*[@-~]/g,'');
    this.output=((result.reset?'':this.output)+text).slice(-262144);this.cursor=result.cursor;
    this.screen.textContent=(this.commandText||'')+this.output;if(follow)this.screen.scrollTop=this.screen.scrollHeight;
    this.running=result.running;this.run.disabled=this.running;this.stop.disabled=!this.running;
    if(!this.running)this.watchOutput();
    this.status.textContent=(result.running?BridgeI18n.t('运行中'):result.message||BridgeI18n.t('已结束 · 退出码 ')+result.exitCode)+(result.truncated?BridgeI18n.t(' · 仅保留最近输出'):'');
  }
  watchOutput(){
    this.unlisten?.();this.unlisten=null;
    if(this.disposed||!this.running||!this.id||this.canceling)return;
    this.unlisten=window.BridgeUpdates?.listen(terminalUpdateSpec(this.session,this.id,'command'),()=>this.readOutput(),{
      failed:error=>{if(error.code==='source_unavailable')void this.readOutput();},
    });
  }
  async readOutput() {
    if(this.disposed||document.hidden||this.readController||!this.running||this.canceling)return;
    const id=this.id,controller=this.readController=new AbortController();
    try {
      const result=await this.workbench.request(this.url('&id='+this.id+'&after='+this.cursor),undefined,controller.signal);
      if(this.disposed||controller.signal.aborted||this.id!==id)return;this.apply(result);
    } catch(e){
      if(this.disposed||controller.signal.aborted||this.id!==id)return;
      this.status.textContent=e.message;
      if(e.status===404){this.running=false;this.run.disabled=false;this.stop.disabled=true;this.id=null;this.remember();this.watchOutput();}
      else if(![401,403].includes(e.status))return false;
    } finally {
      this.readController=null;
    }
  }
  async cancel() {
    if(!this.id||this.canceling)return;this.canceling=true;this.stop.disabled=true;this.readController?.abort();this.watchOutput();
    try {const result=await this.workbench.request(this.url(),{action:'stop',id:this.id,after:this.cursor});if(!this.disposed)this.apply(result);}
    catch(e){if(!this.disposed){this.status.textContent=e.message;this.stop.disabled=false;}}
    finally{this.canceling=false;this.watchOutput();}
  }
  dispose(){this.disposed=true;TerminalFont.unregister(this);document.removeEventListener('visibilitychange',this.visibility);this.readController?.abort();this.watchOutput();}
}

function terminalUpdateSpec(session,terminal,mode){
  const provider=ClientIdentity.family(session.provider||'codex');
  const host=provider==='codex'?session.host||'local':'local';
  const entry=provider==='codex'?(host.startsWith('codex:')?host:''):(session.provider===provider?'':session.provider);
  return {kind:'terminal',provider,entry,host,id:session.chatId||session.id,terminal,mode};
}
