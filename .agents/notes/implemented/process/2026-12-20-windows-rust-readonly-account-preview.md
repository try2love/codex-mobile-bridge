# Agent Note: Windows Rust 只读账号行预览替换

Status: implemented

> 历史预览：本记录针对旧版嵌入式 Gateway 账号预览，不代表当前 Tauri。当前桌面账号状态由本机命令读取，不启动或链接 Gateway；架构边界见[Tauri 桌面仅作本机命令宿主](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Rust Gateway 的 `/api/accounts` 只读活动身份切片在上一次 Windows 预览安装之后
才完成。若不重新构建并替换已安装 EXE，用户观察到的程序仍无法显示 CC Switch/
Magpie 当前 profile 的稳定只读行。

## Decision

重新构建当前 `refactor/rust-tauri` 工作树的 Windows x64 Tauri 包，并使用现有
原位事务安装器替换唯一 Bridge 安装目录。只结束/替换 Bridge 自身，不停止 Codex、
Magpie、CC Switch、SSH/WSL 目标或真实会话。安装包仍不包含 Python、Electron 或
`bridge-gatewayd` sidecar；该旧包当时由 Tauri 进程按 UI 显式启动 Gateway，现行桌面已由
[本机命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)取代该服务路径。

## Artifacts

- ZIP SHA-256：`9ee2021398c4b056d6e4af3edd59156c1c43a58a0eafeaa605de7d41d2d7a1a9`
- 事务：`.local/windows-preview/20261220-001830-535/record.json`
- 安装目录：`C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge`

## Alternatives considered

只更新源码或留下独立预览目录不能满足用户的“直接替换已安装版本”要求；因此完成
原位事务并保留上一版备份。为测试账号行而登录或切换真实 Codex/CC Switch 账号会
触碰凭据和会话状态，本轮不进行。

## Consequences

用户当前启动的 Windows EXE 已包含稳定脱敏账号 row 映射：external profile 会
保留 profile/provider/model，切模型不改变摘要 ID，且 `canSwitch`/`canManageDesktop`
仍为 false。该安装仍需要用户登录并让 Codex owner 可核验后才能在 UI 显示真实行；
这不等于账号切换、导入、额度或 CC Switch 实机写入已迁移。

## Testing

- `cargo test --offline --locked -p bridge-gateway`：100 项通过；边界检查和 notes
  门禁通过。
- 安装后 Bridge PID `45904` 存活，窗口启动时 8787 listener 不存在，符合默认不
  自动启动 Gateway 的生命周期；用户可从概览页显式启动。
- 包摘要、六个 payload 文件集和无 Python/sidecar 约束由 Windows 打包/事务脚本
  校验；上一事务仍保留可回滚备份。
