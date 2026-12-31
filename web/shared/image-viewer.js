'use strict';
(() => {
  const t = text => typeof BridgeI18n === 'undefined' ? text : BridgeI18n.t(text);
  const registered = new WeakMap(), registeredSources = new WeakSet(), pointers = new Map();
  let dialog, title, content, status, close, zoomIn, zoomOut, fit, percentage, opener, image, observer, reuse, save;
  let composer, reuseValue, reuseScope, releaseOffline, navigation, previous, next, position;
  let thumbnails, gallery, tapTimer;
  let zoom = 1, x = 0, y = 0, width = 0, height = 0, frame = 0, gesture, lastTap;
  const clamp = (value, min, max) => Math.max(min, Math.min(max, value));
  const ready = () => dialog?.open && image?.naturalWidth > 0 && !image.hidden && width > 0;
  function paint() {
    frame = 0;
    if (!ready()) return;
    const limitX = Math.max(0, (width * zoom - content.clientWidth + 24) / 2);
    const limitY = Math.max(0, (height * zoom - content.clientHeight + 24) / 2);
    x = clamp(x, -limitX, limitX); y = clamp(y, -limitY, limitY);
    image.style.width = width + 'px'; image.style.height = height + 'px';
    image.style.transform = `translate(-50%, -50%) translate(${x}px, ${y}px) scale(${zoom})`;
    percentage.textContent = Math.round(zoom * 100) + '%';
    zoomOut.disabled = zoom <= 1; zoomIn.disabled = zoom >= 8; fit.disabled = zoom === 1;
    content.classList.toggle('is-zoomed', zoom > 1);
  }
  function schedule() { if (!frame) frame = requestAnimationFrame(paint); }
  function clearPointers() {
    if (tapTimer) clearTimeout(tapTimer);
    const captured = [...pointers.keys()]; pointers.clear(); gesture = null; lastTap = null;
    for (const id of captured) if (content.hasPointerCapture(id)) content.releasePointerCapture(id);
    content.classList.remove('is-dragging');
  }
  function cleanup() {
    if (frame) cancelAnimationFrame(frame); frame = 0;
    observer?.disconnect(); clearPointers();
    if (image) { window.BridgeCloudImageSource?.release(image); image.onload = null; image.onerror = null; }
    releaseOffline?.(); releaseOffline=null;
    image = null; reuseValue = null; reuseScope = null; zoom = 1; x = y = width = height = 0;
  }
  function measure() {
    if (!dialog.open || !image?.naturalWidth || image.hidden) return;
    const ratio = Math.min(1, Math.max(1, content.clientWidth - 24) / image.naturalWidth, Math.max(1, content.clientHeight - 24) / image.naturalHeight);
    const nextWidth = image.naturalWidth * ratio, nextHeight = image.naturalHeight * ratio;
    if (width) { x *= nextWidth / width; y *= nextHeight / height; }
    width = nextWidth; height = nextHeight; clearPointers(); schedule();
  }
  function point(event) {
    const bounds = content.getBoundingClientRect();
    return {x:event.clientX - bounds.left - bounds.width / 2, y:event.clientY - bounds.top - bounds.height / 2};
  }
  function changeZoom(value, from = {x:0,y:0}, to = from) {
    if (!ready()) return;
    const next = clamp(value, 1, 8), ratio = next / zoom;
    x = to.x - (from.x - x) * ratio; y = to.y - (from.y - y) * ratio; zoom = next;
    // Clamp immediately so the next pointer event starts from the visible position.
    if (frame) cancelAnimationFrame(frame); paint();
  }
  function reset() { clearPointers(); zoom = 1; x = y = 0; schedule(); }
  function baseline() {
    const values = [...pointers.values()];
    if (values.length === 2) {
      gesture = {mid:{x:(values[0].x + values[1].x) / 2, y:(values[0].y + values[1].y) / 2}, distance:Math.hypot(values[1].x - values[0].x, values[1].y - values[0].y)};
    } else gesture = values[0] ? {point:{x:values[0].x,y:values[0].y}} : null;
    content.classList.toggle('is-dragging', !!values.length && zoom > 1);
  }
  function pointerDown(event) {
    if (!ready() || event.button !== 0 || pointers.size >= 2) return;
    clearTimeout(tapTimer);
    event.preventDefault();
    const p = point(event); pointers.set(event.pointerId, {...p,start:p,time:performance.now(),moved:false,type:event.pointerType,swipe:zoom===1});
    content.setPointerCapture(event.pointerId);
    if (pointers.size > 1) { lastTap = null; for (const p of pointers.values()) { p.moved = true; p.swipe = false; } }
    baseline();
  }
  function pointerMove(event) {
    const prior = pointers.get(event.pointerId); if (!prior || !ready()) return;
    event.preventDefault(); const p = point(event);
    pointers.set(event.pointerId, {...prior,...p,moved:prior.moved || Math.hypot(p.x - prior.start.x, p.y - prior.start.y) > 8});
    const before = gesture; baseline();
    if (pointers.size === 2 && before?.distance > 0) changeZoom(zoom * gesture.distance / before.distance, before.mid, gesture.mid);
    else if (pointers.size === 1 && before?.point && zoom > 1) { x += p.x - before.point.x; y += p.y - before.point.y; schedule(); }
  }
  function pointerEnd(event) {
    const prior = pointers.get(event.pointerId); if (!prior) return;
    const tap = event.type === 'pointerup' && pointers.size === 1 && !prior.moved && performance.now() - prior.time < 350;
    pointers.delete(event.pointerId);
    if (content.hasPointerCapture(event.pointerId)) content.releasePointerCapture(event.pointerId);
    baseline();
    if (event.type==='pointerup' && prior.swipe && zoom===1 && !pointers.size && !navigation.hidden) {
      const dx=prior.x-prior.start.x,dy=prior.y-prior.start.y;
      if (Math.abs(dx)>Math.max(48,Math.abs(dy)*1.5)) return move(dx<0?1:-1);
    }
    if (tap) {
      if (prior.type === 'touch' && lastTap?.type === 'touch' && performance.now() - lastTap.time < 350 && Math.hypot(prior.x - lastTap.x, prior.y - lastTap.y) < 24) {
        changeZoom(zoom === 1 ? 2 : 1, prior); lastTap = null;
      } else {
        lastTap = {...prior,time:performance.now()};
        tapTimer = setTimeout(() => dialog.classList.toggle('is-immersive'), 350);
      }
    } else lastTap = null;
  }
  function move(step) {
    const group=opener?.__gallery;
    if (!group || !dialog.open || !opener.isConnected) return;
    const target=group[group.indexOf(opener)+step];
    if (!target?.isConnected) return;
    if (target.localName==='button' && window.OfflineChatReader?.enabled) {
      target.click();return;
    }
    const value=source(target);
    if (value && !window.OfflineChatReader?.enabled) openImage(target,value);
  }
  // Draw from decoded pixels only. Hidden originals stay unloaded until opened.
  function paintThumbnail(button, source) {
    if (!source?.naturalWidth || button.firstElementChild) return;
    const canvas=document.createElement('canvas');
    canvas.width=canvas.height=80;
    const size=Math.min(source.naturalWidth,source.naturalHeight);
    const context=canvas.getContext('2d');
    if(!context)return;
    context.drawImage(source,(source.naturalWidth-size)/2,(source.naturalHeight-size)/2,size,size,0,0,80,80);
    button.replaceChildren(canvas);
  }
  function selectThumbnail(group,index) {
    if (group!==gallery) {
      gallery=group;
      // A new gallery cannot inherit canvases from the previous chat.
      thumbnails.replaceChildren();
      group.forEach((target,i)=>{
        const item=document.createElement('button');
        item.type='button';item.textContent=String(i+1);
        item.setAttribute('aria-label',t('查看图片')+' '+(i+1));
        item.onclick=()=>{if(opener!==target)move(i-group.indexOf(opener));};
        paintThumbnail(item,target.__previewImage);
        thumbnails.append(item);
      });
    }
    const active=thumbnails.children[index];
    thumbnails.querySelector('[aria-pressed=true]')?.setAttribute('aria-pressed','false');
    active.setAttribute('aria-pressed','true');
    thumbnails.scrollLeft=active.offsetLeft+(active.offsetWidth-thumbnails.clientWidth)/2;
  }
  function create() {
    dialog = document.createElement('dialog'); dialog.id = 'image-preview-dialog'; dialog.className = 'image-preview';dialog.dataset.mobileImmersive='true';
    dialog.setAttribute('aria-labelledby', 'image-preview-title');
    const toolbar = document.createElement('div'); toolbar.className = 'image-preview-toolbar';
    const button = (id, text, action) => { const node = document.createElement('button'); node.id = 'image-preview-' + id; node.type = 'button'; node.textContent = text; node.onclick = action; return node; };
    close = button('close', '', () => dialog.close()); close.autofocus = true;
    title = document.createElement('span'); title.id = 'image-preview-title';
    reuse = button('reuse', '', async () => {
      const value=reuseValue, scope=reuseScope;
      if(!value||!canReuse(value,scope))return;
      reuse.disabled=true;
      try{if(await composer.add(value,scope)!==false&&dialog.open&&reuseValue===value&&canReuse(value,scope))dialog.close();}
      catch(error){if(dialog.open&&reuseValue===value)status.textContent=error.message||t('附件上传失败，请重试');}
      finally{if(dialog.open&&reuseValue===value)reuse.disabled=false;}
    });
    save=document.createElement('a');save.id='image-preview-save';save.onclick=()=>dialog.close();
    save.innerHTML='<svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/></svg>';
    const caption=document.createElement('div');caption.className='image-preview-caption';
    position=document.createElement('output');position.id='image-preview-position';
    caption.append(title,position);
    reuse.hidden=true;toolbar.append(close,caption,reuse);
    content = document.createElement('div'); content.className = 'image-preview-content';
    const controls = document.createElement('div'); controls.className = 'image-preview-controls';
    zoomOut = button('zoom-out', '−', () => changeZoom(zoom / 1.25)); zoomIn = button('zoom-in', '+', () => changeZoom(zoom * 1.25)); fit = button('fit', '', reset);
    percentage = button('scale','100%',reset);
    controls.append(zoomOut, percentage, zoomIn, fit, save);
    status = document.createElement('p'); status.id = 'image-preview-status'; status.setAttribute('role', 'status');
    navigation=document.createElement('div');navigation.className='image-preview-navigation';
    previous=button('previous','‹',()=>move(-1));next=button('next','›',()=>move(1));
    thumbnails=document.createElement('div');thumbnails.className='image-preview-thumbs';
    navigation.append(previous,thumbnails,next);
    dialog.append(toolbar, content, navigation, controls, status); document.body.append(dialog);
    dialog.addEventListener('keydown',event=>{
      if(event.key==='Tab')dialog.classList.remove('is-immersive');
      if(navigation.hidden||event.altKey||event.ctrlKey||event.metaKey||!['ArrowLeft','ArrowRight'].includes(event.key))return;
      event.preventDefault();move(event.key==='ArrowLeft'?-1:1);
    });
    observer = new ResizeObserver(measure);
    content.addEventListener('pointerdown', pointerDown); content.addEventListener('pointermove', pointerMove);
    for (const type of ['pointerup','pointercancel','lostpointercapture']) content.addEventListener(type, pointerEnd);
    content.addEventListener('wheel', event => {
      if (!ready()) return;
      event.preventDefault(); clearPointers();
      const pixels = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? content.clientHeight : 1);
      changeZoom(zoom * Math.exp(-clamp(pixels, -1000, 1000) * .002), point(event));
    }, {passive:false});
    content.addEventListener('dblclick', event => {
      // Touch double-taps are handled above; ignore a compatibility mouse event.
      if (event.sourceCapabilities?.firesTouchEvents || !ready()) return;
      event.preventDefault(); clearPointers(); changeZoom(zoom === 1 ? 2 : 1, point(event));
    });
    dialog.addEventListener('close', () => {
      // A queued close event can arrive after another image has opened.
      if (dialog.open) return;
      cleanup(); content.replaceChildren(); status.textContent = '';
      gallery=null;thumbnails.replaceChildren();dialog.classList.remove('is-immersive');
      if (opener?.isConnected) (opener.hidden&&opener.__gallery?opener.__gallery[2]:opener).focus({preventScroll:true}); opener = null;
    });
  }
  function source(target) {
    const saved = registered.get(target); if (saved) return saved;
    if (!target.dataset.imagePreview) return null;
    let url; try { url = new URL(target.dataset.imagePreview, location.href); } catch { return null; }
    // Only renderer-identified images from the current gateway; no arbitrary URLs.
    const pathname = window.BridgeRelayPath?.(url.pathname) ?? url.pathname;
    const codex = /^\/api\/sessions\/[0-9a-f-]{36}\/(?:uploads\/[0-9a-f-]{36}\/preview|desktop-images\/[a-f0-9]{64}|files\/[a-f0-9]{64})$/.test(pathname);
    const desktop = /^\/api\/desktop-sessions\/(?:claude|deepseek|zcode|antigravity)\/(?:uploads\/[0-9a-f-]{36}\/preview|images\/[0-9a-f]{64})$/.test(pathname) && !!url.searchParams.get('sessionId');
    return url.origin === location.origin && (codex || desktop) ? {url:url.href,name:target.dataset.imageName} : null;
  }
  function canReuse(value, scope) {
    return !!composer&&scope!=null&&scope===composer.scope()&&(value.composerScope===undefined||value.composerScope===scope)&&composer.canReuse(value);
  }
  function open(target, event) {
    const value = source(target); if (!value) return;
    event.preventDefault(); openImage(target,value);
  }
  function openImage(target,value) {
    if (!dialog) create(); cleanup(); opener = target;
    const group=target.__gallery,index=group?.indexOf(target);
    position.hidden=navigation.hidden=!group||group.length<2;
    if(!navigation.hidden){
      previous.setAttribute('aria-label',t('上一张'));next.setAttribute('aria-label',t('下一张'));
      position.textContent=(index+1)+' / '+group.length;
      previous.disabled=index===0;next.disabled=index===group.length-1;
    }
    releaseOffline=value.release;
    reuseScope=composer?.scope();reuseValue=canReuse(value,reuseScope)?value:null;
    reuse.textContent=t('引用');reuse.hidden=!reuseValue;reuse.disabled=false;
    const download=new URL(value.downloadUrl||value.url,location.href);
    if(!value.downloadUrl){download.searchParams.set('download','1');download.searchParams.set('variant','original');}
    save.setAttribute('aria-label',t('保存到本地'));save.title=t('保存到本地');save.hidden=!BridgeDownload.eligible(download.href,location.href);
    if(!save.hidden){save.href=download.href;save.download=value.name||t('图片附件');}else save.removeAttribute('href');
    close.textContent = '×'; close.setAttribute('aria-label', t('关闭图片预览'));
    zoomIn.setAttribute('aria-label', t('放大图片')); zoomOut.setAttribute('aria-label', t('缩小图片')); fit.setAttribute('aria-label',t('适应屏幕'));fit.title=t('适应屏幕');
    percentage.setAttribute('aria-label', t('重置缩放')); percentage.textContent = '100%'; zoomIn.disabled = zoomOut.disabled = fit.disabled = true;
    title.textContent = value.name || target.querySelector('img')?.alt || target.alt || t('图片附件');
    status.textContent = t('正在加载图片…'); content.classList.remove('is-zoomed');
    const current = image = document.createElement('img'); current.alt = title.textContent; current.draggable = false;
    current.onload = () => {
      if (image !== current || !current.isConnected || !dialog.open) return;
      status.textContent = ''; measure();
      if(!navigation.hidden)paintThumbnail(thumbnails.children[index],current);
      if(!target.isConnected||source(target)?.url!==value.url)return;
      if(target.__previewLoaded)target.__previewLoaded(current);
      else if(target.localName==='img'&&!target.naturalWidth&&!registered.has(target)&&!window.OfflineChatReader?.enabled){
        if(window.BridgeCloudImageSource)window.BridgeCloudImageSource(target,value.url,current);
        else target.src=value.url;
      }
    };
    current.onerror = () => { if (image === current && current.isConnected) { current.hidden = true; dialog.classList.remove('is-immersive'); status.textContent = t('图片加载失败，请关闭后重试。'); } };
    content.replaceChildren(current);
    if (!dialog.open){dialog.classList.remove('is-immersive');dialog.showModal();}
    if(!navigation.hidden)selectThumbnail(group,index);
    observer.observe(content);
    if(window.BridgeCloudImageSource&&!window.OfflineChatReader?.enabled)window.BridgeCloudImageSource(current,value.url,target.__previewImage||target);else current.src = value.url;
  }
  window.BridgeImageViewer = {
    configureComposer(value) { composer=value; },
    openOffline(target,{url,name,release}) {
      if(!window.OfflineChatReader?.enabled || !/^(?:blob:|data:image\/(?:png|jpeg|gif|webp);base64,)/.test(url))return false;
      openImage(target,{url,name,release});return true;
    },
    isRegisteredSource(value) { return registeredSources.has(value); },
    composerScope(context) { return composer?.canReuse({context}) ? composer.scope() : null; },
    registerWorkspaceImage(target, result, context, composerScope=null, downloadUrl=null) {
      if (target.localName !== 'img' || result.kind !== 'image' || !/^image\/(?:png|jpeg|gif|webp)$/.test(result.mime) || !/^[A-Za-z0-9+/]+={0,2}$/.test(result.data)) return false;
      const url = 'data:' + result.mime + ';base64,' + result.data; if (target.src !== url) return false;
      // This explicit renderer call is the trust boundary. A copied DOM attribute
      // cannot opt arbitrary data/blob/remote URLs into the delegated viewer.
      const value={url,name:result.name,context,composerScope,mime:result.mime,size:result.size,downloadUrl};registeredSources.add(value);
      registered.set(target, value); target.classList.add('image-preview-source'); target.tabIndex = 0; target.setAttribute('role', 'button');
      target.setAttribute('aria-label', t('查看图片') + ' ' + (result.name || target.alt)); return true;
    }
  };
  document.addEventListener('click', event => {
    const target = event.target.closest('[data-image-preview],.image-preview-source');
    if (target && !event.defaultPrevented && event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) open(target, event);
  });
  document.addEventListener('keydown', event => {
    if (event.target.matches('img[data-image-preview],img.image-preview-source') && ['Enter', ' '].includes(event.key)) open(event.target, event);
  });
})();
