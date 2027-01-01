# Agent Note: Rust 预览跳过不支持的凭据读取

Status: implemented

## Problem

Windows Rust 预览把 `credentialsAvailable` 明确设为 `false`，但共享桌面设置页仍根据 `readCredentials` 方法是否存在发起读取。Rust 桌面 IPC 保留该方法名并返回“不支持”，所以打开登录设备页会出现无效错误提示，尽管预览不应读取旧凭据。

## Decision

共享 `loadSavedSecrets` 仅在后端公开 `readCredentials` 且当前快照未明确禁用凭据能力时读取已保存凭据。Rust 预览继续报告 `credentialsAvailable=false`，不新增明文密码读取、凭据迁移或 vault 能力；用户仍可在登录设置中手动输入新密码并保存。未声明能力的旧宿主保持原有读取行为。

## Alternatives considered

在 Rust 预览实现 `readCredentials` 可以复用通用页面流程，但 Rust preview profile 仅保存不可逆的认证口令摘要，而且不迁移旧 credential vault；实现秘密读取会扩大存储和 IPC 面并与 `credentialsAvailable=false` 矛盾，因此不采用。删除桌面 adapter 暴露的整个 `readCredentials` 方法虽能阻止当前读取，却会让未来具备凭据能力的 Rust 后端失去一致接口，因此在共享消费者按明确能力门禁。

## Consequences

打开没有凭据读取能力的设置页不再产生虚假的“不支持”错误；现有具备凭据 vault 的桌面后端继续使用原读取流程。Rust preview 中已保存的口令不会回显，配置修改仍需要用户明确输入新密码。

## Verification

`tests/desktop.test.cjs` 覆盖 `credentialsAvailable=false` 时零次读取，以及能力明确启用时继续读取并恢复保存字段。该修复不改变 Gateway 认证、密码 hash 或 Tauri IPC 权限。
