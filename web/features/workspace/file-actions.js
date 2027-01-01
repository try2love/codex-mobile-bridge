'use strict';
// One file-choice flow for browser, Android and iOS; downloads still use the host's manager.
window.BridgeFileActions = (() => {
  const workbenches=new WeakMap(),t=text=>BridgeI18n.t(text);
  const read=(workbench,session,url)=>workbench.reads?.read(session,url) ?? workbench.request(url);
  const node=(tag,text,cls='')=>{const n=document.createElement(tag);n.className=cls;if(text!==undefined)n.textContent=text;return n;};
  function dialog(title){const box=node('dialog',undefined,'picker'),head=node('div',undefined,'picker-head'),close=node('button','×','icon-button');close.type='button';close.setAttribute('aria-label',t('关闭'));close.onclick=()=>box.close();head.append(node('h2',title),close);box.append(head);box.addEventListener('close',()=>box.remove());document.body.append(box);return box;}
  function fileSheet(workbench,entry){
    const box=dialog(''),head=box.firstChild,close=head.lastChild;
    box.classList.add('wb-file-sheet','mobile-sheet');
    function update(info){
      const title=node('button',undefined,'wb-sheet-title'),meta=node('small');
      title.type='button';title.setAttribute('aria-expanded','false');title.title=info.name;
      const hint=node('span',t('完整名称'));
      if(info.kind==='directory')meta.append(t('文件夹'));
      else if(Number.isFinite(info.size))meta.append(workbench.size(info.size));
      const name=workbench.fileName(info,'strong');
      const hasMeta=!!meta.textContent;
      title.append(name,meta);meta.append(hint);
      title.onclick=()=>{
        const expanded=title.getAttribute('aria-expanded')!=='true';
        title.setAttribute('aria-expanded',String(expanded));hint.textContent=t(expanded?'收起名称':'完整名称');
      };
      box.setAttribute('aria-label',info.name);
      head.replaceChildren(workbench.fileIcon(info),title,close);
      requestAnimationFrame(()=>{
        if(!title.isConnected)return;
        const text=name.firstElementChild||name;
        hint.hidden=text.scrollWidth<=text.clientWidth&&name.scrollWidth<=name.clientWidth&&name.scrollHeight<=name.clientHeight;
        title.disabled=hint.hidden;
        meta.hidden=hint.hidden&&!hasMeta;
      });
    }
    update(entry);return {box,update};
  }
  function download(box,url,name){
    const link=node('a',t('下载到本地'),'wb-download');
    link.prepend(window.BridgeUIIcons.create('download'));
    link.href=url;link.download=name;link.dataset.directDownload='true';
    link.onclick=()=>setTimeout(()=>box.close(),0);box.append(link);
  }
  function attach(anchor,upload,reference,choices=[]){
    const box=node('dialog',undefined,'attachment-menu');box.setAttribute('aria-label',t('添加附件'));
    document.body.append(box);box.addEventListener('close',()=>box.remove());
    const uploads=!upload?[]:window.BridgeUploadSource?[['照片图库',()=>upload('photos')],['选择手机文件',()=>upload('files')]]:[['从本机上传',upload]];
    const entries=[...uploads.map(([label,action])=>({label:t(label),action})),...(reference?[{label:t('引用宿主机文件'),action:reference}]:[]),...choices];
    for(const {label,action,disabled=false,title=''} of entries){
      const button=node('button',label,'plain');button.type='button';button.disabled=disabled;button.title=title;button.onclick=()=>{box.close();action();};box.append(button);
    }
    box.addEventListener('click',event=>{if(event.target===box)box.close();});
    box.showModal();box.focus();
    const rect=anchor.getBoundingClientRect(),bounds=box.getBoundingClientRect(),viewport=window.visualViewport;
    const left=viewport?.offsetLeft||0,top=viewport?.offsetTop||0,width=viewport?.width||innerWidth;
    box.style.left=Math.max(left+8,Math.min(rect.left,left+width-bounds.width-8))+'px';
    box.style.top=Math.max(top+8,rect.top-bounds.height-8)+'px';
  }
  async function addReference(workbench,session,info,picker){
    const current=()=>picker.open&&session===workbench.current&&!workbench.composer.disabled&&!workbench.composer.readOnly;
    if(!current())return false;
    const attachment=session.capabilities?.referenceDelivery==='attachment';
    if(attachment&&info.kind==='directory')throw Error('当前接入只能添加单个文件，请打开文件夹后选择文件');
    if(attachment&&info.projectPath===null){
      const box=dialog(t('以附件形式添加？'));
      box.classList.add('reference-confirm');
      const row=node('div',undefined,'copy-dialog-actions'),cancel=node('button',t('取消'),'plain'),accept=node('button',t('加入草稿'),'primary');
      cancel.type=accept.type='button';cancel.onclick=()=>box.close();accept.onclick=()=>box.close('add');
      row.append(cancel,accept);
      box.append(node('p',info.absolutePath,'reference-path'),node('p',t('此文件位于项目外。发送消息时会附上文件的完整内容。')),row);
      const confirmed=await new Promise(resolve=>{
        box.addEventListener('close',()=>resolve(box.returnValue==='add'),{once:true});
        box.showModal();
      });
      if(!confirmed||!current()||session.capabilities?.referenceDelivery!=='attachment')return false;
      info={...info,asAttachment:true};
    }
    return workbench.referenceFile(session,info);
  }
  function pickReference(workbench){
    const session=workbench.current,input=workbench.composer;
    if(!session||!input||input.disabled||input.readOnly)return;
    const box=dialog(t('引用宿主机文件')),folder=node('button',t('引用此文件夹'),'wb-reference-folder');
    const footer=node('div',undefined,'wb-reference-footer'),status=node('p','','wb-status'),list=node('div',undefined,'wb-file-list'),more=node('button',t('加载更多'),'wb-load-more');
    box.classList.add('host-file-picker');box.setAttribute('aria-label',t('引用宿主机文件'));
    folder.hidden=session.capabilities?.referenceDelivery==='attachment';
    folder.type=more.type='button';folder.prepend(window.BridgeUIIcons.create('files'));
    let path='',parent=null,query='',next=null,loading,loaded=false;
    const current=()=>box.open&&session===workbench.current&&!input.disabled&&!input.readOnly;
    const controls=()=>{folder.disabled=!!loading||!loaded||!path;more.disabled=!!loading;};
    function enter(target){tools.setValue('');navigate(target,'');}
    const tools=workbench.fileNavigation(session,{
      onUp:()=>enter(parent),onDirectory:enter,onSearch:value=>navigate(path,value),
      onFile:async info=>{
        if(await addReference(workbench,session,info,box)){box.close();workbench.notify(t('已加入草稿，尚未发送'));}
      },
      onError:message=>{status.textContent=message;},
    });
    status.setAttribute('role','status');footer.append(status,folder);list.append(more);
    box.append(tools.toolbar,list,footer);
    async function navigate(target,value,append=false){
      if(!current())return;
      loading?.abort();
      const controller=loading=new AbortController();
      controls();status.textContent=t('正在读取目录…');
      if(!append){
        loaded=false;
        if(target!==path){path=target;parent=workbench.directoryParent(path);tools.location(path,parent);}
        list.replaceChildren(more);more.hidden=true;list.scrollTop=0;
      }
      try{
        const url=workbench.url(session,'',target,'host')+'&hidden=false&search='+encodeURIComponent(value)+'&offset='+(append?next:0);
        const result=await workbench.reads.read(session,url,controller.signal);
        if(!current()||controller.signal.aborted)return;
        path=result.path??target;parent=result.parentPath??null;query=value;loaded=true;
        tools.location(path||result.project,parent);
        if(result.entries.length)status.replaceChildren(...workbench.fileCount(result.total??result.entries.length));
        else status.textContent=t('当前目录没有匹配的文件');
        for(const entry of result.entries){
          const row=workbench.fileRow(entry,()=>entry.kind==='directory'?enter(entry.path):tools.resolve(entry.path),true);
          list.insertBefore(row,more);
        }
        next=result.nextOffset;more.hidden=next==null;
      }catch(error){
        if(current()&&!controller.signal.aborted)status.textContent=t(error.message);
      }
      finally{if(loading===controller){loading=null;controls();}}
    }
    folder.onclick=()=>tools.resolve(path,true);more.onclick=()=>navigate(path,query,true);
    box.addEventListener('close',()=>{tools.cancel();loading?.abort();});
    box.showModal();box.focus();navigate('','');
  }
  function renameForm(box,workbench,session,entry){
    const form=node('form',undefined,'wb-rename'),input=node('input'),error=node('p','','error');
    const submit=node('button',t('重命名'),'primary'),cancel=node('button',t('取消'),'plain');
    const actions=node('div',undefined,'copy-dialog-actions');
    input.value=entry.name;input.autocomplete='off';input.autocapitalize='off';input.spellcheck=false;
    input.setAttribute('aria-label',t('新名称'));error.setAttribute('role','alert');
    cancel.type='button';cancel.onclick=()=>box.close();submit.disabled=true;
    input.oninput=()=>{error.textContent='';submit.disabled=!input.value.trim()||input.value===entry.name;};
    form.onsubmit=async event=>{
      event.preventDefault();
      if(submit.disabled||!box.open||session!==workbench.current)return;
      submit.disabled=input.disabled=true;
      try{
        await workbench.renameEntry(session,entry,input.value);
        box.close();
      }catch(failure){
        error.textContent=t(failure.message);submit.disabled=input.disabled=false;input.focus();
      }
    };
    actions.append(cancel,submit);form.append(input,error,actions);box.replaceChildren(box.firstChild,form);
    input.focus();const dot=entry.name.lastIndexOf('.');
    input.setSelectionRange(0,entry.kind==='file'&&dot>0?dot:entry.name.length);
  }
  function menu(workbench,session,entry){
    if(session!==workbench.current)return;
    const {box}=fileSheet(workbench,entry),url=workbench.url(session,'download',entry.path)+'&explicit=1'+(entry.kind==='directory'?'&archive=1':'');
    if(entry.downloadable!==false)download(box,url,entry.name+(entry.kind==='directory'?'.zip':''));
    if(entry.renameVersion){
      const rename=node('button',t('重命名'),'plain');
      rename.type='button';rename.prepend(window.BridgeUIIcons.create('edit'));
      rename.onclick=()=>renameForm(box,workbench,session,entry);box.append(rename);
    }
    const copy=node('button',t('复制绝对路径'),'plain message-copy');copy.type='button';
    copy.onclick=()=>BridgeClipboard.copyWithFeedback(async()=>{
      const info=await read(workbench,session,workbench.url(session,'info',entry.path));
      if(session!==workbench.current||!box.open)throw Error(t('复制失败，请重试'));
      if(typeof info.absolutePath!=='string')throw Error(t('复制失败，请重试'));
      return info.absolutePath;
    },copy,workbench.notify);box.append(copy);
    if(workbench.composer&&!(entry.kind==='directory'&&session.capabilities?.referenceDelivery==='attachment')){
      const quote=node('button',t('引用到消息'),'plain');quote.type='button';quote.disabled=workbench.composer.disabled||workbench.composer.readOnly;
      quote.prepend(window.BridgeUIIcons.create('quote'));
      quote.onclick=async()=>{
        quote.disabled=true;
        try{const info=await read(workbench,session,workbench.url(session,'info',entry.path));
          if(session!==workbench.current||!box.open)return;
          if(await addReference(workbench,session,info,box)){box.close();workbench.notify(t('已加入草稿，尚未发送'));}
        }catch(error){if(box.open&&session===workbench.current)workbench.notify(t(error.message));}
        finally{quote.disabled=workbench.composer.disabled||workbench.composer.readOnly;}
      };box.append(quote);
    }
    if(entry.kind==='directory'&&entry.downloadable!==false)box.append(node('p',t('文件夹将打包为 ZIP，准备完成后显示下载总量。'),'muted'));
    box.showModal();
  }
  function bindRow(row,workbench,session,entry){
    if(entry.kind==='blocked')return;
    let timer=null,start=null,suppress=false;
    const clear=()=>{clearTimeout(timer);timer=null;};
    row.addEventListener('contextmenu',e=>{e.preventDefault();clear();if(!suppress)menu(workbench,session,entry);});
    row.addEventListener('pointerdown',e=>{if(e.pointerType==='mouse'||e.button>0)return;start={x:e.clientX,y:e.clientY};suppress=false;clear();timer=setTimeout(()=>{timer=null;if(!row.isConnected)return;suppress=true;menu(workbench,session,entry);},550);});
    row.addEventListener('pointermove',e=>{if(start&&Math.hypot(e.clientX-start.x,e.clientY-start.y)>10)clear();});
    for(const event of ['pointerup','pointercancel','pointerleave'])row.addEventListener(event,clear);
    row.addEventListener('click',e=>{if(suppress){e.preventDefault();e.stopImmediatePropagation();suppress=false;}},true);
    row.addEventListener('keydown',e=>{if(e.key==='F10'&&e.shiftKey){e.preventDefault();menu(workbench,session,entry);}});
  }
  async function choose(anchor,workbench){
    const session=workbench.current;if(!session)return;
    const {box,update}=fileSheet(workbench,{name:anchor.textContent.trim()||t('文件')});
    const choice=(label,icon,run)=>{
      const button=node('button',t(label),'plain');
      button.type='button';button.prepend(window.BridgeUIIcons.create(icon));
      button.onclick=async()=>{
        box.close();
        if(session!==workbench.current)return;
        try{await run();}catch(error){workbench.notify(t(error.message));}
      };
      box.append(button);
    };
    const status=node('p',t('正在读取文件…'),'muted');box.append(status);box.showModal();
    try{
      const url=new URL(anchor.href,location.href);url.searchParams.set('info','1');
      const info=await workbench.request(url.pathname+url.search);
      if(!box.open||session!==workbench.current)return box.close();
      update(info);status.remove();
      const locatable=info.locatable&&info.path;
      const start=Number(anchor.dataset.sourceLine),end=Number(anchor.dataset.sourceEnd||anchor.dataset.sourceLine);
      if(locatable&&info.kind!=='directory'){
        if(Number.isInteger(start)&&start>=1&&start<=1000000&&Number.isInteger(end)&&end>=start&&end<=1000000)
          choice('查看代码位置','source',()=>workbench.openSourceLocation(session,info.path,start,end));
        choice('预览文件','preview',()=>workbench.preview(session,info));
      }
      if(locatable)choice('定位并打开所在文件夹','files',()=>workbench.locate(session,info.path));
      if(info.kind!=='directory'){
        if(info.downloadable===false)box.append(node('p',t('此文件暂不可下载。'),'muted'));
        else if(info.size<=info.clickDownloadMiB*1024*1024)download(box,anchor.href,info.name);
        else box.append(node('p',t('文件超过点击下载阈值，请在文件标签页中定位后长按下载。'),'muted'));
      }
      if(!locatable)box.append(node('p',t('此文件位于聊天项目之外，无法在当前文件标签页中定位。'),'muted'));
    }catch(error){status.textContent=t(error.message);status.className='error';}
  }
  document.addEventListener('click',event=>{
    const unavailable=event.target.closest?.('[data-unavailable-file]');
    if(unavailable){const workbench=workbenches.get(unavailable.closest('.chat'));if(workbench){event.preventDefault();workbench.notify(t('文件不在当前项目中或已不可用'));}return;}
    const anchor=event.target.closest?.('a[href]');
    if(!anchor||event.defaultPrevented||event.button!==0||anchor.dataset.directDownload||anchor.hasAttribute('data-image-preview')||typeof BridgeDownload==='undefined'||!BridgeDownload.eligible(anchor.href,location.href))return;
    const chat=anchor.closest('.chat'),workbench=chat&&workbenches.get(chat);if(!workbench)return;
    event.preventDefault();event.stopImmediatePropagation();choose(anchor,workbench);
  },true);
  function mountSettings(container,request,{ready=()=>document.getElementById('app')?.hidden===false}={}){
    if(!container)return;
    const field=node('fieldset',undefined,'appearance-section'),legend=node('legend',t('文件传输')),row=node('div',undefined,'transfer-limit');
    const label=node('label',t('上传与点击下载阈值（MiB）')),input=node('input'),save=node('button',t('保存'),'plain'),message=node('p','','muted');
    legend.dataset.i18n='文件传输';label.dataset.i18n='上传与点击下载阈值（MiB）';label.htmlFor=input.id='transfer-limit-mib';
    input.type='number';input.min='1';input.max='1048576';input.step='1';input.required=true;
    save.type='button';save.dataset.i18n='保存';save.setAttribute('data-i18n-aria-label','保存文件大小阈值');save.setAttribute('aria-label',t('保存文件大小阈值'));
    message.setAttribute('role','status');row.append(input,save);field.append(legend,label,row,message);container.append(field);
    let dirty=false,loading=false;input.oninput=e=>{e.stopPropagation();dirty=true;};input.onchange=e=>e.stopPropagation();
    const read=async()=>{if(dirty||loading||document.hidden||container.hidden||('open' in container&&!container.open)||!ready())return;loading=true;try{const value=await request();if(!dirty){input.value=value.clickDownloadMiB;message.textContent='';}}catch(e){message.textContent=t(e.message);}finally{loading=false;}};
    save.onclick=async()=>{if(!input.reportValidity())return;save.disabled=true;const value=Number(input.value);try{await request({clickDownloadMiB:value});if(Number(input.value)===value)dirty=false;message.textContent=t('已保存，立即生效');}catch(e){message.textContent=t(e.message);}finally{save.disabled=false;}};
    // Fetch on reveal/focus, not on a timer. Transfers read the latest server policy.
    new MutationObserver(()=>{if(!container.hidden&&(!('open' in container)||container.open))read();}).observe(container,{attributes:true,attributeFilter:['hidden','open']});
    window.addEventListener('focus',read);document.addEventListener('bridge-authenticated',read);return field;
  }
  return {register:(chat,workbench)=>workbenches.set(chat,workbench),bindRow,menu,mountSettings,attach,pickReference};
})();
