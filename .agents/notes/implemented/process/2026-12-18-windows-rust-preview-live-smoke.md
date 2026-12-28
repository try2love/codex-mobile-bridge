# Agent Note: Windows Rust 预览当前包安装与启动烟测

Status: implemented

本篇记录 2026-12-18 的 Windows Rust/Tauri + Gateway 预览安装和现场 smoke；包、HTTP、Gateway 与 Python adapter 进程事实均是当时结果。当前 Tauri 桌面仅作本机命令宿主、不承载 Gateway；Linux `bridge-cli` 是唯一服务入口，见[当前桌面宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

上一个 Windows Rust 预览包安装后尚未启动，且随后有会影响 Rust Gateway 与共享网页的源码改动。旧安装记录、打包结果或测试夹具不能证明当前工作树修改已进入 Windows 安装包，也不能证明新安装仍能启动桌面和后台 Gateway。

## Decision

Windows x64 预览通过 `scripts/package-rust-windows.ps1` 从当前工作树完整构建桌面和独立 Gateway，再校验 ZIP 摘要并解包到新的工作树 `.tmp` 目录。安装沿用事务脚本，将旧安装逐文件备份到新的 `.local/windows-preview/<ID>`，不关闭 Codex App/CLI，不迁移或覆盖旧版资料目录。安装后显式启动当前用户安装目录中的 Tauri 控制台，在界面内启动 Gateway，再以本机只读 HTTP 请求确认 Web 静态入口，并确认未认证的 API 请求仍受 Gateway 身份验证保护。

最新事务为 `.local/windows-preview/20261218-160207-598/record.json`，新包 ZIP SHA-256 为 `dde8c9eb35585e5037d6b4e997085425eedd831acb378b57953cff60771d727a`。事务记录的 7 个 Rust 桌面/Gateway/resource payload 与安装目录逐项匹配；7 个旧安装 payload 与 `previous-installation` 备份也逐项匹配。桌面文件版本为 `0.1.0`。桌面窗口标题为 `Bridge Rust`；用户界面记录 Gateway 已在端口 `8787` 启动，`GET /` 返回 `200 text/html`，实际页面载荷为 47,910 字节，未认证的 `GET /api/status` 返回 `401`。当前安装目录中的 `Codex Mobile Bridge.exe` 与 `bridge-gatewayd.exe` 是 Rust 进程，但本机后续进程审计发现独立的旧 Python Desktop adapter 仍在运行：`%USERPROFILE%\.codex\bridge-desktop-runtime\records\active.json` 记录 adapter PID `47144` 为受管 bundle 下的 `codex-mobile-gateway.exe`，同一记录的 native runtime PID `11192` 为 `codex.exe`，其父进程是私有 `codex-launcher.exe`。它不是 Rust 预览的子进程，却是旧 Python Codex Desktop 接入链的真实活动实例；本次没有停止它，以免中断 Codex 持有的原生运行时。因此此前“未发现 Bridge Python 运行时”仅证明安装目录没有 Python payload，不能证明本机旧 Python 接入链已退出或全客户端 Python 运行链已退役。

## Alternatives considered

复用早间构建并安装的 ZIP 更快，但它早于本轮 Rust API、时间线与 Web 能力门禁改动，不能验收当前源码，因此先保留其副本，再执行完整 Windows x64 构建并生成新归档。通过 Windows Gateway 测试真实 CC Switch/Magpie 会话需要预览登录、已核验的 Codex app-server owner 与活动 provider 配置；当前 owner 预检仍失败，CC Switch 活动配置未发现，因此不伪造登录、切换 profile、恢复线程或发送模型请求。

## Consequences

当时安装的 Rust/Tauri 桌面与 Gateway 预览有 Windows MSVC release 构建和原位事务安装证据，旧安装保留在回滚备份中；该安装状态不是当前客户端状态。代价是预览使用独立 Rust 资料目录，旧版账号、绑定与认证不导入；当时的真实 Codex 会话、Windows Gateway HostId 到 Magpie 的端到端路径、CC Switch 实机和无 Python 环境均未验收，Python 客户端运行链尚未退役。已安装的 Linux x64 v4 helper SHA-256 与此前授权 SSH 主机只读 Magpie smoke 完全一致，但 helper 直连证据不替代 Gateway HTTP 兼容性；当前桌面不提供该 HTTP 路径。

## Testing

- Windows `cargo build --locked --release -p bridge-desktop -p bridge-control` 完成，预览 ZIP 与 sidecar SHA-256 匹配；事务安装后新文件及旧版备份均通过 SHA-256 核验。
- 可见 Tauri 界面确认 Gateway 运行，监听端口为 `8787`；本机 Web 根路由返回 HTTP 200。
- 前端：完整 Node 测试套件 2,430 项中 2,421 项通过、9 项按条件跳过、0 项失败。CLI UI 另有 16 项定向测试，覆盖旧 Python CLI 缓存仍只读，以及 Rust CLI 只按服务端显式能力启用控件。Windows Harmony 资源回归 1 项通过。
- Python Direct 退役契约与 WSL 边界：`tests.test_cli_bridge_integration`、`tests.test_wsl_entries` 共 16 项通过，确认旧 HTTP 连接/写入 fail closed，WSL 旧聊天连接代码已删除并保留账号事务保护。
- Rust：全工作区 `cargo test --locked --workspace` 通过；Gateway 76 项单测与 2 项生命周期测试通过；Clippy、`cargo fmt --check`、Rust 依赖边界检查与 `npm run verify-notes` 通过。
- CC Switch 原生目录、Magpie 原生配置/分类及 SSH Magpie HostId 路由的 4 个定向 fixture 通过。此前真实 v4 helper smoke 返回 22 个 Magpie 模型，当前安装 helper 摘要与该 smoke 一致；本轮未重复连接 SSH 主机或读取真实会话。
- 当前 Gateway 未登录，未接触真实 Codex thread；真实 Windows CC Switch 和 Tauri HostId Magpie 兼容仍待具备已核验 owner/provider 后单独验收。
- 后续对 `%USERPROFILE%\.codex\bridge-desktop-runtime\records\active.json` 做只读 PID/角色核验：旧 Python `codex-mobile-gateway.exe` adapter 为 PID `47144`，Codex native runtime 为 PID `11192`，adapter 仍由私有 `codex-launcher.exe` 所属链路持有；进程没有被终止。此结果收窄“新 Rust 安装未打包 Python”证据，不满足 Python 运行链退役验收。
