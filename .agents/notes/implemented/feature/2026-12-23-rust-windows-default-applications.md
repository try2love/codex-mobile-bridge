# Agent Note: Windows 原版客户端表单登记默认程序

Status: implemented

## Problem

原版“添加客户端”先请求 client-profiles/list，再用 default-application 保存用户选择的程序。Tauri 只投影已安装的四类程序，既无法打开表单，也会漏掉 Antigravity 与安装在自定义目录的程序。

## Decision

Windows 继续复用选择器和客户端列表。平台层核验 Antigravity 的 App、IDE、官方 agy 与 ZCode 安装信息。桌面宿主将本机程序路径记入独立 Rust 资料，按 App、IDE、CLI 区分 Antigravity，列表只投影一个默认入口。旧登记只读，已有 ZCode 或忙碌的官方连接阻止新增。扫描和登记都只改变安装清单。

程序选择只接受本机磁盘上的绝对路径。App 和 IDE 需要对应的产品元数据，agy 需要发行元数据与文件摘要匹配，ZCode 同时检查 PE 版本资源和应用包。保存时在写锁内重新读取旧版启用状态、目标槽位和程序证据，保留同一产品的其他来源。Rust 数据放在 `client-applications.json`，原表格接收安装与登记标志。独立目录使用[另一种登记类型](2026-12-23-rust-independent-client-profiles.md)。

## Alternatives considered

直接写旧 desktop-sessions/settings.json 能复用旧版缓存，但这会让两个客户端并发覆盖启用状态和不同版本的发现结果。仅按文件名登记成本更低，同名文件却无法区分真实的 IDE 与 App，也无法验证官方 CLI 的元数据。

## Consequences

首次检查大型 CLI 的 SHA-512 有磁盘开销，扫描和登记在阻塞线程执行。摘要缓存按文件身份、大小、修改时间、变更时间和预期摘要复核。无法取得稳定文件标识时重新计算。产品元数据只用于展示，启动与连接仍需各自验证进程身份和授权。

## Verification

Windows 的 `bridge-platform` 安装夹具覆盖名称伪装、链接、版本目录、元数据损坏和同长替换。该平台 `bridge-desktop` 的客户端清单测试覆盖旧版登记、启用状态变化、重复添加、官方连接忙碌、重新打开和撤掉文件后的清单。夹具使用临时目录，真实第三方客户端登录和连接单独验收。

## 历史约束

[Windows 安装清单](../../implemented/architecture/2026-12-22-rust-tauri-windows-client-install-snapshot.md)负责平台扫描，[原版界面](../../implemented/simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)约束页面结构，[原有 Antigravity 发现](../../implemented/bug-fix/2026-11-10-client-inventory-and-agy-discovery.md)给出分来源登记和 CLI 身份规则。[独立实例](../../implemented/architecture/2026-11-05-independent-client-instances.md)区分默认程序与独立资料。WSL 手动登记及 Linux AppImage 检查属于其他安装环境。
