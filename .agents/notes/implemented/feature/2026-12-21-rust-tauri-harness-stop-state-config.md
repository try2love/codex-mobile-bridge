# Agent Note: Tauri DeepSeek Harness 停止态配置

Status: implemented

## Problem

旧桌面 Harness 面板包含启动、停止、打开和配置操作；照搬生命周期会把 Python/Gateway 进程管理重新带入 Tauri。配置保存必须独立判断停止状态。沿用旧进程记录可能把过期的运行状态当作新的写权限。

## Decision

Tauri `harness` 配置操作包括 `status`、`detect` 和 `save`。`detect` 查找常见安装路径或 PATH 中的原生程序和 Windows 官方 npm 入口，不启动它。`save` 只接受 `executable`、`workspace`、`home` 三个字段；`HarnessConfigStore` 校验文件/目录类型、规范化路径并原子写入新 Rust 资料根。旧 `harness.json` 仅在新配置不存在时一次性导入这三个字段，记录源摘要并保留原文件；没有迁移 Harness 账号、凭据或进程状态。

运行态必须 fail closed。Windows 对保存/检测到的精确可执行映像使用 `bridge-platform::snapshot_processes_for_executable` 只读检查进程；只有完整成功且没有匹配进程才返回 `stopped` 并允许保存。匹配进程返回 `running`；路径无效、进程身份不可核验或快照失败返回 `unknown`，后端拒绝保存。macOS 与 Linux 当前没有对应的进程身份快照，状态保持 `unknown` 且保存失败，不把“未检查”投影为停止。Tauri 页面在未知状态下仍允许选择或输入候选程序以重新检查，但保存保持禁用。

原版面板通过原生路径选择器设置程序和目录。Windows 的单独启动、打开和停止由[官方 Web 生命周期](2026-12-28-tauri-harness-web.md)约束。Bridge 退出按[本机命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)结束整个 Tauri 程序。

## Alternatives considered

- **复刻旧 Harness lifecycle** — 缺少新 Rust owner/runtime，会猜测进程归属并可能误停用户实例；拒绝。
- **把 UI 的停止态提示当作授权** — 页面可被绕过，且进程状态可能变化；拒绝在后端省略精确进程核验。
- **无法检查时假定停止** — 会允许活跃 Harness 配置变更；Windows 以外当前明确返回未知并拒绝写入。
- **委托旧 Python/Gateway** — 恢复桌面 Gateway 并违反新客户端不得由旧运行时代办；拒绝。

## Consequences

- Windows 已有 Harness 的安装路径、工作区和 home 可通过 Rust 直接保存。运行中的外部实例只显示状态。
- Windows 检查失败时 UI 允许改选候选路径，但保存仍由 Rust 端拒绝；路径选择通过 Tauri 原生文件/文件夹对话框完成。
- macOS 和 Linux 的配置写入等待本机进程身份核验。Linux CLI 通过[插件绑定](2026-10-28-dsh-generic-plugin-binding.md)单独获得经用户确认的访问权限。
- 进程代次与退出清理归本次启动的原生宿主管理。停止态快照仅用于配置保护。

## Verification

- `cargo test --offline --locked -p bridge-storage`：66 passed，覆盖默认值、严格坏配置、路径校验、原子保存和一次性窄迁移。
- `cargo test --offline --locked -p bridge-desktop harness_commands_only_read_detect_and_save_stopped_configuration`：1 passed；覆盖状态、探测、Windows 精确停止态保存、未知写入拒绝及旧生命周期拒绝。
- `node --test tests/rust-tauri-harness-settings-ui.test.cjs tests/harness-ui.test.cjs tests/desktop.test.cjs`：129 passed；覆盖 Tauri 页、仅三字段 payload、文件/目录选择、未知/运行态保护和失败草稿。
- `node scripts/check-rust-boundaries.cjs`：12 workspace crates 通过；桌面仍不链接 Gateway 或 Bridge IPC。真实安装的 Harness 与 macOS/Linux 进程核验尚未验收。
- 最终 Windows x64 Tauri 预览通过现有事务脚本原位替换；安装记录为 `.local/windows-preview/20261221-094314-675/record.json`。ZIP SHA-256 `dd42910ae3b708a49d9ff00cc0b127280fc17e0a71fd4026ccba561abd2ca29d`，已安装 EXE SHA-256 `17a2b2a5ca5c9221519a9ae24011bf6d8bbe59fd7109916ddad7f07a9b3b887e`；核验六项 payload 后启动 PID `6776`，Bridge TCP listener 数为 0。该 EXE 正常关闭窗口后进程退出，唯一直属 WebView2 child 一并消失；随后重开 PID `45260` 并复核 listener 仍为 0。桌面自动化工具未能枚举 Native 窗口，因此这里只证明安装、进程、退出和端口状态，不能视为可视化界面验收。

## Related decisions

- [Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)定义桌面退出与 Gateway/IPC 边界。
- [Tauri Claude CLI 会话显式控制](2026-12-20-rust-tauri-claude-cli-session-control.md)提供 provider 子进程所有权、进程代次与退出清理的后续实现约束；本篇不预先扩张 Harness 生命周期。
