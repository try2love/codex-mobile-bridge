# Agent Note: Windows Tauri WSL CLI 环境只读发现

Status: implemented

## Problem

旧 Python `cliAccess` 会从 WSL 注册表列出 Codex/Claude CLI 环境。Windows Rust/Tauri 已有受校验的 `wsl-targets.json` 和被动运行发行版探测，但尚未提供兼容的环境列表 action；直接复用旧 worker 会重新引入 Python、动态脚本和账号凭据路径。

## Decision

新增 `cliAccess({action:"wslAccounts",provider:"codex",operation:"environments"})` 只读分支。Rust 仅读取自己的 `WslTargetRegistry`，将 Codex `codexHome` 映射为兼容字段 `configDir`，并调用 `wsl.exe --list --running --quiet` 获取已运行发行版；该命令不执行发行版内程序、不唤醒停止的 WSL。运行状态探测失败时每个环境的 `running` 返回 `null`，不猜测为停止或可用。Claude WSL 注册表、账号读取、模型查询和任何写操作继续明确拒绝。

## Verification

- 请求字段严格限制为 `action`、`provider`、`operation`，只接受上述环境发现三元组；未知字段、非环境操作、Claude provider 和写入请求失败关闭。
- 返回保持 `{provider,environments}` 合同，每行包含 `id`、`distribution`、`user`、`configDir`、`label`、`enabled`、`running`，不包含凭据或 worker 输出。
- Rust 单测覆盖运行状态匹配、运行状态未知、身份字段保留及非法请求拒绝；现有 WSL 目标校验仍要求登记 ID 与 distribution/user/configDir 一致。
- Tauri adapter 的两份资源副本保持一致，并由 Node 回归确认只提交固定 action/provider/operation 三元组；Windows 原位安装验证见 `process/2026-12-21-windows-rust-wsl-cli-preview.md`。本切片未启动或修改任何真实 WSL 发行版。

## Alternatives considered

- **调用 Python `wsl_account_worker`** — 会恢复已退役的 Python 运行时和动态源码注入，不符合 Rust-only 迁移边界。
- **仅返回已登记目标而不探测运行状态** — 丢失旧 UI 的 `running` 语义；使用系统级 `--list --running --quiet` 可以保持被动读取且不会唤醒发行版。
- **在桌面端实现 WSL 账号切换** — 需要凭据、重启和未确认操作恢复，超出当前只读 owner/写入门禁范围，继续留待独立迁移。

## Consequences

Windows Tauri 的 Rust action 可以安全返回已登记的 Codex WSL 环境，并能区分已运行、未运行和状态未知；当前 cli-only 页面不挂载旧 WSL 账号管理页，因此该只读 action 尚未成为可见桌面控件。WSL 账号管理仍未迁移，不能据此宣称 WSL 全能力或 Python 运行链已退役。
