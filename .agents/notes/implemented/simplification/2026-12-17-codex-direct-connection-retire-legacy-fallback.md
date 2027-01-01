# Agent Note: Codex 直连只保留新版 app-server 连接

Status: implemented

## Problem

Direct Codex 曾在新版 `app-server proxy --sock` 连接失败后自动启动受管 daemon，再重试连接；Windows owner 探针也同时接受新版 `daemon.pid` 和旧版 `app-server.pid`。这会把“已有运行时连接”与“启动另一个运行时”混成一条接入路径，并让旧状态文件继续成为新客户端的身份依据。结果可能在用户只请求查看或恢复既有会话时唤醒 daemon，或者把旧记录误当作当前 writer。

## Decision

Rust `LocalRuntime` 和迁移期 Python `CliSessions` 的本机及 SSH 直接 Codex 连接只使用选定 `CODEX_HOME` 下已经存在的 `app-server-control.sock`，统一通过当前 `codex app-server proxy --sock` 建立连接。SSH 首次握手按目标用户环境解析 home，要求对应控制路径确实是 Unix socket；后续连接固定到 initialize 返回并核验过的目标 home。连接失败直接返回，不自动启动 daemon、不切换到不带 `--sock` 的旧 proxy 协议、不重试另一套运行时。本机“可重连”状态必须同时发现现有控制套接字和可用的 Codex proxy 可执行文件；仅发现已安装的 CLI 不再启用连接入口。

Direct `CliSessions` 的 Linux SSH 生命周期检查只接受新版 `app-server-daemon/daemon.pid`；会话 attach 成功后的状态检查不能再以旧 `app-server.pid` 证明目标代次。本机及 SSH 模型目录从已核验 daemon 读取 provider 环境时也显式拒绝旧 PID 记录。范围限定于 Direct Codex 路径：通用 Python `read_daemon_environment` 为尚未迁移的显式账户/网络维护操作保留兼容默认值，但 Direct 模型目录调用关闭该兼容；独立 WSL 账号更新器对 `app-server-updater.pid` 的识别不变。Rust Windows x64 owner 核验同样只接受新版 `daemon.pid`。

2026-12-18 起，Python Gateway 的 Direct Codex 会话连接、恢复、创建和写入整体退役，故本篇关于 Python `CliSessions` 的连接、daemon 启动、SSH proxy、模型目录与兼容范围已不再描述当前行为；保留历史依据供迁移参考。Rust 的现有 socket、owner 核验和 fail-closed 决定仍有效，Python Direct Gateway 的整体退役见[Python Direct Codex Gateway 退役](2026-12-18-python-direct-codex-gateway-retirement.md)。

本次同步审计并保留有效边界：

- [Rust Codex 被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)继续要求只连接现有 socket；其 owner 记录已改为只认 `daemon.pid`。
- [Rust 直连移除 standalone 回退](2026-12-17-rust-codex-remove-standalone-runtime-fallback.md)只处理受管可执行文件布局；本篇进一步移除旧 PID 身份和连接失败自动启动，不改 PATH、用户本地和 AppX runtime 的合法发现。
- [移除旧本机 Desktop IPC 兼容](2026-12-17-codex-desktop-retire-legacy-local-ipc.md)处理 hosted Desktop 与旧 `codex-ipc` 路由；本篇不把 Desktop IPC 重新作为 CLI 连接回退。

## Alternatives considered

保留失败后自动启动可以提高旧 CLI 安装的“首次点击可用率”，但会改变只读/显式恢复的副作用边界，并可能启动与原 CLI owner 不同的 daemon；在用户明确要求不再兼容旧连接逻辑后不采用。

只删除 Rust 的旧 PID 回退、保留 Python 连接器自动启动，可以减少旧版测试变更，但会让迁移期入口继续拥有新客户端已经禁止的隐式启动语义，无法证明行为统一，因此同时收窄 `CliSessions._connect_explicit` 的隐式回退。

继续让 Direct Codex 同时接受 `daemon.pid` 和 `app-server.pid` 能覆盖更多历史安装，但旧记录没有当前新版 daemon 的明确身份契约，不能用于 Direct 生命周期检查或模型环境身份核验，故拒绝。把通用 Python 环境读取器全局改为 strict 也能一次性消除所有旧 PID 兼容，但会波及尚未迁移的显式账户/网络维护路径，因此仅让 Direct 调用点关闭兼容；独立 WSL 更新器保持自己的 updater 身份协议。

仅因 PATH 或已安装包存在就向用户展示“可重连”，能够保留旧客户端冷启动 daemon 的体验，但在控制套接字缺失时无法满足只接入已运行服务的连接契约；仅有 socket 但缺少 proxy 可执行文件也无法完成握手。两者都会误导用户以为 Bridge 会代为启动后台服务，故本机可重连判定同时检查 socket 和可执行文件。

## Consequences

Rust 在没有现有 Codex 控制套接字时明确显示不可连接，不会因为打开会话或被动观察而唤醒进程；旧 standalone/旧 PID 状态不作为 Rust owner 身份。当前代理命令由 `proxy_arguments` 固定为 `app-server proxy --sock <当前控制套接字>`；若当前套接字缺失，即使发现其他旧式 socket 文件也不会重试。Python Gateway Direct Codex 会话连接整体已按[退役决定](2026-12-18-python-direct-codex-gateway-retirement.md)删除，故本篇原有迁移期 Python 连接与维护器描述只作历史记录。通用环境读取器和 WSL 账号更新器是否识别旧 PID，仍由各自非 Direct 维护契约决定，不改变 Rust owner 核验约束。

Rust 定向回归锁定 `app-server proxy --sock <socket>` 参数，并确认只存在旧式 socket 文件时不会尝试连接；缺少当前 socket 时 fail closed。SSH 合成夹具验证现有目标 socket 只通过 `proxy --sock` 接入，缺失时不执行旧裸 proxy。旧 Python attach 生命周期、模型环境和 WSL updater PID 测试只记录原行为，不能证明 Gateway 仍支持 Direct Codex 连接。Rust owner、观察、远端 helper 和 Windows MSVC 编译需由对应 Rust 回归验证；真实 Codex daemon、SSH/WSL 及已安装 Tauri 的连接验收仍需单独记录。
