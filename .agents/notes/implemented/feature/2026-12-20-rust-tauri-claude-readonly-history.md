# Agent Note: Tauri 按来源读取 Claude CLI 保存历史

Status: implemented

## 问题

同一 Claude UUID 可在本机、WSL 和 SSH 同时出现。仅凭 UUID 打开会话会混淆来源。桌面只承载原版管理界面，读取历史不能依赖网关或触发原生 CLI 恢复。

## 决定

沿用原版桌面命令桥。`claudeSessions(null)` 与 `claudeHistory({id,before,limit})` 使用环境选定的[本机存储](2026-12-19-rust-claude-readonly-history.md)。远端请求显式带 `target`，其中只有 `transport` 和 `hostId`。桌面不增加独立历史卡片。

- SSH 从当前 Codex 主目录按 HostId 解析唯一别名，读取前后核对整条登记。WSL 只接受已启用的 Claude 入口，派发前核对发行版正在运行，响应后复核登记和 Windows 路径映射。运行检查与启动助手之间仍有竞态。
- 两条路径共用[助手摘要、版本和读取槽](../architecture/2026-12-21-tauri-managed-ssh-helper.md)。本机登记、目标用户、目录对象和原生 UUID 共同确定会话。历史游标还绑定文件版本。主机名和运行环境由桌面投影。
- 助手仅返回保存记录。远端详情省略恢复凭据和本机控制所用的身份字段，读操作不能获得通知、文件、审批、模型或写入权限。[本机显式新建](2026-12-21-rust-tauri-claude-session-create.md)仍单独核验原生进程和回执。

需要继续会话时，桌面显式使用[独立控制通道](2026-12-28-tauri-claude-remote-control.md)重新预检，历史页不能直接提供控制所需的身份摘要。

## 备选方案

旧桌面 HTTP 路由需要网关进程。复用 WSL 账号探针会让历史读取入口同时接收账号操作。直接进入 Codex 助手会初始化写入回执。独立的 `--claude-history` 模式在创建这些状态前分流。

## 影响与验证

Windows x64 上，`packaged_claude_history_checks_the_registered_source` 用同一份隔离历史通过实际 WSL Debian 与回环 OpenSSH 读取。已验证列表、详情、向前翻页、同 UUID 跨来源拒绝、移除登记后拒绝和运行时未激活。`claude_history_commands_are_read_only_and_strict` 覆盖额外字段和自选路径拒绝。此证据覆盖命令和助手，真实异机及 Claude Desktop、Cowork 仍待验收。
