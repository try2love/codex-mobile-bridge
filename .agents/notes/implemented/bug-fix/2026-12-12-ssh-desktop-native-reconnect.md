# Agent Note: SSH 桌面会话接入原生运行时

Status: implemented

上游发布线的 Linux 原生代理依赖旧 Direct CLI 控制器。[Rust/Tauri 分支同步决定](../process/2026-12-28-upstream-preview4-rust-tauri.md)沿用原 Desktop owner 检查，受管 SSH 由 Rust 只读助手提供历史。下文原生代理与验收脚本仅对应上游发布线。

## Problem

Windows Codex 不再提供旧公开 IPC 时，Bridge 的 SSH Desktop 会话仍使用创建时复制的本机 IPC 路径。SSH 与原生 daemon 在线、历史可读，显式重连却等待二十秒并返回 409。本机 hosted stdio 仅承载 local，不能路由远程聊天。

## Decision

根据 [#321 的独立服务场景](https://github.com/try2love/codex-mobile-bridge/pull/321/commits/025bd67f1826c52f67fb3f76a2c6f686b4589cff) 单独适配 Linux。只有受管 PID 文件确实不存在时才从已连接的 Unix 套接字核验对端、进程代次、可执行文件、唯一监听路径和配置目录。保留原有受管服务校验，损坏记录不触发回退。独立服务仅可接续已有线程，不能据此取得重启或维护能力。没有加入 Windows 主动打开聊天。合成 Linux 文件系统验证了配置目录、监听和损坏记录，真实 Linux 对端仍需另验。

从列表再次点开留在内存里的 SSH 桌面聊天时，前台可以重连原会话。网关复核启用状态、别名和来源，收到匹配的桌面快照才报告成功。来源已变、归属不明或原会话未加载时保留历史，不启动 CLI 或另开窗口。并发点击共用本次连接检查，刷新与被动跟随不升级为主动接续。被动探测已连接原生服务时，先重新检查桌面持有者，桌面端点明确缺失才沿用刚建立的原生连接。

同一聊天并发打开和首屏同步共用一次来源核验。列表与来源、历史修订与有变化的最近窗口分别合并为一次读取。POSIX 网关为每个 SSH 存储实例单独创建私有控制套接字，只对被动列表和历史读取启用短时复用。手动重试、停用和关闭时弃用套接字。身份核验、写入和终端不走这个复用路径。

桌面订阅可能在发送返回前或返回后收到首份快照。跟随前绑定已核验的持有者，忽略同主机其他发送方的快照。显式重连沿用被动跟随的快照等待上限，获得匹配的快照才确认连接。控制目标与绑定冲突时拒绝发送。

按 [@mc373906408 的 #321](https://github.com/try2love/codex-mobile-bridge/pull/321) 支持当前桌面应用承载的 SSH 会话。按原配置发现桌面端，沿用账号范围内已启用主机列表，已加载线程还须有明确主机归属或唯一项目匹配。订阅与控制都绑定主机，远程快照要与保存的目录、提供商和线程一致。窗口显示已连接不代表可对其中任一会话写入。

端点明确不存在或原生明确报告未加载，才可在原入口显式尝试远端原会话。身份冲突、超时、权限错误、已加载但主机不明不触发回退。仍在跟随其他桌面会话时保留当前执行端。确认没有加入远端会话后，显式重连会重新检查桌面持有者。被动跟随不启动新执行端，不重发控制请求。

远程 Bridge 固定使用原公开 IPC 入口，不复制父实例已经选中的 hosted 管道。保留有效的旧 Desktop IPC；入口不可用时通过 SSH 连接目标 Linux 已存在的 managed daemon。目标侧复用已有 PID、进程代次、home、socket 权限与 SO_PEERCRED 核验，字节通道绑定核验过的 socket，不启动或重启 daemon。

保存历史与后台跟随不执行 thread/resume。显式重连在确认聊天由 Desktop 创建、已在该运行时加载且 ID/provider/cwd 与保存记录一致后，使用不带配置覆盖的 thread/resume 加入同一聊天。复用原生事件、审批和桌面操作转换；对外继续保留 Desktop 来源和远程 host。断线撤销本连接控制权，未知写入或未知订阅结果不自动重放。取消跟随只取消本连接订阅，不停止原任务。

原生协议没有原子的“仅已加载时 resume”参数；查验与加入间仍有卸载窗口，通过连接代次、原路径、返回的 sessionId（可用时）及前后身份核验限制，不能宣称该窗口不存在。首次接入不改 App、账号、provider、cwd、模型、权限或动态工具配置。

事件读取线程只更新有界状态，合并发布在独立线程执行，避免回复前的事件被 Bridge 会话锁阻塞。每代发布线程持有独立退出信号；连接重新打开不能复活上一代线程。断线通知携带旧 owner，不能清除新连接。历史复用已有分页和状态校验，不一次性拉取全部聊天正文。

## 历史核对

- [旁路接入调查](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)部分重叠：沿用原 writer 证明和现场事实；本篇只实现 SSH 已存在 Linux daemon 的恢复，不宣称完成跨平台未接管 App 提案。
- [本机连接恢复](../../implemented/bug-fix/2026-11-21-desktop-connection-recovery.md)及[显式 IPC 重建](../../implemented/bug-fix/2026-10-30-desktop-ipc-rebuild-and-send-receipts.md)部分重叠，原本机恢复与未知写入规则保留。
- [SSH 离线隔离](../../implemented/bug-fix/2026-10-30-ssh-offline-isolation-and-backoff.md)与[元数据重试](../../implemented/bug-fix/2026-11-16-passive-metadata-retry.md)处理其他故障，保持原决定。没有完全吸收或过时而需删除的记录。

## Alternatives considered

- 只更新远程对象的本机管道路径：改动最小，但当前 hosted 接口明确拒绝 remote host，不能恢复远程执行连接。
- 把 Desktop 聊天标记成 CLI，复用任意历史恢复：接入代码更少，但会改变来源与能力并可能启动另一执行器，因此拒绝。
- 重启远端服务或不断延长等待：可消除部分临时断线，但不能补齐已移除 IPC，且会干扰原任务。

## Testing

浏览器回归覆盖从列表重进、重复点击、草稿保留、切换到只读和 CLI 来源。服务回归覆盖未启用主机、身份冲突、桌面恢复、连接不确定、被动读取后的握手复用与首屏读取次数。SSH 实机只读测速仅验证空命令和项目元数据汇总，未启动或接管真实聊天。

隔离的路由、IPC、桥接和生命周期测试覆盖同目录多主机、按账号关闭的主机、未登记主机、失效证据、重选持有者和未知结果。回环测试不能证明特定 Windows 安装已暴露其 SSH 线程。本轮未连接实际 SSH 主机或真实聊天。

本地回归使用隔离会话，覆盖被动观察、断开与重连、接收首帧、身份变化、撤销订阅和结果未知的请求。运行 `test_remote_desktop`、`test_hosted_desktop`、`test_resource_layout`、`test_disabled_observers`。Windows 到 Linux 的实机记录来自 [原贡献 #321](https://github.com/try2love/codex-mobile-bridge/pull/321)，不代表其他平台或当前集成版本的实机结果。

## Consequences

旧 IPC 缺失时，已加载的远程 Desktop 聊天可通过原生通道继续使用，后台读取仍不能主动恢复聊天。代价是维护一条明确限定于 Linux managed daemon 的协议适配路径；Linux 以外的 SSH 原生 fallback 暂未验收，旧 Desktop IPC 保留。运行时协议可能变更，身份或状态不明确时拒绝控制。进程与会话身份核验不等于操作系统提供了 App 代理与每条聊天的原子归属证明；上游若增加仅订阅或原子加载条件接口，应重新评估 resume 窗口。成品 HTTP 验证不等于 iPhone 真机界面验收。
