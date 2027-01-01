# Agent Note: Tauri ZCode 隔离登录窗口

Status: implemented

## Problem

Windows Overview 已提供显式 ZCode 登录 action，但账号登录不能依赖旧 Electron/Python `local-service-host`，也不能让普通 renderer 读取或传递 JWT。通用 `desktop_action`、事件权限和远端 WebView 的信任边界不同；如果把通用命令授权给官网页面，远端登录内容即可触及本机桌面操作面。

## Decision

Windows、Mac 与 Linux 桌面只在用户点击 `zcodeOfficialLoginStart` 后打开独立的 `zcode-login` 隐私窗口。导航限于已登记的 HTTPS 来源，ZCode 站点只允许 `/remote/v4`。窗口仅获 `zcode_login_complete`。Mac 的权限按 `https://zcode.z.ai/remote/v4*` 匹配。WebView2 与 WebKitGTK 实测只向 Tauri 的自定义协议传递 Origin，权限按 `https://zcode.z.ai/` 精确匹配。Rust 从调用窗口读取当前顶层文档，逐字核对本次生成的完整地址。

打开页面时选用官方 4.2.0 资源。回跳按官网顺序生成 `app_version`、`sid`、`mid` 和可选的 `name`，原链接保留用于复核设备与代次。带有授权码或 state 的回跳页等官网完成换票并返回设备页面。只读 `oauth:browser_session` 版本 1，核验 `revision`、provider、`userInfo.id/username/displayName` 和 `zcodeJwtToken` 后才提交一次。Rust 的 `BrowserSession` 只接收约定的投影，拒绝缺字段和额外字段。JWT 在反序列化时即由 `Zeroizing` 持有。

写入之前再次检查一次性流程、十分钟期限、保存的链接、本机 MID、凭据和文件身份。保存链接、连接、取消和完成共用写锁，登录期间拒绝连接和改链。Windows 用当前用户 DPAPI，Mac 用[资料目录凭据容器](2026-12-29-rust-macos-zcode-profile-vault.md)，Linux 使用[系统密钥环](2026-12-31-linux-zcode-secret-service.md)。Linux CLI 的网关权限独立。

Tauri 复用既有 `desktop/features/clients/desktop-sessions.js` ZCode 面板，通过 `desktopSessions` 兼容层把其状态、保存链接、登录、连接、断开和忘记动作转接到 typed Rust actions；安全登录完成后仍由新 flow/window contract 捕获。Tauri Connect 在同一原有确认入口后直接调用 Rust Relay，不走 legacy Gateway client toggle。旧密文迁移和外部浏览器手动 callback 仍不支持，compatibility adapter 对应动作明确 fail closed；旧 UI 只有在 legacyLoginSaved 为真时才显示旧登录迁移按钮，本适配始终投影 false。

[登录回执围栏](2026-12-22-rust-zcode-login-receipt-guard.md)、[Windows 登录文件](2026-12-22-rust-storage-windows-zcode-login-file.md)和[显式连接动作](2026-12-22-rust-tauri-zcode-explicit-connect.md)共同约束原版界面的登录、存储和历史读取。[复用现有桌面界面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)

## Alternatives considered

- **使用系统浏览器并接入授权码 callback/provider exchange** — 可避免内嵌登录页并让授权代码走标准 OAuth 客户端流程，但当前 provider code exchange 与真实回调合同尚未实现；不能靠猜测官网行为替代验证，因此本切片沿用旧官方登录页现存的 localStorage session 捕获合同，并把外部 OAuth exchange 明确留作缺口。
- **将 `desktop_action` 或通用桌面权限授予远端登录窗** — 可复用已存在的 action dispatcher，但官网页面会得到读取本机配置和执行桌面操作的权限；登录窗只获得一条 flow-bound completion command。
- **保留旧 Electron/Python holder 代行登录** — 可继续使用已存在控制器，但保留旧 runtime、跨进程秘密 owner 和迁移阻塞；新 Tauri 路径不调用旧 holder。

## Consequences

Windows、Mac 与 Linux 桌面均有显式用户触发、隔离 capability、一次性 flow 和平台安全存储写入入口，JWT 不进入主 renderer。登录实现依赖官网当前 localStorage schema 和安全 origin，页面变化时必须失败关闭并更新契约。Linux Secret Service 可锁定，资料写入仍依赖 application write gate 和每次 completion 的文件/链接复核。真实官网账号、Relay、签名、公证及升级行为仍需单独验收。

## Verification

- `cargo test --locked --offline -p bridge-storage`：82 项通过，覆盖对象身份受限的 DPAPI clear；`cargo test --locked --offline -p bridge-desktop`：102 项通过，含 Rust `zcodeOfficialForget` action。
- `cargo clippy --locked --offline -p bridge-zcode -p bridge-storage -p bridge-desktop --all-targets -- -D warnings`、`cargo fmt --all -- --check` 与 Windows x64 `cargo check --locked --offline -p bridge-desktop --target x86_64-pc-windows-msvc` 均通过。
- `node --test tests/desktop.test.cjs tests/rust-tauri-original-ui.test.cjs tests/rust-tauri-zcode-original-ui-bridge.test.cjs`：123 项通过；新增旧 ZCode 面板 typed action 兼容、无秘密状态投影、manual receipt/legacy migration fail closed 和 Gateway-free Connect 分支合同。
- 旧路径权限在 WebView2 明确返回来源拒绝，WebKitGTK 未收到完成回执。修正来源匹配后，两端与 ARM64 Mac 均成功加载官方 HTTPS 页面，以真实 WebView 执行捕获。先验证 `desktop_action` 在分派前被拒绝，再模拟回跳参数、旧拆分键和版本 0。只有返回完整设备页并写入版本 1 才能保存正确的合成登录。随后读取并忘记登录，三端均返回 `completion-and-forget-verified`。
- 原生夹具使用独立资料和合成账号。真实账号授权、跨设备 Relay 互通单独验收。[夹具入口](../../../../tests/README.md)
