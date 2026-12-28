# Agent Note: 桌面在受管 SSH 和 WSL 上显式继续和新建 Claude Code 会话

Status: implemented

## Problem

同一个原生会话 UUID 可以出现在本机和多个远端配置中。旧 Python 程序在目标主机恢复后持有 Claude 标准流。Rust 的历史助手按单次读取退出，既没有继续运行的进程，也不能从保存的历史推断当前登录身份、项目或执行权限。

## Decision

桌面主窗口通过原有 Tauri 命令桥显式预检和恢复。目标来自已登记的 SSH 主机或已启用且正在运行的 WSL 入口。独立助手模式只处理一个来源和一个会话，复用[本机原生控制](../../implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)。预检返回不含凭据的身份摘要和历史版本。启动前重新核对主机登记、WSL 映射、原目录、账号、程序、权限、历史与原生注册表。继续后每次操作带执行者代次。命令通过有界标准流传输，写入先预约桌面持久回执，断线后禁止自动重放。退出时只收尾当前通道启动的进程。

## 新建会话

新建沿用[原生创建](2026-12-21-rust-tauri-claude-session-create.md)的操作 UUID 和首条消息核验。桌面只传已选中且已预检的同来源历史编号、身份摘要、版本、首条消息和可选模型。助手在目标机器上重新解析原生历史中已知的规范项目目录，核对目录对象、项目设置、程序和认证。旧会话的授权模式只用于确认来源，新进程采用原生创建权限。明确指定模型时，原生初始化目录及实际设置共同核对模型和思考强度。

桌面根据操作 UUID 和来源派生新会话编号。第一帧即绑定新编号，助手内部的项目预检只引用旧历史。首条消息写入后，助手在原生历史中确认同一会话、目录及消息 UUID，再用新会话的权限与项目身份接管后续控制。桌面以持久创建回执约束重复请求，明确拒绝且尚未发送时可解除预约。结果未知时保留原编号供核对。关闭后重查回执只返回已创建的会话编号。

## 当场审计

[SSH Claude](2026-10-14-ssh-claude-code.md)、[远端目录预检](../bug-fix/2026-11-11-claude-remote-directory-preflight.md)、[WSL 统一入口](../architecture/2026-10-24-codex-wsl-unified.md)、[只读历史](2026-12-19-rust-claude-readonly-history.md)和[模型目录](2026-12-20-rust-tauri-claude-model-catalog.md)分别保留来源、原目录、登记、被动读取和结果投影约束。[Linux 网关的 SSH 读取权限](../architecture/2026-12-23-rust-linux-cli-ssh-readonly-helper.md)独立。Claude Desktop 退出、信任目录和新建流程不参与历史恢复。活跃提案及否决记录中没有完整取代的决定。迁移范围见[整体方案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)。

## Alternatives considered

沿用旧会话编号启动新进程可以复用恢复逻辑，但停止、回答和新消息都会继续指向旧编号。新建从第一帧起独占新通道，跨主机、旧会话和过期代次均无法取得该通道的执行权。直接接收远端路径会允许跳过历史来源与目录身份复核。

在历史助手中增加写请求可省一次连接，却会把网关持有的读取入口变成命令执行入口。将原生标准流直接转给桌面可复用本机协议，但桌面无法即时核验目标进程和目录，也会收到未筛选的原生帧。选择独立控制模式，由目标主机核验本机资源。

## Testing

Windows x64 的 `packaged_claude_creation_keeps_the_new_owner_and_receipt` 使用发行助手、真实 Claude Code 2.1.358 和回环模拟 Messages 服务。WSL Debian 和固定主机密钥的回环 OpenSSH 在同一隔离项目各创建一次。服务端收到初始化历史的一次请求和两次独立首条消息，均使用选中模型。测试覆盖来源混用、额外目录及权限字段、过期版本、重复提交、同号修改、创建后查询模型、关闭和原生日志重读。

Windows x64 的 `packaged_claude_control_is_bound_to_the_selected_host` 使用同一隔离配置和会话 UUID，通过 WSL Debian 和固定主机密钥的回环 OpenSSH 各走一次 Tauri 命令。真实 Claude Code 2.1.358 对接回环模拟 Messages 服务。验证预检、恢复、模型列表、发送、待办、回答、精确停止、关闭及桌面退出。跨来源编号、额外路径、错误代次、过期历史和撤销登记均拒绝。重复操作只读取回执，同号修改内容拒绝。两次 AskUserQuestion 的工具调用 ID 独立，服务端共收到七次请求，含创建初始历史的一次。两条挂起请求均在中断后关闭。

## Consequences

桌面命令 `claudeRemoteSession` 通过 `--claude-control` 持有每个执行者的标准流，最多八个会话。实际操作可在原主机核验目录和登录状态，代价是每次控制都要复查登记。超时或半帧使通道失效，未知回执继续阻止重放。[历史通道](2026-12-20-rust-tauri-claude-readonly-history.md)只读取保存记录。此处的验收范围是桌面命令与发行助手，真实异机、在线模型服务与界面操作另外验收。
