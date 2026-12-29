# Agent Note: Claude Desktop 转写快路径、历史游标与上下文缓存

Status: implemented

## 问题

Claude Desktop 的 code 会话详情原来每次都要通过渲染进程文件信箱取整段转写，实测 1–3 秒。Desktop 背后就是 Claude Code 的 JSONL，但直接读它要回答四件事：只允许读哪些文件、翻页游标绑定什么、SDK 根 `result` 回执从哪里来、上下文容量缓存什么时候还能用。

## 决策

**来源边界。** 快路径只在已配置的 Claude CLI profile 目录和 `~/.claude` 下查找转写。候选文件必须是 `<root>/projects/<项目目录>/<cliSessionId>.jsonl` 的普通文件：拒绝符号链接文件、符号链接项目目录和解析后落在 profile 之外的路径。缓存候选每次使用前重新校验，失效就删除缓存并退回 Desktop 通道。`cliSessionId` 只从 Desktop 元数据文件读取并限制字符集；元数据 stat 变化时重新解析，以便跟随压缩后的新会话文件。新 JSONL 还没落盘时继续使用旧文件，但不把它登记为已解析。

**历史游标。** 磁盘分页沿用 `history.page` 的游标 `[sid, 文件版本, 字节偏移]`，文件版本包含设备、inode、大小、mtime 和 ctime。文件被替换、回滚、追加或切换 `cliSessionId` 后，旧游标直接失效并要求重新加载最近一页，不做偏移翻译。更早页遇到超过单页 4 MiB 扫描预算的记录时沿用共享 `history.page` 的稀疏分页：在预算内返回可读事件并推进游标，不再报错。单行超过 32 MiB、游标格式或长度无效、历史页大小不在 1–100 时拒绝请求。

**原生终端回执。** SDK 根 `result` 只存在于 Desktop 的实时转写，不写入 JSONL。连接器新增只读 `mobileTerminal` 能力，从 `getTranscript` 中只挑出 `type=result` 行并按现有 `sanitize('getTranscript', …)` 规则过滤字段，不返回正文。快路径只在连接器提供 `mobileTerminal` 能力时启用；旧连接器没有该能力时退回原生 `mobileDetail`，避免静默丢掉完成/失败回执。首屏详情把磁盘事件与终端事件分别投影：消息只来自磁盘页，`turns` 合并两者并按 UUID 去重；旧页请求不额外读取终端事件。`mobileTerminal` 读取失败时正文仍然返回，但 `turns` 为 `null`，与真实的空回执列表区分开，通知扫描会跳过缓存并在下次轮询重试。非快路径的容器转写（`{"messages": [...]}` / `{"transcript": [...]}`）先经 `model.rows` 归一化再拼接终端事件。

**原生输入建议。** Desktop 的 `promptSuggestion` 只随 `getSession` 返回：`getAll` 刻意不带，`model.session()` 也会丢掉。索引缓存命中时若直接跳过 `getSession`，`desktop_suggestions.hint()` 就再也拿不到 ready 的原生候选。快路径对空闲会话（`status=idle` 且没有待处理请求，且不是更早页）补一次 `getSession`，同时用返回的会话行刷新状态；调用失败则继续用索引缓存，不拖垮详情。运行中的会话不需要输入建议，不补这次调用。

**工具结果归一化。** 快路径把顶层 `toolUseResult` 的 `stdout/stderr/output/content` 复制进空的 `tool_result.content` 时用共享 `join_text` 拼接：超过 128 KiB 的记录由流式读取返回 `StoredString`，普通字符串拼接只会留下 1,024 字符预览，丢掉完整正文。

**写前检查。** `fresh: true` 的详情请求绕过 8 秒列表索引缓存，直接向 Desktop 要 `getSession`；权限模式等写前安全判断只信这次原生状态。普通展示详情可以复用索引里的实时状态。

**上下文容量缓存。** `context-usage.json` 按 `kind:native` 保存 `updated_at`、可选 `revision`（`[size, mtime_ns]`）和 `usage`（`usedTokens`、`contextWindow`）。加载时只接受数值类型合法的用量并统一取整；后台补取要求 `usedTokens >= 0`、`contextWindow > 0`，超时 8 秒，同一会话最短刷新间隔 8 秒，只在会话运行或转写 90 秒内有写入时触发。读到的缓存若 `updated_at` 早于会话当前 `updatedAt`，或转写 revision 已变化，就不再复用。缓存最多保留 512 项，超出时优先淘汰没有用量的旧条目；重启恢复的条目 `at` 设为过去时间，不阻塞下一次符合条件的刷新。取不到容量时保留本地最近一次请求输入量，但不冒充有容量的百分比。

## 备选方案

始终走 Desktop `mobileDetail` 最省代码，但详情延迟无法接受。只读 JSONL 并把 `turns` 也交给磁盘会丢掉 SDK 根回执，通知扫描收不到完成和失败。让连接器返回整段实时转写再在网关过滤，仍要序列化大数组并经过文件信箱，回到原来的延迟问题。旧连接器没有 `mobileTerminal` 时直接走快路径会把回执丢失变成静默回归，所以按能力降级回原生通道。

## 影响

新连接器下首屏详情不再等待整段转写序列化，但仍按需读取一次只含根结果的轻量终端事件；旧连接器保持原有原生通道。文件版本变化后旧游标会被拒绝，客户端需要重新加载最近页，不会混用两份历史。`context-usage.json` 只是按会话缓存测量值，不授予发送、停止或权限判断能力；权限和写入前检查继续以 `fresh` 原生状态为准。

## 验证

`tests/test_claude_desktop_fast_path.py` 覆盖磁盘快路径与旧页、缺失记录回退、外部游标回退、上下文缓存读取/刷新/过期/重启恢复、压缩后跟随新 `cliSessionId`、符号链接拒绝、超大旧页原生回退、工具结果归一化（含超过 128 KiB 的存储文本保留完整正文）、空闲会话补取原生输入建议而运行中会话不补、实时根结果回执保留与不进入消息、终端来源失败时 `turns` 为 `null` 且恢复后返回真实回执、缺少 `mobileTerminal` 能力时回退原生通道、容器转写回退不报错、稀疏旧页本地读取，以及等长替换文件后旧游标版本校验失败。`tests/claude-history-page.test.cjs` 覆盖连接器 `mobileTerminal` 只返回净化后的根结果。相关 Claude 契约、历史页与上下文用例一并回归。
