# Agent Note: Tauri Codex 停止后的状态核验

Status: implemented

## Problem

Codex stop 的 accepted 回执只证明原生 app-server 接收了 `turn/interrupt`，不证明轮次已经结束；unknown 回执更不能自动重发。仅显示“已提交/未确认”会让用户无法知道当前任务是否仍在运行。

## Decision

accepted 或 unknown stop 结果后，Tauri 只读调用一次 `codexSessionStatus`，展示当前活动 turn/status 或“当前没有活动任务”。面板同时提供显式“刷新停止状态”按钮，用户可以再次读取状态，但页面永远不会因为状态仍为活动而自动重发 stop。状态读取绑定 live session generation，旧回执和旧状态不能覆盖重连后的会话。

## Alternatives considered

把 accepted 当成任务完成可以省去一次读取，但会把派发回执误报为终态，拒绝。收到 unknown 后自动重复 stop 可能二次中断或违反原生 writer 回执台账，拒绝。使用实时事件替代 status 读取无法保证事件仍对应当前 owner，保留 status 作为显式核验路径。

## Testing

- `tests/rust-tauri-codex-stop-ui.test.cjs` 覆盖 accepted/unknown 后的第二次只读 status、活动轮次展示、无活动轮次 fail-closed、显式刷新入口和不重发 stop。
- 重连开始新的 live generation 时清理旧的停止结果与观察状态，避免前一会话的活动轮次提示残留。
- `cargo test --locked -p bridge-desktop codex_session_status_`：3 项通过；前端 stop/live 回归 15 项通过。

## Consequences

用户可在 Windows、macOS 和 Linux Tauri 中观察 stop 请求之后的实际活动状态，而不会引入重复写入或 Gateway/socket。代价是 accepted/unknown 后增加一次本机 status 读取，状态读取失败需要用户显式刷新或回到原 Codex 客户端核对。

## Related decisions

- [复用现有桌面界面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)：停止状态后端命令未接入新增概览控件。
- [Tauri 本机 Codex live 会话控制](2026-12-20-rust-tauri-codex-live-control.md)
- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
