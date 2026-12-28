# Agent Note: Rust Codex 原生审批与结构化问答响应

Status: implemented

## Problem

已恢复的 Windows Codex live session 可以发送文本、停止 turn，并收到原生状态失效通知，但 app-server 的 server request 还没有安全审批路径。把原生事件转发到浏览器会暴露内部参数；使用全局 request ID 表会跨 thread 混淆归属；网络写入失败后重发可能对同一审批产生两次结果。

## Decision

审批 pending 状态归属单个 `LiveCodexThread`，随连接 generation 生命周期创建。消费者只接受 thread ID 匹配的命令审批、文件审批、权限审批 `item/permissions/requestApproval`，以及同步问题方法 `item/tool/requestUserInput` 与 `tool/requestUserInput`；保留 JSON-RPC request ID 原始 JSON 类型，不将方法、ID 或参数放入全局索引。

只有命令文本可见且类型受支持的命令请求、每项均有非空 path 与 diff 的文件变更列表，以及包含对象类型 `permissions` 的权限请求，才可在页面处理；仅有 reason 或 grantRoot 不足以授权文件写入。权限请求只展示原生请求的 `reason` 和 `permissions`，客户端只能提交 `accept` 或 `decline`，不得指定权限映射或 scope；服务端接受时原样回送该请求的 permissions，拒绝时回送空对象，两者都限定 `scope:"turn"`。命令与文件审批还必须含有效 turn ID；部分原生权限请求不带 turn ID，因其原生响应强制限定为当前 turn，pending 仍以 thread、generation 和原始 request ID 绑定，并在下一个 `turn/completed` 时清理。

同步问题请求只投影 questions 的 `id`、`header`、`question`、`options`、`multiSelect`、`allowCustom` 和 `canSkip` 白名单；丢弃原生私有字段，拒绝空列表、重复问题 ID、畸形选项、超量问题/选项与超限正文。请求还必须有有效 turn ID；含 `openai/userVerification` 标记的请求保持桌面端专属。响应必须恰好覆盖原请求的所有问题 ID，每题为至少一个不超过 20,000 个字符的字符串数组；浏览器不能用一个问题回答另一个问题，不能漏答或额外造问题。HTTP 响应只接收 `{answers:{id:[...]}}`，Adapter 从已消费 pending 中构造 Codex 原生 `{answers:{id:{answers:[...]}}}`。单字段 32 KiB、总参数/响应 64 KiB、pending 128 项、已消费 ID 4096 项及 ID 256 字节均设边界。

由于原生文件审批常仅携带 `itemId`，adapter 可在已核验的 `thread/read` 中按精确 turn ID 与 item ID 的组合读取命令或变更列表；即使不同 turn 出现相同 item ID，也只接受请求所属 turn 中的内容。若 turn 或 item 身份重复而产生歧义则 fail-closed。其他字段按白名单投影；内容无效或不完整的请求以 `supported:false` 呈现，不提供写操作。

现有 timeline/history 的 `requests` 与 `access.canApprove` 承载待处理卡片；只要 live session 有 pending 项（含只读 unsupported 提示项）就让现有 UI 展示该列表。认证后的 `POST /api/sessions/{id}/respond` 严格接收 `{requestId,response:{decision}}`，拒绝未知字段。服务端重验原生 owner 与 generation、按原始 ID 精确查找、检查 `availableDecisions`，随后在同一锁下移除 pending 并登记 consumed，再回显原始 ID 发送 `{decision}`。发送后结果未知时保持已消费，不回滚、不重试。响应前错误或并发提交不能再 claim 同一 ID。

恢复连接开始消费事件前，先进行一次 owner 核验的 `thread/read`；若响应显式包含 `requests` 或 `pendingRequests`，只接纳其中带已支持方法、ID 与 params 的请求，并将可信 thread ID 加入其 params；对冲突 thread ID 拒绝。若 item 上下文缺失，再经 owner 核验的 `thread/read {includeTurns:true}` 按审批请求的精确 `turnId` 与 `itemId` 组合补齐命令或文件变更。异步 hydration 返回时还会再次核对原始 request ID、item ID、turn ID，防止迟到结果更新身份已变化的请求。Lag 后的只读重同步使用相同可选快照及 item 补全。如果原生 `thread/read` 不提供 pending server requests，适配器不从 rollout/历史推测 request ID，也无法恢复连接建立前未重播的审批；该缺口保持 fail-closed，真实协议是否重播需要 Windows 原生验收确认。

`serverRequest/resolved` 精确清理 request ID；`turn/completed` 清理同 turn 的请求及无法绑定 turn 的 unsupported 展示项；thread close/notLoaded、disconnect、generation 改变或广播 lag 清理整个 pending 集合。没有 turn ID 的权限请求在任一 `turn/completed` 时清理。Lag 后保留只读线程核验，不从历史重建审批。本篇的原生 JSON-RPC pending consumer 不处理由 assistant 消息派生的异步问答；Rust CLI/IDE 的独立受限回应路径见[异步问题请求与回应](../feature/2026-12-19-rust-codex-async-question-response.md)。计划、MCP elicitation 与其他 server request 仍不可由此接口回答。

## 当场审计

- [原生事件只读失效](2026-12-16-rust-codex-live-invalidation.md)仍只用 allowlist 状态事件唤醒已有 `/api/updates` 订阅；审批消费是隔离的写路径，不把原生事件 payload 转发给网页。
- [显式恢复、纯文本发送与精确停止](2026-12-16-rust-codex-explicit-resume-and-text-send.md)继续持有 `CodexOwnerIdentity`、Windows owner proof 和写入前核验。审批只在显式恢复的同一 live session 运行。
- [来源与能力](2026-12-09-client-provenance-and-capabilities.md)要求保留 source/provider/cwd；本实现不从浏览器接受 source、host owner、thread 或 turn 声明来授权。
- [整体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)仍要求 SSH、WSL、macOS/Linux 写能力另行验证；本记录不扩大平台写入范围。

审批提交只通过上述类型化入口进入执行层。domain 不定义通用 server response operation，`LiveCodexThread` 的分派保持穷尽匹配，避免未筛选的 server response 绕过 thread/generation/requestId 绑定和 pending 消费状态机。

## Alternatives considered

向浏览器发送原始 JSON-RPC 帧会把原生协议与权限数据带出 adapter。全局 pending 表、仅以字符串 ID 查找或允许浏览器声明 turn 会弱化 thread 与类型边界。写入失败后恢复 pending 再尝试会在结果未知时重复执行。自动拒绝不完整请求也会在用户未做决定时产生副作用；因此只保留不可操作卡片，并等待桌面端处理。

## Testing

Rust 单测覆盖 number/string ID 保真、其他 thread 隔离、投影字段与畸形内容 fail-closed、权限请求 accept/decline 回包、同步问题两种方法投影、精确问题 ID 覆盖、多选答案数组、20,000 字符与 64 KiB 上限、openai verification 拒绝、按 turn/item ID 上下文补全、原子单次 claim、resolved/turn/thread 清理。Gateway 反序列化测试覆盖严格 decision/answers 两种请求体、禁止混合字段、禁止客户端提交 permissions/scope 与 ID 类型。浏览器回归检查权限请求体和同步问答的新/旧方法、多选与自由文本答案数组。Rust Codex/Gateway 单元与生命周期测试、Clippy、格式、Notes 和 Node 语法检查通过；Playwright 用例已添加，但当前环境缺少项目配置的 Chromium headless shell，尚未运行。上述合成检查不连接真实 Codex daemon、不发送真实会话审批。真实 Windows CLI/IDE 审批卡片、既存 pending request 的原生恢复行为、原生事件顺序与正式预览替换仍待实机验收。

domain 回归明确拒绝通用 `respond` operation，Codex live dispatch 使用穷尽匹配；审批提交仍由 `/respond` 路由调用 thread-scoped pending 消费器。

## Consequences

显式恢复的 Windows x64 CLI/IDE live session 可从现有聊天 UI 回应安全投影过的命令/文件审批、原生 turn-scope 权限审批与同步结构化问题。权限决定只回送请求中保存的 permissions；网页无法自选 scope 或权限。问答答案只允许覆盖原生提问的 ID，保持多选/自由文本的原生数组结构。无有效 turn ID、可见命令/文件上下文、有效权限对象或完整问题集的请求不会获得可执行响应。其他 server request、非 Windows owner proof、未恢复 session 与未知响应结果均 fail closed。移动端 HTTP URL 不变；响应结构仅为现有 `/respond` 增加严格的 `answers` 变体。真实 Codex session 尚未作为测试目标。
