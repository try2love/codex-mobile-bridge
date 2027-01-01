# Agent Note: Windows Rust WSL 路由预览安装

Status: implemented

## Problem

WSL 只读路由需要让用户先观察 Windows 预览包中的新 Gateway，同时不能把构建成功误报成真实 Codex/WSL 会话验收，也不能在替换过程中结束外部 Codex 进程。

## Decision

使用 `scripts/package-rust-windows.ps1` 构建当前工作树 Windows x64 预览包，并通过事务安装脚本原位替换已安装 Bridge。安装事务为 `.local/windows-preview/20261218-100208-338/record.json`，状态为 `installed`；新包 ZIP SHA-256 为 `a9ae7cfbce57754518338722c127bf40506a56007f1f574c54f264aee4c851cf`，安装目录中 7 个文件均与事务摘要匹配。安装后 Bridge 与 Gateway 均未启动；没有停止 Codex App、Codex CLI 或任何 WSL 发行版。

本次包包含 Rust WSL 运行发行版扫描、显式目标登记与管理权限门禁。没有启动 Gateway、登录、创建真实 WSL 登记或发送会话请求；`10.17.24.100` 与真实 Codex 会话未在本次安装验证中使用。

## Alternatives considered

只在工作树运行 Gateway 能避免覆盖安装，但不能让用户观察实际安装目录中的新桌面/worker 组合。运行旧安装器或删除整个安装目录可能破坏回滚和用户资料，因此使用带摘要与备份的事务脚本。为启动 worker 而修改 profile 的 `autoStart` 会改变用户配置，故保持原值，仅使用现有私有启动入口。

## Consequences

用户可以直接观察当前安装版本，且回滚记录保留精确旧文件和新文件摘要。合成验证通过，但本机 UI/Gateway 尚未启动；没有通过真实 WSL helper 列表、旧 WSL 数据导入或 Codex owner 验收。预览运行期间不要执行回滚或旧卸载器；如需回滚先从托盘退出 Bridge，再使用同一事务记录。

验证：Windows x64 Release 包构建成功；事务安装完成且 7 项文件摘要匹配。WSL ext4 上 `cargo fmt --all -- --check`、`cargo test --locked --offline -p bridge-codex -p bridge-gateway -p bridge-storage -p bridge-platform`（189 项通过、1 项忽略，另有 Gateway lifecycle 2 项通过）与同四包 `cargo clippy --all-targets ... -- -D warnings` 通过。Python Direct/Codex Desktop 定向回归 160 项通过、7 项平台跳过；Node 客户端导航/WSL 回归 96 项通过；Edge 合成 WSL 烟测 85 项断言通过，0 浏览器错误、0 未预期 API；`npm run verify-notes` 的 493 篇笔记检查通过。真实 WSL helper、Codex owner、CC Switch 当前 profile 与 Magpie 本机/Tauri 链路未在本轮验收。
