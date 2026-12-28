# Agent Note: Tauri 本机 Codex 会话模型设置

Status: implemented

## Problem

`bridge-codex` 已有经过 owner、idle 状态和原生通知确认的模型设置实现，但 Windows Tauri 只提供全局只读模型目录，显式恢复后的会话无法在新桌面中选择模型或推理强度，仍会落回旧 Gateway/Python 路径。

## Decision

为已显式恢复的 live thread 增加 `codexSessionModelCatalog({thread})` 与 `codexSessionModel({thread,model,effort,fastMode})`。目录直接复用同一 live owner 的 `config/read` 与 `model/list`，返回 `thread`、模型、effort 和当前设置；写入调用 `LiveCodexThread::update_model_settings`，再次核验 owner、连接代次和 idle 状态，只发送一次原生 `thread/settings/update`，等待同 owner 通知确认。未知、冲突或未确认结果只报错，不自动重试；未显式恢复的线程、浏览器附加字段和任意 provider/cwd 均拒绝。

概览在连接后的同一会话卡读取该目录，提供模型和推理强度选择及明确的“应用模型设置”按钮。页面只显示 Rust 安全投影，不接受网页传入路径或凭据；资源仍与 Tauri 打包副本保持同步。

## Alternatives considered

继续使用全局 `codexCatalog` 让页面选择模型会把最近索引会话误当成当前 live owner，可能跨 provider/cwd 写入；不采用。把模型设置写入旧 Python/Gateway 会违反 Windows 桌面无 Gateway 边界；不采用。收到超时后自动重复 `thread/settings/update` 可能造成重复原生写入；不采用。

## Consequences

Windows Tauri 的本机 Codex live 会话现在可以在 owner 约束下读取和应用模型设置，保留 Magpie/CC Switch 原生目录映射和未知结果保护。Fast tier 仍受原生目录能力约束；账号切换、额度和其他 Agent 模型事务仍未迁移。

## Testing

`bridge-desktop` 测试验证模型目录/设置必须显式恢复且拒绝未知字段；`tests/rust-local-session-live-ui.test.cjs` 覆盖模型目录渲染、精确 thread 写入和未确认结果不重试。真实 Windows Codex owner 的模型切换仍需独立实机会话验收。
