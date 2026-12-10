'use strict';

function primaryUrl(urls=[]){
  const usable=urls.filter(url=>{
    try{const parsed=new URL(url);return ['http:','https:'].includes(parsed.protocol)&&!parsed.username&&!parsed.password;}
    catch{return false;}
  });
  return usable.find(url=>url.startsWith('https:'))||usable.find(url=>!['127.0.0.1','localhost','[::1]'].includes(new URL(url).hostname))||usable[0];
}

function createTray({Tray,Menu,icon,show,worker,open,copy,quit,onError,fileAccess,t=text=>text}){
  const tray=new Tray(icon);
  let snapshot,busy=false,disposed=false,rendered;
  async function action(callback){
    if(busy||disposed)return;
    busy=true;render();
    try{await callback();}
    catch(error){onError(error);}
    finally{busy=false;render();}
  }
  async function useCurrentUrl(callback){
    observe(await worker('snapshot'));
    if(!snapshot?.url)throw Error('地址不可用');
    await callback(snapshot.url);
  }
  function render(){
    if(disposed)return;
    const running=Boolean(snapshot?.running),url=snapshot?.url;
    const status=!snapshot?'正在读取状态':running?'网关运行中':snapshot.portOccupied?'端口已占用':'网关未启动';
    const signature=JSON.stringify([running,url,status,busy]);
    if(signature===rendered)return;
    rendered=signature;
    tray.setToolTip(t('Codex 手机网关')+' · '+t(status));
    tray.setContextMenu(Menu.buildFromTemplate([
      {label:'打开控制面板',click:show},
      {label:status,enabled:false},
      ...(fileAccess?[{label:'文件访问权限…',click:fileAccess}]:[]),
      {type:'separator'},
      {label:'打开手机访问地址',enabled:Boolean(url)&&!busy,click:()=>action(()=>useCurrentUrl(open))},
      {label:'复制手机访问地址',enabled:Boolean(url)&&!busy,click:()=>action(()=>useCurrentUrl(copy))},
      {type:'separator'},
      {label:'停止网关并退出',enabled:running&&!busy,click:()=>action(async()=>{await worker('stop');quit();})},
      {label:'退出控制面板（保留网关）',enabled:!busy,click:quit},
    ].map(item=>item.label?{...item,label:t(item.label)}:item)));
  }
  function observe(value){
    if(disposed)return;
    snapshot=value&&{running:value.runtime.running,portOccupied:value.runtime.portOccupied,
      url:value.runtime.running?primaryUrl(value.urls):null};
    render();
  }
  tray.on('double-click',show);
  render();
  return {observe,setIcon(icon){if(!disposed)tray.setImage(icon);},relabel(){rendered=undefined;render();},dispose(){disposed=true;tray.destroy();}};
}

module.exports={createTray,primaryUrl};
