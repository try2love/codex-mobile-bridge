# Agent Note: Rust/Tauri Codex 只读身份与额度 owner gate

Status: implemented

## Problem

`codexCatalog` 已先执行 owner preflight，但 `codexQuota` 和 `codexProfileSnapshot` 仍可能直接打开原生 app-server。这样即使目录读取入口 fail closed，概览的身份/额度诊断仍可能把未核验运行时的结果当成可信状态。

## Decision

`codexQuota` 与 `codexProfileSnapshot` 现在都先调用 `codexPreflight`。额度读取在状态不是 `ready` 时直接失败，不启动 daemon、不回退 Python；profile 读取继续使用既有白名单和双 `config/read` 一致性检查，并把同一 preflight 的 `ready` 结果映射为 `ownerVerified`。未核验平台不会升级为写权限，UI 仍严格要求只读字段和布尔 owner 状态。

Windows app-server 控制端点是 AF_UNIX socket 特殊文件，不能用 `canonicalize()` 解析 socket leaf。Rust 现在只规范化 socket 的父目录并追加固定 leaf 名；`inspect_codex_socket_owner` 仍在连接前后核验非 reparse 父目录的对象身份，并校验 peer PID、daemon 创建时间、映像和用户 SID。owner identity 随后继续校验 socket 路径位于 Codex home 下。此处理修复 Windows socket 特殊文件路径表达，不放宽任何 owner admission 条件。

## Alternatives considered

- **只给模型目录加 gate** — 会留下身份/额度诊断旁路，不能形成一致的本机 owner 边界，因此拒绝。
- **预检失败时自动启动 daemon** — 会改变用户进程生命周期，违反被动观察约束。
- **让 renderer 自己判断 owner** — renderer 没有进程、socket 和 profile 身份证明，不能承担信任决策。
- **对 socket leaf 调用 `canonicalize()`** — Windows 不能解析该 AF_UNIX 特殊文件；改用未经核验的路径或跳过 peer 身份检查会削弱 owner gate，因此使用已核验的父目录加固定 leaf。

## Consequences

Windows x64 Codex 只读诊断统一要求现有 app-server owner admission；未运行、owner 变化或无法证明身份时保持 fail closed。当前 runtime 的 socket 特殊文件可安全形成 canonical owner identity。该切片不实现账号切换、不读取保存凭据、不改变外部 CC Switch/Magpie 配置。

## Verification

- `cargo test --locked --offline -p bridge-codex`：136 passed、2 ignored；新增 Windows canonical socket parent/leaf 测试通过。`cargo test --locked --offline -p bridge-desktop`：101 passed。
- `cargo clippy --locked --offline --all-targets -p bridge-codex -p bridge-desktop -- -D warnings` 与 `cargo fmt --all -- --check` 通过。
- 真实只读 Rust probe 对当前 Codex runtime 返回 owner verified、`config/read` 与 `account/read` ready；不发写请求、不输出响应值。Tauri UI action end-to-end 和 CC Switch 当前 profile 现场联调仍未验收，见 [Windows CC Switch/Magpie 复核](../process/2026-12-22-windows-cc-switch-magpie-readonly-check.md)。
