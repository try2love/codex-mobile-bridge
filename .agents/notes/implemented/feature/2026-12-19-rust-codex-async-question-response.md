# Agent Note: Rust Codex 异步问题请求与回应

Status: implemented

## Problem

Rust 预览只投影原生 app-server 审批与同步问答。Codex CLI/IDE 的助手消息可以带 `agentMessage.questions`，但 Rust `thread/read` 投影没有异步问题卡片，也不能以 `turn/steer` 回答活动轮次。Python 行为还要求答案精准匹配、跨重连识别已答问题，并将跳过状态与 Codex 原生会话隔离；只把问题字段转给现有审批处理器会使用错误协议。

## Decision

仅在用户显式恢复且 owner 已核验的 Windows x64 本机 Codex CLI/IDE live session 中，从同一 owner 的 `thread/read {includeTurns:true}` 投影 `agentMessage.questions`。继续使用现有 UI 请求形状：请求 ID 为 `async:<turnId>:<itemId>`；问题 ID 为紧凑 JSON `["request_user_input_async",itemId,index]`；每题只投影标题与选项标签。用户消息与已接受 steering 消息中的合法 `<send_user_message_question_reply>` marker 用于重新计算已答问题；拒绝的 steering 消息、工具 ACK、普通文本与助手引用不清除问题。

答案必须恰好覆盖当次未跳过的问题 ID，每题是一个非空且不超过 20,000 字符的字符串。服务端重新读取 owner 状态并在 session 写入锁内核验问题仍 pending；idle 轮次用 `turn/start`，active 轮次用带当前 `expectedTurnId` 的 `turn/steer`。提交沿用持久回执，确定性 ID 绑定线程、请求与完整 marker；未知结果不自动重放，并发不同答案不能对同一个 live 请求重复派发。

跳过仅写入本机 `Journal`，按 `local + CODEX_HOME 摘要 + thread + request + question` 隔离；它不恢复或写入 Codex。写入失败时问题仍显示。HTTP 请求继续使用 `/api/sessions/{id}/respond` 的既有 `answers` 与 `action:skip` 形状，既有前端不改 wire contract。

该能力不启用通用用户 steer、SSH/WSL/MCP、计划请求或其他平台的写入能力。问题卡片只从已恢复的 live owner 投影；离线历史不推测 live pending 状态。

## 当场审计

- [跨轮次保留异步问题卡片](../bug-fix/2026-10-28-pending-async-cards-across-turns.md)部分重叠：稳定请求/问题 ID 与精确答复标记继续作为 UI 行为依据；Rust 不从离线历史推测 live pending 状态。
- [远程逐题跳过](2026-11-08-remote-question-skip.md)部分重叠：逐题跳过语义沿用，但本机 Rust 将 skip 存在按 home/thread/request/question 隔离的 Journal，不扩大 SSH/WSL 写权限。
- [持久异步答复读取](../bug-fix/2026-11-30-saved-async-question-replies.md)仅作为 Python 行为参考：旧实现可读 Codex 保存答复；Rust 当前只通过已核验 live thread 与 marker 合并答题状态，资料/离线兼容仍未迁移。
- [原生审批与同步问答](../architecture/2026-12-17-rust-codex-live-approval-responses.md)边界独立：本能力不把 `agentMessage.questions` 转为 JSON-RPC server request，也不消费原生审批 ID。
- `--hidden` 检索活跃 proposed、implemented 与 rejected 笔记，没有发现重复的 Rust 异步问答决定；以上相邻决定均保留并按重叠类型互链。

## Alternatives considered

把问题当成原生 app-server server request 并调用原生审批响应可以少写一条分发路径，但 `agentMessage.questions` 不是 JSON-RPC pending request，也不能据此批准或消费原生 request ID。只支持 idle `turn/start` 会让活动中的问题卡片无法回答，不符合 Python 的 steer 行为。仅从 rollout JSONL 恢复问题会猜测一个未稳定保存的问题字段，并且无法替代 owner 核验的当前 live 状态，因此以 `thread/read` 为权威来源。

## Verification

- WSL Debian ext4 `bash scripts/cargo-linux.sh fmt --all` 通过。
- WSL Debian ext4 `bash scripts/cargo-linux.sh test --offline --locked -p bridge-app -p bridge-codex -p bridge-gateway -p bridge-storage` 通过：Application 7 项、Codex 101 项通过/1 项忽略、Gateway 93 项及生命周期 2 项、Storage 31 项。
- Codex 单测覆盖稳定 ID、答复 marker、用户/accepted steering 答复识别、无效状态 fail-closed、精确答案及 idle `turn/start` / active `turn/steer`；Application、Gateway、Storage 覆盖答案校验、wire body、skip projection 与隔离持久化。
- 写入分发在重新读取 thread、生成答案后再次核验原生 owner 与 app-server generation；单测覆盖 owner 变化、断开和 generation 变化会阻止提交。
- `bash scripts/cargo-linux.sh clippy --offline --locked --all-targets -p bridge-app -p bridge-codex -p bridge-gateway -p bridge-storage -- -D warnings -A dead_code` 通过；`node scripts/check-rust-boundaries.cjs` 验证 10 个 workspace crate 边界通过。
- Windows x64 Visual Studio 2026 Developer Command Prompt 下 `cargo check --offline --locked --target x86_64-pc-windows-msvc --workspace` 通过。
- `npm run verify-notes` 通过，521 篇笔记与归档封印有效。`npm run test:browser -- --project=chromium-wide tests/browser/approval-cards.spec.cjs` 初次因隔离目录缺 Chromium executable 未能启动；使用系统 Edge 重跑，同文件 4 项通过。
- Gateway 测试覆盖 `/respond` 请求体的严格反序列化和 skip projection，不是异步答复成功路径的真实 HTTP 闭环；本轮没有运行 Windows x64 app-server handler / reconnect-pagination 集成测试。
- 本轮没有连接真实 Codex CLI/IDE app-server，没有发送真实答案，也没有替换或退出当前 Windows 观察窗口；Windows 原生协议与安装包验收仍待单独完成。

## Consequences

目前 Windows x64 上已显式恢复且 owner 核验的本机 Codex CLI/IDE 可以通过现有卡片回应 `agentMessage.questions`，不再把问题伪装成原生 JSON-RPC 审批，也不扩大到 SSH、WSL、通用 steer、计划、MCP 或非 Windows 平台写入。读取新鲜 live thread、识别 accepted marker、单次提交 claim 与持久回执共同防止过期/重复发送；代价是失联或结果未知时只能提示检查状态，不能自动恢复重发。问题答案 marker 进入 Codex 用户消息；投影和 marker 构造只允许受界限的问题标题、选项和答案，不返回未知原生字段。
