# Agent Note: Claude Desktop 重启后的自动恢复

Status: implemented

## 问题

macOS 上 Claude Desktop 重启会销毁注入到 renderer 的连接器，旧 renderer 的最后一次心跳在 20 秒窗口内仍被网关当成已连接。手机端因此长时间显示已连接，或需要反复点「重新连接 / 重新初始化连接」，直到手动重启网关才恢复。

重启时若有写请求在途，旧 renderer 无法回执，`pending_calls` 和 `desktop.unconfirmed_mutations` 会留在适配器里，`_assert_reconnect_idle` 随后挡住所有初始化，包括自动恢复和手机手动初始化。macOS 前台初始化模式下，手机端还多显示一个无法生效的「重新连接」按钮。

## 决策

只对 macOS 本地前台路径开启自动恢复：

- 网关每 1 秒检查一次 Claude 主进程 PID。PID 变化时立即作废旧连接（`mark_disconnected` 把 `resume_after` 设为当前时间、清掉旧 renderer 的挂起调用与未确认写入，并写客户端状态事件），不等 20 秒心跳超时。
- 旧连接失效后，守护线程在满足以下全部条件时调用既有 `adapter.connect()` 重新注入：桌面已过 5 秒宽限、最多尝试 3 次且间隔 2 秒、Claude Desktop 是当前前台应用、辅助功能就绪（`native('check')` 返回 `ready`）。不抢其他应用的焦点，锁屏或休眠时不进入等待。
- 显式初始化和 `connect_claude` 前先调用 `_claude_refresh_liveness`，避免用户点击落在假连接窗口内被静默早退。
- 前台模式（`initializationMode == 'foreground'`）下前端隐藏「重新连接」入口，`needs-retry` / `needs-initialization` 统一显示「重新初始化连接」。

## 备选方案

- 只依赖心跳超时：需要等满 20 秒，期间界面显示已连接，用户点击也被早退挡住；不采用。
- 监听 Claude 进程退出事件：macOS 没有稳定的公开通知覆盖所有退出路径，轮询 PID 成本低且能同时覆盖崩溃与正常退出。
- 后台直接重新注入：会抢走当前应用的焦点，锁屏时还会误判桌面可交互；只在 Claude 前台且辅助功能就绪时尝试。
- 把恢复逻辑放进适配器：适配器不知道前台应用和锁屏状态，放在 `DesktopSessions` 里可以复用显式初始化的全部守卫。

## 影响

- 只在 `sys.platform == 'darwin'`、网关进程运行、非独立配置实例且 Claude 已启用自动连接时启动守护线程；Windows/Linux 和 CLI-only 配置不受影响。
- `recovery.json` 记录最近一次已连接的主进程 PID；该文件缺失或无法解析时只按现有连接状态处理，不触发自动恢复。
- 每次恢复尝试都走原有 `adapter.connect()`，不会绕过所有权、权限和未确认写入检查。
- 自动恢复最多 3 次；3 次后保持 `needs-retry`，用户仍可手动初始化。

## 验证

- `tests/test_claude_recovery.py` 10 项通过，覆盖 PID 变化作废旧连接、宽限期、重试上限、前台/辅助功能守卫、锁屏不触发、显式初始化先刷新存活状态。
- `test_claude_reconnect.py` 26 项、`test_claude_setup.py` 82 项、`test_claude_contract.py` 30 项通过。
- 前端 `tests/client-lifecycle-ui.test.cjs` 33 项、`tests/client-navigation.test.cjs` 70 项通过。
- 未在真实 Claude Desktop 上复测自动注入；`frontmost_bundle` 的 `lsappinfo` 解析在单测中用注入函数替代。

## 既有笔记审计

按 `Claude 自动恢复`、`claude-recovery`、`mark_disconnected` 检索 `.agents/notes/`，没有持有该决定的现有笔记。`2026-10-16-claude-cli-synthetic-model-reconnect.md` 只约束 CLI 合成模型重连，与桌面前台注入无关。
