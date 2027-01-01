# Windows 与 WSL 客户端

## WSL Codex 会话

Windows 的 Tauri 控制台从本机登记中解析发行版、Linux 用户和 Codex 资料目录。先在 WSL 中打开对应环境，再选择已登记且启用的入口。查看列表、历史或状态只读取索引和现有原生执行者。发行版检查与实际调用之间存在时间差，期间若发行版退出，Windows 可能再次唤醒它。

随包的 Linux x64 助手通过标准输入输出处理单次请求。桌面核对目标身份和助手摘要，助手按原生索引核验 CLI 来源、模型提供商、工作目录和进程。新建会话时选择已知项目，随后用同一目标返回的新会话编号核对结果。详见 [Windows WSL 命令与限制](windows-rust.md#wsl-codex-会话)。

向已加载且空闲的线程发送文本时，命令绑定主机、线程和请求 ID。停止前还需要当前活动回合 ID。回合变化时重新读取状态。相同请求只读取已保存的回执，结果待核对时先检查原客户端。手机和 Web 服务由 [Linux CLI](linux-rust.md) 提供，WSL 桌面登记权限只供 Windows 控制台使用。

## WSL 中的 Claude Code

Claude Code 的 WSL 接入与 Direct Codex 分开。在发行版内安装并完成原有账号登录或 API 配置后，通过**应用管理 → 扫描 WSL 应用**，在 Claude 组启用对应的 **WSL Claude Code**。Windows 自己的 Claude 与各 WSL 接入分别启停；扫描不会自动启用新入口。

Claude 页面可查看历史、继续聊天和新建项目聊天。新建时选择对应 WSL 运行环境及 Linux 目录。聊天中的模型、思考强度、权限、Skill、审批和停止能力由该环境的原生 CLI 决定。列表标注 `CLI · WSL` 和环境名称；草稿、模型缓存和操作回执按原环境隔离。

扫描只接受 Linux 原生程序，不把 `/mnt/c` 中的 Windows npm 脚本或 `.exe` 当作 WSL Claude。官方登录仍在原 WSL 中完成；已保存 API 可以通过[WSL 账号管理](wsl-accounts.md)显式导入和切换。网关不自动同步 Windows 凭据，也不回退到另一环境的账号。历史浏览不会调用模型，停止接入也不会退出原 CLI 任务。

## Magpie 与外部配置

Bridge 保留原提供商、账号和模型标识。账号页的配置权限与会话控制分开核验。Windows x64 在 Debian 的隔离目录中使用 Codex CLI 0.180.0 和回环模型，验证了 WSL 与 OpenSSH 两个目标各自的项目选择、模型目录、新建、发送、精确停止及回执重查。真实模型服务、用户会话和异机网络另行验收。[创建与核验记录](../.agents/notes/implemented/feature/2026-12-20-rust-tauri-codex-session-create.md)
