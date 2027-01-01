# Agent Note: Tauri 本机 Codex 异步问题读取与回应

Status: implemented

## Problem

Tauri 已能显式恢复 live 会话、发送文本并处理 native approval，但 Codex `request_user_input_async` 仍只能经旧 Gateway 网页回应。把这类请求直接当普通审批，或在桌面命令中自行拼接 `turn/start`，会丢失问题 ID 完整性、active turn steering 和未知结果保护。

## Decision

`bridge-desktop` 的 `codexSessionQuestions`、`codexSessionSkipQuestion` 和 `codexSessionAnswer` 只访问已显式恢复的 Windows x64 本机 CLI/IDE。读取当前原生分页前后复核 owner、线程来源和连接实例。在账号写锁内完成跳过或答题。

`codexSessionSkipQuestion` 只接收 `thread`、`requestId` 和 `questionId`，校验该题仍可见后写入本机 Journal，并发出原有 `bridge:codex-live` 刷新事件。查询与回答从同一份跳过记录筛选当前题目。`codexSessionAnswer` 只接受 `thread`、`requestId` 和每题单元素字符串数组组成的 `answers`。

[共用答题规则](2026-12-19-rust-codex-async-question-response.md)按原生顺序生成答复标记和提交标识，复用 `submit`、派发前复核与未知结果保护。活动回合只向当次回合追加输入，空闲时发起新回合。

## Alternatives considered

直接把答案文本转发到 `turn/start` 可以少一层代码，却会在 active turn 时错误地新开任务，也无法复用 Codex 已有的答案/问题 ID 校验，不采用。把异步问题合并到 native approval endpoint 会混淆两种 request ID 和回包协议，不采用。让读取命令自动恢复未加载会话能提高表面可用性，但违背只读不唤醒和显式恢复边界，不采用。

## Consequences

桌面本机命令和 Linux 网关共用 `bridge-codex` 的题目筛选与答复生成。原版浏览器卡片由 Linux 网关提供，Windows 桌面专项通过 Tauri 命令分发验证。两端分别核验本机权限和资料归属。

## Testing

`codex_async_question_commands_are_strict_and_never_implicitly_resume` 覆盖未恢复和混入其他操作字段的拒绝。Windows x64 上的 `windows_provider_catalogs::questions::isolated_question_survives_native_edit` 使用独立临时目录、Codex 0.180.0 和回环模型。在另一条原生连接编辑末轮后，Tauri 读取空修订的原问题和选项。先漏答被拒绝，再跳过一题，重复跳过及夹带已跳过答案均被拒绝。原生历史仍为两轮。回答余题后新增一轮，问题清空，再次回答被拒绝。证据见 `.tmp/rust-release-validation/r2-win-native.log`。
