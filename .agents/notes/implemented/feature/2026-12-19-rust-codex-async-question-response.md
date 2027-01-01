# Agent Note: Rust Codex 异步问题请求与回应

Status: implemented

## Problem

Rust 预览只投影原生 app-server 审批与同步问答。Codex CLI/IDE 的助手消息可以带 `agentMessage.questions`，但 Rust `thread/read` 投影没有异步问题卡片，也不能以 `turn/steer` 回答活动轮次。Python 行为还要求答案精准匹配、跨重连识别已答问题，并将跳过状态与 Codex 原生会话隔离；只把问题字段转给现有审批处理器会使用错误协议。

## Decision

Windows x64 Tauri 和 Linux CLI 网关从显式恢复的本机 Codex CLI/IDE 连接读取问题。通过同一 owner 的 `thread/turns/list` 和 `thread/items/list` 有界分页投影 `agentMessage.questions`，复核回合头、条目归属、游标和末轮。请求 ID 为 `async:<turnId>:<itemId>`，问题 ID 为紧凑 JSON `["request_user_input_async",itemId,index]`。每题只投影标题与选项标签。只有当前协议 `userMessage.content` 中的合法 `<send_user_message_question_reply>` 标记才能清除已答题。

Codex 0.180.0 在编辑后的跨文件历史可能返回 `itemsRevision: null`。空值是当前协议的有效响应，但不能作为跨请求一致性令牌。读取遇到空值时完整执行两次回合头、问题题面、选项和答复标记快照，要求两次结果逐字段相等；修订号缺失、格式错误、分页变化或两次快照不同都拒绝授权回答。非空修订号继续要求所有分页和末轮复核使用同一值。

答案必须恰好覆盖当次未跳过的问题 ID，每题是一个非空且不超过 20,000 字符的字符串。服务端重新读取 owner 状态并在 session 写入锁内核验问题仍 pending；idle 轮次用 `turn/start`，active 轮次用带当前 `expectedTurnId` 的 `turn/steer`。提交沿用持久回执，确定性 ID 绑定线程、请求与完整 marker；未知结果不自动重放，并发不同答案不能对同一个 live 请求重复派发。

跳过仅写入本机 `Journal`，按 `local + CODEX_HOME 摘要 + thread + request + question` 隔离；它不恢复或写入 Codex。写入失败时问题仍显示。HTTP 请求继续使用 `/api/sessions/{id}/respond` 的既有 `answers` 与 `action:skip` 形状，既有前端不改 wire contract。

Linux `bridge-cli` 在本机管理入口核验登录、原生账号和已加入的连接。共享连接的其他登录必须通过原版“继续会话”显式加入。读取、跳过与原生派发前复核归属。未核验的请求集合按未知处理，压缩、归档和继续任务需要已核验的空请求集合。异步答题权限限定于本机 CLI/IDE，远端来源和只读历史不能触发写入。

## 当场审计

- [跨轮次保留异步问题卡片](../bug-fix/2026-10-28-pending-async-cards-across-turns.md)部分重叠：稳定请求/问题 ID 与精确答复标记继续作为 UI 行为依据；Rust 不从离线历史推测 live pending 状态。
- [远程逐题跳过](2026-11-08-remote-question-skip.md)部分重叠：逐题跳过语义沿用，但本机 Rust 将 skip 存在按 home/thread/request/question 隔离的 Journal，不扩大 SSH/WSL 写权限。
- [持久异步答复读取](../bug-fix/2026-11-30-saved-async-question-replies.md)仅作为 Python 行为参考：旧实现可读 Codex 保存答复；Rust 当前只通过已核验 live thread 与 marker 合并答题状态，资料/离线兼容仍未迁移。
- [原生审批与同步问答](../architecture/2026-12-17-rust-codex-live-approval-responses.md)边界独立：本能力不把 `agentMessage.questions` 转为 JSON-RPC server request，也不消费原生审批 ID。
- `--hidden` 检索活跃 proposed、implemented 与 rejected 笔记，没有发现重复的 Rust 异步问答决定；以上相邻决定均保留并按重叠类型互链。

## Alternatives considered

把问题当成原生 app-server server request 并调用原生审批响应可以少写一条分发路径，但 `agentMessage.questions` 不是 JSON-RPC pending request，也不能据此批准或消费原生 request ID。只支持 idle `turn/start` 会让活动中的问题卡片无法回答，不符合 Python 的 steer 行为。仅从 rollout JSONL 恢复问题会猜测一个未稳定保存的问题字段，并且无法替代 owner 核验的当前 live 状态，因此以当前 app-server 分页读取为权威来源。

## Verification

- WSL Debian ext4 `bash scripts/cargo-linux.sh fmt --all` 通过。
- WSL Debian ext4 `bash scripts/cargo-linux.sh test --offline --locked -p bridge-app -p bridge-codex -p bridge-gateway -p bridge-storage` 通过：Application 7 项、Codex 101 项通过/1 项忽略、Gateway 93 项及生命周期 2 项、Storage 31 项。
- Codex 单测覆盖稳定标识、当前 `userMessage.content` 中的答复标记、旧式 steering 事件拒绝、无效状态、精确答案及空闲和活动回合。Gateway 与 Storage 覆盖严格请求体、跳过投影和隔离持久化。
- 写入分发在重新读取 thread、生成答案后再次核验原生 owner 与 app-server generation；单测覆盖 owner 变化、断开和 generation 变化会阻止提交。
- `bash scripts/cargo-linux.sh clippy --offline --locked --all-targets -p bridge-app -p bridge-codex -p bridge-gateway -p bridge-storage -- -D warnings -A dead_code` 通过；`node scripts/check-rust-boundaries.cjs` 验证 10 个 workspace crate 边界通过。
- Windows x64 Visual Studio 2026 Developer Command Prompt 下 `cargo check --offline --locked --target x86_64-pc-windows-msvc --workspace` 通过。
- 当前隔离原生验收使用 Codex 0.180.0。Windows 的 [Tauri 专项](2026-12-20-rust-tauri-codex-async-questions.md)在另一条连接编辑历史后核对空修订、逐题跳过、剩余题答复和过期请求。Windows 与 Debian 在 Codex、Gateway、Desktop、Storage 中各通过 19 项问题相关测试。
- Debian x64 解包后的 `bridge-cli` 在隔离网络中接受原版 Chromium、WebKit 页面，1280 和 390 像素各一次。两个登录共享同一连接时，第二个登录先看到继续提示，明确加入后才看到两题。缺少 CSRF、SSH 目标、未加入的登录、漏答和过期请求均被拒绝。跳过第一题没有模型调用，第二题的回答只派发一次。另在活动回合中核对答复与原输入属于同一回合。
- 证据位于 `.tmp/rust-release-validation/` 的 `r2-win-native.log`、`r2-{win,deb}-focus.log`、`r3-chromium1280.log`、`r3-webkit390.log`、`r4-chromium390.log`、`r4-webkit1280.log` 和 `r4-steer.log`。模型响应来自隔离回环服务。

## Consequences

Windows x64 Tauri 与 Linux CLI 回环管理入口共用当前原生题面、可见题集合和持久回执。跳过只影响当前资料中的显示和答题范围。原生连接失效、派发结果未知时需要人工核对。空修订历史需要两次有界读取，任何一次无法证明题面与已答状态一致都会阻止派发。
