# Agent Note: Windows 本机 Claude Code 接入选择与恢复

Status: implemented

## Problem

原版桌面在 Claude Code CLI 接入页保存和测试 API。换成 Tauri 后，保存当前原生接入、应用 API 和切回原配置需从旧 Python 账号管理器迁出。用户的 CLI 可能在另一个终端执行任务，也可能在网页打开后更换配置。仅有档案编号无法确认此时可写。

## Decision

[默认 Claude Desktop 账号卡](2026-12-25-rust-tauri-claude-native-api.md)可在用户勾选后调用同一个 CLI 事务。CLI 保存和设置替换前都要重新核对已生效的桌面配置与完成回执。任一步骤失败时，已确认的桌面选择继续有效，原版面板将用户引导到本机 CLI 接入页核对。

复用原版接入页和 Windows 桌面账号命令的短时单次票据。目录由宿主选择。票据绑定目录、程序、设置、登录资料和私有档案版本。列表只检查本机状态。只有显式保存原生接入或切换才调用原生认证状态命令，核对程序退出码、配置目录及认证方式。模型请求与登录状态检查各自独立。

沿用[本地 CLI 同步](../../implemented/feature/2026-10-14-local-cli-account-sync.md)的四个环境字段。保存原生接入时只在当前用户加密的[私有档案](../../implemented/feature/2026-12-24-rust-tauri-codex-api-archive.md)保存恢复所需的原设置。原生登录资料留在 Claude Code。应用前核对任务、进程登记和本机目录，临时文件与目标同目录。以[持久回执](../../implemented/architecture/2026-12-21-rust-account-switch-durable-receipts.md)区分未写、已写和结果未知，保留中断恢复所需的加密原文。文件被第三方更改时停止恢复。窗口只接收公开行、可用动作和随机票据。

程序映像按卷号、文件编号、大小、修改时间和链接数核对。Windows npm 将平台包内的原生程序硬链接到 `bin/claude.exe`，单链接限制会使原版页面无法申请票据。只有嵌套或提升安装的对应架构包和入口恰好指向同一个双链接文件时，才分别按[进程身份快照](../architecture/2026-12-21-windows-codex-process-snapshot.md)核验两个名字。配置和登录文件仍须为单链接。恢复摘要绑定程序、登录文件身份、目录、档案版本与设置内容，防止重启后将原请求用于已经变动的登录。

## 当场审计

[Claude Desktop 应用](../../implemented/feature/2026-12-25-rust-tauri-claude-native-api.md)提供 Windows 替换、登记和回执语义。CLI 的设置文件与 Desktop 配置库分开。[原生历史边界](../../implemented/bug-fix/2026-11-02-claude-session-account-boundary.md)与[显式控制](../../implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)保留原有执行者和只读历史边界。上述决定部分重叠，WSL 档案、SSH 历史和 Linux 服务授权另有范围。检索活跃提案及否决记录后未发现完整取代的决定。见[整体迁移](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

## Alternatives considered

只向桌面子进程注入环境变量能省去原生文件事务，但外部终端打开的 Claude Code 仍会使用旧账号。恢复整份旧设置可以精确还原切换前文件，隔几天主动切回时却会覆盖用户新配置的工具和权限。正常切换只合并受管环境字段，中断恢复才按原文复原。

## Testing

Windows x64 在临时用户目录运行 `isolated_windows_claude_cli`，使用 npm 安装的 Claude Code 2.1.358、回环地址和合成密钥。原版 `cliAccess` 命令覆盖保存、Bearer 与 API Key 切换、切回、进程登记冲突、额外路径、重复票据、配置漂移。子进程在替换文件后退出，下一进程先验证登录文件及设置漂移均阻断恢复，再核对原操作及加密备份清理。模拟认证方式不匹配时验证原文件逐字节恢复。`only_the_exact_npm_binary_pair_can_share_the_cli_image` 覆盖两种 npm 目录布局、非同源文件以及额外链接。

## Consequences

外部终端重新启动 Claude Code 后可读取所选配置。为避免跨进程混用，存在无法确认的程序、身份或任务时，用户需先处理冲突并刷新。认证状态核验以本机原生解析结果为准，上游密钥可用性由原版页面的显式测试确认。
