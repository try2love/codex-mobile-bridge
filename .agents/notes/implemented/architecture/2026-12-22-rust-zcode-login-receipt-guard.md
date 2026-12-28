# Agent Note: Rust ZCode 登录回执状态围栏

Status: implemented

## Problem

系统浏览器授权完成后，回调 URL 不能直接交给普通 renderer 或网络 provider。旧 Electron 控制器已经按 state、来源、路径、代际、过期时间和单次使用过滤回执；Rust/Tauri 需要一个不接网络、凭据或窗口的纯状态围栏，先把可接受回执缩小到明确合同。

## Decision

`AuthorizationRequest::parse` 先核验旧客户端允许的官网授权入口：Z.ai 的 `chat.z.ai`/`zchat.z.ai` `/api/oauth/authorize` 与 `redirect_uri`，BigModel 的 `bigmodel.cn`/`open.bigmodel.cn` `/login` 与 `redirect`。state 和 provider-specific redirect 参数必须各出现一次；redirect 再限于 `https://zcode.z.ai` 的四个旧 callback path，保存并校验其固定 query。授权 URL、provider state 使用 `Zeroizing<String>`，自定义 Debug 隐去 URL/state。`LoginFlowGuard::begin_from_authorization` 消费这个已验证类型，不另造 OAuth state；provider 可为 `zai`、`zai_cn` 或 `bigmodel`，并必须匹配授权服务。state 最多 8 KiB，与旧授权 URL parser 的限制一致。每个挑战带独立 flow ID 和 link generation，10 分钟有效；新 begin 替换旧流程，`cancel(flow_id)` 只能取消仍为当前 owner 的流程，陈旧取消不能清除新挑战。challenge 不向调用方暴露真实 state。

`consume_callback` 只接受不超过 16 KiB 的 HTTPS URL，要求 origin/path 与 challenge 精确一致、无 userinfo/fragment、所有 redirect 固定 query 值完全一致。回执必须恰有一个匹配 state 和一个 `code` 或 `authCode`；两键同时出现、重复值、未知参数、固定参数缺失/变化、空白授权码、控制字符和超界值均被拒绝。这个二选一兼容范围来自旧 `completeLoginReceipt`，不扩大到任意字段。拒绝回执不消耗有效挑战；成功后挑战立即被取出并标记已消费；过期或显式取消终止流程。`AuthorizationReceipt` 带 flow ID、provider、redirect identity 和 link generation；完整 callback URL 以 `Zeroizing<String>` 持有，不实现序列化，且只能通过 crate-private `take_callback_url_for_completion` 取出一次。guard 不单独返回授权码，不交换 OAuth。challenge/request/receipt 自定义 Debug 不打印授权 URL、state 或 callback URL。

本切片只负责授权入口/回执的纯 Rust 合同，不实现 OAuth 交换、HTTP、WebSocket、Tauri command、隔离窗口、DPAPI 文件、renderer 事件或真实账号登录。调用方必须在打开浏览器前使用 `AuthorizationRequest::parse`，并在接回执、派发 callback、等待官网完成及 DPAPI 发布前重新核验 flow ID、登录代次、账号与设置文件身份、当前链接、link generation 和窗口 owner；callback 派发前标记为已使用，结果未知不得自动重放。guard 不替代这些异步生命周期检查。它接续[旧系统浏览器回执决定](../../implemented/feature/2026-11-16-zcode-system-browser-login.md)、[Rust Windows DPAPI 文件存储](2026-12-22-rust-storage-windows-zcode-login-file.md)和[Rust/Tauri 官方远控迁移提案](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)；完整登录链路仍待后续窗口和 provider 接入。

## Alternatives considered

- **让 renderer 生成/比较 state 并直接提交任意 URL** — 可少一层 Rust 代码，但会把秘密和回执信任边界暴露给网页脚本，因此 state、URL 解析和一次性消费全部留在 Rust。
- **由 Rust 另生成 OAuth state 并重建官网授权请求** — 形式上更接近常见 OAuth 客户端，但旧官网自行创建授权请求和 state，且没有已验证的登录交换协议；guard 接续经 allowlist 核验的官网 request，不臆测新协议。
- **把回调限制为 `state` + `code`，拒绝固定 redirect 参数与 `authCode`** — 合同更短，但会拒绝旧客户端已支持的正式回执；只兼容挑战里已固定的 query 和单个授权码字段，不接受任意额外项或含糊的双码。
- **在 guard 中直接交换 authorization code 或保存 JWT** — 能更早显示登录成功，但混合网络、存储、窗口生命周期和结果未知语义；guard 保持纯内存状态机。
- **无条件取消当前 pending challenge** — 调用简单，但迟到的旧界面操作可以取消后来启动的流程；取消必须携带当前 flow ID。

## Consequences

后续 Tauri 登录窗口可以从已验证的官网授权 request 开始同一 state/redirect 流程，并只把一次性 callback 交给 provider 内部完成；旧系统浏览器固定 query、两种单一授权码字段和 state 上限得到保留。回执不能序列化、不能从 guard 重复生成，迟到的旧 flow cancel 也不会影响新 owner。代价是当前没有 OAuth exchange、系统浏览器/隔离窗口接线、DPAPI 发布或真实账号验收；provider 仍需在任何 await 前后核对窗口/文件/登录代次，并保留未知结果而不重放。

## Verification

- 单元测试覆盖授权入口 origin/path 与 redirect key allowlist、重复 state/redirect 拒绝、8 KiB state 上限、state/code/callback URL 脱敏、固定 query、`code`/`authCode` 单值兼容、HTTPS/userinfo/fragment 限制、未知/重复 query、provider/service 匹配、10 分钟 TTL、拒绝回执后继续有效、一次性消费、按 flow ID 取消及新代次替换旧 state。
- 测试只使用合成 HTTPS URL/state/code，不访问网络、Tauri、真实账号、凭据或系统浏览器；官网提供 OAuth state，flow ID 使用 UUID。Windows x64 当前 `cargo test --locked --offline -p bridge-zcode -p bridge-platform -p bridge-desktop` 为 192 项通过、7 项忽略；三 crate strict Clippy、`cargo fmt --all -- --check` 和 MSVC target check 通过。Linux ext4 `bridge-zcode login::tests` 12 项通过，三 crate Linux strict Clippy 通过；完整 Linux ZCode suite 仍有一项未改动的 Relay timing fixture 失败（预期 `Kicked`、实得 `Timeout`，单独重跑复现），因此不宣称完整 Linux ZCode suite 通过。`npm run verify-notes` 检查 629 篇笔记通过。这些切片证据不代表 workspace、Tauri 登录链或真实账号验收。
