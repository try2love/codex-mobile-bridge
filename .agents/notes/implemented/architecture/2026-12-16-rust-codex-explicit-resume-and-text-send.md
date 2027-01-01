# Agent Note: Windows Rust Codex 显式恢复与纯文本发送

Status: implemented

## Problem

只读观察已经核验 Windows x64 的 Codex daemon、socket peer、CLI/IDE provenance、provider 与 cwd，但 observation 会关闭自己的短命 proxy。其 `proxy_generation` 不能成为后续写入授权。原 Rust Gateway 没有持久 live-session registry，HTTP send 也没有将 SQLite 回执与 native app-server 写请求接通。若将 GET 打开历史视为恢复、接受客户端 owner 或在超时后重试，会改变既有会话的 owner 边界并可能重复发送。

## Decision

Linux CLI 网关通过经过登录、CSRF、Origin 检查的 `POST /api/sessions/{id}/reconnect` 接受 `{activate:true}`。Windows 本机通过 [Tauri 会话命令](../feature/2026-12-20-rust-tauri-codex-live-control.md)显式接入。两个入口都要求已有的控制端点、CLI 或 IDE 来源、索引记录与原生身份核验，并按线程在当前宿主进程保留连接。

恢复前只读 `thread/read {threadId, includeTurns:false}`，比对线程、提供商、目录和运行状态。首次接入的连接无论原线程是否已加载，都要通过[原生订阅](../bug-fix/2026-12-29-codex-loaded-thread-subscription.md)取得当前协作模式。调用前在 SQLite 预约恢复回执，只有确定未发送才允许撤销。超时、身份错配或落盘失败保持未确认，已加载状态不能覆盖未知结果。

只支持 `POST /api/sessions/{id}/send` 的普通文本 `{id,text,mode?,workMode?,skills?,attachments?,references?,uiLocale?}` 兼容请求体；非默认工作模式不提交，项目引用按下方决定开放有限范围，普通文件附件另按[Windows 本机附件决定](../feature/2026-12-19-rust-codex-local-attachments.md)仅开放 Windows x64 已核验本机 CLI/IDE。最多 8 个 Skill ID 在回执预留前排序去重，再进入相同的 `CodexOwnerIdentity`/receipt 写路径；在 per-session mutex 下重核 proxy/runtime/thread 与 idle 状态后，Rust 从同一 owner 的 app-server 强刷当前 cwd 的 `skills/list`，拒绝不可用项并把服务端解析出的 `{name,path}` 附加到原生 `turn/start`，不信任客户端路径或展示名。请求携带原客户端提交 UUID 为 `clientUserMessageId`。预发送确定失败记录为 Rejected；写入后错误或断线是 Unknown，永不重放。成功只返回最小 status，不向浏览器回传 owner 身份。Skill 输入、idempotency 和拒绝边界见[原生 Skill 发送决定](../feature/2026-12-17-rust-codex-skill-send.md)。

[Rust 项目内文件引用](../feature/2026-12-18-rust-codex-project-file-references.md)部分扩展上述 send 契约：仅 Windows x64 本机 CLI/IDE 可提交经服务端复核的 `scope=project` 引用，并按既有 CLI 文本包装发送。普通文件上传独立受[Windows 本机附件决定](../feature/2026-12-19-rust-codex-local-attachments.md)约束，其他来源与平台仍未开放。

停止使用独立的 `POST /api/sessions/{id}/stop {expectedTurnId}`。live 状态只在原生 thread 显示 active 且 `thread/read` 给出合法活动 turn ID 时设置 `canInterrupt`，并将同一 `activeTurnId` 提供给当前页面；空 ID、额外字段和控制字符都拒绝。请求回执以 thread 与期望 turn 确定性派生，避免未知响应后重放；原生分发在 per-session mutex 下重读 owner、线程和活动 turn，只有活动 turn 仍与调用方明确提交的 `expectedTurnId` 完全相同才发送 `turn/interrupt`。迟到的旧停止请求不能自动改指向新 turn。当前页面没有活动 turn ID 时不发请求。stop 的可用范围仍受显式 resume 与 本机 CLI/IDE owner proof 限制。

**Agent-neutral boundaries**

- `bridge-domain` owns the serializable Codex identity, not the live capability.
- `bridge-application` owns receipt reservation and submit outcome semantics.
- `bridge-codex` owns native app-server requests and Windows runtime revalidation.
- `bridge-storage` owns durable send/resume receipts.
- `bridge-gateway` owns authenticated explicit actions and in-memory live connection lifetime.
- Tauri, CLI and browser callers cannot supply runtime identity or select native provider/cwd/permissions.

## 原生回合回执

Codex 0.180.0 导出的 `TurnStartResponse` 要求 `turn` 具有 `id`、`status` 和 `items`。普通发送、继续执行和空闲时的[异步回答](../feature/2026-12-19-rust-codex-async-question-response.md)共用发送与回执核验。只有合法回合标识、`inProgress` 和条目数组齐备才确认已启动。继续执行还要求新标识区别于原目标。活动回合的回答使用 `turn/steer`，返回的 `turnId` 必须等于派发时的 `expectedTurnId`。

停止和[停止后归档](../feature/2026-12-24-rust-gateway-codex-archive.md)都核对 `TurnInterruptResponse` 的空对象。收到空值、布尔值、旧版成功标志或其他方法的结果时，写入仍可能已经生效。持久回执保留 `unknown`，异步问题继续占用该请求，归档操作在停止阶段结束。只有确定未发出的异步回答才释放占用。用任意 JSON-RPC 成功结果确认提交会把不同方法的回执混用，尤其可能在停止未获确认时继续归档。

## 从已完成的回复分支

原版工作台的「从这里分支」向本机网关提交消息键、版本和请求 UUID。网关只接受当前登录显式接入的 CLI 或 IDE 会话，按[分段历史](2026-12-17-rust-codex-rollout-history-pages.md)重新定位已完成的最终回复。浏览器提供的回合号、原生路径或新正文不能指定截断点。服务端在同一执行者的操作锁内核对当前账号、项目、模型、直接输入权限、待审批项及活动目标，用 `thread/items/list` 比对末条消息的角色、阶段、标识和正文摘要。

Codex 的 `thread/fork` 使用 `lastTurnId` 包含选中的回合，返回持久 CLI 分支。核对来源、子会话索引和模型后释放原生订阅，接入子会话需要单独的用户操作。父会话、配置目录和截断回合共同标识一次结果未知的操作。网关把预约写进 SQLite 后才派发，请求断开后继续收尾。只有可证明未发送时才撤销预约。原请求成功后再提交返回同一子会话，派发结果未知时更换登录、请求号或连接仍不能重建该分支。

## 编辑原始输入

原版编辑框向同一消息操作入口提交替换正文。服务端只接受已完成回合的原始问题，用原生输入核对选中行的正文摘要。保留原有文件提示、图片、Skill 和引用，清空旧文本的标注范围。多段文本、空正文或合并提示后超过十万字符的输入在截断前拒绝。该路由按每个字符最多六个 JSON 转义字节加 1 KiB 请求字段限制总长。全局 64 KiB 会拦下界面允许的中文长消息。

末轮编辑在原执行者的操作锁内两次核对回合头、前一回合和历史修订。原生明确返回空修订时，重复读取完整输入和本地历史链版本。只有原生确认当前线程、账号、项目、模型、写入权及空闲状态后才发送 `thread/revert`，按 `beforeTurnId` 排除所选回合。再核对截断后的最新回合和授权，用同一请求号发起 `turn/start`。截断只改变会话内容，磁盘上的文件修改和已运行的命令仍然有效。

较早的输入先按所选回合创建分支。用户这次操作只允许接入新建的子会话，核实执行环境、账号、项目与模型提供方后在子会话替换末轮。子会话创建成功而能证明替换尚未派发时，页面保留编辑草稿。截断或发送结果未知时保留预约，禁止自动重放。末轮原行已消失时按登录、执行者、连接、原行键、版本、操作和正文匹配持久回执，重复提交只读回执。

## 当场审计

- [完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续约束 macOS/Linux owner proof、SSH/WSL、其他客户端与旧运行链退役；本实现不是全面迁移完成。
- [被动观察记录](2026-12-16-rust-codex-passive-observation.md)继续规定普通历史读取和 `observe` 不 resume、不写入，也不以短命 proxy generation 授权写操作。
- Gateway 写入与 resume HTTP 路由仅由 Linux `bridge-cli` 服务承载；Tauri 桌面不运行 Gateway。CLI 的交互退出边界见[桌面退出与 Linux CLI 服务控制](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)及[Tauri 命令宿主决定](2026-12-20-rust-desktop-command-host.md)。Gateway 停止时持久 proxy 关闭，原生 Codex daemon 不归 Bridge 管理。
- [来源与能力](2026-12-09-client-provenance-and-capabilities.md)要求来源/provider/cwd 是原生持久身份；Windows owner proof 与会话来源分开核验。
- [原生事件只读失效](2026-12-16-rust-codex-live-invalidation.md)只唤醒已恢复 session 的只读状态读取；[命令与文件审批](2026-12-17-rust-codex-live-approval-responses.md)通过独立的一次性响应路径处理两类请求，不实现原始 server request 转发或增量事件重放。

## Alternatives considered

保持 send 与 stop 固定拒绝最安全，但无法验证真实端到端迁移；复用 observation 的 owner 会把短命连接代次误当 live capability。网关内注册当前长连接并在每次写前重核验，使能力仅限进程生命周期。stop 若为空请求并在网关处理时自动挑选活动 turn，迟到的旧点击可能误停新任务；因此前端必须提交所显示的 `activeTurnId`，服务端再次校验后才发送中断。把 Native RPC 错误全部当确定失败可能允许危险重试，因此除可证明发送前失败外统一 Unknown。自动恢复 unknown resume 可造成重复副作用，后续检查仍保留该回执。把 AppServerClient 暴露给前端或接受客户端传入 provider/runtime/cwd 则越过信任边界，未采用。

直接复制当前完整会话后在网页隐藏较新回复，能省去原生历史核验，但新会话的模型仍能看到截断点后的上下文。原生分支把截断边界同时应用到模型上下文和历史读取。

## Testing

Windows 和 Debian 的 `codex_fork`、`interrupted_edit_remains_reserved_across_login_and_request_changes` 覆盖长中文、超限拒绝、权限和重启后的未知回执。Debian 使用隔离 Codex 0.180.0、回环模型与实际 CLI 测试连续编辑、同号重提和父会话隔离。Chromium 与 WebKit 各在 1280 和 390 像素宽度登录原版工作台，检查显式接入、末轮重发、首轮编辑分支与新旧回答的显示。

`bridge-gateway` 的 `codex_fork` 用例覆盖本机权限、请求字段、消息版本和继承历史。Debian x64 的隔离 Codex 0.180.0 与回环模型服务使用两轮对话验证接入前拒绝、版本失效、首次回复分支、同号重放和子会话再次接入。子会话只有第一轮，父会话保留两轮。

通过 Rust fake app-server 测试验证默认 resume 方法/精确参数、`notLoaded` 预检、provider 错配隔离、文本 turn 参数携带 submission UUID、停止请求只匹配显式活动 turn，以及 server 错误不会分类成可重试未发送。Skill 解析、cwd/disabled 过滤、强刷、原生 turn input 和回执冲突另见[原生 Skill 发送决定](../feature/2026-12-17-rust-codex-skill-send.md)。应用层测试验证 owner 变化不 dispatch、terminal 与 Unknown 回执不重放、确定未发送结果只 dispatch 一次。SQLite 测试验证完整 Codex owner/proxy 绑定、跨 reopen 的 Unknown send/resume、并发重复提交唯一胜者和旧回执退化 Unknown。Gateway lifecycle fixture 验证 CSRF/auth、本机 host、严格拒绝客户端 owner、未恢复时拒绝 send/stop、stop 必须携带 turn ID 并拒绝额外字段，以及只读 observe。Linux x64 workspace 定向测试通过；Windows x64 MSVC workspace `cargo check` 通过。命令/文件审批测试与其已知限制见[审批响应记录](2026-12-17-rust-codex-live-approval-responses.md)。

Windows x64 与 WSL Debian 各通过隔离的 0.180.0 原生服务和回环模型验证 CLI 恢复、计划发送、中断和[继续任务](../feature/2026-11-29-native-task-continuation.md)。已运行的原 App、真实远端和 macOS 所有权仍需分别验收。

## Consequences

网页历史读取保持被动。宿主重新启动后需要用户显式接入。短命远端助手只能核验并使用已加载的会话。普通文本、技能、[本机附件](../feature/2026-12-19-rust-codex-local-attachments.md)和[项目引用](../feature/2026-12-18-rust-codex-project-file-references.md)沿用各自的输入检查。持久回执增加首次写入成本，避免丢失响应后重复提交。
