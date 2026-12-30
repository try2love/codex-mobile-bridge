# Agent Note: Claude Desktop 断开后的重连门禁与前台判定

Status: implemented

## 问题

Claude Desktop 重启或断开后，手机端点「重新连接 / 重新初始化连接」会持续报「Claude 仍有未确认的请求，请先在电脑端检查结果」，只能重启网关。

原因：

1. `_assert_reconnect_idle` 只看 `pending_calls` 是否为空，不区分调用是否已经被调用方放弃、是读还是写。Claude 重启后 renderer 消失，卡在线程池或旧邮箱里的只读调用永远不会完成，`pending_calls` 就成了永久阻塞。
2. 只读 RPC 在桌面断开后不可能完成，也没有副作用需要核对，却要等到调用方超时或 100 秒到期才被丢弃。
3. macOS 27 锁屏时前台应用是 `com.apple.SecurityAgent`、`loginwindow`、`ScreenSaver.Engine`，会被误判为可交互桌面，导致锁屏期间也尝试 `needs-unlock` 等待。
4. `wait-desktop` 依赖单个长驻 helper 进程自己循环判断，进程内前台状态过期时不会重新检查。

## 决策

- 为每个 pending future 记录调用方的超时时刻（`pending_deadlines`）；桌面邮箱断开时，`_assert_reconnect_idle` 取消已过期的 future 再判定。
- 区分只读动作：`READ_ONLY_ACTIONS`（`list`、`detail`、`catalog`、`projects`、`account`、`archive-state`、`record-location`、`image`，以及不带 `mode` 的 `access`）提交时标记为只读（`pending_reads`）。桌面断开时只读调用立即取消，写调用仍等到超时；未确认变更和正在写盘占着邮箱锁的写调用继续拦截。取消后最多等 1 秒让协程收尾释放邮箱锁。
- 被取消的只读调用把 `concurrent.futures.CancelledError` 转成 `BridgeUnavailable('Claude 正在重新连接，请稍后再试')`，调用方可重试。
- 锁屏前台判定：把 `com.apple.SecurityAgent`、`loginwindow`、`ScreenSaver.Engine` 归为不可交互桌面，不改变其他状态的判定顺序。
- `wait-desktop` 在前台状态过期时用一次新鲜的 `check` 兜底，不再只依赖长驻 helper 的循环。

## 备选方案

- 直接清空所有 `pending_calls`：会丢掉仍在等待的写调用结果，破坏「未知写入不重放」的契约；只取消已过期调用和只读调用。
- 只靠调用方超时：100 秒的列表/详情请求会长期占住重连入口，体验不可接受。
- 把锁屏判定放进适配器：前台应用属于 macOS 平台层，留在 `claude-helper` / `setup.py` 的平台判定里。

## 影响

- 写调用、未确认变更、邮箱锁仍会阻止重连；只有已过期调用和只读调用会被取消。
- 取消只读调用后调用方收到可重试的 `BridgeUnavailable`，不会误以为请求成功。
- 非 macOS 平台不受锁屏前台判定影响。

## 验证

- `tests/test_claude_reconnect.py` 33 项通过，新增只读分类、只读立即取消、写调用不被抢占、取消后邮箱锁释放、调用方收到可重试错误、`desktop_listing` 处理等用例。
- `test_claude_setup.py` 85 项、`test_claude_session.py` 16 项、`test_claude_controls.py` 17 项通过。
- `test_claude_native_helper.py` 12 项通过（11 项 Windows 原生编译用例跳过）。
- 未在真实 Claude Desktop 和 macOS 锁屏上复测；前台状态与 helper 行为使用注入函数和既有夹具覆盖。

## 既有笔记审计

按 `_assert_reconnect_idle`、`pending_calls`、`wait-desktop`、`SecurityAgent` 检索 `.agents/notes/`，未发现持有该决定的现有笔记。`2026-12-12-ssh-desktop-native-reconnect.md` 只约束 SSH 桌面原生重连，与本地邮箱重连门禁无关。
