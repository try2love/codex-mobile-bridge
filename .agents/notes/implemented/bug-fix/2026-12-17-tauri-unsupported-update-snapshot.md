# Agent Note: Tauri unsupported update snapshot completeness

Status: implemented

## Problem

Windows Rust/Tauri 早期 Gateway 预览首次启动时，桌面 snapshot 将 `update` 仅返回为 `{"supported":false}`。复用的桌面 renderer 仍会读取 `update.current` 并调用 `includes()` 推断稳定/预览渠道，导致当时的网关启动失败反馈旁额外出现 JavaScript 异常；该 Gateway 启动流程不是当前桌面行为。

## Decision

Rust/Tauri 始终返回 renderer 消费的完整状态，包含编译期当前版本、渠道、状态和不可安装标志。此前的静态 `unsupported` 快照适用于未接入更新的宿主。支持的平台按[桌面签名下载](../architecture/2026-12-25-rust-tauri-signed-downloads.md)提供手动检查和下载状态。

## Existing decisions reviewed

- [Rust 桌面与 CLI 宿主](../architecture/2026-12-16-rust-single-process-hosts.md)：继续记录历史宿主与 renderer snapshot 契约；当前 Tauri 生命周期见[本机命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)，snapshot 补字段不启动 Gateway。
- [Rust Windows 预览替换](../process/2026-12-16-windows-rust-preview-installation.md)：继续使用独立资料目录和可回滚预览包，不借更新状态契约声称自动升级已支持。

## Alternatives considered

只在 renderer 对缺少的 `current` 做空值保护也能消除异常，但会把 Tauri 宿主协议缺字段的责任转嫁给共享 UI，并让预览状态无法明确展示为不支持，因此不采用。

## Testing

`bridge-desktop` 单测验证 `update.current`、产品版本对应的渠道、支持平台的 `idle` 状态和 `canInstall:false`。手动下载和缓存测试另行覆盖签名及授权。

## Consequences

Tauri snapshot 现在兼容共享 renderer 的更新面板读取；预览仍不能应用内更新，用户必须通过经校验的预览包手动替换。若共享 UI 未来读取更多更新字段，宿主需扩展快照契约；不伪装支持更新，也不触碰用户凭据或 Codex 会话。
