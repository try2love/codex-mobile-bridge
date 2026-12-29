# Agent Note: Tauri 本机 Claude CLI 模型目录

Status: implemented

## Problem

Python `bridge/clients/claude/cli_session.py` 的 `_cli_catalog` 直接把 Claude CLI 模型目录接到旧 Gateway/UI。Windows Tauri 已不运行 Gateway；如果继续把目录请求转发到 Python、按网页提交的路径启动共享会话，或者把整个 stream-JSON 响应投影到页面，就会重新引入旧运行时、跨 owner 读取和敏感字段泄露。显式恢复的 Bridge-owned Claude CLI 进程还需要区分当前 owner generation，避免迟到目录响应写入另一代会话。

## Decision

`bridge-claude` runtime 增加 owner-generation-scoped `list_models`，只向当前由 Tauri 显式恢复或新建并持有的 Claude CLI 发送一次原生 `control_request`，请求 subtype 为 `list_models`。Bridge 为原生控制请求生成独立 protocol `request_id`，只接受完全匹配的 `control_response`/`request_id`，使用有界命令队列、20 秒超时和每个 operation UUID 的进程内去重；已取消的 Rust 调用丢弃其 pending response，迟到的 native response 不能匹配后续 request ID。目录读取超时/取消不会自动重放，也不会因只读目录请求结束当前 Bridge-owned Claude 会话；进程退出或 owner generation 变化时仍失败关闭，不启动外部共享会话。

`claudeSessionModels({id,ownerGeneration,operationId})` 是严格类型化 Tauri action。请求使用 `deny_unknown_fields`，只允许已登记的 Claude session ID、当前 live owner generation 和非空 operation UUID；必须命中当前 Tauri 进程的 Bridge-owned owner，且原生 session UUID 与 ID 一致。命令通过当前执行者调用 `ClaudeCliRuntime::list_models` 并以 get_settings 核对当前选择，不调用 Python、旧 Gateway、HTTP、命名管道或 Unix socket。

Rust provider 将原生目录投影成 `ClaudeModelCatalog`：只保留安全模型 `id`/`name`、允许的 effort levels、`supportsEffort` 和 `defaultEffort`，丢弃 access token、provider 路由、描述中的敏感值和未知字段，并按模型 ID 去重。Tauri 响应回显 `sessionUuid`、`ownerGeneration`、`operationId` 与 `status=ready`，不回传原始 control frame。

Tauri adapter 暴露 `claudeSessionModels`。调用方核验响应的 session UUID、owner generation、operation UUID 与 `status=ready`，丢弃操作期间 owner 退出或代次变化后的迟到响应。[新建会话](2026-12-21-rust-tauri-claude-session-create.md)选择模型时只复用同一项目和配置范围内空闲子进程初始化时的目录。原版桌面沿用[现有界面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)。

## 会话设置

当前模型与思考强度取自原进程的 applied。目录摘要同时覆盖用户可见条目与进程内的原生别名。桌面命令 claudeSessionSettings 在写入门禁内重新读取，沿用新建会话的显式手动选择和思考强度校验。切换后核对原生模型及生效设置。选择 auto 时检查启动参数是否清除了显式覆盖，默认强度仍可为 medium。权限由进程启动时的模式限定，原生状态报告改换模式时会话控制立即失效。

[远端控制](2026-12-28-tauri-claude-remote-control.md)在原目标主机重复同一核验。[Linux 工作台](2026-12-28-rust-linux-claude-session-control.md)额外以登录与当前会话状态限制目录选择。

## 当场审计

- Python `_cli_catalog`、旧 Claude CLI 控制路径和历史行为仅作为字段/控制 subtype 对照，不能作为 Rust runtime 的调用入口。
- [Tauri 本机 Claude CLI 会话显式控制](2026-12-20-rust-tauri-claude-cli-session-control.md)继续持有 explicit Resume、owner generation、未知写入不重放和不创建共享会话的边界。
- [Tauri 本机 Claude CLI 只读历史](2026-12-20-rust-tauri-claude-readonly-history.md)继续保持历史文件读取与 live owner 分离；被动历史列表不会触发模型目录请求。
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)禁止为该能力恢复 Gateway、HTTP 或 Bridge 管理 IPC。
- 本机 Claude 模型目录仍与 SSH/WSL 远端运行时分离；当前 Codex 受管 SSH 只读链路与 helper 部署边界见[Tauri SSH helper 读取架构](../architecture/2026-12-21-tauri-managed-ssh-helper.md)。

## Alternatives considered

- **继续调用 Python `_cli_catalog` 或旧 Gateway** — 拒绝；这会保留 Python 运行时依赖并违反 Windows Tauri 无 Gateway 边界。
- **按 session ID 重新启动共享 Claude CLI** — 拒绝；session ID 不是当前 writer/owner 证明，可能读取或控制用户另一个进程。
- **让页面提交 Claude 可执行文件、profile、cwd 或 provider** — 拒绝；这些值必须来自已核验历史详情与当前显式 Resume target，不能由网页选择。
- **把完整 stream-JSON control response 透传到 UI** — 拒绝；原始响应可能含 token、路由和未知敏感字段，且会固化上游协议。
- **收到超时后自动重试目录请求** — 拒绝；未知结果不得重放，用户可在 owner 仍匹配时显式发起新的 operation。

## Consequences

本机和远端分别持有自己的执行者。目录读取只发生在已接入的空闲进程上。设置会消耗原生控制请求，明确写入之前先预约持久回执。部分生效或失去回执时保留未知结果，须重新核对已应用的模型。历史读取始终被动。

## Verification

- Fake Claude CLI Rust helper covers native `list_models`, exact protocol request matching, owner-generation rejection, pending-call cancellation with a stale native response, bounded JSONL lines, and sanitizer removal of untrusted fields.
- Focused adapter test covers exact `desktop_action` forwarding; Tauri action test rejects untrusted fields before runtime lookup. `tests/rust-tauri-claude-discovery-ui.test.cjs` covers that the catalog stays hidden until explicit Resume, binds the current live owner, rejects mismatched response guards/status, discards a response after owner exit, hides when the action is absent, renders only text, and keeps the packaged UI/i18n mirrors synchronized.
- Validation for this UI slice: `node --test tests/rust-tauri-claude-discovery-ui.test.cjs tests/rust-tauri-claude-models-ui.test.cjs` passes 21 tests; `node --check desktop/features/overview/widgets.js`, `git diff --check`, and `npm run verify-notes` pass. The Windows x64 preview package is built and installed through `.local/windows-preview/20261221-002931-239/record.json`; the installed app has no TCP listener. No real Claude/Codex session was used.

## Related decisions

- [Tauri 本机 Claude CLI 会话显式控制](2026-12-20-rust-tauri-claude-cli-session-control.md)
- [Tauri 本机 Claude CLI 只读历史](2026-12-20-rust-tauri-claude-readonly-history.md)
- [复用现有桌面界面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)：Rust 模型目录能力没有对应的迁移专属 UI。
- [Rust Claude CLI 只读历史](2026-12-19-rust-claude-readonly-history.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
