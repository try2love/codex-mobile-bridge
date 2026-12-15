'use strict';
// Preserve the existing forms and handlers while presenting each module as a compact overview.
(() => {
  const $=id=>document.getElementById(id),t=BridgeI18n.t;
  const text=(tag,key,cls='')=>{const n=document.createElement(tag);n.className=cls;n.dataset.i18n=key;n.textContent=t(key);return n;};
  const module=name=>{const n=document.createElement('section');n.dataset.panel=name;n.hidden=true;$('settings').insertBefore(n,$('save-bar'));return n;};
  const codexPaths=$('codex-paths');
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
  const header=document.createElement('section');header.id='client-config-header';header.className='ui-card';header.hidden=true;
  $('settings').before(clients);clients.after(back,header);
  const claudeArticle=native.querySelectorAll(':scope > article')[1],claudeCli=document.createElement('details');claudeCli.className='account-compact';
  claudeCli.append(text('summary','Claude Code CLI 接入'));const claudeCliRoot=document.createElement('div');claudeCliRoot.id='cli-access-claude-content';claudeCli.append(claudeCliRoot);claudeArticle.append(claudeCli);
  let client=null;const clientPages=new Map();
  function hasClient(id){return id?.startsWith('codex:')||!!document.querySelector('[data-client-config="'+id+'"]');}
  function clientPage(id){
    if(id==='codex'||id?.startsWith('codex:'))return accounts;
    if(clientPages.has(id))return clientPages.get(id);
    const page=module('accounts');page.dataset.clientConfig=id;page.classList.add('client-config-hidden');page.hidden=$('clients-page').hidden;clientPages.set(id,page);return page;
  }
  function forgetClient(id){const page=clientPages.get(id);if(page){page.remove();clientPages.delete(id);}if(client===id)selectClient(null);}
  function selectClient(id){
    const previous=client,section=id?.startsWith('codex:')?'codex':id;
    client=id;native.classList.toggle('client-config-hidden',!['claude','deepseek'].includes(id));
    back.hidden=header.hidden=!id;clients.classList.toggle('configuration-open',!!id);
    header.replaceChildren();
    document.querySelectorAll('[data-client-config]').forEach(n=>n.classList.toggle('client-config-hidden',n.dataset.clientConfig!==section));
    codexPaths.classList.toggle('client-config-hidden',section!=='codex'||!!id?.startsWith('codex:'));
    document.dispatchEvent(new CustomEvent('bridge-client-config',{detail:id}));
    if(id){back.scrollIntoView({block:'start'});back.focus({preventScroll:true});}
    else if(previous){
      const origin=[...clients.querySelectorAll('[data-manage-client]')].find(n=>n.dataset.manageClient===previous)||$('refresh-clients');
      origin.focus();origin.scrollIntoView({block:'nearest'});
    }
  }
  back.onclick=()=>selectClient(null);selectClient(null);
  // Keep connection setup visible; secondary settings stay compact.
  for(const article of document.querySelectorAll('[data-panel="network"] > article')){
    if(!article.classList.contains('network-page'))compact(article).open=article.contains($('connections'));
  }
  window.GatewayLayout={selectClient,hasClient,clientPage,forgetClient,tab(name){back.hidden=header.hidden=name!=='accounts'||!client;}};
})();
