# Agent Note: Windows Tauri ZCode 隔离登录窗口

Status: implemented

## Problem

Windows Overview 已提供显式 ZCode 登录 action，但账号登录不能依赖旧 Electron/Python `local-service-host`，也不能让普通 renderer 读取或传递 JWT。通用 `desktop_action`、事件权限和远端 WebView 的信任边界不同；如果把通用命令授权给官网页面，远端登录内容即可触及本机桌面操作面。

## Decision

Windows `zcodeOfficialLoginStart` 只在用户明确点击后打开一个独立、incognito 的 Tauri `zcode-login` WebView，初始 URL 来自已保存且核验过本机 MID 的 ZCode 链接。导航只允许精确 HTTPS origin allowlist；子窗口也只允许该列表中的 HTTPS origin。该 WebView 的 capability 仅匹配 `https://zcode.z.ai/remote/v4*`，只授予 `zcode_login_complete`，不授予 `desktop_action`、事件或通用 invoke 权限。主窗仍单独拥有本机 `desktop_action` capability。

注入脚本只在顶层 `https://zcode.z.ai/remote/v4` 页面读取当前官网使用的 localStorage 登录记录。发现符合 provider、会话版本和用户字段格式的 JWT 后，脚本只提交一次 `flowId`、JWT、provider 和显示名到窄 Tauri completion command；它不把登录材料发给主 renderer、事件或日志。completion command 从调用窗口核验固定 label 和当前 origin/path，再核验进程内 pending flow UUID、TTL、provider、链接代次、当前保存链接及 DPAPI/链接文件写门禁，最后用当前 Windows 用户 DPAPI guarded publish。Tauri command 将收到的 JWT String 立即 move 到 `bridge-zcode::OfficialJwt`，该 provider 类型在校验前即装入 Zeroizing；desktop 不直接依赖 zeroize。存储层只在带界限的闭包内读取 JWT 并构造 DPAPI plaintext。保存新链接、连接、取消和 completion 共用 Console write gate；pending 登录时后端拒绝连接和改链，避免 UI 禁用状态被绕过后出现旧 JWT 与新 Relay owner 不一致。登录成功、用户取消、窗口关闭、文件变化或链接变化均不会自动重试或复用旧 flow。

这条入口捕获官网 WebView 完成登录后保存在其 localStorage 的当前 session；它没有把 `AuthorizationRequest` 的外部 OAuth authorization-code callback 接成 provider code exchange，也不搬迁旧 Electron/Python 登录密文。macOS、Linux 和 Linux CLI 均不开放此登录 action。

Tauri 复用既有 `desktop/features/clients/desktop-sessions.js` ZCode 面板，通过 `desktopSessions` 兼容层把其状态、保存链接、登录、连接、断开和忘记动作转接到 typed Rust actions；安全登录完成后仍由新 flow/window contract 捕获。Tauri Connect 在同一原有确认入口后直接调用 Rust Relay，不走 legacy Gateway client toggle。旧密文迁移和外部浏览器手动 callback 仍不支持，compatibility adapter 对应动作明确 fail closed；旧 UI 只有在 legacyLoginSaved 为真时才显示旧登录迁移按钮，本适配始终投影 false。

本决定接续[登录回执状态围栏](2026-12-22-rust-zcode-login-receipt-guard.md)、[Windows ZCode DPAPI 文件](2026-12-22-rust-storage-windows-zcode-login-file.md)与[Windows 显式连接动作](2026-12-22-rust-tauri-zcode-explicit-connect.md)，并遵循[复用现有桌面界面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)。旧页面入口通过 API 兼容层接入 Rust，没有新增或替换可见卡片；该接入不代表 session/history、真实官网账号或 Relay 端到端验收。

## Alternatives considered

- **使用系统浏览器并接入授权码 callback/provider exchange** — 可避免内嵌登录页并让授权代码走标准 OAuth 客户端流程，但当前 provider code exchange 与真实回调合同尚未实现；不能靠猜测官网行为替代验证，因此本切片沿用旧官方登录页现存的 localStorage session 捕获合同，并把外部 OAuth exchange 明确留作缺口。
- **将 `desktop_action` 或通用桌面权限授予远端登录窗** — 可复用已存在的 action dispatcher，但官网页面会得到读取本机配置和执行桌面操作的权限；登录窗只获得一条 flow-bound completion command。
- **保留旧 Electron/Python holder 代行登录** — 可继续使用已存在控制器，但保留旧 runtime、跨进程秘密 owner 和迁移阻塞；新 Tauri 路径不调用旧 holder。

## Consequences

Windows Tauri 有显式用户触发、隔离 capability、一次性 flow 和 DPAPI 写入的可用登录入口，JWT 不进入主 renderer。代价是登录实现依赖官网当前 localStorage schema 和安全 origin；页面变化时必须失败关闭并更新契约。guarded file publish 不是全系统跨进程 CAS，仍依赖 application write gate 和每次 completion 的文件/链接复核。真实官网、真实凭据、OAuth code exchange、升级后的账号行为及其它平台登录均未验收。

## Verification

- `cargo test --locked --offline -p bridge-storage`：82 项通过，覆盖对象身份受限的 DPAPI clear；`cargo test --locked --offline -p bridge-desktop`：102 项通过，含 Rust `zcodeOfficialForget` action。
- `cargo clippy --locked --offline -p bridge-zcode -p bridge-storage -p bridge-desktop --all-targets -- -D warnings`、`cargo fmt --all -- --check` 与 Windows x64 `cargo check --locked --offline -p bridge-desktop --target x86_64-pc-windows-msvc` 均通过。
- `node --test tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/rust-tauri-zcode-original-ui-bridge.test.cjs`：123 项通过；新增旧 ZCode 面板 typed action 兼容、无秘密状态投影、manual receipt/legacy migration fail closed 和 Gateway-free Connect 分支合同。
- `npm run verify-notes`：636 篇通过；`git diff --check` 通过。独立只读安全复核未发现剩余高/中优先级权限或竞态缺口。
- 本切片未执行真实 ZCode 登录或 Relay 操作；上面的合成测试不代表真实官网授权、DPAPI 用户配置或服务兼容验收。
