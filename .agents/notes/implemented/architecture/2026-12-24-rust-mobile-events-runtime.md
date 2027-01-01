# Agent Note: Rust Gateway 移动事件运行链

Status: implemented

## Problem

移动更新下载核心迁移后，Rust Gateway 仍缺少原版 `/api/mobile/events` 和 `/api/mobile/events/read`。移动端需要有界持久事件、provider/client 归属、未读计数、长轮询 revision、streamId 竞争检查和全局或会话范围已读。Rust Codex live watch 也需要把审批请求和 turn 完成投影到同一事件文件，避免端点返回空壳。

## Decision

原生移动客户端用普通 GET 订阅 `/api/updates`，收到 `data: changed` 后从已认证的收件箱读取。Android 严格检查 `text/event-stream` 和逐行格式，只有 404、405、501 才切换到旧轮询。把普通 GET 交给 WebSocket 升级提取器会使客户端持续重连。按[网关订阅](2026-11-30-gateway-update-subscriptions.md)复用容量和登录检查，普通 GET 发纯文本信号与注释心跳，POST 和 WebSocket 仍发主题索引。事件写入、已读提交和通知设置生效后唤醒订阅。未写入第一条事件的收件箱也要在本次服务生命周期内保持同一个 streamId，保证首次订阅和随后确认使用同一代游标。

Linux `bridge-cli` Gateway 现在提供已认证的 `GET /api/mobile/events` 和带 CSRF 的 `POST /api/mobile/events/read`。事件保存在 Gateway 资料目录的 `mobile-events.json`，历史最多保留 200 条，游标持续递增，状态写入使用现有 Rust notification JSON 原子写入器。读取会按 `host` 映射 provider/client，返回 unread、seen、summary、事件 ageMs、clients、enabled、revision 和 longPoll。`after`、`wait`、`streamId` 和 `revision` 的长度、字符集及等待上限沿用 Python 合同。

已读请求绑定 provider、streamId 和 through。会话范围同时要求 host 和 threadId。Codex 列表另用互斥的 entry，默认列表覆盖本机、SSH 和 WSL，独立档案只接受 `codex:` 加 32 位小写十六进制标识。显式空值、越界游标和过期流均拒绝。`entrySeen` 与已有的 `seen`、`sessionSeen` 取最大游标，保留其他档案及标记之后的新事件。缺失 pending 时按这三种游标重建。原版“全部已读”用 `Number.MAX_SAFE_INTEGER` 请求无正文快照，取回真实游标后再提交。见[手机已读范围](../bug-fix/2026-11-30-mobile-chat-unread-ack.md)。

Rust Codex live watch 与第三方通道共用[原生事件核验](2026-12-19-rust-codex-typed-timeline-deltas.md)。审批和问题必须携带当前请求类型的字段、线程、回合、条目和有效 JSON-RPC 请求编号。命令输入等需回原客户端处理的请求仍可提示用户。只有 `turn/completed` 的 `turn.status` 明确为 `completed` 才写入完成事件。接收缺失状态或扁平回合编号会把旧帧和失败回合计入未读。事件 ID 由线程、方法和原生请求或回合标识摘要生成，同一通知只写入一次。标题和正文使用通用隐私安全文本，原生请求参数、命令、文件内容和 token 留在进程内。

`appUpdates=1` 复用固定 GitHub 发布目录和 provider 的 Android/iOS/HarmonyOS 版本筛选，不改变事件 cursor 或已读状态。Windows Tauri 继续不启动 Gateway，不监听 HTTP，也不创建移动事件服务。

本机 Claude Code 的待确认事件来自[已授权执行者](2026-12-24-rust-gateway-live-notification-runtime.md)的内存请求列表。收件箱仅记录通用文本与不可回答审批的摘要标识；来源绑定网关实例、登录、会话范围和原生代次。构建快照前后各核对一次当前来源集合，变化时重新读取；已退出登录、被替换或不再等待确认的执行者不会留下可见的请求事件、摘要或未读数。原生完成记录继续独立保留。来源变化唤醒现有订阅，不改变全局游标和会话已读语义。

来源集合还包含该执行者当前仍待处理的逐项请求摘要。原生撤回和消费先更新内存编号快照；相同执行者随后再次提问时，旧事件和 pending 元数据也无法重新计入未读。公开事件只保留通用显示字段，内部 `source` 与 `sourceEvent` 不下发。

本次同步审计了[移动版本提醒决定](../feature/2026-12-09-android-update-notifications.md)、[Rust 移动更新运行链](2026-12-24-rust-mobile-update-runtime.md)、[Rust/Python 残留审计](2026-12-24-rust-python-residual-audit.md)和[Linux Rust 说明](../../../../docs/linux-rust.md)。旧 Python 通知生产、iOS/HarmonyOS 原生后台投递和云通知转发仍有独立迁移边界，不能由本端点测试代替。

本机 Codex 观察器从只读 SQLite 投影按更新时间选取最近 100 个未归档会话，每两秒比对日志状态。它复用历史读取的目录边界、文件头与线程校验。每轮至多读取八个变化或尚未建基线的文件，冷历史至少保留一个名额，读取失败也推进轮转顺序。单文件每次最多读 1 MiB 增量或 32 个完成事件，截断的末行留至后续追加。只有看到 task_started 后的匹配 task_complete 才产生完成通知，turn_aborted 取消当前候选。文件观察不提供审批依据，收到的待确认请求仍由[原生只读观察](../feature/2026-11-11-codex-cli-passive-notifications.md)的执行身份规则约束。

两种生产者在同一个入口复核客户端和通知策略，第三方目标 fingerprint、持久幂等 key 和有界 HTTP 由[实时第三方通知运行链](2026-12-24-rust-gateway-live-notification-runtime.md)定义。选择持久日志作为额外的完成信号，是因为只监听已恢复会话会漏掉后台任务。历史可能已截断，首次观察或来源不连续时宁可略过旧完成也不把它们交给新登录。

## Alternatives considered

### 让移动端继续访问 Python 事件接口

这样可以直接复用 `MobileEvents` 和通知 manager，但 Linux CLI 的移动事件仍依赖 Python，Rust live watch 产生的审批和完成状态也无法进入统一文件。保留旧模块作为未迁移云/原生消费者，同时让 Linux Gateway 使用 Rust 文件和端点，迁移边界更清晰。

### 只返回空事件快照

空快照可以先满足 URL 存在性测试，但会丢失真实审批和完成通知，无法完成运行链迁移。Rust live watch 回调直接投影受限事件，保持原版移动 inbox 语义。

### 把原生 JSON-RPC 参数完整放进移动事件

这样会暴露审批参数、命令和文件内容，并把移动 inbox 绑定到原生协议格式。事件只携带通用标题和正文，原生 payload 继续留在 owner-scoped Rust live state。

## Consequences

Linux CLI 现在可以持久化和读取 Rust 产生的移动审批/完成事件，移动端的长轮询、已读和 session 跳转契约可继续复用原版页面。并发写入通过进程内锁和原子 JSON 写入保护，历史和输出边界保持有界。

收件箱正文保留最近 200 条，未读计数使用独立的 pending 元数据。正文淘汰后仍可按会话确认已读。通知策略和客户端开关同时过滤事件、摘要与计数。列表和历史在读取前捕获游标，历史书签另外绑定 host 和 threadId，遵循[可见聊天确认](../bug-fix/2026-11-30-mobile-chat-unread-ack.md)。配置写入和已读写入成功后唤醒订阅。重复确认和重复通知保持静默。长轮询要求 streamId、cursor、revision 三者都匹配，订阅与长轮询均监听登录撤销信号并定期复核来源 IP 与过期时间。

原生事件先匹配 threadId，再解析审批 ID、turn.id 或旧版 turnId。缺失标识、两种 turn 标识冲突或其它聊天的消息在进入移动与第三方账本前丢弃。每个 Gateway 只启动一份本机 Codex 只读完成扫描，已确认写入的事件与同一轮 live 通知共用去重身份。扫描器按[桌面通知读取预算](../bug-fix/2026-11-29-desktop-notification-read-budget.md)每轮最多读八个文件，首次看到的历史只建立基线。任务结束必须有匹配的原生完成记录。滚动日志替换、来源变更、截断或无法核验连续性时重新建立基线，避免重发历史。先前只依靠显式恢复后的实时回调，用户未打开聊天时会漏掉后台完成。

上述扫描存在发现窗口和单轮读取预算。attention 检测、云事件中继、移动 push、iOS/HarmonyOS 后台投递以及其它客户端的事件生产仍需后续迁移。入口地址和自动封禁的第三方投递由[网关通知来源](2026-12-24-rust-gateway-live-notification-runtime.md)承接，不写入聊天移动收件箱。

## Verification

- Windows 上运行 cargo test --locked --offline -p bridge-codex -p bridge-gateway，281 项通过，3 项忽略。包含截断行、跨线程隔离、冷历史预算、已读游标、超过 200 条未读事件、普通 GET、畸形升级请求、共享连接上限及撤权断流。两个 crate 的 all-targets Clippy 通过。
- Debian WSL 上的 CLI 和 Gateway 回归使用两个测试线程，145 项通过，1 项忽略。scripts/smoke-rust-web.cjs 启动真实 Linux bridge-cli，使用临时资料和合成 SQLite、rollout。Node HTTP 客户端验证登录、普通 GET 首帧、注释心跳、被动读取新增完成记录、按会话确认、设置唤醒及注销后断流。Chromium 和 WebKit 各自通过宽窄视口历史、订阅与传输检查，随后通过控制台脱离、再接管和确认停服。首次与其它回归并发执行时，四个 CLI 初始化用例和 WebKit 窄视口等待列表超时。限制测试并发并独立运行浏览器后均通过。
- Windows 的 bridge-desktop 测试 137 项通过、3 项忽略，原版桌面与 Tauri 界面回归 127 项通过。17 个 Rust 包通过边界检查。
- Windows JDK 21 的 test-mobile-events 另用生产 Android EventClient 对接 JVM 回环夹具。客户端导航、桌面会话和 HarmonyOS 通知 Node 回归合计 357 项通过。后台系统送达、真实用户任务和云端联调仍待验收。
