# Agent Note: Rust Codex 原生 Skill 发送

Status: implemented

## Problem

Rust Gateway 已能读取本机原生 Skill 目录，并能显式恢复 Windows x64 Codex CLI/IDE 会话及发送纯文本；共享 UI 也会在发送请求中带 Skill ID。Gateway 原先拒绝非空 Skills，若只删除这层拒绝并在 HTTP handler 使用分页目录解析路径，则目录可能陈旧、客户端可能伪造 `name/path`，且目录查询与写入之间可能切换 app-server owner。

## Decision

刷新响应按[当前目录协议](2026-12-17-rust-codex-skill-catalog.md)解析。强制刷新与按原始路径计算标识在同一次发送中完成。目标目录缺失、同一路径重复或启用证据不完整时，停止本次发送。

`POST /api/sessions/{id}/send` 接受最多 8 个 Skill ID；附件、引用和非默认发送模式仍 fail closed。`bridge-app::submit` 在回执预留前拒绝超过上限，并对 ID 排序去重后再做 owner 检查、回执指纹和分发，因此同一提交 UUID 不会因 ID 顺序不同被视为不同内容，而不同 Skill 集合仍会触发内容冲突。

`LiveCodexThread::dispatch_send` 持有既有 per-session operation lock，核对预期 owner、proxy generation、连接状态和 idle thread，再通过同一个已验证 app-server client 对 owner thread cwd 执行 `skills/list {cwds:[cwd],forceReload:true}`。它只接受精确匹配 cwd、明确启用且具有非空 `name/path` 的 Skill，以原始路径 UTF-8 的 SHA-256 ID 解析全部请求项；任何缺失、禁用、跨 cwd 或目录失败都在 `turn/start` 前拒绝。强刷后重新读取 thread 状态，若此间已变为非 idle 就拒绝；随后再次核验相同 runtime owner 和连接代次，再立即发送标准文本项及原生 `{type:"skill",name,path}` 项。客户端只提交 ID，Rust 不信任客户端提供的路径或名称。未知写结果保持未知回执，同一 UUID 不会再次发送。

此写路径保持现有本机 Windows x64 owner-proof 门槛。远端 HostId、Linux/macOS 写入仍不可用；只读分页 Skill catalog 不是写入授权来源。

## Existing decisions reviewed

- [Rust 本机 Codex Skill 目录](2026-12-17-rust-codex-skill-catalog.md)：部分重叠；保留独立只读 `SkillCatalogReader`、UI 搜索/分页和远端拒绝，本篇的发送解析直接在 live owner 上强刷，不复用分页结果。
- [Rust 显式恢复与文本发送](../architecture/2026-12-16-rust-codex-explicit-resume-and-text-send.md)：部分扩展；继续使用显式恢复、owner 核验、idle guard 和 SQLite 未知结果 quarantine，本篇扩展 Operation 指纹与 turn input。
- [Rust Codex 被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)：继续保持 GET/目录读取不恢复会话；发送仍须先显式接管 live session。
- [整体 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：此切片只迁移本机发送中的 Skill 契约，不代表 Python 运行链、附件、远端写入或跨平台 owner proof 已退役。

已检索活跃 proposed/implemented 笔记中的 Skill 目录、发送、`turn/start` 和 Codex owner 约束；上述三篇为部分重叠决定，无同题提案需要拒绝或归档。

## Alternatives considered

在 Gateway handler 先通过 `SkillCatalogReader` 解析 ID，再把路径交给 live dispatch，容易产生 owner 切换竞态，也会让分页或陈旧目录承担写入授权；因此在持锁的 live adapter 中，使用同一个 client 强刷并紧接发送。让浏览器传入 `name/path` 可以少一次目录读取，但允许任意路径伪造，也绕过服务端 cwd/owner 约束；因此请求仅接受路径 hash ID。复用已缓存目录更快，但无法证明发送时该 Skill 仍启用且归属当前 cwd；因此写前强制刷新，失败时拒绝而不回退缓存。

## Testing

Rust 合成测试覆盖 Skill 强刷参数、精确 cwd、disabled/缺名缺路径/foreign cwd 过滤、按 ID 排序去重、不可用 ID 与超过 8 项 fail closed、原生 turn input 仅包含文本和 Skill 必需字段、submit 在 receipt 前 canonicalize ID，以及不同 Skill 内容导致的回执冲突。Gateway 测试验证有限 ID 输入可通过字段校验、超量与未迁移附件仍拒绝。2026-12-17 WSL ext4 定向回归通过：`bridge-app` 5 项、`bridge-codex` 74 项通过/1 忽略、`bridge-gateway` 54 项及生命周期 2 项通过、`bridge-storage` 14 项通过。测试均使用 fake app-server、合成 owner 和 SQLite；未连接真实 Codex socket、未发送真实会话消息，未完成 Windows Tauri UI 端到端或 Linux/macOS 写入验收。

## Consequences

现有 Web composer 的 Skill ID 请求可经 Rust Gateway 进入 Codex 原生 `turn/start`，目录刷新与写入绑定同一 live owner；强刷新失败不会发送部分消息，未知写入不会重放。回执现在区分相同文本下不同 Skill 集合。成本是每次带 Skill 的发送都增加一次原生目录往返，目录慢或不可用时该消息明确不提交；远端、附件、引用及无 Windows x64 owner proof 的运行时仍不能写入。
