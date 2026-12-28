# Agent Note: Windows Rust/Tauri owner gate 预览原位安装

Status: implemented

## Problem

Codex owner gate 与 ZCode 本机链接持久化已加入 Rust/Tauri，但仅构建产物不能证明用户当前安装入口已经包含这些变更。用户要求 Windows 优先观察，同时桌面不得启动 Bridge Gateway、HTTP listener、命名管道或 Unix socket。

## Decision

在不停止 Codex、Codex Gateway、CC Switch、Magpie、SSH/WSL 或真实会话的前提下，只对已核验安装路径的旧 Bridge 进程执行正常替换。使用最新 Windows x64 Rust/Tauri 预览包的事务安装结果，并从固定安装目录显式启动新程序。保留事务中的旧文件回滚副本，不修改生产配置或账号资料。

## Verification

- 安装事务：`.local/windows-preview/20261221-140722-134/record.json`，状态 `installed`。
- 预览清单：`.tmp/rust-preview-current/preview-manifest.json`，版本 `0.1.0`，EXE SHA-256 `d64e813b26e2eec6bcbac5a2cd8cf561b025f940c3719c9ba39c0362d2badc18`。
- 安装后启动 PID `47416`，进程路径为 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge\Codex Mobile Bridge.exe`，窗口标题为 `Codex Mobile Bridge`，进程响应正常。
- 安装 EXE SHA-256 与清单一致；该 Bridge 进程 TCP listener 数为 `0`。

## Alternatives considered

- **只构建不覆盖安装** — 无法验证用户观察到的 owner gate 版本，因此不足以满足 Windows 优先验收。
- **启动旧 Gateway 或兼容 Python 入口** — 违反桌面无 Gateway、无 Python 运行时和新 owner gate fail-closed 约束，因此不采用。

## Consequences

当前 Windows 安装可直接观察最新 Rust/Tauri 首页与本机 owner gate 行为，且桌面自身不提供网络服务。该证据不等同于真实 Codex owner ready、CC Switch/Magpie 端到端兼容、远端助手验收或 Python/Electron 全链路退役；这些仍需独立测试和平台验收。
