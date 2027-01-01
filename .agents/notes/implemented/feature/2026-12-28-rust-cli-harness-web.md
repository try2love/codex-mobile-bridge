# Agent Note: Linux 控制台授权手机打开 Harness 官方 Web

Status: implemented

## Problem

原版工作台沿用 `/harness/` 打开官方 Web。旧网关替浏览器管理本机子进程和登录。Tauri 窗口只拥有桌面操作，Linux 服务在控制台分离后仍会运行，手机访问必须有独立的本机授权和回收机制。

## Decision

在 Linux CLI 控制台核对程序、工作目录和独立资料后显式启动，控制权绑定网关和本次进程。已登录且地址获准的设备经原版入口打开。官方 Cookie 留在网关内。每条连接核对回环对端，写入及实时连接强制同源。退出登录、撤销设备、停止进程或停服时切断连接。普通工作台写入继续校验 CSRF。

官方 DSH 0.4.0-rc.2 的插件加载器在模块初始化时调用 `new Function`，页面同时设置挂载根地址。只在已认证的官方入口文档为加载器允许动态表达式。脚本和连接限定在已核验的网关地址和挂载路径，内联脚本按正文摘要授权，保留上游给出的其他限制。工作台继续使用独立策略。

## 当场审计

[Windows 官方 Web](../../implemented/feature/2026-12-28-tauri-harness-web.md)与[桌面宿主](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)限定桌面本机能力。[设备管理](../../implemented/feature/2026-12-25-rust-cli-device-access.md)提供控制台操作与登录撤销。[插件](../../implemented/feature/2026-10-28-dsh-generic-plugin-binding.md)只管理已绑定档案。[残留审计](../../implemented/process/2026-12-19-python-runtime-residual-audit.md)和[迁移方案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)保留整体范围。其余停止态配置及账号编辑独立，活跃提案与否决记录中没有同目标决定。

## Alternatives considered

直接把官方地址交给手机可省去流转请求，但手机无法访问主机回环，另开端口还会绕过设备撤销。允许网页启动能减少控制台操作，却会把选择本机程序和项目的权限交给远端登录。

## Testing

Debian x64 隔离网络仅有回环和虚拟网卡。当前源码的 `bridge-cli`、Node.js 24.24.0 和 DSH 0.4.0-rc.2 执行 `node scripts/smoke-rust-web.cjs --harness-web`；工作树及临时资料使用 Linux 文件系统，Node 模块和浏览器单独提供。Chromium 和 WebKit 在 390 像素宽度通过原版按钮进入，取回会话列表和默认工作区，收到真实 `remote.mux` 帧，退出登录后连接关闭。WebKit 另经未登录深链重新进入，控制台停止后实时连接关闭，已登录访问得到 503，最后确认停服。覆盖取消启动、拒绝网页启动、跨站写入、伪造启动参数和工作台缺失 CSRF。真实插件继续验证当前投影、权限、模型、Skill、任务、改名、新建及重复请求。日志为 `.tmp/harness-rc2/linux-official-web-linuxfs.log`。该轮验证开发二进制；同路径发行包入口仍为 `--packaged --harness-web`。`cargo test -p bridge-gateway harness::` 的四项测试覆盖请求边界、响应头、策略和握手。

## Consequences

获准的设备可从原工作台访问官方应用。该应用有项目操作能力，启动授权持续到本次进程结束，每个浏览器连接仍受网关登录约束。加载器使用动态表达式，升级官方前端后须重验脚本策略、路由和握手。物理手机与跨主机网络仍待验收。
