# Agent Note: Windows Rust 设备管理预览原位更新

Status: implemented

本篇记录 2026-12-19 早期 Windows 同进程 Gateway 预览中的设备页验收；安装、PID、HTTP 与页面事实均为历史。当前 Tauri 桌面不承载 Gateway 或设备服务，Linux `bridge-cli` 是否提供同等管理能力仍需单独验收，见[当前宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Rust 桌面设备管理和 IP 规则能力已落地，但上一个已安装预览仍使用 `devicesAvailable=false` 的门禁版本。工作树测试不能证明同一路径安装的 Tauri 控制台、Gateway IPC 和实际页面已接入新切片。

## Decision

Windows x64 预览通过事务安装器原位更新，验证包清单和 payload 摘要后才替换安装目录。安装包来自当前 `refactor/rust-tauri` 工作树；不导入旧 Python 认证、账号、绑定或设备数据。启动后通过 Rust Gateway 的匿名健康接口和桌面“登录与设备”页面验证设备/IP 只读列表；不创建密码、登录设备、Codex owner、模型 RPC 或真实会话操作。

本次 ZIP SHA-256 为 `71b091cb38300dd703daf0fb03f37c1d9f5423fb8d1ea22fcb7b524a2b3bc857`，版本 `0.1.0`，Windows x64 manifest 包含 7 个 payload。事务 `.local/windows-preview/20261219-085247-322/record.json` 状态为 `installed`；桌面 EXE SHA-256 为 `95d125472a17da43de1a6f4c47e2107f09ed99d18a9e3c34ccaa97c18707673e`，Gateway EXE SHA-256 为 `ab6c92ad4d9e23a0f3a850cca947e6a95922df7648c42082eb27eacf4d254801`。安装器保留替换前安装备份与文件摘要。

替换前先从 Bridge 控制台停止 Gateway，并核验没有对应 Gateway worker。窗口关闭后发现两个 Bridge 桌面控制器仍留在精确安装目录；在核验 PID、映像路径和创建时间且用户已授权退出 Bridge 后，仅停止这两个 Bridge PID。没有停止 Codex、Magpie、真实会话或其他目录中的进程。安装后桌面 PID `50384` 与 Gateway PID `22720` 均从原安装目录启动。

## Existing decisions reviewed

- [Rust 桌面设备与 IP 规则管理](../feature/2026-12-19-rust-desktop-device-management.md)定义已配置 Gateway 的 `devicesAvailable` 能力、实例绑定 IPC 和 usage 缺口；本记录只覆盖 Windows 包交付及现场页面。
- [Windows Rust 设备门禁旧版预览](2026-12-19-windows-rust-device-gate-preview.md)记录此前门禁版本，不代表本次的安装状态。
- [Rust 预览门禁未实现的设备管理](../bug-fix/2026-12-19-rust-preview-gate-unavailable-device-management.md)中的旧不可用状态已由设备管理切片取代；设备写入仍留在本机管理 IPC，不开放 LAN/HTTP。
- [CC Switch/Magpie 现场只读审计](2026-12-19-windows-rust-cc-switch-magpie-live-audit.md)记录匿名预览和模型服务探测边界；本次未跨越 owner/登录门禁。

## Alternatives considered

只留构建包或另装到不同目录可以避免停止当前预览，但无法验证用户正在使用的原安装路径及其事务备份，所以采用受摘要核验的原位替换。停止所有同名进程会误伤其他位置的 Bridge 实例；本次先核验安装路径、Gateway 已正常停止和具体 PID/创建时间，再仅结束该安装目录的两个 Bridge 控制器。

为了证明账户和模型兼容而在此流程中设置登录密码、读取凭据或调用真实 Codex `config/read` / `model/list`，会改变认证状态或越过尚未通过的 owner 核验，因此不采用；当前 CC Switch/Magpie 的 Gateway 端到端验证仍是后续独立验收项。

## Consequences

用户现可在原 Windows 安装路径打开包含 Rust 设备/IP 管理切片的预览。登录与设备页显示设备列表、自动封禁和 IP 规则；本次刷新返回空的有效登录/自动封禁列表且没有 IPC 错误，概览显示 0 台设备。设备传输用量仍不支持；没有登录会话时的空列表不证明真实登录设备撤销或封禁已现场生效。

安装后的 Gateway 返回 HTTP 200，但状态为 `anonymous`。没有创建密码、读取旧资料、发送 Codex RPC、访问真实会话或调用 CC Switch/Magpie app-server；其 provider 兼容仍只有合成 fixture 与此前独立 Magpie helper smoke 证据，Windows Gateway 端到端尚未验收。回滚资料保留在事务目录。

## Verification

- `cargo check --locked --target x86_64-pc-windows-msvc --workspace` 通过。
- `powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/package-rust-windows.ps1` 构建成功；ZIP 摘要和 Windows x64 manifest 校验通过。
- `scripts/test-rust-windows-preview-install.ps1` 的隔离安装、崩溃恢复、幂等和回滚测试通过。
- 安装记录 7/7 payload 的文件大小和 SHA-256 均匹配；安装 EXE、Gateway EXE 哈希匹配 manifest。
- 可见 Rust 控制台显示 Gateway 运行中；`GET /api/auth` 返回 HTTP 200、`anonymous`、未认证、SSE；`GET /app.js` 返回 HTTP 200。
- 可见“登录与设备”页成功显示设备和 IP 管理区域；只读刷新返回“暂无有效登录记录 / 暂无自动封禁的 IP”，未更改规则或认证资料。
