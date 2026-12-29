# Agent Note: Tauri WSL Codex 纯文本发送

Status: implemented

## Problem

Windows Tauri 已有 WSL Codex 会话/历史读取与精确停止，但尚无 Rust 纯文本发送路径。绕过 helper、恢复未加载 thread 或未知结果自动重试会破坏 owner 和写入边界。

## Decision

增加 HostId-only `codexWslSend({hostId,thread,request,text})`，只接受已登记启用目标、非空 UUID 与最多 30 KiB UTF-8 纯文本；仅允许换行和 tab 控制字符，以确保 JSON 请求留在既有 64 KiB helper frame 内。不接受分发版、用户、`CODEX_HOME`、路径、命令、Skill、附件或未知字段。桌面使用已核验 Linux x86_64 helper、有限 WSL writer queue、30 秒超时，并在调用前被动检查精确 distro 运行状态。

helper 不调用 `thread/resume`；thread 未加载则在 reserve 和写入前拒绝。已加载 thread 由 `LiveCodexThread::dispatch(Operation::Send)` 复核 owner/runtime 与 idle 状态，只提交一次普通 `turn/start`，不改变 provider、cwd、model 或权限。

helper stdio typed protocol 从 v6 升至 v7；新 Send/Delivery DTO 绑定 thread、request UUID 和文本。旧 v1–v6 helper fail closed。私有 SQLite send receipt 以 IMMEDIATE transaction 绑定 thread/request、完整 owner digest 与文本摘要；unknown 不可重放，同一 request 只能读既有结果，且不能跨 stop/send 重用。没有 Python/Gateway 或其他目标回退。

本切片仅接通 typed backend/adaptor，不修改原版 HTML/CSS、卡片或页面。当前 Tauri 页面没有 WSL 聊天编辑器，故不宣称用户可见发送已经完成；以后只能接入既有视图，不能另做迁移专属界面。

## Existing decisions reviewed

- [WSL helper 路由](../architecture/2026-12-18-rust-wsl-readonly-helper-routing.md)：保留登记 HostId 与独立 WSL transport。
- [WSL 精确停止](2026-12-19-rust-wsl-codex-stop.md)：沿用 helper owner 核验与不可重放回执。
- [Tauri WSL observe/stop](2026-12-22-rust-tauri-wsl-codex-observe-stop.md)：继续被动观察、已加载 thread 和 distro 检查；helper 协议 v7 取代 v6。
- [WSL 会话与分页历史](2026-12-22-rust-tauri-wsl-codex-sessions-history.md)：不自动恢复会话，严格使用 HostId/thread。
- [桌面命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)：不新增 Gateway、socket 或后台服务。

## Alternatives considered

- **直接拼接 WSL shell 命令** — 绕开已核验 owner 与 typed helper，拒绝。
- **恢复未加载 thread 后发送** — 会激活会话并扩大写入语义，只允许已有 loaded thread。
- **超时后换 UUID 重试** — native turn/start 可能已接受，未知结果不重放。
- **新增 WSL 专用迁移卡片** — 会造成 UI 偏离原桌面页；当前仅接后台契约。

## Consequences

helper/transport 支持既有 idle WSL thread 的纯文本发送，并以目标/文本绑定 receipt 避免重复写入。[CLI 创建](2026-12-20-rust-tauri-codex-session-create.md)在 v8 引入创建请求。当前[助手协议](../architecture/2026-12-21-tauri-managed-ssh-helper.md)为 v13，沿用发送与停止的回执隔离。Windows 包需携带匹配的助手。当前 UI 没有可见发送入口，真实 WSL、真实发送及安装包现场验证未完成；被动 distro 检查到 helper launch 仍有竞态，未知结果必须核对同一 request。

## Verification

- Windows native `cargo test --locked --offline -p bridge-remote -p bridge-transport -p bridge-desktop -p bridge-gateway`：252 项通过；六 crate strict Clippy 无告警，MSVC tests target check 通过。`Query::Send` 同时拒绝超出 frame budget、NUL 或其他不允许控制字符的正文，文本失败发生在 send writer 调用前。
- Linux ext4 `bash scripts/cargo-linux.sh test --locked --offline -p bridge-remote -p bridge-transport -p bridge-desktop -p bridge-gateway`：254 项通过（desktop 103、gateway 106+2、remote 9+stdio 1、transport 33）；六 crate Linux strict Clippy 无告警。
- `node --test tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/rust-tauri-zcode-original-ui-bridge.test.cjs tests/rust-tauri-wsl-codex-send.test.cjs`：128/128 通过；`npm run verify-notes` 校验 628 篇笔记。
- Linux x64 release helper manifest v1 导出成功，helper version `0.1.1`、SHA-256 `2c53bff7b1133d2b3cc9d49e1afd10bb46776fb8524f8b176fcd9063e52386d4`。协议/fixture 通过不代替真实 WSL 写入。
- Windows candidate ZIP 与隔离安装/崩溃恢复/幂等/回滚合成事务通过；v7 helper 已随产品版本 2.2.3 安装，事务 `.local/windows-preview/20261223-032953-766/record.json`。ZIP SHA-256 `9848480b9de8c51a856d73d57e284c6a952fe5cbaa08ad15dd868908b23b6512`，安装 EXE SHA-256 `2ecb26fc7b430c6e924a9afe471d4dcc1466762a6472488accb47daf5e03e30b`；启动 PID 53932 窗口响应正常且无 TCP listener。没有真实 WSL target/session/send UI，也没有发送真实消息。
- 未运行真实 distro/Codex thread、未发送真实消息、未连接 Python Gateway。
