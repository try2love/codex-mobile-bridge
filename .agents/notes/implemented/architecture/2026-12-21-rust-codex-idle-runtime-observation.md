# Agent Note: Rust Codex 全局空闲态只读观察

Status: implemented

## Problem

Rust 账号事务需要盘点所选 Codex runtime 中的全部已加载会话，而只读单线程状态无法证明其他线程、审批、后台终端或目标状态为空闲。仅检查进程是否存在也不能证明当前没有工作。与此同时，Bridge 不应为这个观察启动 Codex daemon、创建自己的管理 IPC，或把瞬时读取伪装成跨写入的独占锁。

## Decision

`bridge-codex::observe_idle_runtime` 只连接已经运行且 owner 可核验的本机 Codex app-server，并在完整观察前后复核同一 owner。它遍历最多 64 页、每页最多 200 条的 `thread/loaded/list`，拒绝重复 ID、无效游标、未完成分页与变化的会话集合；每条线程检查 runtime status、至少一种完整 requests/pendingRequests 数组、active flags、turn status、后台终端分页和 goal。只有 `thread/goal/get` 明确返回 method-not-found 可按可选能力忽略；其他错误、活动状态和未知结构均失败关闭。单次观察整体限时 30 秒。

该 API 仅提供瞬时只读观察，不创建写入锁、不枚举持久化 unknown 写回执，也不授权账号切换。Tauri 账号写入接入前仍须由共同事务门禁串行化全部 Codex 写操作，并在派发前盘点活动任务、审批及未决回执；观察之后发生的任务变化必须由事务层防止竞态。

## Testing

`cargo test --locked -p bridge-codex --lib` 在 Windows 与 Debian WSL Linux 文件系统构建副本各通过 131 项、忽略 1 项。新增合成用例覆盖空列表、稳定空闲线程、重复/变化列表、活动线程、缺失或待处理请求、active flags、活动或畸形 turn、后台终端/游标、活动或畸形 goal，以及仅忽略 method-not-found。没有连接真实 Codex、切换账号或授权配置写入。

## Alternatives considered

只读取目标会话更便宜，但会漏掉同一 Codex runtime 中的其他活动线程。只信任进程快照或 Web 展示状态不能证明任务空闲。现在直接从 Tauri 调用观察并执行账号写入虽可减少步骤，但缺少全局写锁与持久化未知结果盘点，不能排除检查与写入之间的竞争，因此本切片只提供只读端口。

## Consequences

后续 Rust 账号事务获得有界、owner-bound 的全量任务观察基础；Codex 协议变化、状态未知、列表抖动或超时都会阻止调用方把环境判为空闲。代价是多个 loaded thread 的双轮检查可能超过 30 秒并失败关闭。观察结果本身不具备授权效力；当前真实 Codex owner/任务以及 CC Switch/Magpie 的账号切换行为均未验收。
