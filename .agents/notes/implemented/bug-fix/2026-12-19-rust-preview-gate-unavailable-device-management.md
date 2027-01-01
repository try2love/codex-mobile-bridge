# Agent Note: Rust 预览门禁未实现的设备管理

Status: implemented

## Problem

共享桌面页面在打开“登录与设备”时读取设备会话和 IP 规则，概览卡片也会后台读取登录设备。Rust Tauri 控制台未实现 `devices` IPC 操作，旧页面因此调用一个确定返回“不支持”的接口；登录方式、账号和密码设置与设备管理位于同一导航页，不能简单隐藏整页。

## Decision

Rust 桌面 snapshot 明确返回 `devicesAvailable=false`。共享 renderer 在此能力为 `false` 时跳过设备列表、用量与写操作，禁用登录记录/IP 规则控件并显示提示；概览隐藏设备卡片且不发设备请求。没有 `devicesAvailable` 字段的现有桌面宿主继续使用原有设备功能。登录方式、账号和密码控件位于独立设置模块，不受此门禁影响。页面不伪造空数据、不调用 Python，也不把未实现操作转发给其他进程。

## Existing decisions reviewed

- [Rust 预览跳过不支持的凭据读取](2026-12-19-rust-preview-skip-unavailable-credential-read.md)继续要求共享 UI 服从 Rust snapshot 声明的能力；本篇为设备管理增加独立能力字段，不改变凭据读取边界。
- [Windows Rust 预览说明](../../../../docs/windows-rust.md)记录当前隔离资料目录、可用登录设置与尚未迁移的设备/IP 管理能力。

## Alternatives considered

立即实现完整设备管理要求将登录会话枚举/撤销和 IP 访问规则后端迁入 Rust，并为新管理操作定义 Gateway 认证与本机 IPC 权限边界；这超出当前修复范围，功能迁移仍需后续完成。保留可点击控件会持续产生确定性的“不支持”错误。隐藏整个导航页会同时隐藏仍可用的登录方式、账号和密码设置，因此只门禁设备列表与 IP 规则。

## Consequences

Windows Rust 预览不再调用未实现的 `devices` IPC；用户能直接看到设备管理暂不可用，但可以继续配置网关登录。未声明能力的现有桌面宿主保持原行为。设备管理仍是 Rust 与 Python 功能对齐前的待迁移能力，门禁不代表该功能已经迁移。

## Verification

`node --test tests/desktop.test.cjs` 的 114 项通过；`bridge-desktop` Linux ext4 测试 8 项通过；`desktop-overview.spec.cjs` 的新增门禁测试在 Chromium 宽/窄与 WebKit 宽/窄四个项目通过。浏览器测试只证明共享页面能力门禁，不替代已安装 Windows Tauri 的可见界面验收或设备后端迁移验收。
