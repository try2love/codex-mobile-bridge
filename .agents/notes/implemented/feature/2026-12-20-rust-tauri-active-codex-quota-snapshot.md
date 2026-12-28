# Agent Note: Tauri 本机活动 Codex 额度快照

Status: implemented

## Problem

Windows Tauri 概览已经通过本机 Codex app-server 读取活动身份，但官方 ChatGPT
账号仍显示“暂未提供额度信息”。旧 Electron/Python 路径会调用
`account/rateLimits/read`、归一 primary/secondary 窗口并重新核验账号路由；直接复用
完整账号管理响应会重新引入 Python、保存账号、重置卡和凭据边界。

## Decision

Tauri 新增无参数 `codexQuota(null)` 本机命令。命令只连接受信 `CODEX_HOME` 下已经存在
的 Codex app-server，并要求 transport 提供可核验 owner；不启动 daemon、Gateway、HTTP
服务或 Python。Rust 先读取活动配置和 `account/read {refreshToken:false}`，仅接受原生
ChatGPT 条件（`type=chatgpt`、`requiresOpenaiAuth=true`、ChatGPT backend origin），再
读取一次 `account/rateLimits/read`，最后重新读取并比较活动身份。配置、身份、provider、
profile、model 或认证路由发生变化时失败关闭。

响应是固定的 `CodexQuotaSnapshot`：`status`、脱敏 `identity`、额度 bucket 的 `id`、
`name` 以及 primary/secondary 窗口的剩余比例、窗口分钟数和重置时间。Rust 不持久化或
缓存额度；概览仅在同一活动身份下短期复用内存快照。credits、reset card、订阅、路由地址、
原始 RPC、token、API key 和其他未知字段永不进入 DTO。概览只在
当前身份为 ChatGPT 时调用该命令，并只显示现有 5 小时与每周额度条；API、外部 provider、
签出状态或身份不匹配时不请求额度。Electron 分支继续使用旧 `accounts` 额度路径；只读
Tauri 账户页仍不提供账号管理、切换或重置操作。

## Alternatives considered

复用旧 `accounts({action:'details',section:'usage'})` 可以少写 UI，但会携带保存账号、
额度重置和 Python 管理合同，违反 Tauri 单进程边界，因此不采用。把额度挂到公开 HTTP
或 Gateway 路由会让远程页面获得本机账号元数据，也不采用。仅展示 `identity` 而不读取
额度最安全，但不能补齐当前 Windows 概览的高频只读能力，因此保留受 owner/身份校验的
窄命令。

## Consequences

Windows/Linux 已有 owner proof 的官方 ChatGPT 用户可以在概览看到实时窗口额度，且
仍不会激活会话、刷新认证或写入配置。API、CC Switch/Magpie 外部接入、macOS 缺少
owner proof 的环境以及旧保存账号继续明确显示不可用；额度缓存和重置卡消费仍未迁移。
Rust 单元夹具覆盖 native 归一、外部 provider 拒绝、身份变化失败关闭和敏感字段不投影；
前端夹具覆盖 Tauri 命令调用、身份不匹配丢弃和不触碰 legacy Python API。合成测试不能
替代真实 Windows Codex owner、账号和安装包验收。

## Verification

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
