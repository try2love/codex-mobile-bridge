# Agent Note: Tauri 受管 SSH helper 部署与只读接入

Status: implemented

## Problem

Windows Tauri 目前只列出 Codex 已登记的 SSH HostId；旧 Python Gateway 退役后，桌面没有远端会话只读能力。Linux `bridge-cli` 保持唯一 Gateway 服务入口，不能为恢复桌面 SSH 而把 HTTP Gateway、named pipe 或 Unix socket 带回 Tauri。现有 `bridge-transport::Remote` 已有严格 HostId 上游所需的版本化 stdio 读取协议，但 Windows 包缺少 helper 资源、Tauri 不调用 transport，也没有显式部署确认。首次部署或升级若自动上传，可能在用户未确认时改写远端用户目录；仅验证 SHA-256 也不能单独证明发布来源。

## Decision

Windows Tauri 通过受管 `hostId` 执行远端读取。每次操作都从当前受信 Codex home 的唯一登记重新解析 alias；Tauri 前端不得提交 SSH alias、命令、远端路径、凭据或 helper 路径。远端操作继续使用现有严格 OpenSSH 选项与 v15 typed stdio helper，不建立 Bridge 管理通道或常驻远端服务。列表、历史页、模型目录和 observe 共享四个同步读取槽位；满载时立即失败，不排入无界队列。每个 transport call 都有阶段性超时，取消任务会丢弃/终止 SSH 子进程。

协议 v9 增加 [Claude 保存历史](../feature/2026-12-20-rust-tauri-claude-readonly-history.md)。SSH 和 WSL 都在独立只读模式接受 `ClaudeRead`，校验来源摘要、会话身份、类型、页界限和能力。普通 Codex 模式拒绝该查询。Windows 经 WSL 和回环 OpenSSH 复测读取、CLI 新建与回执通过。

协议 v11 将[远端 Claude 控制](../feature/2026-12-28-tauri-claude-remote-control.md)的会话标题、当前模型、思考强度、目录身份与手动压缩回执纳入类型校验。

当前修订 16 同时提供[Claude Skill 选择](../feature/2026-12-29-rust-claude-skills.md)、[保存的 Codex 子智能体](../feature/2026-12-28-rust-codex-subagent-history.md)和[已保存文件补丁](../../implemented/feature/2026-12-29-rust-codex-recorded-file-review.md)的类型化读取。助手核验派生关系、签名历史游标和文件序号，握手只接受 v15。主机登记与随包摘要仍须逐次匹配。独立 Claude 只读模式继续拒绝 Codex 和控制请求。

修订 16 的 [SSH 交互终端](../feature/2026-12-29-rust-ssh-workbench-terminal.md)属于 Linux CLI 本机管理入口的独立授权，不改变 Tauri 的命令宿主边界，也不把历史读取通道升级成终端权限。

Windows 安装包从同一 Rust 客户端构建工作流产生的 Linux x64 helper artifact 取得 `bridge-remote` 与 manifest，并在打包及运行时分别校验确切路径、平台、架构、版本、大小和 SHA-256。此摘要证明内容一致，不被表述为发布者签名；预览部署只使用可追溯到当前构建提交的包内 artifact。发布签名/attestation 闭环另行完成前，不从任意 URL 下载 helper，也不把本地摘要当作可信来源证明。

读取发现、历史分页和状态观察只复用已安装且匹配版本/摘要的 helper，不隐式安装。helper 缺失或版本变化时，Tauri 在 Rust handler 中显示原生警告对话框，列出目标 HostId、显示名、SSH alias、目标用户目录、版本和完整摘要；控制字符与 Unicode 格式字符（包括双向控制符）在对话框中转义。handler 将 canonical Codex home、完整受管 Host 快照、helper 版本与摘要绑定为十分钟有效的一次性待确认记录；原生窗口使用 `OkCancelCustom` 与 `show_with_result`，只有与主按钮文字完全匹配的 `Custom` 结果才允许部署。关闭窗口、Esc、取消和模糊的布尔结果一律结束请求。安装前重新解析当前 home 和 HostId，并要求 hostId/alias/displayName 与 helper 版本/摘要仍与确认快照完全一致；任何变化、过期、缺少记录或重复消费都失败关闭并要求重新确认。renderer 不接收或提交 alias，也不能通过额外 `confirmed` 字段伪造 native confirmation；拒绝原生对话框不运行 SSH 上传。相同版本/摘要且权限和文件身份正确时复用；冲突、符号链接、错误 owner/mode、摘要不符或并发锁失败均拒绝，不覆盖目标内容。Windows 包提供 Linux x86_64 助手。Linux 终端共用[同一安装与握手流程](2026-12-23-rust-linux-cli-ssh-readonly-helper.md)。

远端读取保留受管 HostId、原 provider、owner、cwd 与 thread 来源，不将只读发现升级成自动 Resume。已登记主机连接失败只报告该主机不可用，不以本机同 UUID 会话替代。SSH helper 已提供带 request UUID 回执的 typed send_text/stop 协议；本地 Tauri host 现通过唯一已登记 HostId 解析目标，并把这两项命令路由至摘要固定的 helper。每进程 SSH 写入共享一个有界名额，超过即失败；操作使用固定超时，未知结果提示用户重新核验同一请求且不自动重试。helper 自身只操作已经 loaded 的目标 thread、重新核验远端 runtime owner，并以请求回执避免重复执行。

[CLI 新建会话](../feature/2026-12-20-rust-tauri-codex-session-create.md)在协议 v8 引入 `Creation`。项目和模型读取使用只读槽，创建占用对应目标的写入槽及桌面写门禁。SSH 绑定当前主目录、HostId 和唯一别名，WSL 绑定已登记的发行版、用户和主目录。助手用持久私有密钥绑定目标和目录身份，后续进程可复核选择。派发前重读模型，先落请求回执，确认线程后再保存线程 ID。已有 ID 时只核验，未确认派发结果时保留占位。旧帧在请求处理前拒绝。远端创建调用上限为 140 秒。

本决定部分取代[Windows Tauri SSH 只读接入边界审计](../../rejected/architecture/2026-12-20-rust-desktop-ssh-readonly-boundary.md)的“本次不接入桌面 SSH”限制；其中 HostId、strict host key、禁用转发与禁止任意命令的安全约束继续有效。它不改变[Tauri 桌面仅作本机命令宿主](2026-12-20-rust-desktop-command-host.md)：Desktop 不依赖 `bridge-gateway`、不监听 HTTP、不使用本机命名管道或 Unix socket，退出进程时不留下服务。Linux `bridge-cli` 仍是唯一脱离交互控制台继续运行 Gateway 的入口。

## Alternatives considered

- 让 Linux CLI Gateway 提供 SSH 读取可免去 Windows helper 包装，但 Windows Tauri 将无法在没有该服务的情况下读取远端，会重新依赖 Gateway，不符合当前桌面生命周期要求。
- 在 Tauri 里直接拼接 `ssh` 命令可少一个 transport crate，却会把 alias/参数解析与远端执行混入 UI host，绕开 HostId 到 alias 的受信解析及 typed helper 协议，因此不采用。
- 读取时自动上传缺少一次有意的远端文件变更确认，拒绝；固定捆绑 helper 但不支持用户确认升级会永久卡住旧版本，也拒绝。
- 只读 HostId 清单风险最低，但不满足 Windows SSH 行为迁移目标；在保留只读远端能力的前提下加入显式 helper 安装入口。

## Consequences

Windows Tauri 通过 HostId 暴露 Linux x64 SSH 只读列表、历史页、被动 observe 和远端原生模型目录；模型目录按请求返回 provider/model source、当前模型及保留原始 ID 的列表，用于观察 CC Switch/Magpie 当前配置但不写入。已授权的 Rust bridge action 另提供 typed SSH text-send、stop 与 CLI 创建，不进入 legacy/Electron controller，也未增加界面入口。远端失败不回退本机同 UUID。连接继续执行 OpenSSH strict host-key 检查，关闭 agent forwarding、连接复用和转发；目标 user、provider、cwd、source 与 thread ID 保持远端原值。Tauri action 只接受 hostId、thread、operation UUID 、受限 turn/text 或已登记项目键、标题和模型选择，不接受 alias、任意路径、命令或凭据。四个并发读取名额是整台 Tauri 进程共享的上限；SSH 写入共用一个有界槽，满载立即失败。helper 部署另由单进程互斥门保护。UI 立即禁用“读取更多”按钮，并按 data 快照、HostId 与 offset 合并 in-flight key，防止重复请求同一页或让旧数据快照阻挡新请求。

helper 安装通过包资源/sidecar manifest 的路径、平台、架构、版本、大小和 SHA-256 校验，并经 SSH stdin 在 Tauri 原生确认对话框批准后放入目标用户 `~/.cache/codex-mobile-bridge/<version>-<digest>/`。目标以 0700 权限创建，helper 以 0700 安装；已有相同身份的文件只复用，不覆盖冲突或链接内容，不使用 sudo、不开放端口、不安装常驻服务。预览 package 内同一构建工作流产物的摘要保证文件完整性，但不是发布者签名；未经签名/attestation 验证的 URL 下载不受支持。

该切片仅提供 Linux x64 SSH helper。其他助手架构、SSH 审批、问题回答、resume、实时事件、用户可见远程控制入口以及正式发布来源 attestation 仍未实现。10.17.24.100 只读探测未找到此版本的私有 helper，且缺少 Codex CLI/app-server socket；没有安装、部署或发送/停止任何远程会话。本机隔离 OpenSSH 已验证新建和跨进程历史，跨物理主机仍待验收。

## Verification

- WSL Debian ext4 `bash scripts/cargo-linux.sh fmt --all -- --check` 通过。
- WSL Debian ext4 `cargo test --offline --locked -p bridge-desktop -p bridge-transport -p bridge-cli`：Desktop 58 项、transport 26 项、CLI 控制台 5 项与 PTY 生命周期 4 项通过；Desktop 覆盖 HostId 严格解析、拒绝 alias/cwd/命令输入、缺失 helper 失败关闭、并发槽满立即拒绝、确认快照绑定/过期/一次性消费、bidi 转义与合成部署/复用/篡改。
- WSL Debian ext4 `cargo fmt --all -- --check` 与 `cargo clippy --offline --locked -p bridge-desktop -p bridge-transport --all-targets -- -D warnings` 通过。
- Windows `node --test tests/rust-tauri-codex-remote-hosts-ui.test.cjs` 5 项通过，覆盖 same-offset 分页防重、数据快照隔离与生成资源同步；`node scripts/check-rust-boundaries.cjs` 12 个 workspace package 通过。
- Windows x64 包含 helper 的安装清单和 SHA-256 验证通过；最终预览 ZIP SHA-256 为 `a5bcf7de5edad1af7f8557ae12c3d68630fa14c2ad408d881e989de4cbd5e1c6`，包内 helper SHA-256 为 `a6d943a210aa8c050d2d7e839ced70923013bd3486efc95be3aa9336549473d4`。
- `scripts/test-rust-windows-preview-install.ps1` 通过安装、崩溃恢复、幂等、回滚和篡改拒绝。最终预览事务 `.local/windows-preview/20261221-051150-233/record.json` 已将包安装到当前用户 Windows 应用目录；安装后 Tauri PID `47056` 以包内 exe 运行且没有 TCP listener。当前 Codex 所有的 `codex-mobile-gateway.exe` 未停止。
- Windows `cargo test --locked --offline -p bridge-desktop`：116 项通过；严格 Clippy 与 `x86_64-pc-windows-msvc` target check 通过。原版 UI 合同测试 10/10 通过，覆盖 SSH send/stop action 不产生迁移专属 UI。
- WSL Debian ext4 `cargo-linux.sh test --locked --offline -p bridge-desktop`：112 项通过；`cargo-linux.sh clippy --locked --offline --all-targets -p bridge-desktop -- -D warnings` 通过。
- Windows 本地定向验证：`cargo test --locked --offline -p bridge-desktop remote::tests` 20 项通过；`codex_remote_hosts_are_read_only_and_reject_client_parameters`、`codex_remote_send_and_stop_are_routed_through_the_pinned_helper`、`codex_remote_writes_share_the_desktop_global_write_gate` 各 1 项通过。覆盖 HostId 参数白名单、文本/turn 校验、固定 helper 缺失、单写入槽背压、typed action 路由与全局门禁；未连接 SSH 或发送真实 Codex 操作。
当前回合全 workspace `cargo test --locked --offline --workspace` 通过 647 项、3 项忽略；workspace strict Clippy 无告警、13 个 Rust package 的依赖方向检查通过。UI/desktop/quota Node 回归 133/133 通过；Write Notes 校验 628 篇通过。`git diff --check` 通过。
原版 desktop/ 与 web/ 页面必须继续复用、不得为迁移增加可见卡片或专属提示；本篇 SSH send/stop 仅是 Rust action，未增加 UI。界面约束见[恢复原版桌面 UI](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)。
