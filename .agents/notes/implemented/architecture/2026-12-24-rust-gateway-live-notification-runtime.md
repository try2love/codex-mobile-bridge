# Agent Note: Rust Gateway 实时第三方通知运行链

Status: implemented

## Problem

Linux bridge-cli 已将移动事件游标、已读确认和 Codex live 审批/完成事件迁入 Rust，但原版网页仍需访问通知默认值、通道配置和聊天级策略接口。Gateway 之前把聊天通知返回为 available:false，第三方通道只有 Rust provider 配置/测试能力，没有 Rust Gateway 事件生产者。继续依赖 Python manager 会让 Linux CLI 的通知配置与实时投递保持在旧运行链。

## Decision

Linux bridge-cli Gateway 复用 bridge-providers::notifications，通过受现有登录、Origin、CSRF 和 body limit 保护的路由提供原版 /api/notifications/defaults、/api/notifications/channels/*、/api/sessions/{id}/notifications 契约。通道读取只返回普通设置与凭据存在标记；Webhook URL 仅由已认证的显式读取请求返回，Token、请求头和签名密钥不进入普通响应。会话策略只接受本机 Codex UUID，保存前要求该会话仍可读；旧 notification-watches.json 中的明确关注值继续参与兼容计算。

LiveCodexThread 的现有只读通知回调在写入 mobile-events.json 后，也为受支持的审批请求和 turn 完成事件排入第三方通知账本。当前默认/会话策略在排队和发送前各核验一次。每条投递用目标 fingerprint、host、thread、原生事件 ID 和类型生成稳定 key；notification-delivery.json 只保存 key、投递状态、退避时间和无秘密路由元数据。独立异步 worker 每 3 秒检查到期任务，发送超时 10 秒、响应正文最多 64 KiB、禁用 HTTP 重定向，并对 loopback 通道禁用系统代理。失败使用 10 秒起步且封顶 300 秒的退避。目标关闭或策略关闭时取消待投递任务。通道测试与桌面共用请求构造和服务回执校验，签名时间取当前系统时钟。测试请求只接受对应通道的参数，未知端点 ID 导致拒绝。

已接入的 LiveCodexThread 提供实时审批与完成回调，[本机完成观察](2026-12-24-rust-mobile-events-runtime.md)还通过 Codex 索引与追加日志发现新完成的任务。两条路径以相同的原生 thread 和 turn 标识去重。扫描结果只证明原生任务完成，待确认状态仍须来自原生连接。Windows Tauri 只保存和测试本机通道。后台等待轮次、attention、其它桌面 provider、入口地址、安全封禁、移动 push 与云中继仍需迁移。

当场审计了[移动事件运行链](2026-12-24-rust-mobile-events-runtime.md)与[Tauri 本机通知配置运行链](2026-12-24-rust-tauri-notification-config-runtime.md)：前者共享同一 Codex 回调但继续负责移动事件文件，后者继续负责 Windows 本机配置与测试；两者均未被替代并已互链。移动版本提醒的平台筛选、旧 Python 第三方配置合同和一般 Webhook provider 校验继续独立适用。未发现需要拒绝或归档的 Rust Gateway 通知提案。

## Harness 通知

Linux CLI 对[已启用的插件档案](../feature/2026-10-28-dsh-generic-plugin-binding.md)按 `desktop:deepseek` 和稳定会话 ID 隔离策略、[移动收件箱](2026-12-24-rust-mobile-events-runtime.md)和已读游标。只认顶层列表明确未归档的会话。新增待处理请求从列表取得，完成事件还须核验详情与列表属于同一执行者，并在上一次历史锚点之后看到明确完成的 `turn/end`。首次观察、启用代次或插件端点变化时重建基线。读取只投影事件标识和类别，发送前复核来源与策略。

每轮结束后等两秒。详情预算合计四秒，单次最多一秒，最多尝试八页，失败也计数。优先检查一个活动或变化的会话，再为首次观察保留一个位置，其余按上次尝试顺序轮转。连续超时可能延迟或漏掉短暂状态，扫描不会为推断完成而启动会话。Windows 与 Debian 的 `deepseek_notices_require_native_evidence_and_the_registered_profile` 验证归档、子会话、请求去重、完成和停用。

## Alternatives considered

只读详情可以减少一次列表查询，但插件仅在顶层列表可靠标识归档。把详情缺失的归档字段视作已归档会漏掉完成事件，视作未归档又会把已隐藏会话带入通知。

### 在 live 回调内同步发送 HTTP

同步发送能立即报告外部接受结果，而且不需要持久队列。下游网络慢或超时会占用 Codex 事件回调并拖延移动事件保存；因此回调只写无秘密、幂等的投递记录，HTTP 在独立 worker 中执行。

### 保持 Python manager 作为通知唯一生产者

Python manager 已覆盖更完整的历史扫描、attention、桌面客户端、地址和安全通知，保留它可避免短期能力回退。但 Linux CLI 的新服务已链接 Rust Gateway，持续依赖 Python 会让原版网页路由和可用运行时分裂；因此将现有 Rust live watcher 可证明的审批/完成切片接入 Rust，并保留未迁移消费者的 Python 实现。

### 将请求正文或秘密配置复制进投递记录

保存完整请求可让重试完全重放同一字节，且不依赖后续配置。请求头、请求体和 Webhook URL 可能含 Token 或签名，复制它们会扩大敏感落盘面；因此记录只保存事件与目标摘要元数据，发送时重新读取当前配置并确认原目标 fingerprint 仍启用。

## Consequences

Linux bridge-cli 现在可以通过原版 Web 聊天设置通道、默认提醒和本机 Codex 会话策略，并异步发送已连接 live watcher 观察到的审批/完成第三方提醒。持久 delivery key 阻止重复事件再次入账，配置修改和发送失败有明确取消与退避状态。

Gateway 仍不会主动发现未恢复的 Codex 会话，也没有迁移旧 manager 的全部扫描、attention 和地址/安全事件源。线程列表 watch 管理及 provider-specific 桌面会话 HTTP 策略尚未接入 Rust Gateway。移动 native push、云通知生产和真实下游设备到达仍需单独实现或验收。Windows Tauri 的测试按钮会主动发送用户明确请求的测试通知，不能据此声称 Windows 具有后台事件生产。

## Verification

- cargo test --locked --offline --workspace 通过，1108 项通过、6 项忽略；其中 Gateway API 回归覆盖未登录拒绝、配置遮蔽、Codex session policy、缺少 CSRF 拒绝和原版 UI 路由。
- 受控 loopback HTTP 接收器验证 live approval 事件构成 ntfy 请求、授权头只在出站请求中出现、账本不含 Token/正文且相同事件只有一条投递记录。该夹具不访问真实第三方服务或手机。
- cargo check --locked --offline -p bridge-gateway 与 Windows x86_64 MSVC 的 bridge-desktop/bridge-gateway all-targets check 通过。Workspace all-target Clippy、cargo fmt --all、desktop frontend（2479 passed、11 skipped）、17 crate 边界和 656 篇 Note gate 通过。
- 当前验证不证明 Linux 打包安装、真实 Codex owner 下的 live watcher、外部 ntfy/Bark/PushPlus/Webhook 接受或手机后台到达；这些仍待平台与用户配置验收。

## Related

- [Rust Gateway 移动事件运行链](2026-12-24-rust-mobile-events-runtime.md)
- [Rust/Tauri 本机通知配置运行链](2026-12-24-rust-tauri-notification-config-runtime.md)
- [Linux Rust 客户端预览](../../../../docs/linux-rust.md)
