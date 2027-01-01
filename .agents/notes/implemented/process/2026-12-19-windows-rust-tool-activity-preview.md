# Agent Note: Windows Rust 工具活动预览替换

Status: implemented

本篇记录的是旧 sidecar 与同进程 Gateway 两代 Windows 预览的历史安装证据；其中 Gateway、HTTP、桌面退出与重新接管结果不代表当前桌面行为。当前 Tauri 不承载 Gateway，Linux `bridge-cli` 是唯一服务入口，见[当前宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。

## Problem

Rust 历史分页和完整 history 新增了 command、file 和 tool activity 的安全投影，需要在当时的 Windows x64 已安装桌面中验证对应包可以替换、启动、提供网关健康接口，并记录该代桌面/Gateway 生命周期。之前的 reasoning 预览记录不能证明这次活动投影二进制已经安装。

## Decision

在 `refactor/rust-tauri` 工作树运行 `scripts/package-rust-windows.ps1` 生成 Windows x64 预览包，ZIP SHA-256 为 `366e2fbc192bd843f62fd55e1420b7739bc766253e0fe4f7b4eeadc0fba37882`；随后因源码文档同步两次以 `-SkipBuild` 生成仅 README 更新的包，最终文档同步 ZIP SHA-256 为 `1be3a61edccca0858e0062a37f0af50e93ba9145d0d6e047ac63d2741c269b6e`。7 个 payload 文件的摘要由打包脚本和安装事务再次核验，解包目录保持在工作树 `.tmp` 内。安装前只核验并停止安装目录 `C:\Users\Administrator\AppData\Local\Programs\Codex Mobile Bridge` 下的 Bridge/Gateway 进程，没有停止 Codex、Magpie、真实会话或旧 Python adapter；最终事务记录为 `.local/windows-preview/20261219-081117-354/record.json`，状态为 `installed`。

安装后通过可见 Rust/Tauri 控制台手动启动 Gateway，页面显示“网关运行中”，随后从本机 HTTP 读取匿名 `/api/auth`，得到 HTTP 200、`authStatus=anonymous`、`authenticated=false`、剩余尝试次数 5。桌面 PID `13916` 被关闭后，Gateway PID `17444` 仍在安装目录运行，`/api/auth` 继续返回 HTTP 200；重新打开桌面产生 PID `50084`，Gateway 仍返回 HTTP 200。文档同步包重新安装后桌面 PID `44484`、Gateway PID `45284`，页面仍显示“网关运行中”；最终文档同步包产生桌面 PID `32408`，Gateway PID `45284`，页面再次显示“网关运行中”，匿名 `/api/auth` 继续返回 HTTP 200。该流程只证明事务 `.local/windows-preview/20261219-081117-354/record.json` 对应的旧 sidecar 预览生命周期，不证明真实 Codex owner 或用户会话能力。

## Alternatives considered

只构建 ZIP、不替换安装目录可以避免本机进程影响，但不能证明用户实际运行的是新增历史投影。直接把新文件散拷进安装目录更快，却绕过摘要、备份和恢复记录，无法安全回滚，因此使用现有事务安装器。

为测试 Gateway 而停止 Codex 或读取真实会话可以得到更多动态证据，但会改变用户进程状态并越过 owner/登录边界；本次只使用匿名健康接口和桌面生命周期检查。CC Switch/Magpie 目录 fixture 与授权主机 helper smoke 继续作为只读兼容证据，当前 Windows Gateway 未登录且没有核验 owner，因此不伪造 `config/read`、`model/list` 或真实 provider 请求。

## Consequences

该事务当时安装的版本包含命令、文件变更和工具调用的有界历史投影，旧安装整体保存在事务回滚目录；那个 sidecar 版本在桌面窗口退出后可继续服务并被重新打开的桌面接管。它随后由[Windows 同进程 Gateway 预览安装](2026-12-19-windows-rust-embedded-gateway-preview.md)取代；该同进程安装也只是历史版本。当前 Tauri 桌面不承载 HTTP Gateway，生命周期见[当前命令宿主决定](../architecture/2026-12-20-rust-desktop-command-host.md)。预览使用独立 Rust 资料目录，不导入旧认证、账号、绑定或历史写入权限；匿名健康检查不能代替登录、Codex owner、真实消息、审批和 CC Switch/Magpie 端到端验收。Python 客户端运行链仍未退役。

验证记录：`cargo test --locked --workspace` 270 passed、2 ignored；`cargo clippy --locked --workspace --all-targets -- -D warnings` 通过；`cargo check --locked --target x86_64-pc-windows-msvc --workspace` 通过；`node scripts/check-rust-boundaries.cjs` 与 `npm run verify-notes` 通过；Direct Codex 退役定向 Python 回归 71 项通过；CC Switch/Magpie catalog fixture 15 项通过、1 项忽略。所有测试和安装 smoke 均未连接真实 Codex 会话、发送模型请求或提交凭据。
