'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const i18n=require('../web/shared/i18n.js'),desktop=require('../desktop/shared/i18n.js');
test('English operation failures and dynamic channel feedback are translated',()=>{
 i18n.setLanguage('en');
 for(const source of ['请先保存连接配置。','账号不存在，请刷新列表','账号身份已变化','找不到桌面 App 的 Codex 运行时','保存的账号需要重新登录','PushPlus 测试失败，请检查服务地址、认证和网络','部分通道发送失败：ntfy, pushplus；请在手机确认其他通道是否收到。']){
  assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/);assert.doesNotMatch(i18n.t("Error invoking remote method 'bridge:accounts': Error: "+source),/[\u4e00-\u9fff]/);assert.doesNotMatch(desktop.translate("Error invoking remote method 'bridge:accounts': Error: "+source,'en'),/[\u4e00-\u9fff]/);
 }
 assert.equal(i18n.t('用户的中文聊天标题'),'用户的中文聊天标题');
 i18n.setLanguage('zh');assert.equal(i18n.t('账号身份已变化'),'账号身份已变化');
});
test('macOS quit receipts translate without dropping diagnostic codes',()=>{
 const messages=['客户端进程已变化，请重新检查后再关闭（quit: changed）','macOS 退出请求结果未知，请检查客户端状态；尚未强制结束进程（quit: timeout）','无法发送 macOS 退出请求，请检查系统运行环境（quit: unavailable）','macOS 退出请求失败，请检查客户端状态（quit: native-error; code: -1）','客户端未接受退出请求，请检查客户端提示；尚未强制结束进程（quit: rejected）','无法核验 macOS 退出请求结果，请检查客户端状态（quit: invalid-response）'];
 i18n.setLanguage('en');for(const source of messages){assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/);assert.match(i18n.t(source),/quit: /);assert.equal(desktop.translate(source,'en'),i18n.t(source));}i18n.setLanguage('zh');
});

test('background force quit choices, risks and progress translate for desktop and mobile',()=>{
 const messages=['正常退出电脑 App','后台强制结束','结束应用进程，可能丢失未保存内容或中断任务。锁屏时也可使用。','正在后台强制结束…','重试后台强制结束','后台强制结束请求无效','此系统不支持 Windows 客户端强制结束','桌面应用配置不可用，请重新扫描','客户端进程已变化或无法核对，已停止强制结束；请重新扫描后重试','所选应用与网关或其启动进程重叠，不能强制结束','未能结束全部客户端进程，请检查权限或在电脑端处理后重试','等待客户端强制结束超时，请重新扫描并检查电脑端状态'];
 i18n.setLanguage('en');for(const source of messages){assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/,source);assert.equal(desktop.translate(source,'en'),i18n.t(source));}i18n.setLanguage('zh');
});

test('macOS background connection recovery and explicit foreground initialization are translated accurately',()=>{
 const messages=['安装和登录请在电脑端完成。关闭接入可保留或退出电脑 App。macOS Claude 默认后台启动并尝试恢复已有连接；“初始化连接”经确认后使用电脑前台。Windows 优先尝试后台初始化。','选择需要接入的应用。macOS Claude 默认后台启动并尝试恢复已有连接；“初始化连接”经确认后使用电脑前台。Windows 优先尝试后台初始化。','Claude 未恢复已有连接；请点击“初始化连接”。初始化会使用电脑前台，请保持桌面可交互。','已选择，启动网关后在后台打开 Claude 并尝试恢复已有连接；需要初始化时会提示。'];
 i18n.setLanguage('en');for(const source of messages){assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/,source);assert.equal(desktop.translate(source,'en'),i18n.t(source));assert.match(i18n.t(source),/restore an existing connection/);}
 assert.match(i18n.t(messages[0]),/foreground only after confirmation/);assert.match(i18n.t(messages[0]),/Windows attempts background initialization first/);i18n.setLanguage('zh');
});


test('close choices and exit failures translate without implying that disabling ends tasks',()=>{
 const messages=["当前 Claude Desktop 不支持后台退出；请在电脑上从 Claude 菜单或系统托盘选择“退出”，也可以选择“仅停用手机接入”","Harness 接入需要更新才能正常退出；请先在电脑端退出 Harness，再重新连接","Harness 尚未退出，请在电脑端处理退出提示后重试；尚未强制结束进程","无法确认客户端所有任务均已结束；可选择“仅停用手机接入”保留电脑 App，或在电脑端退出后重试","客户端尚未连接，无法确认任务状态；可选择“仅停用手机接入”，或在电脑端退出 App 后重试","正在停用接入…"];
 i18n.setLanguage('en');for(const source of messages){assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/,source);assert.equal(desktop.translate(source,'en'),i18n.t(source));}
 assert.match(i18n.t('保留电脑 App 和现有任务。'),/tasks running/);i18n.setLanguage('zh');
});


test('native app quit prompts and results translate in both desktop and mobile',()=>{
 const messages=["通过 Claude 原生菜单退出，菜单可能短暂出现；如有任务或保存确认，请在电脑端处理。","安装和登录请在电脑端完成。关闭接入时可选择保留或退出电脑 App。Claude 退出会短暂打开原生菜单。Claude 首次连接需在电脑端手动初始化。","此退出操作仅用于 Claude 桌面端","Claude 进程已变化，请重新检查后再退出","请在电脑端处理 Claude 的任务或保存提示后重试","Claude 尚未退出，请在电脑端处理任务或保存提示后重试","已取消 Claude 退出","找不到 Claude 的原生退出菜单，请在电脑端检查菜单后重试","Claude 退出菜单不唯一，请在电脑端检查后重试","Claude 主进程已改变，退出请求已停止","焦点已离开 Claude，退出请求已停止，请重试","Claude 有待处理的原生对话框，请在电脑端确认或取消","Claude 已正常退出","Claude 正在等待电脑端退出确认，请自行确认或取消","已请求 Claude 正常退出，正在等待保存和退出完成","缺少 Claude 原生退出组件，请重新构建或安装网关 App","无法启动 Claude 原生退出组件，请检查网关安装","Claude 原生退出请求超时，请在电脑端检查退出状态","Claude 原生退出组件未返回有效状态，请在电脑端检查退出状态","此退出操作仅用于 Harness 桌面端","当前 Harness 未提供可验证的后台退出通道，请更新桌面端后重试","Harness 运行实例的数据目录无法核对，请重新扫描后重试","Harness 正常退出请求尚未完成，请稍后重试","Harness 拒绝了正常退出请求，请在电脑端检查后重试"];
 i18n.setLanguage('en');for(const source of messages){assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/,source);assert.equal(desktop.translate(source,'en'),i18n.t(source));}i18n.setLanguage('zh');
});

test('Antigravity native command, compact, and work mode errors translate cleanly',()=>{
 const messages=['所选 Skill 参数无效','Antigravity 工作模式无效','原会话正在等待交互确认，请先回应后再切换工作模式','Antigravity 暂不支持此目标状态操作，请在原对话继续交互','请输入目标内容','目标不能超过 4000 字','原会话正在等待交互确认，请先回应后再设定目标','请等待 Antigravity 原生会话空闲后再设定目标','当前 Antigravity 原生环境暂未提供 /goal 指令','当前 Antigravity 原生环境暂未提供 /plan 模式','当前 Antigravity 原生环境暂未提供 /teamwork 指令','原会话正在等待交互确认，请先回应后再压缩上下文','请等待 Antigravity 原生会话空闲后再压缩上下文','当前 Antigravity 原生环境暂未提供 /compact 指令','暂时无法读取 Antigravity 原生指令与 Skill 列表','原会话运行中，排队或插话暂不支持 /指令 与 Skill，请等待当前回复结束后直接发送'];
 i18n.setLanguage('en');
 for(const source of messages){assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/,source);}
 assert.equal(i18n.t('工作流'),'Workflow');
 assert.equal(i18n.t('当前 Antigravity 原生环境暂未提供 /teamwork 指令'),'The current Antigravity native environment does not provide the /teamwork command.');
 assert.equal(i18n.t('当前 Antigravity 原生环境暂未提供 /plan 模式'),'The current Antigravity native environment does not provide the /plan mode.');
 i18n.setLanguage('zh');
});

test('Codex target-bound normal quit and source-specific metadata failures translate on both surfaces',()=>{
 const messages=['无法读取 Codex 桌面主机登记，请检查桌面连接设置后重试','读取 Codex 本机会话索引失败，请检查本机历史目录后重试','读取 Codex 本机会话索引超时，请检查本机历史目录后重试','读取 SSH 主机“Fixture SSH”的会话索引失败，请检查该主机的 SSH 连接后重试','读取 SSH 主机“Fixture SSH”的会话索引超时，请检查该主机的 SSH 连接后重试','无法读取 SSH 主机“Fixture SSH”的连接设置，请检查该主机后重试','Codex 退出目标或配置已变化，请重新检查后再确认退出','Codex 退出确认已过期或已使用，请重新检查','Codex 正常退出确认无效，请重新检查','Codex 任务核验缺口已变化，请重新检查后再确认退出','上次 Codex 正常退出结果尚未确认，请先在电脑端检查；不会再次发送退出命令'];
 i18n.setLanguage('en');for(const source of messages){assert.doesNotMatch(i18n.t(source),/[\u4e00-\u9fff]/,source);assert.equal(desktop.translate(source,'en'),i18n.t(source));}i18n.setLanguage('zh');
});
