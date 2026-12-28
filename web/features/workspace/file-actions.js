'use strict';
// One file-choice flow for browser, Android and iOS; downloads still use the host's manager.
window.BridgeFileActions = (() => {
  const workbenches=new WeakMap(),t=text=>BridgeI18n.t(text);
  const node=(tag,text,cls='')=>{const n=document.createElement(tag);n.className=cls;if(text!==undefined)n.textContent=text;return n;};
  function dialog(title){const box=node('dialog',undefined,'picker'),head=node('div',undefined,'picker-head'),close=node('button','×','icon-button');close.type='button';close.setAttribute('aria-label',t('关闭'));close.onclick=()=>box.close();head.append(node('h2',title),close);box.append(head);box.addEventListener('close',()=>box.remove());document.body.append(box);return box;}
  function download(box,url,name){const link=node('a',t('下载到本地'),'wb-download');link.href=url;link.download=name;link.dataset.directDownload='true';link.onclick=()=>setTimeout(()=>box.close(),0);box.append(link);return link;}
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
    const box=dialog(t('引用宿主机文件')),toolbar=node('div',undefined,'wb-toolbar'),up=node('button',t('上一级'),'plain'),folder=node('button',t('引用此文件夹'),'plain'),location=node('p','','wb-path'),form=node('form',undefined,'wb-search'),search=node('input'),submit=node('button',t('搜索'),'plain'),status=node('p','','muted'),list=node('div',undefined,'wb-file-list'),more=node('button',t('加载更多'),'plain');
    box.classList.add('host-file-picker');
    folder.hidden=session.capabilities?.referenceDelivery==='attachment';
    const pathForm=node('form',undefined,'wb-search'),pathInput=node('input'),openPath=node('button',t('打开'),'plain');
    pathInput.type='text';pathInput.setAttribute('aria-label',t('文件或文件夹的完整路径'));pathInput.placeholder=t('文件或文件夹的完整路径');openPath.type='submit';pathForm.append(pathInput,openPath);
    up.type=folder.type=more.type='button';search.type='search';search.placeholder=t('搜索当前目录');search.setAttribute('aria-label',t('搜索当前目录'));submit.type='submit';form.append(search,submit);toolbar.append(up,folder);box.append(location,pathForm,toolbar,form,status,list);list.append(more);
    let path='',parent=null,ticket=0,busy=false,next=null;
    const current=()=>box.open&&session===workbench.current&&!input.disabled&&!input.readOnly;
    const controls=()=>{up.disabled=busy||parent==null;folder.disabled=busy||!path;more.disabled=busy;submit.disabled=openPath.disabled=busy;};
    async function select(entry){
      if(busy||!current())return;busy=true;controls();
      try{const info=await workbench.request(workbench.url(session,'info',entry.path,'host'));
        if(await addReference(workbench,session,info,box)){box.close();workbench.notify(t('已加入草稿，尚未发送'));}
      }catch(error){if(current())status.textContent=t(error.message);}
      finally{busy=false;controls();}
    }
    async function navigate(target,append=false){
      if(busy||!current())return;
      const generation=++ticket;busy=true;path=target;controls();status.textContent=t('正在读取目录…');if(!append){list.replaceChildren(more);list.scrollTop=0;}
      try{
        const result=await workbench.request(workbench.url(session,'',path,'host')+'&hidden=false&search='+encodeURIComponent(search.value||'')+'&offset='+(append?next:0));
        if(!current()||generation!==ticket)return;
        path=result.path??path;parent=result.parentPath??null;
        pathInput.value=path||result.project;
        location.textContent=path||result.project;status.textContent=result.entries.length?'':t('当前目录没有匹配的文件');
        for(const entry of result.entries){
          const row=node('button',undefined,'wb-file');row.type='button';row.disabled=entry.kind==='blocked';row.dataset.path=entry.path;
          row.append(workbench.fileIcon(entry),node('span',entry.name,'wb-file-name'),node('span',entry.kind==='directory'?t('文件夹'):workbench.size(entry.size||0),'wb-file-meta'));
          row.onclick=()=>{if(entry.kind==='directory'){search.value='';navigate(entry.path);}else select(entry);};list.insertBefore(row,more);
        }
        next=result.nextOffset;more.hidden=next===null;
      }catch(error){if(current())status.textContent=t(error.message);}
      finally{busy=false;controls();}
    }
    up.onclick=()=>{search.value='';navigate(parent);};folder.onclick=()=>select({path});more.onclick=()=>navigate(path,true);form.onsubmit=event=>{event.preventDefault();navigate(path);};
    pathForm.onsubmit=async event=>{
      event.preventDefault();if(busy||!current())return;busy=true;controls();
      try{
        const info=await workbench.request(workbench.url(session,'info',pathInput.value.trim(),'host'));
        if(!current())return;
        if(info.kind==='directory'){busy=false;search.value='';await navigate(info.path);}
        else if(await addReference(workbench,session,info,box)){box.close();workbench.notify(t('已加入草稿，尚未发送'));}
      }catch(error){if(current())status.textContent=t(error.message);}
      finally{busy=false;controls();}
    };
    box.addEventListener('close',()=>ticket++);box.showModal();navigate('');
  }
  function menu(workbench,session,entry){
    if(session!==workbench.current)return;
    const box=dialog(entry.name),url=workbench.url(session,'download',entry.path)+'&explicit=1'+(entry.kind==='directory'?'&archive=1':'');
    if(entry.downloadable!==false)download(box,url,entry.name+(entry.kind==='directory'?'.zip':''));
    const copy=node('button',t('复制绝对路径'),'plain message-copy');copy.type='button';
    copy.onclick=()=>BridgeClipboard.copyWithFeedback(async()=>{
      const info=await workbench.request(workbench.url(session,'info',entry.path));
      if(session!==workbench.current||!box.open)throw Error(t('复制失败，请重试'));
      if(typeof info.absolutePath!=='string')throw Error(t('复制失败，请重试'));
      return info.absolutePath;
    },copy,workbench.notify);box.append(copy);
    if(workbench.composer&&!(entry.kind==='directory'&&session.capabilities?.referenceDelivery==='attachment')){
      const quote=node('button',t('引用到消息'),'plain');quote.type='button';quote.disabled=workbench.composer.disabled||workbench.composer.readOnly;
      quote.onclick=async()=>{
        quote.disabled=true;
        try{const info=await workbench.request(workbench.url(session,'info',entry.path));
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
    const box=dialog(anchor.textContent.trim()||t('文件')),status=node('p',t('正在读取文件…'),'muted');box.append(status);box.showModal();
    try{
      const url=new URL(anchor.href,location.href);url.searchParams.set('info','1');
      const info=await workbench.request(url.pathname+url.search);
      if(!box.open||session!==workbench.current)return box.close();
      status.textContent=info.name+(info.kind==='directory'?'':' · '+workbench.size(info.size));
      const locate=node('button',t('定位并打开所在文件夹'),'plain');locate.type='button';locate.disabled=!info.locatable||!info.path;
      locate.onclick=()=>{box.close();workbench.locate(session,info.path).catch(error=>workbench.notify(t(error.message)));};box.append(locate);
      const start=Number(anchor.dataset.sourceLine),end=Number(anchor.dataset.sourceEnd||anchor.dataset.sourceLine);
      if(info.kind!=='directory'&&info.locatable&&info.path&&Number.isInteger(start)&&start>=1&&start<=1000000&&Number.isInteger(end)&&end>=start&&end<=1000000){
        const source=node('button',t('查看代码位置'),'plain');source.type='button';source.onclick=()=>{box.close();workbench.openSourceLocation(session,info.path,start,end).catch(error=>workbench.notify(t(error.message)));};box.append(source);
      }
      if(info.kind!=='directory'){
        if(info.locatable&&info.path){const preview=node('button',t('预览文件'),'plain');preview.type='button';preview.onclick=()=>{box.close();workbench.preview(session,info).catch(error=>workbench.notify(t(error.message)));};box.append(preview);}
        if(info.downloadable===false)box.append(node('p',t('此文件暂不可下载。'),'muted'));
        else if(info.size<=info.clickDownloadMiB*1024*1024)download(box,anchor.href,info.name);
        else box.append(node('p',t('文件超过点击下载阈值，请在文件标签页中定位后长按下载。'),'muted'));
      }
      if(locate.disabled)box.append(node('p',t('此文件位于聊天项目之外，无法在当前文件标签页中定位。'),'muted'));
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
    const field=node('fieldset',undefined,'appearance-section'),legend=node('legend',t('文件传输')),label=node('label'),input=node('input'),save=node('button',t('保存文件大小阈值'),'plain'),message=node('p','','muted');
    legend.dataset.i18n='文件传输';input.type='number';input.min='1';input.max='1048576';input.step='1';input.required=true;save.type='button';save.dataset.i18n='保存文件大小阈值';
    const caption=node('span',t('上传与点击下载阈值（MiB）'));caption.dataset.i18n='上传与点击下载阈值（MiB）';label.append(caption,input);
    const hintText='目录上传和普通点击下载使用此阈值；文件标签页中长按或右键下载不限此大小。聊天附件限制保持独立。';
    const hint=node('p',t(hintText),'muted');hint.dataset.i18n=hintText;field.append(legend,label,hint,save,message);container.append(field);
    let dirty=false,loading=false;input.oninput=e=>{e.stopPropagation();dirty=true;};input.onchange=e=>e.stopPropagation();
    const read=async()=>{if(dirty||loading||document.hidden||container.hidden||('open' in container&&!container.open)||!ready())return;loading=true;try{const value=await request();if(!dirty){input.value=value.clickDownloadMiB;message.textContent='';}}catch(e){message.textContent=t(e.message);}finally{loading=false;}};
    save.onclick=async()=>{if(!input.reportValidity())return;save.disabled=true;const value=Number(input.value);try{await request({clickDownloadMiB:value});if(Number(input.value)===value)dirty=false;message.textContent=t('已保存，立即生效');}catch(e){message.textContent=t(e.message);}finally{save.disabled=false;}};
    // Fetch on reveal/focus, not on a timer. Transfers read the latest server policy.
    new MutationObserver(()=>{if(!container.hidden&&(!('open' in container)||container.open))read();}).observe(container,{attributes:true,attributeFilter:['hidden','open']});
    window.addEventListener('focus',read);document.addEventListener('bridge-authenticated',read);return field;
  }
  return {register:(chat,workbench)=>workbenches.set(chat,workbench),bindRow,menu,mountSettings,attach,pickReference};
})();
