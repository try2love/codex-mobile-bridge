# Agent Note: Windows Rust WSL 会话读取与账号预检预览安装

Status: implemented

## Problem

Windows Tauri 新增已登记 WSL Codex 会话/分页历史只读读取和账号切换只读预检后，需要将确切构建部署到用户现有 Rust/Tauri 安装以便观察。安装不能调用真实 WSL helper、触碰 Codex 会话或暗示账号切换已实现。

## Decision

使用现有 Rust Windows x64 ZIP 及事务安装器更新 `%LOCALAPPDATA%\Programs\Codex Mobile Bridge`。仅核验并关闭同一安装目录的 Bridge PID；不停止 Codex、CC Switch、Magpie、SSH、WSL 或真实会话。安装后启动相同路径的 EXE，并按事务清单核对摘要、窗口标题、主窗口句柄、响应状态与 Bridge 自身 listener 数。

## Alternatives considered

- **只构建 ZIP、不替换本地版本** — 用户无法观察当前安装版，且不符合已授权的本地替换测试方式，因此不采用。
- **为验收点击 WSL 会话读取或账号切换** — 会触发真实 WSL helper/会话数据访问，或对账号写入造成错误预期；本次只做进程与 package verification，不执行这些操作。

## Consequences

当前安装目录运行的是 Rust/Tauri 预览，窗口退出仍会结束整个桌面进程且无 Gateway listener。包只证明部署了 WSL 只读 UI/action 与只读账号 admission boundary，不证明真实 WSL helper/会话、CC Switch/Magpie owner/provider 兼容或账号切换。Python/Electron 运行链仍未整体退役。

## Verification

- 事务 `.local/windows-preview/20261221-184837-422/record.json` 为 `installed`，六个 payload 均通过事务清单校验。
- ZIP SHA-256 为 `f58f5474cce03634bf03c7b0f7ae5381c4ef23fb29863989a3593be88bbf5ffb`；安装 EXE SHA-256 为 `97e93b25ac59cbd06e395ef4c15012e53686d56864c409be4dd733f1f90dcbc3`。
- 安装后 PID `12912`，可执行路径精确匹配安装目录，窗口标题为 `Codex Mobile Bridge`，响应正常，主窗口句柄非零，TCP listener 数为 `0`。
- `cargo test --locked --workspace`：512 passed、3 ignored；`cargo test --locked -p bridge-desktop -p bridge-storage -p bridge-transport`：178 passed；严格 Clippy、fmt、13-package Rust boundary、`npm run test:desktop`（2559 passed、10 skipped）与 `npm run verify-notes`（618 notes）通过。
- Windows WSL/legacy-target/account-preflight focused Node tests 17/17 通过。Linux Debian WSL/ext4 中此前 `bridge-cli` unit/PTy tests 9/9、release build 和 strict Clippy 通过；该 CLI 不是本次 Windows 安装内容。
- 未运行真实 WSL helper、真实会话、真实 Codex owner/account/preflight、CC Switch/Magpie 联调或 Python runtime retirement acceptance。
