# Agent Note: Windows 同进程预览与 Magpie 只读现场复核

Status: implemented

本篇记录 2026-12-19 Windows 同进程 Gateway 预览的历史现场核验。PID、HTTP listener 和关窗结果仅适用于当时安装包；当前 Tauri 桌面不承载 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Windows 安装目录刚替换为 Tauri 同进程 Gateway 版本，需要确认用户实际启动的不是旧 sidecar，并在不读取凭据、不改变 Codex 会话的前提下复核 Magpie/CC Switch 现场状态。之前的 CC Switch/Magpie 记录对应旧 sidecar 事务，不能直接作为当前包的进程证据。

## Decision

使用工作树构建的 `dist/rust-windows/bridge-desktop-windows-x64.zip`（SHA-256 `f152657fac559a75d52c53b71e462bd6946f1dc19be8aee184cf79bbe2167e4b`）通过现有事务安装器替换唯一安装目录。替换前只按绝对路径核验并结束旧 Bridge PID `36332`，没有停止 Codex、Magpie、CC Switch、SSH/WSL 目标或真实会话。安装事务为 `.local/windows-preview/20261219-190500-677/record.json`。

安装后可见窗口标题为 `Bridge Rust`，安装目录没有 `bridge-gatewayd.exe`。通过概览页显式启动 Gateway 后，`127.0.0.1:8787` listener 的 PID 与 Tauri PID `51008` 相同；点击主窗口关闭后，Tauri 进程和 listener 均消失，重新启动桌面后保持 Gateway 停止供用户观察。

现场只读探针看到 3 个 Magpie 进程，`GET http://127.0.0.1:3425/v1/models` 返回 HTTP 200 和 13 个模型；未观察到 CC Switch 进程。没有调用 Rust Gateway 登录后的 `config/read` 或 `model/list`，没有读取 CC Switch 数据库、登录存根或任何凭据。

## Existing decisions reviewed

- [桌面 Tauri 同进程 Gateway](../architecture/2026-12-19-rust-desktop-embedded-gateway.md)：该决策约束本篇所测的历史预览；当前桌面宿主由[本机命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)约束，不托管 HTTP Gateway。
- [Windows Rust 预览安装](2026-12-16-windows-rust-preview-installation.md)：安装摘要、回滚和不触碰外部 Codex 进程的约束继续有效。
- [Windows Rust 与 CC Switch/Magpie 现场只读审计](2026-12-19-windows-rust-cc-switch-magpie-live-audit.md)：旧 sidecar 的现场记录仍保留；本篇只补当前 embedded 包的进程生命周期与 provider HTTP 探针，不覆盖旧结果。

## Alternatives considered

只验证 ZIP 摘要而不启动已安装程序，不能证明用户当前入口已经切换到 embedded Gateway；因此执行了受限的原位替换和可见启动。直接登录 Gateway、读取 CC Switch 凭据或发送 Codex RPC 能得到更强的 provider 结论，但会触碰敏感资料或真实会话，且未获本次额外授权，因此不采用。

## Consequences

当时 Windows 安装入口已切换到同进程 Rust/Tauri 预览，且实测启动、listener PID 归属和主窗口关闭清理；这些均为历史结果，不代表当前桌面运行 Gateway。Magpie 的本机模型 HTTP 端点可达，但这只证明 provider 进程存活，不证明 Rust Gateway 已通过认证、Codex owner、CC Switch profile 或 `config/read`/`model/list` 端到端链路。当前 Tauri 不提供 Gateway 兼容路径；Linux CLI 服务与 Python 客户端运行链仍需分别验收、迁移。

## Testing

- Windows ZIP checksum、事务安装和包内无 `bridge-gatewayd.exe` 检查通过。
- 可见 Tauri UI 启动 embedded Gateway；listener PID 与 Tauri PID 一致。
- 主窗口关闭后 Tauri 进程退出、8787 listener 释放；重新启动后 Gateway 保持停止。
- 本机 Magpie `/v1/models` 只读探针通过（HTTP 200、13 个模型）；未运行 Codex RPC、配置写入、凭据读取或真实会话操作。
