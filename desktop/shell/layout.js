'use strict';
// Preserve the existing forms and handlers while presenting each module as a compact overview.
(() => {
  const $=id=>document.getElementById(id),t=BridgeI18n.t;
  const text=(tag,key,cls='')=>{const n=document.createElement(tag);n.className=cls;n.dataset.i18n=key;n.textContent=t(key);return n;};
  const module=name=>{const n=document.createElement('section');n.dataset.panel=name;n.hidden=true;$('settings').insertBefore(n,$('save-bar'));return n;};
  const descriptions={accounts:'管理各客户端的连接与账号。',devices:'管理网关登录、受信任设备与访问保护。',notifications:'配置推送通道、通知事件与跳转方式。',advanced:'管理应用偏好、版本与运行诊断。'};
  const description=text('p','','module-description');description.hidden=true;$('hero-card').after(description);
  module('devices').append($('auth-mode').closest('article'));
  const codexPaths=module('accounts');codexPaths.append($('codex-home').closest('article'));codexPaths.dataset.clientConfig='codex';
  const accounts=$('accounts-content').closest('section');accounts.dataset.clientConfig='codex';
  const back=text('button','返回客户端列表','client-config-back');back.type='button';accounts.before(back);back.hidden=true;
  const native=$('desktop-connections');for(const [index,article] of [...native.querySelectorAll(':scope > article')].entries())article.dataset.clientConfig=index===0?'deepseek':'claude';
  $('harness-panel').dataset.clientConfig='deepseek';
  // Secondary access mode and advanced paths remain available inside the selected client.
  function compact(article,label){const details=document.createElement('details');details.className='module-setting';const heading=article.querySelector('h2,h3,summary');const summary=text('summary',label||heading?.dataset.i18n||heading?.textContent||'设置');article.before(details);details.append(summary,article);return details;}
  compact($('harness-panel').querySelector('article'),'官方 Web');
  const clients=document.createElement('section');clients.dataset.panel='accounts';clients.id='clients-page';clients.className='ui-scope';clients.hidden=true;
  clients.innerHTML=`<div class="ui-small-title-row">
    <h2 class="ui-small-title" data-i18n="本机客户端">本机客户端</h2>
    <div class="ui-small-title-actions">
      <button type="button" class="btn is-pill is-surface" id="refresh-clients">
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 12a8 8 0 1 1-2.34-5.66L20 8M20 3v5h-5"/></svg>
        <span data-client-scan-label data-i18n="重新扫描">重新扫描</span>
      </button>
      <button type="button" class="btn is-pill is-soft" id="add-client" aria-haspopup="dialog">
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
        <span data-i18n="添加客户端">添加客户端</span>
      </button>
    </div>
  </div>
  <p id="client-scan-status" class="client-scan-status" role="status"></p>
  <div id="client-overview"></div>`;
  $('settings').before(clients);clients.after(back);
  const claudeArticle=native.querySelectorAll(':scope > article')[1],claudeCli=document.createElement('details');claudeCli.className='account-compact';
  claudeCli.append(text('summary','Claude Code CLI 接入'));const claudeCliRoot=document.createElement('div');claudeCliRoot.id='cli-access-claude-content';claudeCli.append(claudeCliRoot);claudeArticle.append(claudeCli);
  let client=null;const clientPages=new Map();
  function updateDescription(){description.hidden=!description.dataset.i18n||(description.dataset.i18n===descriptions.accounts&&!client);}
  function hasClient(id){return id?.startsWith('codex:')||!!document.querySelector('[data-client-config="'+id+'"]');}
  function clientPage(id){
    if(id==='codex'||id?.startsWith('codex:'))return accounts;
    if(clientPages.has(id))return clientPages.get(id);
    const page=module('accounts');page.dataset.clientConfig=id;page.classList.add('client-config-hidden');page.hidden=$('clients-page').hidden;clientPages.set(id,page);return page;
  }
  function forgetClient(id){const page=clientPages.get(id);if(page){page.remove();clientPages.delete(id);}if(client===id)selectClient(null);}
  function selectClient(id){client=id;updateDescription();const section=id?.startsWith('codex:')?'codex':id;native.classList.toggle('client-config-hidden',!['claude','deepseek'].includes(id));back.hidden=!id;clients.classList.toggle('configuration-open',!!id);document.querySelectorAll('[data-client-config]').forEach(n=>n.classList.toggle('client-config-hidden',n.dataset.clientConfig!==section));codexPaths.classList.toggle('client-config-hidden',section!=='codex'||!!id?.startsWith('codex:'));(id?back:clients).scrollIntoView({block:'start'});document.dispatchEvent(new CustomEvent('bridge-client-config',{detail:id}));}
  back.onclick=()=>selectClient(null);selectClient(null);
  // Keep connection setup and device controls visible; secondary settings stay compact.
  for(const name of ['network','devices','notifications'])for(const article of document.querySelectorAll('[data-panel="'+name+'"] > article'))if(!article.classList.contains('network-page'))compact(article).open=name==='devices'||name==='network'&&article.contains($('connections'));
  const notificationPage=document.querySelector('[data-panel="notifications"]');
  const groups=[['推送通道',['bark-enabled','ntfy-enabled','pushplus-enabled','webhook-enabled','mobile-enabled']],['通知事件',['security-enabled','address-enabled','watches']],['内容与跳转',['click-base']],['帮助与测试',[]]];
  for(const [title,ids] of groups){const group=document.createElement('div');group.className='module-group';group.append(text('h2',title));notificationPage.append(group);for(const id of ids){const setting=$(id)?.closest('.module-setting');if(setting){group.append(setting);if(title==='推送通道'){const status=document.createElement('span');status.className='module-status';status.dataset.notificationStatus=id;setting.querySelector(':scope > summary')?.append(status);}}}if(!ids.length)for(const setting of notificationPage.querySelectorAll(':scope > .module-setting'))group.append(setting);}
  const maintenance=document.querySelector('[data-panel="advanced"]');const maintenanceTabs=document.createElement('div');maintenanceTabs.className='maintenance-tabs';
  for(const [key,label] of [['general','常规'],['updates','更新'],['logs','日志与诊断']]){const b=text('button',label);b.type='button';b.onclick=()=>maintenanceTab(key);b.dataset.maintenanceTab=key;maintenanceTabs.append(b);}maintenance.before(maintenanceTabs);
  function maintenanceTab(key){maintenance.hidden=key!=='general';for(const name of ['updates','logs'])document.querySelector('[data-panel="'+name+'"]').hidden=name!==key;maintenanceTabs.querySelectorAll('button').forEach(b=>b.classList.toggle('active',b.dataset.maintenanceTab===key));}
  window.GatewayLayout={selectClient,hasClient,clientPage,forgetClient,tab(name,{section='general'}={}){const key=descriptions[name]||'';description.dataset.i18n=key;description.textContent=t(key);updateDescription();back.hidden=name!=='accounts'||!client;maintenanceTabs.hidden=name!=='advanced';if(name==='advanced')maintenanceTab(['updates','logs'].includes(section)?section:'general');}};
})();
