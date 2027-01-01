# Agent Note: Rust 认证状态自动封禁数组迁移

Status: implemented

## Problem

Windows Rust 预览在启动独立 Gateway 时退出码为 1。安装资料目录中的版本 1 认证状态把 `book.autoBlocks` 落成数组，而当前 `Auth` 结构已经把自动封禁按 IP 映射保存；严格反序列化因此在启动阶段报 `invalid type: sequence, expected a map`。该资料目录是 Rust 预览自己的隔离状态，不是旧 Python 账户或 Direct Codex 连接资料，但启动失败会阻断桌面控制台接管。

## Decision

`Auth::open` 继续拒绝未知版本、未知字段、错误 IP 和重复地址，同时允许版本 1 的 `autoBlocks` 使用之前的数组形状。数组元素必须是带 `ip`、`blockedAt` 和 `attempts` 的完整记录，解析后立即转换为按 IP 的映射；重复地址和非法记录保持失败关闭。检测到数组形状时，认证状态通过现有 `AuthStateStore` 原子事务立即规范化写回对象形状，后续启动不再依赖兼容解析。映射中的每个封禁还保存唯一事件 UUID；已有 Rust 记录缺少编号时，同一打开事务补齐并持久化，重复非空编号拒绝启动。该编号供[网关安全通知](../architecture/2026-12-24-rust-gateway-live-notification-runtime.md)绑定当前已提交封禁，不能借此导入旧 Python 认证资料或恢复旧 Direct Codex 连接。

## Alternatives considered

删除本机 `auth-state.sqlite3` 可以让隔离预览重新启动，但会丢失 Rust 自己的会话、配对和自动封禁状态，也会掩盖落盘格式回归，因此不采用。

把 `autoBlocks` 永久保留为数组可以避免迁移代码，但按 IP 查询、撤销和封禁写入都需要线性扫描，破坏当前有界映射不变量，也让重复地址更容易进入状态，因此不采用。

把所有解析错误降级为空账本能够最大化启动成功率，却会静默丢失安全封禁和设备状态，违背认证状态损坏时拒绝启动的边界，因此不采用。

## Consequences

现有 Rust 预览资料可以在不清空状态的情况下启动，旧数组只在一次打开时被严格转换并持久化为对象；重复、非法或超限状态仍然阻止 Gateway 启动。代价是认证状态读取增加一次 JSON 形状判断和迁移写入，且版本 1 的兼容窗口只覆盖已知的 Rust 自动封禁数组，不扩大到旧 Python 数据或其他未定义格式。

## Verification

- `cargo fmt --all -- --check` 通过。
- `cargo test --locked -p bridge-gateway auth::tests::legacy_auto_blocks -- --nocapture`：2 项通过。
- `cargo test --locked -p bridge-gateway`：89 项通过。
- 真实 Windows 安装资料中的 `autoBlocks: []` 已用同一迁移路径覆盖，待新包安装后复核 Gateway 启动和规范化结果。
