# Agent Note: Tauri 全局写操作门禁

Status: implemented

## Problem

桌面进程内的 Codex、Claude、配置和登录启动写入分别有会话锁或局部回执；账号切换即使之后复用持久回执，也可能与另一条写路径并发。单个 live session 的互斥不能覆盖不同会话、不同 provider 和资料配置写入。

## Decision

`bridge-desktop::Console` 持有进程内共享 Tokio 写门禁。Codex 新建、恢复、发送、重命名、停止、审批回应、异步问题回应和模型设置，Claude 恢复/发送/停止，SSH HostId typed send/stop，以及资料 Profile、语言和登录启动保存，均在产生副作用前取得同一门禁；只读历史、目录、状态和诊断不取得该门禁。现有按会话操作锁、Claude 恢复锁、SSH 单写入槽和 SQLite Journal 继续负责各自的顺序与幂等，不能替代全局门禁。

账号切换接入时必须先取得这把门禁，再执行 owner/任务盘点与 `AccountSwitchJournal` 阶段事务；门禁不跨进程，不能替代外部 CC Switch/Magpie 所有权核验，也不能把 unknown 结果变成成功。Linux CLI 与 Gateway 进程尚未接入桌面 Console，不共享该锁。

## Testing

`bridge-desktop` 单测增加门禁阻塞/释放用例，确认第二个持有者在第一个释放前不会获得锁。Rust Codex 定向测试仍为 131 项通过、2 项忽略；Windows 本机 `cargo test --locked -p bridge-codex --lib` 通过，`cargo clippy --locked -p bridge-codex --lib -- -D warnings` 无问题，边界检查通过 12 个包。

本地 SSH send/stop action 也在连接远端前取得相同门禁；`codex_remote_writes_share_the_desktop_global_write_gate` 验证门禁持有时写请求阻塞，释放后才执行后续 helper 检查。Windows 与 Linux desktop 路由全测分别为 116/112 项通过。

## Alternatives considered

只依靠每个 `LiveCodexThread` 的局部操作锁无法阻止另一个会话或配置保存与账号切换交叉。把锁放进 SQLite 只会串行回执事务，不能覆盖尚未预约回执的原生发送。新建常驻管理进程或命名管道会违反桌面退出即整体退出和无 Bridge IPC 的边界，因此使用 Tauri 进程内异步锁。

## Consequences

桌面写操作在同一进程内按顺序执行，账号事务后续可以在统一入口阻止并发写入；只读操作不被无关写入长期占用。代价是一个长时间的原生发送/恢复会暂时阻塞其他桌面写操作，且崩溃时只能依靠持久 Journal 恢复未知结果。跨进程或外部 provider 仍须独立的 owner、身份和任务状态核验。
