# Agent Note: Windows Codex SSH hosted 路由

Status: implemented

## Problem

Windows Codex App 可以让聊天使用 SSH 工作区。Bridge 为 SSH host 创建独立会话路由，但原路由只尝试旧公开 Desktop IPC；端点失效时会转向 SSH 目标。Windows App 显示已连接，只能证明本机 hosted adapter 就绪，不能证明某个 SSH 线程属于它；反过来，忽略这个 adapter 也会漏掉由 Windows App 当前持有的 SSH writer。首次 Windows 成品部署后，手机仍报告 hosted owner 无法确认；复现发现目标 SSH 主机的 Codex App Server 正常运行并持有已加载线程，但其 `app-server-control.sock` 对应进程是 `codex app-server --listen unix://`，没有 `app-server-daemon/daemon.pid`。旧代理只接受 managed-daemon PID 记录，因此把可用的原生 owner 当成连接失败。

## Decision

SSH host 的 `RemoteDesktopIPC` 使用本机 Codex home，并先重新发现经进程和 token 核验的 hosted endpoint，再尝试旧公开 IPC。hosted owner 路由只对已登记的 SSH host 开放。适配器先确认线程当前已由原生 runtime 加载，再读取不含历史正文的 `thread/read`；`AppHosts` 必须通过明确的线程 host/project 归属或唯一远程项目路径确认 host。订阅与快照始终携带同一 hostId。

远程 Bridge 收到快照后，还要核对其 SSH 保存记录中的线程 ID、cwd 和 provider，匹配后才授予控制权。来源、host 或 writer 无法核验时拒绝路由，不按同一线程 ID猜测执行端。hosted owner 存在时只跟随该 owner，不发送 `thread/resume`、`turn/start` 或配置覆盖。

用户显式重新连接时，hosted endpoint 不可用或返回明确无 owner，才允许使用已有的 SSH 原生 fallback。fallback 通过 SSH 连接目标 Linux 的既有 `app-server-control/app-server-control.sock`；远端核验受保护的 socket 别名与 inode、SO_PEERCRED 同用户、socket 实际 peer 的 `codex` executable、`app-server`/Unix listener 参数、CODEX_HOME 与进程启动代次，不要求 `daemon.pid`，也不启动或重启运行时。若 fallback 连接尚未加入任何线程，显式重连会重新选择当前 Windows hosted endpoint；已有 join 或未知写入回执会阻止切换，避免重复 resume。连接只握手 Bridge 自己的 follower 通道，不重新初始化 Codex runtime；被动读取不触发远端 resume。取消订阅只释放本 Bridge follower，不停止原任务。SSH 代理只支持经过这些核验的 Linux App Server；managed-daemon 生命周期退出仍使用独立的严格 PID 记录规则。

手机显式激活一个尚未被 Windows hosted owner 加载的 SSH 桌面聊天时，Bridge 先通过 `codex://threads/<id>?hostId=<host>` 请求电脑端 Codex 打开该聊天，再重新发现 hosted owner 并核对快照。这个导航只发生在显式激活/发送路径，不发生在后台历史读取或通知观察；在打开请求后的等待窗口内未确认 owner 时不切换到另一执行器，也不发送消息。

旧公开 IPC 和 SSH 原生 fallback 仍覆盖旧版 App、hosted route 不可用或 Windows writer 明确不存在的情况；它们不能覆盖一个已验证的 Windows hosted owner。更多 socket peer 验收边界见[SSH 桌面原生重连修复](2026-12-12-ssh-desktop-native-reconnect.md)。

## Alternatives considered

- 只走 SSH 目标上的 Linux managed daemon 可以沿用已验证的原生接入，但无法优先复用 Windows ChatGPT 当前加载的 SSH 线程；当本机 owner 存在时会选错路由，因此只作为显式且已核验无 owner 后的 fallback。
- 仅凭线程 ID、cwd 或浏览器传来的 hostId 路由最直接，但不能区分两个 SSH host 的同路径项目，也不能证明 Windows native runtime 正持有目标线程；因此需要 App host 归属和 loaded/read 双重核验。
- 每次浏览器重连都对 SSH daemon 执行 `thread/resume` 可以避开旧公开 IPC，但会绕过 Windows App 已有 owner，并可能重新加入另一执行端；因此只允许在原生 owner 明确缺席的显式动作中使用。
- 只接受 Linux managed daemon 的 `daemon.pid` 可提供稳定进程代次，且生命周期 worker 继续使用该约束；但 ChatGPT 持有的有效 App Server 可直接监听受保护 socket 而不生成该记录。代理改用 socket peer 凭据并复核同用户、executable、命令、home 与启动代次，避免为取得 PID 文件而启动第二运行时。
- 仅在手机侧提示用户手动打开远程聊天可以绕过深链接竞态，但不能满足手机启动会话的用途；因此自动打开后等待 hosted owner，确认失败才报告未发送，而不是静默切换 SSH 执行端。

## Testing

- `test_hosted_desktop.py` 49 项通过，包含多个 SSH host 同路径时拒绝歧义 owner、正确 host 快照保留 hostId，以及未知 host 不进入旧路由。
- `test_remote_desktop.py` 增加冷远程聊天自动调用桌面深链接并重新核验 hosted owner 的回归覆盖。
- `test_remote_desktop.py` 19 项、`test_ipc_recovery.py` 26 项（5 项因 Unix 路径替换条件跳过）、`test_desktop_idle.py` 38 项、`test_cli_bridge_integration.py` 54 项、`test_module_boundaries.py` 4 项通过。
- `test_bridge.py` 138 项通过；定向 Bridge 测试也验证已有远端 owner 控件与快照身份不匹配时拒绝连接。
- `test_codex_socket_proxy.py` 5 项通过（Windows 跳过 Linux 专属 SO_PEERCRED 单项）；生产 Windows SSH 代理只读连接 10.17.24.100 成功，确认 Linux home、两条已加载 SSH 会话及其 host 元数据匹配，其中一条状态 active。该诊断只读 `thread/loaded/list` 与不含 turns 的 `thread/read`，没有执行 `resume`、发送、审批或中断。
- Windows Gateway `2.2.3` 已重建并安装；安装目录的 820 个文件与构建逐项匹配，EXE SHA-256 为 `7f9e32e96c1075bf9149f63f96186e1a6b5332f41c17141ee064b1dd3f2c2ee3`，回滚包保存在 `resources/gateway-previous-ssh-proxy-20261214`。启动后 8787 在三个本机地址监听，Bridge 客户端页显示 Codex“已连接／接入配置已就绪”，PID `22036` 保持，未初始化 Codex。
- 未从手机浏览器实际刷新并重新连接该聊天；没有对真实线程执行 `resume`、发送、审批或中断，手机端最终恢复仍待刷新验收。

## Consequences

当 Windows hosted App Server 已加载 SSH 线程且 App 状态能证明 host 时，浏览器复用原 App 的 writer，保留审批、事件和远程 workspace 身份；无需初始化 App、启动第二执行器或恢复线程。手机首次激活冷远程聊天时，Bridge 自动打开电脑端对应聊天并等待同一 hosted writer，因此不再要求用户手动先打开会话。hosted route 明确无 owner 时，显式重连可以接入目标 Linux 上由 Codex App 直接持有的既有 App Server socket；无需 `daemon.pid`、启动第二执行器或扩大生命周期退出权限。旧版兼容和线程、provider、cwd、host 身份核验保持不变。

代价是没有明确 host membership、且 cwd 不能唯一映射到已登记 SSH 项目的线程会被拒绝由 hosted route 接管；此时不会自动猜测 host，也不会被动 resume。SSH fallback 依赖 Linux `/proc`、SO_PEERCRED、私有 Unix socket 布局及 Codex App Server 参数形态，任一身份或状态不确定仍拒绝控制。Codex 后续改变 loaded-thread、host membership 或 socket 布局时，必须更新校验并重新验收。真实目标 owner 与代理握手已只读验证；真实手机浏览器的恢复和发送验收仍待用户刷新页面后确认。
