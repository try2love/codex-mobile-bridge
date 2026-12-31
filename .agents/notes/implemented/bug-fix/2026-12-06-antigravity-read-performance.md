# Agent Note: Antigravity 桥接读取性能优化

Status: implemented

## 问题

1. `bridge/platforms/antigravity.py` 对系统全部非 Antigravity 进程执行 `Path.resolve()` 与 `/proc/<pid>/environ` 检查，且单次 `detail` / `account` / `catalog` / `tasks` 反复全量扫描 `/proc`（包括未运行的 `ide` / `cli` 表面），已信任的 AppImage 运行时每次重算 SHA-512 与父进程链。
2. `bridge/clients/antigravity/cli_session.py` 将纯只读 RPC（如 `GetUserStatus`、`GetAllCascadeTrajectories`）锁在 30s `SendUserCascadeMessage` 写锁 `self._lock` 上，且内部只读缓存读取执行大量 `copy.deepcopy`。
3. `bridge/clients/antigravity/adapter.py` 与 `store.py` 单次请求重复探测 `available()` 与构建无关 `_session()`，且未缓存 `annotations/*.pbtxt` 与 `discover_projects()`。

## 决策

从只读历史启动原客户端后，先核对所选入口的服务，再等旧读取结束，重读原会话。服务就绪只触发检查。会话权限仍由最新详情决定。退到后台或离线时暂停，离开会话后取消。超时只能重新检查，不能自动再启动一次。

在同一次详情读取里，同一来源只查找一次原生服务。线程和请求结束时丢弃查找结果，每次原生调用前后仍核验进程、映像与监听者。读取账号和写入前的身份核验继续走实时接口。校验失败后移除对应来源，下一次调用重新查找。

桌面会话发送消息、切换模型和提交审批后保留当前时间线的订阅、展开状态和阅读位置，旧快照不能覆盖回执后的新状态。短时间内重进同一已确认就绪的聊天时，客户端可保留连接标识，历史预览仍不提供写权限。网关、登录身份和接入变化时丢弃这份临时状态。

按 [#332](https://github.com/try2love/codex-mobile-bridge/pull/332) 复核 CLI 和 IDE 历史来源。原生步数按来源读取，过程与正文分页沿用后台读取，不额外查询账号。步数相同也可能发生结果替换。共享历史层只在明确空闲、没有待处理请求、日志修订仍一致时允许复用已核验的磁盘切片。监听到运行中、状态未知或新请求即撤销空闲证明。校验期间被淘汰的视图要求重新读取。

翻页在同一份日志版本上短时复用解析结果和大字段偏移，限制缓存大小并随元数据改变失效。回滚和分叉仍直接读取日志。只在已确认原生列表缺少该会话、空闲且没有日志时跳过过期尾部探测，避免遗漏近期未写入日志的错误。尾部可选请求返回缺失时保留端点缓存。设置替换成功后再发布内存结果，连接数与空闲读包时间单独设限。

过程与正文切片仅复用由两份日志版本及相同接入身份共同验证的空闲视图，保留最终版本复查和过期时间。运行中即使步数未变，也可能产生未写入日志的活动，仍回读详情。普通详情、最近消息和通知各自保留原刷新条件。

- `bridge/platforms/antigravity.py` 先按映像名过滤无关进程。原生服务地址缓存命中时复查进程世代、[安装来源](2026-11-18-antigravity-appimage-runtime.md)与监听者。正缓存保留 3 秒，负缓存保留 2 秒，已验证 AppImage 运行时缓存保留 5 秒。主程序、清单等必要证据失效时不得等缓存自然过期。Linux `_listener()` 优先比对目标 socket inode，`invalidate_endpoint_cache()` 支持按来源失效。
- `cli_session.py`：纯只读 RPC 移出 `self._lock`（保留写操作严格序列化且不重试），拆分 `_trajectories_lock` / `_quota_lock`，内部只读路径免除重复 `copy.deepcopy`（保留公开 `user_status()` / `quota_snapshot()` 拷贝隔离与 `0f8a54ad` 写前强制原生刷新）。
- `adapter.py` & `store.py`：增加请求级 `_request_scope()` / `_available()` 复用并跳过无须 `_session()` 的分支（保持 `detail` `account_scope()` 强制刷新以兼容写前身份核验）；为 `_read_annotation_pbtxt()` 增加 512 条 `(path, mtime_ns, size)` LRU 缓存；为 `discover_projects()` 增加 5s TTL + DB stat 失效缓存。

审批核验在同一 `_trajectories_lock` 临界区内完成即时读取及元数据消费；查询期间缓存代际变化时拒绝本次响应，禁止回退到未被新摘要替换的 `_waiting_cache`。这也覆盖其他来源停止任务导致的全局代际变化。调用者刷新后可重新提交，桥接不自动重放审批。原生进程身份校验仍独立保留。

## 备选方案

曾评估在只读 `detail` 中跳过 `account_scope()` 强制原生刷新，但 `manager.py` 的 `offline_delivery()` 依赖 `detail['draftAccountIdentity']` 作写前授权校验，故保持强制刷新，仅调整顺序使后续展示查询命中刚预热的 `_user_status_cache`。

将代际按来源拆分可减少无关停止带来的拒绝，但仍需保证即时摘要与审批元数据来自同一次成功发布；当前保留已有缓存代际策略，在审批边界明确拒绝失效结果。恢复所有只读 RPC 的全局写锁会重新阻塞读取，且停止操作本来使用独立锁，故不采用。

## 影响

热读延迟显著下降（`status` 14.8→2.8 ms、`list` 29.5→7.9 ms、`account` 93.2→18.6 ms、`detail` 133→33 ms、`tasks` 148→64 ms、`catalog` 142→55 ms），不放宽任何安全边界或写入校验。

## 验证

回归覆盖两个来源共用原生会话编号、过程缓存未命中、日志不变时出现待办、读取途中淘汰缓存，以及空闲会话复用正文和工作目录。

已在独立 PR 分支执行 `scripts/check-boundaries.py`、`test_antigravity*.py`、`test_pr297_safety_regressions.py` 与笔记格式校验。

新增 `test_antigravity_waiting_concurrency.py` 使用生产审批、停止和 RPC 身份检查，只有端点及 HTTP 回复由夹具提供。覆盖 APP/CLI/IDE 并发停止、审批消失和父会话变化；修前 CLI/IDE 的 4 个子用例错误放行，修后均拒绝且审批 RPC 为零，用户再次显式核验可提交一次。该回归与安装的 Antigravity 版本无关，不代表登录客户端真机操作验收。
