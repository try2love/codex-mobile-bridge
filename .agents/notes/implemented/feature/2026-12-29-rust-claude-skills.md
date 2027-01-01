# Agent Note: 原版输入框按 Claude 执行者选择 Skill

Status: implemented

## Problem

原版输入框将选中的 Skill 名称放进消息的 plugins 列表。同名命令可能来自不同项目，原进程在初始化后还会报告命令集合的变化。只按名称生成消息可能调用内置管理命令或已停用的插件。

## Decision

Claude Desktop 的[文件连接器](2026-12-29-windows-claude-desktop-control.md)修订 21 只接受当前的 `userInvocable` 布尔字段。缺少标记、沿用旧拼写、混用两种拼写或内置标记类型错误的命令不可选。内置压缩还必须有唯一的 `compact` 项及明确的 `builtin: true`。若在连接器中补造可调用标记，Rust 端就无法辨认旧目录。Claude Code 使用其原生控制响应的 `argumentHint` 识别已发布的命令。

本机 Claude Code 和受管 SSH、WSL 助手从当前控制响应读取 commands。同会话的 commands_changed 事件替换整份目录。Windows 的 Claude Desktop 通过已认证的文件连接器按 sessionId 查询。发送时由原执行者核验单选和当前目录，再生成一条原生斜杠消息。回执绑定选择、正文和执行者。目录查询沿用本机代次或网关登录归属，不产生原生会话和模型请求。

## 当场审计

[原生选择规则](../../implemented/feature/2026-10-14-claude-cli-skills.md)与[共享选择器](../../implemented/simplification/2026-12-24-command-menu-skills.md)约束名称与单选。[本机控制](../../implemented/feature/2026-12-20-rust-tauri-claude-cli-session-control.md)、[命令助手](../../implemented/feature/2026-12-28-tauri-claude-remote-control.md)、[文件连接器](../../implemented/feature/2026-12-29-windows-claude-desktop-control.md)与[网关](../../implemented/feature/2026-12-28-rust-linux-claude-session-control.md)分别核验来源。Codex 的技能路径和 Harness 的插件开关各自独立。活跃提案与否决记录中没有覆盖本决定的方案。

## Alternatives considered

扫描技能文件可在打开历史时展示选项，却无法证明原生进程已加载或允许用户调用。让页面拼接斜杠消息可以复用普通发送，但会在目录变化后继续提交旧选择，回执也无法区分普通文本和技能调用。仅保留初始化列表能减少事件处理，插件卸载后却会继续展示已撤销的命令。

## Testing

Windows x64 的 `isolated_claude_release` 用独立配置启动 Claude Code 2.1.358，核对公开命令、拒绝隐藏项与错误代次、实际展开、同号改名拒绝、回执重读和释放。Debian 的 `tests/fixtures/claude-workbench.cjs` 在 Chromium 和 WebKit 的 1280、390 两种宽度操作原版选择器，核对回环模型收到的用户消息、另一登录和重新接入。测试定位最后一条用户输入，允许原生进程在其后附加系统事件。

Debian 直接启动 `bridge-remote --claude-control`，两种配置各连续六次核对 Skill 展开、停止和立即关闭，v12 握手在读取命令前被拒绝。该项验证在本机进程间进行。另用合成目录覆盖同名冲突和运行中撤销。Windows 文件连接器使用签名邮箱夹具，真实 Claude Desktop 仍待验收。

## Consequences

用户能选择当前项目中已加载的技能。目录与控制权分属不同事件，异步切换会使已选项失效。此时用户需重新选择。技能正文由原生进程管理，Bridge 只核对命令名和原进程。
