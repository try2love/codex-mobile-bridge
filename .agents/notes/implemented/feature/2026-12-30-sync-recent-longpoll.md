# Agent Note: recent 同步支持长轮询并压缩未变化响应

Status: implemented

## Problem

对话页停在打开状态时，客户端只能等服务端推送帧，再发一次 `recent` 请求。推送和请求之间有两段固定空档；条件请求即使内容没变，也要返回约 20KB 的索引、回合和文件列表。`watch` 模式已经支持 `waitMs`，`recent` 还是一次性读取。

## Decision

`recent` 接受 `ifVersion` 和 `waitMs`（上限 8000ms），与 `watch` 共用同一组同步参数校验。桌面会话的 recent 路由在带 `ifVersion` 和 `waitMs` 时进入长轮询：读取一次当前页，用 `sync_watch_source` 的探针等待源变化，超时或源变化后重读并重新校验授权。

等待结束时版本没变，只返回紧凑响应：版本、会话与 meta 元数据、通知书签和能力字段，加上 `notModified`、`waitSupported`、`waited`，不带索引、回合和文件。版本变了返回完整新页，同样带 `waitSupported` 和 `waited`。普通非桌面 `/sync` 路由忽略 `waitMs`，按一次性读取处理。

活跃会话的转写可能边写边读。服务端在长轮询内部对读取抛出的 `ValueError` 重试 3 次（间隔 50ms）；仍失败时，初始读取返回紧凑的未变化响应，唤醒后的读取沿用上一份结果，不把并发变化当成 400 抛给客户端。

客户端 `readChange` 使用 `waitMs=8000` 循环挂起下一次等待。只有错误文案是「无效同步参数 / 无效参数」的 400 才视为旧网关，关闭长轮询并退回普通读取；其他 400 视为读取期间历史变化，最多重试 3 次（间隔 150ms）且保持长轮询。收到紧凑响应时跳过 `reconcile`，只合并元数据；元数据签名不变时不重画。普通 `notModified` 响应（没有 `waited` 标记）仍交给原有缓存合并流程。

## Alternatives considered

- 只缩短轮询间隔：仍要经过推送帧和一次 GET，空档和 20KB 响应都在。
- 让客户端直接轮询源文件：客户端拿不到宿主文件，也不应绕过网关授权。
- 把任意 400 都当作旧网关：活跃会话的并发写读会永久关闭长轮询。
- 把紧凑响应当普通 `notModified` 写入缓存：会覆盖缓存页并触发重建。

## Consequences

旧网关不认识 `waitMs` 会返回 400，新客户端自动退回普通读取。桌面会话的 recent 请求可能最多挂起 8 秒；授权在等待前后各校验一次，撤销后不返回数据。非桌面路由和其他同步模式行为不变。紧凑响应只有元数据，客户端不能据此更新行或回合。

## Verification

`tests/test_session_sync.py` 覆盖参数校验、到期紧凑响应、源变化唤醒完整新页、并发读取重试与持续变化降级。`tests/chat-sync-longpoll.test.cjs` 覆盖紧凑响应不写缓存、`waitMs` 不拆分缓存键、长轮询循环、旧网关降级、并发 400 重试和元数据合并。相关前端同步与缓存测试（`sync-file-links`、`list-sync`、`chat-history-batch`、`chat-prefetch`、`chat-reading`、`mobile-chat-recovery`）全部通过。

## 相关记录

- `watch` 的 `waitMs` 与等待源由既有同步实现提供；本笔记只新增 `recent` 的长轮询与紧凑响应。
