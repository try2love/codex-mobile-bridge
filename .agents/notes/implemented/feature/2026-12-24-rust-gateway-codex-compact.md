# Agent Note: Rust Codex 上下文压缩运行链

Status: implemented

## Problem

原版工作台的上下文用量控件会对已连接的 Codex 会话发起 `compact` 请求。Rust Gateway 只有读取历史和模型设置能力，live session 的时间线没有压缩入口，原版界面在 Rust 会话上会收到未实现响应。上下文压缩会改变原生会话历史，不能用前端状态或本地索引模拟，也不能在超时后再次发送同一个原生操作。

## Decision

Linux Rust Gateway 现在提供已认证的 POST `/api/sessions/{id}/compact`。请求体只接受非空 UUID `id`，只接受 `host=local`，并且会话必须已经由用户显式恢复。Gateway 先核验当前 `CodexOwnerIdentity`，再通过 `bridge_app::submit` 和 `Journal` 记录一次 `Operation::Compact`。`LiveCodexThread` 在原生调用前复核 owner、proxy generation、运行时身份、idle 状态、待确认请求和活动标志，然后调用 `thread/compact/start`。原生请求返回后再次核验连接与运行时身份，无法确认时返回 `compact_result_unknown`，不会自动重试。

同一 native operation 也接入 Tauri 的 `codexSessionCompact` 命令和 Rust adapter 白名单。原版桌面资源、窗口生命周期和 Linux CLI Gateway 宿主保持不变。live 快照公开 `capabilities.compact`，仅在 idle 且没有待确认请求时为 true；已有 `canConfigure` 只对 idle CLI/IDE 保持开放，供原版重命名入口继续复用。

## Alternatives considered

直接改写 Codex rollout 或 SQLite 索引可以立即显示压缩后的历史，但会绕过原生执行者并造成索引与 live owner 分叉，因此不采用。收到超时后再次调用 `thread/compact/start` 可以提高表面成功率，却无法证明第一次调用没有生效，可能重复压缩，因此保留 unknown 回执并要求用户核对。让桌面自动恢复未连接会话再压缩可以覆盖更多历史，但会隐式唤醒原生执行者，违反显式恢复边界，因此不采用。

## Consequences

Linux Rust Gateway 和 Windows Tauri 的 Rust Codex 控制面都具备同一条原生上下文压缩提交链，原版控件可以继续使用，不需要迁移专用页面。请求标识、owner、运行时和 generation 由 Rust 绑定，重复请求只读取已有回执。

压缩仍依赖已运行且可核验的 Codex app-server。活动任务、待审批请求、连接变化和原生不确定结果都会阻止或中止操作，用户需要在原生会话中核对 unknown 结果。真实 Windows Codex owner 和真实 Linux `bridge-cli` 用户会话尚未现场执行，Windows 包只完成打包与隔离安装事务验证。

## Verification

- `cargo test --locked --offline --workspace` 通过，1112 项通过、6 项忽略。
- `cargo clippy --locked --offline --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、Windows MSVC all-targets check 和 `node scripts/check-rust-boundaries.cjs` 通过。
- `node --test tests/rust-gateway-codex-compact.test.cjs`、5 个 Rust Codex 路由回归和原版 204 个前端测试通过，`npm run verify-notes` 通过 662 篇笔记及 5 个归档封印。
- Windows x64 预览包、隔离安装事务、崩溃恢复、幂等和回滚通过；Debian WSL 的 Linux CLI 包 checksum 与 payload 检查通过。
