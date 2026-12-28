# Agent Note: Windows Rust 客户端安装清单预览原位更新

Status: implemented

## Problem

Windows Tauri 新增了只读常见路径安装清单，但用户当前运行的 Rust 预览尚未包含它。用户已明确允许原位替换 Windows 安装以观察 Rust 进展；需验证精确包和可恢复事务，避免把编译成功误作已安装或真实 UI 验收。

## Decision

使用 `scripts/package-rust-windows.ps1` 构建 Windows x64 Rust/Tauri 预览。ZIP 摘要为 `0b73f33f5057e2c18986400ec3c3711d501067d69bed023a1f49abc692d4e12f`，内部版本 `0.1.0`，EXE SHA-256 `5d323a2d74ac04b0501bab21a444fcf0f52f684e9fa1b4f1d52b846f2e36bcf4`。先运行 `scripts/test-rust-windows-preview-install.ps1`，隔离测试验证安装、故障恢复、幂等和回滚，再通过 `scripts/install-rust-windows-preview.ps1 -Action Install` 更新精确安装目录 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`。

更新前核对运行进程 PID `8232` 的映像路径和 SHA-256 `6054e52d020d44e185a7838e862eed963a7251725a5b82d6c9989ea2f92d70b6`，确认无 TCP listener，并通过正常窗口关闭退出；没有强制终止。安装事务 `.local/windows-preview/20261222-053914-761/record.json` 状态为 `installed`，旧安装备份摘要与其 previous-file manifest 一致。新 EXE 随后以 PID `6756` 启动，路径和文件摘要与预览清单一致，窗口标题为 `Codex Mobile Bridge`，窗口句柄非零，TCP listener 为 0。

此包是本地 Rust 预览，不是签名正式安装器，不改变正式 Windows release/update 工作流。安装清单测试只使用 synthetic roots；没有扫描真实用户安装路径或读取注册表、进程、账号、配置、凭据、会话/历史，也没有操作 Codex、Magpie、CC Switch 或 ZCode 会话。Native UI 自动化接口返回 `codex app-server exited before returning response 1`，所以未作截图级菜单或安装清单视觉验收；真实 Tauri 页面是否展示目标卡片仍需用户观察。

本次安装接续[Windows Rust 安装清单架构决定](../architecture/2026-12-22-rust-tauri-windows-client-install-snapshot.md)与[Windows 预览 artifact 工作流](2026-12-22-windows-rust-preview-artifact-workflow.md)，不替代[ZCode Rust 登录回执合同](../architecture/2026-12-22-rust-zcode-login-receipt-guard.md)的真实账号验收，也不改变[桌面命令宿主边界](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Alternatives considered

- **只构建 ZIP、不替换安装** — 可避免关闭 Bridge，但不能让用户在现有 Windows 桌面直接观察本次迁移，因此与已授权的原位测试目标不符。
- **强制结束所有相关客户端进程** — 可能影响用户 Codex、Magpie、CC Switch 或 ZCode 会话；只正常关闭已核验安装路径中的 Bridge 主窗口，其他进程保持不变。
- **将窗口句柄非零等同于视觉验收** — 只能证明进程创建了窗口，不能证明具体内容正确；Native UI automation 不可用，因此保留明确的截图验收缺口。

## Consequences

用户现在可直接观察安装后的 Rust/Tauri Windows 预览，并可从事务记录恢复旧安装。桌面仍不运行 Gateway；旧安装仅在事务备份中保留，新的安装清单不会启动客户端或读取账号资料。代价是签名发布链、真实安装目录发现覆盖、截图级视觉检查及 macOS/Linux 桌面验收仍未完成。

## Verification

- `scripts/package-rust-windows.ps1` 完成 Windows x64 release 构建与 ZIP 打包；sidecar ZIP 摘要与独立 SHA-256 计算一致，内部清单声明 6 个 payload 文件。
- `scripts/test-rust-windows-preview-install.ps1` 的隔离安装、故障恢复、幂等和回滚通过；真实安装事务的 preview/previous EXE 摘要分别匹配安装包与旧安装清单。
- `cargo test --locked --offline -p bridge-zcode -p bridge-platform -p bridge-desktop`：199 项通过、8 项忽略；三 crate strict Clippy、全工作区 `cargo fmt --all -- --check`、Windows MSVC tests target check 和 13-package Rust boundary check 通过。
- `node --test tests/rust-client-install-ui.test.cjs tests/desktop.test.cjs`：125 项通过；`npm run verify-notes`：630 篇笔记、归档与相对链接通过。
- Linux ext4 定向 `bridge-platform verified_file::tests` 2 项及 `bridge-desktop zcode_mid::tests` 6 项通过。完整 Linux ZCode suite 仍有一项未修改的 Relay 50 ms timing fixture 在单独重跑中返回 `Timeout` 而非预期 `Kicked`，不据定向结果宣称其完整 suite 通过。
