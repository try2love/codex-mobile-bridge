# Agent Note: Rust/Tauri 默认入口与 cli-only UI 防回退

Status: implemented

## Problem

桌面运行时已经移除 Bridge 自有 Gateway，但 npm 默认开发入口、说明文档和
旧的前端懒加载仍可能把用户引回 Electron/Python、Cloud 或应用内更新路径。
这会造成“桌面退出是否留下服务”和“Rust 桌面是否调用旧 Gateway API”的语义混淆，
也会让未迁移能力看起来像已支持。

## Decision

`npm run desktop` 与 `npm run desktop:rust` 统一启动 `bridge-desktop`；旧 Electron
开发入口明确命名为 `desktop:legacy`。Windows、Linux 桌面预览和 Linux CLI 打包
分别提供 `build:windows:rust`、`build:linux:rust` 和 `build:cli:linux`，正式
Electron/Python 构建命令暂时保留，直到剩余消费者逐项迁移。

Rust/Tauri 的 `cli-only` 页面按[复用原版桌面界面](../simplification/2026-12-22-rust-tauri-restore-original-desktop-ui.md)适配原有控件，服务专属操作由本机命令宿主拒绝。
原版更新页的版本查询、跳过、下载与缓存由[桌面签名下载](2026-12-25-rust-tauri-signed-downloads.md)接管，安装入口保持关闭。Windows 安装脚本的进程占用错误改为说明“关闭桌面程序”，
不再暗示桌面存在可停止的 Gateway。Tauri 窗口与产品名统一为 Codex Mobile Bridge。

## Alternatives considered

直接删除 Electron/Python 构建和 controller 会破坏尚未迁移的 Claude、DeepSeek、
ZCode、Antigravity、账户、WSL 与旧更新消费者；把 `build:windows` 立即改成 Rust
也会让现有签名/发布流程误处理不同格式的 preview manifest。因此只切换开发默认
入口，保留带 legacy 语义的正式旧链，并以独立 Rust 包和安装事务验证。

## Consequences

Windows 开发者默认观察到 Tauri 桌面，关闭窗口即整个桌面进程退出，不启动本机
Gateway、监听 HTTP 或创建 Bridge 管理 socket。需要手机/Web 服务时必须使用 Linux
`bridge-cli`；它仍是唯一在交互控制台退出后保持服务的入口。未迁移的旧功能仍只能
通过 legacy Electron/Python 链运行，不能从 Rust UI 隐式调用；Codex 只读身份与本机
基础 Profile 是已单独迁移的窄切片。

## Verification

- `node --test tests/desktop.test.cjs tests/accounts-ui.test.cjs tests/rust-account-identity-ui.test.cjs`：204 项通过，
  包含 cli-only 不查询 Cloud/旧更新服务的回归。
- `cargo test --offline -p bridge-desktop -p bridge-cli`：12 项通过。
- `node scripts/check-rust-boundaries.cjs`：11 个 workspace crate 通过。
- `node --check desktop/shell/renderer.js`、JSON 解析和 `git diff --check` 通过。
- `npm run build:windows:rust`：Windows x64 预览 ZIP 构建成功；打包脚本使用内置 .NET SHA-256，
  不依赖受限 PowerShell 会话中的 `Get-FileHash`。
- `scripts/test-rust-windows-preview-install.ps1`：隔离安装、崩溃恢复、幂等和回滚通过。
- Windows 现场证据对应此前预览包；该源码更新后的新包仍需安装与现场观察。
- 正式签名、自动更新、macOS 安装包和剩余 Python 消费者仍未退役，按后续垂直切片
  单独验收。
