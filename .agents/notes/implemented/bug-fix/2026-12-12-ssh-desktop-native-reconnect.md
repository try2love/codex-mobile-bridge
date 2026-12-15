# Agent Note: SSH 桌面会话接入原生运行时

Status: implemented

## Problem

Windows Codex 不再提供旧公开 IPC 时，Bridge 的 SSH Desktop 会话仍使用创建时复制的本机 IPC 路径。SSH 与原生 daemon 在线、历史可读，显式重连却等待二十秒并返回 409。本机 hosted stdio 仅承载 local，不能路由远程聊天。

## Decision

远程 Bridge 固定使用原公开 IPC 入口，不复制父实例已经选中的 hosted 管道。保留有效的旧 Desktop IPC；入口不可用时通过 SSH 连接目标 Linux 的现有 Codex App Server 控制 socket。目标侧核验 socket 别名和 inode、SO_PEERCRED 用户、`codex app-server --listen unix://` 进程、启动代次与 CODEX_HOME，再将字节通道绑定到已核验的 socket；不要求 App Server 是 managed daemon，也不启动或重启 daemon。Linux 生命周期控制 worker 仍只接受有 managed-daemon 记录的进程，不因会话代理而放宽退出操作。

保存历史与后台跟随不执行 thread/resume。显式重连在确认聊天由 Desktop 创建、已在该运行时加载且 ID/provider/cwd 与保存记录一致后，使用不带配置覆盖的 thread/resume 加入同一聊天。复用原生事件、审批和桌面操作转换；对外继续保留 Desktop 来源和远程 host。断线撤销本连接控制权，未知写入或未知订阅结果不自动重放。取消跟随只取消本连接订阅，不停止原任务。

原生协议没有原子的“仅已加载时 resume”参数；查验与加入间仍有卸载窗口，通过连接代次、原路径、返回的 sessionId（可用时）及前后身份核验限制，不能宣称该窗口不存在。首次接入不改 App、账号、provider、cwd、模型、权限或动态工具配置。

事件读取线程只更新有界状态，合并发布在独立线程执行，避免回复前的事件被 Bridge 会话锁阻塞。每代发布线程持有独立退出信号；连接重新打开不能复活上一代线程。断线通知携带旧 owner，不能清除新连接。历史复用已有分页和状态校验，不一次性拉取全部聊天正文。

## 历史核对

- [旁路接入调查](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)部分重叠：沿用原 writer 证明和现场事实；本篇只实现 SSH 已存在 Linux daemon 的恢复，不宣称完成跨平台未接管 App 提案。
- [Windows Codex SSH hosted 路由](2026-12-14-windows-hosted-ssh-thread-routing.md)部分重叠：当 Windows App 的 hosted stdio 已加载并能证明 SSH host 时，Bridge 优先跟随该 writer；本篇的 Linux App Server socket 只保留给显式接续在 Windows 路由明确无 owner 后使用。Codex Desktop 可直接持有该 socket 而没有 managed-daemon PID 文件；两种路径都保留原 host 与线程身份核验。
- [本机连接恢复](../../implemented/bug-fix/2026-11-21-desktop-connection-recovery.md)及[显式 IPC 重建](../../implemented/bug-fix/2026-10-30-desktop-ipc-rebuild-and-send-receipts.md)部分重叠，原本机恢复与未知写入规则保留。
- [SSH 离线隔离](../../implemented/bug-fix/2026-10-30-ssh-offline-isolation-and-backoff.md)与[元数据重试](../../implemented/bug-fix/2026-11-16-passive-metadata-retry.md)处理其他故障，保持原决定。没有完全吸收或过时而需删除的记录。

## Alternatives considered

- 只更新远程对象的本机管道路径：改动最小，但当前 hosted 接口明确拒绝 remote host，不能恢复远程执行连接。
- 把 Desktop 聊天标记成 CLI，复用任意历史恢复：接入代码更少，但会改变来源与能力并可能启动另一执行器，因此拒绝。
- 重启远端服务或不断延长等待：可消除部分临时断线，但不能补齐已移除 IPC，且会干扰原任务。

## Testing

- `test_remote_desktop.py` 15 项通过，覆盖旧 IPC、被动读取零 resume、身份不匹配、未知结果不重放、隔离取消、断线换代、服务接受首帧及旧发布线程退出。
- 既有 hosted Desktop 48 项、资源 5 项、CLI 集成 54 项、平台架构 4 项、桌面空闲检查 38 项通过；CLI session 执行 82 项，其中 81 项通过、1 项跳过。模块边界检查通过，未增加例外。
- Bridge 138 项回归有两处首页超时，属于同一测试；单独重跑该测试通过。首次资源摘要生成实测源码约 6 秒、成品目录约 10 秒，超过原 3–5 秒时限，缓存后约 60 毫秒。该次整组结果保留为未全绿，未修改静态资源行为。
- `scripts/smoke-ssh-desktop.py` 在 Linux 0.174.0 自有原生进程和 loopback 合成模型上 7 项通过：同进程加入、原 owner 看到发送完成、双方收到审批且禁止重复回复、中断、独立重连及断开保留原任务与配置。
- `test_codex_socket_proxy.py` 5 项通过（Windows 跳过 Linux 专属 SO_PEERCRED 单项）。生产 SSH 代理经 Windows OpenSSH 对 10.17.24.100 只读握手成功，读取 loaded 列表与两条线程的无正文元数据；两条均匹配已保存 SSH host，其中一条状态 active。没有执行 `thread/resume`、发送、审批或中断。
- Windows 冻结成品健康检查、密码登录、首页 nonce 和脚本加载通过。最终成品首次首页约 2.8 秒，再次约 46 毫秒。
- 真实目标原聊天通过源码适配器显式接续耗时 0.766 秒，状态 idle、身份保持，未发送模型输入；仅取消本次验证订阅。脱敏结果在 `.local/investigations/20261212-ssh-reconnect/live-recovery.json`。
- 已备份并替换 Windows 正式安装中的 gateway 运行包，主版本仍为 2.2.3；成品 SHA-256 为 `fd7ec48cd32a9535aa0593d21148f257427c046c7201ce65313efe37f8543756`。只正常退出并启动 Bridge 控制面板和网关，本机 Codex App、保留的 adapter、原生 CLI 与远端 daemon 的进程代次保持。
- 正式网关经原局域网入口、临时配对和 CSRF 校验，目标重连接口返回 200，耗时 0.594 秒；连续读取及数分钟后的再次检查均为 connected、idle、canSend，无 connectionError。source/runtime 仍为 desktop，provider 为 magpie，cwd 与模型保持。SSH online/failures=0，云连接 connected、Web 准入仍允许。临时验证登录已退出；未向真实聊天发送输入。
- 更新前后配置摘要比较只有云连接运行状态文件变化，账号、认证、绑定及配置文件保持。备份、安装结果与现场回执位于 `.local/ssh-desktop-repair-20261213/`，安装资源目录保留 `gateway-before-ssh-repair-20261213` 回退副本。455 篇笔记的结构、链接与归档封印检查通过。

## Consequences

旧 IPC 缺失时，已加载的远程 Desktop 聊天可通过原生通道继续使用，后台读取仍不能主动恢复聊天。代价是维护依赖 Linux `/proc`、Unix socket、SO_PEERCRED 和 Codex App Server 参数形态的 SSH 代理；Linux 以外的 SSH 原生 fallback 暂未验收，旧 Desktop IPC 保留。运行时协议可能变更，身份或状态不明确时拒绝控制。进程与会话身份核验不等于操作系统提供了 App 代理与每条聊天的原子归属证明；上游若增加仅订阅或原子加载条件接口，应重新评估 resume 窗口。生命周期退出操作仍要求 managed-daemon 身份。成品 HTTP 验证不等于 iPhone 真机界面验收。
