# Windows 与 WSL 客户端

## WSL Codex 会话

旧 Python Gateway 的 WSL Direct Codex 会话连接、恢复、写入、创建和模型目录已退役。Python Gateway 不会为了查看或操作 WSL Codex 而启动发行版、建立原生 daemon 连接或回退到旧实现；旧会话写入口拒绝请求。应用管理中的发行版发现、登记状态和账号管理不等于会话连接授权，也不会重新启用旧 WSL CLI runtime。

当前 Windows Rust/Tauri 桌面只提供本机命令，不运行 Gateway、不携带远端 helper，也不提供 WSL Codex 会话路由；Linux `bridge-cli` 也尚未装配 WSL helper。较早的 Windows Gateway 预览曾提供只读 helper 路由，但不属于当前桌面能力，历史实现和验证范围见[Windows Rust 预览说明](windows-rust.md)。

旧 WSL Direct Codex 端点与早期 Rust helper 协议均不可作为当前接入方式。不要启动旧 Python 网关尝试接管会话；请在原 Codex 环境继续工作，等待对应平台明确发布并验收的新能力。

## WSL 中的 Claude Code

Claude Code 的 WSL 接入与 Direct Codex 分开。在发行版内安装并完成原有账号登录或 API 配置后，通过**应用管理 → 扫描 WSL 应用**，在 Claude 组启用对应的 **WSL Claude Code**。Windows 自己的 Claude 与各 WSL 接入分别启停；扫描不会自动启用新入口。

Claude 页面可查看历史、继续聊天和新建项目聊天。新建时选择对应 WSL 运行环境及 Linux 目录。聊天中的模型、思考强度、权限、Skill、审批和停止能力由该环境的原生 CLI 决定。列表标注 `CLI · WSL` 和环境名称；草稿、模型缓存和操作回执按原环境隔离。

扫描只接受 Linux 原生程序，不把 `/mnt/c` 中的 Windows npm 脚本或 `.exe` 当作 WSL Claude。官方登录仍在原 WSL 中完成；已保存 API 可以通过[WSL 账号管理](wsl-accounts.md)显式导入和切换。网关不自动同步 Windows 凭据，也不回退到另一环境的账号。历史浏览不会调用模型，停止接入也不会退出原 CLI 任务。

## Magpie 与外部配置

Magpie 配置保护仅约束支持的 Codex 账号/配置管理路径：Bridge 不自动转换 provider、不覆盖认证，也不将展示 ID 变更为路由组 ID。WSL Direct Codex 会话控制已退役，因此这些配置保护不代表 WSL 会话模型目录、模型设置或会话写入可用。Rust 预览的 provider/catalog 能力按[Windows Rust 预览说明](windows-rust.md)中的实际路由与验收记录判断。
