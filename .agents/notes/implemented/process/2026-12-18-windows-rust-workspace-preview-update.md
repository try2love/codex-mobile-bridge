# Agent Note: Windows Rust 文本预览构建与原位更新

Status: implemented

本篇记录 2026-12-18 Windows Rust/Tauri Gateway 预览的原位安装与 HTTP 验收；所有 Gateway/listener 与浏览器路由结果均属于当时版本。当前 Tauri 桌面仅作本机命令宿主，不提供 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Rust Gateway 新增了本机 Codex 项目文本预览，但 Windows 已安装预览尚未包含该路由和工作台能力。用户已明确授权替换本地安装以便观察 Windows 行为；替换仍须保留可核验备份，不能中断 Codex App 或其原生 app-server owner。

## Decision

Windows x64 release 包从当前工作树通过 `scripts/package-rust-windows.ps1` 构建。安装前核验 ZIP sidecar 与 7 个 payload SHA-256；沿用事务安装器将旧安装 7 个文件完整备份，并通过新事务 `.local/windows-preview/20261218-182047-060/record.json` 安装。只停止安装目录内的 Rust `Codex Mobile Bridge.exe` 与 `bridge-gatewayd.exe`，不停止 Codex Desktop 持有的 Python adapter、Codex App 或 native runtime。安装后重新启动 Rust 桌面与 Gateway；资料目录仍与旧客户端分离，不复制或修改旧账号、绑定、凭据和配置。

## Alternatives considered

仅生成 ZIP 而不替换安装，可以避免运行中重启，但用户明确要求直接更新已安装 Windows 客户端以观察实现，不能完成该验收。复制到另一套安装目录并行运行也会改用不同入口与状态，不等价于原位预览更新，因此使用已有的可回滚安装事务。

## Consequences

原安装路径现运行包含本机文本预览路由的 Rust/Tauri 版本，旧文件留在事务备份目录。健康检查确认 Gateway 根路由返回 HTTP 200，`/api/auth` 返回匿名未认证状态，`/workbench.js` 返回的脚本包含本次 `downloadable:false` UI 标记。预览包不导入旧账号与认证，因此仍需用户在界面单独配置/登录后才能执行受保护 API。机器上另有 Codex Launcher 调用的旧 Python Desktop adapter PID `47144` 与 Codex native runtime；它不属于 Bridge 安装目录，本次未触碰。该运行时仍证明 Python 接入链未退役。

## Testing

事务安装 7 个新 payload 与 7 个旧 payload 备份摘要均通过；ZIP SHA-256 为 `63d17c18e14ce227e5767c23479e5b075c5278d12e181c55497bf3eb373903a3`。安装进程为 Tauri PID `41272` 与 Gateway PID `27584`，两者映像均在原安装目录。Release 构建、`cargo test --locked --offline -p bridge-gateway`（78 项）、Windows x64 Gateway `cargo check`、Gateway Clippy、Rust 格式和 11 crate 边界检查通过；`tests/workbench-host-files.test.cjs` 6 项通过，`npm run verify-notes` 检查 496 篇笔记通过。已验证真实安装包的根路由、匿名认证状态和 workbench 静态资源；没有设置账户密码、登录、读取真实 Codex 会话或调用真实工作区预览，因此端到端项目文件读取仍待验收。
