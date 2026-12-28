# Agent Note: Rust Codex 完整历史思考摘要投影

Status: implemented

## Problem

Rust 已在分页时间线中安全投影 reasoning 摘要，但旧的 `/api/sessions/{id}` 完整历史仍只包含 user/assistant 消息。首屏或回退读取走完整历史时，用户会再次丢失已保存的思考摘要，两个只读入口的行为不一致。

## Decision

`bridge-domain::Message` 增加只读 `ReasoningMessage` 变体。`bridge-codex::history::load` 与分页读取复用同一 `summary_text` 提取规则：只接受 `response_item.type=reasoning` 的 `summary` 数组，过滤空白和未知类型，最多 4,000 个字符，永远忽略原始 `content`、metadata 和其他字段。`bridge-gateway::timeline::view` 将该变体映射为现有的 `role=activity`、`kind=reasoning` wire shape，前端继续使用折叠活动渲染器。该变更只扩展只读历史，不改变 `/detail` 游标、写操作、owner 核验、权限或 Direct Codex 连接边界。

## Alternatives considered

只在时间线分页中保留 reasoning 摘要可以减少 domain 变更，但完整历史回退仍然缺少同一内容，导致客户端按读取入口表现不同，因此不采用。

把 reasoning 摘要转换成普通 assistant 消息可以复用旧模型，但会错误改变消息角色和折叠展示，也可能让用户把摘要当成最终答复，因此不采用。

继续把完整历史中的 reasoning 丢弃不会扩大敏感数据面，但会保留已知的只读功能缺口，因此不采用。

## Consequences

完整历史和分页时间线现在都显示同一安全的折叠思考摘要；原始思考正文、metadata 和未知字段不会进入 Rust wire 响应。代价是新增一个稳定的 domain 消息变体，未提供 `summary_text` 的原生 rollout 仍不会显示 reasoning；命令、文件和工具活动的安全投影由[工具活动安全投影](2026-12-19-rust-codex-tool-activity-history.md)承接。

## Verification

- `cargo test --locked -p bridge-domain -p bridge-codex -p bridge-gateway`：192 项通过，2 项忽略。
- `cargo fmt --all -- --check`：通过。
- 完整历史 JSONL fixture 确认 `ReasoningMessage` 保留摘要且不泄露 raw content；Gateway wire-shape 测试确认 `role=activity`、`kind=reasoning`。
