'use strict';
(() => {
  const paths={
    preview:'M2 12s3.8-7 10-7 10 7 10 7-3.8 7-10 7S2 12 2 12zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0z',
    source:'m8 6-6 6 6 6m8-12 6 6-6 6M14 4l-4 16',
    fullscreen:'M3 9V4h5m8 0h5v5M3 15v5h5m8 0h5v-5',
    exitFullscreen:'M8 4v5H3m18 0h-5V4M3 15h5v5m8 0v-5h5',
    speak:'M3 9h4l5-4v14l-5-4H3zM16 9a4.3 4.3 0 0 1 0 6m3-9a8.5 8.5 0 0 1 0 12',
    readPlay:'M7 4l12 8-12 8z',
    audioWave:'M2 10v4m3-8v12m3-9v6m4-13v20m4-17v14m3-12v10m3-7v4',
    audioStop:'M6 6h12v12H6z',
    globe:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M3 12h18M12 3c-5 4-5 14 0 18 5-4 5-14 0-18Z',
    readPause:'M7 5v14M17 5v14',
    copy:'M8 8h12v12H8zM16 5V3H3v13h2',
    edit:'m4 16 12-12 4 4-12 12H4zm10-10 4 4',
    fork:'M3 17h18m-4-4 4 4-4 4M7 17 19 5m-6 0h6v6',
    revert:'M5 20h10a6 6 0 0 0 0-12H3m5-5-5 5 5 5',
    quote:'M4 5h6v8H4zM10 13c0 4-2 6-5 6M14 5h6v8h-6zM20 13c0 4-2 6-5 6',
    time:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M12 7v5l3 2',
    workspace:'M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM3 10h18M10 10v10',
    download:'M12 3v12m-5-5 5 5 5-5M4 15v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4',
    upload:'M12 15V3m-5 5 5-5 5 5M4 15v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4',
    computer:'M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2ZM12 17v4m-4 0h8',
    search:'M17.5 10.5a7 7 0 1 1-14 0 7 7 0 0 1 14 0Zm-2 5 5.5 5.5',
    more:'M5 12h.01m6.99 0h.01m6.99 0h.01',
    refresh:'M20 10a8 8 0 1 0-.6 5M20 4v6h-6',
    chevronRight:'m9 5 7 7-7 7',
    addCircle:'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM7.5 12h9M12 7.5v9',
    image:'M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM3 17l5-5 4 4 4-5 5 6M15 8a1 1 0 1 0 2 0 1 1 0 0 0-2 0',
    document:'M6 3h8l5 5v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v6h5M9 13h6m-6 4h4',
    files:'M3 7V5a1 1 0 0 1 1-1h5l2 3h9a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z',
    terminal:'M4 5h16v14H4zM7 9l3 3-3 3m6 0h4',
    git:'M7 6v12M7 12h6a4 4 0 0 0 4-4V6M5 4a2 2 0 1 0 4 0 2 2 0 1 0-4 0M5 20a2 2 0 1 0 4 0 2 2 0 1 0-4 0M15 4a2 2 0 1 0 4 0 2 2 0 1 0-4 0',
    sideChat:'M4 4h16v12H9l-5 4zM8 8h8M8 12h5',
    agents:'M12 3 21 12 12 21 3 12zM12 7l5 5-5 5-5-5z',
  };
  function create(name){
    const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');
    svg.setAttribute('viewBox','0 0 24 24');svg.setAttribute('aria-hidden','true');svg.classList.add('bridge-ui-icon');svg.dataset.icon=name;
    const path=document.createElementNS(svg.namespaceURI,'path');path.setAttribute('d',paths[name]);svg.append(path);return svg;
  }
  if(typeof module!=='undefined')module.exports={paths};
  if(typeof document==='undefined')return;
  window.BridgeUIIcons={create,paths};
  for(const name of ['copy','edit','fork','quote','revert','speak','fullscreen','exitFullscreen','download','chevronRight','refresh','git','time','terminal','sideChat','agents']){
    const svg='<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="'+paths[name]+'" fill="none" stroke="black" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    document.documentElement.style.setProperty('--bridge-ui-'+name,'url("data:image/svg+xml,'+encodeURIComponent(svg)+'")');
  }
})();
