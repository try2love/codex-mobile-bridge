# Agent Note: Rust/Tauri WSL Codex 会话与分页历史只读读取

Status: implemented

## Problem

Windows Tauri 可以导入并列出受校验的 WSL Codex target，但没有仅供本地桌面显式调用的 Rust 会话/历史读取。旧的 Python WSL session route 已退役，不能为补齐页面而接回 Python，也不能顺手暴露 observe、resume、send、stop、账号或终端能力。

## Decision

新增两个只读 desktop action：`codexWslSessions({hostId,query?,offset?})` 与 `codexWslHistory({hostId,thread,before?,limit?})`。

- 请求 DTO 使用 `deny_unknown_fields`。HostId 必须是 `wsl:` + 32 位小写十六进制；renderer 不得提交发行版、用户名、Codex home、helper path 或命令。
- Console 每次从 Rust `WslTargetRegistry` 按精确 HostId 重新解析已启用目标。`RemoteAccess` 直接复用 `WslRemoteLibraryFactory::open_wsl(distribution,user,codex_home)`；factory 使用当前包内已 manifest/SHA-256 核验的 Linux x64 helper artifact，未引入 SSH alias 解析或 Python fallback。
- 每个 list/history action 在打开 helper 前调用 `bridge_platform::running_distributions()`，要求完整发行版字符串精确匹配；查询采用最多 4 个并发槽，超载立即拒绝。list/history 分别限制 30/60 秒、最多 100 个返回项目，cursor 1,024 字节，query 200 字符；历史必须返回请求的 thread。
- Overview 只在 Windows `cli-only` Tauri 显示新卡片。用户先点击读取已登记目标，之后必须再显式点击目标的“读取 WSL 会话”；每条会话再显式点击“读取 WSL 历史”，旧页游标用 `before` 分页。没有后台读取或进入页面自动启动 helper；UI 绑定 target/thread 并丢弃换资料后的迟到结果。
- 当前只读 action 不调用远端 `observe`、Codex app-server 或 WSL accounts，不恢复/发送/停止会话，不运行命令，不提供终端，也不写目标资料。

## Alternatives considered

- **恢复旧 Python WSL session endpoint** — 违反 Rust-only client runtime 和旧连接逻辑退役约束，拒绝。
- **使用浏览器提交的 distribution/user/home 或 WSL 命令** — 允许目标混淆、参数注入与任意路径选择，改为只信登记 HostId。
- **进入 Overview 自动运行 helper** — 会意外唤醒 WSL；要求用户连续明确点击目标列表与会话读取。
- **复用 SSH HostId resolver** — WSL target 使用独立 storage registry 和 `Remote::wsl`，没有 SSH alias/host-key 身份，不混用 SSH resolver。
- **使用任意 WSL 架构或下载/部署 helper** — package artifact 目前仅有 Linux x64；没有用户确认与架构分发流程，unsupported 时失败关闭。

## Consequences

该切片只恢复已登记、已启用且当前报告为运行中的 Linux x64 WSL Codex target 的本机 session list 与 history page。它不证明 thread 当前已加载、owner 可写或用户具备写入授权。后续独立增加的 observe 与精确 stop 见[当前 Tauri WSL observe/stop](2026-12-22-rust-tauri-wsl-codex-observe-stop.md)。存在无法完全消除的检查/使用竞态：`wsl.exe --list --running --quiet` 只在调用 helper 前被动检查；发行版可在检查后停止，而后续 `wsl.exe --distribution ... --exec` 可能重新唤醒它。若把“不允许任何竞争下唤醒 WSL”作为硬要求，当前 WSL CLI 不提供原子 check-and-exec 机制，需进一步调整调用方式，而不是把被动检查描述成保证。

WSL ARM64 明确不支持，因为 pinned helper artifact/Hello 目标固定 Linux x86_64；无匹配目标、disabled target、停止或状态不可读、helper 缺失/摘要不符、超时/并发队列满及错误响应都会失败关闭。未做真实 WSL session smoke。

## Verification

- Rust 合成测试覆盖严格 WSL HostId、精确登记身份/运行发行版匹配、未知请求字段、nil thread、无 helper 时失败关闭，以及 factory 对 Linux x64 pin/无效 WSL target 的拒绝。
- Node UI 测试覆盖 Tauri resource sync、Windows cli-only 可见性、目标/会话/历史均需显式点击、HostId-only IPC payload、分页顺序、跨 target/thread 响应拒绝和迟到响应丢弃。
- 目标命令：`cargo fmt --all -- --check`、`cargo test --locked -p bridge-desktop -p bridge-storage -p bridge-transport`、`cargo clippy --locked -p bridge-desktop -p bridge-storage -p bridge-transport --all-targets -- -D warnings`、`node --test tests/rust-tauri-wsl-sessions-ui.test.cjs`、`git diff --check`、`npm run verify-notes`。
- Windows 当前安装预览原位更新见[WSL 会话读取与账户预检预览安装](../process/2026-12-21-windows-rust-wsl-session-preflight-preview.md)。该事务仅验证 Tauri 生命周期、包摘要与无 Gateway listener；没有调用真实 WSL helper、唤醒/停止发行版或连接真实会话。
- 本切片不调用 Python、不包含 Python fallback。它补齐 Windows Rust-only 可见读取能力，但旧 Python WSL 管理/终端与其它平台支持仍未退役。
