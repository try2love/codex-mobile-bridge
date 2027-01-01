# Codex CLI 接入边界

## Linux CLI 网关

Linux 的 `bridge-cli` 提供手机与 Web 工作台。校验并解压对应架构的发行包后，从仓库根目录执行 `./start-linux.sh --cli`。退出交互控制台后，网关继续运行。再次执行同一命令接管控制台，按 S、Y 确认停服。详见 [Linux 启动与接入](linux-rust.md)。

查看 Codex 历史、翻页和接收通知只使用已有资料。点击“继续”后，网关按原主机、配置目录、执行者、provider 和工作目录核验可用操作。每次发送、停止和审批都属于指定会话，回执不明时请在原客户端核对。SSH 读取需要确认部署与当前版本匹配的助手。

## Tauri 桌面

桌面加载原版控制台，关闭主窗即退出。Windows 的 `codexSessionResume({thread, activate: true})` 按索引来源选择连接。Desktop 使用原 App 已加载的 Hosted 线程，CLI 和 IDE 通过原生 `app-server-control.sock` 连接。`codexSessionSend`、`codexSessionStop` 和审批操作分别检查执行者、回合和请求归属。WSL 入口只接受本机登记的目标。见 [Windows 控制台](windows-rust.md) 和 [WSL 会话](wsl-codex.md)。

运行时只采用当前原生协议。桌面使用本机命令，手机与 Web 的 HTTP、SSE 和 WebSocket 服务由 Linux 网关承接。详见[运行链切换](../.agents/notes/implemented/process/2026-12-30-rust-runtime-cutover.md)、[被动观察](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-passive-observation.md)及[显式恢复和写入](../.agents/notes/implemented/architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)。

## Claude CLI

Linux 网关默认只读展示已保存的 Claude Code CLI 历史。需要本机控制时，用 `CMB_CLAUDE_CLI_CONTROL=1 bridge-cli` 启动服务，在已登录的回环管理页明确继续或创建聊天。SSH 历史保留独立的只读范围。详见 [Linux Claude Code 接入](linux-rust.md)。

## English

### Linux CLI gateway

Verify the package for your architecture, extract it and run `./start-linux.sh --cli` from the repository root. Closing the console leaves the Linux gateway running. Run the command again to reattach, then press S and Y to confirm shutdown. [Linux guide](linux-rust.md)

Opening saved Codex history, paging and receiving notifications are passive. Choose Continue to verify the original host, profile, owner, provider and working directory before writing. Sending, stopping a turn and responding to a request each require their own target. Check the original client if delivery is uncertain. SSH reads require a confirmed deployment of the current helper.

### Tauri desktop

Tauri loads the original console and exits when its main window closes. On Windows, `codexSessionResume({thread, activate: true})` uses the source recorded in the Codex index. Desktop sessions attach to the existing Hosted App writer. CLI and IDE sessions use the native control socket. Send, stop and approval commands recheck the live owner, turn and request. WSL actions require an enabled local registration. [Windows guide](windows-rust.md) · [WSL guide](wsl-codex.md)

The desktop uses local commands. Linux `bridge-cli` serves the mobile and web clients over HTTP, SSE and WebSocket. AI clients must expose their current native contracts. [Runtime decision](../.agents/notes/implemented/process/2026-12-30-rust-runtime-cutover.md) · [Current protocols](../.agents/notes/implemented/simplification/2026-12-28-current-ai-protocols.md)

### Claude CLI

The Linux gateway opens saved Claude Code CLI history read-only by default. For local control, start the service with `CMB_CLAUDE_CLI_CONTROL=1 bridge-cli` and explicitly continue or create a chat on the authenticated loopback management page. Claude history over SSH stays read-only. [Linux guide](linux-rust.md)
