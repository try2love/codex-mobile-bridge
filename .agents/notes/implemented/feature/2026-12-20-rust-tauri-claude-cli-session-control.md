# Agent Note: Tauri 本机 Claude CLI 会话显式控制

Status: implemented

## Problem

Rust Tauri 需要把本机 Claude CLI 的恢复、发送、停止与 owner 归属从 Python `ClaudeCli` 迁出。直接把历史详情变成可写会混淆只读文件与 live native owner，也可能在账户、cwd、权限模式或旧进程变化后恢复错误会话。

## Decision

[Windows Claude Desktop](./2026-12-29-windows-claude-desktop-control.md)和本机 CLI 共用提问校验与持久回执。前者通过独立的会话标识与签名连接派发，无法使用 CLI 的进程代次。

`claudeSessionStatus` 用会话编号和代次读取当前历史版本、改名与压缩能力、最近一次手动压缩的确认结果。`claudeSessionCompact` 要求该代次、当前历史版本和独立操作号。执行者只接受[当前内置命令和原生完成事件](2026-11-01-native-context-and-background-controls.md)。被动历史读取始终只提供保存的内容与测量值。

本机 Claude Code CLI 的 Tauri 链路要求用户先打开新鲜详情并显式 Resume，再发送单条纯文本或精确 Stop。`bridge-claude` 负责 profile/session 身份核验、Claude stream-JSON 子进程协议和进程代次；`bridge-desktop` 只提供类型化 Tauri 命令与 provider-scoped 状态事件。命令由[原版桌面适配器](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)转发。列表和历史读取保持被动，任何发送都不隐式恢复。

详情响应在顶层提供可选 `profileIdentity` 与不透明 `sessionGuard`；只有凭据文件或显式认证环境可核验时才生成 profile identity，否则 Resume capability 为 false。identity 摘要覆盖规范化 profile 路径、设置/凭据内容摘要和认证环境摘要，不返回凭据或路径。session guard 绑定原生 UUID、历史文件戳、cwd、model、权限模式与归档状态。显式恢复需要有效的 capability 和两个 guard，调用方原样提交 `claudeSessionResume({id,profileIdentity,sessionGuard,operationId})`；`operationId` 每次显式操作生成新 UUID，不自动重放未知结果。不把 `origin` 推断成身份，也不自行生成 guard。binary、profile、cwd 和原生 UUID 均由 Rust 从当前环境与保存记录解析。恢复前再次核对配置来源、有效认证身份、归档完整性、权限模式、cwd 身份及已有会话是否关闭。

Resume 在首条输入前发送 `initialize`，核对响应请求 ID、子进程 PID、权限模式、空闲状态及原生注册记录中的代次、session UUID 和 cwd，成功才返回 `ready`。若 CLI 先发 `system/init` 则直接核验身份，延迟到达的初始化事件也须匹配同一会话。`bridge:claude-live` 事件使用 `{sessionUuid,ownerGeneration,status}`，runtime 状态为 `idle`、`running`、`approvalRequired`、`interrupting`、`interrupted`、`closing`、`exited` 或 `failed`。session UUID、owner generation 和 operation id 都是规范 UUID 字符串。调用方只有在 UUID 与 owner generation 匹配新鲜详情 与当前 owner 后才接受事件，丢弃其他 session 或旧代次事件；Send 只在匹配 owner 状态为 `idle` 时开放。每条发送只允许纯文本且调用 `claudeSessionSend({id,ownerGeneration,operationId,text})`；停止调用 `claudeSessionStop({id,ownerGeneration,operationId})`。操作先登记持久回执再写入 stdin；send/stop 响应还须回显 operation id、session UUID 与 owner generation。已提交或结果不明的 operation id 永不再发。调用方须保留未知结果的原操作标识。停止只向当前匹配 generation 的 Bridge-owned CLI 发送原生 interrupt；不按 session id 或普通 PID 杀死外部/共享 Claude 进程。退出 Tauri 时释放其 live owner，不留下 Bridge 子进程或服务。

`bridge-claude` 用 Tokio 管理 bounded command/event queue、超时和 Claude CLI 子进程。runtime 只启动经 canonicalize 的文件；Windows 的 `claude.cmd`/`claude.ps1` 只用于定位同目录 npm 包内的 `bin/claude.exe`，不经 `cmd.exe` 或 PowerShell 执行 shim。Resume 将已验证的 profile、cwd、权限模式和原生 UUID传入运行时，并绑定 executable metadata digest，防止核验后目标被替换。operation UUID 只作为 SQLite 回执和进程内去重键，不进入 Claude wire；原生 interrupt 使用独立 request UUID。`bridge-platform` 只读核验 profile `sessions/` registry 中其他 Claude writer 的进程代次；停止操作只向本 runtime 持有的 child 发送。

### 工具审批与提问

`claudeSessionApprovals({id,ownerGeneration})` 向已确认的本机 CLI 读取当前操作的 `can_use_tool`。原生请求号只在该进程的控制循环内使用。每项签发一次性 UUID，主窗口按需取工具、输入和是否需要回答。状态事件只携带会话、代次和状态。单进程最多保留 16 个待办和 4096 个已见请求号。取消、回合结束和确认中断清除相应待办，同一进程再次使用旧原生请求号时结束控制。

`claudeSessionRespond({id,ownerGeneration,operationId,response})` 的 `response` 只接收 `requestId`、`decision` 和可选 `answers`。`accept` 原样回送当前请求的工具输入，`decline` 只拒绝这次操作。`AskUserQuestion` 沿用[提问预检](../bug-fix/2026-11-17-claude-question-preflight.md)，按问题 ID 或原文精确匹配所有回答，以问题原文为键拼合多选值。输入超过 64 KiB 或损坏时仍能拒绝。子进程再核验配置、程序和会话登记后才消费请求，随后向标准输入写一次。

SQLite 旧表的 `kind` 有固定约束。打开时在同一事务中扩充 `respond` 并复制所有旧操作和结果，保留 `(session,operation)` 唯一键。新回执绑定会话、进程代次、目录身份、会话 guard 及决定摘要。`accepted` 表示标准输入写入并刷新成功。预检拒绝登记 `rejected`，结果未知保留 `unknown`。同一次操作换答案被拒绝，新操作号也无法重复消费旧请求。

权限边界见[桌面命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)。[Linux CLI 本机控制](2026-12-28-rust-linux-claude-session-control.md)另由服务启动环境授权，登录、执行者和回执独立。SSH 和 WSL 历史保持只读。

## 当场审计

- [Tauri 本机 Claude CLI 只读历史](../../implemented/feature/2026-12-20-rust-tauri-claude-readonly-history.md)持有稳定 ID、只读分页与不接受 profile/path 参数的约束；本提案只增加显式 local CLI control，不改动历史协议。
- [复用现有桌面界面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)明确本篇 Rust session-control 后端未接入新增 Overview 控件。
- [Rust Claude CLI 只读历史](../../implemented/feature/2026-12-19-rust-claude-readonly-history.md)的独立 provider/file reader 边界继续成立；不会把 Claude 冒充 Codex `Source`，也不让 Provider 依赖 Tauri。
- 本机 Claude session 切片仍不复用 SSH 远端运行时；当前 Codex 受管 SSH 只读链路与 helper 部署边界见[Tauri SSH helper 读取架构](../architecture/2026-12-21-tauri-managed-ssh-helper.md)。
- Python 行为契约见 `bridge/clients/claude/cli_session.py` 的 `resume`、`send`、`stop`、`close` 路径，以及 `tests/test_claude_cli.py`、`tests/test_claude_controls.py`、`tests/test_claude_session.py` 和 `tests/test_claude_reconnect.py`。它们只作对照，不能代替 Rust fake-CLI 或真实 Windows 验收。

## Alternatives considered

复用原生请求号并由页面交回工具输入可以减少状态维护，但页面可能将一个已确认的操作改为另一个操作，旧回复还可能命中新进程的同名请求。把工具参数保存在当前子进程控制循环内，仅允许从外部选择一次决定，提问另行核对每个答案。

- **继续保持只读** — 最安全且改动最小，但会把核心 Claude CLI 会话写入继续留在 Python，无法推进运行时替换，因此不作为迁移终点。
- **通过旧 Python/Gateway 控制** — 快速保留旧功能，但违反新客户端不得调用 Python 代行且重新引入已移除的桌面 Gateway，因此拒绝。
- **经 cmd.exe 或 PowerShell 执行 Windows shim** — 可直接复用 PATH 中的 `claude.cmd`/`claude.ps1`，但引入 shell quoting、参数歧义与注入风险；改为只解析同目录 npm 包的 native `claude.exe` 并直接启动。
- **复用 Codex app-server 进程协议** — 可复用部分 reader/writer，但 Claude stream-JSON、session identity 与 permission handshake 不同；只复用通用进程监督思想，不共用 provider wire protocol。

## Consequences

- **收益**：Tauri 直接以类型化命令控制本机 Claude CLI，不启动 Bridge Gateway、不建立管理 IPC；历史读写分离，身份或会话来源不确定时 fail closed，未知写入不自动重放。
- 桌面审批只针对本机当前执行者，原版桌面没有独立聊天审批页。进程退出后旧请求失效。模型目录、问答和普通工具各有不同的原生回包，协议变化需要分别验证。
- **重访信号**：Claude CLI stream-JSON、resume 或 interrupt 协议变化；Windows shim 布局变化；平台进程退出不能可靠结束 owner child；或安全认证来源迁移到无法摘要核验的密钥链时，必须重新评估对应契约。

## Verification

- `cargo test --locked -p bridge-claude -p bridge-storage -p bridge-desktop`：99 passed、1 ignored；含 Windows npm shim 解析 fake test、Claude runtime 握手/发送/停止/owner 清理、存储回执与 Tauri DTO 测试。
- `pending_tools_follow_cancellation_owner_interrupt_and_single_consumption` 在独立子进程中验证并行待办、撤销、允许、拒绝、精确中断和重复提交。`claude_approval_migration_preserves_unknown_and_settled_operations` 以旧表验证升级和重开。
- `node scripts/check-rust-boundaries.cjs`：12 个 workspace package 通过；`bridge-desktop` 不链接 Gateway，`bridge-claude` 的 Tokio 仅用于 provider 子进程及 bounded stdio runtime。
- `desktop::tests::claude_native::isolated_claude_creation_and_resume` 使用独立配置与回环模拟上游。在 WSL Debian 的 Claude Code 2.1.358 中，恢复后触发原生 `AskUserQuestion`，验证少答、同号改答和过期代次被拒绝，并发提交后上游收到选定答案，任务回到空闲。Windows 原生结果与安装包界面交互分别核验。

## Related decisions

- [受管 SSH 与 WSL 的显式继续](2026-12-28-tauri-claude-remote-control.md)由目标助手核验当地登录、进程登记和原始项目，复用相同原生控制协议。
- [Tauri 本机 Claude CLI 模型目录](2026-12-20-rust-tauri-claude-model-catalog.md)约束当前执行者的目录读取、模型切换、思考强度和权限漂移处理。
- [Tauri 本机 Claude CLI 新建会话](2026-12-21-rust-tauri-claude-session-create.md)独立扩展了本篇明确排除的新建路径；它复用同一 profile、进程所有权、回执与桌面退出边界，不改变既有 resume/send/stop 契约。
