# Agent Note: Rust/Tauri ZCode 官方链接身份校验

Status: implemented

> 本篇记录 parser-only 的第一阶段。`zcodeOfficialParseLink` 现已接入受信本机 MID 绑定，详见[本机 MID 受信读取](2026-12-21-rust-tauri-zcode-local-mid-reader.md)；下文关于 `localMidVerified: false` 的描述仅保留为该阶段的历史边界。

## Problem

Tauri 还没有官方远控 provider，而旧 Electron link parser 的契约已经限制官方 HTTPS origin/path、允许的查询键、重复键、fragment 和 SID/MID 长度。若新客户端只在 JavaScript UI 解析，renderer 仍可能提交额外身份或查询字段；若把结果误当成本机核验，也会让后续连接绕过目标 MID owner 检查。

## Decision

独立 `bridge-zcode` crate 提供 `parse_link`、`RemoteLink` 和 `LinkError`。解析器用 `url::Url` 规范化 URL，并拒绝非 HTTPS、非 `zcode.z.ai` origin、非 `/remote/v4` 路径、非默认端口、userinfo、fragment、未知或重复 query key；`sid`/`mid` 必须非空、无 Unicode 边界空白且不超过 128 个 UTF-8 字节。`RemoteLink::require_local_mid` 独立检查已解析 MID 与调用方从受信本机配置读取的设备 MID 精确相等。

Tauri `zcodeOfficialParseLink` 只接受包含一个 `link` 字段的对象，返回规范 URL、SID、MID 和 `localMidVerified: false`。它不读取本机设备目录、不保存链接、不获取票据、不连接 Relay，也不报告账号、设备或会话已就绪。调用方不能借此字段替代实际本机 MID 的 owner 校验。普通本机 private-pipe、登录、凭据、Relay 与 session 操作仍未迁移，迁移方案见[Rust/Tauri 官方远控提案](../../proposed/architecture/2026-12-21-rust-tauri-zcode-official-remote.md)。

Tauri adapter 只通过既有 `desktop_action` IPC 白名单调用 Rust crate；该路径不启动 Electron/Python，不创建 Bridge IPC 或 listener。旧 Electron/Python 官方远控保留给尚未迁移的消费者，仍按[旧本机控制通道决定](../architecture/2026-11-04-official-local-rpc-platforms.md)运行。

## Alternatives considered

- **只在 renderer 解析链接** — 可即时显示错误，但会把 URL 身份规则放在可被不可信 UI 输入影响的一侧，因此 Rust 仍需独立校验并作为权威解析器。
- **沿用旧 Node parser 或 holder** — 能保留已部署逻辑，但会让 Tauri 新路径继续依赖 Electron/Python consumer，不满足独立 Rust 迁移边界。

## Consequences

新 Tauri Rust workspace 有独立 ZCode link value object 和可测试的身份校验入口，后续 Relay 实现可复用规范化 URL 与 MID 比较，不必把 ZCode 协议塞入 Codex provider。解析 command 故意不宣称本机 MID 已核验，因此当前并没有实现配置持久化、登录或连接；额外 crate 与 workspace 依赖边界表需同步维护。

## Verification

- `cargo test --locked -p bridge-zcode -p bridge-desktop`：77 项通过。
- `cargo clippy --locked -p bridge-zcode -p bridge-desktop --all-targets -- -D warnings`：无诊断；`cargo fmt --all -- --check` 通过。
- `node --test tests/rust-tauri-zcode-link.test.cjs` 覆盖 Tauri adapter action mapping；`npm run test:desktop` 为 2546 项通过、10 项跳过。
- `node scripts/check-rust-boundaries.cjs` 通过 13 个 crate；`npm run verify-notes` 验证 602 篇笔记。
- Windows x64 Tauri 预览包已构建并原位安装，事务 `.local/windows-preview/20261221-123716-332/record.json` 为 installed；ZIP SHA-256 为 `4dd68d423eacfffffcc77839ca581887b6087318ae7041f87d22e23d0b309a14`，EXE SHA-256 为 `1f14046b9ad2fc73d04cc18f14359cc1fd3a5d1449d1d2aa4d26de47dd14167a`。安装版 PID `23684` 的 Tauri 窗口可见且无 TCP listener。该 UI 仍没有调用 ZCode command；此次安装仅验证构建及运行生命周期，不是 ZCode 远控实机验收。
