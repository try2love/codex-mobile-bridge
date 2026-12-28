# Agent Note: Windows 原版 Codex 账号页的停止态接入切换

Status: implemented

受管 CLI 服务在正常退出并完成停止态复核后也使用本篇的文件事务。见[共享服务正常退出](2026-12-28-windows-codex-account-drain.md)。

## Problem

桌面和 CLI 共用 Codex 目录。用户从原版账号页选中 Rust API 档案时，端点与登录分属两个文件。只替换其中一个就中断，重启时可能把上一个账号的认证送往另一个端点。独立目录、外部控制器、旧档案和运行中的任务各有自己的授权范围。

## Decision

Windows 的本机账号列表按已登记入口和目录对象签发限时的一次性选择。接受同一版本的私有 API 或该目录保存的原生接入，默认入口还可[选择旧档案](2026-12-28-windows-codex-saved-selection.md)。原版切换确认仍要求结束任务。全局写门禁、资料锁和账号回执覆盖原生写入，进程、控制端点、未决操作和文件在落盘前复查。原生配置交给外部管理或仍有运行者时拒绝停止态操作。

用当前 Windows 用户保护恢复材料。先解除旧认证，再写入两种提供商共用的端点，最后安装目标认证。中断后由用户显式核对，同一请求只能确认已落盘的目标或恢复已知过渡状态。保留初次切换前的原生文件，供用户从同一列表选回。

## 当场审计

[私有档案](2026-12-24-rust-tauri-codex-api-archive.md)负责编辑和导入，[旧账号预检](2026-12-22-rust-tauri-account-switch-preflight.md)约束只读的旧 ChatGPT 行。复用[全局写门禁](../architecture/2026-12-21-rust-tauri-global-write-gate.md)和[持久回执](../architecture/2026-12-21-rust-account-switch-durable-receipts.md)。[WSL](2026-12-23-rust-tauri-wsl-client-profiles.md)和[Claude Code](2026-12-28-windows-claude-cli-profile-switch.md)操作各自的原生目录。活跃提案及否决记录没有可整体取代的决定。总体验收见[迁移方案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

## Alternatives considered

先写目标登录可以少写一次文件，但崩溃后旧地址可能收到新登录。用原生服务在线切换可以保留桌面窗口，还需要覆盖全部运行者的空闲及重启核验，停止态仅在确认退出后才可用。

## Testing

Windows x64 的 `cargo test -p bridge-desktop native::codex -- --include-ignored` 在隔离目录使用停止态替身和真实 Codex app-server。清空旧认证、写入新端点后分别中断，显式核对恢复原文件。写入新登录后中断，核对已提交结果并读回 API 登录、模型及两个提供商端点。常规回归另覆盖独立配置移除、默认目录变更、活动档案保护、重复请求、目录和凭据漂移、外部控制及未决操作。原版列表和确认框见 `tests/accounts-ui.test.cjs`。Linux CLI 发行包在 Chromium 与 WebKit 上验证登录、历史更新、终端和确认停服。

## Consequences

用户可以从原版列表切回初次保存的原生接入。恢复材料绑定当前 Windows 用户及已登记的目录对象，移除登记或更换目录前需先切回。进程和文件复查无法锁定外部写入者。无法识别的组合保留回执并停止覆盖。运行中的桌面和服务仍需独立的在线切换流程。
