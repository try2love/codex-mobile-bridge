# Agent Note: Windows 原版客户端表单登记默认程序

Status: implemented

## Problem

原版“添加客户端”先请求 client-profiles/list，再用 default-application 保存用户选择的程序。只投影系统发现结果会漏掉 Antigravity 与自定义安装，也无法承接原版“程序与路径”和 Codex 设置页的扫描、保存操作。将默认程序标为独立档案还会隐藏默认客户端自己的设置页签。

## Decision

Windows 继续复用选择器、客户端列表和“程序与路径”对话框。桌面宿主分别登记 Codex、Claude Desktop、DeepSeek Harness、ZCode，以及 Antigravity 的 App、IDE、官方 agy。默认行使用 desktop 类型；独立档案保留自己的类型与目录。原版 Codex 设置页的扫描、保存复用相同的本机程序命令，不借用账号凭据接口。普通清单只投影是否安装及路径操作能力，完整路径仅在显式打开的本机程序表单返回。

程序选择只接受本机磁盘上的绝对路径，拒绝网络盘、设备路径、备用数据流及重解析路径。平台层核验桌面程序的产品元数据和应用包，agy 还要求发行元数据与文件摘要匹配。保存时在写锁内重新读取旧版启用状态、目标槽位和程序证据，并比较表单打开时的路径。原接入启用、账号切换未核对、原程序仍在运行、Claude Desktop 已接入或 ZCode 官方连接忙碌时，拒绝相应的替换。

Rust 数据放在 `client-applications.json`，旧登记只读。清空选择写入显式的自动识别状态，重开后不重新采用旧手动路径。Codex 的显式扫描只有找到可核验安装才清空原选择。账号保护和退出核验继续检查所有发现的映像；手动选择只限制允许控制的实例，不能从安全检查中排除其他副本。独立目录使用[另一种登记类型](2026-12-23-rust-independent-client-profiles.md)。

## Alternatives considered

直接写旧 desktop-sessions/settings.json 能复用旧版缓存，但这会让两个客户端并发覆盖启用状态和不同版本的发现结果。仅按文件名登记成本更低，同名文件却无法区分真实的 IDE 与 App，也无法验证官方 CLI 的元数据。

## Consequences

首次检查大型 CLI 的 SHA-512 有磁盘开销，扫描和登记在阻塞线程执行。摘要缓存按文件身份、大小、修改时间、变更时间和预期摘要复核。无法取得稳定文件标识时重新计算。产品元数据只用于展示，启动与连接仍需各自验证进程身份和授权。

## Verification

Windows 的 `bridge-platform` 安装夹具覆盖名称伪装、链接、版本目录、元数据损坏和同长替换。该平台 `bridge-desktop` 的客户端清单与 application_paths 测试覆盖七个程序槽位、未知字段、路径泄露、并发选择、旧版只读登记、自动识别重开、未找到安装、活动进程和待核对账号事务。活动进程夹具使用等待标准输入的系统 sort.exe，避免程序因参数错误提前退出造成竞态。原版 Codex 程序页和默认客户端页签另由 Chromium/WebKit 用例验证。夹具使用临时目录，真实第三方客户端登录和连接单独验收。

## 历史约束

[Windows 安装清单](../../implemented/architecture/2026-12-22-rust-tauri-windows-client-install-snapshot.md)负责平台扫描，[原版界面](../../implemented/simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)约束页面结构，[原有 Antigravity 发现](../../implemented/bug-fix/2026-11-10-client-inventory-and-agy-discovery.md)给出分来源登记和 CLI 身份规则。[独立实例](../../implemented/architecture/2026-11-05-independent-client-instances.md)区分默认程序与独立资料。WSL 手动登记及 Linux AppImage 检查属于其他安装环境。
