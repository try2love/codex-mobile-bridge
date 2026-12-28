# Agent Note: Rust 会话发现诊断

Status: implemented

## Problem

Rust Gateway 缺少旧 Python 客户端提供的 `/api/sessions/diagnostics`。设置页会逐台展示本机和已登记 SSH 主机的会话来源统计、schema 能力与可选 thread 可读性；只返回本机数据会静默遗漏 SSH 状态。现有 Rust 会话列表投影不能准确区分未知来源、子代理和部分旧 schema，也不能替代 rollout 路径安全检查。

## Decision

Rust Gateway 通过严格只读、类型化的 `/api/sessions/diagnostics` 兼容现有 JSON envelope 与前端。Rust Domain 定义脱敏计数、schema、target 和失败类别；Codex Store 使用独立只读 SQL 与 `PRAGMA table_info` 统计元数据，目标 rollout 必须 canonicalize 到 Codex home 下允许目录，最多读取一个字节。Gateway 同时汇总本机与全部已登记 SSH 主机；单主机失败只标记该主机不可用，标签使用 `local` 与 `remote-N`，不输出 alias、HostId、路径或正文。SSH helper 通过新增 typed query 返回诊断；不复用分页列表或 Observe。远端 helper 协议升为 v4，拒绝 v1/v2/v3，不提供 Python 回退。

请求只允许认证 GET 与可选 UUID `thread`。响应保留 `schemaVersion/generatedAt/remoteHostCount/hosts`、原来源计数、schema 字段和目标可读性原因。SSH/Store 失败只输出固定脱敏类别；主机登记无法读取时整个请求失败，不能静默返回不完整的本机结果。

相关决策审计：

- [Direct Codex 旧连接退役](../simplification/2026-12-17-codex-direct-connection-retire-legacy-fallback.md)：沿用单一路径和 fail-closed 原则，本篇不改变已有运行时 owner/连接选择。
- [SSH 只读 Gateway 路由](2026-12-17-rust-ssh-readonly-gateway.md)：本篇扩展既有 HostId-only helper 通路与脱敏边界，不改变远端写入关闭和首次部署需显式处理的决定。
- [Codex rollout 历史续页](2026-12-17-rust-codex-rollout-history-pages.md)：v4 新摘要继续隔离游标密钥，helper 升级使旧版本分页 cursor 失效。
- [总体 Rust + Tauri 提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：Python 只作历史行为对照，新 Rust Gateway 不通过旧运行时补齐诊断。

## Alternatives considered

复用现有 Rust `List`/`Observe` 可以减少新协议，但它们不保留未知来源与子代理分类、不报告缺列能力，也没有目标 rollout 文件的安全可读性检查，无法复现诊断语义。

仅迁移本机实现能先提供部分结果，但设置页会把没有检查远端误显示为没有远端问题，因此不采用。

继续在 Rust UI 下回退调用 Python 能短期保留完整结果，但会违反新客户端不得借助旧 Python 网关代行业务的迁移边界，因此不采用。

## Testing

- `bridge-codex` 临时 SQLite 测试覆盖来源计数、schema 缺列、子代理、归档和 rollout 路径边界；只读取一个字节，并确认序列化不含路径或正文。
- `bridge-transport` 测试覆盖 v4 typed diagnostics、store 错误脱敏、目标约束和 v1/v2/v3 旧帧拒绝；`bridge-gateway` 测试覆盖登录、严格 query、匿名主机标签、局部失败、并发上限及 Host registry 故障。
- WSL ext4 `cargo test --locked --workspace` 通过（193 项通过、1 项忽略）；目标目录单测 7 项、transport 14 项、Gateway 60 项通过，workspace Clippy 与 Rust 格式检查通过。
- 这些证据是 fixture/构建验证，不等于真实 SSH v4 helper 部署或 Windows 已安装 Tauri 验收；本次未访问真实 Codex home、会话或 SSH 主机。

## Consequences

诊断保留既有本机+远端语义并可隔离单台主机故障，但每个 SSH 主机需要具备匹配的 v4 helper。v4 不兼容旧 v3 helper；Windows 包中的新摘要不会自动部署到 SSH 主机，缺少新版 helper 时该主机显示不可用。helper 版本变化会创建独立 history cursor 缓存命名空间，旧分页 cursor 不再可验证。独立诊断 SQL 容忍 Codex 旧 schema 缺列，不把支持中的兼容变体误报为查询故障。
