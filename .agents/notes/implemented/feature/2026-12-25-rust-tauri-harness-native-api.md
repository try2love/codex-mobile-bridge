# Agent Note: Windows 原版账号页保存和应用 Harness 当前 API

Status: implemented

## Problem

原版 DeepSeek 账号页能保存私有 API 档案，但不能识别或应用原生 API。官方账号、其他供应商和 API 记录共用一个本机文件。只凭页面上的停止状态或一个档案 ID 改写文件会覆盖外部变化，也会把独立实例的接入写错目录。

## Decision

从现有客户端登记、系统安装清单、旧版默认目录和原生配置重新识别目标。Windows 只在对应客户端已停止且能取得原生写锁时开放 API 操作，申请时和替换前核对进程、目录、配置与档案版本。同一凭据文件里只允许更新版本 1 的 refs.DEEPSEEK_API_KEY，保留官方登录、其他提供商和设备身份。原版按钮用于保存当前 API 和确认应用。页面只获得活动状态和短期请求 ID，操作从本机已核验的来源读取凭据。持久回执和实际写入前后状态用于处理中断，结果未知时只核对。

原版页面使用与 [Claude 接入](2026-12-25-rust-tauri-claude-native-api.md)相同的明确核对操作。未完成的回执只有在当前文件与来源或目标摘要一致时才可核对。操作复核档案版本、实例目录、原生锁和进程，随后只记录文件现状。即使列表里唯一一行正是活动接入，也可以单独核对。普通切换和导入不能消费恢复票据。

## 当场审计

[独立实例](../../implemented/architecture/2026-11-05-independent-client-instances.md)和[原生目录登记](../../implemented/feature/2026-12-23-rust-independent-client-profiles.md)持有目录身份及冲突规则。[自定义 Harness 设置](../../implemented/feature/2026-12-21-rust-tauri-harness-stop-state-config.md)的程序与工作目录属于另一个入口。[账号档案](../../implemented/feature/2026-12-24-rust-tauri-codex-api-archive.md)负责保存，[回执](../../implemented/architecture/2026-12-21-rust-account-switch-durable-receipts.md)与[写门禁](../../implemented/architecture/2026-12-21-rust-tauri-global-write-gate.md)约束原生应用。插件修复、会话模型、云授权和 Codex 运行中切换的决定各自独立。检索未发现同目标的待处理或已拒绝提案。

## Alternatives considered

复用最近一次保存的自定义 Harness 路径可以省去原生发现，但该路径可能属于另一个应用。直接重写完整 YAML 可减少格式处理逻辑，却可能改变其他供应商的值或删除注释。自动退出并重启能减少手工步骤，现有 Rust 运行时还不能为运行中的 DSH 证明所有任务空闲。

## Verification

Windows 的 `cargo test --locked -p bridge-desktop windows_harness` 让子进程使用临时安装目录，经原版 desktopSessions 操作保存、应用和回读。验证独立目录、并发提交、外部变更、运行中的测试映像、硬链接、写锁和替换后中断。平台测试覆盖 8.3 短路径启动，存储测试覆盖 YAML 和 JSON、重复字段和其他路由的字节保留。原版按钮的取消、确认和请求 ID 由 tests/client-accounts-ui.test.cjs 覆盖。真实 DSH 客户端与真实账号尚待验收。

## Consequences

当前 API 可在停止态保存和切换。不能无损识别的格式保留原文件，平台不能核验时仍可编辑私有档案。每次操作要重新盘点安装和进程。外部程序可能在替换期间启动，回读遇到未知状态时保留回执，下次只核对结果。专用锁随句柄关闭而释放。
