# Agent Note: Rust Claude CLI 只读历史

Status: implemented

## 问题

当前 Rust 网关只拥有 Codex provider 和 `/api/sessions` 路由。Windows 上的 Claude Code CLI 已把关闭会话持久化为 Claude profile 下的项目 JSONL 文件，但这些记录不能安全地映射为 Codex 的 `domain::Source`、UUID 会话或 Codex owner。若把 Claude 文件直接塞进 Codex `Library`，会误报来源、引入错误的恢复能力，并让 UI 误以为可以发送。

## 决定

`bridge-claude` 从当前用户选择的 CLI 目录读取项目 JSONL 和[已核验的归档](2026-12-19-rust-claude-archived-history.md)。`bridge-domain::claude` 提供跨进程的只读会话、消息和同步行。会话 ID 采用 `claude:<profile-origin>:<native UUID>`。普通文件用禁止跟随链接的方式打开，记录显式包含的会话标识必须与文件 UUID 相符。旧记录可以缺少此字段。

Linux CLI 网关在登录后沿用 Claude 的三个读取入口。

保存文件层只返回只读记录。Linux 服务显式启用[本机 Claude 控制](2026-12-28-rust-linux-claude-session-control.md)时，回环详情和同步可另附当前登录的继续条件或已持有的原生进程状态。列表、SSH 和仅有保存历史的入口沿用下述权限。

* `GET /api/desktop-sessions/claude/list` 只读本机和主机登记。打开列表后以 `host=<HostId>` 分别请求已登记主机。
* `GET /api/desktop-sessions/claude/detail?sessionId=...` 按来源取文本及历史游标。
* `GET /api/desktop-sessions/claude/sync?sessionId=...` 按相同来源取时间线和分块正文。续扫发现版本变化时重置。

读取最新一页时，原生进程可能正追加消息或退出标记。详情和同步从同一文件句柄读取摘要与正文。若文件版本在读取期间变化，只在活动记录原地增长、重新解析的来源与打开的文件仍一致时从头重读一次，按新版本生成会话摘要和游标。续页、归档、目录项替换和权限错误直接按原失败路径处理。[控制摘要](2026-12-28-tauri-claude-remote-control.md)复用文件核验和有界重读，执行命令仍需独立核验原执行者及历史版本。

`historyLimit` 和 `historyBefore` 只影响 detail 的只读历史窗口；默认窗口保持桌面 UI 现有契约。Codex `/api/sessions` 和 `domain::Source` 不变。

## 边界

* Windows 优先，但路径解析使用 `CLAUDE_CONFIG_DIR`、`USERPROFILE`/`HOME`，不把平台逻辑泄漏到 domain。
* 本机只读当前环境选定的默认 profile。SSH 通过[受管主机](2026-10-14-ssh-claude-code.md)精确匹配来源摘要。两者都拒绝其他 `entry`。
* 只接受 `<profile>/projects/*/<uuid>.jsonl` 普通文件，拒绝符号链接和目录逃逸。
* 游标包含 profile origin、native id、文件 size/mtime/offset；文件追加、截断或替换后拒绝旧游标，调用者必须重新读取。
* 只把 user/assistant 文本事件投影为 `messages`/`turns`，忽略 sidechain、synthetic 和工具原始 payload；`capabilities` 明确全部写操作为 false。

## 验收

* Rust 单测覆盖项目发现、摘要、历史分页、游标失效、非法 UUID/路径和普通文件安全边界。
* Gateway 路由测试确认 Claude 响应含 `backend: cli`、`provider: claude`、`readOnly: true`，且不会出现在 Codex `/api/sessions`。
* 只读 cold detail 不启动任何子进程；未配置 Claude profile 时返回空列表/明确不可用状态，不读取真实用户会话作为测试输入。

## 实施与验证

* `rust/claude` 提供独立 `ClaudeCliStore`，仅扫描普通项目 JSONL，使用 `claude:<origin>:<native UUID>` ID 和绑定文件版本的 opaque cursor；历史页只读取文件尾部最多 4 MiB，摘要逐行读取并限制单行大小；sidechain、synthetic/meta 和无文本工具事件不进入聊天消息页；所有 capability 与 access 写操作均为 false。
* Gateway 提供受认证保护的 Claude list/detail GET 路由，并在 `/api/clients` 公布 `historyAvailable`/`cliAvailable` 的只读 Claude 入口；Codex `/api/sessions` 不混入 Claude 记录。
* `bash scripts/cargo-linux.sh test --locked -p bridge-claude -p bridge-gateway --lib`：`bridge-claude` 5 项通过，Gateway 94 项通过；新增测试覆盖大日志尾部读取、sidechain/工具过滤、文件变更游标拒绝、认证、只读字段和 provider 隔离。
* `bash scripts/cargo-linux.sh clippy --locked -p bridge-claude -p bridge-gateway --lib -- -D warnings`、`cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs` 通过。测试使用临时 fixture，不启动 Claude CLI，不读取真实用户 profile。
* Linux 助手测试 `one_shot_reader_binds_profile_target_and_cursor_without_writers` 在空 PATH 下核验目录替换、续页失效、错误 UUID 和目标、写请求拒绝及私有字段过滤。Windows 命令覆盖见[Tauri 按来源读取](2026-12-20-rust-tauri-claude-readonly-history.md)。

## 后果与边界

网关将本机扫描放入阻塞线程池。远端使用独立短命助手，读取受限时和共享并发上限约束。只有本机入口能参与原有项目路径及通知核验。远端会话使用独立的完整 ID 做缓存隔离，网关从每次请求的当前登记解析目标。Claude Desktop 和 Cowork 另行验收。

## 备选方案

让网页在退出后忽略短时服务错误能减少测试失败，却会掩盖真实的权限错误，桌面和远端读取也无法区分正常追加与路径替换。由保存记录层核对打开的文件和最新目录项可以限定重读范围。

1. 将 Claude 伪装成 `bridge_domain::Session`：拒绝，因 `Source` 只表示 Codex Desktop/CLI/IDE，且 UUID/owner 语义错误。
2. 在 gateway 中复制 Python `DesktopSessions` 大类：拒绝，重新制造跨 provider 巨型管理器。
3. 让 Tauri 直接解析 JSONL：拒绝，桌面层会承担存储、游标和安全边界；provider 适配应留在 Rust backend。

