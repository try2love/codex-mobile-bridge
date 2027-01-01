# Agent Note: Rust Codex 会话归档运行链

Status: implemented

## Problem

原版 Codex 会话菜单对活动会话提供停止并归档、对归档会话提供恢复入口。Rust Gateway 没有对应的 `thread/archive`/`thread/unarchive` 路由，菜单会进入未实现分支。归档是原生 thread 元数据写入，不能用 Rust 索引标志覆盖，也不能通过另起运行时隐式恢复未连接的会话。

## Decision

Linux Rust Gateway 现在提供已认证的 POST `/api/sessions/{id}/archive`。请求只接受非空 UUID、`archived` 布尔值和可选的 `disconnect` 布尔值；`disconnect` 只允许归档请求使用。操作只接受 `host=local` 和已经显式恢复的 live session。`bridge_app::submit` 记录 `Operation::Archive { archived, disconnect }`，`LiveCodexThread` 在写入前核验 owner、proxy generation、运行时身份、idle 状态、待确认请求和活动标志，然后调用 `thread/archive` 或 `thread/unarchive`，写入后再次核验运行时身份。accepted 以原版菜单使用的 `status=confirmed` 返回，unknown 返回 `archive_result_unknown` 且不会重试。

Tauri 命令宿主增加 codexSessionArchive，与 Gateway 共用同一 Operation 和 Journal。原版 web/shell/app.js 在 Rust Codex 详情显示 connected=true 时提供归档菜单。若会话仍在运行，只有 `archived=true` 且 `disconnect=true` 的请求会通过精确 active turn 身份发出 `turn/interrupt`。Rust 等待 thread/read 明确回到 idle，再核验待确认请求、active flags、后台终端和活动目标后发送归档。停止后的 owner/generation 变化、任务盘点失败或归档结果不明都返回 unknown，不会重放归档。

Windows [Hosted](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md#原版侧边栏和归档) 的执行连接只传入已核验线程标识。归档确认使用空对象，恢复确认使用原生线程及其项目归属。两者都在回执后重验同一控制代次和原生执行者。相同 UUID 复用已有结果，回执失效时保留未知。

### 归档后的线程身份

Codex 0.180.0 将归档文件移至 `archived_sessions`，从已加载清单移除该线程。此时 `thread/read` 仍能核对身份，`thread/resume` 会拒绝已归档线程，后台终端和目标查询报告找不到线程。恢复归档沿用显式接入的执行者，只在未加载、无待审批请求、最新回合已结束或确实为空、原生路径与只读索引和文件头一致时提交。恢复回执必须指向同一个线程，且当前索引与路径均回到 `sessions`。恢复后继续按未加载处理，发送消息仍须满足原生接入条件。

## Alternatives considered

把任务查询的“找不到线程”当成空列表也能让恢复继续，但错误实例和线程失效同样可能返回该错误。用原生已加载清单和存档身份交叉核对，额外付出一次有界分页与本机读取，保留已加载会话的完整任务盘点。

直接更新 Codex SQLite 的 `archived` 字段可以覆盖离线列表，但会绕过 app-server、破坏原生事件和索引一致性，因此不采用。对归档菜单自动恢复 app-server 可以支持离线恢复入口，却会在用户没有明确恢复的情况下唤醒原生执行者，违反 owner 边界，因此只对已连接 live session 开放。收到 native timeout 后再次发送同一归档请求可能重复改变归档状态，无法区分首次结果，因此保持 unknown 回执并要求核对。

## Consequences

Rust Gateway 与 Tauri 的 Codex 控制面现在可以对已核验的 live session 使用原生归档和取消归档，活动归档沿用原版“停止任务并归档”语义，原版菜单文案与确认流程保持一致。请求身份绑定 owner 和 Journal，重复 UUID 不会再次派发原生写入。

未连接的归档会话暂不显示 Rust 归档菜单，用户需先在原版界面显式恢复并完成 owner 核验。活动任务缺少显式停止归档确认、待审批请求、后台终端、活动目标、连接变化和不确定结果会阻止或中止操作。真实 Windows Codex owner 和真实 Linux `bridge-cli` 用户会话尚未现场执行，Windows 包只完成打包与隔离安装事务验证。

## Verification

- `cargo test --locked --offline --workspace` 通过，1112 项通过、6 项忽略。
- `cargo clippy --locked --offline --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、Windows MSVC all-targets check 和 `node scripts/check-rust-boundaries.cjs` 通过。
- `node --test tests/rust-gateway-codex-archive.test.cjs` 与原版 204 个前端测试通过，`npm run verify-notes` 通过 662 篇笔记及 5 个归档封印。
- Windows x64 预览包、隔离安装事务、崩溃恢复、幂等和回滚通过；Debian WSL 的 Linux CLI 包 checksum 与 payload 检查通过。
