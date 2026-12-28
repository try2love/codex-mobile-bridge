# Agent Note: Windows Rust ZCode 预览原位更新

Status: implemented

## Problem

Rust/Tauri 代码已新增 ZCode 官方 HTTP、Relay、bootstrap、只读 RPC、Windows DPAPI 文件状态和登录回执基础。用户要求优先观察 Windows，并允许直接替换已安装版本；仅编译 ZIP 不能证明当前安装程序已更新，也不能把安装成功误报成真实 ZCode 账号或 Relay 验收。

## Decision

使用 Rust Windows 预览打包入口生成 x64 ZIP，在工作区 `.tmp/windows-rust-install-20261222-01` 解压并检查 `preview-manifest.json`，仅停止精确安装路径 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge\Codex Mobile Bridge.exe` 的 Bridge 进程，再调用事务安装脚本原位替换。未停止 Codex、Magpie、CC Switch、ZCode 或其他进程，未访问真实凭据、ZCode 服务或聊天会话。

本次又原位更新 Windows x64 Rust 预览。候选 ZIP SHA-256 为 `e846ebca0a2fb984416be63456d2b332a6264009842bbc7531c6c680a7df2291`，manifest v6 中产品版本 `2.2.3`、bundle identifier `io.github.try2love.codexmobilebridge`、helper 版本 `0.1.0`；安装事务 `.local/windows-preview/20261222-102956-676/record.json` 状态为 `installed`。当前安装 EXE SHA-256 为 `1e079c1cddfa499c271e129da5b534213aabae8056bfbd5b92f4dab84c0eba7c`，与候选 manifest 和事务清单完全一致；被替换的旧包保留在该事务 rollback 目录。Bridge 进程 PID 为 `37220`，窗口标题 `Codex Mobile Bridge`，窗口句柄非零，未监听 TCP。

本次包包含 Rust 桌面 EXE 与 Linux x64 Rust remote helper，不包含 Python Gateway、Electron main/preload 或 Bridge 管理 socket。安装包包含 Windows incognito 登录窗、remote-only completion capability 和 DPAPI guarded publish；pending 登录时 Connect/SaveLink/Cancel/completion 经共享写门禁串行化。当前安装程序的 EXE 资源字符串未发现原 Gateway banner。此次未启动 ZCode 登录、不读取旧登录密文、不连接官方 Relay，也未操作 CC Switch、Magpie 或用户会话。

后续继续补齐原版 ZCode 面板 API 兼容及安全清除路径，并再次原位更新：事务 `.local/windows-preview/20261222-231527-167/record.json`，产品版本 `2.2.3`，EXE SHA-256 `3ea038d1129193592774e5844885ae73b222022f776da2cd1d4a5c3f48dc07d2`。最终进程 PID `40276` 可见、标题为“Codex 手机网关”、客户区 `1100×850`、响应正常、自身无 TCP listener；独立旧 Gateway 进程未停止。此包保留原版 ZCode 面板布局，typed Rust compatibility actions 从本机用户明确点击后才执行。此次只做安装/窗口 smoke，不触发 ZCode 登录、Forget、Relay、CC Switch/Magpie provider 操作或真实用户会话。

随后将原客户端页的只读 installed-client projection（Codex/Claude/DeepSeek 安全安装清单）纳入包并再次原位更新：事务 `.local/windows-preview/20261222-235815-259/record.json`，EXE SHA-256 `24811e9e90c709ca39845dfa80e65516dbb10d5b03e765b7591dc6ff90b73c47`。进程 PID `45608` 可见、标题“Codex 手机网关”、客户区 `1100×850`、响应正常、自身无 TCP listener。没有启动任何客户端、读取账号/凭据/历史或触发 Gateway 写操作。

## Alternatives considered

- **只生成 ZIP，不替换安装版本** — 可避免退出进程，但用户无法观察当前桌面；与已授权的 Windows 原位测试目标不符。
- **停止所有 Codex/相关 provider 进程后替换** — 可能中断真实会话并扩大影响面；本次只允许停止精确安装路径的 Bridge 进程，因此拒绝。
- **将安装成功当作 ZCode 功能验收** — 安装事务、窗口响应和无 listener 只能证明包生命周期；不能证明官方登录、Relay owner、工作区或真实会话，故保留这些缺口。

## Consequences

用户现在可以直接观察包含 Tauri ZCode 登录纵向切片的 Windows 预览；截图中的 Gateway 提示已从源码、嵌入页面与当前安装 EXE 移除，旧安装可按事务记录回滚。桌面仍不运行 Gateway，退出即结束 Bridge 进程；本次更新不改变用户 Codex、Magpie、CC Switch 或 ZCode 会话。正式 release workflow、自动更新、真实 ZCode 登录/Relay 与三平台验收仍未完成。

## Verification

- `npm run build:windows` 完成 Rust release 编译和 ZIP 生成；ZIP checksum、manifest v6 产品身份与 EXE hash 均核验通过。
- 安装脚本事务 `.local/windows-preview/20261222-102956-676/record.json` 为 `installed`；已安装 EXE hash 与事务记录一致，重启后的 PID `37220` 窗口句柄非零且无 TCP listener。
- `cargo test --locked --offline -p bridge-zcode -p bridge-storage -p bridge-desktop`：253 项通过；严格 Clippy、`cargo fmt --all -- --check` 与 Windows x64 MSVC target check 通过。
- `node --test tests/rust-tauri-zcode-login-ui.test.cjs tests/rust-tauri-zcode-official-ui.test.cjs tests/rust-client-install-ui.test.cjs tests/desktop.test.cjs`：146 项通过；`npm run verify-notes` 636 篇通过，`git diff --check` 通过。
- 不连接真实官网或 Relay，不代表 OAuth exchange、账号迁移、CC Switch/Magpie provider 切换兼容或三平台功能对等已经验收。
- 后续测试：Rust `bridge-storage` 82 项、`bridge-desktop` 102 项，strict Clippy/format 通过；前端 desktop/原版 Tauri UI/ZCode bridge 123 项通过；笔记 verify-notes 通过。全套 frontend 仍有独立 timeline-pagination 3 项失败见 UI 恢复记录；不因本次安装结果更改该限制。
