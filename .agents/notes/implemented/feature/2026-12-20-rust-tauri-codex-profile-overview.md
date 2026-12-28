# Agent Note: Tauri Codex profile 只读诊断入口

Status: implemented

## Problem

Rust 桌面已经有 `codexProfileSnapshot`：它通过当前 Codex app-server 两次读取配置，检查读取期间配置没有变化，并只返回 profile、provider、model 与只读标志。但 Tauri 账号卡片没有入口显示这个信息，Windows 上排查 Codex、cc-switch 或 magpie 的当前 profile 仍需查看原始配置；直接增加账号导入或切换则会跨入凭据写入和结果未知的高风险边界。

## Decision

账号卡片提供显式的“查看/刷新 Codex profile”按钮，仅在 Tauri 暴露 `codexProfileSnapshot` 时显示。点击只调用 `codexProfileSnapshot(null)`，并要求响应为 `ready`、`readOnly=true`、`tokenAccessed=false`、`configWrite=false`；不满足条件时拒绝渲染。页面只显示经 Rust 脱敏的 profile、provider、model、source、model source 及只读状态，不接受 profile 名、配置路径、token 或 provider URL 作为输入。

读取结果绑定当前账号数据对象和递增 generation。资料目录或 Codex home 变化会清空旧结果；后来的 profile 读取会使旧响应失效，旧响应不能覆盖新账号状态。入口不会自动切换账号、导入账号、刷新 token、写配置或启动 Gateway。

## Alternatives considered

直接把账号导入/切换迁到 Tauri 可以更快实现完整账号管理，但需要迁移凭据文件、切换确认、进程 owner 核验和未知结果回执；Rust 桌面当前明确把账号动作限制为只读，因此不在这个低风险 slice 中扩大权限。只在后台自动读取 profile 可以减少一次点击，但会额外触发 app-server 读取并让账号卡片隐式接管诊断，违背按需读取与不激活会话的边界，因此保持显式按钮。继续依赖旧 Python `/api/accounts` 无法验证 Rust 运行时纯度，拒绝。

## Testing

- `tests/rust-tauri-profile-overview-ui.test.cjs` 覆盖显式调用、线程/配置无输入、只读边界拒绝、敏感字段不渲染和陈旧 generation 丢弃。
- `tests/rust-profile-snapshot-ui.test.cjs` 继续验证两份 Tauri adapter 的 `codexProfileSnapshot(null)` 直接命令契约。
- `node --test tests/rust-tauri-profile-overview-ui.test.cjs tests/rust-profile-snapshot-ui.test.cjs tests/rust-account-identity-ui.test.cjs tests/rust-tauri-git-overview-ui.test.cjs tests/rust-local-session-live-ui.test.cjs`：22 项通过。

## Consequences

Windows、macOS 和 Linux Tauri 账号卡片现在可以在不启动 Gateway、不使用本机 socket、也不读取凭据内容的情况下确认当前 Codex profile/provider/model 以及 Rust 读取边界。cc-switch 或 magpie 的 provider/profile 选择能直接观察，但账号导入、切换、token 刷新和额度写入仍明确未迁移；后续若实现这些写操作，必须另立决定并补 owner、确认和结果未知契约。

## Related decisions

- [Tauri 只读账号活动身份](2026-12-20-rust-tauri-readonly-account-archive.md)
- [Tauri Codex 账号身份快照](2026-12-19-rust-codex-account-identity-snapshot.md)
- [复用现有桌面界面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)：Codex profile 快照仍是后端能力，不代表新概览卡片存在。
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
