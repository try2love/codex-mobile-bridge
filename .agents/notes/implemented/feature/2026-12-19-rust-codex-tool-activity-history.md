# Agent Note: Rust Codex 历史工具活动安全投影

Status: implemented

## Problem

Rust 历史读取此前只投影用户、助手和 reasoning 摘要。Codex rollout 中的命令执行、文件变更和工具调用因此被丢弃，分页与完整历史无法保持与现有网页 activity wire shape 一致；直接把原生 response item 转发又会暴露命令元数据、原始 diff、工具参数或凭据。

## Decision

`bridge-codex` 在读取 JSONL rollout 时只识别已列入白名单的 `commandExecution`、`fileChange`/`FileChange`、`mcpToolCall` 和 `dynamicToolCall`。命令活动仅保留受界限的 command、aggregated output、exit code、有限状态和 command action 类型；文件活动仅保留路径、added/removed 统计及有限的文件活动类型；工具调用仅保留 server/tool 名称和有限状态。普通历史不包含原始 diff、metadata、参数、结果正文或未知字段。[已保存文件审阅](../../implemented/feature/2026-12-29-rust-codex-recorded-file-review.md)单独规定显式选中文件后的有界补丁读取，部分取代本篇原先不提供文件正文的范围。

完整 history、`timeline` 分页和 `detail` 共用同一投影规则。命令正文使用有限字符预览，详情读取继续要求签名 cursor 与版本匹配，并以 input/output 偏移返回有限分块；文件和工具活动没有原始正文详情。行数、单行大小、单页字节数、文件数量、路径长度和 action 数量均有固定上限，状态异常的文件变更不展示文件列表。

Gateway timeline 将活动映射为现有 `role: activity`、`kind: commandExecution|fileChange|mcpToolCall|dynamicToolCall`、`activityFiles`、`activityInputLength`、`activityOutputOffset` 和 `commandActions` 字段，不引入另一套网页协议。

本决定承接并扩展[reasoning 历史活动](2026-12-19-rust-codex-reasoning-history-activity.md)与[完整历史摘要](2026-12-19-rust-codex-full-history-reasoning.md)；两篇记录的 reasoning 白名单和长度上限继续有效。Direct Codex 连接仍只走新版 `app-server-control.sock`，本切片不恢复任何旧 Python 连接或写入路径。

## Alternatives considered

把 response item 原样序列化到 `HistoryRow` 可以最快覆盖所有未来工具类型，但会把原生 metadata、命令参数、文件 diff 和未知协议字段变成公开 HTTP 契约，也无法证明敏感字段已经脱敏，因此不采用。

只投影命令和文件的纯文本摘要可以减少 domain 类型，但会丢失网页已有的 `activityFiles`、退出码、命令 action 和工具名称，导致分页与现有 activity renderer 不兼容，因此采用显式 typed activity DTO。

继续只显示 reasoning 并等待实时事件流可以降低本轮改动，但历史回看仍缺少已落盘的工具证据，且实时事件尚未支持断线 replay；先完成有界 JSONL 投影，不改变实时写入边界。

## Consequences

Windows Rust 预览的本机历史和分页现在可安全显示命令、文件和工具活动，完整历史与分页不会因为投影路径不同而泄露更多字段；现有网页无需新增兼容层。代价是未知或没有白名单字段的原生活动被隐藏，超出固定上限的正文只能通过后续有限详情继续读取。文件补丁按独立审阅契约读取，不能由活动路径取得工作区访问权。该切片仍是只读历史能力，不提供实时 timeline delta、event replay、审批写入或远端 Direct Codex 写接线。

验证包括 `bridge-codex` rollout fixture 的命令/文件边界、详情版本核验、数量和长度上限，`bridge-gateway` wire projection 测试，以及工作区 Clippy、边界检查和笔记校验。测试只使用合成 JSONL/SQLite，不连接真实 Codex daemon 或发送用户消息；真实 Windows 活动渲染仍需安装包回归。
