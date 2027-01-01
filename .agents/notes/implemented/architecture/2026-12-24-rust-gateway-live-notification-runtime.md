# Agent Note: Rust Gateway 实时第三方通知运行链

Status: implemented

## Problem

Linux bridge-cli 已将移动事件游标、已读确认和 Codex live 审批/完成事件迁入 Rust，但原版网页仍需访问通知默认值、通道配置和聊天级策略接口。Gateway 之前把聊天通知返回为 available:false，第三方通道只有 Rust provider 配置/测试能力，没有 Rust Gateway 事件生产者。继续依赖 Python manager 会让 Linux CLI 的通知配置与实时投递保持在旧运行链。

Claude Code 的本机工作台已有显式执行者和完成记录扫描，但待确认请求此前只刷新当前会话。仅按执行代次判断通知是否有效，还会在同一个进程再次提问时恢复上一笔已处理请求的未读状态。

## Decision

Linux bridge-cli Gateway 复用 bridge-providers::notifications，通过受现有登录、Origin、CSRF 和 body limit 保护的路由提供原版 /api/notifications/defaults、/api/notifications/channels/*、/api/sessions/{id}/notifications 契约。通道读取只返回普通设置与凭据存在标记；Webhook URL 仅由已认证的显式读取请求返回，Token、请求头和签名密钥不进入普通响应。会话策略只接受本机 Codex UUID，保存前要求该会话仍可读；旧 notification-watches.json 中的明确关注值继续参与兼容计算。

LiveCodexThread 的现有只读通知回调在写入 mobile-events.json 后，也为受支持的审批请求和 turn 完成事件排入第三方通知账本。当前默认/会话策略在排队和发送前各核验一次。每条投递用目标 fingerprint、host、thread、原生事件 ID 和类型生成稳定 key；notification-delivery.json 只保存 key、投递状态、退避时间和无秘密路由元数据。独立异步 worker 每 3 秒检查到期任务，发送超时 10 秒、响应正文最多 64 KiB、禁用 HTTP 重定向，并对 loopback 通道禁用系统代理。失败使用 10 秒起步且封顶 300 秒的退避。目标关闭或策略关闭时取消待投递任务。通道测试与桌面共用请求构造和服务回执校验，签名时间取当前系统时钟。测试请求只接受对应通道的参数，未知端点 ID 导致拒绝。

已接入的 LiveCodexThread 提供实时审批与完成回调，[本机完成观察](2026-12-24-rust-mobile-events-runtime.md)还通过 Codex 索引与追加日志发现新完成的任务。两条路径以相同的原生 thread 和 turn 标识去重。扫描结果只证明原生任务完成，待确认状态仍须来自原生连接。Windows Tauri 只保存和测试本机通道。Linux CLI 的入口与安全事件由下述网关来源提供。后台等待轮次、attention、其它桌面 provider、移动 push 与云中继仍需迁移。

当场审计了[移动事件运行链](2026-12-24-rust-mobile-events-runtime.md)与[Tauri 本机通知配置运行链](2026-12-24-rust-tauri-notification-config-runtime.md)：前者共享同一 Codex 回调但继续负责移动事件文件，后者继续负责 Windows 本机配置与测试；两者均未被替代并已互链。移动版本提醒的平台筛选、旧 Python 第三方配置合同和一般 Webhook provider 校验继续独立适用。未发现需要拒绝或归档的 Rust Gateway 通知提案。

## 入口与自动封禁来源

`notifications/system.rs` 在 Linux CLI 网关生命周期内每三秒读取当前通道。入口集合只来自本次全部成功绑定并完成 TLS 配置的非回环 socket；发送前还通过无代理、禁止重定向、一秒总超时的 loopback `/api/health` 核验当前实例。保存的 NAS、域名或外部连接偏好不能作为已生效入口。当前监听集合在实例内不变，更改网络设置后重启产生新的 `gateway.started`；没有运行中改址或隧道连接时，不伪造 `gateway.address_changed`。回环单入口不向第三方公布无法从手机访问的地址。

自动封禁只读取 `Auth` 在持久化完成后释放的账本锁所投影的事件编号、IP 和失败次数。封禁新增唯一 UUID，旧 Rust 封禁记录缺少编号时在 `Auth::open` 的原子事务内补齐；重复非空编号拒绝启动。解除后再次封禁产生新编号，不依赖秒级时间戳区分两次事件。该格式规范化与[既有认证状态迁移](../bug-fix/2026-12-19-rust-auth-state-array-migration.md)共同适用，不读取旧 Python 的认证文件。

投递继续复用无秘密账本、目标 fingerprint、退避及有界 HTTP。账本只存内部来源、事件编号和目标摘要，IP、入口 URL、正文、登录信息不复制进来；发送时重读当前封禁或当前实例构造 `security.ip_blocked` / `gateway.started`，Webhook 的 host 和 count 分别使用当前地址名与失败次数或地址数量。解除封禁、网关退出、旧实例、目标或开关失效均取消待发。关闭安全提醒时，当前封禁编号写入 `notification-system-state.json` 的静默集合；重新打开不会补发这些旧封禁。静默文件损坏或写入失败时，安全来源拒绝排队或投递，原文件不清空。外部已接收而本机回执未保存仍可能重复，当前账本不宣称跨服务 exactly-once。

当前入口和仍生效封禁的目标回执不参与普通聊天历史裁剪；其它历史在账本超过五千项时保留最近四千项，防止被周期扫描的来源在回执淘汰后重复发送。保留集合受当前封禁数量和当前已启用通道限制。静默状态写入暂时失败时，同一进程仍在内存保留观察到的关闭决定，存储恢复后先补存静默集合再允许投递；这不能证明存储故障期间掉电后的数据持久性。

该切片原地扩展本篇的无秘密来源与投递契约；移动事件继续由原笔记负责，Windows Tauri 仍不启动 Gateway。原 Python 的入口、安全生产者继续服务尚未退役的旧发行入口，不能由本次迁移推断旧发行链已删除。

## Claude Code 待确认通知

Linux CLI 对本机管理登录已显式继续或创建的 Claude Code 执行者观察待确认请求。现有状态订阅唤醒后及每两秒重查一次；只有当前登录、相同执行代次、账号与项目范围、原生进程和待确认状态均有效时，才读取该执行者内存中的审批列表。单次读取最多等一秒。读取不会启动客户端、恢复历史会话、提交模型消息或回答审批。SSH、WSL 历史和普通历史读者不会因此获得本机执行者。

通知来源摘要绑定本次网关、原登录、会话范围和执行代次；事件摘要再绑定当前审批的一次性编号。工具名、工具输入、问题正文、原生请求编号及可回答的审批编号均不进入移动收件箱或投递账本。普通标题和正文、策略、目标指纹、去重、退避和有界响应继续复用现有通知运行链。投递前重新核对原登录、原生范围及仍未处理的同一请求，过期来源取消，不能凭已保存历史或旧通知恢复执行者。移动收件箱同时按当前执行代次、原登录和待确认状态过滤事件、摘要与未读数；完成通知继续使用独立的只读日志来源。

原生审批容器在插入、撤回、消费和清空时同步维护仅有一次性编号的内存快照，运行任务结束后快照失效。移动读取按当前请求编号逐项过滤，而非把 `ApprovalRequired` 当作整个执行代次的通行证；同进程后续提问不会复活旧请求。文件中的 `sourceEvent` 仅为通知摘要，和来源证明一样不进入公开事件投影。状态事件只唤醒读取，持久通知及 HTTP 投递前仍执行独立的原生核验。

## Harness 通知

Linux CLI 对[已启用的插件档案](../feature/2026-10-28-dsh-generic-plugin-binding.md)按 `desktop:deepseek` 和稳定会话 ID 隔离策略、[移动收件箱](2026-12-24-rust-mobile-events-runtime.md)和已读游标。只认顶层列表明确未归档的会话。新增待处理请求从列表取得，完成事件还须核验详情与列表属于同一执行者，并在上一次历史锚点之后看到明确完成的 `turn/end`。首次观察、启用代次或插件端点变化时重建基线。读取只投影事件标识和类别，发送前复核来源与策略。

每轮结束后等两秒。详情预算合计四秒，单次最多一秒，最多尝试八页，失败也计数。优先检查一个活动或变化的会话，再为首次观察保留一个位置，其余按上次尝试顺序轮转。连续超时可能延迟或漏掉短暂状态，扫描不会为推断完成而启动会话。Windows 与 Debian 的 `deepseek_notices_require_native_evidence_and_the_registered_profile` 验证归档、子会话、请求去重、完成和停用。

## Alternatives considered

使用 IP、秒级封禁时间和失败次数派生事件编号可避免扩充认证记录，但无法区分同秒解除后再次发生的封禁。每次封禁保存新 UUID 需要一次已有记录规范化，却可以把通知与当前已提交事件一一绑定。


仅依据 Claude 的 `ApprovalRequired` 状态可以避免读取待确认列表，却无法区分同一会话的多笔请求，也不能在投递前核验请求是否已撤回。沿用原执行者的只读审批快照能保留这项边界，代价是每次候选观察和实际投递各有一次有界核验。

只读详情可以减少一次列表查询，但插件仅在顶层列表可靠标识归档。把详情缺失的归档字段视作已归档会漏掉完成事件，视作未归档又会把已隐藏会话带入通知。

### 在 live 回调内同步发送 HTTP

同步发送能立即报告外部接受结果，而且不需要持久队列。下游网络慢或超时会占用 Codex 事件回调并拖延移动事件保存；因此回调只写无秘密、幂等的投递记录，HTTP 在独立 worker 中执行。

### 保持 Python manager 作为通知唯一生产者

Python manager 已覆盖更完整的历史扫描、attention、桌面客户端、地址和安全通知，保留它可避免短期能力回退。但 Linux CLI 的新服务已链接 Rust Gateway，持续依赖 Python 会让原版网页路由和可用运行时分裂；因此将现有 Rust live watcher 可证明的审批/完成切片接入 Rust，并保留未迁移消费者的 Python 实现。

### 将请求正文或秘密配置复制进投递记录

保存完整请求可让重试完全重放同一字节，且不依赖后续配置。请求头、请求体和 Webhook URL 可能含 Token 或签名，复制它们会扩大敏感落盘面；因此记录只保存事件与目标摘要元数据，发送时重新读取当前配置并确认原目标 fingerprint 仍启用。

## Consequences

Linux bridge-cli 现在可以通过原版 Web 聊天设置通道、默认提醒和本机 Codex 会话策略，并异步发送已连接 live watcher 观察到的审批/完成第三方提醒。持久 delivery key 阻止重复事件再次入账，配置修改和发送失败有明确取消与退避状态。

Gateway 的本机 Codex、Claude Code 完成扫描和 Harness 原生观察各自保持来源与预算；本机 Claude Code 待确认提醒只使用已授权执行者。入口与安全来源增加一次有界本机健康请求、认证状态编号规范化及静默集合持久化；当前实例内没有动态隧道改址。封禁记录增写 id 后，较早且严格拒绝未知字段的 Rust 候选不能直接读取该状态；回退这些候选需要恢复对应的升级前认证资料备份，当前只验证新格式的同版本重启，不扩大为旧候选回滚验收。旧 manager 的全部 attention、其它桌面 provider、移动 native push、云通知和真实下游设备到达仍需逐项迁移或验收。Windows Tauri 的测试按钮会主动发送用户明确请求的测试通知，不能据此声称 Windows 具有后台事件生产。

## Verification

### 入口与自动封禁

- Windows Gateway all-targets 扩大回归 202 项通过、3 项忽略；Debian 为 213 项通过、4 项忽略，内部自启动夹具的独立汇总不重复累计。最终源码在两端分别通过 9 项系统来源、2 项认证规范化和 1 项显式原生监听专项。最后两项系统反例覆盖关闭决定落盘失败后的重开，以及已排队入口在关闭或停服后取消；不把较早全量批次当作这些新增反例的证据。
- 原生专项通过实际临时 Gateway 验证当前 TLS 绑定地址、实例、入口投递、第五次错误密码后的封禁持久化、同 IP 登录撤销、解封不恢复旧登录、去重、无秘密账本和正常停止。所有出站请求只到隔离回环接收器，不证明真实第三方或手机后台到达。
- 两端 bridge-gateway all-targets 严格 Clippy、Windows 格式和空白检查、18 包依赖边界通过。原版通知界面及聊天已读 Node 回归 56 项通过。
- Linux x64 CLI 新归档 SHA-256 为 `ba8e433a93444c5c5ad9814af83e45ca78cafe63623c947b04b574bc76d7eb49`，包内助手摘要为 `d8133f6b57d91187ee719934262ffc30d45f0bd29442eddedde2ee005e7a1948`。9 项构建输入（含 Cargo 清单与锁文件）与 Linux 构建副本逐字节一致，6 个载荷文件没有 Python/Electron。归档解包后直接运行包内 CLI，入口和封禁各投递一次，验证登录撤销、无重复、无秘密账本及 SIGTERM 零码退出。同一解包产物以当前 Claude Code `2.1.358` 和隔离模型服务完成 Chromium/WebKit 宽窄四视口原版工作台，覆盖发送、审批通知与去重、回答后隐藏、停止、登录交接、新建和附件输入。
- 首轮 HTTP 夹具误将 ntfy JSON 投递配置为 topic 路由；最终夹具按现有 provider 的根路径 JSON 合同捕获。新解包夹具首轮误读服务记录的单数 url，改用实际 urls 集合后通过，原失败日志保留；未改变产品协议或认证边界来迎合夹具。


### Claude Code 待确认通知

- `cargo test --locked --offline -p bridge-gateway -p bridge-claude --all-targets -- --test-threads=4`：Windows x64 顶层目标共 258 项通过、3 项原有专项忽略；Debian x64 共 274 项通过、4 项原有专项忽略。内部自启动测试的汇总不重复累计。Windows `bridge-desktop` 同并发补验 174 项通过、16 项原有专项忽略。
- 连续审批回归核对原生容器在插入、消费、撤回、清空及退出后立即更新编号快照；收件箱核对同代次新请求不能恢复旧事件或 pending 未读。最后补齐 `sourceEvent` 公开投影屏蔽后，Windows 与 Debian 的 `mobile_events::` 各 6 项通过；公开事件不含内部来源字段。
- Windows 三个受影响包及 Debian 两包的 all-targets 严格 Clippy 通过。原版通知界面与移动事件 Node 回归 50 项通过；依赖边界仍为 18 个 Rust 包。
- 最终 Linux CLI 候选解包后以真实 Claude Code `2.1.358` 和隔离模型服务运行原版工作台，Chromium、WebKit 各宽窄两种视口均通过。验证被动读取、显式继续、原生改名、用量、模型和思考强度、待确认收件箱与 ntfy 投递、去重、回答后隐藏、同号重放、停止及跨登录交接；同一归档还通过新建、首条消息回执、项目与模型隔离、文件引用、纯图片输入和 CLI 退出。归档摘要与来源核验见[Linux 验证](../process/2026-12-23-rust-linux-formal-validation-job.md)。
- 首次扩大回归保留取消返回值断言错误、测试闭包生命周期错误与 Debian 缺少 Node 的失败批次；修正夹具及工具路径后复验。原生夹具最初误把私有来源证明当作公开字段；后续又实际检出 `sourceEvent` 进入公开投影，生产投影与断言同时补齐。Windows 桌面首次扩大回归遇到进程映像查询拒绝，定向复跑及完整 4 线程桌面复验均通过，未放宽生产进程身份核验。

### 既有通知运行链

- cargo test --locked --offline --workspace 通过，1108 项通过、6 项忽略；其中 Gateway API 回归覆盖未登录拒绝、配置遮蔽、Codex session policy、缺少 CSRF 拒绝和原版 UI 路由。
- 受控 loopback HTTP 接收器验证 live approval 事件构成 ntfy 请求、授权头只在出站请求中出现、账本不含 Token/正文且相同事件只有一条投递记录。该夹具不访问真实第三方服务或手机。
- cargo check --locked --offline -p bridge-gateway 与 Windows x86_64 MSVC 的 bridge-desktop/bridge-gateway all-targets check 通过。Workspace all-target Clippy、cargo fmt --all、desktop frontend（2479 passed、11 skipped）、17 crate 边界和 656 篇 Note gate 通过。
- 上述早期合成验证不替代本篇的解包候选验证。正式 Linux 安装、真实 Codex owner 下的 live watcher、外部 ntfy/Bark/PushPlus/Webhook 接受和手机后台到达仍待平台与用户配置验收。

## Related

- [Rust Gateway 移动事件运行链](2026-12-24-rust-mobile-events-runtime.md)
- [Rust/Tauri 本机通知配置运行链](2026-12-24-rust-tauri-notification-config-runtime.md)
- [Linux Rust 客户端预览](../../../../docs/linux-rust.md)
