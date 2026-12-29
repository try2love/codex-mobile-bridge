# Agent Note: Claude 会话列表缓存、新鲜度契约与 Desktop/CLI 去重

Status: implemented

## 问题

手机端每 5 秒轮询一次会话列表。Claude Desktop 的 `mobileList` RPC 在 1000 条以上会话时需要约 1 秒，直接挡在请求路径上；同时 Desktop 的 code 会话和 Claude Code CLI 共用同一份 JSONL，CLI 扫描会把同一会话再列一遍。为轮询加缓存和去重后，必须明确哪些调用方可以读旧快照、写操作后如何失效，以及后台刷新和写操作并发时怎样避免把写前数据写回缓存。

## 决策

普通 `list` 请求使用进程内列表缓存：2.5 秒内直接复用；超过 2.5 秒但不超过 30 秒时先返回旧快照，并在后台启动一次刷新；超过 30 秒或缓存为空时同步合成。后台刷新失败保留上一份可用列表并写日志。

需要当前状态的调用方显式传 `fresh: true` 跳过缓存并同步合成：系统通知轮询、退出或重启客户端前的空闲检查（Windows 原生确认路径）、适配器自身的 `Claude.connect(restart=True)` 空闲检查都用它。写操作 `create`、`rename`、`archive`、`resume`、`access`、`work-mode` 完成后清空缓存。缓存带单调递增的失效代数；每次合成前记录代数，只有代数未变才写入缓存，写操作落在合成期间时丢弃旧结果；同步和异步合成都会重试一次，后台刷新则直接丢弃。`invalidate_listing()` 同时清空缓存并递增代数。

去重只在手机合成列表时进行。Desktop 行带有 `nativeId`，通过 Desktop 元数据里的 `cliSessionId` 和 `priorCliSessionIds` 找出对应的 CLI 会话 id，只丢掉 `connectionState == 'closed'` 的同 id CLI 历史行，保留 Desktop 行。连接状态为 `active`、`awaiting`、`ready` 的 CLI 行属于 Bridge 自己启动的实时进程，带有独立网关 ID、待确认请求和路由，不能藏在 Desktop 行后面，否则列表和通知扫描会丢失待确认请求。元数据按文件 stat 缓存，压缩重写后会重新读取。

CLI 项目列表缓存（`PROJECTS_CACHE_TTL`）以解析后的 profile 身份作为键：`include_remote`、`origin`、`directory`、`binary` 和 `managedApi`。切换 Claude CLI profile 或账号后 `origin` 变化，旧缓存不会命中，重新扫描当前 profile 的项目键和路径。

Desktop 返回的坏行（例如缺 `sessionId`）跳过不展示，避免整张列表失败；但只要跳过任何一行，就把对应 surface 的 `coverage` 置为 false，使 `complete` 为 false。退出和切换检查读到不完整快照时会拒绝继续，不能把被跳过的运行中任务或待确认请求当成空闲。

CLI-only 适配器（没有事件循环）也使用同一缓存与 `fresh` 参数；`_call` 入口先把 `body` 归一化为字典，直接调用 `Claude.call('list')` 不会因 `None` 崩溃。

## 验证

`tests/test_claude_desktop_fast_path.py` 覆盖：重复轮询复用结果、缓存行不可被调用方修改、过期列表立即返回并后台刷新、刷新失败保留旧列表、写操作失效后重新合成、`fresh` 绕过缓存并回填缓存、CLI-only 带/不带 body 的读取与 `fresh`、同步合成在失效时重试、后台刷新在失效后丢弃旧结果、坏行被跳过且快照标为不完整、重启空闲检查请求 fresh 列表、实时 CLI 行在 Desktop 去重时保留、切换 CLI profile 后项目缓存不串用。`tests/test_claude_desktop_fast_path.py` 15 项通过。

本轮未在真实 Claude Desktop 上重新测量 1000+ 会话的端到端延迟，也未覆盖多个网关进程共享同一配置目录的场景；缓存仅存在于单个适配器进程内。

## 备选方案

不做缓存、每次请求都调用 `mobileList`：状态最新，但手机轮询继续承担约 1 秒 RPC，不采用。

只设短 TTL、不允许过期返回：实现简单，但 TTL 之后首个请求仍会阻塞，手机列表会出现周期性停顿；允许 30 秒内先返回旧快照并后台刷新，牺牲短暂陈旧换取请求延迟稳定。

写操作后只清缓存、不记录代数：如果后台刷新在写前开始、写后结束，仍会把旧标题或旧列表写回缓存；用代数校验并在写期间重试或丢弃，才能保证下一次列表反映写入。

所有调用方默认读缓存：通知和退出检查会看到过期状态，可能在任务运行或等待确认时误判为空闲；显式 `fresh` 让安全敏感路径承担同步成本，普通浏览保持快速。

在适配器内直接过滤 CLI 行：Desktop 元数据决定哪个 CLI id 属于哪个 Desktop 会话，没有元数据就无法区分；把去重放在手机合成列表并读取元数据，CLI-only 模式仍保留完整历史。

遇到坏行直接让整张列表抛错：最安全，但一行损坏会让后台刷新永远失败、手机一直停在旧缓存；跳过展示但标记不完整，兼顾可用性和安全判断。

## 影响

普通手机列表轮询在缓存命中时不再等待 Desktop RPC；代价是列表最多可能比 Desktop 晚一个刷新周期，安全敏感路径必须继续显式请求 `fresh`。Desktop 会话在手机列表中不再重复出现 CLI 版本。坏行不会阻塞列表，但会让 `complete` 变为 false，依赖完整快照的退出/切换操作会拒绝执行。缓存只存在于单进程内，网关重启后首请求需要同步合成。
