# Agent Note: Rust/Tauri 账号切换只读前置诊断

Status: implemented

## Problem

账号列表已经能够展示当前 Codex 身份和旧资料的脱敏状态，但切换迁移还没有可复用的安全 admission boundary。直接把旧 Python 切换操作接进桌面会混合凭据读取、配置写入、Codex 任务生命周期和外部 CC Switch/Magpie 所有权，不能证明目标或当前运行时适合切换。

## Decision

新增 `codexAccountSwitchPreflight({id})` Tauri action，仅做 fail-closed、只读诊断：

- 请求严格只接受一个 32 位小写十六进制 `id`；未知字段、错误类型、大小写或长度错误直接拒绝。
- 从已核验旧 `accounts/index.json` 查找唯一目标，并调用 `read_legacy_account_credential_states` 验证凭据结构；只允许 `kind=chatgpt` 且 `credentialState=verified`。API 目标、缺失目标、重复目标和不可核验凭据均返回稳定阻塞码。
- 在同一 app-server 连接上通过 `read_profile_with` 双读当前 profile，并通过 `read_with` 以 `refreshToken:false` 读取实际活动身份；不从配置中的 `model_provider=openai` 推断身份。每次读取前后复核完整 `RuntimeOwnerIdentity`，并在任务盘点前后再次核对活动身份。要求 profile `provider=openai`、`modelSource=codex`、owner 已核验、只读且不访问/写入 token；真实身份必须为 `status=ready`、`kind=chatgpt`、`provider=openai`。signed-out、API key、external provider、Magpie、未知字段/状态以及身份漂移均失败关闭。
- Windows 默认账号诊断只读取[原 App 持有的运行时](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)。同目录 CLI 服务的空闲状态无法证明 App 已空闲。任务盘点前后核对进程、连接代次和所选主目录。缺失原 App 证明时阻止预检，观察不完整时返回未知。
- `observe_idle_runtime` 两次盘点已加载线程，检查原生状态、活动回合、后台终端与目标。Hosted 仅为此读取开放 `thread/goal/get`。目标修改和清除仍受来源限制，诊断结果不授予退出或切换权限。
- 结果固定投影 `status`、`eligible`、`readOnly`、`canSwitch:false`、目标身份状态、owner 布尔值、loaded thread 数量、有限 profile 字段和稳定 reason code；不返回凭据、token、API key、base URL、路径、thread ID 或错误正文。不调用 `AccountSwitchJournal::reserve`，不写配置、账号资料或安装脚本。

旧 index 的根级 `accessManagement` 以本机只读 typed accessor 投影：缺省或精确 `auto` 映射为 `auto`，精确 `external` 映射为 `external` 并在凭据读取前阻塞，其他类型/值映射为 `unknown` 并 fail closed；该字段不会进入普通账号列表 DTO。当前 profile 若大小写不敏感地命名为 `cc-switch`，或安全 profile reader 将 `modelSource` 判定为 Magpie，也返回 `external_controller_detected` 阻塞。

即使所有 admission 检查通过，当前仍返回 `status:"blocked"` 与 `reason:"account_switch_not_implemented"`；`eligible` 和 `canSwitch` 保持 `false`，账号 UI 继续不显示按钮。身份双读只表示本次短时观测中的公开只读状态稳定，不证明任意未标记的外部 controller 所有权，也不能阻止观察后发生的外部切换。此切片没有实现真实写入，完整 CC Switch/Magpie 现场兼容与账号切换仍未完成。

## Alternatives considered

- **直接复用旧 Python `switch` 路由** — 会重新引入 Python runtime、混合层职责并可能隐式写入认证/配置，拒绝。
- **只检查索引元数据而跳过凭据结构** — 无法区分损坏、链接或身份不一致的旧凭据，拒绝。
- **用 profile 字段代替 owner/任务盘点** — profile 不能证明 Codex 进程仍属于同一用户或没有 pending work，拒绝。
- **预检成功后自动预约回执或显示切换按钮** — 只读诊断不是写入授权；会把合成 admission 误当成可重放事务，拒绝。
- **向 renderer 返回完整错误、路径或凭据摘要** — 泄露本机资料并使 UI 依赖不稳定文本，拒绝。

## Consequences

生产 preflight 收集完成后由 typed admission evaluator 复核 owner 前后稳定、原生 profile/identity 前后稳定、ChatGPT 目标凭据已验证及 idle observer 成功。拒绝结果映射为稳定状态和 reason code。此步骤不预约 journal、不改变 eligible/canSwitch，也不写凭据或配置。

Windows Rust/Tauri 现在有一个可观察的账号迁移前置边界，可以在真实切换实现前验证目标档案、Codex owner 和任务静止状态。即使检查通过，也返回 `account_switch_not_implemented` 阻塞，且不改变任何账号或 Codex 配置。API 账号、legacy `accessManagement=external` 或 unknown、大小写不敏感的 `cc-switch` profile 和 Magpie `modelSource` 都失败关闭；未明确标记的任意外部 controller 仍不因此自动获得 native ownership。真实 Codex owner ready、跨平台 owner 证明、账号写入、完整 CC Switch/Magpie 现场兼容和 Linux CLI 接线仍未完成。

## Verification

- Windows 的 Hosted 原生专项用合成保存账号请求预检，核对返回的外部提供商来自原 App、拒绝切换并保留原生配置和认证文件。另在同一原生进程中盘点一个空闲线程。控制路由测试拒绝目标修改及清除。真实 ChatGPT 登录与切换仍需单独验收。

- 最新回归：Windows bridge-desktop 110 项通过；Linux ext4 bridge-desktop account_switch 15 项通过；Windows/Linux bridge-desktop strict Clippy、格式和 13-package boundary 检查通过；原版 UI 合同测试通过，Notes verifier 验证 628 篇。
- 新增生产 admission gate 合成测试，覆盖稳定 owner/profile/identity、CC Switch/Magpie 拒绝、未验证目标和缺失 idle observation；定向 desktop account-switch 测试 15 项通过。

- Rust 合成测试覆盖严格请求字段/ID、脱敏非授权投影、API 目标拒绝、缺失 ChatGPT 凭据、已核验凭据在缺失 runtime 时阻塞，以及旧索引/凭据字节保持不变。
- Rust gate 单元测试拒绝 signed-out、API、external、非 `openai` 与非 ready 活动身份，只接受合成的原生 ChatGPT 只读身份；这些 fixture 不证明真实 owner 或外部 controller 排他。
- Node UI regression verifies the Rust-only preflight action remains available in the Tauri adapter while the original renderer and HTML expose no account-switch call or control; Rust desktop tests cover request validation, redacted projection, and production gate evidence.
- 目标命令：`cargo fmt --all -- --check`、`cargo test --locked -p bridge-desktop -p bridge-storage`、`cargo clippy --locked -p bridge-desktop -p bridge-storage --all-targets -- -D warnings`、`node --test tests/rust-account-switch-preflight-ui.test.cjs`、`git diff --check`、`npm run verify-notes`。
- 本轮身份强化验证：`cargo fmt --all -- --check`、`cargo test --locked --offline -p bridge-desktop`（95 项通过）、`cargo clippy --locked --offline --all-targets -p bridge-desktop -- -D warnings` 无告警、`node --test tests/rust-account-switch-preflight-ui.test.cjs tests/desktop.test.cjs`（122 项通过）、`git diff --check` 和 `npm run verify-notes`（633 篇）通过。此版本没有重新打包/安装；上一份已安装 Windows 预览不含本轮源码修改。
- Windows 当前安装预览原位更新见[WSL 会话读取与账户预检预览安装](../process/2026-12-21-windows-rust-wsl-session-preflight-preview.md)。该包安装没有调用账号预检、没有写 `config.toml`/`auth.json`、没有预约账号回执或操作 Codex、CC Switch、Magpie、SSH/WSL 进程。
- 身份双读与共享旧资料 pointer resolver 源码随后原位安装到 Windows x64 预览：事务 `.local/windows-preview/20261222-085328-952/record.json` 为 format v2 `installed`，产品 `2.2.3` / helper `0.1.0`，安装 EXE SHA-256 `b6aeb1914b6dd3f20b53a53db9cab83403be0769a95fad691d00f968218239d9` 与 package manifest 和事务一致。Bridge PID `12164`、窗口标题 `Codex Mobile Bridge`、句柄非零且 `Responding=True`，自身无 TCP listener；安装只验证启动/窗口，不调用账号预检，不做截图级 UI 或真实账号/CC Switch/Magpie 端到端验收。
- CC Switch、Magpie 的外部配置识别只有合成 fixture 证据；没有真实 owner/provider 端到端验收。账号写入、切换、回滚与未知结果恢复仍未实现，`eligible`/`canSwitch` 继续恒为 `false`。
