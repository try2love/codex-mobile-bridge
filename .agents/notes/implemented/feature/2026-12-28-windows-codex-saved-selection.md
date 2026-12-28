# Agent Note: Windows 从旧 Codex 档案选择本机接入

Status: implemented

## Problem

原版账号页能列出旧 Bridge 保存的官方登录和 API，但用户要重新录入才能切换。旧索引、凭据和 Rust 私有档案分别更新，显示名称和档案编号相同也不能证明用户确认的目标仍然相同。

## Decision

Windows 本机默认入口沿用[停止态切换](2026-12-28-windows-codex-native-selection.md)的确认、目录锁和受保护回执。在列表核验时绑定可用的旧目标，只把选择能力交给原版按钮。提交按精确编号重读同一档案并核对来源目录、显示信息与凭据摘要。官方登录只允许原生路由。原生 Codex 在缺少有效 `last_refresh` 时将合成登录识别为未登录，因此这类旧档案只供查看。API 同步设置 `openai` 和 `bridge_api` 两个提供商的地址，让保留原提供商的会话使用选定接入。旧目录仅供读取，恢复以事务中保存的原文件为准。

## 当场审计

[旧凭据状态](2026-12-21-rust-tauri-saved-credential-status.md)、[官方登录读取器](2026-12-20-rust-storage-saved-chatgpt-credential-reader.md)与 [API 读取器](2026-12-21-rust-storage-saved-api-credential-reader.md)约束列表与源文件。本篇补充显式选择的授权。[在线预检](2026-12-22-rust-tauri-account-switch-preflight.md)与[私有档案编辑](2026-12-24-rust-tauri-codex-api-archive.md)各自保留。整体范围见[迁移方案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。其余同名的客户端切换各有独立的目录和任务检查。活跃提案与否决记录没有同目标的替代方案。

## Alternatives considered

把档案一次性复制进 Rust 私有库可以继续使用现有编辑器，但旧版与原生客户端的更新会留下多份可能过期的登录。只在点击时按编号读取可以省去列表摘要，却无法识别用户确认期间同一编号下的目标替换。

## Testing

Windows x64 执行 `cargo test -p bridge-desktop native::codex -- --include-ignored --test-threads=1`，7 项通过。覆盖同名编号冲突、凭据变化、目录替换、外部管理、重复提交、进程中断和旧档案移除。真实 Codex app-server 在隔离目录读回合成的 API 和 ChatGPT 登录方式，再切回原生文件。另用私有 API 档案验证实际请求。默认提供商、新建时指定 `openai` 及恢复已有 `openai` 线程都在本地模型端点收到一次带目标凭据的 `POST /v1/responses`。原版列表和确认框由 `tests/accounts-ui.test.cjs` 覆盖。

## Consequences

用户能复用旧档案，切回时无需保留旧目录。外部客户端刷新登录后可能需要重新核对文件，遇到未知内容时宿主保留恢复回执。在线账号授权与运行中的切换仍待验收。Linux CLI 和独立配置各自核验权限。
