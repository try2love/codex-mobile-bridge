# Agent Note: Windows Rust 思考摘要预览原位更新

Status: implemented

本篇记录 2026-12-19 Windows 同进程 Gateway 预览的历史安装与 reasoning smoke；包、进程和匿名 HTTP 结果只适用于当时版本。当前 Tauri 桌面不承载 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Rust 历史分页和完整历史的 reasoning 摘要只读投影已通过工作树测试，但已安装 Windows 预览仍是上一包。用户需要直接观察最新桌面和独立 Gateway，且认证资料中先前的 `autoBlocks` 数组迁移不能因再次替换而回归。

## Decision

使用 `scripts/package-rust-windows.ps1` 构建当前 Rust/Tauri 桌面、`bridge-gatewayd.exe` 和 Linux x64 helper，再用事务安装器原位替换 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`。替换前只停止安装目录下已核验的 Bridge 桌面和 Gateway 进程，不停止 Codex App/CLI、旧 Python adapter 或真实会话。安装后从可见控制台显式启动 Gateway，保留独立资料目录；历史 reasoning 仅通过 `summary_text` 投影，安装验证不登录、不读取账户或会话正文。

最终事务为 `.local/windows-preview/20261219-071333-279/record.json`，状态 `installed`，ZIP SHA-256 为 `5ba42e2c5e11893603b46d35cc00a594fb9bbba015a6ff23e72fea63db2c0f9c`，7 个 payload 摘要由安装器逐项核对并保留旧安装回滚备份。

## Verification

- 安装后的 `Codex Mobile Bridge.exe` PID `44904` 与 `bridge-gatewayd.exe` PID `54828` 均来自核验安装目录。
- 控制台显示“网关运行中”；匿名 `GET http://127.0.0.1:8787/api/auth` 返回 HTTP 200，`authStatus=anonymous`、`authenticated=false`、`loginStatus.attemptsRemaining=5`。
- 前一相同 Rust 二进制事务中退出桌面 PID `404` 后，Gateway PID `40828` 继续运行且 `/api/auth` 仍返回 HTTP 200；重新打开后桌面以 PID `49864` 接管同一 Gateway。最终文档同步包安装后再次确认 7/7 payload 摘要、Gateway HTTP 200 和规范化认证状态。
- 独立 `auth-state.sqlite3` 中 `book.autoBlocks` 仍为规范化对象，未清空 Rust 资料。
- 未提交密码，未发送 `config/read`、`model/list` 或任何真实 Codex 写请求；CC Switch/Magpie Windows Gateway 端到端验收仍等待用户登录和 owner 核验。

## Alternatives considered

只在工作树运行单测而不更新安装版无法让用户观察最新历史协议，因此不采用。为了安装而停止 Codex 或删除认证资料会扩大影响并掩盖生命周期/迁移问题，因此不采用。

## Consequences

当时 Windows 用户可观察到包含完整历史 reasoning 摘要投影和认证状态迁移的 Rust 预览；回滚记录和旧安装仍在工作树事务中。该预览不是当前桌面服务。真实 Codex 历史需要完成 Rust owner 核验后才能在 Gateway 中读取，匿名启动证据不替代登录或 provider 兼容验收。
