# Agent Note: Windows Rust 设备门禁预览原位更新

Status: implemented

本篇记录 2026-12-19 早期 Windows Gateway 预览的设备门禁和匿名 HTTP 现场结果；包、进程、listener、页面与 smoke 均属历史。当前 Tauri 桌面不运行 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Rust 桌面未实现设备管理 IPC，而共享页面仍在“登录与设备”页和概览后台请求设备列表。设备管理门禁已加入源码；用户需要在现有 Windows 安装上直接观察修复效果，单独构建包无法验证原安装路径中的实际页面和 Gateway。

## Decision

用 Windows x64 Release 构建包通过可回滚事务原位替换当前 Rust/Tauri 预览。事务安装前只退出已按绝对映像路径核验的 Bridge 桌面进程；不停止 Codex App/CLI、旧 Python Desktop adapter 或真实会话。安装完成后从已有应用入口启动新预览，并分别核对安装文件摘要、可见页面、Gateway 状态及 HTTP 静态资源。

本次 Windows 包 ZIP SHA-256 为 `3f9f14dff81f067e7f0c4bcc0488677d1feee80f4be6faadd5694469cec03659`，版本 `0.1.0`。安装事务 `.local/windows-preview/20261219-034400-584/record.json` 状态为 `installed`，记录 7 个 payload 的摘要与完整旧安装备份。桌面 EXE 摘要为 `822a5ad47425ea17dd780e0ea57184f2c4409a162e213bfa6beffa1a70147361`；Gateway EXE 摘要为 `90ee339d6b8afaa6309db19eb0ee3cdeaa8e09d294cb352940504677e6e94073`。

## Existing decisions reviewed

- [Windows Rust 预览事务恢复](2026-12-18-windows-preview-transaction-recovery.md)继续要求安装与恢复使用事务记录、文件清单和私有回滚目录；本次生成新事务，不覆盖以前备份。
- [Rust 预览设备管理能力门禁](../bug-fix/2026-12-19-rust-preview-gate-unavailable-device-management.md)定义登录页和概览对 `devicesAvailable=false` 的行为；本次仅将已测试的工作树能力交付到用户安装目录。
- [Windows Rust 附件预览原位更新](2026-12-19-windows-rust-local-attachments-preview.md)记录前一事务及相同的进程隔离边界；本次不改动其历史证据。

## Alternatives considered

仅构建新包不会更新用户正在运行的安装。创建第二安装目录会切换资料和启动入口，也无法证明原位替换结果；因此使用已有事务安装器并保留当前旧安装备份。

## Consequences

用户安装目录运行设备门禁更新后的 Windows Rust/Tauri 预览，旧安装可由事务回滚。设备列表和 IP 规则明确显示暂不支持，登录配置仍可访问。Gateway 运行在安装目录，HTTP 健康与静态资源已验证。此过程不迁移旧资料；CC Switch/Magpie provider 端到端仍未验收。

## Verification

安装前确认目标 Bridge PID `36060` 的绝对映像路径为 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge\Codex Mobile Bridge.exe`，没有同目录 Gateway worker，且端口 `8787` 空闲；只退出该 Bridge 进程。安装后事务 7/7 payload 摘要匹配。新桌面 PID `51184` 与 Gateway PID `39612` 均从原安装目录运行；可见窗口标题为 `Bridge Rust`，状态为“网关运行中”。可见“登录与设备”页显示门禁提示、禁用设备/IP 控件并保留登录方式与账号/密码控件。匿名 `GET /api/auth`、`GET /app.js` 和 `GET /attachments.js` 均返回 HTTP 200，认证状态为 `anonymous`，未发 `config/read` / `model/list`。完整 Node 桌面回归 2,425 项通过、9 项跳过；`bridge-desktop` Linux ext4 测试 8 项通过；Windows x64 MSVC workspace check 通过；`desktop-overview.spec.cjs` 48 项在 Chromium/WebKit 宽窄项目通过；504 篇笔记验证与 `git diff --check` 通过。没有访问真实 Codex socket、会话、CC Switch profile 或 Magpie app-server。
