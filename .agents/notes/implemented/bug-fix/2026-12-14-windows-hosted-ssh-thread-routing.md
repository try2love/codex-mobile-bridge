# Agent Note: Windows Codex SSH hosted 路由

Status: implemented

## Problem

Windows Codex App 可以让聊天使用 SSH 工作区。Bridge 为 SSH host 创建独立会话路由，但原路由只尝试旧公开 Desktop IPC；端点失效时会转向 SSH 目标上的 Linux daemon。Windows App 显示已连接，只能证明本机 hosted adapter 就绪，不能证明某个 SSH 线程属于它；反过来，忽略这个 adapter 也会漏掉由 Windows App 当前持有的 SSH writer，导致浏览器报告远程原生连接不可用。

## Decision

SSH host 的 `RemoteDesktopIPC` 使用本机 Codex home，并先重新发现经进程和 token 核验的 hosted endpoint，再尝试旧公开 IPC。hosted owner 路由只对已登记的 SSH host 开放。适配器先确认线程当前已由原生 runtime 加载，再读取不含历史正文的 `thread/read`；`AppHosts` 必须通过明确的线程 host/project 归属或唯一远程项目路径确认 host。订阅与快照始终携带同一 hostId。

远程 Bridge 收到快照后，还要核对其 SSH 保存记录中的线程 ID、cwd 和 provider，匹配后才授予控制权。来源、host 或 writer 无法核验时拒绝路由，不按同一线程 ID猜测执行端。hosted owner 存在时只跟随该 owner，不发送 `thread/resume`、`turn/start` 或配置覆盖。

用户显式重新连接时，hosted endpoint 不可用或返回明确无 owner，才允许使用已有的 SSH 原生 fallback。若 fallback 连接尚未加入任何线程，显式重连会重新选择当前 Windows hosted endpoint；已有 join 或未知写入回执会阻止切换，避免重复 resume。连接只握手 Bridge 自己的 follower 通道，不重新初始化 Codex runtime；被动读取不触发远端 resume。取消订阅只释放本 Bridge follower，不停止原任务。

旧公开 IPC 和 SSH 原生 fallback 仍覆盖旧版 App、hosted route 不可用或 Windows writer 明确不存在的情况；它们不能覆盖一个已验证的 Windows hosted owner。

## Alternatives considered

- 只走 SSH 目标上的 Linux managed daemon 可以沿用已验证的原生接入，但无法优先复用 Windows ChatGPT 当前加载的 SSH 线程；当本机 owner 存在时会选错路由，因此只作为显式且已核验无 owner 后的 fallback。
- 仅凭线程 ID、cwd 或浏览器传来的 hostId 路由最直接，但不能区分两个 SSH host 的同路径项目，也不能证明 Windows native runtime 正持有目标线程；因此需要 App host 归属和 loaded/read 双重核验。
- 每次浏览器重连都对 SSH daemon 执行 `thread/resume` 可以避开旧公开 IPC，但会绕过 Windows App 已有 owner，并可能重新加入另一执行端；因此只允许在原生 owner 明确缺席的显式动作中使用。

## Testing

- `test_hosted_desktop.py` 49 项通过，包含多个 SSH host 同路径时拒绝歧义 owner、正确 host 快照保留 hostId，以及未知 host 不进入旧路由。
- `test_remote_desktop.py` 19 项、`test_ipc_recovery.py` 26 项（5 项因 Unix 路径替换条件跳过）、`test_desktop_idle.py` 38 项、`test_cli_bridge_integration.py` 54 项、`test_module_boundaries.py` 4 项通过。
- `test_bridge.py` 138 项通过；定向 Bridge 测试也验证已有远端 owner 控件与快照身份不匹配时拒绝连接。
- Python 源码编译检查通过。模拟 IPC 不能证明当前 Windows Codex 安装的 App Server 会把目标 SSH 线程暴露为已加载线程；未对真实聊天执行重连、resume 或发送，也未安装、重启或部署网关。

## Consequences

当 Windows hosted App Server 已加载 SSH 线程且 App 状态能证明 host 时，浏览器复用原 App 的 writer，保留审批、事件和远程 workspace 身份；无需初始化 App、启动第二执行器或恢复线程。hosted route 不可用时仍保留旧版兼容和受限的显式 Linux fallback。

代价是没有明确 host membership、且 cwd 不能唯一映射到已登记 SSH 项目的线程会被拒绝由 hosted route 接管；此时不会自动猜测 host，也不会被动 resume。Codex 后续改变 loaded-thread 或 host membership 元数据时，必须更新校验并重新验收。Windows 真机 App Server 的远程线程枚举与实际 browser/chat smoke test 仍待单独确认。
