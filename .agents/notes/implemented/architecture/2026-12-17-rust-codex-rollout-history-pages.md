# Agent Note: Rust Codex rollout 历史续页与正文读取

Status: implemented

## Problem

Rust 的通用历史读取仅解析 rollout 尾部 8 MiB、最多 100 个回合。原 `/timeline?before=` 游标只在当次快照中有效，窗口耗尽时无法继续到更早记录；如果每次续页从文件头重新扫描，则周期性 `limit=1` 状态刷新会反复读取大型历史文件。

## Decision

`bridge_app::Library` 提供有界 `history_page` 和版本核验的 `history_detail`。Codex 适配器每次从 SQLite 索引重新解析 thread 与 rollout 路径，经 canonical path 检查后只读文件；分页和正文读取不启动 app-server、不 resume thread、不执行写入。

每页从指定 byte offset 向前扫描一个最多 8 MiB 的行对齐窗口，并向前寻找最近的 turn marker 以恢复原生 turn ID。没有可显示消息的窗口仍返回严格向旧处前进的不透明游标；Web 每次手势最多自动消费四个空/过程页，之后提交最新游标供下一次手势继续。单条记录超过 8 MiB 且与窗口边界相交时，最多反向检查 16 MiB 寻找记录起点，以空页推进到更旧内容；超出对齐上限或不存在更早记录时明确失败，不无界读取。正文页最多 100 行，序列化正文上限 192 KiB；超长文本先返回 6,000 byte 预览，通过 `/detail` 按 6,000 Unicode 字符分块读取，并逐次核对文件版本、消息版本和正文偏移。消息键和顺序绑定 rollout 中的 byte offset。

`before` 使用不透明 HMAC-SHA256 token，绑定 thread、规范 rollout 的文件戳和排他 byte offset。文件戳包含规范路径、文件长度、修改时间及文件头/中部/尾部抽样摘要。token 无效、跨 thread、文件版本变化或网关重启后密钥变化时，响应明确 `reset:true` 并回到最近页。仍位于当前有界窗口的旧 `epoch.rowKey` 形式可以解析，以支持现有页面裁剪游标。

`bridge-transport` 当前使用版本 5 的类型化 stdio 帧提供 `historyPage`、`historyDetail`、`modelCatalog`、只读 `observe`、脱敏 `discoveryDiagnostics` 和精确 Stop 方法，`bridge-remote` 通过 Codex 适配器执行它们。版本 5 不兼容旧版本 1/2/3/4 helper 帧；版本及摘要共同隔离目标缓存。helper 从 `BRIDGE_HELPER_CACHE` 的 `history/cursor.key` 加载或原子创建 HMAC 密钥；目录位于目标用户按 helper 版本与摘要区分的缓存中，权限为 0700，密钥文件为 0600，不写入 Codex home。相同 helper 版本与摘要的独立进程复用该密钥；helper 版本/摘要变化或缓存删除会使未完成游标失效。当前 Tauri 已有 HostId-scoped SSH list/history/observe 与用户确认部署入口；首次部署仍待授权用户在 UI 确认，发布者来源 attestation 未实现。

时间线保留原生 turn ID，投影用户和助手文本、过程摘要与[按需图片详情](../bug-fix/2026-12-01-process-image-detail-preference.md)。`historyComplete` 与 `hasMore` 跟随实际续页边界。只有 `hasMore` 且游标缺失、不变或回环时才判定 stalled，不能只因空页停止，否则纯过程或填充窗口会让较旧对话永远不可达。旧 `/api/sessions/{id}` history 读取仍只返回最近 100 回合。Rust Gateway 的 `/sync` 支持最近页、续页、范围、过程、正文和变化等待。旧时间线和同步页均用服务端发出的 `detailCursor` 读取详情，浏览器缓存不能替代签名验证。

## 分支历史的读取边界

Codex 0.180.0 的分页分支只保存新增记录。读取 `session_meta.history_base` 时按同一索引中的 `thread_id` 定位实际前缀。嵌套分支的截断位置可能落在祖先文件里，直接父会话 `forked_from_id` 仅表示创建来源。逐段验证文件头、项目、模型提供方、排他字节位置和末条记录的序号。链路最多 32 段，遇到循环、越界或来源变化即停止读取。

最近页、续页和长消息详情使用同一组有界段。游标绑定子会话和来源文件版本，按段换算偏移。父会话追加记录只会使旧游标失效，截断点后的内容不会进入分支。按直接父链拼接所有完整文件会混入后续回答，单读子文件又会把刚创建的分支显示为空白。分支写入权限见[显式接入和回执](2026-12-16-rust-codex-explicit-resume-and-text-send.md#从已完成的回复分支)。

## 编辑后的历史文件

同一线程每次编辑可以产生新的文件编号。索引指向最新文件，上一段可能指向原线程文件，也可能指向前一次编辑生成的文件。读取器按编号和归属精确定位，核对每段的排他截断点，拒绝同号多份、循环和越界。行键按物理文件编号和字节位置生成，继承段的正文游标仍绑定当前会话。

本机同步页把会话范围与当前头文件编号的摘要放在 `meta.historyGeneration` 中。追加事件时头文件相同，页面继续合并窗口。编辑改变头文件时，页面清空已替换的时间线、范围、详情和延迟显示页，丢弃切换前已发出的旧页响应，再显示最新窗口。逐行合并会把旧回答留在新回答之后。每次按文件戳重新加载又会在普通追加时丢掉已展开的历史。切换后查看更早记录需要重新翻页。

## 当场审计

- [Rust + Tauri 总体迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续跟踪完整迁移；本篇只实现 Codex 文本历史续页，不改变其跨平台、本机/SSH/WSL 验收范围。
- [原生事件只读失效](2026-12-16-rust-codex-live-invalidation.md)持有实时失效、delta 与断线 replay 的边界；历史分页不扩张 SSE、`/events` 或实时 reducer。
- [Gateway 更新订阅](2026-11-30-gateway-update-subscriptions.md)继续持有 revision polling、认证和订阅协议，不因历史 `before` 游标变化。
- [历史展示与实时控制拆分](../../../../docs/architecture/history-control-separation.md)记录既有 Python 读取与控制隔离；它不是本次 Rust 兼容验收的替代证据。

## Alternatives considered

保留 100 回合窗口并在边界强制重置实现最少，但无法读取更早的 Codex 历史。每次从 rollout 头部扫描能精确重建全部行，却会让 `limit=1` 刷新反复解析整份大文件，因此被有界窗口取代。持久化行偏移索引能降低重复扫描，但要新增索引生命周期、损坏恢复与文件版本迁移，本切片先按用户翻页进行有界扫描。直接照搬旧 Python 丰富的 sync 协议会同时引入过程分页、范围和缓存协商，不属于首个文本续页所需契约，留待独立迁移。远端每次 stdio 调用都会启动独立 helper；只用进程内随机密钥会让下一页游标失效。把签名密钥随每个请求传输会将密钥管理耦合到调用方，保持 helper 常驻则增加连接生命周期和并发状态；因此在目标用户的摘要版本私有 helper 缓存中保存随机密钥。

## Testing

`edited_history_binds_each_revision_and_discards_replaced_tails` 验证两次切换文件、跨段正文、重号与循环拒绝。`tests/timeline-resync.test.cjs` 覆盖同一头文件追加、跨文件替换、旧页晚到及空窗口。原版浏览器回归见[编辑原始输入](2026-12-16-rust-codex-explicit-resume-and-text-send.md#编辑原始输入)。

`bridge-gateway` 的 `fork_history_uses_only_verified_prefixes_and_binds_detail_to_the_child` 从原版同步入口核验两层分支、长正文、跨会话游标和错误截断点。原生验证只使用隔离索引和本机回环服务。

`cargo test -p bridge-codex history::tests::` 覆盖超过 100 回合和 8 MiB 的无重漏排序、空窗口续页、跨界超长未换行记录的有界回退、普通未换行尾记录、每页行数与字节上限、恶意/跨线程游标、进程重启失效、旧窗口游标、append/truncate/等长替换失效、rollout header 与路径校验、长正文版本核验和分块拼接。分页读取只使用临时 JSONL；不连接 Codex App、daemon、真实会话或真实资料目录。Gateway 合成测试覆盖 HTTP 续页与详情响应，并确认不启动创建/app-server 子进程；`tests/timeline-pagination.test.cjs` 验证有进展的空页、四页批次游标提交和无进展/回环检测。当前 `bridge-transport` 测试验证版本 5 helper 帧、Observe 白名单/owner false、`ModelCatalog` 与 `DiscoveryDiagnostics` typed 请求响应、敏感额外字段拒绝和旧版本 1/2/3/4 helper 拒绝；`bridge-codex` fixture 验证诊断 SQL 的缺列、来源归类、目标 path containment 与单字节读取，Gateway fake Library 测试覆盖本机/匿名远端 host 标签、并发限制、store/SSH 部分失败和登记故障。2026-12-17 Debian WSL 与 v3 的真实 helper smoke 是历史证据，不验证 v5 diagnostics、更新版 Tauri 包或当前真实 SSH 路由。

## Consequences

桌面与手机继续使用既有 timeline URL 和主要响应字段，向上滚动可跨 8 MiB 与 100 回合边界。每页扫描与内存使用保持有界，代价是每个旧页最多回读窗口及 turn-marker 上下文；与窗口边界相交且超过单行读取上限的记录会被空页略过，前端继续到更旧游标，单独占据首段或超出反向对齐上限的记录返回明确错误；旧 `epoch.rowKey` 游标超出窗口会先重置到最近页。本机网关重启会使本机未完成游标失效；远端 helper 的版本＋摘要缓存密钥跨相同版本/摘要的 helper 进程保持，删除或更换缓存会使远端游标失效。Windows Tauri Gateway 已路由 SSH 历史和模型目录只读请求，v2 helper 已对真实 SSH 主机完成目录直连 smoke，但没有通过 Gateway HTTP HostId route 做目标实测。工具活动已按独立白名单和长度上限投影，附件/文件引用、富正文同步、实时 timeline delta 和断线事件 replay 仍未迁移。构建与合成测试不表示已完成全部 Windows Tauri 会话验收。
