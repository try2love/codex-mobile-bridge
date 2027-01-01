# Agent Note: Tauri 本机 Codex profile 只读诊断

Status: implemented

## Problem

Windows 兼容性观察需要知道当前 Codex profile、provider 和模型来自哪条模型目录路径，但现有身份快照为了显示官方 ChatGPT 账号会调用 `account/read`。把该调用复用到诊断会读取认证状态，无法证明 CC Switch/Magpie 检查是纯配置读取；把原始 `config/read` 返回给页面又会泄露 endpoint、header、环境变量名或其他凭据线索。

## Decision

`bridge-codex` 增加 `CodexProfileSnapshot` 和 `Codex::profile_snapshot()`。连接既有 Codex app-server 后只发送两次 `config/read {includeLayers:false}`，提取白名单 `profile`、有效 `model_provider` 和 `model`，用现有 `magpie_managed` 判定生成 `modelSource`（`codex` 或 `magpie`），并返回固定 `source:"codex-app-server"`、`readOnly:true`、`tokenAccessed:false`、`configWrite:false`。两次配置不相同则失败关闭；任何 API key、base URL、header、环境变量名、账号 ID 或原始配置均不进入结构。连接关闭前按平台现有 owner 记录校验；`ownerVerified` 只表示连接返回了 owner 记录，macOS 无 owner 记录时为 false，不扩展写入授权。

Tauri `codexProfileSnapshot(null)` 只接受 `null` 参数，桌面直接读取选定 Codex home，不接受浏览器指定 profile、home、provider 或 token。该命令不启动 daemon、不访问 Gateway、不修改 config、不切换 profile/provider，也不回退 Python。

## Alternatives considered

复用 `identity_snapshot` 可以少写连接代码，但会调用 `account/read`，与不读取 token/认证状态的诊断边界冲突，因此不采用。返回完整 `config/read` 结果能让页面自行判断来源，却会暴露私有 endpoint/header/环境键，拒绝。通过 profile 名字猜测 CC Switch 或 Magpie 会把用户命名当作事实；只使用已有 provider、model catalog path 和受限 endpoint 判定逻辑，其他情况保持 `codex`。

## Testing

- `bridge-codex` identity tests 覆盖 Magpie profile 投影、只发送 `config/read`、配置变化失败、secret/endpoint 不出现在序列化结果。
- `bridge-desktop` 测试覆盖 `codexProfileSnapshot` 拒绝客户端参数、缺少现有 owner 时失败关闭和不生成 Gateway 日志。
- `tests/rust-profile-snapshot-ui.test.cjs` 验证两份 Tauri adapter 字节一致，并确认命令直接调用 `desktop_action`。
- `cargo test --locked -p bridge-codex -p bridge-desktop`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs` 和 `node --test tests/rust-profile-snapshot-ui.test.cjs` 通过。

## Consequences

Windows Tauri 可以在不读取账号 token、不启动 Gateway 或写入 Codex 配置的前提下展示 CC Switch/Magpie 兼容诊断；该诊断不提供 profile 切换、账号 CRUD、额度或模型写入能力。真实 Windows owner 端到端连接、macOS owner 记录以及 Python 客户端运行链退役仍未完成。

## Related decisions

- [Rust Codex 活动身份快照](2026-12-19-rust-codex-account-identity-snapshot.md)
- [Tauri 本机只读账户页](2026-12-20-rust-tauri-readonly-codex-account-page.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
- [完整 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
