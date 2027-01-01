# Agent Note: Rust Codex 原生审批与结构化问答响应

Status: implemented

## Problem

已恢复的 Windows Codex live session 可以发送文本、停止 turn，并收到原生状态失效通知，但 app-server 的 server request 还没有安全审批路径。把原生事件转发到浏览器会暴露内部参数；使用全局 request ID 表会跨 thread 混淆归属；网络写入失败后重发可能对同一审批产生两次结果。

## Decision

审批待办归属单个 `LiveCodexThread`，随连接代次创建。消费者只接受 thread ID 匹配的命令审批、文件审批、权限审批和同步问题 `item/tool/requestUserInput`。四种方法共用一份白名单和原始 JSON-RPC 编号类型。每项可回应请求都要有当前 turn ID 和 item ID。同步问题必须带布尔型 `isBlocking`，三类审批都要提供原生 `startedAtMs`。

只有命令文本可见且类型受支持的命令请求、每项均有非空 path 与 diff 的文件变更列表，以及包含对象类型 `permissions` 的权限请求，才可在页面处理；仅有 reason 或 grantRoot 不足以授权文件写入。权限请求只展示原生请求的 `reason` 和 `permissions`，客户端只能提交 `accept` 或 `decline`，不得指定权限映射或 scope；服务端接受时原样回送该请求的 permissions，拒绝时回送空对象，两者都限定 `scope:"turn"`。权限请求还须有工作目录。命令审批只接受普通命令和当次原生声明的选项。终端输入、人工检查点、额外授权和持久策略变更交由原客户端处理。

同步问题只投影 `id`、`header`、`question` 和选项的 `label`、`description`。自由填写由 `isOther` 和选项列表推导。拒绝敏感问题和旧的 `multiSelect`、`allowCustom`、`canSkip` 输入字段。响应必须恰好覆盖原请求的所有问题 ID，每题为至少一个不超过 20,000 个字符的字符串数组；浏览器不能用一个问题回答另一个问题，不能漏答或额外造问题。HTTP 响应只接收 `{answers:{id:[...]}}`，Adapter 从已消费 pending 中构造 Codex 原生 `{answers:{id:{answers:[...]}}}`。单字段 32 KiB、总参数/响应 64 KiB、pending 128 项、已消费 ID 4096 项及 ID 256 字节均设边界。

当前文件审批用 `itemId` 指向已开始的变更。原生 `item/started` 先到，审批期间 `thread/items/read` 可能仍返回空列表。Rust 按线程、回合、条目保存最多 128 份进行中的上下文。文件仅投影路径、操作类型、移动目的地 `move_path` 与差异。审批前的 `item/fileChange/patchUpdated` 替换同一条目的变更，重复开始或无法核验的差异使该份上下文失效。命令和文件审批都要复核当前回合仍在运行。只有原生请求可以产生待办，单独的条目事件没有授权效力。

缺少开始事件时，适配器只按原请求的线程、回合和单个条目执行 `thread/items/read`，延迟读取图片、命令和 MCP 输出。仅接受唯一、精确匹配且仍在进行的条目。Hosted 在同一代 writer 内将文件差异绑定到待办对象。私有连接重接后原生读取明确返回空列表时，可用该对象保存的事件补齐文件详情。读取出错、返回其他条目、编号重用或存在多条匹配请求都不能使用该差异。审批结束即释放这份内容。

现有 timeline/history 的 `requests` 与 `access.canApprove` 承载待处理卡片；只要 live session 有 pending 项（含只读 unsupported 提示项）就让现有 UI 展示该列表。认证后的 `POST /api/sessions/{id}/respond` 严格接收 `{requestId,response:{decision}}`，拒绝未知字段。服务端重验原生 owner 与 generation、按原始 ID 精确查找、检查 `availableDecisions`，随后在同一锁下移除 pending 并登记 consumed，再回显原始 ID 发送 `{decision}`。发送后结果未知时保持已消费，不回滚、不重试。响应前错误或并发提交不能再 claim 同一 ID。

审批出现后，同条目再次开始、差异更新或条目完成，都会撤销 Bridge 的回应权。Hosted 路由器保留原 App 的回应通道，撤销私有连接的快照与未完成的详情读取。读取回复只持待办对象的弱引用，异步返回后再核对请求编号及回合和条目身份。即使原生复用编号，迟到结果也无法为新待办授权。历史中的 `requests` 和 `pendingRequests` 不参与授权。广播落后时清空待办，只做只读状态同步。

[Hosted 连接](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)重新接入时，只接收原 App 当前 writer 留存的实时待办。路由器与私有连接共同按线程和有类型的请求编号处理 `serverRequest/resolved`，按线程与回合处理 `turn/completed`。线程关闭、回退或进入 `notLoaded` 时撤销该线程的审批。其他线程的同名回合和普通 `idle` 通知保留原请求。仅在页面清空待办会使重连从路由器取回旧请求。断开私有连接清除该连接的状态，原 App 继续运行。

本篇的原生 JSON-RPC pending consumer 不处理由 assistant 消息派生的异步问答；Rust CLI/IDE 的独立受限回应路径见[异步问题请求与回应](../feature/2026-12-19-rust-codex-async-question-response.md)。计划、MCP elicitation 与其他 server request 仍不可由此接口回答。

## 当场审计

- [原生事件只读失效](2026-12-16-rust-codex-live-invalidation.md)仍只用 allowlist 状态事件唤醒已有 `/api/updates` 订阅；审批消费是隔离的写路径，不把原生事件 payload 转发给网页。
- [显式恢复、纯文本发送与精确停止](2026-12-16-rust-codex-explicit-resume-and-text-send.md)继续持有 `CodexOwnerIdentity`、Windows owner proof 和写入前核验。审批只在显式恢复的同一 live session 运行。
- [来源与能力](2026-12-09-client-provenance-and-capabilities.md)要求保留 source/provider/cwd；本实现不从浏览器接受 source、host owner、thread 或 turn 声明来授权。
- [整体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)仍要求 SSH、WSL、macOS/Linux 写能力另行验证；本记录不扩大平台写入范围。

审批提交只通过上述类型化入口进入执行层。domain 不定义通用 server response operation，`LiveCodexThread` 的分派保持穷尽匹配，避免未筛选的 server response 绕过 thread/generation/requestId 绑定和 pending 消费状态机。

## Alternatives considered

只靠条目查询能减少内存副本。在 Codex CLI 0.180.0 的隔离文件审批中，连续四次读取均得到空列表，直到回应前都无法展示变更。直接缓存原生整帧又会保存审批无关的输出。保留有界投影的代价是需要在回合结束、断开、重新初始化及条目变更时管理有效期。

向浏览器发送原始 JSON-RPC 帧会把原生协议与权限数据带出 adapter。全局 pending 表、仅以字符串 ID 查找或允许浏览器声明 turn 会弱化 thread 与类型边界。写入失败后恢复 pending 再尝试会在结果未知时重复执行。自动拒绝不完整请求也会在用户未做决定时产生副作用；因此只保留不可操作卡片，并等待桌面端处理。

## Testing

当前原生回环用例以 `on-request` 和只读沙箱启动，模型在 `exec_command` 明确申请 `require_escalated` 并提供理由。断线重接只处理仍待答复的同一请求，取消后检查任务已结束、审批已清空、再次响应被拒及探针文件未创建。旧 `untrusted` 配置在官方 App 内置 CLI 上会使 app-server 启动失败。

Rust 回归覆盖数字与字符串编号、跨线程隔离、审批字段投影、同步问题旧方法拒绝、精确回合与条目补全、单次消费和回合结束。`approval_snapshots_follow_native_thread_and_turn_lifetimes` 覆盖其他线程同编号的解决通知、当前线程的关闭、回退、卸载、回合完成和精确解决。Gateway 检查 `decision` 与 `answers` 严格互斥，网页无法指定权限内容或有效范围。Windows 原生双端审批的验收边界见 [Hosted 专项](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)。

domain 回归明确拒绝通用 `respond` operation，Codex live dispatch 使用穷尽匹配；审批提交仍由 `/respond` 路由调用 thread-scoped pending 消费器。

## Consequences

已核验的原生连接可回应安全投影过的命令、文件、本回合权限和同步结构化问题。权限决定只回送请求中保存的权限，网页无法自选范围。问题答案仅覆盖原生问题 ID。缺少有效回合、条目、可见命令或文件上下文、有效权限对象或完整问题集时，客户端只能显示提示。Tauri 通过本机命令提交，Linux CLI 网关使用已认证的 `/respond`。写入结果未知时保持已消费。
