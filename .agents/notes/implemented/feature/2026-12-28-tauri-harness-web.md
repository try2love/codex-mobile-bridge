# Agent Note: Windows 原版 Harness 面板管理本机官方 Web

Status: implemented

## Problem

原版 Harness 面板要打开同一用户显式启动的官方 Web。旧版通过 Python 网关启动官方 Web 并代理登录，桌面现在仅提供本机命令。用户自行启动的客户端、插件绑定和独立资料可能同时存在，程序名称和端口都无法证明归属。

## Decision

Windows 面板复用检测、保存、启动、打开和停止。按用户确认的程序、项目与数据目录启动本机官方 Web。固定回环地址并交由子进程选择端口。仅允许打开该次启动的本机地址。窗口独立于主控制台，禁止其他导航和弹窗。主窗口只接收配置、状态和本次实例编号。用操作系统持有的进程对象约束停止和退出回收，阻止重复启动、跨实例控制及配置漂移。

## 身份与退出

控制台只为已保存的 dsh.exe 或官方 npm 入口签发五分钟的单次确认票据。npm 入口还要核对包声明及 Node 映像，按实际脚本识别其他进程。原生对话框显示程序、运行时和两个目录。确认后再次读取档案与目录身份，排除插件绑定、其他默认资料和独立登记。程序先挂起，加入专用 Windows 作业对象后再运行。进程句柄与作业句柄只属于本次控制台。

官方子进程使用 web 配置、回环地址和系统分配的端口。宿主从有界输出识别唯一的一组端口和启动令牌，核对 IPv4 监听者和 IPv6 端口冲突，直连该进程交换 HttpOnly Cookie，拒绝代理和后续跳转。独立的临时 WebView2 窗口获得该 Cookie，打开不带令牌的根地址。控制台权限只属于主窗口。关闭子窗口可以再次打开。点击停止需确认已检查任务，控制台整体退出时一并回收进程组。窗口销毁后 WebView2 会延迟释放文件，宿主在回收子进程后限时重试清理该次临时目录。

## 当场审计

[停止态配置](2026-12-21-rust-tauri-harness-stop-state-config.md)保留保存与导入约束，Windows 的启动、停止和打开由本篇接续。[本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)限定桌面生命周期和网关边界。[账号](2026-12-25-rust-tauri-harness-native-api.md)、[插件](2026-10-28-dsh-generic-plugin-binding.md)和[独立配置](2026-12-23-rust-independent-client-profiles.md)各有自己的授权来源。旧移动代理和 Linux 网关另行验收。提案及否决记录中没有可完整取代的决定。总体验收见[运行链迁移](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

## Alternatives considered

沿用旧网关便于共享手机登录，却让桌面重新持有服务端口。交给系统浏览器可以复用默认浏览环境，但启动地址会经过进程参数和浏览历史，难以随子进程结束一并收回。根据端口发现现成实例可以减少启动等待，却无法区分用户自己的任务和本次操作。

## Testing

Windows x64 在隔离工作目录和空白资料上运行 `cargo test -p bridge-desktop harness::web -- --include-ignored --test-threads=1`。本机 npm 版 DSH 0.4.0-rc.2 和 Node.js 24.24.0 在两次启动中分别验证匿名访问 401、WebView2 登录后实际渲染、重复打开、跨控制台拒绝、确认停止、临时浏览数据删除及控制台关闭后的端口释放。当前日志为 `.tmp/harness-rc2/windows-official-web.log`。测试直接从确认后的启动分支执行，原版按钮、取消确认及草稿保护另见 `tests/harness-ui.test.cjs`。首次冷启动曾超出 60 秒，Windows 作业回收生效。冷启动等待上限现为 120 秒。

## Consequences

用户可以在原版客户端列表中打开本机官方 Web。每个运行实例需要独立的进程和临时浏览数据。外部实例只有状态，必须从原应用操作。停止会结束本次启动的任务。[手机端官方 Web](2026-12-28-rust-cli-harness-web.md)由 Linux CLI 启动。独立 dsh.exe、macOS 和 Linux 桌面生命周期仍需分别验收。
