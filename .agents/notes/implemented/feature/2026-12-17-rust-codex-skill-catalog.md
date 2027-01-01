# Agent Note: Rust 本机 Codex Skill 目录

Status: implemented

## Problem

共享聊天 Skill 选择器已经请求 `/api/sessions/{id}/catalog?kind=skills`，Rust Gateway 原先拒绝该 kind，迁移期只剩 Python `CliSessions.get_kind` 调用 `skills/list`。直接把原生 JSON 原样透传会让路径标识、cwd 所属和搜索/分页行为继续由上层临时解释；向远端开放该入口则会超过现有只读 helper 协议的能力。

## Decision

目录和[发送前刷新](2026-12-17-rust-codex-skill-send.md)共用当前原生响应解析。一次查询只指定一个 cwd，响应中须有唯一匹配项，包含技能和错误数组。按 Codex 0.180.0 导出的 v2 协议核对名称、路径、描述、作用域与启用状态。只有明确的布尔值 `true` 才能选用。路径是选择标识的来源，同一路径在一次响应内出现多份定义时拒绝该目录，避免展示和发送各自采用不同的一条。

本机 Rust Gateway 通过已认证的 `GET /api/sessions/{id}/catalog?kind=skills` 调用独立 `SkillCatalogReader` trait。`bridge-codex` 从所选 Codex home 索引读取并规范化线程 cwd，连接该 home 已经运行的原生 app-server，只发送 `skills/list`，并关闭本次私有代理；它不启动 daemon、不恢复线程、不发送会话写入。路径 ID 使用原始 `path` UTF-8 字节的 SHA-256，与 Python 目录契约相同。

原生响应只接受与该会话规范化 cwd 完全相等的目录记录，保留原生顺序及错误；disabled、缺少 path 或 name 的 Skill 不进入结果。API 响应保留 `skills`、`selectedSkills`、`errors`、`total`、`offset`、`limit` 和 fresh cache 字段；搜索涵盖 name/displayName/description，limit 限制在 1–500，selected ID 最多八个且不受当前搜索过滤影响，响应 offset 保留夹具/Python 所用的非负请求值，即使其超过 total。搜索大小写归一化使用 Rust Unicode `to_lowercase`，不完整等价于 Python `casefold`，如 `ß` 展开等少数特殊折叠仍有差异；本切片不新增 Unicode case-folding 依赖。当前 UI 已使用该 URL，因此本地 Skill 列表可见；远端 HostId 的 Skill 请求在解析或启动 helper 前返回错误，不回退本机。现有 Rust 本机发送通过强刷同一 live owner 的 `skills/list` 校验 ID 并构造原生 Skill input，具体契约见[原生 Skill 发送](2026-12-17-rust-codex-skill-send.md)；只读分页目录仍不是写入授权来源。

多个 selected ID 通过重复 `id` 查询参数传递，原始查询读取会保留全部值；仅附件上传路由要求恰好一个 `id`。不能把 `id` 提前建模为单值字段，否则重复值会在目录处理前被 Query extractor 拒绝。

## Existing decisions reviewed

- [Rust 原生模型目录只读兼容](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：部分重叠；模型目录仍使用自己的 DTO 与 SSH HostId 路由，Skill 读取只扩展本机只读目录。
- [Rust SSH 只读 Gateway 路由](../architecture/2026-12-17-rust-ssh-readonly-gateway.md)：远端 capabilities 仍不增加 Skill，远端失败与不支持能力不回退到本机。
- [Rust Codex 被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)：沿用只连接已运行 app-server 的边界，不因打开目录唤醒 daemon 或激活会话。
- [整体 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：此切片继续以旧 Python 行为作契约对照，不代表 Python 客户端运行链已经退役。

已检索活跃 proposed/implemented 笔记中的 `skills/list`、Skill 目录与 Rust catalog 约束；未发现需要拒绝或归档的同题提案。

## Alternatives considered

只排除显式禁用的条目会把缺失字段和字符串当作授权。仅在选择器过滤也挡不住已保存的选择在发送前失效。两次读取分别检查同一协议，发送仍须查询当前执行者。

把 Skills 追加到 `ModelCatalogReader` 可以少接一个 trait，但会把两种输出形状、分页语义和迁移状态耦合在一个模型目录接口中，因此使用独立的 `SkillCatalogReader`。直接返回原生 `skills/list` JSON 可以避免归一化代码，却会把目标 cwd 过滤、稳定 ID、选择校验及现有 UI 分页合同重新推给 Web 层，因此在 Codex adapter 中生成类型化 DTO。

## Testing

Windows 用 `catalog::catalog_smoke::isolated_api_catalog` 启动隔离的 Codex 0.180.0 原生进程，写入临时技能，核对查询与强制刷新解析出相同路径。删除技能后再次提交旧选择，刷新必须拒绝。另用缺失启用字段、非布尔值、旧作用域、缺少错误数组、同一路径多份定义和重复目标目录覆盖列表与发送两端。

Gateway 回归验证 Skills 目录可以读取多个重复 `id` 查询值，同时附件上传仍拒绝缺失或重复的上传 ID。该验证为合成 API 请求，不连接真实 Codex socket。

Codex 假请求回归验证精确 cwd、disabled/无效条目过滤、SHA-256 ID、错误聚合、搜索、分页以及已选项不受搜索过滤；Gateway 测试验证登录后的查询参数透传及远端 HostId 请求在不打开 helper 的情况下拒绝。上述为合成请求，不连接真实 Codex socket。发送时校验和 turn input 已由[原生 Skill 发送](2026-12-17-rust-codex-skill-send.md)单独迁移；真实 Windows Tauri Skill picker 到原生发送的端到端行为仍待验收。

## Consequences

共享 UI 可从 Rust Gateway 读取本机 Codex Skill 列表，旧 Python 目录读取不再是这条 GET 路径的唯一实现。单独的 DTO 和 reader trait 保持 Skills 与模型路由解耦，分页及选中 ID 维持现有 API 形状。远端 Skill 目录与写入仍不开放；分页目录也不替代发送前的同 owner 强刷校验。
