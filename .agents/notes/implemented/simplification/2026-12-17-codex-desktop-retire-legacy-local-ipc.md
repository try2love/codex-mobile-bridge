# Agent Note: 移除旧本机 Codex Desktop IPC 兼容

Status: implemented

## Problem

本机 Codex Desktop 同时存在新的 hosted utility-host 连接和旧 `codex-ipc` 连接。Python `DesktopIPC` 在 hosted 记录不存在时仍拨号旧地址；新路由返回 `no-client-found` 时还可发现旧 owner，并将后续操作及订阅固定到第二条连接。旧 `ipcPath` 设置也允许绕过新端点身份核验。两套路由使本机 Codex 的 owner、审批、发送、恢复与重连行为随当前 owner 所处协议变化。

## Decision

本机 Codex Desktop 只接受当前 `CODEX_HOME` 下经验证的 hosted utility-host endpoint。endpoint 缺失、身份无效或 generation/path 变化时显式拒绝并关闭过期 follower；不会拨号 `codex-ipc`、不会按 `no-client-found` 重试另一条本机路由，也不会把已经发现的旧 owner 用于操作或退订。每个本机 hosted 请求及 follow 广播在派发前复核记录仍存在且匹配当前连接代次。

删除桌面设置页中的 IPC 地址输入、`ipcPath` 保存字段和 Python 网关的 `--ipc-path` 参数。已有 `desktop.json` 中的 `ipcPath` 不参与配置返回、启动参数或本机连接，并在下一次保存时自然移除。Codex 历史 CLI/IDE owner 若只存在于旧本机 IPC 中，不再获得 hosted 失败回退。

旧 Python router transport 仍用于独立的远端 HostId 转发；远端连接从原始 router endpoint 建立，不复用本机 hosted utility-host endpoint。`Bridge` 对本机忽略内部 `ipc_path` 注入；raw `DesktopIPC` 只作为合成 transport 测试夹具或远端 router，不作为生产本机入口。Codex CLI、SSH/WSL helper 与 Rust Gateway 本机 app-server transport 维持各自既有身份和协议边界；本决定不为它们添加兼容回退。

## 当场审计

- [宿主进程与旧 IPC 并存](../bug-fix/2026-11-21-hosted-codex-desktop.md)：明确保留旧版 IPC 与旧 owner fallback；本篇完全取代其本机双路由决定，原生 hosted stdio writer、身份核验及事件投影边界继续有效。
- [桌面连接恢复](../bug-fix/2026-11-21-desktop-connection-recovery.md)：沿用 generation 复核、在途写入门锁和未知结果不重放；本机旧 IPC 与旧 IDE owner discovery 退役，远端 HostId 路由保持独立。
- [Windows 侧边聊天 writer](../bug-fix/2026-11-12-windows-native-side-chat-writer.md)：继续复用原 App 持有的唯一 writer；只将旧本机 IPC 当作不支持，不改变原生 stdin 生命周期。
- [共享运行时数据删除](../architecture/2026-11-08-codex-shared-runtime-data-deletion.md)：保留旧聊天/原生数据不删的决定；只有本机旧 IPC follower 通路被移除。
- [Rust Codex 被动运行时观察](../architecture/2026-12-16-rust-codex-passive-observation.md)与[整体 Rust + Tauri 迁移提案](../../proposed/architecture/2026-12-16-rust-tauri-gateway.md)：Rust 当前只连既存 app-server socket；这篇不扩大 Rust 能力，也不把旧 Python 其余功能声明为退役。
- [旧 standalone runtime 回退移除](2026-12-17-rust-codex-remove-standalone-runtime-fallback.md)：只影响 runtime 包发现，保持独立；本篇处理的是 Desktop IPC 路由。
- [unmodified native attachment 提案](../../proposed/architecture/2026-11-29-codex-unmodified-native-attachment.md)：保留其原生 owner 与不另起执行器边界；本篇不接管该提案独有的平台验证问题。

## Alternatives considered

保留旧路由可以继续连接尚未采用 hosted utility-host 的 Codex Desktop 和旧 VS Code owner，减少升级阻力；但会违反不再兼容的明确要求，并让第二套未经当前 hosted endpoint 证明的 owner 继续获得会话控制，因此不采用。

保留手动 `ipcPath` 可支持自定义/测试 router，但本机设置可绕过 hosted 身份与代次核验，且与确定的单一连接方式冲突，因此移除。删除所有 IPC、包括远端 HostId router，也能只剩 hosted transport；这会越过本机 Codex Desktop 的范围并破坏尚未迁移的 SSH/远端桌面入口，因此远端 router 仍单独保留。

## Consequences

本机 Desktop 的连接选择只有一种；旧 App/扩展或仅提供 `codex-ipc` owner 的会话会保持未连接，用户必须更新并显式准备当前 hosted 接入。过期记录和路由漂移不会在后台继续写入旧 socket。桌面 UI 不再展示可绕过该规则的 IPC 地址配置；已有配置在下次保存时清理。远端 HostId、CLI、SSH/WSL 与 Codex App Server 协议不受本次路由删除影响。

`bridge/clients/codex/ipc.py` 的 synthetic regression 验证 hosted 记录缺失、记录消失及 generation 变化均不拨号旧本机地址或提交旧连接请求；显式 `no-client-found` 不切换路由。SSH/远端回归继续覆盖基于原始 router endpoint 的 HostId 传输。真实旧版 Codex App 不再作为兼容目标；Rust 新预览的真实 Windows 原生会话仍须另行验收。

2026-12-17 在 Windows CPython 上重跑 `test_hosted_desktop.py`、`test_ipc_recovery.py`、`test_bridge.py`、`test_desktop.py` 与 `test_native_continue.py`：共 265 项，260 项通过、5 项平台跳过。Rust Desktop Clippy 与本文件格式检查通过；全 Workspace `cargo fmt --check` 仍报告既有 `rust/codex/src/live.rs` 和 `rust/gateway/src/api.rs` 格式差异，未为本次改动重排无关文件。
