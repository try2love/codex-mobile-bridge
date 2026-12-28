# Codex CLI 接入边界

## Python Gateway：仅只读历史

迁移期间 Python Gateway 曾直接连接 Codex CLI，并提供恢复、发送、审批、停止、模型/Skill 设置、Goal、会话创建和 SSH/WSL 接入。这些 Direct Codex 会话能力现已退役。Python Gateway 只读展示本地已保存的 CLI 历史；列表、分页、打开聊天和历史刷新不启动 daemon、不建立 app-server 连接、不检查活动 owner，也不修改原会话。旧 Direct Codex 连接及写入 URL 不再提供兼容响应，访问返回通用 `404`；不会回退到 Python runtime 或转发到 Rust。

本机、SSH、WSL 和独立 Codex 配置均不通过 Python Gateway 连接或写入 Direct Codex 会话。CLI 历史中的归档、删除、原生组织、模型目录等操作也不开放；来源标记只描述历史记录来源，不表示当前运行时连接状态。Hosted Codex App/IDE、Claude 和应用管理中的 WSL 扫描/账号操作属于不同通路，不由本决定退役。

## Rust/Tauri 预览

Rust/Tauri 与旧 Python Gateway 实现相互隔离，不调用 Python 代行，也不迁移旧 Python Direct 连接。Windows、macOS 和 Linux Tauri 桌面只提供本机命令，不链接或运行 Bridge Gateway、不绑定 HTTP，也不创建 Bridge 管理用命名管道或 Unix socket；退出桌面程序即结束整个程序。Tauri 本机命令现支持显式 `codexSessionResume({thread,activate:true})`、纯文本/Skill `codexSessionSend`、精确 turn `codexSessionStop`，以及已恢复会话的安全审批读取/回应；写入前重新核验现有 Codex owner，未知回执不自动重放，未显式恢复的会话不会被隐式唤醒。只有 Linux `bridge-cli` 提供可在交互界面退出后继续运行的 Gateway 服务。Codex 原生 `app-server-control.sock` 是连接既有 Codex owner 的客户端协议端点，不是 Bridge 管理通道。Windows x64 桌面的本机会话读取和 live 控制范围与验收限制见 [Windows Rust 预览说明](windows-rust.md)。该说明按实际代码和验证记录划分能力；Rust 的桌面预览、Linux CLI 和 macOS 构建状态不能互相替代。超出明确支持范围时请求失败关闭，不回退 Python。

Rust 连接边界与测试证据见[被动运行时观察](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-passive-observation.md)、[显式恢复和写入](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)及[Python Direct Codex 退役决定](../.agents/notes/implemented/simplification/2026-12-18-python-direct-codex-gateway-retirement.md)。

## Claude CLI

Claude CLI 的账号配置、历史和受支持的本机/SSH 项目聊天与 Codex Direct 接入分开。Python Gateway 保留其独立 Claude 功能；从已有项目创建 Claude Code CLI 聊天不等于接管任意正在其他终端运行的进程。实际能力以当前 Claude 接入实现和平台验证为准。

## English

### Python Gateway: saved history only

The Python Gateway previously connected directly to Codex CLI and exposed resume, send, approvals, stop, model/Skill settings, Goals, chat creation and SSH/WSL access. These Direct Codex session capabilities are retired. The Python Gateway only displays saved local CLI history; listing, paging, opening a chat and refreshing history do not start a daemon, connect to app-server, probe a live owner or mutate the original session. Legacy Direct Codex connection and write URLs have no compatibility response and return a generic `404`; they do not connect, start, or forward requests to either the old Python runtime or Rust.

Python Gateway does not connect to or write Direct Codex sessions on local, SSH, WSL or independent Codex configurations. Archive, delete, native organization and model-catalog actions for CLI history are also unavailable. A source badge identifies the saved record; it does not indicate a live runtime connection. Hosted Codex App/IDE, Claude and WSL distribution/account management use separate paths and are outside this retirement.

### Rust/Tauri preview

The Rust/Tauri client is isolated from the legacy Python Gateway, does not delegate to Python, and does not migrate its old Direct connection. Tauri desktops provide local commands only: they do not link or run the Bridge Gateway, bind HTTP, or create Bridge management named pipes or Unix sockets; exiting the desktop ends the whole program. The local command host now exposes explicit `codexSessionResume({thread,activate:true})`, text/Skill `codexSessionSend`, exact-turn `codexSessionStop`, and safe approval listing/responding for an attached live session; each write revalidates the existing Codex owner, keeps Journal receipts, and never automatically replays an unknown result or implicitly wakes an unresumed thread. Only Linux `bridge-cli` provides a Gateway service that can continue after its interactive console exits. Codex's native `app-server-control.sock` is a client protocol endpoint for an existing Codex owner, not Bridge management IPC. Local session-read and live-control scope plus verification limits for the Windows x64 desktop are documented in the [Windows Rust preview guide](windows-rust.md). Desktop preview, Linux CLI and macOS build status are not interchangeable. Unsupported requests fail closed without falling back to Python.

See the [passive runtime observation](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-passive-observation.md), [explicit resume and writes](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md), and [Python Direct Codex retirement decision](../.agents/notes/implemented/simplification/2026-12-18-python-direct-codex-gateway-retirement.md).

### Claude CLI

Claude CLI account configuration, history and supported local/SSH project chats are separate from Direct Codex access. The Python Gateway retains its independent Claude functionality. Creating a Claude Code CLI chat from an existing project does not claim control of an arbitrary process running in another terminal. Check the current Claude implementation and platform verification for supported actions.
