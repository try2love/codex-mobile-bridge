'use strict';
class HarnessPanel {
  constructor({root,api,t,feedback}) {
    this.root=root;this.api=api;this.t=t;this.feedback=feedback;this.dirty=false;this.busy=false;this.generation=0;
    this.local=api.desktopServiceMode==='cli-only';
    this.executable=root.querySelector('[name=executable]');
    if(this.local){
      if(api.platform==='win32'){
        for(const hint of root.querySelectorAll('[data-harness-local]')){
          hint.dataset.i18n=hint.dataset.harnessLocal;
          hint.textContent=t(hint.dataset.i18n);
        }
      }
      this.executable.addEventListener('input',()=>this.invalidateExecutable());
      this.executable.addEventListener('change',()=>this.refresh());
      this.buttons();
    }
    root.querySelector('form').addEventListener('input',()=>{this.dirty=true;this.buttons();});
    root.querySelector('form').onsubmit=event=>{event.preventDefault();this.action('save');};
    root.querySelectorAll('[data-harness-action]').forEach(button=>button.onclick=()=>this.action(button.dataset.harnessAction));
    root.querySelectorAll('[data-harness-choose]').forEach(button=>button.onclick=async()=>{
      const key=button.dataset.harnessChoose,generation=this.generation;
      try{
        const path=await api.choose(key==='executable'?'file':'folder');
        if(!path||generation!==this.generation)return;
        root.querySelector('[name='+key+']').value=path;this.dirty=true;
        this.buttons();
        if(this.local&&key==='executable'){this.invalidateExecutable();await this.refresh();}
      }catch(error){feedback(error.message,true);}
    });
  }
  invalidateExecutable(){
    this.generation++;this.checkedExecutable=null;
    this.root.querySelector('[data-harness-state]').textContent=this.t('状态未知');
    this.buttons();
  }
  canSave(){
    return !this.local||(this.value?.state==='stopped'&&this.checkedExecutable&&this.checkedExecutable===this.executable.value.trim());
  }
  render(value,checkedExecutable) {
    this.value=value;
    this.checkedExecutable=checkedExecutable??value.detected??value.config.executable;
    if(!this.dirty)for(const [key,text] of Object.entries(value.config))this.root.querySelector('[name='+key+']').value=text;
    const states={stopped:'Harness 未启动',starting:'Harness 正在启动',running:'Harness 运行中',failed:'Harness 启动失败',unknown:'状态未知'};
    this.root.querySelector('[data-harness-state]').textContent=this.t(value.launchBlocker||states[value.state]||states.failed);
    this.root.querySelector('pre').textContent=value.logs.join('\n')||this.t('暂无日志');
    this.buttons();
  }
  buttons() {
    this.root.querySelector('[name=home]').placeholder=this.value?.config.home||'';
    for(const button of this.root.querySelectorAll('button'))button.disabled=this.busy;
    const running=this.value?.running||this.value?.state==='starting';
    this.root.querySelectorAll('input,[data-harness-choose],button[type=submit]').forEach(node=>node.disabled=this.busy||running);
    const owned=!this.local||!!this.value?.ownerId;
    this.root.querySelector('[data-harness-action=start]').disabled=this.busy||running||(this.local&&(!this.value?.startTicket||this.dirty));
    this.root.querySelector('[data-harness-action=stop]').disabled=this.busy||!running||!owned;
    this.root.querySelector('[data-harness-action=open]').disabled=this.busy||!this.value?.running||!owned;
    this.root.querySelector('[data-harness-action=detect]').disabled=this.busy||running;
    if(this.local)this.root.querySelector('button[type=submit]').disabled=this.busy||!this.canSave();
  }
  clear() {this.generation++;this.dirty=false;this.value=null;for(const input of this.root.querySelectorAll('input[name]'))input.value='';this.buttons();}
  async refresh() {
    if(this.busy)return;const generation=++this.generation;
    const executable=this.local&&this.dirty?this.executable.value.trim():'';
    try{
      const value=await this.api.harness(executable?{action:'status',executable}:{action:'status'});
      if(generation===this.generation)this.render(value,executable||undefined);
    }
    catch(error){if(generation===this.generation)this.feedback(error.message,true);}
  }
  async action(action) {
    if(this.busy)return;
    if(this.local){
      if(action==='status')return this.refresh();
      if(action==='save'&&!this.canSave())return;
      if(action==='start'&&(!this.value?.startTicket||this.dirty||this.value.state!=='stopped'))return;
      if((action==='stop'||action==='open')&&(!this.value?.ownerId||!this.value.running))return;
      if(action==='stop'&&!window.confirm(this.t('请先确认任务已结束并保存工作。停止这个 Harness 实例？')))return;
      if(!['detect','save','start','stop','open'].includes(action))return;
    }
    const generation=++this.generation;
    this.busy=true;this.buttons();
    try {
      if(action==='open'&&!this.local){await this.api.open('harness');return;}
      if(action==='start'&&this.dirty)throw Error('请先保存 Harness 配置');
      const request={action};
      if(action==='save')request.config=Object.fromEntries([...this.root.querySelectorAll('input[name]')].map(input=>[input.name,input.value.trim()]));
      if(this.local&&action==='start')request.ticket=this.value.startTicket;
      if(this.local&&(action==='stop'||action==='open'))request.ownerId=this.value.ownerId;
      if(this.local&&action==='stop')request.tasksConfirmed=true;
      const value=await this.api.harness(request);
      if(generation!==this.generation)return;
      if(action==='save')this.dirty=false;
      this.render(value);
      if(action==='detect'){
        if(value.detected){this.root.querySelector('[name=executable]').value=value.detected;this.dirty=true;}
        else this.feedback(this.t('未找到 Harness，请选择已安装的程序'),true);
      }
    }catch(error){
      this.feedback(error.message,true);
      if(this.local&&generation===this.generation&&['start','open','stop'].includes(action)){
        this.busy=false;
        await this.refresh();
      }
    }finally{this.busy=false;this.buttons();}
  }
}
if(typeof module!=='undefined')module.exports={HarnessPanel};
