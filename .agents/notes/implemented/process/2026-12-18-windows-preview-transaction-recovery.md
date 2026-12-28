# Agent Note: Windows Rust 预览事务恢复

Status: implemented

## Problem

预览安装和回滚会交换整个 Windows 安装目录。进程意外退出可能发生在旧目录移走、新目录放入或事务记录更新之间；原来的正常路径测试没有模拟这些断点，记录也可能停留在 `prepared` 或 `installed`，目标与备份目录暂时不完整。此时再次安装或直接回滚可能覆盖未知目录，或者无法重试。

## Decision

安装器以同目录、写入后 flush 的临时文件原子替换事务 JSON；文件交换前先记录操作状态。目录交换相关路径必须位于同一卷，且每个事务根使用独占文件锁，防止同时安装或恢复。`-Action Recover -Record <record.json>` 根据记录状态和文件摘要识别目标、暂存、旧安装备份及已移出的预览目录，再完成安装、恢复旧目录或将事务标记为已中止。无法唯一匹配任何目录时失败关闭，不覆盖或删除未知内容。新安装会拒绝同一目标下尚未完成的事务；恢复必须使用原记录并通过安装目录进程检查。旧安装文件清单允许零长度文件，历史事务仍按自身记录核验。

正常安装的事务状态为 `prepared`、`previous-moved`、`preview-installed`、`installed` 或 `aborted`；回滚状态为 `rollback-started`、`rollback-preview-moved`、`rollback-previous-restored` 或 `rolledBack`。每次移动后都可从当前目录摘要重试识别，重复恢复不重复移动或覆写。回滚仍依据每条历史记录自己的相对文件清单核验，不要求旧预览必须含当前 Gateway/helper 文件，以保留既有四文件、六文件与当前七文件预览的逐代回滚链。`-TransactionDirectory` 与 `-TestCrashPoint` 只供隔离测试使用；显式事务根必须和测试安装目标位于同一个 `.tmp/windows-preview-test-<GUID>` 夹具中，测试故障点不会由环境变量触发。生产使用 `.local/windows-preview` 默认位置。

本流程描述旧 Rust Gateway 预览的安装/回滚前置操作：当时需先停止 Bridge Gateway，再从托盘选择“退出应用”；旧版本窗口 X 会隐藏窗口，不保证其 Gateway worker 已退出。当前 Tauri 窗口关闭会结束整个桌面命令宿主，且不运行 Gateway；当前边界见[桌面命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。脚本仍不终止任何进程，也不停止外部 Codex App/CLI/daemon。

## Existing decisions reviewed

- [Windows Rust 预览替换与回滚](2026-12-16-windows-rust-preview-installation.md)：保留旧安装整树摘要、同卷目录交换及显式回滚；本决定补足中断后可重入恢复。
- [Rust 网关及桌面迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：本地预览安装事务不降低完整 Rust 迁移验收要求，也不宣称已退役 Python 客户端运行链。
- [Windows Rust 预览说明](../../../../docs/windows-rust.md)：记录正常退出前置条件、恢复命令和测试专用路径参数。

## Alternatives considered

- 遇到不完整状态一律拒绝并要求用户手动重命名或移动目录：容易让目标目录空缺，并把事务状态机操作交给用户，因此只在记录或摘要无法判定时拒绝。
- 自动删除暂存目录、备份或不匹配目标：可能清除唯一可恢复的安装树或覆盖用户放入的文件，故不采用。
- 回滚时不保存中间状态，只依靠异常处理恢复：进程退出和电源中断不会执行异常处理，不能覆盖实际崩溃窗口。

## Consequences

用户可用同一记录在中断后继续或完成回滚，避免目录交换留下无法启动的空目标；摘要核验、显式恢复与失败关闭保留未知文件供人工检查。状态记录和恢复分支增加了脚本复杂度，恢复仍要求目标目录进程退出且事务记录可读；本流程仅验证 Windows Rust 预览目录，不迁移 Python 用户资料或处理外部 Codex 生命周期。

## Testing

`scripts/test-rust-windows-preview-install.ps1` 在 `.tmp` 隔离安装目录和独立事务目录中，通过子 PowerShell 在初始记录发布后及四个目录移动断点强制退出：安装移动旧目录后、安装放入预览后、回滚移出预览后、回滚恢复旧目录后。测试另覆盖首次安装（无旧目录）的中断安装与回滚、未恢复前拒绝新安装、并发锁拒绝、重复恢复幂等、零字节旧文件、正常安装/回滚、四文件/六文件历史记录回滚兼容及事务 JSON 替换。每个恢复断点都核验摘要或明确的 `aborted` 结果；测试不触碰实际安装目录、用户注册表、Codex 进程或会话。
