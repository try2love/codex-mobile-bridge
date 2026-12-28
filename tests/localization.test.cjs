const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const i18n=require('../web/shared/i18n.js');
test('all declared mobile HTML labels have English translations',()=>{
 const html=fs.readFileSync(__dirname+'/../web/index.html','utf8');
 for(const m of html.matchAll(/data-i18n(?:-[a-z-]+)?="([^"]+)"/g))assert.ok(Object.hasOwn(i18n.dictionary,m[1]),m[1]);
});
test('workbench literal translation keys are covered',()=>{
 for(const f of ['features/workspace/workbench','features/workspace/git-panel','features/workspace/side-chat','features/workspace/terminal-panel','features/workspace/floating-panel','features/workspace/agents-panel','features/chat/list-sync'])
  for(const m of fs.readFileSync(__dirname+'/../web/'+f+'.js','utf8').matchAll(/BridgeI18n.t\('([^']*[\u4e00-\u9fff][^']*)'\)/g)){
   const key=vm.runInNewContext(m[0].slice('BridgeI18n.t('.length,-1));
   assert.ok(Object.hasOwn(i18n.dictionary,key),f+': '+key);
  }
});
test('client readiness errors and live notices translate in both desktop and web',()=>{
 const desktop=require('../desktop/shared/i18n.js');
 for(const source of ['启动网关后检查连接状态','请在电脑端安装 Codex 并配置账号或 API','请在桌面配置账号或 API；旧版插件请重新安装','客户端连接不可用，请在电脑端检查']){
   i18n.setLanguage('en');assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/,source);
   assert.equal(desktop.translate("Error invoking remote method 'bridge:desktop-sessions': Error: "+source,'en'),i18n.t(source));
 }
 i18n.setLanguage('zh');
});
test('desktop module markup has translations, including dynamically inserted controls',()=>{
 for(const file of ['desktop/index.html','desktop/shell/layout.js','desktop/features/clients/settings.js'])
  for(const m of fs.readFileSync(__dirname+'/../'+file,'utf8').matchAll(/data-i18n(?:-[a-z-]+)?="([^"]+)"/g))assert.ok(Object.hasOwn(i18n.dictionary,m[1]),file+': '+m[1]);
});
test('added EN dictionary entries translate cleanly and duplicate 全部会话 key is removed',()=>{
 const source=fs.readFileSync(__dirname+'/../web/shared/i18n.js','utf8');
 assert.equal((source.match(/"全部会话"\s*:/g)||[]).length,1);
 i18n.setLanguage('en');
 try{
  for(const key of ['跳过此题','请先发送附件和 Skill，再单独设定目标','官方账号额度','可手动填写模型','手动输入模型','主聊天','官方登录','添加','复制失败，请重试','正在读取本机附件…','此附件未保存到本机，请联网查看。','默认关闭。开启后检测网络变化，更新所选网卡的 IP 入口，并恢复失效的临时 HTTPS 连接。开关即时保存，无需重启网关。','桌面客户端','会话已创建，标题结果待核对；请在原客户端检查','刷新模型确认账号后方可创建','插话','改为插话','改为排队','待发送队列（{count}）','管理队列','排队操作失败','排队操作无效','协作面板','内容较长，仅展示最新部分。','暂无可展示的任务详情。']){
   assert.ok(Object.hasOwn(i18n.dictionary,key),key);
   assert.doesNotMatch(i18n.t(key),/[\u4e00-\u9fff]/,key);
  }
 }finally{i18n.setLanguage('zh');}
});
