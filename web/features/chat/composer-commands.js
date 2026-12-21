'use strict';

// Native tokens are stable. Only translate known system descriptions, never a user's workflow.
class ComposerCommands {
  static serial=0;
  static known=new Set(['model','reasoning','skills','permissions','context','compact','default','plan','goal','status','rename','archive','delete','fork','new','side','btw']);
  static systemLabels=new Map([
    ['goal','持续执行，直到完成指定目标'],
    ['compact','总结聊天记录，释放上下文空间'],
    ['schedule','安排定时或周期任务'],
    ['browser','使用浏览器执行任务'],
    ['plan','先制定计划，再执行任务'],
    ['grill-me','通过逐项提问明确需求'],
    ['teamwork','让多个智能体协作完成任务'],
    ['learn','将经验整理成可复用的技能或规则'],
    ['boost','协调多个智能体并行执行任务'],
  ]);
  static nativeLabel(row){
    return (row.category==='system'&&this.systemLabels.get(row.id))||row.description||row.name||row.id;
  }
  static skillActions(skills,{select,enabled=true}){
    const names=new Map();
    for(const item of skills||[]){
      if(!item?.id||typeof item.name!=='string'||item.selectable===false||item.enabled===false||item.kind==='plugin')continue;
      const id=item.name;
      if(!/^[\p{L}\p{N}_-][\p{L}\p{N}_.:-]{0,127}$/u.test(id)||this.known.has(id))continue;
      // Two native IDs can have the same short name. Leave those to the full picker.
      if(names.has(id)&&names.get(id)?.id!==item.id)names.set(id,null);
      else names.set(id,item);
    }
    const rows=[];
    for(const [id,item] of names){
      if(!item)continue;
      rows.push({id,skillId:item.id,category:'skill',label:item.description||item.displayName||id,
        description:item.displayName||'',enabled,args:true,select:()=>select(item)});
    }
    return rows;
  }
  static controls({model,skills,permissions,context,workMode}){
    const rows=[];
    for(const [id,label,button] of [['model','模型',model],['reasoning','思考强度',model],['skills','选择技能',skills],['permissions','权限',permissions]]){
      if(button&&!button.hidden)rows.push({id,label,enabled:!button.disabled,run:()=>button.click()});
    }
    if(context?.state){
      rows.push({id:'context',label:'上下文使用量',enabled:true,run:()=>context.open()});
      const compact=context.compactAction?.();
      if(compact)rows.push({id:'compact',label:'压缩上下文',...compact,run:()=>context.open()});
    }
    for(const [id,label] of [['default','普通模式'],['plan','计划模式'],['goal','目标模式']]){
      const option=workMode?.querySelector('[value='+id+']');
      if(option&&!workMode.hidden)rows.push({id,label,enabled:!workMode.disabled&&!option.disabled,args:true,
        run:()=>{workMode.value=id;workMode.dispatchEvent(new Event('change',{bubbles:true}));}});
    }
    return rows;
  }
  static session(context,open){
    if(!context)return [];
    const rows=[{id:'status',label:'会话详情',enabled:true,run:()=>open('details')}];
    for(const [id,label,capability,view] of [['rename','修改聊天名称','rename','rename'],['archive','归档','archive',context.archived?'main':'archive'],['delete','永久删除聊天','deletion','delete'],['fork','创建聊天分支','fork','main']]){
      if(context[capability])rows.push({id,label,enabled:true,run:()=>open(view)});
    }
    return rows;
  }
  constructor({input,scope,actions,onQuery,onError}){
    Object.assign(this,{input,scope,actions,onQuery,onError});this.index=0;this.rows=[];
    this.menu=document.createElement('div');this.menu.className='composer-commands';this.menu.id='composer-commands-'+(++ComposerCommands.serial);this.menu.hidden=true;
    this.menu.setAttribute('role','listbox');this.menu.setAttribute('aria-label',BridgeI18n.t('聊天指令'));input.before(this.menu);
    input.setAttribute('aria-controls',this.menu.id);input.setAttribute('aria-autocomplete','list');input.setAttribute('aria-expanded','false');
    input.addEventListener('input',()=>{
      if(this.selectedNative&&this.command()?.[1]!==this.selectedNative.id)this.selectedNative=null;
      this.dismissed=null;this.index=0;this.refresh();
    });
    input.addEventListener('focus',()=>this.refresh());
    input.addEventListener('blur',()=>this.close());
    input.addEventListener('keydown',event=>this.keydown(event),true);
    input.form?.addEventListener('submit',event=>{
      if(this.consume()){event.preventDefault();event.stopImmediatePropagation();}
    },true);
  }
  query(){return /^\/([^\s/]*)$/.exec(this.input.value)?.[1]??null;}
  command(){return /^\/([\p{L}\p{N}_-][\p{L}\p{N}_.:-]*)(?:[ \t\r\n]+([\s\S]*))?$/u.exec(this.input.value);}
  close(){if(this.menu.hidden)return;this.menu.hidden=true;this.rows=[];this.input.setAttribute('aria-expanded','false');this.input.removeAttribute('aria-activedescendant');}
  refresh(){
    const query=this.query();
    if(query===null||this.input.disabled||document.activeElement!==this.input||this.dismissed===this.input.value){this.close();return;}
    const scope=this.scope();if(!scope){this.close();return;}
    this.openScope=scope;
    this.onQuery?.(query);
    const lower=query.toLocaleLowerCase();
    this.rows=this.actions().filter(row=>[row.id,...(row.aliases||[]),BridgeI18n.t(row.label),row.description||''].some(value=>String(value).toLocaleLowerCase().includes(lower)));
    if(!this.rows.length){this.close();return;}
    this.index=Math.min(this.index,this.rows.length-1);this.menu.replaceChildren();
    this.rows.forEach((row,index)=>{
      const button=document.createElement('button');button.type='button';button.id=this.menu.id+'-'+index;button.setAttribute('role','option');button.setAttribute('aria-disabled',String(!row.enabled));button.tabIndex=-1;
      const name=document.createElement('span'),label=document.createElement('span');name.textContent='/'+row.id;
      const prefix=row.category==='skill'?BridgeI18n.t('技能 · '):row.category==='workflow'?BridgeI18n.t('工作流')+' · ':'';
      label.textContent=prefix+(prefix?row.label:BridgeI18n.t(row.label));button.append(name,label);
      if(row.description&&row.description!==row.label)button.title=row.description;
      button.onpointerdown=event=>event.preventDefault();button.onclick=()=>this.choose(row.id,scope,'',row.skillId);this.menu.append(button);
    });
    this.menu.hidden=false;this.input.setAttribute('aria-expanded','true');this.highlight();
  }
  highlight(){
    [...this.menu.children].forEach((node,index)=>node.setAttribute('aria-selected',String(index===this.index)));
    const selected=this.menu.children[this.index];if(selected)this.input.setAttribute('aria-activedescendant',selected.id);
  }
  keydown(event){
    if(event.isComposing||this.menu.hidden)return;
    if(event.key==='Escape'){event.preventDefault();event.stopImmediatePropagation();this.dismissed=this.input.value;this.close();return;}
    if(['ArrowUp','ArrowDown'].includes(event.key)){
      event.preventDefault();event.stopImmediatePropagation();this.index=(this.index+(event.key==='ArrowDown'?1:-1)+this.rows.length)%this.rows.length;this.highlight();this.menu.children[this.index]?.scrollIntoView({block:'nearest'});return;
    }
    if((event.key==='Enter'&&!event.shiftKey)||event.key==='Tab'){
      const row=this.rows[this.index];
      event.preventDefault();event.stopImmediatePropagation();this.choose(row?.id,this.openScope,'',row?.skillId);
    }
  }
  choose(id,scope,remainder='',skillId){
    if(!scope||scope!==this.scope()){this.close();return false;}
    const action=this.actions().find(row=>row.id===id);
    if(skillId!==action?.skillId){this.close();return false;}
    if(!action?.enabled){
      if(action?.disabledReason)this.onError?.(BridgeI18n.t(action.disabledReason));
      return false;
    }
    this.close();
    if(action.handle){
      try{Promise.resolve(action.handle(remainder)).catch(error=>this.onError?.(error.message));}catch(error){this.onError?.(error.message);}
      return true;
    }
    if(action.native){
      const next='/'+action.id+' '+remainder;
      this.selectedNative={id,scope,category:action.category};
      this.input.value=next;
      this.input.dispatchEvent(new Event('input',{bubbles:true}));
      if(typeof this.input.setSelectionRange==='function')this.input.setSelectionRange(next.length,next.length);
      this.input.focus?.();
      return true;
    }
    if(action.select&&action.select()===false)return false;
    this.input.value=remainder;this.input.dispatchEvent(new Event('input',{bubbles:true}));
    if(action.select){this.input.focus?.();return true;}
    try{Promise.resolve(action.run()).catch(error=>this.onError?.(error.message));}catch(error){this.onError?.(error.message);}
    return true;
  }
  consume(){
    const match=this.command();
    this.nativeIntent=null;
    if(!match)return false;
    const actions=this.actions(),action=actions.find(row=>row.id===match[1])||actions.find(row=>row.aliases?.includes(match[1]));
    if(this.selectedNative?.id===match[1]&&this.selectedNative.scope===this.scope()&&
       (!action?.native||action.category!==this.selectedNative.category)){
      this.onError?.(BridgeI18n.t('原生指令已变化，请重新选择'));return true;
    }
    if(!action&&!ComposerCommands.known.has(match[1]))return false;
    if(!action?.enabled||(match[2]&&!action.args&&!action.native)){this.onError?.(BridgeI18n.t(action?.disabledReason||'此指令当前不可用，请使用菜单中的可用选项。'));return true;}
    if(action.native){this.nativeIntent={id:action.id,category:action.category};return false;}
    // An unavailable known command must remain a draft, never fall through to send.
    this.choose(action.id,this.scope(),match[2]||'',action.skillId);return true;
  }
}

if(typeof module!=='undefined')module.exports={ComposerCommands};
