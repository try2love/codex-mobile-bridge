# Agent Note: Windows Rust Git API 预览替换与退出验收

Status: implemented

本篇安装和 HTTP smoke 记录的是当时 Tauri 内嵌 Gateway 的历史预览。当前 Tauri 桌面不运行 Gateway、不监听 HTTP；Rust Gateway 服务仅由 Linux `bridge-cli` 提供，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。保留原有包摘要和现场事实，不作为当前桌面生命周期证据。

## Problem

本机 Rust Git 状态/差异与 health 路由测试通过后，当时把工作树构建结果安装到 Windows 预览目录，验证启动的是同一份 Tauri/Rust 客户端，并按用户要求确认该预览退出会结束整个程序和 HTTP listener。本篇不是当前 Tauri 桌面仍运行 HTTP Gateway 的依据。

## Decision

本段记录当时继续使用 Windows x64 Cargo/Tauri Release 包和事务安装器，仅替换 Codex Mobile Bridge 安装目录。包与安装脚本校验清单、文件摘要并保留完整旧安装回滚副本；不停止或控制 Codex、CC Switch、Magpie、SSH/WSL 目标或真实会话。该预览仅在 Bridge 提供 listener 时，通过主窗口退出事件优雅停止 Bridge 自身及同进程 Gateway；当前 Tauri 不再提供该 Gateway。

当时桌面 HTTP Gateway 服务 Web/手机兼容 API，由 Tauri 进程内持有；本机 Gateway 管理不使用命名管道或 Unix socket。该 HTTP 能力已从当前桌面移除。该安装包不含独立 Gateway worker、Python runtime 或 Electron sidecar；Linux `bridge-cli` 的独立服务生命周期不受该历史桌面更新影响。

## Artifacts

- ZIP SHA-256：`daf7b96ff0230f83b9de00c0f479ea3ff219b1a9ecee6bbe55ab37f8da8ef229`
- Tauri EXE SHA-256：`847a3d241fde3a14b3a24b62097d8621af6dad3bf4e910ea50097ea1c5ae7738`
- 安装事务：`.local/windows-preview/20261220-011623-402/record.json`
- 安装目录：`C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`
- 事务保留替换前完整安装；新安装 6 个 payload 与事务摘要匹配，不含旧运行时 sidecar。

## Testing

- `cargo test --offline --locked -p bridge-gateway`：103 个单元测试和 2 个生命周期测试通过；涵盖 health Host/Origin/cross-site/peer 拒绝、Git 路由认证/session cwd/路径遍历/无效 cwd 及 Git adapter 临时仓库。
- `bash scripts/cargo-linux.sh test --offline --locked --workspace`：Debian ext4 Cargo 缓存中的完整 workspace 测试通过；Linux CLI PTY 测试确认 Ctrl+C/终端退出保留服务、交互内确认停止。
- `bash scripts/cargo-linux.sh clippy --offline --locked --workspace --all-targets -- -D warnings -A dead_code -A clippy::collapsible_if` 通过。未豁免这两类既有 lint 的严格运行在 `rust/codex/src/catalog.rs` 报告两个 `collapsible_if`；本机 Git 切片自身的 `needless_borrow` 已修复。
- `cargo fmt --all -- --check`、`node scripts/check-rust-boundaries.cjs`（11 个 crate）、`npm run verify-notes` 与 `npm run test:desktop` 通过；前端 2,429 项通过、9 项跳过。
- `scripts/package-rust-windows.ps1` 完成 Windows x64 Release 构建；`scripts/test-rust-windows-preview-install.ps1` 隔离安装、崩溃恢复、幂等和回滚测试通过。
- 当时安装后通过桌面 UI 启动 Gateway，listener PID `8024` 与 Tauri PID 一致；仅监听 loopback，未登录 `/api/health` 返回 HTTP 200 和当时的 instanceId。通过窗口关闭请求后，Bridge 进程退出且 8787 listener 释放；随后重新打开新版供用户观察，Gateway 未自动启动。该现场结果是历史 smoke，不代表当前桌面提供 Gateway。

## Alternatives considered

只生成 ZIP 或将包放入单独预览目录不能验证当前安装入口，拒绝。强制结束 Bridge 来释放端口会跳过正常 shutdown，故使用主窗口正常关闭并核验 listener；不因更新而停止 Codex 或其他助手。

## Consequences

当时 Windows 安装目录已切换到事务记录对应的 Rust/Tauri EXE，可直接观察。该预览在桌面进程未启动时没有 Bridge Gateway；显式启动后 listener 与 Tauri PID 相同；关窗后 Gateway 和桌面一起退出。当前 Tauri 桌面仅作本机命令宿主；Linux CLI 仍是唯一在交互终端退出后继续提供网关服务的入口。

## Limits

本轮未登录新 Gateway，也未通过真实已核验 Codex owner 调用 `config/read`/`model/list`。Rust 单测覆盖 CC Switch 与 Magpie profile/provider/model 映射，但当前 Windows 安装上的 CC Switch/Magpie Gateway 端到端目录访问仍未验收；未设置测试密码、读取凭据或绕过 401。远端 v5 helper Magpie 限制见[实机烟测记录](2026-12-20-rust-helper-magpie-v5-live-smoke.md)，Windows 登录与 Codex owner 边界见[认证边界记录](2026-12-20-windows-rust-real-codex-catalog-auth-boundary.md)。macOS 与 Linux 原生桌面验收仍未完成。

## Related decisions

- [当前 Tauri 桌面命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)
- [历史桌面同进程 Gateway 决定](../architecture/2026-12-19-rust-desktop-embedded-gateway.md)
- [Linux CLI 服务控制与历史桌面退出决定](../architecture/2026-12-19-rust-desktop-exit-and-socketless-cli-service.md)
- [Rust 本机工作区 Git 状态与差异读取](../feature/2026-12-20-rust-local-git-status-and-diff.md)
- [完整 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)
