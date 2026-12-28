# Agent Note: 退役 Python Gateway 的 Direct Codex 会话连接

Status: implemented

## Problem

迁移期间，Python Gateway 和新 Rust Gateway 同时保有 Direct Codex 会话接入逻辑。Python 路径覆盖本机、SSH、WSL 和独立 Codex 配置的连接、恢复、创建、模型目录、写入和网络恢复；新 Rust 路径则使用独立 Gateway、类型化协议和显式 owner 核验。继续并行维护两套实现会让旧客户端、fallback 和能力声明掩盖 Rust 的实际验收边界，也可能使同一历史会话在两个运行时获得不同的写权限。

## Decision

Python Gateway 不再提供 Direct Codex CLI 普通会话连接、恢复、创建、观察或写入。本机当前暴露的 Direct CLI 历史仅从已保存数据只读展示；读取历史不连接原生 daemon、不探测活动 owner、不切换会话，也不提供发送、审批、停止、归档、删除、模型/Skill 设置、Goal 或网络恢复。WSL Direct CLI 的旧聊天列表、历史/活动读取、attach、创建、写入与后台队列实现已物理删除。Web 将没有 Rust Gateway 来源标记的 CLI 会话视为已退休来源，即使旧缓存声称可连接或可写也强制只读；Rust Gateway 在会话 `access.gateway` 中显式返回 `rust`，Web 只按 Rust 返回的逐项能力授权。旧 Direct CLI HTTP `reconnect`、网络恢复和写入 URL 不提供兼容响应；请求返回通用 `404`，不含专用退休错误码，也不会转发到 Rust。旧 SSH/WSL 与独立配置路由不回退到另一套 Python 连接方法。Direct Codex CLI 不再显示依赖旧 Python 范围 writer 账本的整配置等待、强制或取消操作；旧 `scopePreview` / `scopeWait` / `scopeForce` / `scopeCancel` 前端流程删除。剩余 `CliConnectionsPanel` 只服务仍在迁移的 Claude CLI 与 Codex IDE 等客户端，并限制为逐连接 API 操作；此面板不构成 Direct Codex 聊天重连 fallback。Python `CliSessions` 中 Direct 专属连接/创建/目录方法、旧本机/SSH daemon 自动启动实现及 SSH 原生 CLI 模型目录 worker 已物理删除，包括 `_start_daemon`、`_ssh_daemon_start_command`、`_ssh_managed_exec`、`allow_installed_runtime` 与 `RemoteCliModels`。Hosted Codex 保留共享 RPC/state，但在基类初始化时显式注入 `_NativeClient`，不会先创建再丢弃旧 `CodexAppServer` 代理；默认 `CliSessions` 代理仅为独立账号生命周期事务保留。WSL Codex 账号切换可在显式操作中检查既有 daemon 并保护/恢复原会话，但不再暴露 Direct 聊天连接入口。`_required_model_environment` 仍供账号维护和 CLI 范围释放计算 provider 环境名使用。新客户端只使用 Rust Gateway 已实现并经平台验收的能力，不调用 Python 代行，也不因 Rust 能力缺失而重试旧实现。

Python `remote.py::ssh_cli_probe` 是无调用者的旧 SSH 直连探测器，曾在目标端启动 `codex app-server proxy --sock` 并用 Python app-server 客户端建立连接；该实现已删除，不再提供 Direct Codex 的探测、回退或兼容入口。Codex App/Hosted IDE 的 owner 路由、Claude 连接、应用管理中的 WSL 发行版发现、WSL 终端及账号管理不属于 Direct Codex 聊天连接，不随本决定退役。WSL Codex 发行版登记或运行状态不构成聊天连接授权；WSL 账号切换期间的既有 daemon 检查与线程恢复仅用于账号事务安全，不是通用会话 attach。Rust Windows 预览的 WSL/SSH 只读能力按其独立版本和目标核验规则处理。

后续清理还物理删除无生产调用者的 Python `LinuxCliControl` 与目标端 `codex_cli_control` worker，包括只读 socket probe、SSH/WSL 注入 worker、PID 信号及旧回执处理；其打包清单与专属合成测试同步删除。旧生命周期设计记录仅保留历史取舍，不再表示 Python Direct Codex 支持。此清理不退役 Python `CodexAppServer` 的账号事务、Hosted/Desktop RPC，也不影响 Rust 新 Gateway 的现行连接。

该 worker 的原生身份/回执依据与旧 SSH/WSL 接线记录分别见[Linux worker 历史](../feature/2026-11-11-linux-codex-lifecycle-worker.md)和[远端生命周期接线历史](../feature/2026-11-11-codex-remote-cli-lifecycle.md)；本篇取代这两篇对当前 Python Direct 能力的描述。

本决定退役 Python Gateway 的 Direct Codex 会话链及无消费者的远端 Linux CLI 连接/生命周期 worker，不代表整个 Python 客户端运行链已删除，也不宣称 Rust 已在 Windows、macOS、Linux 的全部连接能力完成验收。

本篇部分取代[Direct Codex 旧连接回退退役记录](2026-12-17-codex-direct-connection-retire-legacy-fallback.md)：Rust 只连接已存在控制 socket、严格核验 owner 且失败关闭的约束继续有效；其中关于 Python `CliSessions` 连接、daemon 启动、SSH proxy、CLI 模型目录及其兼容范围的当前态描述由本篇取代。新 Rust Gateway 的只读观察、显式恢复和写入分别见[Rust Codex 被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)、[显式恢复、纯文本发送与精确停止](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)及[Windows Rust 预览说明](../../../../docs/windows-rust.md)。

本篇还收窄[Codex 共享原生 runtime 决定](../architecture/2026-11-08-codex-shared-runtime-data-deletion.md)中关于 Python Direct CLI 原接入范围的历史描述；其 Codex App 共享 runtime、身份与元数据写入边界保持不变。

随后进一步将 Python CLI account runtime 从 Hosted Codex session adapter 分离，删除已无连接来源的 Direct owner state 和账号切换门禁；见[Python Direct Codex session runtime 隔离](2026-12-18-python-direct-codex-session-runtime-separation.md)。Hosted 的注入式 session adapter 和账号 app-server RPC 保留。旧 Direct API 的退休状态响应后来也移除，当前边界见[旧 API 兼容响应移除](2026-12-18-python-direct-codex-remove-legacy-api-response.md)。

Windows-first Rust 迁移后续以[本机 Codex 活动身份快照](../feature/2026-12-19-rust-codex-account-identity-snapshot.md)替换概览中的只读 Python 身份读取；它不重开 Python Direct 会话入口，也未替换 Python 账号 CRUD、切换或额度能力。

## Alternatives considered

继续让旧 Python 客户端连接 CLI、同时由 Rust 客户端接入新 Gateway，可保持旧安装用户的写能力并降低迁移期间断层；但这会保留两套会话 owner、恢复和错误处理实现，也会让旧 fallback 与新 Rust 验收混为一谈。用户明确要求删除旧 Direct Codex 连接逻辑而不兼容，因此不保留该并行运行路径。保留旧 daemon 自动启动命令只会让连接失败继续改变用户进程状态；现有 socket 不可用时必须直接失败，故删除启动实现与相应兼容测试。

直接删除可用入口中的保存历史读取也能更彻底地缩小 Python 代码，但它不再是连接兼容层，而且会损害本机既有只读回看能力；本机只读索引和 rollout 读取保留，不触碰原生服务或写入会话。相反，WSL 旧聊天 API 本就已被 HTTP 门禁封锁，其实现与无消费者的 WSL 列表桥一并物理删除；WSL 账号事务依赖的任务保护、线程身份检查与显式恢复仍保留，避免账号切换安全退化。

保留没有生产调用者的 `ssh_cli_probe` 或 `LinuxCliControl` 可继续提供 Python SSH/WSL app-server 检查及目标生命周期操作，但会留下与 Rust 单一连接路径并存的旧 Direct transport；没有兼容需求时不保留该死代码。Python 账号维护和 Hosted/Desktop RPC 仍被使用，因此只删 Direct 专用、无调用者的远端 worker，不删共享 app-server 客户端。

## Consequences

Python Gateway 对 Direct CLI 普通会话连接与写入失败关闭，旧网络恢复/强制释放 UI、路由和测试契约不再作为当前能力；本机已暴露的 CLI 历史仍可被动回看，WSL 旧聊天实现、无调用者的 SSH 探测器及 Linux 远端生命周期 worker 已删除。Hosted IDE/Claude、WSL 终端、WSL 账号事务和 Codex 账号维护不被误删。旧 Python Direct API 客户端收到通用 404，而不是旧退休错误码、连接新 Rust 进程或回退 Python；需要写能力的用户必须切换到独立 Rust 客户端及其实际支持的平台/能力。

验证以合成 HTTP 和 service 契约确认只读历史不会调用 attach/observe/native call/create，连接/发送/中断/审批/归档/删除拒绝且不改变保存记录；网络恢复和旧 Direct UI 路径返回退休结果，浏览器确认没有 Rust 来源标记的陈旧 CLI 写权限不能重新显示继续或写入控件，并确认 Rust CLI 只启用服务端明确授予的能力。CLI 释放面板回归还确认旧 Codex 整配置 scope 回执不重新暴露旧 scope 写操作，而 Claude/IDE 仍按精确连接键复用面板；这是退休 Direct writer scope 操作而非删除所有 Agent 的连接管理。旧通知 watch 仅返回 retired session、不连接 runtime；隔离 SSH 验收确认停止的 daemon 不会被 Direct attach 自动启动，只有显式启动后才可接入。定向 Python 与浏览器回归不连接用户 daemon、SSH 主机或真实会话，也不能替代 Rust 平台验收。

本次重连补充回归覆盖旧 `/reconnect` 的被动刷新、普通恢复和明确 rebuild 三种请求，Direct CLI 均返回通用 404；移除 `/cli-network` 的退休专用分支，Desktop/Hosted 通用重连保持可用。WSL 旧聊天状态/attach/历史/写入/Goal/创建/模型/队列实现、无消费者的 WSL 列表桥和 daemon 自动启动 helper 已删除；定向 `test_wsl*.py` 为 172 项，75 项通过、97 项因 Windows 上 POSIX 条件跳过，初始 WSL inventory 为 9 项通过，手动配置为 11 项通过、5 项跳过。还通过 Direct HTTP/service 9 项、桌面创建 21 项、会话管理 16 项、项目组织 18 项、时间线同步 31 项、消息管理 18 项、SSH 文件上传 12 项和文件链接 5 项。Hosted 构造回归确认基类初始化不创建旧 `CodexAppServer`，且 Hosted 客户端直接使用 `_NativeClient`；原先手动伪造 Direct `CliSessions.joined` 状态的审批回归改在 Hosted RPC 夹具中验证，依赖已退役 Direct `refresh` 的模型归属用例删除。`test_hosted_desktop`、`test_codex_cli_session` 与 `test_cli_bridge_integration` 共 69 项通过；设置 `PYTHONPATH=tests` 后，`test_cli_proxy_recovery`、`test_accounts` 与 `test_desktop_runtime_accounts` 共 117 项通过、4 项跳过，确认退役 Direct 连接不影响既有账号事务保护。移除 `ssh_cli_probe` 后，`python -m py_compile bridge/clients/codex/remote.py` 通过、`test_remote_catalog.py` 7 项通过且 1 项跳过，代码树已无该符号引用；`test_ssh_isolation.py` 的 20 项中 17 项通过、2 项失败、1 项错误，其中一项仍调用已退役的 SSH 项目接口，另两项分别依赖旧项目列表结果和缺少 `store` 的远端激活测试夹具，均未覆盖被删探测器。`npm run verify-notes` 检查 499 篇笔记通过。POSIX WSL CodexRestart 任务保护夹具与真实 WSL daemon 没有在 Windows 本机验证；未连接真实 WSL、SSH 或 Codex 会话。

本次物理删除 Linux 远端 worker 后，`PYTHONPATH=tests python -B -m unittest test_resource_layout test_cli_proxy_recovery test_codex_cli_session test_cli_bridge_integration test_wsl_entries test_remote_catalog test_cli_installed_runtime` 的 42 项通过、1 项跳过；Linux 文件系统副本上的 `cargo test --locked -p bridge-codex runtime::tests` 的 6 项通过，覆盖缺少 socket 时失败关闭及忽略旧 standalone/PID 标记。源码扫描未发现已退役符号，`git diff --check` 与 `npm run verify-notes` 通过；未访问真实 Codex 会话、SSH 或 WSL 目标。
