# Agent Note: Antigravity 后端契约、缓存、.pbtxt 与 Hook IPC 修复

Status: implemented

## 问题

1. 确定性前置校验失败在 `adapter.py` 中抛出普通 `ValueError` / `BridgeUnavailable`，与真实原生超时共混为永久 `unknown` 收据并阻塞后续操作。
2. 默认模型会话（`model=''`）调用 `goal` / `compact` 时将空字符串传入底层的严格模型解析而报错。
3. 非运行表面的无守卫 `account_scope()` 与未优先命中缓存的 `quota_snapshot()` 造成高频 `GetUserStatus` 警告与扫描阻塞；8 MiB 统一响应上限在长会话 `GetCascadeTrajectoryGeneratorMetadata` 上持续失败；`read_annotation_pbtxt()` 按行锚定无法解析单行 protobuf 文本格式。
4. `_hook_session` 依赖顶层 300 条会话遍历；Stop Hook 续写轮次未提升或错附撤回锚点；`stop` / `stop-task` 在 `finally` 中等待主发送锁 `self._lock`；`archive` / `archive-state` 未捕获 `sqlite3.DatabaseError`；默认模型会话缺少 `quotaAvailable` 标记；`tasks` 缺少实时存活对账与有界详情读取；`hook_ipc.py` `q-{idx}` 匹配与持久化顺序不够原子。

## 决策

- `adapter.py` 在实际执行原生变更前的确定性预检失败统一抛出 `ResumePreflightBlocked`（由 `manager.py` 记录为 `blocked`）；在适配器边界将会话空默认模型规整为 `None`，同时保留 `cli._model('')` 对显式空参数的严格拒绝契约（参见 `2026-11-14-model-catalog-manual-fallback.md`）。
- 为 `account_scope()` 补充 `self.cli.available(surface)` 守卫并增加 30s `_user_status_cache`；为 `GetCascadeTrajectoryGeneratorMetadata` 放宽至 64 MiB 且按 `(surface, cid, step_count)` 缓存（含冷会话 404 / 超限负缓存，避免 15s 轮询刷屏）。
- 使用完整 protobuf text-format 词法扫描重写 `read_annotation_pbtxt()`；`_hook_session` 改用 O(1) 多表面数据库查找且坚持隔离校验；Stop Hook 续写提升为用户轮次但不附加 `revertStepIndex` / `revertMessageId`（遵循 `store.revert_anchor` 仅支持 `USER_INPUT` 的契约）。
- 拆分轻量化叶子锁 `self._cache_lock`，保证 `stop` / `stop-task` 立即失效缓存且不被长时间发送阻塞；完善 `hook_ipc.py` clone-save-swap 原子保存、`q-{idx}` 解析与 `HEARTBEAT_TTL=300s`（仍严格要求 `has_recent_heartbeat(key)`，不采用非严格 `prune_orphaned_queues`）。
- 增加 `quotaAvailable` 布尔标记（严格不做模型家族猜测，遵循 `docs/quota-display.md`）；`tasks` 列表对账实时 `running_child_cids()` 并提供路径隔离、拒绝符号链接、64 KiB 截断上限的 `?taskId=` 详情读取（含只读 `swarm:board`）。

## 验证

在独立 PR 分支执行 `scripts/check-boundaries.py`、`test_antigravity_*.py`、`test_desktop_interrupts.py` 与 `test_module_boundaries.py`。

## 备选方案

本轮集成保留本 PR 的主体方案，没有重新选择平台或接入路线；缓存、Hook 和队列恢复的实际备选与取舍见[集成回归修正](2026-12-04-pr292-299-integration-regressions.md)。

## 影响

显示缓存不再参与写前身份判断；严格 Hook 路径和完整日志回退保留原归属与读取边界。 后续修正与验证范围见[集成回归修正](2026-12-04-pr292-299-integration-regressions.md)。

## 大型记录的分页与回合边界

超过 16 MiB 的 compact 日志原先不进入缓存，每次翻页都要重新解析所有步骤。原生分支位置还会为每个原生提问遍历全部显示回合，长会话中的开销随回合数平方增长。

`model.compute_turn_fork_points` 按已有的两组有序位置单向推进，保持原生范围内只有最后一条显示回合可分支、运行中末轮不可分支的约束。大日志的冷读仍需按顺序处理原生回退，`store.py` 复用相同的分支裁剪逻辑，仅为展示分页保留 `IndexedStep` 的位置、回合起点、时间、状态、工具存在性和模型。索引本身也受既有容量和过期限制，取页时核验路径和打开的文件版本、字节长度和步骤编号，之后才按需补齐完整记录。真实的撤回、分支操作继续独立读取原生证据。直接加大正文缓存会增加长期驻留内存，从尾部猜测有效步骤又可能展示已回退的分支，因此都不采用。

`tests/test_antigravity_perf_store.py` 覆盖包含回退、追问和活动状态的跨页比对，替换同样大小的文件时拒绝旧位置。约 17 MiB 合成记录连续五页从五次全量解析降为一次，六百条内容没有重复；另以 6,000 组输入比对旧分支结果。Antigravity 源码测试通过 362 项，Linux 专属夹具在 macOS 跳过；未启用实际 Gemini 任务。

Windows 上，同一文件的路径和打开句柄可能返回不同的文件标识，导致大日志首次建索引就报“历史读取期间发生变化”。`_stat_sig` 在排除符号链接和非常规文件后重新打开路径，与建索引、取页时一样使用句柄元数据。每次校验都重新打开，保留了同大小文件替换检测。回归测试模拟路径标识与句柄不同，并与原有的文件替换测试一起验证。
