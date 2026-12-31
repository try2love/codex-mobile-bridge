'use strict';
// Shared presentation for provider-supplied quota windows. Display never authorizes a write.
const QuotaDisplay=(()=>{
  const t=value=>typeof BridgeI18n==='undefined'?value:BridgeI18n.t(value);
  const node=(tag,cls,text)=>{const value=document.createElement(tag);if(cls)value.className=cls;if(text!==undefined)value.textContent=text;return value;};
  const finite=value=>typeof value==='number'&&Number.isFinite(value);
  function windows(rows){
    return (Array.isArray(rows)?rows:[]).filter(row=>row&&typeof row==='object').map(row=>{
      const duration=finite(row.windowDurationMins)&&row.windowDurationMins>0?row.windowDurationMins:({'5h':300,weekly:10080,'7d':10080,daily:1440,'1d':1440}[row.window]||null);
      const percent=finite(row.remainingPercent)&&row.remainingPercent>=0&&row.remainingPercent<=100?Math.round(row.remainingPercent*10)/10:null;
      return {...row,key:duration?'duration:'+duration:String(row.kind||row.window||row.id||'quota'),duration,percent,
        reset:finite(row.resetsAt)?row.resetsAt:finite(row.resetAt)?row.resetAt:null};
    }).sort((a,b)=>(a.duration??Infinity)-(b.duration??Infinity));
  }
  function label(row){const minutes=row.duration;if(minutes)return minutes%1440===0?minutes/1440+'d':minutes%60===0?minutes/60+'h':minutes+'m';return row.label||t('额度窗口');}
  function columns(sets){const seen=new Map();for(const rows of sets)for(const row of windows(rows))if(!seen.has(row.key))seen.set(row.key,row);return [...seen.values()].sort((a,b)=>(a.duration??Infinity)-(b.duration??Infinity));}
  function remaining(row){return row.percent===null?t('暂未提供'):t('剩余 ')+row.percent+'%';}
  function quantity(row){return finite(row.remaining)?[row.remaining,row.total].filter(finite).map(n=>n.toLocaleString()).join(' / ')+(row.unit?' '+row.unit:''):'';}
  function time(seconds){return finite(seconds)?new Date(seconds*1000).toLocaleString(typeof BridgeI18n==='undefined'?'zh-CN':BridgeI18n.locale()):t('暂未提供');}
  function countdown(row){if(!finite(row.reset))return '';const mins=Math.ceil((row.reset*1000-Date.now())/60000);if(mins<=0)return t('等待刷新');const days=Math.floor(mins/1440),hours=Math.floor(mins%1440/60),rest=mins%60;return t('约 ')+[days?days+'d':'',hours?hours+'h':'',rest?rest+'m':''].filter(Boolean).join(' ')+t('后恢复');}
  function description(row){return [label(row),remaining(row),quantity(row),row.reset?t('恢复时间：')+time(row.reset):row.resetNote||''].filter(Boolean).join(' · ');}
  function badges(rows,{compact=false,slots=null,stale=false}={}){
    const values=windows(rows),layout=slots?.length?slots:values,root=node('span','quota-badges'+(compact?' is-compact':'')+(stale?' is-stale':''));
    root.style?.setProperty('--quota-columns',String(Math.max(1,layout.length)));
    for(const column of layout){
      const row=values.find(value=>value.key===column.key),chip=node('span','quota-chip'+(!row?' is-placeholder':''));
      if(!row){chip.setAttribute('aria-hidden','true');root.append(chip);continue;}
      const tone=row.percent===null?'unknown':row.percent<=0?'exhausted':row.percent<20?'warning':'good';
      const ring=node('span','quota-pie-ring '+tone);ring.style?.setProperty('--quota-pct',String(row.percent??0));ring.setAttribute('aria-hidden','true');
      chip.title=description(row);chip.setAttribute('aria-label',chip.title);chip.append(ring);
      if(!compact)chip.append(node('span','quota-window-label',label(row)),node('span','quota-window-percent',row.percent===null?'—':row.percent+'%'));
      root.append(chip);
    }
    return root;
  }
  function details(rows){
    const root=node('div','quota-details');
    for(const row of windows(rows)){
      const line=node('div','quota-detail');line.append(node('strong','',label(row)+' · '+remaining(row)));
      if(row.percent!==null)line.append(node('span','',t('已用')+' '+Math.round((100-row.percent)*10)/10+'%'));
      if(quantity(row))line.append(node('span','',quantity(row)));
      line.append(node('small','',row.reset?t('恢复时间：')+time(row.reset)+(countdown(row)?' · '+countdown(row):''):row.resetNote||t('恢复时间：')+t('暂未提供')));root.append(line);
    }
    return root;
  }
  function pools(groups,{slots=null,stale=false}={}){
    slots=columns([...(groups||[]).map(group=>group.windows||group.buckets||[]),slots||[]]);
    const root=node('div','quota-pools');
    for(const group of groups||[]){
      const rows=group.windows||group.buckets||[],card=node('details','quota-pool'),head=node('summary','quota-pool-heading');
      card.dataset&&(card.dataset.quotaKey=group.id||group.name||'');
      head.append(node('span','quota-pool-name',group.name||t('官方账号额度')),badges(rows,{slots,stale}));
      const reset=windows(rows).map(row=>[label(row),countdown(row)].filter(Boolean).join(' ')).filter(Boolean).join(' · ');
      if(reset)head.append(node('small','quota-pool-reset',reset));card.append(head,details(rows));
      if(group.models?.length)card.append(node('p','quota-members',t('共用模型：')+group.models.join('、')));
      root.append(card);
    }
    return root;
  }
  function summary(root,value,{slots=null,models=[]}={}){
    const opened=new Set([...(root.querySelectorAll?.('.quota-pool')||[])].filter(row=>row.open).map(row=>row.dataset.quotaKey));
    root.replaceChildren();root.className='quota-summary';
    if(value?.balance)return renderBalance(root,value.balance);
    if(value?.tier)root.append(node('strong','quota-tier',value.tier));
    if(value?.groups?.length)root.append(pools(value.groups,{slots,stale:value.status==='stale'}));
    else for(const item of value?.items||[])if(!models.some(row=>row.name===item.name&&row.quotaTag))root.append(node('p','quota-legacy',[item.name,item.val,item.note].filter(Boolean).join(' · ')));
    if(value?.credits&&!value?.groups?.length)root.append(node('p','quota-credits',value.credits));
    if(value?.status==='stale')root.append(node('p','quota-status',t('保留上次结果，数据尚未更新')));
    if(value?.checkedAt)root.append(node('small','quota-updated',t('额度更新于：')+time(value.checkedAt)));
    for(const row of root.querySelectorAll?.('.quota-pool')||[])row.open=opened.has(row.dataset.quotaKey);
    return root.children.length>0;
  }
  function tool(open){
    const button=node('button','tool-button remaining-quota');button.type='button';button.hidden=true;button.disabled=true;button.onclick=open;button.setAttribute('aria-haspopup','dialog');
    button.quotaLabel=node('span','quota-tool-label',t('剩余额度'));button.quotaValues=node('span','quota-tool-values');button.append(button.quotaLabel,button.quotaValues);return button;
  }
  function hasReadings(rows,summary){
    const measured=list=>windows(list).some(row=>row.percent!==null||finite(row.remaining));
    return measured(rows)||!!summary?.groups?.some(group=>measured(group.windows))||
      !!summary?.items?.some(item=>item?.val!=null&&item.val!=='')||!!summary?.credits;
  }
  function renderTool(button,rows,{stale=false}={}){
    const values=windows(rows);button.dataset.hasQuota=String(values.length>0);button.quotaLabel.textContent=t('剩余额度');button.quotaValues.replaceChildren(badges(rows,{stale}));
    button.title=[t('剩余额度'),...values.map(description),stale?t('保留上次结果，数据尚未更新'):''].filter(Boolean).join('\n');button.setAttribute('aria-label',button.title);
  }
  function accountWindows(value){if(!value?.visible||!Array.isArray(value.limits))return [];const bucket=value.limits.find(row=>row.id==='codex')||(value.limits.length===1?value.limits[0]:null);return bucket?.windows||[];}
  function walletAmount(value){
    // Keep the provider's decimal precision and at most two insignificant currency places.
    const text=String(value??'').trim();
    if(/^[+-]?0+(?:\.0+)?e[+-]?\d+$/i.test(text))return '0';
    if(!/^[+-]?\d+\.\d{3,}$/.test(text))return text;
    let end=text.length;
    const cents=text.indexOf('.')+3;
    while(end>cents&&text[end-1]==='0')end--;
    return text.slice(0,end);
  }
  function renderBalance(root,value){
    const provider={deepseek:'DeepSeek',openrouter:'OpenRouter',openai:'OpenAI'}[value.provider];
    if(provider)root.append(node('strong','quota-tier',provider));
    if(value.status==='unsupported'){
      root.append(node('p','quota-status',t('此接入未提供可查询的余额')));
      if(value.provider==='openai'){
        const link=node('a','quota-billing',t('查看官方账单'));
        link.href='https://platform.openai.com/settings/organization/billing/overview';
        link.target='_blank';link.rel='noopener noreferrer';root.append(link);
      }
      return;
    }
    function amountRow(label,currency,amount){
      const row=node('div','quota-amount');
      row.append(node('span','',label),node('strong','',(currency==='CNY'?'¥ ':'$ ')+walletAmount(amount)));
      return row;
    }
    const budget=value.budget;
    if(budget){
      const section=node('section','quota-wallet');
      if(budget.unlimited)section.append(node('strong','',t('密钥未设预算上限')));
      else{
        const reset={daily:'每日重置',weekly:'每周重置',monthly:'每月重置'}[budget.reset];
        section.append(amountRow(t('密钥剩余预算'),budget.currency,budget.remaining));
        if(Number(budget.limit)>0){
          const bar=node('progress');bar.max=Number(budget.limit);bar.value=Number(budget.remaining);
          bar.setAttribute('aria-label',t('密钥剩余预算'));section.append(bar);
        }
        section.append(node('small','quota-updated',[t('预算上限')+' $ '+walletAmount(budget.limit),t(reset||'')].filter(Boolean).join(' · ')));
      }
      root.append(section);
    }
    for(const wallet of value.wallets||[]){
      const split=wallet.toppedUp!=null||wallet.granted!=null;
      const section=node(split?'details':'section','quota-wallet'),head=node(split?'summary':'div');
      head.append(amountRow(t('账户余额')+' · '+wallet.currency,wallet.currency,wallet.remaining));
      section.append(head);
      if(wallet.toppedUp!=null)section.append(amountRow(t('充值余额'),wallet.currency,wallet.toppedUp));
      if(wallet.granted!=null)section.append(amountRow(t('赠送余额'),wallet.currency,wallet.granted));
      root.append(section);
    }
    if(value.walletError)root.append(node('p','quota-status',t(value.walletError==='permission'?'当前密钥无权查看账户余额':'账户余额暂不可用')));
    if(value.status==='stale')root.append(node('p','quota-status',t('保留上次结果，数据尚未更新')));
    else if(value.error){
      const reason={credential:'请检查 API 密钥',permission:'当前密钥无权查看账户余额',limited:'请求过于频繁，请稍后刷新'};
      root.append(node('p','quota-status',t(reason[value.error]||'账户余额暂不可用')));
    }
    if(value.updatedAt)root.append(node('small','quota-updated',t('额度更新于：')+time(value.updatedAt)));
  }
  function openBalance(load,active=()=>true){
    const dialog=new QuotaDetailsDialog({refresh:()=>read(true),onClose:()=>dialog.root.remove()});
    dialog.root.classList.add('mobile-sheet','balance-sheet');
    async function read(refresh){
      if(!active())return dialog.close();
      dialog.render(null,{loading:true});
      try{
        const balance=await load(refresh);
        if(dialog.root.open&&active())dialog.render({balance});
        else dialog.close();
      }catch{
        if(dialog.root.open&&active())dialog.render(null,{error:t('账户余额暂不可用')});
        else dialog.close();
      }
    }
    dialog.show();void read(false);return dialog;
  }
  // Keep reads and pending work in memory. Never key a reusable entry by a chat id alone.
  function cache(){
    const rows=new Map();
    return {get:key=>key?rows.get(key):undefined,clear:()=>rows.clear(),
      put(key,row){
        if(key){
          rows.delete(key);rows.set(key,row);
          if(rows.size>16)rows.delete(rows.keys().next().value);
        }
        return row;
      }};
  }
  function accountNumber(row){return t('账号 {number}').replace('{number}',String(row.quotaNumber).padStart(2,'0'));}
  function revealNotice(panel,accounts){
    const event=panel.quotaNotice;
    panel.quotaNotice=null;
    const row=event.quotaNumber&&accounts.find(item=>item.quotaNumber===event.quotaNumber);
    const card=row&&[...panel.rows.children].find(item=>item.accountRowId===row.id);
    const target=card||(!event.quotaNumber&&(panel.globalReset||panel.resetCard?.root))||panel.rows;
    requestAnimationFrame(()=>{
      if(!panel.visible()||panel.disposed||!target.isConnected)return;
      const visible=target.hidden?panel.rows:target;
      visible.scrollIntoView({block:'center'});
      visible.tabIndex=-1;visible.focus({preventScroll:true});
    });
  }
  return {cache,windows,label,columns,badges,details,pools,summary,tool,renderTool,hasReadings,accountWindows,description,time,walletAmount,t,openBalance,accountNumber,revealNotice};
})();

class AccountQuotaIndicator {
  constructor({read,context,visible,open=()=>{},onChange=()=>{},now=()=>Date.now()}){
    Object.assign(this,{read,context,visible,onChange,now});
    this.cache=QuotaDisplay.cache();this.key=null;this.row=null;
    this.root=QuotaDisplay.tool(open);
  }
  get value(){return this.row?.value||null;}
  get loading(){return !!this.row?.pending;}
  get error(){return this.row?.error||'';}
  clear(){this.cache.clear();this.key=null;this.row=null;this.render();}
  async refresh(force=false){
    const context=this.context();
    if(!context){this.key=null;this.row=null;this.render();return;}
    if(context.key!==this.key){
      this.key=context.key;
      const scope=context.transient?null:this.key;
      this.row=this.cache.get(scope)||this.cache.put(scope,{value:null,checkedAt:null,retryAt:0,error:''});
    }
    const row=this.row;
    if(!this.visible()){this.root.hidden=true;return;}
    if(row.pending){this.render();return row.pending;}
    if(!force&&(row.error?this.now()<row.retryAt:row.checkedAt!==null&&this.now()-row.checkedAt<300000)){this.render();return;}
    row.pending=this.load(row,context,force);this.render();
    try{await row.pending;}
    finally{row.pending=null;if(row===this.row&&this.context()?.key===this.key)this.render();}
  }
  async load(row,context,force){
    try{
      const value=await this.read(context,force);
      const current=this.context();
      if(current&&current.key!==context.key)return;
      // Keep only the display data. Reset actions and account details must never come from this cache.
      if(row.value?.accountKey&&value?.accountKey!==row.value.accountKey)row.value=null;
      row.error=value?.error||'';
      if(!row.error||!row.value)row.value=value?.apiBalance?{visible:true,apiBalance:true}:
        value&&{visible:value.visible,accountKey:value.accountKey,updatedAt:value.updatedAt,limits:value.limits};
      if(!row.error)row.checkedAt=this.now();
    }catch(error){row.error=error.message||QuotaDisplay.t('额度暂不可用');}
    row.retryAt=row.error?this.now()+60000:0;
  }
  render(){
    const rows=QuotaDisplay.accountWindows(this.value);
    this.root.disabled=!this.value?.visible||!this.key||this.context()?.key!==this.key||
      !this.value.apiBalance&&!QuotaDisplay.hasReadings(rows,{groups:this.value.limits});
    this.root.hidden=this.root.disabled||!this.visible();
    QuotaDisplay.renderTool(this.root,rows,{stale:!!this.error});this.onChange(this.value,this.error,this.loading);
  }
}
// Independent containers reuse presentation; the owning view retains query and identity state.
class QuotaDetailsDialog {
  constructor({refresh,onClose=()=>{}}){
    const make=(tag,cls,text)=>{const node=document.createElement(tag);node.className=cls;if(text!==undefined)node.textContent=text;return node;};
    this.root=make('dialog','picker quota-details-dialog');this.root.setAttribute('aria-label',QuotaDisplay.t('剩余额度'));
    const head=make('div','picker-head');this.title=make('h2','',QuotaDisplay.t('剩余额度'));const close=make('button','icon-button','×');close.type='button';close.setAttribute('aria-label',QuotaDisplay.t('关闭'));close.onclick=()=>this.close();head.append(this.title,close);
    this.content=make('div','quota-summary');this.error=make('p','error');this.error.setAttribute('role','status');this.refresh=make('button','tool-button',QuotaDisplay.t('刷新额度'));this.refresh.type='button';this.refresh.onclick=refresh;this.root.append(head,this.content,this.error,this.refresh);this.root.addEventListener('close',onClose);document.body.append(this.root);
  }
  render(value,{loading=false,error='',models=[]}={}){
    this.title.textContent=QuotaDisplay.t('剩余额度');this.root.setAttribute('aria-label',this.title.textContent);QuotaDisplay.summary(this.content,value,{models});
    if(!this.content.children.length){const text=document.createElement('p');text.className='account-muted';text.textContent=QuotaDisplay.t(loading?'正在读取额度…':'暂未提供额度信息');this.content.append(text);}
    this.error.textContent=error;this.error.hidden=!error;this.refresh.textContent=QuotaDisplay.t('刷新额度');this.refresh.disabled=loading;
    this.refresh.hidden=value?.balance?.status==='unsupported';
  }
  show(){this.root.showModal();}
  close(){if(this.root.open)this.root.close();}
  dispose(){this.close();this.root.remove();}
}
if(typeof module!=='undefined')module.exports={QuotaDisplay,AccountQuotaIndicator,QuotaDetailsDialog};
