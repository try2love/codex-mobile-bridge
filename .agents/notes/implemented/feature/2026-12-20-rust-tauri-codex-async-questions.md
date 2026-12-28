# Agent Note: Tauri 本机 Codex 异步问题读取与回应

Status: implemented

## Problem

Tauri 已能显式恢复 live 会话、发送文本并处理 native approval，但 Codex `request_user_input_async` 仍只能经旧 Gateway 网页回应。把这类请求直接当普通审批，或在桌面命令中自行拼接 `turn/start`，会丢失问题 ID 完整性、active turn steering 和未知结果保护。

## Decision

`bridge-desktop` 增加 `codexSessionQuestions` 与 `codexSessionAnswer` 两个后端 action。两者只接受 thread UUID，并要求已有[本机 live 连接](2026-12-20-rust-tauri-codex-live-control.md)；命令先调用 `LiveSession::owner`，核验 proxy generation、Codex 原生进程和数据目录，然后限制到 Windows x64 且 thread source 为 CLI/IDE。没有 live 连接不会自动恢复。

`codexSessionQuestions` 通过 `LiveCodexThread::pending_async_questions` 读取已投影请求，返回 thread、`ownerVerified` 和 `questions`，不读取额外正文、不发送 RPC。`codexSessionAnswer` 只接受 `{thread, requestId, answers}`，answers 使用问题 ID 到单元素字符串数组的严格映射；它从当前 pending request 提取问题顺序，调用 `bridge_codex::async_question_reply_text` 生成原生 `<send_user_message_question_reply>` 文本，再用 `async_question_submission_id` 生成确定性 submission UUID，最后经 `bridge_app::submit` 和 `Journal` 回执提交 `Operation::AnswerAsyncQuestion`。

active turn 的 `turn/steer`、idle turn 的 `turn/start`、owner/generation 二次核验、提交 claim 和未知结果保留都复用 `LiveCodexThread::dispatch_async_question_answer`，Tauri 不复制这些规则。`accepted`、`rejected` 和 `unknown` 状态原样返回；`unknown` 不自动重试。两个 action 加入开发和打包 Tauri adapter allowlist，但本切片不增加 UI、skip、审批或事件订阅。

## Alternatives considered

直接把答案文本转发到 `turn/start` 可以少一层代码，却会在 active turn 时错误地新开任务，也无法复用 Codex 已有的答案/问题 ID 校验，不采用。把异步问题合并到 native approval endpoint 会混淆两种 request ID 和回包协议，不采用。让读取命令自动恢复未加载会话能提高表面可用性，但违背只读不唤醒和显式恢复边界，不采用。

## Consequences

Windows x64 本机 CLI/IDE live 会话现在具备安全的异步问题读取和回答后端，仍不依赖 Gateway、命名管道、Unix 套接字或 Python。非 Windows x64、Desktop/远端来源、未恢复线程、问题已过期、答案不完整和原生未知结果均 fail closed。UI、skip 持久化、实时事件和 Linux CLI 入口仍待独立切片，当前不能宣称完整异步问题工作台。

## Testing

Desktop Rust 单测覆盖未知字段/异步 skip 形状拒绝、未恢复时 questions/answer 不隐式恢复和严格 DTO；`bridge-codex` 既有异步问题测试覆盖投影、答案完整性、回复文本、确定性 submission ID 以及 active/idle steering。`cargo fmt --all`、`cargo check -p bridge-desktop --offline`、`cargo test -p bridge-desktop --offline`（25 passed）已通过；真实 Windows Codex app-server 的异步问题仍需原生验收。
