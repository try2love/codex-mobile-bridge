# Agent Note: Rust Codex 历史思考摘要活动投影

Status: implemented

## Problem

Rust Codex 历史分页只投影 user/assistant message，原生 rollout 中的 `response_item.type=reasoning` 被整体跳过。共享 Web 已经有独立折叠的“思考摘要”活动行，Rust 会话因此缺少可回看的摘要；直接复制原生 reasoning 的 `content` 或 metadata 又可能把模型原始思考、隐藏提示或凭据相关字段带到手机。

## Decision

`bridge-codex` 的有界 `HistoryPage` 和完整 `History` 现在只读取 reasoning 条目的 `summary` 数组中 `type=summary_text` 的字符串，过滤空白并合并为最多 4,000 个字符。原始 `content`、metadata、未知 summary 类型和其他响应条目永远不进入投影；没有当前 turn 或没有安全摘要时继续跳过。分页摘要作为 `HistoryRole::Activity` 行返回，完整历史使用内部 `ReasoningMessage` 变体，`bridge-gateway` 两条只读路径都沿现有 wire shape 映射为 `role=activity`、`kind=reasoning`，前端继续使用既有折叠活动渲染器。该切片仅作用于只读历史读取，不改变 `/detail`、写操作、实时 owner、Direct Codex 连接或权限边界。

## Alternatives considered

把 reasoning 的 `content` 作为摘要兜底可以覆盖第三方响应格式，但会暴露原始思考正文和隐藏上下文，也与当前 Rust 只投影安全摘要的边界冲突，因此不采用。

把 reasoning 行继续丢弃不会扩大敏感数据面，但用户看不到已保存的思考摘要，且与共享 Web 的折叠活动契约不一致，因此不采用。

只修改分页而继续丢弃完整 `History` 中的 reasoning 可以减少内部模型改动，但初次打开会话和分页会显示不一致的消息集合，因此不采用；两条只读路径共用相同的安全摘要解析规则。

为每种工具/推理条目新增一套 Rust UI 字段可以更完整地复刻 Python timeline，但会扩大协议和敏感字段审核范围；reasoning 先复用 `activity/reasoning` 既有字段，命令、文件与工具活动的后续安全投影见[工具活动安全投影](2026-12-19-rust-codex-tool-activity-history.md)。

## Consequences

Windows Rust 预览的历史分页和 `/api/sessions/{id}` 完整历史都可以显示安全的折叠思考摘要；分页继续按现有有界行数、8 MiB 窗口和游标规则运行。原始 reasoning 正文、metadata、凭据和未知条目不会被返回；没有摘要字段的 rollout 不显示 reasoning 行。命令、文件与工具活动随后按独立白名单和长度上限接入，详情见[工具活动安全投影](2026-12-19-rust-codex-tool-activity-history.md)。

## Verification

- `cargo test --locked -p bridge-domain`：11 项通过。
- `cargo test --locked -p bridge-codex`：89 项通过，包含摘要只读投影和原始 content 不泄露测试。
- `cargo test --locked -p bridge-gateway`：90 项通过，包含 `activity/reasoning` wire shape 测试。
- 完整历史的 `ReasoningMessage` 与 `role=activity`/`kind=reasoning` 映射定向测试通过。
- `cargo clippy --locked -p bridge-domain -p bridge-codex -p bridge-gateway --all-targets -- -D warnings`：通过。
- `cargo fmt --all -- --check`：通过。
