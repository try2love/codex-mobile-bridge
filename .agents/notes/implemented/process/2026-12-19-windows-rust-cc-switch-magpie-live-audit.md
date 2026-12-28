# Agent Note: Windows Rust 预览与 CC Switch/Magpie 现场只读审计

Status: implemented

本篇记录当时 Windows Rust Gateway 预览与 provider 状态的只读现场核验；Gateway 登录、端口与路由事实均为历史。当前 Tauri 桌面不承载 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

需要确认当前已安装 Windows Rust/Tauri 预览与 Magpie、CC Switch 资料的实际状态，同时为授权 Linux 主机 `10.17.24.100` 留下可复核的兼容性切片。该审计不能重启或覆盖 Bridge、Codex、Magpie、CC Switch 进程，不能读取凭据，不能发送 Codex 写 RPC 或改变真实会话。

## Decision

本次只做进程路径、文件摘要、匿名健康接口和只读模型目录 HTTP 探针：

- 安装目录 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge` 的 `Codex Mobile Bridge.exe` PID `32408` 与 `bridge-gatewayd.exe` PID `52760` 仍在运行。文件 SHA-256 分别为 `14e2da176e5a55b69ba5441d6b070db53b912f2f92b9082b93d95af70e8ad0a5` 与 `a86ee3fe71320a53f856fd58c76a8c1deef0c071a27010c4e93fcd030cd9a55a`，与事务 `.local/windows-preview/20261219-081117-354/record.json` 的 payload 摘要一致。
- `GET http://127.0.0.1:8787/api/auth` 返回 HTTP 200，`authStatus=anonymous`、`authenticated=false`、`transport=sse`、`loginStatus.attemptsRemaining=5`。由于仍未登录，未请求 `/api/sessions`、`config/read`、`model/list` 或任何写方法。
- Windows Magpie PID `19232` 监听 `127.0.0.1:3425`。单次 `GET /v1/models` 返回 HTTP 200，JSON `data` 数量为 13；响应正文不落盘，仅记录 SHA-256 `a91941fcaa083bc30780dbfac5895ad80983b3f6bbe3a96c58c1b14df6df65ec`。
- 未观察到 CC Switch 运行进程。只读取 `.cc-switch` 文件元数据：`cc-switch.db` 8,794,112 bytes，`live-state.json` 与 `settings.json` 存在，`codex-catalog-history.json` 为 6 项；没有打印 `codex-login-stash.json`、数据库记录或任何配置值。资料目录存在不等于 CC Switch 当前进程已接管 Codex。
- 使用 `ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=5 root@10.17.24.100` 执行只读 shell。目标报告 Linux 6.8 x86_64；固定 `$HOME/.codex/app-server-control.sock` 不存在，但 `/tmp/codex-daemon-0/` 下仍有 Codex daemon socket。目标 `GET http://127.0.0.1:3425/v1/models` 返回 HTTP 200，JSON `data` 数量为 22；正文不输出，仅记录 SHA-256 `70d4d205851c61de559c2f0967b42b47932077a355fcc3b533fefbeef7d2f364`。

## Existing decisions reviewed

- [Rust 原生模型目录只读兼容 CC Switch 与 Magpie](../architecture/2026-12-17-rust-codex-native-model-catalog.md)：继续要求当前 provider 与 app-server owner 核验后才允许目录读取，不把 Magpie HTTP 端点当作 Gateway 目录成功。
- [Rust SSH helper v4 Magpie 目录只读烟测](2026-12-18-rust-helper-v4-magpie-catalog-smoke.md)：既有 22 模型 helper 直读证据保留；本次远端 HTTP 探针不扩大为 Windows Gateway HostId 端到端验收。
- [Windows Rust 预览替换记录](2026-12-16-windows-rust-preview-installation.md)：安装事务与回滚资料不变，未停止 Codex、Magpie 或真实用户会话。

## Alternatives considered

当时关闭并重新打开 Bridge 可重新验证桌面退出后 Gateway 留存，但本轮遵从“不要重启或覆盖进程”的限制，不执行；该 Gateway 留存/接管路径不适用于当前 Tauri。绕过匿名认证直接调用本机或远端 app-server 会跳过 owner/provider 边界，可能触碰真实会话，也不采用。读取 CC Switch 登录存根或数据库正文可以推断活动账号，但会接触凭据/敏感资料，不采用。

## Consequences

本记录证明：当时已安装 Rust Gateway 预览可提供匿名健康响应；本机与授权远端 Magpie 的只读模型 HTTP 端点均可达，远端返回 22 项模型；Windows 上存在 CC Switch 资料但未观察到运行进程。这些是历史现场事实，不代表当前 Tauri 运行 Gateway。它不证明 Rust Gateway 已通过 Codex owner、登录、HostId 路由或 `config/read`/`model/list` 的真实端到端兼容，也不证明 CC Switch 当前 profile 已生效；当前桌面宿主边界见[Tauri 命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Testing

- PowerShell 进程、安装摘要和匿名 `/api/auth` 只读检查通过。
- 本机 Magpie `/v1/models` 只读检查通过（HTTP 200、13 项）。
- 远端 SSH 严格主机密钥、平台/socket 枚举和 Magpie `/v1/models` 只读检查通过（HTTP 200、22 项）。
- 未运行重启、安装替换、Codex RPC、会话恢复/发送/停止/审批、配置写入或凭据读取。
