# Agent Note: Tauri 本机活动 Codex 额度快照

Status: implemented

## Problem

Windows Tauri 概览已经通过本机 Codex app-server 读取活动身份，但官方 ChatGPT
账号仍显示“暂未提供额度信息”。旧 Electron/Python 路径会调用
`account/rateLimits/read`、归一 primary/secondary 窗口并重新核验账号路由；直接复用
完整账号管理响应会重新引入 Python、保存账号、重置卡和凭据边界。

## Decision

原版桌面概览和账号页通过 `accounts(list/details)` 读取额度。独立的 `codexQuota(null)` 命令共用同一个读取器。默认桌面入口使用原 App 的 [Hosted writer](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)，Linux CLI 和独立目录使用所选目录中已运行的原生服务。Rust 在同一次连接上核验 owner，在读取额度前后核对配置、账号、模型和认证路由。被动读取不启动服务或激活会话。

`account/read` 固定传 `refreshToken=false`。原生 ChatGPT 身份需要 `requiresOpenaiAuth=true`、官方后端、工作区标识和当前路由策略。`account/rateLimits/read` 只传 `excludeResetCreditDetails=true`，展示不需要重置卡明细，也没有线程选择或备用计费授权。响应带有 `accountId` 时必须与当前工作区相同。

读取器只消费 [当前协议](../simplification/2026-12-28-current-ai-protocols.md)的 `rateLimitsByLimitId`。每个池的 `limitId` 若有值，必须与键一致。窗口可缺省，已给出的窗口须有整数 `usedPercent`，分钟数和重置时间只能是整数或空值。一个池损坏即拒绝整份读数，避免丢池后把剩余的单池错当成默认额度。

账号详情在 Rust 内传递类型化快照，保留[工作区指纹](2026-12-19-rust-codex-readonly-account-row.md)直至身份比对结束。序列化会移除该指纹，因此不能先转成 JSON 再还原身份。五分钟内存缓存绑定目录、Tauri 入口或网关登录、当前身份和模型。原生响应、重置卡、用户与工作区原始标识、令牌和路由地址均不进入页面。Linux [聊天工具栏](2026-12-19-rust-codex-readonly-accounts-route.md)只取展示字段。

## Alternatives considered

完整复用旧账号服务可以保留原版交互，却把凭据、重置和登录操作带进只读链路。原版页面只需要详情响应和额度窗口。直接返回原生 `rateLimits` 单池能覆盖更早的服务端，却无法证明多池归属，且会掩盖当前响应缺失字段的问题。

## Consequences

同一邮箱切换工作区或同一工作区切换用户时，旧行和详情缓存同时失效。重验身份增加原生只读请求。仅返回兼容视图、无法核验 owner 或身份不匹配时，展示层无法取得新读数。API、外部接入与签出状态不会触发官方额度请求。重置卡消费另行处理。

## Verification

Codex CLI 0.180.0 导出的 `GetAccountResponse`、`NullableGetAccountRateLimitsParams` 和 `GetAccountRateLimitsResponse` 对照[官方协议定义](https://github.com/openai/codex/blob/main/codex-rs/app-server-protocol/src/protocol/v2/account.rs)。`cargo test --locked -p bridge-codex --lib -- quota usage_cache only_the_app_initializes` 覆盖同邮箱切换、错误工作区、旧单池、无效窗口、跨登录缓存、Hosted 参数和单次派发。真实官方账号的额度仍需独立验收。

### 初次桌面预览验收

- `cargo test --locked --workspace`：405 项通过、3 项忽略；额度 identity fixture 覆盖
  原生 ChatGPT、外部 provider、完整认证响应变化和有效 route 变化的失败关闭。
- `cargo clippy --locked --workspace --all-targets -- -D warnings -A dead_code`、
  `cargo fmt --all -- --check` 和 `node scripts/check-rust-boundaries.cjs`（12 个包）通过。
- `node --test tests/rust-account-identity-ui.test.cjs tests/desktop.test.cjs`：122 项通过；
  `npm run test:desktop`：2518 项通过、9 项既有平台条件跳过。
- `npm run verify-notes -- --quiet`：586 篇通过。Windows x64 Rust 包已原位安装并核验，
  事务见 `.local/windows-preview/20261220-230958-883/record.json`；安装 EXE 无 TCP
  listener，只有系统 WebView2 子进程。真实 Codex owner/quota 尚未连接验收，不能将合成
  测试扩大为真实账号额度通过。
