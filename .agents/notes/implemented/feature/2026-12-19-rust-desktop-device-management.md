# Agent Note: Rust 桌面登录设备与 IP 规则管理

Status: implemented

本篇记录的是早期 Windows Tauri 同进程 Gateway 预览中的设备管理实现。当前 Tauri 桌面仅作本机命令宿主，设备服务操作未由桌面承载；以下实现、UI 与安装测试结果保留为历史证据，不代表当前桌面或 Linux CLI 已提供同等能力。

## Problem

Rust Gateway 已经把登录会话和 IP 访问规则收敛到 `Auth::manage`，支持列表、保存规则、重命名、撤销、封禁、解封和自动封禁清理；Tauri 桌面控制台也已经通过实例绑定的 action 转发 `AuthDevicesCommand`。但桌面 snapshot 固定返回 `devicesAvailable=false`，共享页面因此禁用整个设备/IP 管理区域，已有 Rust 后端无法被 Windows 用户使用。首个设备管理切片仍拒绝尚未迁移的传输用量；后续补齐见[Rust 设备传输用量](2026-12-19-rust-device-transfer-usage.md)。

## Decision

在该历史预览实现中，配置完成的 Rust profile 会在桌面 snapshot 中声明 `devicesAvailable=true`；未初始化的控制台返回 `false`，避免在首次设置密码前显示不可操作的管理区域。主窗口 `devices` action 携带最近一次 Gateway `instanceId`，并在同进程核验 Gateway 后调用 `auth_devices`。共享页面由该能力声明启用设备列表、重命名/撤销/封禁/解封、IP 规则编辑及每个活动登录的用量查询；用量后端与 HTTP 响应计量由[Rust 设备传输用量](2026-12-19-rust-device-transfer-usage.md)实现，不调用 Python 或其他旧进程。当前 Tauri 不运行 Gateway，故这些桌面 action 不再可用。

设备管理 DTO 使用 Rust `Auth::snapshot` 的安全投影：会话只返回 SHA-256 会话标识、IP、名称、来源、绑定标记、创建/最近访问/过期时间和空的 `clientInfo`；不返回 bearer token、CSRF、密码盐/哈希、配对凭据或认证密钥。`IpAccessPolicy::normalize` 在保存前限制每个地址列表最多 256 项、去重并规范化 IPv4-mapped IPv6；黑名单优先，保存规则会撤销不再允许的现有会话。早期 Tauri 主窗口通过同进程 Gateway action 与 instance 核验；当前桌面不承载该 action，也不提供 HTTP/LAN 管理入口。

## Existing decisions reviewed

- [Rust 预览门禁未实现的设备管理](../bug-fix/2026-12-19-rust-preview-gate-unavailable-device-management.md)定义了 `devicesAvailable=false` 时共享页面的 fail-closed 行为；本决定只在已实现 Rust 后端可用时撤销该门禁，保留 usage 缺口。
- [Windows Rust 预览说明](../../../../docs/windows-rust.md)继续记录隔离 profile、认证状态持久化和不导入旧 Python 资料的边界；设备管理不改变迁移边界。
- [Rust 认证状态自动封禁数组迁移](../bug-fix/2026-12-19-rust-auth-state-array-migration.md)继续要求损坏的认证状态拒绝启动，不把设备管理失败降级为空列表。

## Alternatives considered

继续返回 `devicesAvailable=false` 可以避免页面调用 IPC，但会让已完成的 Rust `Auth::manage` 永远不可见，也延长 Python 运行时依赖，因此不采用。

在当时桌面 snapshot 中返回空设备列表或把 `usage` 映射为零值会让用户误以为认证状态和传输统计已读取，且可能掩盖 Gateway 未运行或认证状态损坏；因此不采用伪造数据。

把设备管理重新暴露为 LAN/HTTP API 会扩大撤销、封禁和代理规则的攻击面，绕过桌面管理权限；当时由主窗口 Tauri action 直接调用内嵌 Gateway，保持设备写入不向远程网页开放。当前桌面 command host 不链接 Gateway，Linux CLI 设备管理是否迁入仍需单独实现与验收。

## Consequences

早期 Windows Rust/Tauri 预览的用户在完成 profile 配置后可查看和管理登录设备、IP 访问规则及 Rust 传输用量；规则生效时会按现有认证策略撤销不允许的会话。首次启动未配置 profile 时显示能力门禁，网关停止时列表操作会返回“请先刷新网关状态”。该预览已原位安装本篇最初设备管理切片，安装后只读刷新展示空设备列表且无管理通道错误；这些是历史证据，不代表当前桌面提供设备服务。真实登录设备撤销、IP 封禁、用量现场累计、旧 Python 资料导入和 CC Switch/Magpie 端到端验收仍未完成，现场范围见[Windows Rust 设备管理预览](../process/2026-12-19-windows-rust-device-management-preview.md)。

## Verification

- `cargo fmt --all -- --check` 通过。
- `cargo test --locked -p bridge-desktop`：包含未配置 profile 的能力门禁、配置后启用设备管理和主窗口 Gateway instance 核验；用量后端测试见[Rust 设备传输用量](2026-12-19-rust-device-transfer-usage.md)。
- `cargo test --locked -p bridge-gateway auth::tests::device_management_returns_safe_rows_and_applies_revocation_and_policy`：确认 DTO 不含 CSRF、重命名、封禁和规则保存行为。
- `cargo clippy --locked -p bridge-desktop --all-targets -- -D warnings` 通过。
- Windows x64 `cargo check --locked --target x86_64-pc-windows-msvc --workspace` 通过；安装事务 7/7 payload 摘要匹配。
- 已安装 UI 的设备刷新与匿名健康状态验证见[Windows Rust 设备管理预览](../process/2026-12-19-windows-rust-device-management-preview.md)；不替代真实登录设备撤销、IP 规则生效或 CC Switch/Magpie app-server 端到端验收。

## Supersession

当前桌面服务边界见[Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)：不链接或运行 Gateway，不提供设备管理 action。本文提到的 Gateway instance 校验、桌面 HTTP/LAN 隔离及历史预览测试仅说明当时实现；不得据此推断这些能力已迁移到 Linux `bridge-cli`。
