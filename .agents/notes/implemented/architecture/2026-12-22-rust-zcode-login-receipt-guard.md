# Agent Note: Rust ZCode 登录回执状态围栏

Status: implemented

## Problem

系统浏览器授权完成后，回调 URL 不能直接交给普通 renderer 或网络 provider。旧 Electron 控制器已经按 state、来源、路径、代际、过期时间和单次使用过滤回执；Rust/Tauri 需要一个不接网络、凭据或窗口的纯状态围栏，先把可接受回执缩小到明确合同。

## Decision

`AuthorizationRequest::parse` 按服务核对授权入口、唯一 state 和唯一重定向参数。Z.ai 使用 `chat.z.ai` 或 `zchat.z.ai` 的 `/api/oauth/authorize` 与 `redirect_uri`，BigModel 使用 `bigmodel.cn` 或 `open.bigmodel.cn` 的 `/login` 与 `redirect`。网页回跳复用官方远控链接解析器，只接受 `https://zcode.z.ai/remote/v4` 及本次设备的 SID、MID 和可选的 name、app_version。`/web-remote/callback` 和各 CLI 回调路径均拒绝。授权网址和 state 使用 `Zeroizing<String>`，调试输出脱敏。挑战绑定 provider、flow UUID、链接代次和十分钟期限，取消只对当前 flow 生效。

`consume_callback` 核验 HTTPS 来源、路径、完整固定参数与唯一 state。当前官方网页的 `parseCallbackParams` 仍读取 `code` 与 `authCode`。围栏只接受其中一个单值，拒绝重复、歧义、控制字符、额外参数和超界值。授权 state 上限 8 KiB，回调网址上限 16 KiB。校验失败保留有效挑战，成功后只允许取出一次脱敏回执。[官方 4.2.0 网页](https://zcode.z.ai/remote/v4/4.2.0/assets/index-D5v_E3N1.js)

[Tauri 登录窗](2026-12-22-rust-tauri-zcode-incognito-login-window.md)使用独立的 `begin_local_storage_capture` 和 `consume_local_storage_capture`。官网自行完成授权和换票，Rust 仅接收当前版本的会话投影。两种挑战无法互换。存储和连接继续由[平台资料写入](2026-12-22-rust-storage-windows-zcode-login-file.md)与[官方远控](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)核验。

## Alternatives considered

- **让 renderer 生成/比较 state 并直接提交任意 URL** — 可少一层 Rust 代码，但会把秘密和回执信任边界暴露给网页脚本，因此 state、URL 解析和一次性消费全部留在 Rust。
- **由 Rust 另生成 OAuth state 并重建官网授权请求** — 形式上更接近常见 OAuth 客户端，但旧官网自行创建授权请求和 state，且没有已验证的登录交换协议；guard 接续经 allowlist 核验的官网 request，不臆测新协议。
- 单独接受 `code` 会拒绝当前官网同一协议中的另一种提供商回执。两个字段共同出现时无法确认授权码归属，必须拒绝。
- **在 guard 中直接交换 authorization code 或保存 JWT** — 能更早显示登录成功，但混合网络、存储、窗口生命周期和结果未知语义；guard 保持纯内存状态机。
- **无条件取消当前 pending challenge** — 调用简单，但迟到的旧界面操作可以取消后来启动的流程；取消必须携带当前 flow ID。

## Consequences

主窗口无法提交回调或取得授权码，旧流程关闭与迟到的回执无法消费新挑战。网页完成授权后，只有已核对的顶层设备页面可以提交登录。用户需要在结果未知时重新核对当前状态。

## Verification

- Windows 与 Debian 的 `bridge-zcode` 登录专项各 15 项通过，覆盖当前网页会话、旧重定向路径拒绝、固定参数、错误来源、授权码歧义、过期、取消、重放和秘密脱敏。
- 专项使用合成数据。三个平台的原生 WebView 验收见[隔离登录窗](2026-12-22-rust-tauri-zcode-incognito-login-window.md)。
