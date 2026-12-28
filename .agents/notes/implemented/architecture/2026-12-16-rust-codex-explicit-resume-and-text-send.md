# Agent Note: Windows Rust Codex 显式恢复与纯文本发送

Status: implemented

## Problem

只读观察已经核验 Windows x64 的 Codex daemon、socket peer、CLI/IDE provenance、provider 与 cwd，但 observation 会关闭自己的短命 proxy。其 `proxy_generation` 不能成为后续写入授权。原 Rust Gateway 没有持久 live-session registry，HTTP send 也没有将 SQLite 回执与 native app-server 写请求接通。若将 GET 打开历史视为恢复、接受客户端 owner 或在超时后重试，会改变既有会话的 owner 边界并可能重复发送。

## Decision

仅增加显式、经过登录/CSRF/Origin 检查的 `POST /api/sessions/{id}/reconnect`，必须带 `{activate:true}`。它只在 Windows x64、现有 Codex socket 存在时暴露给 CLI/IDE 来源；使用现有 socket，不启动 daemon。服务端从本机 SQLite provenance 取得 thread/source/provider/cwd，创建持久 app-server proxy 前核验 Windows PID、创建代次、映像、用户 SID 与 socket peer，并将本次 `CodexOwnerIdentity` 保存在网关进程内存 registry。

恢复前只读 `thread/read {threadId, includeTurns:false}`，比对 thread ID/provider/cwd 和 runtime 状态。已加载时只接管该 live proxy，不重复 resume；未加载时唯一恢复请求为 `thread/resume {threadId, excludeTurns:true}`。只核验顶层 provider、嵌套 thread ID/cwd/status 后才注册 Ready。任何已写到 app-server 的错误、超时、身份错配或回执落盘失败都视为 Unknown，并以 `local+thread` 的 SQLite resume 状态隔离，后续不自动再次 resume。用户显式重试时，若当前只读预检已证明线程加载且身份相同，可不发 resume 而安全接管；未加载时仍保持 quarantine。

只支持 `POST /api/sessions/{id}/send` 的普通文本 `{id,text,mode?,workMode?,skills?,attachments?,references?,uiLocale?}` 兼容请求体；非默认工作模式不提交，项目引用按下方决定开放有限范围，普通文件附件另按[Windows 本机附件决定](../feature/2026-12-19-rust-codex-local-attachments.md)仅开放 Windows x64 已核验本机 CLI/IDE。最多 8 个 Skill ID 在回执预留前排序去重，再进入相同的 `CodexOwnerIdentity`/receipt 写路径；在 per-session mutex 下重核 proxy/runtime/thread 与 idle 状态后，Rust 从同一 owner 的 app-server 强刷当前 cwd 的 `skills/list`，拒绝不可用项并把服务端解析出的 `{name,path}` 附加到原生 `turn/start`，不信任客户端路径或展示名。请求携带原客户端提交 UUID 为 `clientUserMessageId`。预发送确定失败记录为 Rejected；写入后错误或断线是 Unknown，永不重放。成功只返回最小 status，不向浏览器回传 owner 身份。Skill 输入、idempotency 和拒绝边界见[原生 Skill 发送决定](../feature/2026-12-17-rust-codex-skill-send.md)。

[Rust 项目内文件引用](../feature/2026-12-18-rust-codex-project-file-references.md)部分扩展上述 send 契约：仅 Windows x64 本机 CLI/IDE 可提交经服务端复核的 `scope=project` 引用，并按既有 CLI 文本包装发送。普通文件上传独立受[Windows 本机附件决定](../feature/2026-12-19-rust-codex-local-attachments.md)约束，其他来源与平台仍未开放。

停止使用独立的 `POST /api/sessions/{id}/stop {expectedTurnId}`。live 状态只在原生 thread 显示 active 且 `thread/read` 给出合法活动 turn ID 时设置 `canInterrupt`，并将同一 `activeTurnId` 提供给当前页面；空 ID、额外字段和控制字符都拒绝。请求回执以 thread 与期望 turn 确定性派生，避免未知响应后重放；原生分发在 per-session mutex 下重读 owner、线程和活动 turn，只有活动 turn 仍与调用方明确提交的 `expectedTurnId` 完全相同才发送 `turn/interrupt`。迟到的旧停止请求不能自动改指向新 turn。当前页面没有活动 turn ID 时不发请求。stop 的可用范围仍受显式 resume 与 Windows x64 CLI/IDE owner proof 限制。

**Agent-neutral boundaries**

- `bridge-domain` owns the serializable Codex identity, not the live capability.
- `bridge-application` owns receipt reservation and submit outcome semantics.
- `bridge-codex` owns native app-server requests and Windows runtime revalidation.
- `bridge-storage` owns durable send/resume receipts.
- `bridge-gateway` owns authenticated explicit actions and in-memory live connection lifetime.
- Tauri, CLI and browser callers cannot supply runtime identity or select native provider/cwd/permissions.

## 当场审计

- [完整迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)继续约束 macOS/Linux owner proof、SSH/WSL、其他客户端与旧运行链退役；本实现不是全面迁移完成。
- [被动观察记录](2026-12-16-rust-codex-passive-observation.md)继续规定普通历史读取和 `observe` 不 resume、不写入，也不以短命 proxy generation 授权写操作。
- Gateway 写入与 resume HTTP 路由仅由 Linux `bridge-cli` 服务承载；Tauri 桌面不运行 Gateway。CLI 的交互退出边界见[桌面退出与 Linux CLI 服务控制](2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)及[Tauri 命令宿主决定](2026-12-20-rust-desktop-command-host.md)。Gateway 停止时持久 proxy 关闭，原生 Codex daemon 不归 Bridge 管理。
- [来源与能力](2026-12-09-client-provenance-and-capabilities.md)要求来源/provider/cwd 是原生持久身份；Windows owner proof 与会话来源分开核验。
- [原生事件只读失效](2026-12-16-rust-codex-live-invalidation.md)只唤醒已恢复 session 的只读状态读取；[命令与文件审批](2026-12-17-rust-codex-live-approval-responses.md)通过独立的一次性响应路径处理两类请求，不实现原始 server request 转发或增量事件重放。

## Alternatives considered

保持 send 与 stop 固定拒绝最安全，但无法验证真实端到端迁移；复用 observation 的 owner 会把短命连接代次误当 live capability。网关内注册当前长连接并在每次写前重核验，使能力仅限进程生命周期。stop 若为空请求并在网关处理时自动挑选活动 turn，迟到的旧点击可能误停新任务；因此前端必须提交所显示的 `activeTurnId`，服务端再次校验后才发送中断。把 Native RPC 错误全部当确定失败可能允许危险重试，因此除可证明发送前失败外统一 Unknown。自动恢复 unknown resume 可造成重复副作用，故只允许当前线程已加载且只读身份检查通过后的显式接管。把 AppServerClient 暴露给前端或接受客户端传入 provider/runtime/cwd 则越过信任边界，未采用。

## Testing

通过 Rust fake app-server 测试验证默认 resume 方法/精确参数、`notLoaded` 预检、provider 错配隔离、文本 turn 参数携带 submission UUID、停止请求只匹配显式活动 turn，以及 server 错误不会分类成可重试未发送。Skill 解析、cwd/disabled 过滤、强刷、原生 turn input 和回执冲突另见[原生 Skill 发送决定](../feature/2026-12-17-rust-codex-skill-send.md)。应用层测试验证 owner 变化不 dispatch、terminal 与 Unknown 回执不重放、确定未发送结果只 dispatch 一次。SQLite 测试验证完整 Codex owner/proxy 绑定、跨 reopen 的 Unknown send/resume、并发重复提交唯一胜者和旧回执退化 Unknown。Gateway lifecycle fixture 验证 CSRF/auth、本机 host、严格拒绝客户端 owner、未恢复时拒绝 send/stop、stop 必须携带 turn ID 并拒绝额外字段，以及只读 observe。Linux x64 workspace 定向测试通过；Windows x64 MSVC workspace `cargo check` 通过。命令/文件审批测试与其已知限制见[审批响应记录](2026-12-17-rust-codex-live-approval-responses.md)。

当前尚未真实连接 Windows Codex daemon/socket，也未用真实 CLI/App 会话验证 resume、turn/start、interrupt、disconnect、native event continuation 或安装包内操作。Linux WSL release helper 的隔离 SQLite/rollout 测试通过；`10.17.24.100` 仅运行已校验摘要的合成 helper `hello` 握手，子进程 `PATH` 为空且没有 Python 可执行路径，不访问该机 Codex 配置或会话。该测试主机不能替代本机 Windows owner probe 的真实验收。Linux/macOS 客户端写入仍因缺少 owner proof 而 fail closed。不得将上述 fixture、跨目标编译或此前只读 Windows 预览运行记录标记为真实会话验收。

## Consequences

网页历史读取仍不触发恢复；只有显式重新连接按钮动作注册会话。Gateway 重启后 live registry 为空、必须用户再次显式接管。普通文本及服务端强刷解析后的 Skill 可在 Windows x64 经已核验的 Codex app-server 分发，stop 按 `expectedTurnId` 精确绑定；回执未知时不重放。命令与文件审批仅开放安全投影、线程/turn 有效且 ID 一次性消费的两类动作；审批结果未知时不重放。权限、问答、计划、MCP、queue/steer、目标模式、实时事件续传与会话关闭仍保持不支持；普通文件附件仅按[Windows 本机附件决定](../feature/2026-12-19-rust-codex-local-attachments.md)开放。项目引用仅按[Rust 项目引用决定](../feature/2026-12-18-rust-codex-project-file-references.md)的有限平台范围开放。安装预览与真实 GUI/daemon 联调需要单独验收；旧 Python 能力不能因此退役。
