# Agent Note: 显式导入旧 WSL 目标

Status: implemented

## Problem

Rust 目标登记与旧 Python `codex-entries/entries.json` 相互隔离是必要边界，但空的 Rust 登记会让已有 WSL Codex 入口无法继续使用。启动时自动扫描或合并旧文件会绕过用户确认、旧文件身份核验和新旧资料并写保护。

## Decision

`bridge-storage` 提供有界的 `read_legacy_wsl_targets`，只投影旧登记中的 `wsl-cli` Codex 行，重新验证 `wsl:<32 位摘要>`、distribution、user、home、label 和 enabled；本机 Codex 行、`windowsHome` 和未知字段不会进入 Rust 目标。读取拒绝链接文件、非普通文件、超大文件、身份竞态、重复标识和不支持的版本，并在 Windows 通过稳定的 `GetFileInformationByHandle` 句柄身份核验文件与目录。

Tauri 提供 `wslLegacyTargetPreview` 和 `wslImportLegacyTargets`。导入前读取旧登记与当前 Rust 登记，用主窗口的可取消原生对话框列明新增目标的标签、用户、发行版和启用状态，转义控制字符。只有明确选择“导入目标”后才获取全局写入门禁和资料锁，再次核对两份登记的全部目标。任一快照变化都要求重新确认。同 ID 且身份一致的目标可重复导入，身份冲突则拒绝。原子写入只涉及 Rust 私有登记。

## Alternatives considered

- **启动时自动导入旧登记** — 用户无法确认迁移边界，也无法把旧文件竞态、备份和回滚证据绑定到一次明确操作，因此拒绝。
- **让页面提交 distribution、user 或 home** — 页面输入不能证明旧 HostId 与运行身份一致，还会重新暴露任意路径和 WSL 命令边界，因此拒绝。
- **读取旧 `windowsHome` 作为 Rust 目标** — 该字段是 Windows 映射路径，不是 Linux Codex 身份；使用它会破坏跨语言 HostId 契约，因此拒绝。

## Consequences

已有旧 WSL 入口可以经过一次可见、可取消、可重复的迁移进入 Rust registry；迁移不会唤醒发行版，也不改变旧资料。当前切片只迁移目标登记，不提供 WSL 账号切换、会话读写或凭据导入；这些能力仍需独立迁移和真实 Windows 验收。

## Verification

- `cargo fmt --all -- --check` 通过。
- `cargo test --locked -p bridge-storage` 通过 66 项；`cargo test --locked -p bridge-desktop -p bridge-storage` 通过 145 项。
- `cargo clippy --locked -p bridge-desktop -p bridge-storage --all-targets -- -D warnings` 通过；Windows x64 `cargo check --locked -p bridge-desktop --target x86_64-pc-windows-msvc` 通过。
- Windows Rust/Tauri 包重建并原位安装，事务 `.local/windows-preview/20261221-153947-672/record.json` 为 `installed`；安装 EXE SHA-256 为 `8bcddf70b444a4fd589d4c60a6539b8cd770d2949e50d5f4a98a39116a43e7ee`，运行 PID `28908`，窗口标题为 `Codex Mobile Bridge`，Bridge listener 数为 `0`。
