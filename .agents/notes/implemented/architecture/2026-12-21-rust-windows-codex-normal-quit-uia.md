# Agent Note: Rust Windows Codex UIA 正常退出原语

Status: implemented

## Problem

Rust 平台层需要一个针对 Windows Codex App 的普通退出原语，但旧实现依赖 Python/外部 helper，并且对惰性 File 菜单和 UIA 调用后的未知结果有明确约束。只按 PID 发窗口消息、全局快捷键或停止进程，既不能证明动作落在指定 Codex 代次上，也不是原生菜单的正常退出。

## Decision

`bridge-platform::request_codex_normal_quit` 只接受调用方提供的 `ProcessSnapshot`，在 Windows 上使用调用进程内的 UI Automation COM，不启动 helper，不调用 PowerShell、WM_CLOSE、Alt+F4、Shell 键盘注入或进程终止。调用前、菜单打开前及退出 `Invoke` 前分别重新核验 PID、创建时间、映像路径和用户 SID；任一字段漂移或读取失败都不继续。

选择器要求目标 PID 恰有一个可见、非工具、非 cloak 的 `Chrome_WidgetWin_1` 顶层窗口。先查精确 `application-menu-content`；只有其不存在时才查唯一 `application-menu-trigger-file-menu` MenuItem，并在重新核验进程后只展开一次；若该触发器明确不支持 `ExpandCollapsePattern`，才允许退回其 `InvokePattern` 一次。菜单容器和退出项可能分批出现。两者共用 1.8 秒等待时间，每 30 毫秒重新查询。退出项只接受 `退出 Codex`、`Quit Codex`、`退出 ChatGPT` 或 `Quit ChatGPT`，快捷键须以精确的 ` Ctrl+Q` 名称后缀、`Ctrl+Q` accelerator 或唯一的 `Ctrl+Q` 子 Text 出现。冲突的 accelerator 和重复快捷键子项均拒绝。退出项必须唯一、可见、启用且属于目标 PID。

退出 `Invoke` 一旦开始就不重试。无论 UIA 返回成功还是错误，派发后的状态都是 `OutcomeUnknown`，直到另一个观察步骤证实同一目标进程已经退出；进入该调用前的失败返回 `NotSubmitted`。`wait_for_exact_process_exit` 只用进程快照和同步句柄等待，不发送任何停止信号。PID 被复用或身份无法核验时返回错误，不把它推断成目标退出。

该原语只证明所选进程及菜单 UIA 的身份与形状，不审计会话、任务、审批、账号来源或配置所有权。`request_codex_normal_quit_checked` 在最后一次进程、窗口和退出项核验之后，要求调用方执行一次 `before_submit`；回调失败时保持 `NotSubmitted`，不会调用 Quit。Tauri 的 [Hosted 初始化](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)用该回调完成最终任务与配置核验，并持久化共享退出回执；普通平台原语仍不自行决定业务授权。现有 [全局写操作门禁](2026-12-21-rust-tauri-global-write-gate.md) 仅串行化 Bridge 自身的 Tauri 命令，不能阻止 CC Switch、Magpie 或 Codex App 的外部写入，不能由本原语替代。

## Alternatives considered

使用 WM_CLOSE、Alt+F4 或进程终止更直接，但这些动作不能证明由目标 Codex 原生菜单正常保存并退出；全局 Ctrl+Q 同样不能把键盘目标绑定到已核验的 HWND，因此不采用。恢复 Python/helper 子进程可以复用旧实现，却重新引入运行时和进程边界，且无法保证未知 UIA 派发不被上层重复执行，因此不采用。

## Consequences

平台 crate 新增 Windows `windows` crate UIA/COM 依赖及一个按 PID 读取快照的内部入口；其他系统不提供该关闭能力。纯单测覆盖快照身份字段、允许的本地化标签、Ctrl+Q 唯一性和主窗口安全属性。Windows x64 编译与 crate 测试不证明真实 Codex 菜单版本、桌面权限或端到端正常退出；真实官方 App 菜单和完整退出仍须单独验收；Tauri 初始化已有调用者，合成派发器的回执验证不能替代真实菜单。

该选择器沿用并具体落地了[Windows Codex 惰性 File 菜单](../bug-fix/2026-11-20-windows-codex-lazy-file-menu.md)的一次打开/一次退出边界；没有扩展[Codex 正常退出确认](../bug-fix/2026-12-01-codex-normal-quit-confirmation.md)中的业务授权、持久 submitted 回执或任务审计。进程身份语义依赖[Windows Codex 只读进程身份快照](2026-12-21-windows-codex-process-snapshot.md)。

## Verification

- Windows CI 的合成进程刚被枚举到时，启动环境仍可能变化，曾在读取时返回错误 299。退出回执测试让内置 writer 先在隔离目录写入就绪标记，再核验父子进程和工作目录。夹具最多等 5 秒，提前退出或核验失败即报错。固定延时无法说明 writer 已经启动，重试核验又会掩盖真实的身份变化。Windows x64 连续 12 次通过单次提交、重复拒绝和退出后的回执检查，见 `.tmp/rust-368-quit-repeat.log`。
- `cargo test -p bridge-platform --target x86_64-pc-windows-msvc`：26 项通过，其中包含该原语的跨平台纯判定单测；命令实际编译 Windows MSVC 目标。
- [官方 App 隔离专项](../../proposed/architecture/2026-12-30-rust-codex-hosted-stdio.md)在 Windows x64 的独立签名副本上观察到合并标签 `Quit ChatGPT Ctrl+Q`，两次经同一正常退出原语关闭 App，逐一核实原进程代次退出、连接撤权和冷恢复。首次使用向导的处理只存在于测试夹具。
