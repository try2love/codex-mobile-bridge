# Agent Note: Tauri 本机 Claude CLI 新建会话

Status: implemented

## Problem

旧版用 Python `ClaudeCli` 管理新建会话和首条消息。Tauri 的本机命令宿主要在原生会话还没有历史时核验归属，并在用户重复提交或窗口退出后识别同一次操作。直接用一次性 CLI 发送后再恢复会引入两个 owner 生命周期，首条消息超时后重发还可能产生重复请求。

## Decision

两个宿主共用模型选择校验、账户和原生登记复核，以及按首条消息 UUID 等待历史落盘的逻辑。桌面选择本机目录，[Linux CLI 网关](2026-12-28-rust-linux-claude-session-control.md)按登录核验已知项目键。控制权由各自的进程表和回执授予。

[受管 SSH 与 WSL](2026-12-28-tauri-claude-remote-control.md)由目标主机助手复用本机原生创建。桌面选择同来源的项目历史，助手核验目录并在目标主机启动原生程序，控制通道全程使用新会话的远端编号。

`claudeSessionCreate` 接受操作 UUID、明确选择的 cwd、首条纯文本及可选的[模型选择](../../implemented/feature/2026-11-04-shared-creation-model-selection.md)。profile、认证来源、可执行文件及原生权限由 Rust 根据本机环境核验。[原版桌面适配器](../../implemented/simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)转发命令。

`claudeSessionCreationModels` 仅复用当前进程中同一配置、可执行文件和项目目录下已有的脱敏目录。没有可复用目录时允许用户明确手填。目录身份属于派发前置条件，所选模型和思考强度进入回执摘要。首次发送前用原生 `get_settings` 确认选择，拒绝已过期的目录和未生效的强度。

Windows Claude Code 2.1.358 在第一次输入后才发 `system/init`。创建与[显式恢复](../../implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)在第一条消息前经 `initialize` 和 profile 的 `sessions/<pid>.json` 联合核对请求 ID、子进程代次、session UUID、目录对象、权限和空闲状态。先区分外部 writer 和自己刚启动的唯一 child。首条消息后到达的初始化事件仍要复核。直接试发用户消息来获得握手会在归属核验前触发真实推理。

新建使用 Rust stream-JSON runtime 与 `--session-id`，先核验注册记录中的 session UUID 和 cwd 的稳定目录对象身份，再把该 runtime 登记为 Tauri 自有 owner。Windows 使用受验句柄的卷序号与文件索引比对 cwd，不要求 `canonicalize()` 产出相同长短路径字符串；session 展示仍保留原生历史中的 cwd。重验 profile 与可执行文件身份后只发送一次首条消息；扫描原生历史，确认包含本次消息 UUID 且 cwd/profile 匹配后，才报告创建完成。首条消息的结果不明时不自动重放，UI 保留 operation UUID 并引导用户检查历史。

创建回执复用 `Journal` 的通用创建预约表，操作 UUID 同时作为生成的原生 session UUID，使进程重启或响应丢失后仍能查询同一历史目标。既有 pending 记录返回 unknown 而不再启动；已完成记录只返回相同会话，不重新发送。回执绑定 cwd、消息摘要、profile identity 与可执行文件身份，不保存明文消息或认证数据。 计算绑定时允许存在相同会话，只有首次预约成功的请求才检查 UUID 尚未使用。否则已创建的历史会阻断回执查询。

本切片仅支持本机 Claude Code CLI；不扩展 Claude Desktop/Cowork、SSH、WSL、权限选择、项目文件附件、审批回复、账号写入或账号切换。它继续服从[Tauri 桌面本机命令宿主决定](../../implemented/architecture/2026-12-20-rust-desktop-command-host.md)：不增加 Bridge Gateway、HTTP listener、命名管道、Unix socket、Python fallback 或脱离 Tauri 生命周期的服务。

## Alternatives considered

- **保持 Claude 只读与显式恢复** — 安全而简单，但会让本机新会话创建继续依赖 Python，不能完成当前 Rust 迁移目标。
- **一次性 CLI 创建后再 Resume** — 可复用现有恢复入口，但创建消息后还要关闭或接管另一个 CLI owner，增加窗口并发与结果不明时重复启动的风险。
- **请求失败后创建新 UUID 重试** — 操作简单，但旧进程可能已写入消息，重试会复制会话或首条消息；不允许自动执行。
- **调用旧 Python/Gateway** — 最大程度复用行为，却违反 Tauri 无 Gateway 和无 Python fallback 的运行边界。

## Testing

Windows x64 与 WSL Debian x64 使用 Claude Code 2.1.358、临时配置和本机模拟 Messages 服务运行 `cargo test --locked -p bridge-desktop isolated_claude_creation_and_resume -- --ignored`，Debian 经 `scripts/cargo-linux.sh` 执行。夹具经桌面 action 校验手填模型实际进入首条请求，拒绝过期目录、未生效的强度和跨项目目录复用。并发提交、替换正文或模型、关闭后读取回执和显式恢复总共只产生两次推理请求，分别对应创建和恢复后的新消息。真实上游服务、已安装程序内的交互及 macOS 另行验收。

## Consequences

创建与继续共用同一原生进程。首条消息前若初始化、身份或设置核验失败，关闭本次子进程并释放未派发的预约。模型目录取自同一范围内空闲进程的握手结果，多个目录不一致时拒绝选择。回执只绑定模型意图，目录缓存变化不会阻断已完成的回执读取。

原生 JSONL 可在读取期间追加首条回复。只有历史版本变化或记录尚未出现时才重新读取，逐次重验资料、目录和消息归属，最长等候 20 秒。写入可能已发生后，核验失败或超时返回 `unknown`，保留原回执以防重发。
